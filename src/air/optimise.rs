//  SPDX-License-Identifier: MIT
/*
 *  Copyright (c) 2025 Andrew Scott-Jones
 *
 *  Permission is hereby granted, free of charge, to any person obtaining a
 *  copy of this software and associated documentation files (the "Software"),
 *  to deal in the Software without restriction, including without limitation
 *  the rights to use, copy, modify, merge, publish, distribute, sublicense,
 *  and/or sell copies of the Software, and to permit persons to whom the
 *  Software is furnished to do so, subject to the following conditions:
 *
 *  The above copyright notice and this permission notice shall be included in
 *  all copies or substantial portions of the Software.
 *
 *  THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS
 *  OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 *  FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 *  AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 *  LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
 *  FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
 *  DEALINGS IN THE SOFTWARE.
 */

mod block_copies;
mod block_order;
mod common_subexpressions;
mod conditional_moves;
mod constant_folding;
mod copy_propagation;
mod dead_stores;
mod inline;
mod known_branches;
mod loop_invariants;
mod loops;
mod maths;
mod range_checks;
mod rotate;
mod running_totals;
mod simpler_arithmetic;
mod split_structs;
mod stepped_addresses;
mod string_lengths;
mod tail_calls;
mod unreachable_code;
mod unused;

use std::collections::HashMap;

use crate::air::ssa;
use crate::air::*;
use crate::bitset::BitSet;
use crate::target::{Output, Target};

macro_rules! optimisations {
    ($($name:ident,)*) => {
        #[derive(Debug, Default, Clone, PartialEq)]
        pub struct Optimisations {
            $(pub $name: bool,)*
        }

        impl Optimisations {
            fn all() -> Self {
                Self { $($name: true,)* }
            }

            // Turns on the one with this option, which is its name with dashes,
            // returning whether there is one.
            pub fn enable(&mut self, option: &str) -> bool {
                $(if option == stringify!($name).replace('_', "-") {
                    self.$name = true;
                    return true;
                })*
                false
            }
        }
    };
}

optimisations! {
    // These are done before the code is in SSA form.
    use_maths_instructions,
    inline_functions,
    inline_longer_functions,
    rotate_loops,
    fold_constants,
    simplify_arithmetic,
    expand_copies,
    eliminate_unreachable_code,
    split_structs,
    eliminate_common_subexpressions,
    propagate_copies,
    follow_known_branches,
    move_loop_invariants,
    keep_running_totals,
    step_addresses,
    combine_range_checks,
    use_conditional_moves,
    // These are done once it no longer is.
    use_tail_calls,
    reorder_blocks,
    eliminate_dead_stores,
    shorten_instructions,
    omit_frame_pointer,
    free_frame_pointer,
    reuse_reloads,
    load_whole_registers,
    make_constants,
    clear_with_memset,
    share_addresses,
    share_loads,
}

impl Optimisations {
    // Those for -O0, -O1 and so on, if there's a level with this number.
    pub fn for_level(level: &str) -> Option<Self> {
        match level {
            "0" => Some(Self::default()),
            // This leaves out what makes programs larger and slower to compile.
            "1" => Some(Self {
                inline_longer_functions: false,
                ..Self::all()
            }),
            "2" => Some(Self::all()),
            _ => None,
        }
    }

    pub fn inlines(&self) -> bool {
        self.inline_functions || self.inline_longer_functions
    }
}

pub(super) type VarId = usize;

// The variables used by a function.
pub(super) struct Vars {
    pub ids: HashMap<AirId, VarId>,
    pub types: Vec<TypeRef>,
    pub names: Vec<String>,
    // Whether a variable can be used other than by name, either by another
    // function or through a pointer.
    pub aliased: Vec<bool>,
    is_static: Vec<bool>,
    // Whether a debugger could look at a variable at any time.
    is_kept: Vec<bool>,
    // Which are values, rather than being in memory. Before SSA form is built,
    // these are the ones which can be split.
    pub values: BitSet,
}

impl Vars {
    // The parameters are always first.
    pub fn new(air: &AirArena, params: &[AirId], body: &[AirId]) -> Self {
        let mut vars = Self {
            ids: HashMap::new(),
            types: Vec::new(),
            names: Vec::new(),
            aliased: Vec::new(),
            is_static: Vec::new(),
            is_kept: Vec::new(),
            values: BitSet::empty(0),
        };
        let mut names: HashMap<(&str, bool), VarId> = HashMap::new();

        let mut add = |operands: &[AirId]| {
            for operand in operands {
                let (ty, name, is_static) = match &air[*operand] {
                    Air::Operand(Operand::Pseudo { ty, name, .. }) => {
                        (ty, name, false)
                    }
                    Air::Operand(
                        Operand::Sym(ty, name) | Operand::ThreadLocal(ty, name),
                    ) => (ty, name, true),
                    _ => continue,
                };

                let var =
                    *names.entry((name, is_static)).or_insert_with(|| {
                        vars.types.push(ty.clone());
                        vars.names.push(name.clone());
                        vars.is_static.push(is_static);
                        vars.is_kept.push(!is_static && air.is_kept(name));
                        vars.types.len() - 1
                    });
                vars.ids.insert(*operand, var);
            }
        };

        add(params);
        for op in air.ops(body) {
            add(&op.operands());
        }

        vars.find_aliased(air, body);
        vars.find_values(air, body);
        vars
    }

    fn find_aliased(&mut self, air: &AirArena, body: &[AirId]) {
        self.aliased = self
            .is_static
            .iter()
            .zip(&self.is_kept)
            .map(|(is_static, is_kept)| *is_static || *is_kept)
            .collect();

        for op in air.ops(body) {
            if let Op::GetAddr { src, .. } = op {
                self.aliased[self.ids[src]] = true;
            }
        }
    }

    fn find_values(&mut self, air: &AirArena, body: &[AirId]) {
        let mut is_value: Vec<bool> = (0..self.len())
            .map(|var| !self.aliased[var] && fits_in_register(&self.types[var]))
            .collect();

        // Setting part of something isn't the same as setting all of it.
        for op in air.ops(body) {
            if let Op::CopyToOffset { dst: object, .. }
            | Op::CopyFromOffset { src: object, .. } = op
                && let Some(var) = self.get(*object)
            {
                is_value[var] = false;
            }
        }

        self.values = BitSet::from_flags(&is_value);
    }

    // The instruction which sets each value.
    fn setters(&self, air: &AirArena, body: &[AirId]) -> Vec<Option<AirId>> {
        let mut set_by = vec![None; self.len()];
        for id in body {
            let dst = air.op(*id).and_then(|op| op.target());
            if let Some(var) = dst.and_then(|dst| self.value(dst)) {
                set_by[var] = Some(*id);
            }
        }
        set_by
    }

    pub fn get(&self, operand: AirId) -> Option<VarId> {
        self.ids.get(&operand).copied()
    }

    // The variable which an operand is, if that's a value.
    pub fn value(&self, operand: AirId) -> Option<VarId> {
        self.get(operand).filter(|var| self.values.contains(*var))
    }

    pub fn len(&self) -> usize {
        self.types.len()
    }
}

// Whether an instruction reads or writes a volatile object, so has to be kept
// as it is.
fn is_volatile_access(air: &AirArena, op: &Op) -> bool {
    let is_volatile = |ty: &TypeRef| has_qualifier(ty, VOLATILE);

    match op {
        Op::Load { ty, .. }
        | Op::Store { ty, .. }
        | Op::CopyFromOffset { ty, .. }
        | Op::CopyToOffset { ty, .. }
            if is_volatile(ty) =>
        {
            return true;
        }
        _ => {}
    }

    op.sources().into_iter().chain(op.target()).any(|id| {
        matches!(&air[id],
            Air::Operand(
                Operand::Pseudo { ty, .. }
                | Operand::Sym(ty, _)
                | Operand::ThreadLocal(ty, _),
            ) if is_volatile(ty))
    })
}

// Whether an instruction could change something in memory.
fn changes_memory(vars: &Vars, op: &Op) -> bool {
    op.writes_memory()
        || matches!(op, Op::SetStack { .. })
        || op.target().is_some_and(|dst| vars.value(dst).is_none())
}

// Whether a value of one type can be used in place of the other. The code
// generated can depend on the type of an operand, so the signs must match.
pub(super) fn is_interchangeable(ty0: &TypeRef, ty1: &TypeRef) -> bool {
    if is_in_parts(ty0) || is_in_parts(ty1) {
        return is_unqualified_match(ty0, ty1);
    }

    size_of(ty0) == size_of(ty1)
        && is_signed(ty0) == is_signed(ty1)
        && is_fp_type(ty0) == is_fp_type(ty1)
}

fn optimise_function(
    air: &mut AirArena,
    params: &[AirId],
    body: &mut Vec<AirId>,
    options: &Optimisations,
) {
    let split_vars = |air: &mut AirArena, body: &mut Vec<AirId>| {
        ssa::build_function(air, params, body);
        Vars::new(air, params, body)
    };
    let mut vars = Vars::new(air, params, body);

    loop {
        let mut changed = false;

        if options.fold_constants {
            changed |= constant_folding::run(air, body);
        }
        let mut has_new_vars = options.simplify_arithmetic
            && simpler_arithmetic::run(air, body, &vars);
        if options.expand_copies {
            has_new_vars |= block_copies::run(air, body);
        }
        changed |= has_new_vars;
        if options.eliminate_unreachable_code {
            changed |= unreachable_code::run(air, body);
        }
        // Once nothing uses its address, a variable can be split into values.
        let old_aliased = std::mem::take(&mut vars.aliased);
        vars.find_aliased(air, body);
        if vars.aliased != old_aliased {
            vars = split_vars(air, body);
        } else if has_new_vars {
            vars = Vars::new(air, params, body);
        }
        if options.fold_constants {
            changed |= string_lengths::run(air, body, &vars);
        }
        if options.split_structs && split_structs::run(air, params, body, &vars)
        {
            vars = split_vars(air, body);
            changed = true;
        }
        if options.eliminate_common_subexpressions {
            changed |= common_subexpressions::run(air, body, &vars);
        }
        if options.propagate_copies {
            changed |= copy_propagation::run(air, body, &vars);
        }
        if options.follow_known_branches {
            changed |= known_branches::run(air, body, &vars);
        }
        if options.move_loop_invariants {
            changed |= loop_invariants::run(air, body, &vars);
        }
        if options.keep_running_totals && running_totals::run(air, body, &vars)
        {
            vars = split_vars(air, body);
            changed = true;
        }
        if options.eliminate_dead_stores {
            changed |= dead_stores::run(air, body, &vars);
        }

        // This hides which variable a pointer is to, so everything else goes first.
        if !changed
            && options.step_addresses
            && stepped_addresses::run(air, body, &vars)
        {
            vars = split_vars(air, body);
            changed = true;
        }
        if !changed {
            break;
        }
    }

    // The passes which know about branches can't see through these, so they're left
    // until there's nothing else to do. All that's needed then is tidying up.
    let mut changed = false;
    if options.combine_range_checks && range_checks::run(air, body, &vars) {
        vars = Vars::new(air, params, body);
        changed = true;
    }
    if options.use_conditional_moves {
        while conditional_moves::run(air, body, &vars) {
            vars = Vars::new(air, params, body);
            changed = true;
        }
    }
    if changed && options.propagate_copies {
        copy_propagation::run(air, body, &vars);
    }
    if changed && options.eliminate_dead_stores {
        dead_stores::run(air, body, &vars);
    }
    if changed && options.eliminate_unreachable_code {
        unreachable_code::run(air, body);
    }

    debug_assert!(ssa::is_valid(air, params, body));
}

// Gets a program ready for a backend. It's only in SSA form in between, so there
// aren't any phis in what this leaves.
pub fn optimise(
    stage: &mut AirStage,
    options: &Optimisations,
    target: Target,
    output: Output,
) {
    let air = &mut stage.air;

    if options.use_maths_instructions {
        maths::run(air, target.maths_sets_errno());
    }
    if options.inlines() {
        let with_longer = options.inline_longer_functions;
        inline::run(air, with_longer, output.is_replaceable());
    }
    if options.rotate_loops {
        rotate::run(air);
    }

    air.update_functions(ssa::build_function);
    if *options != Optimisations::default() {
        air.update_functions(|air, params, body| {
            optimise_function(air, params, body, options)
        });
    }
    air.update_functions(ssa::remove_phis);

    if options.use_tail_calls {
        tail_calls::run(air, target.is_purecap());
    }
    if options.reorder_blocks {
        block_order::run(air);
    }
}
