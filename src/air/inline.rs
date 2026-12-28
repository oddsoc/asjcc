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

// Puts a copy of a function where it's called, if it's short enough. This is done
// before SSA form is built, so the parameters and the result can be set like any
// other variable.

use std::collections::{HashMap, HashSet};

use crate::air::optimise::is_interchangeable;
use crate::air::tac::*;
use crate::air::unused;
use crate::symtab::Inlining;
use crate::types::*;

// The most instructions which a function can have, not counting those which are
// likely to go away. SQLite isn't any faster with more, but it's larger.
const MAX_SIZE: usize = 8;
const MAX_INLINE_SIZE: usize = 40;
// For a function which isn't needed afterwards.
const MAX_ONLY_CALL_SIZE: usize = 50;

// The most bytes which its variables can take up on the stack.
const MAX_STACK_SIZE: usize = 128;

// A function which can be inlined.
struct Callee {
    params: Vec<TacId>,
    body: Vec<TacId>,
    return_ty: TypeRef,
    alignment: usize,
}

impl Callee {
    // Without a prototype, a call might not match the function.
    fn is_match(
        &self,
        tac: &TacArena,
        args: &[TacId],
        return_ty: &TypeRef,
    ) -> bool {
        args.len() == self.params.len()
            && args.iter().zip(&self.params).all(|(arg, param)| {
                is_interchangeable(
                    &tac.operand_type(*arg),
                    &tac.operand_type(*param),
                )
            })
            && is_unqualified_match(return_ty, &self.return_ty)
    }
}

fn called_name(tac: &TacArena, func: TacId) -> Option<&str> {
    match &tac[func] {
        Tac::Operand(Operand::Sym(ty, name)) if is_function_type(ty) => {
            Some(name)
        }
        _ => None,
    }
}

fn called_names<'a>(
    tac: &'a TacArena,
    body: &[TacId],
) -> impl Iterator<Item = &'a str> {
    tac.ops(body).filter_map(|op| match op {
        Op::Call { func, .. } => called_name(tac, *func),
        _ => None,
    })
}

// About how many instructions a function takes, including passing arguments.
fn size(tac: &TacArena, body: &[TacId]) -> usize {
    tac.ops(body)
        .map(|op| match op {
            Op::Copy { .. } | Op::Jump(_) | Op::Return(..) => 0,
            Op::Call { args, .. } => 1 + args.len(),
            _ => 1,
        })
        .sum()
}

// How much of the stack is needed by the variables which can't be in registers.
fn stack_size(tac: &TacArena, body: &[TacId]) -> usize {
    let objects: HashMap<&str, usize> = tac
        .ops(body)
        .flat_map(|op| op.operands())
        .filter_map(|id| match &tac[id] {
            Tac::Operand(Operand::Pseudo { ty, name, .. })
                if !fits_in_register(ty) =>
            {
                Some((name.as_str(), size_of(ty)))
            }
            _ => None,
        })
        .collect();

    objects
        .values()
        .fold(0, |sum, size| sum.saturating_add(*size))
}

// Puts each function after those it calls, other than when they call each other.
fn callees_first(tac: &TacArena) -> Vec<TacId> {
    let functions: HashMap<&str, TacId> = tac
        .top_level
        .iter()
        .filter_map(|id| match &tac[*id] {
            Tac::Object(Object::Function { name, .. }) => {
                Some((name.as_str(), *id))
            }
            _ => None,
        })
        .collect();

    let mut order = Vec::new();
    let mut visited = HashSet::new();
    // Each function, and whether those it calls have been visited.
    let mut pending: Vec<(TacId, bool)> =
        tac.top_level.iter().rev().map(|id| (*id, false)).collect();

    while let Some((id, is_done)) = pending.pop() {
        let Tac::Object(Object::Function { tac: body, .. }) = &tac[id] else {
            continue;
        };
        if is_done {
            order.push(id);
        } else if visited.insert(id) {
            pending.push((id, true));
            pending.extend(
                called_names(tac, body)
                    .filter_map(|name| functions.get(name))
                    .map(|id| (*id, false)),
            );
        }
    }

    order
}

// Makes a copy of a function, with variables and labels of its own.
struct Copier<'a> {
    tac: &'a mut TacArena,
    // What this copy's variables have after their names.
    idx: usize,
    operands: HashMap<TacId, TacId>,
    labels: HashMap<usize, TacId>,
}

impl Copier<'_> {
    fn operand(&mut self, id: TacId) -> TacId {
        let Tac::Operand(Operand::Pseudo {
            ty,
            name,
            alignment,
        }) = &self.tac[id]
        else {
            return id;
        };
        if let Some(copy) = self.operands.get(&id) {
            return *copy;
        }

        let copy = Operand::Pseudo {
            ty: ty.clone(),
            name: format!("{name}@{}", self.idx),
            alignment: *alignment,
        };
        let copy = self.tac.alloc(Tac::Operand(copy));
        self.operands.insert(id, copy);
        copy
    }

    fn label(&mut self, id: TacId) -> TacId {
        let label = self.tac.label(id).unwrap();
        *self
            .labels
            .entry(label)
            .or_insert_with(|| self.tac.new_label())
    }

    // Emits what a call does, instead of the call.
    fn call(
        mut self,
        callee: &Callee,
        args: &[TacId],
        dst: Option<TacId>,
        body: &mut Vec<TacId>,
    ) {
        for (arg, param) in args.iter().zip(&callee.params) {
            let dst = self.operand(*param);
            let copy = Op::Copy { src: *arg, dst };
            body.push(self.tac.alloc(Tac::Op(copy)));
        }

        let end = self.tac.new_label();
        for id in &callee.body {
            match self.tac[*id].clone() {
                Tac::Meta(Meta::Label(_)) => body.push(self.label(*id)),
                Tac::Op(Op::Return(ty, value)) => {
                    // The one at the end of a function can have another type, if
                    // it's only there in case nothing was returned.
                    if let (Some(src), Some(dst)) = (value, dst)
                        && is_unqualified_match(&ty, &callee.return_ty)
                    {
                        let src = self.operand(src);
                        let copy = Op::Copy { src, dst };
                        body.push(self.tac.alloc(Tac::Op(copy)));
                    }
                    body.push(self.tac.alloc(Tac::Op(Op::Jump(end))));
                }
                Tac::Op(mut op) => {
                    op.update_operands(|id| *id = self.operand(*id));
                    for label in op.jump_labels_mut() {
                        *label = self.label(*label);
                    }
                    body.push(self.tac.alloc(Tac::Op(op)));
                }
                _ => body.push(*id),
            }
        }
        body.push(end);
    }
}

struct Inliner<'a> {
    tac: &'a mut TacArena,
    // Only those which have already had what they call inlined.
    callees: HashMap<String, Callee>,
    // How many times each name is used.
    nr_uses: HashMap<String, usize>,
    nr_copies: usize,
}

impl Inliner<'_> {
    // Inlines what a function calls, and gives the alignment it needs then.
    fn inline_calls(
        &mut self,
        body: &mut Vec<TacId>,
        mut alignment: usize,
    ) -> usize {
        for id in std::mem::take(body) {
            if let Some(Op::Call {
                ty,
                func,
                args,
                dst,
                ..
            }) = self.tac.op(id)
                && let Some(name) = called_name(self.tac, *func)
                && let Some(callee) = self.callees.get(name)
                && callee.is_match(self.tac, args, ty)
            {
                let (args, dst) = (args.clone(), *dst);
                let copier = Copier {
                    tac: self.tac,
                    idx: self.nr_copies,
                    operands: HashMap::new(),
                    labels: HashMap::new(),
                };
                copier.call(callee, &args, dst, body);
                self.nr_copies += 1;
                alignment = alignment.max(callee.alignment);
            } else {
                body.push(id);
            }
        }

        alignment
    }

    fn can_inline(&self, id: TacId) -> bool {
        let Tac::Object(Object::Function {
            name,
            global,
            inlining,
            tac: body,
            ..
        }) = &self.tac[id]
        else {
            unreachable!()
        };

        let max_size = if !global && self.nr_uses.get(name) == Some(&1) {
            MAX_ONLY_CALL_SIZE
        } else if *inlining == Inlining::Preferred {
            MAX_INLINE_SIZE
        } else {
            MAX_SIZE
        };

        // Only returning gives back the stack which an array uses.
        let needs_frame =
            |op: &Op| matches!(op, Op::VaStart { .. } | Op::GetStack { .. });
        *inlining != Inlining::Never
            && size(self.tac, body) <= max_size
            && stack_size(self.tac, body) <= MAX_STACK_SIZE
            && !self.tac.ops(body).any(needs_frame)
            && !called_names(self.tac, body).any(|called| called == name)
    }

    fn function(&mut self, id: TacId) {
        let Tac::Object(Object::Function { tac, alignment, .. }) =
            &mut self.tac.arena[id.0]
        else {
            unreachable!()
        };
        let (mut body, alignment) = (std::mem::take(tac), *alignment);
        let new_alignment = self.inline_calls(&mut body, alignment);
        if let Tac::Object(Object::Function { tac, alignment, .. }) =
            &mut self.tac.arena[id.0]
        {
            *tac = body;
            *alignment = new_alignment;
        }

        if self.can_inline(id)
            && let Tac::Object(Object::Function {
                name,
                return_ty,
                alignment,
                params,
                tac,
                ..
            }) = &self.tac[id]
        {
            let callee = Callee {
                params: params.clone(),
                body: tac.clone(),
                return_ty: return_ty.clone(),
                alignment: *alignment,
            };
            self.callees.insert(name.clone(), callee);
        }
    }
}

pub fn run(stage: &mut AirStage) {
    let tac = &mut stage.tac;
    let order = callees_first(tac);

    let mut nr_uses = HashMap::new();
    for id in &tac.top_level {
        for name in unused::references(tac, *id) {
            *nr_uses.entry(name.to_string()).or_insert(0) += 1;
        }
    }

    let mut inliner = Inliner {
        tac,
        callees: HashMap::new(),
        nr_uses,
        nr_copies: 0,
    };
    for id in order {
        inliner.function(id);
    }

    unused::remove(tac);
}
