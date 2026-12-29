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

mod common_subexpressions;
mod constant_folding;
mod copy_propagation;
mod dead_stores;
mod known_branches;
mod loop_invariants;
mod running_totals;
mod simpler_arithmetic;
mod stepped_addresses;
mod unreachable_code;

use std::collections::HashMap;

use crate::air::ssa;
use crate::air::tac::*;
use crate::bitset::BitSet;
use crate::types::*;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Optimisations {
    // This is done before the others, by air::inline.
    pub inline_functions: bool,
    pub rotate_loops: bool,
    pub fold_constants: bool,
    pub simplify_arithmetic: bool,
    pub eliminate_unreachable_code: bool,
    pub eliminate_common_subexpressions: bool,
    pub propagate_copies: bool,
    pub follow_known_branches: bool,
    pub move_loop_invariants: bool,
    pub keep_running_totals: bool,
    pub step_addresses: bool,
    pub eliminate_dead_stores: bool,
    pub shorten_instructions: bool,
}

impl Optimisations {
    pub fn all() -> Self {
        Self {
            inline_functions: true,
            rotate_loops: true,
            fold_constants: true,
            simplify_arithmetic: true,
            eliminate_unreachable_code: true,
            eliminate_common_subexpressions: true,
            propagate_copies: true,
            follow_known_branches: true,
            move_loop_invariants: true,
            keep_running_totals: true,
            step_addresses: true,
            eliminate_dead_stores: true,
            shorten_instructions: true,
        }
    }
}

pub(super) type VarId = usize;

// The variables used by a function.
pub(super) struct Vars {
    pub ids: HashMap<TacId, VarId>,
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
    pub fn new(tac: &TacArena, params: &[TacId], body: &[TacId]) -> Self {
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

        let mut add = |operands: &[TacId]| {
            for operand in operands {
                let (ty, name, is_static) = match &tac[*operand] {
                    Tac::Operand(Operand::Pseudo { ty, name, .. }) => {
                        (ty, name, false)
                    }
                    Tac::Operand(
                        Operand::Sym(ty, name) | Operand::ThreadLocal(ty, name),
                    ) => (ty, name, true),
                    _ => continue,
                };

                let var =
                    *names.entry((name, is_static)).or_insert_with(|| {
                        vars.types.push(ty.clone());
                        vars.names.push(name.clone());
                        vars.is_static.push(is_static);
                        vars.is_kept.push(!is_static && tac.is_kept(name));
                        vars.types.len() - 1
                    });
                vars.ids.insert(*operand, var);
            }
        };

        add(params);
        for op in tac.ops(body) {
            add(&op.operands());
        }

        vars.find_aliased(tac, body);
        vars.find_values(tac, body);
        vars
    }

    fn find_aliased(&mut self, tac: &TacArena, body: &[TacId]) {
        self.aliased = self
            .is_static
            .iter()
            .zip(&self.is_kept)
            .map(|(is_static, is_kept)| *is_static || *is_kept)
            .collect();

        for op in tac.ops(body) {
            if let Op::GetAddr { src, .. } = op {
                self.aliased[self.ids[src]] = true;
            }
        }
    }

    fn find_values(&mut self, tac: &TacArena, body: &[TacId]) {
        let mut is_value: Vec<bool> = (0..self.len())
            .map(|var| !self.aliased[var] && fits_in_register(&self.types[var]))
            .collect();

        // Setting part of something isn't the same as setting all of it.
        for op in tac.ops(body) {
            if let Op::CopyToOffset { dst: object, .. }
            | Op::CopyFromOffset { src: object, .. } = op
                && let Some(var) = self.get(*object)
            {
                is_value[var] = false;
            }
        }

        self.values = BitSet::from_flags(&is_value);
    }

    pub fn get(&self, operand: TacId) -> Option<VarId> {
        self.ids.get(&operand).copied()
    }

    // The variable which an operand is, if that's a value.
    pub fn value(&self, operand: TacId) -> Option<VarId> {
        self.get(operand).filter(|var| self.values.contains(*var))
    }

    pub fn len(&self) -> usize {
        self.types.len()
    }
}

// Whether an instruction reads or writes a volatile object, so has to be kept
// as it is.
fn is_volatile_access(tac: &TacArena, op: &Op) -> bool {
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
        matches!(&tac[id],
            Tac::Operand(
                Operand::Pseudo { ty, .. }
                | Operand::Sym(ty, _)
                | Operand::ThreadLocal(ty, _),
            ) if is_volatile(ty))
    })
}

// Whether an instruction could change something in memory.
fn changes_memory(vars: &Vars, op: &Op) -> bool {
    matches!(
        op,
        Op::Call { .. }
            | Op::Store { .. }
            | Op::SetStack { .. }
            | Op::VaStart { .. }
            | Op::VaArg { .. }
    ) || op.synchronises()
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
    tac: &mut TacArena,
    params: &[TacId],
    body: &mut Vec<TacId>,
    options: &Optimisations,
) {
    let mut vars = Vars::new(tac, params, body);

    loop {
        let mut changed = false;

        if options.fold_constants {
            changed |= constant_folding::run(tac, body);
        }
        let has_new_vars =
            options.simplify_arithmetic && simpler_arithmetic::run(tac, body);
        changed |= has_new_vars;
        if options.eliminate_unreachable_code {
            changed |= unreachable_code::run(tac, body);
        }
        // Once nothing uses its address, a variable can be split into values.
        let old_aliased = std::mem::take(&mut vars.aliased);
        vars.find_aliased(tac, body);
        let can_split = vars.aliased != old_aliased;
        if can_split {
            ssa::build_function(tac, params, body);
        }
        if can_split || has_new_vars {
            vars = Vars::new(tac, params, body);
        }
        if options.eliminate_common_subexpressions {
            changed |= common_subexpressions::run(tac, body, &vars);
        }
        if options.propagate_copies {
            changed |= copy_propagation::run(tac, body, &vars);
        }
        if options.follow_known_branches {
            changed |= known_branches::run(tac, body, &vars);
        }
        if options.move_loop_invariants {
            changed |= loop_invariants::run(tac, body, &vars);
        }
        if options.keep_running_totals && running_totals::run(tac, body, &vars)
        {
            ssa::build_function(tac, params, body);
            vars = Vars::new(tac, params, body);
            changed = true;
        }
        if options.eliminate_dead_stores {
            changed |= dead_stores::run(tac, body, &vars);
        }

        // This hides which variable a pointer is to, so everything else goes first.
        if !changed
            && options.step_addresses
            && stepped_addresses::run(tac, body, &vars)
        {
            ssa::build_function(tac, params, body);
            vars = Vars::new(tac, params, body);
            changed = true;
        }

        if !changed {
            break;
        }
    }

    debug_assert!(ssa::is_valid(tac, params, body));
}

// The code has to be in SSA form, and is kept in it.
pub fn optimise(stage: &mut AirStage, options: &Optimisations) {
    if *options == Optimisations::default() {
        return;
    }

    stage.tac.update_functions(|tac, params, body| {
        optimise_function(tac, params, body, options)
    });
}
