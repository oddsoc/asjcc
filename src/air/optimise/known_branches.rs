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

use std::cmp::Ordering;
use std::collections::HashMap;

use super::constant_folding::{
    Folded, extend, fold, int_constant, new_operand,
};
use super::copy_propagation::Value;
use super::{VarId, Vars};
use crate::air::cfg::{self, Block};
use crate::air::tac::*;
use crate::ast::BinaryOp;
use crate::flow;
use crate::types::*;

// The ways round that two values could be, with a bit for each.
type Orders = u8;

const LESS: Orders = 1;
const EQUAL: Orders = 2;
const GREATER: Orders = 4;
const DIFFERENT: Orders = LESS | GREATER;
const ANY: Orders = LESS | EQUAL | GREATER;

// Says how an integer or a pointer compares with something else.
#[derive(Clone, Copy)]
struct Fact {
    lhs: VarId,
    rhs: Value,
    signed: bool,
    orders: Orders,
}

impl Fact {
    fn new(
        tac: &TacArena,
        vars: &Vars,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
    ) -> Option<Self> {
        if is_fp_type(ty) || is_in_parts(ty) {
            return None;
        }

        // The operands can have different signs from the comparison.
        let signed = is_signed(ty);
        let value = |id: TacId| match int_constant(tac, id) {
            Some(value) => {
                Some(Value::Const(extend(value, size_of(ty), signed)))
            }
            None => vars.value(id).map(Value::Var),
        };
        let orders = [
            (LESS, Ordering::Less),
            (EQUAL, Ordering::Equal),
            (GREATER, Ordering::Greater),
        ]
        .into_iter()
        .filter(|(_, order)| op.is_true(Some(*order)))
        .fold(0, |orders, (order, _)| orders | order);

        // Anything constant goes on the right.
        let (lhs, rhs, orders) = match (value(lhs)?, value(rhs)?) {
            (Value::Var(lhs), Value::Var(rhs)) if lhs > rhs => {
                (rhs, Value::Var(lhs), swap(orders))
            }
            (Value::Var(lhs), rhs) => (lhs, rhs, orders),
            (lhs, Value::Var(rhs)) => (rhs, lhs, swap(orders)),
            _ => return None,
        };
        Some(Self {
            lhs,
            rhs,
            signed,
            orders,
        })
    }

    fn opposite(self) -> Self {
        Self {
            orders: ANY & !self.orders,
            ..self
        }
    }

    // Which ways round the two sides of a test could be, if this is true.
    fn orders_for(&self, test: &Self) -> Orders {
        if self.lhs != test.lhs {
            return ANY;
        }
        if self.signed != test.signed {
            // Only being equal means the same for both.
            let is_same = self.rhs == test.rhs
                && matches!(self.orders, EQUAL | DIFFERENT);
            return if is_same { self.orders } else { ANY };
        }

        match (self.rhs, test.rhs) {
            (a, b) if a == b => self.orders,
            (Value::Const(a), Value::Const(b)) => {
                let order = if self.signed {
                    (a as i64).cmp(&(b as i64))
                } else {
                    a.cmp(&b)
                };
                match order {
                    Ordering::Less if self.orders & GREATER == 0 => LESS,
                    Ordering::Greater if self.orders & LESS == 0 => GREATER,
                    _ => ANY,
                }
            }
            _ => ANY,
        }
    }
}

fn swap(orders: Orders) -> Orders {
    match orders & DIFFERENT {
        LESS => orders & EQUAL | GREATER,
        GREATER => orders & EQUAL | LESS,
        _ => orders,
    }
}

// What's known on the way into each block.
struct Facts<'a> {
    vars: &'a Vars,
    // The instruction which sets each value.
    set_by: Vec<Option<TacId>>,
    idoms: Vec<usize>,
    // What has to be true to go from the block before to this one.
    entering: Vec<Option<Fact>>,
}

impl<'a> Facts<'a> {
    fn new(
        tac: &TacArena,
        body: &[TacId],
        vars: &'a Vars,
        blocks: &[Block],
    ) -> Self {
        let mut set_by = vec![None; vars.len()];
        for id in body {
            let dst = tac.op(*id).and_then(|op| op.target());
            if let Some(var) = dst.and_then(|dst| vars.value(dst)) {
                set_by[var] = Some(*id);
            }
        }

        let mut facts = Self {
            vars,
            set_by,
            idoms: cfg::immediate_dominators(blocks),
            entering: Vec::new(),
        };
        facts.entering = (0..blocks.len())
            .map(|idx| facts.find_entering(tac, body, blocks, idx))
            .collect();
        facts
    }

    fn find_entering(
        &self,
        tac: &TacArena,
        body: &[TacId],
        blocks: &[Block],
        idx: usize,
    ) -> Option<Fact> {
        let [pred] = blocks[idx].preds[..] else {
            return None;
        };
        let Op::JumpIf { expr, when, label } =
            tac.op(body[blocks[pred].ops.end - 1])?
        else {
            return None;
        };
        // The function starts at the first block, without going through another.
        if idx == 0 || blocks[pred].succs.len() != 2 {
            return None;
        }

        let fact = self.test(tac, *expr)?;
        let is_jump =
            tac.label(body[blocks[idx].ops.start]) == tac.label(*label);
        Some(if is_jump == *when {
            fact
        } else {
            fact.opposite()
        })
    }

    // What it means for a value not to be zero.
    fn test(&self, tac: &TacArena, id: TacId) -> Option<Fact> {
        let var = self.vars.value(id)?;
        let op = self.set_by[var].and_then(|id| tac.op(id));

        match op {
            Some(op) if op.is_comparison() => self.comparison(tac, op),
            _ => {
                let ty = tac.operand_type(id);
                (!is_fp_type(&ty) && !is_in_parts(&ty)).then_some(Fact {
                    lhs: var,
                    rhs: Value::Const(0),
                    signed: is_signed(&ty),
                    orders: DIFFERENT,
                })
            }
        }
    }

    // What it means for a comparison to be true.
    fn comparison(&self, tac: &TacArena, op: &Op) -> Option<Fact> {
        match op {
            Op::Unary {
                op: UnaryOp::Not,
                src,
                ..
            } => self.test(tac, *src).map(Fact::opposite),
            Op::Binary {
                op, ty, lhs, rhs, ..
            } if op.is_comparison() => {
                Fact::new(tac, self.vars, *op, ty, *lhs, *rhs)
            }
            _ => None,
        }
    }

    // Whether something is always true or always false in a block.
    fn answer(&self, mut idx: usize, test: Fact) -> Option<bool> {
        let mut orders = match test.rhs {
            Value::Const(0) if !test.signed => EQUAL | GREATER,
            _ => ANY,
        };

        loop {
            if let Some(fact) = &self.entering[idx] {
                orders &= fact.orders_for(&test);
            }
            if orders & !test.orders == 0 {
                return Some(true);
            }
            if orders & test.orders == 0 {
                return Some(false);
            }
            if idx == self.idoms[idx] {
                return None;
            }
            idx = self.idoms[idx];
        }
    }
}

// Answers tests using those which always come before them.
fn answer_tests(
    tac: &mut TacArena,
    body: &[TacId],
    vars: &Vars,
    blocks: &[Block],
) -> bool {
    let facts = Facts::new(tac, body, vars, blocks);
    let mut changed = false;

    for (idx, block) in blocks.iter().enumerate() {
        for id in &body[block.ops.clone()] {
            let Some(op) = tac.op(*id) else {
                continue;
            };
            let test = match op {
                Op::JumpIf { expr, .. } => facts.test(tac, *expr),
                _ => facts.comparison(tac, op),
            };
            let Some(answer) = test.and_then(|test| facts.answer(idx, test))
            else {
                continue;
            };

            let src = tac.alloc(Tac::Operand(Operand::Integer {
                ty: int_type(true),
                value: answer as u64,
            }));
            match tac.op_mut(*id).unwrap() {
                Op::JumpIf { expr, .. } => *expr = src,
                op => {
                    let dst = op.target().unwrap();
                    *op = Op::Copy { src, dst };
                }
            }
            changed = true;
        }
    }
    changed
}

struct Skipper<'a> {
    tac: &'a mut TacArena,
    vars: &'a Vars,
    // The constants which values are set to, as those for a phi are kept in
    // variables.
    constants: HashMap<VarId, TacId>,
    // What's in each block now.
    contents: Vec<Vec<TacId>>,
}

impl Skipper<'_> {
    // Where a block would jump to if its phi gave a constant, or nothing if it
    // would carry on. It has to do nothing else.
    fn find_target(
        &mut self,
        ops: &[TacId],
        dst: TacId,
        value: TacId,
    ) -> Option<Option<TacId>> {
        let mut known = vec![(self.vars.value(dst)?, value)];

        for id in ops {
            let mut op = self.tac.op(*id)?.clone();
            for src in op.sources_mut() {
                let var = self.vars.get(*src);
                if let Some((_, value)) =
                    known.iter().find(|(known, _)| Some(*known) == var)
                {
                    *src = *value;
                }
            }

            let value = match (fold(self.tac, &op), &op) {
                (Folded::Jump(target), _) => return Some(target),
                (Folded::Value(value), _) => {
                    let ty = self.tac.operand_type(op.target()?);
                    new_operand(self.tac, value, ty)
                }
                (Folded::No, Op::Copy { src, .. })
                    if self.vars.get(*src).is_none() =>
                {
                    *src
                }
                _ => return None,
            };
            known.push((self.vars.value(op.target()?)?, value));
        }
        None
    }

    fn label_of(&self, idx: usize) -> Option<usize> {
        self.tac.label(*self.contents[idx].first()?)
    }

    fn label_block(&mut self, idx: usize) -> TacId {
        if self.label_of(idx).is_none() {
            let label = self.tac.new_label();
            self.contents[idx].insert(0, label);
        }
        self.contents[idx][0]
    }

    // Goes from one block straight to another, rather than through the one which
    // is skipped.
    fn redirect(
        &mut self,
        from: usize,
        skipped: usize,
        to: usize,
    ) -> Option<()> {
        let last = *self.contents[from].last()?;
        let old = self.label_of(skipped);
        let old_targets = cfg::jump_targets(self.tac, last);
        let is_jump = old_targets.iter().any(|label| Some(*label) == old);
        let is_next = from + 1 == skipped
            && !matches!(
                self.tac.op(last),
                Some(Op::Jump(_) | Op::Switch { .. } | Op::Return(..))
            );
        if !is_jump && !is_next {
            return None;
        }

        // What follows needs the same values as it would have been given.
        let from_label = self.label_of(from).map(|_| self.contents[from][0]);
        let mut phis = Vec::new();
        for id in &self.contents[to] {
            if let Some(Op::Phi { srcs, dst }) = self.tac.op(*id) {
                // Falling through after a jump would be from another block.
                if is_next && !old_targets.is_empty() {
                    return None;
                }
                let is_from = |label: Option<usize>| {
                    srcs.iter()
                        .find(|(id, _)| self.tac.label(*id) == label)
                        .map(|(_, src)| *src)
                };
                if is_from(self.label_of(from)).is_some() {
                    return None;
                }
                let mut srcs = srcs.clone();
                srcs.push((from_label?, is_from(old)?));
                phis.push((*id, Op::Phi { srcs, dst: *dst }));
            }
        }
        for (id, phi) in phis {
            self.tac.arena[id.0] = Tac::Op(phi);
        }

        let target = self.label_block(to);
        if is_jump {
            let mut op = self.tac.op(last)?.clone();
            for label in op.jump_labels_mut() {
                if self.tac.label(*label) == old {
                    *label = target;
                }
            }
            self.tac.arena[last.0] = Tac::Op(op);
        }
        if is_next {
            let jump = self.tac.alloc(Tac::Op(Op::Jump(target)));
            self.contents[from].push(jump);
        }
        Some(())
    }

    // Skips a block which only jumps somewhere else.
    fn skip_jump(&mut self, idx: usize, preds: &[usize]) -> bool {
        let [_, jump] = self.contents[idx][..] else {
            return false;
        };
        let Some(Op::Jump(label)) = self.tac.op(jump) else {
            return false;
        };
        let label = self.tac.label(*label);
        let to =
            (0..self.contents.len()).find(|to| self.label_of(*to) == label);

        let mut changed = false;
        for from in preds {
            // One which would need another jump may as well keep this one.
            let is_after_test = from + 1 == idx
                && self.contents[*from].last().is_some_and(|id| {
                    !cfg::jump_targets(self.tac, *id).is_empty()
                });
            if let Some(to) = to
                && to != idx
                && !is_after_test
            {
                changed |= self.redirect(*from, idx, to).is_some();
            }
        }
        changed
    }

    // Finds which blocks lead to one that only tests a constant they give it, and
    // makes them jump to where that would.
    fn skip_test(&mut self, idx: usize) -> bool {
        let ops = self.contents[idx].clone();
        let [_, phi, rest @ ..] = &ops[..] else {
            return false;
        };
        let Some(Op::Phi { srcs, dst }) = self.tac.op(*phi).cloned() else {
            return false;
        };
        let blocks: Vec<Option<usize>> = (0..self.contents.len())
            .map(|idx| self.label_of(idx))
            .collect();
        let find = |label: Option<usize>| {
            label.and_then(|_| blocks.iter().position(|each| *each == label))
        };

        let mut changed = false;
        for (from, src) in srcs {
            let value = match self.vars.get(src) {
                Some(var) => self.constants.get(&var).copied(),
                None => Some(src),
            };
            let Some(target) =
                value.and_then(|value| self.find_target(rest, dst, value))
            else {
                continue;
            };
            let to = match target {
                Some(label) => find(self.tac.label(label)),
                None => Some(idx + 1),
            };
            if let (Some(from), Some(to)) = (find(self.tac.label(from)), to)
                && to != idx
                && to < self.contents.len()
            {
                changed |= self.redirect(from, idx, to).is_some();
            }
        }
        changed
    }
}

// Skips tests of what the block before has just decided.
fn skip_tests(
    tac: &mut TacArena,
    body: &mut Vec<TacId>,
    vars: &Vars,
    blocks: &[Block],
) -> bool {
    // Jumping into the middle of a loop would make it harder to optimise, and
    // could go on for ever if that's how it already is.
    let Some(loops) = flow::find_all_loops(blocks) else {
        return false;
    };
    let is_first = |idx: usize| loops.iter().any(|each| each.first == idx);

    // Whether what a block sets is used by any other.
    let mut set_in = vec![None; vars.len()];
    for (idx, block) in blocks.iter().enumerate() {
        for op in tac.ops(&body[block.ops.clone()]) {
            if let Some(var) = op.target().and_then(|dst| vars.get(dst)) {
                set_in[var] = Some(idx);
            }
        }
    }
    let mut is_used_after = vec![false; blocks.len()];
    for (idx, block) in blocks.iter().enumerate() {
        for op in tac.ops(&body[block.ops.clone()]) {
            for var in op.sources().into_iter().filter_map(|id| vars.get(id)) {
                if let Some(setter) = set_in[var]
                    && setter != idx
                {
                    is_used_after[setter] = true;
                }
            }
        }
    }

    let constants = tac
        .ops(body)
        .filter_map(|op| match op {
            Op::Copy { src, dst } if vars.get(*src).is_none() => {
                Some((vars.value(*dst)?, *src))
            }
            _ => None,
        })
        .collect();
    let contents = blocks
        .iter()
        .map(|block| body[block.ops.clone()].to_vec())
        .collect();
    let mut skipper = Skipper {
        tac,
        vars,
        constants,
        contents,
    };
    let mut changed = false;
    for (idx, is_used_after) in is_used_after.into_iter().enumerate() {
        if !is_used_after && !is_first(idx) {
            changed |= skipper.skip_jump(idx, &blocks[idx].preds)
                || skipper.skip_test(idx);
        }
    }

    if changed {
        *body = skipper.contents.concat();
        cfg::remove_unreachable_blocks(tac, body);
    }
    changed
}

pub fn run(tac: &mut TacArena, body: &mut Vec<TacId>, vars: &Vars) -> bool {
    let blocks = cfg::build(tac, body);
    let changed = answer_tests(tac, body, vars, &blocks);
    skip_tests(tac, body, vars, &blocks) || changed
}
