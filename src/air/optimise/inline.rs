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

use super::{is_interchangeable, unused};
use crate::air::cfg;
use crate::air::*;
use crate::flow;
use crate::symtab::Inlining;

// The most instructions which a function can have, not counting those which are
// likely to go away.
const MAX_SIZE: usize = 8;
// The same with --inline-longer-functions.
const MAX_LONGER_SIZE: usize = 16;
// For a function which is declared inline, or a call in a loop. SQLite is hardly any
// faster with more, but it's larger.
const MAX_PREFERRED_SIZE: usize = 60;
// For a function which isn't needed afterwards.
const MAX_ONLY_CALL_SIZE: usize = 200;

// A function which calls itself can have copies of itself put in it this many times,
// each going a level further, if it doesn't get larger than this.
const MAX_ROUNDS: usize = 2;
const MAX_RECURSIVE_SIZE: usize = 100;

// The most bytes which its variables can take up on the stack.
const MAX_STACK_SIZE: usize = 128;

impl Function {
    // Without a prototype, a call might not match the function.
    fn is_match(
        &self,
        air: &AirArena,
        args: &[AirId],
        dst: Option<AirId>,
    ) -> bool {
        args.len() == self.params.len()
            && args.iter().zip(&self.params).all(|(arg, param)| {
                is_interchangeable(
                    &air.operand_type(*arg),
                    &air.operand_type(*param),
                )
            })
            && is_unqualified_match(&air.returned_type(dst), &self.return_ty)
    }
}

pub fn called_name(air: &AirArena, func: AirId) -> Option<&str> {
    match &air[func] {
        Air::Operand(Operand::Sym(ty, name)) if is_function_type(ty) => {
            Some(name)
        }
        _ => None,
    }
}

fn called_names<'a>(
    air: &'a AirArena,
    body: &[AirId],
) -> impl Iterator<Item = &'a str> {
    air.ops(body).filter_map(|op| match op {
        Op::Call { func, .. } => called_name(air, *func),
        _ => None,
    })
}

// About how many instructions a function takes, including passing arguments.
fn size(air: &AirArena, body: &[AirId]) -> usize {
    air.ops(body)
        .map(|op| match op {
            Op::Copy { .. } | Op::Jump(_) | Op::Return(..) => 0,
            Op::Call { args, .. } => 1 + args.len(),
            _ => 1,
        })
        .sum()
}

// How much of the stack is needed by the variables which can't be in registers.
fn stack_size(air: &AirArena, body: &[AirId]) -> usize {
    let objects: HashMap<&str, usize> = air
        .ops(body)
        .flat_map(|op| op.operands())
        .filter_map(|id| match &air[id] {
            Air::Operand(Operand::Pseudo { ty, name, .. })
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

// The place of each function in the program, with each after those it calls, other than
// when they call each other.
fn callees_first(air: &AirArena) -> Vec<usize> {
    let functions: HashMap<&str, usize> = air
        .objects
        .iter()
        .enumerate()
        .filter_map(|(idx, object)| match object {
            Object::Function(function) => Some((function.name.as_str(), idx)),
            Object::Data(_) => None,
        })
        .collect();

    let mut order = Vec::new();
    let mut visited = HashSet::new();
    // Each function, and whether those it calls have been visited.
    let mut pending: Vec<(usize, bool)> = (0..air.objects.len())
        .rev()
        .map(|idx| (idx, false))
        .collect();

    while let Some((idx, is_done)) = pending.pop() {
        let Object::Function(function) = &air.objects[idx] else {
            continue;
        };
        if is_done {
            order.push(idx);
        } else if visited.insert(idx) {
            pending.push((idx, true));
            pending.extend(
                called_names(air, &function.body)
                    .filter_map(|name| functions.get(name))
                    .map(|idx| (*idx, false)),
            );
        }
    }

    order
}

// Makes a copy of a function, with variables and labels of its own.
struct Copier<'a> {
    air: &'a mut AirArena,
    // What this copy's variables have after their names.
    idx: usize,
    operands: HashMap<AirId, AirId>,
    labels: HashMap<LabelId, LabelId>,
}

impl Copier<'_> {
    fn operand(&mut self, id: AirId) -> AirId {
        let Air::Operand(Operand::Pseudo {
            ty,
            name,
            alignment,
        }) = &self.air[id]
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
        let copy = self.air.new_operand(copy);
        self.operands.insert(id, copy);
        copy
    }

    fn label(&mut self, label: LabelId) -> LabelId {
        *self
            .labels
            .entry(label)
            .or_insert_with(|| self.air.new_label())
    }

    // Emits what a call does, instead of the call.
    fn call(
        mut self,
        callee: &Function,
        args: &[AirId],
        dst: Option<AirId>,
        body: &mut Vec<AirId>,
    ) {
        for (arg, param) in args.iter().zip(&callee.params) {
            let dst = self.operand(*param);
            let copy = Op::Copy { src: *arg, dst };
            body.push(self.air.new_op(copy));
        }

        let end = self.air.new_label();
        for id in &callee.body {
            match self.air[*id].clone() {
                Air::Meta(Meta::Label(label)) => {
                    let label = self.label(label);
                    body.push(self.air.place_label(label));
                }
                Air::Op(Op::Return(value)) => {
                    // The one at the end of a function can have another type, if
                    // it's only there in case nothing was returned.
                    if let (Some(src), Some(dst)) = (value, dst)
                        && is_interchangeable(
                            &self.air.operand_type(src),
                            &callee.return_ty,
                        )
                    {
                        let src = self.operand(src);
                        let copy = Op::Copy { src, dst };
                        body.push(self.air.new_op(copy));
                    }
                    body.push(self.air.new_op(Op::Jump(end)));
                }
                Air::Op(mut op) => {
                    op.update_operands(|id| *id = self.operand(*id));
                    for label in op.jump_labels_mut() {
                        *label = self.label(*label);
                    }
                    body.push(self.air.new_op(op));
                }
                _ => body.push(*id),
            }
        }
        body.push(self.air.place_label(end));
    }
}

// A function which can be inlined, if it's short enough for where it's called.
struct Callee {
    function: Function,
    size: usize,
}

struct Inliner<'a> {
    air: &'a mut AirArena,
    // Only those which have already had what they call inlined.
    callees: HashMap<String, Callee>,
    // How many times each name is used.
    nr_uses: HashMap<String, usize>,
    nr_copies: usize,
    with_longer: bool,
    // Whether a global function could be replaced when the program is loaded.
    is_replaceable: bool,
}

impl Inliner<'_> {
    // The function to use a copy of instead of a call, if there is one.
    fn callee(&self, id: AirId, is_in_loop: bool) -> Option<&Function> {
        let Some(Op::Call {
            func, args, dst, ..
        }) = self.air.op(id)
        else {
            return None;
        };
        let Callee { function, size } =
            self.callees.get(called_name(self.air, *func)?)?;
        let is_short = *size <= self.max_size(function, is_in_loop);

        (is_short && function.is_match(self.air, args, *dst))
            .then_some(function)
    }

    // Inlines what a function calls, and gives the alignment it needs then.
    fn inline_calls(
        &mut self,
        body: &mut Vec<AirId>,
        mut alignment: usize,
    ) -> usize {
        if !called_names(self.air, body)
            .any(|name| self.callees.contains_key(name))
        {
            return alignment;
        }

        let blocks = cfg::build(self.air, body);
        let loops = flow::find_loops(&blocks);
        let old_body = std::mem::take(body);

        for (idx, block) in blocks.into_iter().enumerate() {
            let is_in_loop = loops.iter().any(|each| each.blocks.contains(idx));
            for id in &old_body[block.ops] {
                let Some(callee) = self.callee(*id, is_in_loop).cloned() else {
                    body.push(*id);
                    continue;
                };
                let Some(Op::Call { args, dst, .. }) = self.air.op(*id) else {
                    unreachable!()
                };
                let (args, dst) = (args.clone(), *dst);
                let copier = Copier {
                    air: self.air,
                    idx: self.nr_copies,
                    operands: HashMap::new(),
                    labels: HashMap::new(),
                };
                copier.call(&callee, &args, dst, body);
                self.nr_copies += 1;
                alignment = alignment.max(callee.alignment);
            }
        }

        alignment
    }

    fn max_size(&self, function: &Function, is_in_loop: bool) -> usize {
        let is_only_call = function.visibility == Visibility::File
            && self.nr_uses.get(&function.name) == Some(&1);
        if is_only_call {
            MAX_ONLY_CALL_SIZE
        } else if function.inlining == Inlining::Preferred
            || (is_in_loop && self.with_longer)
        {
            MAX_PREFERRED_SIZE
        } else if self.with_longer {
            MAX_LONGER_SIZE
        } else {
            MAX_SIZE
        }
    }

    // Whether a function can be inlined, however short it is.
    fn can_inline(&self, function: &Function) -> bool {
        // Only returning gives back the stack which an array uses.
        let needs_frame =
            |op: &Op| matches!(op, Op::VaStart { .. } | Op::GetStack { .. });
        // Every version of an inline function should do the same.
        let could_differ = self.is_replaceable
            && function.visibility != Visibility::File
            && function.inlining != Inlining::Preferred;
        function.inlining != Inlining::Never
            && !could_differ
            && stack_size(self.air, &function.body) <= MAX_STACK_SIZE
            && !self.air.ops(&function.body).any(needs_frame)
    }

    // Replaces a function's calls to itself with copies of how it was to begin with.
    fn inline_recursion(&mut self, function: &mut Function) {
        // Every copy would have its own, which could use up the stack.
        if stack_size(self.air, &function.body) > 0 {
            return;
        }

        let name = function.name.clone();
        let old_size = size(self.air, &function.body);
        // The size is checked here, instead of for each call.
        let callee = Callee {
            size: 0,
            function: function.clone(),
        };
        self.callees.insert(name.clone(), callee);

        for _ in 0..MAX_ROUNDS {
            let nr_calls = called_names(self.air, &function.body)
                .filter(|called| *called == name)
                .count();
            let new_size = size(self.air, &function.body) + nr_calls * old_size;
            if new_size > MAX_RECURSIVE_SIZE {
                break;
            }
            self.inline_calls(&mut function.body, function.alignment);
        }
        self.callees.remove(&name);
    }

    fn function(&mut self, mut function: Function) -> Function {
        function.alignment =
            self.inline_calls(&mut function.body, function.alignment);

        if self.can_inline(&function) {
            let name = function.name.clone();
            let is_recursive = called_names(self.air, &function.body)
                .any(|called| called == name);
            if is_recursive {
                if self.with_longer {
                    self.inline_recursion(&mut function);
                }
            } else {
                let callee = Callee {
                    size: size(self.air, &function.body),
                    function: function.clone(),
                };
                self.callees.insert(name, callee);
            }
        }
        function
    }
}

// Only the shortest functions are inlined, unless longer ones are wanted too.
pub fn run(air: &mut AirArena, with_longer: bool, is_replaceable: bool) {
    let order = callees_first(air);

    let mut nr_uses = HashMap::new();
    for object in &air.objects {
        for name in unused::references(air, object) {
            *nr_uses.entry(name.to_string()).or_insert(0) += 1;
        }
    }

    let mut inliner = Inliner {
        air,
        callees: HashMap::new(),
        nr_uses,
        nr_copies: 0,
        with_longer,
        is_replaceable,
    };
    for idx in order {
        if let Object::Function(function) = inliner.air.objects[idx].clone() {
            let function = inliner.function(function);
            inliner.air.objects[idx] = Object::Function(function);
        }
    }

    unused::remove(air);
}
