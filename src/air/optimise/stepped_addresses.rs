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

use std::collections::HashMap;

use super::constant_folding::int_constant;
use super::{VarId, Vars, is_volatile_access};
use crate::air::cfg::{self, Block};
use crate::air::tac::*;
use crate::ast::BinaryOp;
use crate::flow::{self, Loop};
use crate::types::*;

// A variable which changes by the same amount each time round a loop.
struct Counter {
    var: VarId,
    // What it is the first time.
    start: TacId,
    step: i64,
}

struct Stepper<'a> {
    tac: &'a mut TacArena,
    vars: &'a Vars,
    blocks: &'a [Block],
    // What's in each block now.
    contents: Vec<Vec<TacId>>,
    // The block and instruction which set each value.
    set_by: Vec<Option<(usize, TacId)>>,
}

impl Stepper<'_> {
    fn is_from_loop(&self, var: VarId, each: &Loop) -> bool {
        self.set_by[var].is_some_and(|(idx, _)| each.blocks.contains(idx))
    }

    fn setter(&self, var: VarId) -> Option<&Op> {
        self.set_by[var].and_then(|(_, id)| self.tac.op(id))
    }

    // What a value is a copy of, as those for a phi are kept.
    fn copied(&self, mut id: TacId) -> TacId {
        while let Some(var) = self.vars.value(id)
            && let Some(Op::Copy { src, .. }) = self.setter(var)
        {
            id = *src;
        }
        id
    }

    fn find_counters(&self, each: &Loop) -> Vec<Counter> {
        self.tac
            .ops(&self.contents[each.first])
            .filter_map(|op| self.as_counter(op, each))
            .collect()
    }

    // Only a signed number can be relied on not to wrap around.
    fn as_counter(&self, op: &Op, each: &Loop) -> Option<Counter> {
        let Op::Phi { srcs, dst } = op else {
            return None;
        };
        let var = self.vars.value(*dst)?;
        let ty = self.tac.operand_type(*dst);
        let [(_, a), (_, b)] = srcs[..] else {
            return None;
        };
        let is_next = |id: TacId| {
            self.vars
                .value(id)
                .is_some_and(|var| self.is_from_loop(var, each))
        };
        let (start, next) = match (is_next(a), is_next(b)) {
            (false, true) => (a, b),
            (true, false) => (b, a),
            _ => return None,
        };
        if !is_signed(&ty) || is_fp_type(&ty) || is_in_parts(&ty) {
            return None;
        }

        let Op::Binary {
            op, ty, lhs, rhs, ..
        } = self.setter(self.vars.value(self.copied(next))?)?
        else {
            return None;
        };
        let step = int_constant(self.tac, *rhs)? as i64;
        let step = match op {
            BinaryOp::Add => step,
            BinaryOp::Subtract => step.checked_neg()?,
            _ => return None,
        };
        (is_signed(ty) && self.vars.value(*lhs) == Some(var))
            .then_some(Counter { var, start, step })
    }

    // How much something changes by each time round, if that's always the same.
    fn step(&self, id: TacId, counter: &Counter, each: &Loop) -> Option<i64> {
        let Some(var) = self.vars.get(id) else {
            return Some(0);
        };
        if var == counter.var {
            return Some(counter.step);
        }
        if !self.vars.values.contains(var) {
            return None;
        }
        if !self.is_from_loop(var, each) {
            return Some(0);
        }

        let step = |id: TacId| self.step(id, counter, each);
        match self.setter(var)? {
            Op::GetAddr { .. } => Some(0),
            Op::Unary {
                op: UnaryOp::SignExt,
                src,
                ..
            } => step(*src),
            Op::Binary {
                op, ty, lhs, rhs, ..
            } if is_signed(ty) && !is_fp_type(ty) => {
                let value = int_constant(self.tac, *rhs);
                match (op, value) {
                    (BinaryOp::Add, _) => step(*lhs)?.checked_add(step(*rhs)?),
                    (BinaryOp::Subtract, _) => {
                        step(*lhs)?.checked_sub(step(*rhs)?)
                    }
                    (BinaryOp::Multiply, Some(value)) => {
                        step(*lhs)?.checked_mul(value as i64)
                    }
                    (BinaryOp::LeftShift, Some(count @ 0..32)) => {
                        step(*lhs)?.checked_mul(1 << count)
                    }
                    _ => None,
                }
            }
            Op::AddPtr {
                lhs, rhs, scale, ..
            } => {
                let distance = step(*rhs)?.checked_mul(*scale as i64)?;
                step(*lhs)?.checked_add(distance)
            }
            _ => None,
        }
    }

    // Whether working something out needs a multiplication each time round.
    fn multiplies(&self, id: TacId, each: &Loop) -> bool {
        let Some(var) = self.vars.value(id) else {
            return false;
        };
        if !self.is_from_loop(var, each) {
            return false;
        }

        match self.setter(var) {
            Some(Op::Binary { op, lhs, rhs, .. }) => {
                *op == BinaryOp::Multiply
                    || self.multiplies(*lhs, each)
                    || self.multiplies(*rhs, each)
            }
            Some(Op::AddPtr {
                lhs, rhs, scale, ..
            }) => {
                !matches!(scale, 1 | 2 | 4 | 8)
                    && int_constant(self.tac, *rhs).is_none()
                    || self.multiplies(*lhs, each)
                    || self.multiplies(*rhs, each)
            }
            Some(Op::Unary { src, .. }) => self.multiplies(*src, each),
            _ => false,
        }
    }

    fn new_var(&mut self, ty: &TypeRef) -> TacId {
        let name = format!(".stepped.{}", self.tac.arena.len());
        let var = Operand::pseudo(unqualified_type(ty), name);
        self.tac.alloc(Tac::Operand(var))
    }

    // Copies whatever works something out, using what the counter starts as.
    fn copy_start(
        &mut self,
        id: TacId,
        counter: &Counter,
        each: &Loop,
        copies: &mut HashMap<VarId, TacId>,
        ops: &mut Vec<TacId>,
    ) -> TacId {
        let Some(var) = self.vars.get(id) else {
            return id;
        };
        if var == counter.var {
            return counter.start;
        }
        if !self.is_from_loop(var, each) {
            return id;
        }
        if let Some(copy) = copies.get(&var) {
            return *copy;
        }

        let mut op = self.setter(var).unwrap().clone();
        for src in op.sources_mut() {
            *src = self.copy_start(*src, counter, each, copies, ops);
        }
        let dst = self.new_var(&self.tac.operand_type(id));
        *op.target_mut().unwrap() = dst;
        ops.push(self.tac.alloc(Tac::Op(op)));
        copies.insert(var, dst);
        dst
    }

    fn step_addresses(&mut self, each: &Loop) -> bool {
        let Some(before) = cfg::block_before(self.blocks, each) else {
            return false;
        };
        let mut ends = self.blocks[each.first]
            .preds
            .iter()
            .copied()
            .filter(|pred| each.blocks.contains(*pred));
        let (Some(end), None) = (ends.next(), ends.next()) else {
            return false;
        };
        // It might not end with a jump any more, if there's a loop after it which has
        // been changed.
        let has_jump = self.contents[end]
            .last()
            .is_some_and(|id| !cfg::jump_targets(self.tac, *id).is_empty());
        if !has_jump
            || !cfg::can_insert_between(
                self.tac,
                self.blocks,
                &self.contents,
                before,
                each.first,
            )
        {
            return false;
        }

        let mut starts = Vec::new();
        let mut steps = Vec::new();
        for counter in self.find_counters(each) {
            for (id, dst, step) in self.find_addresses(&counter, each) {
                let ptr = self.new_var(&self.tac.operand_type(dst));
                let start = self.copy_start(
                    dst,
                    &counter,
                    each,
                    &mut HashMap::new(),
                    &mut starts,
                );
                let copy = Op::Copy {
                    src: start,
                    dst: ptr,
                };
                starts.push(self.tac.alloc(Tac::Op(copy)));

                let rhs = self.tac.alloc(Tac::Operand(Operand::Integer {
                    ty: long_type(true),
                    value: step as u64,
                }));
                steps.push(self.tac.alloc(Tac::Op(Op::AddPtr {
                    lhs: ptr,
                    rhs,
                    scale: 1,
                    dst: ptr,
                })));
                self.tac.arena[id.0] = Tac::Op(Op::Copy { src: ptr, dst });
            }
        }
        if steps.is_empty() {
            return false;
        }

        // A comparison has to stay next to the jump which uses it.
        let nr_last = self.contents[end]
            .iter()
            .rev()
            .take_while(|id| {
                self.tac.op(**id).is_some_and(|op| {
                    op.is_comparison() || !op.jump_labels().is_empty()
                })
            })
            .count();
        let pos = self.contents[end].len() - nr_last;
        self.contents[end].splice(pos..pos, steps);
        cfg::insert_between(
            self.tac,
            self.blocks,
            &mut self.contents,
            before,
            each.first,
            starts,
        );
        true
    }

    // Finds the addresses which need a multiplication, and are worked out every time
    // round. If one is made from another then it's the last which is used, unless
    // it's only a fixed distance away. Going too far
    // from what it points into can make a pointer useless.
    fn find_addresses(
        &self,
        counter: &Counter,
        each: &Loop,
    ) -> Vec<(TacId, TacId, i64)> {
        let mut found: Vec<(TacId, TacId, i64)> = Vec::new();

        for idx in each.always_run.iter() {
            for id in &self.contents[idx] {
                let Some(op @ Op::AddPtr { lhs, rhs, dst, .. }) =
                    self.tac.op(*id)
                else {
                    continue;
                };
                if is_volatile_access(self.tac, op)
                    || self.vars.value(*dst).is_none()
                    || int_constant(self.tac, *rhs).is_some()
                {
                    continue;
                }
                let is_part = |(_, other, _): &(TacId, TacId, i64)| {
                    self.vars.get(*other) == self.vars.get(*lhs)
                };
                if let Some(step) = self.step(*dst, counter, each)
                    && step != 0
                    && self.multiplies(*dst, each)
                {
                    found.retain(|other| !is_part(other));
                    found.push((*id, *dst, step));
                }
            }
        }
        found
    }
}

// Keeps a pointer which moves on each time round a loop, rather than multiplying to
// find where it should be. SSA form has to be built again if this changes anything.
pub fn run(tac: &mut TacArena, body: &mut Vec<TacId>, vars: &Vars) -> bool {
    let blocks = cfg::build(tac, body);
    let mut loops = flow::find_loops(&blocks);
    loops.sort_by_key(|each| each.blocks.iter().count());

    let contents: Vec<Vec<TacId>> = blocks
        .iter()
        .map(|block| body[block.ops.clone()].to_vec())
        .collect();
    let mut set_by = vec![None; vars.len()];
    for (idx, ops) in contents.iter().enumerate() {
        for id in ops {
            let dst = tac.op(*id).and_then(|op| op.target());
            if let Some(var) = dst.and_then(|dst| vars.value(dst)) {
                set_by[var] = Some((idx, *id));
            }
        }
    }

    let mut stepper = Stepper {
        tac,
        vars,
        blocks: &blocks,
        contents,
        set_by,
    };
    let mut changed = false;
    for each in &loops {
        changed |= stepper.step_addresses(each);
    }
    if changed {
        *body = stepper.contents.concat();
    }
    changed
}
