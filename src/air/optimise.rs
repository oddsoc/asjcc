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

mod cfg;
mod constant_folding;
mod copy_propagation;
mod dead_stores;
mod unreachable_code;

use std::collections::HashMap;

use crate::air::tac::*;
use crate::types::*;

#[derive(Debug, Default, Clone)]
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

type VarId = usize;

// The variables used by a function.
struct Vars {
    ids: HashMap<TacId, VarId>,
    types: Vec<TypeRef>,
    // Whether a variable can be used other than by name, either by another
    // function or through a pointer.
    aliased: Vec<bool>,
    is_static: Vec<bool>,
}

impl Vars {
    fn new(tac: &TacArena, body: &[TacId]) -> Self {
        let mut vars = Self {
            ids: HashMap::new(),
            types: Vec::new(),
            aliased: Vec::new(),
            is_static: Vec::new(),
        };
        let mut names: HashMap<(&str, bool), VarId> = HashMap::new();

        for id in body {
            let Tac::Op(op) = &tac[*id] else {
                continue;
            };

            let mut operands = sources(op);
            operands.extend(op.target());
            if let Op::GetAddr { src, .. } = op {
                operands.push(*src);
            }

            for operand in operands {
                let (ty, name, is_static) = match &tac[operand] {
                    Tac::Operand(Operand::Pseudo(ty, name)) => {
                        (ty, name, false)
                    }
                    Tac::Operand(Operand::Sym(ty, name)) => (ty, name, true),
                    _ => continue,
                };

                let var =
                    *names.entry((name, is_static)).or_insert_with(|| {
                        vars.types.push(ty.clone());
                        vars.is_static.push(is_static);
                        vars.types.len() - 1
                    });
                vars.ids.insert(operand, var);
            }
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

    fn get(&self, operand: TacId) -> Option<VarId> {
        self.ids.get(&operand).copied()
    }

    fn len(&self) -> usize {
        self.types.len()
    }
}

#[derive(Clone, PartialEq)]
struct BitSet(Vec<u64>);

impl BitSet {
    fn empty(len: usize) -> Self {
        Self(vec![0; len.div_ceil(64)])
    }

    // Any bits past the end are also set.
    fn full(len: usize) -> Self {
        Self(vec![!0; len.div_ceil(64)])
    }

    fn from_flags(flags: &[bool]) -> Self {
        let mut set = Self::empty(flags.len());
        for (idx, flag) in flags.iter().enumerate() {
            if *flag {
                set.insert(idx);
            }
        }
        set
    }

    fn contains(&self, idx: usize) -> bool {
        self.0[idx / 64] & (1 << (idx % 64)) != 0
    }

    fn insert(&mut self, idx: usize) {
        self.0[idx / 64] |= 1 << (idx % 64);
    }

    fn remove(&mut self, idx: usize) {
        self.0[idx / 64] &= !(1 << (idx % 64));
    }

    fn union(&mut self, other: &Self) {
        for (a, b) in self.0.iter_mut().zip(&other.0) {
            *a |= b;
        }
    }

    fn intersect(&mut self, other: &Self) {
        for (a, b) in self.0.iter_mut().zip(&other.0) {
            *a &= b;
        }
    }

    fn subtract(&mut self, other: &Self) {
        for (a, b) in self.0.iter_mut().zip(&other.0) {
            *a &= !b;
        }
    }
}

fn sources(op: &Op) -> Vec<TacId> {
    op.clone().sources_mut().into_iter().map(|id| *id).collect()
}

fn operand_type(tac: &TacArena, id: TacId) -> TypeRef {
    match &tac[id] {
        Tac::Operand(
            Operand::Integer { ty, .. }
            | Operand::Pseudo(ty, _)
            | Operand::Sym(ty, _),
        ) => ty.clone(),
        Tac::Operand(Operand::Double(_)) => double_type(),
        _ => unreachable!(),
    }
}

// Whether a value of one type can be used in place of the other. The code
// generated can depend on the type of an operand, so the signs must match.
fn is_interchangeable(ty0: &TypeRef, ty1: &TypeRef) -> bool {
    if is_struct_type(ty0) || is_struct_type(ty1) {
        return is_match(ty0, ty1);
    }

    size_of(ty0) == size_of(ty1)
        && is_signed(ty0) == is_signed(ty1)
        && is_double_type(ty0) == is_double_type(ty1)
}

fn optimise_function(
    tac: &mut TacArena,
    body: &mut Vec<TacId>,
    options: &Optimisations,
) {
    let mut vars = Vars::new(tac, body);

    loop {
        let mut changed = false;

        if options.fold_constants {
            changed |= constant_folding::run(tac, body);
        }
        if options.eliminate_unreachable_code {
            changed |= unreachable_code::run(tac, body);
        }
        // This changes as instructions are removed.
        vars.find_aliased(tac, body);
        if options.propagate_copies {
            changed |= copy_propagation::run(tac, body, &vars);
        }
        if options.eliminate_dead_stores {
            changed |= dead_stores::run(tac, body, &vars);
        }

        if !changed {
            break;
        }
    }
}

pub fn optimise(stage: &mut AirStage, options: &Optimisations) {
    for id in stage.tac.top_level.clone() {
        let Tac::Object(Object::Function { tac, .. }) =
            &mut stage.tac.arena[id.0]
        else {
            continue;
        };
        let mut body = std::mem::take(tac);

        optimise_function(&mut stage.tac, &mut body, options);

        if let Tac::Object(Object::Function { tac, .. }) =
            &mut stage.tac.arena[id.0]
        {
            *tac = body;
        }
    }
}
