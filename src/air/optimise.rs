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

mod constant_folding;
mod copy_propagation;
mod dead_stores;
mod unreachable_code;

use std::collections::HashMap;

use crate::air::ssa;
use crate::air::tac::*;
use crate::types::*;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Optimisations {
    pub fold_constants: bool,
    pub eliminate_unreachable_code: bool,
    pub propagate_copies: bool,
    pub eliminate_dead_stores: bool,
}

impl Optimisations {
    pub fn all() -> Self {
        Self {
            fold_constants: true,
            eliminate_unreachable_code: true,
            propagate_copies: true,
            eliminate_dead_stores: true,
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
        };
        let mut names: HashMap<(&str, bool), VarId> = HashMap::new();

        let mut add = |operands: &[TacId]| {
            for operand in operands {
                let (ty, name, is_static) = match &tac[*operand] {
                    Tac::Operand(Operand::Pseudo(ty, name)) => {
                        (ty, name, false)
                    }
                    Tac::Operand(Operand::Sym(ty, name)) => (ty, name, true),
                    _ => continue,
                };

                let var =
                    *names.entry((name, is_static)).or_insert_with(|| {
                        vars.types.push(ty.clone());
                        vars.names.push(name.clone());
                        vars.is_static.push(is_static);
                        vars.types.len() - 1
                    });
                vars.ids.insert(*operand, var);
            }
        };

        add(params);
        for id in body {
            let Tac::Op(op) = &tac[*id] else {
                continue;
            };

            let mut operands = sources(op);
            operands.extend(op.target());
            if let Op::GetAddr { src, .. } = op {
                operands.push(*src);
            }
            add(&operands);
        }

        vars.find_aliased(tac, body);
        vars
    }

    fn find_aliased(&mut self, tac: &TacArena, body: &[TacId]) {
        self.aliased = self.is_static.clone();

        for id in body {
            if let Tac::Op(Op::GetAddr { src, .. }) = &tac[*id] {
                self.aliased[self.ids[src]] = true;
            }
        }
    }

    pub fn get(&self, operand: TacId) -> Option<VarId> {
        self.ids.get(&operand).copied()
    }

    pub fn len(&self) -> usize {
        self.types.len()
    }
}

pub(super) fn sources(op: &Op) -> Vec<TacId> {
    op.clone().sources_mut().into_iter().map(|id| *id).collect()
}

pub(super) fn operand_type(tac: &TacArena, id: TacId) -> TypeRef {
    match &tac[id] {
        Tac::Operand(
            Operand::Integer { ty, .. }
            | Operand::Pseudo(ty, _)
            | Operand::Sym(ty, _),
        ) => ty.clone(),
        Tac::Operand(Operand::Float(_)) => float_type(),
        Tac::Operand(Operand::Double(_)) => double_type(),
        Tac::Operand(Operand::LongDouble(_)) => long_double_type(),
        _ => unreachable!(),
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

    sources(op).into_iter().chain(op.target()).any(|id| {
        matches!(&tac[id],
            Tac::Operand(Operand::Pseudo(ty, _) | Operand::Sym(ty, _))
                if is_volatile(ty))
    })
}

// Whether a value of one type can be used in place of the other. The code
// generated can depend on the type of an operand, so the signs must match.
pub(super) fn is_interchangeable(ty0: &TypeRef, ty1: &TypeRef) -> bool {
    if is_struct_type(ty0) || is_struct_type(ty1) {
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
    next_label: &mut usize,
) {
    let mut vars = Vars::new(tac, params, body);
    let mut values = ssa::find_values(tac, body, &vars);

    loop {
        let mut changed = false;

        if options.fold_constants {
            changed |= constant_folding::run(tac, body);
        }
        if options.eliminate_unreachable_code {
            changed |= unreachable_code::run(tac, body);
        }
        // Once nothing uses its address, a variable can be split into values.
        let old_aliased = std::mem::take(&mut vars.aliased);
        vars.find_aliased(tac, body);
        if vars.aliased != old_aliased {
            ssa::build_function(tac, params, body, next_label);
            vars = Vars::new(tac, params, body);
            values = ssa::find_values(tac, body, &vars);
        }
        if options.propagate_copies {
            changed |= copy_propagation::run(tac, body, &vars, &values);
        }
        if options.eliminate_dead_stores {
            changed |= dead_stores::run(tac, body, &vars, &values);
        }
        debug_assert!(ssa::is_valid(tac, params, body));

        if !changed {
            break;
        }
    }
}

// The code has to be in SSA form, and is kept in it.
pub fn optimise(stage: &mut AirStage, options: &Optimisations) {
    if *options == Optimisations::default() {
        return;
    }

    let mut next_label = stage.tac.next_label();
    stage.tac.update_functions(|tac, params, body| {
        optimise_function(tac, params, body, options, &mut next_label)
    });
}
