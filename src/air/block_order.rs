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

// Puts the blocks of each function in the order that's guessed to be quickest. What's
// most likely to run next follows each block, so that getting there doesn't need a
// jump, and what's unlikely to run at all goes at the end, out of the way. Nothing
// says which way a branch goes, so this guesses from what's on each side of it, as
// GCC does without a profile.
//
// It's done after the phis have been removed, so that the blocks of copies which
// that can add are put in a good place too.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use crate::air::cfg::{self, Block};
use crate::air::ssa;
use crate::air::*;
use crate::ast::BinaryOp;
use crate::flow;

// How likely each kind of branch is to be taken. These are close to GCC's.
//
// Towards something which never returns, such as abort().
const NEVER: f64 = 0.005;
// Out of a loop. This is once in eight times round, which the register allocator
// guesses too.
const LOOP_EXIT: f64 = 0.125;
// Towards a return, rather than carrying on with what the function is for.
const RETURN: f64 = 0.35;
// That a pointer isn't null, or that two pointers are different.
const POINTER: f64 = 0.7;
// That two integers are different, unless one is zero.
const NOT_EQUAL: f64 = 0.66;
// That an integer isn't less than zero.
const POSITIVE: f64 = 0.64;

// How many times round a loop is guessed to go.
const LOOP_ROUNDS: f64 = 8.0;
// How much more a block is worth leaving where it is, after the one which can
// carry on into it, than moving it away and jumping to it and back. Without this
// it would be moved for anything less likely than half of the time. This keeps it
// unless it's less likely than about 30%.
const KEEP_IN_LINE: f64 = 2.5;
// How often a block can run, for each time the function does, to be counted as
// unlikely to run at all.
const COLD: f64 = 0.05;
// Stops many nested loops from making a number too large to work with.
const MAX_FREQUENCY: f64 = 1e30;

// Functions which don't return.
const NO_RETURN: [&str; 8] = [
    "abort",
    "exit",
    "_Exit",
    "quick_exit",
    "thrd_exit",
    "longjmp",
    "__assert_fail",
    "__stack_chk_fail",
];

// Whether something is one of those functions.
pub fn never_returns(air: &AirArena, func: AirId) -> bool {
    matches!(&air[func],
        Air::Operand(Operand::Sym(_, name))
            if NO_RETURN.contains(&name.as_str()))
}

// Combines two guesses of the chance of the same thing, which were made in
// different ways, as GCC does. Two which agree make it more certain.
fn combine(p: f64, q: f64) -> f64 {
    p * q / (p * q + (1.0 - p) * (1.0 - q))
}

fn is_zero(air: &AirArena, id: AirId) -> bool {
    matches!(&air[id], Air::Operand(Operand::Integer { value: 0, .. }))
}

fn is_same_var(air: &AirArena, a: AirId, b: AirId) -> bool {
    match (&air[a], &air[b]) {
        (
            Air::Operand(Operand::Pseudo { name: a, .. }),
            Air::Operand(Operand::Pseudo { name: b, .. }),
        ) => a == b,
        _ => a == b,
    }
}

struct Guesser<'a> {
    air: &'a AirArena,
    body: &'a [AirId],
    blocks: &'a [Block],
    labels: HashMap<usize, usize>,
    // The blocks of the innermost loop which each is in.
    loops: Vec<Option<usize>>,
    all_loops: Vec<flow::Loop>,
    never_returns: Vec<bool>,
}

impl<'a> Guesser<'a> {
    fn new(air: &'a AirArena, body: &'a [AirId], blocks: &'a [Block]) -> Self {
        let all_loops = flow::find_loops(blocks);
        let mut loops: Vec<Option<usize>> = vec![None; blocks.len()];
        let mut sizes = vec![usize::MAX; blocks.len()];
        for (nr, each) in all_loops.iter().enumerate() {
            let size = each.blocks.iter().count();
            for idx in each.blocks.iter() {
                if size < sizes[idx] {
                    sizes[idx] = size;
                    loops[idx] = Some(nr);
                }
            }
        }

        let mut guesser = Self {
            air,
            body,
            blocks,
            labels: cfg::label_blocks(air, body, blocks),
            loops,
            all_loops,
            never_returns: Vec::new(),
        };
        guesser.find_never_returns();
        guesser
    }

    fn ops(&self, idx: usize) -> impl Iterator<Item = &Op> {
        self.air.ops(&self.body[self.blocks[idx].ops.clone()])
    }

    fn last(&self, idx: usize) -> Option<&Op> {
        self.air.op(self.body[self.blocks[idx].ops.end - 1])
    }

    fn returns(&self, idx: usize) -> bool {
        matches!(self.last(idx), Some(Op::TailCall { .. } | Op::Return(..)))
    }

    fn find_never_returns(&mut self) {
        let calls_no_return = |idx: usize| {
            self.ops(idx).any(|op| match op {
                Op::Call { func, .. } => never_returns(self.air, *func),
                _ => false,
            })
        };
        let mut never: Vec<bool> =
            (0..self.blocks.len()).map(calls_no_return).collect();

        // So does anything which can only lead to those.
        let mut changed = true;
        while changed {
            changed = false;
            for (idx, block) in self.blocks.iter().enumerate().rev() {
                if !never[idx]
                    && !block.succs.is_empty()
                    && block.succs.iter().all(|succ| never[*succ])
                {
                    never[idx] = true;
                    changed = true;
                }
            }
        }
        self.never_returns = never;
    }

    // Whether going from one block to another leaves the innermost loop it's in.
    fn leaves_loop(&self, from: usize, to: usize) -> bool {
        self.loops[from]
            .is_some_and(|nr| !self.all_loops[nr].blocks.contains(to))
    }

    // The chance of a comparison being true, if anything can be said about it.
    fn compare_chance(&self, idx: usize, expr: AirId) -> Option<f64> {
        let ops = &self.body[self.blocks[idx].ops.clone()];
        let before = ops.len().checked_sub(2).map(|pos| ops[pos]);
        let zero = None;
        let (op, ty, lhs, rhs) = match before.and_then(|id| self.air.op(id)) {
            Some(Op::Binary {
                op,
                ty,
                lhs,
                rhs,
                dst,
            }) if op.is_comparison() && is_same_var(self.air, *dst, expr) => {
                (*op, ty.clone(), *lhs, Some(*rhs))
            }
            Some(Op::Unary {
                op: UnaryOp::Not,
                src,
                dst,
            }) if is_same_var(self.air, *dst, expr) => {
                (BinaryOp::Equal, self.air.operand_type(*src), *src, zero)
            }
            // Jumping on a value is the same as comparing it with zero.
            _ => (BinaryOp::NotEq, self.air.operand_type(expr), expr, zero),
        };
        let with_zero = rhs.is_none_or(|rhs| is_zero(self.air, rhs));

        if is_pointer_type(&ty) {
            return match op {
                BinaryOp::Equal => Some(1.0 - POINTER),
                BinaryOp::NotEq => Some(POINTER),
                _ => None,
            };
        }
        // Equality is used in too many ways with floating point numbers, and a
        // comparison with zero is often only of a flag.
        if is_fp_type(&ty) || (op.is_equality() && is_zero(self.air, lhs)) {
            return None;
        }
        match op {
            BinaryOp::Equal if !with_zero => Some(1.0 - NOT_EQUAL),
            BinaryOp::NotEq if !with_zero => Some(NOT_EQUAL),
            BinaryOp::Less | BinaryOp::LessOrEq if with_zero => {
                Some(1.0 - POSITIVE)
            }
            BinaryOp::Greater | BinaryOp::GreaterOrEq if with_zero => {
                Some(POSITIVE)
            }
            _ => None,
        }
    }

    // The chance of the jump at the end of a block being taken, rather than going
    // on to the next one.
    fn jump_chance(
        &self,
        idx: usize,
        expr: AirId,
        when: bool,
        to: usize,
    ) -> f64 {
        let next = idx + 1;
        let mut chance = 0.5;

        let checks: [(&dyn Fn(usize) -> bool, f64); 3] = [
            (&|succ| self.never_returns[succ], NEVER),
            (&|succ| self.leaves_loop(idx, succ), LOOP_EXIT),
            (&|succ| self.returns(succ), RETURN),
        ];
        for (check, unlikely) in checks {
            match (check(to), check(next)) {
                (true, false) => chance = combine(chance, unlikely),
                (false, true) => chance = combine(chance, 1.0 - unlikely),
                _ => {}
            }
        }
        if let Some(is_true) = self.compare_chance(idx, expr) {
            let taken = if when { is_true } else { 1.0 - is_true };
            chance = combine(chance, taken);
        }
        chance
    }

    // The chance of going to each successor of a block, in the same order.
    fn chances(&self, idx: usize) -> Vec<f64> {
        let succs = &self.blocks[idx].succs;
        if let Some(Op::JumpIf { expr, when, label }) = self.last(idx)
            && succs.len() == 2
        {
            let to = self.labels[&self.air.label(*label).unwrap()];
            let taken = self.jump_chance(idx, *expr, *when, to);
            return succs
                .iter()
                .map(|succ| if *succ == to { taken } else { 1.0 - taken })
                .collect();
        }
        vec![1.0 / succs.len() as f64; succs.len()]
    }
}

// Where each block comes when they're in reverse postorder, which is usize::MAX for
// those which can't be reached. A jump which doesn't go further on in that order
// goes back to the start of a loop.
fn positions(blocks: &[Block]) -> Vec<usize> {
    let mut positions = vec![usize::MAX; blocks.len()];
    for (pos, idx) in flow::reverse_postorder(blocks).into_iter().enumerate() {
        positions[idx] = pos;
    }
    positions
}

// How often each block is guessed to run, for each time the function does. Going
// round a loop is guessed to happen a fixed number of times.
fn frequencies(
    blocks: &[Block],
    chances: &[Vec<f64>],
    positions: &[usize],
) -> Vec<f64> {
    let mut order: Vec<usize> = (0..blocks.len())
        .filter(|idx| positions[*idx] != usize::MAX)
        .collect();
    order.sort_by_key(|idx| positions[*idx]);

    let mut frequencies = vec![0.0; blocks.len()];
    for idx in order {
        let mut frequency = if idx == 0 { 1.0 } else { 0.0 };
        let mut is_loop = false;
        for pred in &blocks[idx].preds {
            if positions[*pred] == usize::MAX {
                continue;
            }
            if positions[*pred] >= positions[idx] {
                is_loop = true;
                continue;
            }
            let succ = blocks[*pred].succs.iter().position(|s| *s == idx);
            frequency += frequencies[*pred] * chances[*pred][succ.unwrap()];
        }
        if is_loop {
            frequency *= LOOP_ROUNDS;
        }
        frequencies[idx] = frequency.min(MAX_FREQUENCY);
    }
    frequencies
}

// Whether a block carries on into the one after it when it gets to the end.
fn falls_through(air: &AirArena, body: &[AirId], block: &Block) -> bool {
    !matches!(
        air.op(body[block.ops.end - 1]),
        Some(
            Op::Jump(_)
                | Op::Switch { .. }
                | Op::TailCall { .. }
                | Op::Return(..)
        )
    )
}

// Joins the blocks into chains, taking the most likely ways from one to another
// first, as Pettis and Hansen do. The order which the chains then go in starts
// with the first block, has those which are unlikely to run last, and is otherwise
// the same as before.
fn choose_order(
    air: &AirArena,
    body: &[AirId],
    blocks: &[Block],
) -> Vec<usize> {
    let guesser = Guesser::new(air, body, blocks);
    let chances: Vec<Vec<f64>> =
        (0..blocks.len()).map(|idx| guesser.chances(idx)).collect();
    let positions = positions(blocks);
    let frequencies = frequencies(blocks, &chances, &positions);

    // A jump back to the start of a loop is left as it is. Loops have already been
    // rotated, so that one jump at the end both tests and goes round again.
    let mut edges = Vec::new();
    for (from, block) in blocks.iter().enumerate() {
        for (to, chance) in block.succs.iter().zip(&chances[from]) {
            if positions[*to] <= positions[from] || *to == 0 {
                continue;
            }
            let mut weight = frequencies[from] * chance;
            // Moving a block from after the one before it means jumping there and
            // then back again, unless it returns.
            if *to == from + 1 && !blocks[*to].succs.is_empty() {
                weight *= KEEP_IN_LINE;
            }
            edges.push((weight, from, *to));
        }
    }
    // When they're as likely as each other, the order stays as it was.
    edges.sort_by(|(w0, from0, to0), (w1, from1, to1)| {
        w1.partial_cmp(w0)
            .unwrap_or(Ordering::Equal)
            .then((to1 == &(from1 + 1)).cmp(&(to0 == &(from0 + 1))))
            .then(from0.cmp(from1))
            .then(to0.cmp(to1))
    });

    let mut chains: Vec<Vec<usize>> =
        (0..blocks.len()).map(|i| vec![i]).collect();
    let mut chain_of: Vec<usize> = (0..blocks.len()).collect();
    for (_, from, to) in edges {
        let (a, b) = (chain_of[from], chain_of[to]);
        if a != b && chains[a].last() == Some(&from) && chains[b][0] == to {
            let moved = std::mem::take(&mut chains[b]);
            for idx in &moved {
                chain_of[*idx] = a;
            }
            chains[a].extend(moved);
        }
    }

    let mut order: Vec<usize> = (0..chains.len())
        .filter(|nr| !chains[*nr].is_empty())
        .collect();
    let is_cold =
        |nr: &usize| chains[*nr].iter().all(|idx| frequencies[*idx] < COLD);
    order.sort_by_key(|nr| (*nr != chain_of[0], is_cold(nr), chains[*nr][0]));
    order
        .into_iter()
        .flat_map(|nr| chains[nr].clone())
        .collect()
}

// The label at the start of a block, which is given one if it doesn't have any.
fn label_of(
    air: &mut AirArena,
    contents: &mut [Vec<AirId>],
    idx: usize,
) -> AirId {
    // A block can be empty, if it only jumped to what now comes after it.
    if let Some(first) = contents[idx].first()
        && air.label(*first).is_some()
    {
        return *first;
    }
    let label = air.new_label();
    contents[idx].insert(0, label);
    label
}

// Puts the blocks in a new order, changing the jumps at the ends of them so that
// each still goes to the same places.
fn reorder(
    air: &mut AirArena,
    body: &[AirId],
    blocks: &[Block],
    order: &[usize],
) -> Vec<AirId> {
    let labels = cfg::label_blocks(air, body, blocks);
    let mut contents: Vec<Vec<AirId>> = blocks
        .iter()
        .map(|block| body[block.ops.clone()].to_vec())
        .collect();

    for (pos, idx) in order.iter().copied().enumerate() {
        let next = order.get(pos + 1).copied();
        let fall = (idx + 1 < blocks.len()).then_some(idx + 1);
        let last = *contents[idx].last().unwrap();

        match air.op(last).cloned() {
            Some(Op::Jump(label)) => {
                if air.label(label).map(|label| labels[&label]) == next {
                    contents[idx].pop();
                }
            }
            Some(Op::JumpIf { expr, when, label }) => {
                let Some(fall) = fall.filter(|fall| Some(*fall) != next) else {
                    continue;
                };
                let to = labels[&air.label(label).unwrap()];
                let fall_label = label_of(air, &mut contents, fall);
                if Some(to) == next {
                    let jump = air.new_op(Op::JumpIf {
                        expr,
                        when: !when,
                        label: fall_label,
                    });
                    *contents[idx].last_mut().unwrap() = jump;
                } else {
                    let jump = air.new_op(Op::Jump(fall_label));
                    contents[idx].push(jump);
                }
            }
            Some(Op::Switch { .. } | Op::TailCall { .. } | Op::Return(..)) => {}
            _ => {
                if let Some(fall) = fall.filter(|fall| Some(*fall) != next) {
                    let fall_label = label_of(air, &mut contents, fall);
                    let jump = air.new_op(Op::Jump(fall_label));
                    contents[idx].push(jump);
                }
            }
        }
    }

    order
        .iter()
        .flat_map(|idx| contents[*idx].clone())
        .collect()
}

// The place in some code after any labels and line numbers.
fn skip_meta(air: &AirArena, body: &[AirId], pos: usize) -> usize {
    let is_meta = |id: &&AirId| matches!(air[**id], Air::Meta(_));
    pos + body[pos..].iter().take_while(is_meta).count()
}

// Where each label leads to, if all that's there is a jump to somewhere else.
fn find_destinations(air: &AirArena, body: &[AirId]) -> HashMap<usize, AirId> {
    let mut next = HashMap::new();
    for (pos, id) in body.iter().enumerate() {
        if let Some(label) = air.label(*id)
            && let Some(op) = body.get(skip_meta(air, body, pos))
            && let Some(Op::Jump(to)) = air.op(*op)
        {
            next.insert(label, *to);
        }
    }

    let last = |first: AirId| {
        let mut seen = HashSet::new();
        let mut to = first;
        while let Some(after) = air.label(to).and_then(|to| next.get(&to)) {
            // An empty loop never gets anywhere.
            if !seen.insert(to) {
                return first;
            }
            to = *after;
        }
        to
    };
    next.iter().map(|(label, to)| (*label, last(*to))).collect()
}

// Makes everything jump straight to where it ends up, without going through blocks
// which only jump somewhere else.
fn shorten_jumps(air: &mut AirArena, body: &mut Vec<AirId>) {
    let destinations = find_destinations(air, body);
    for id in body.iter() {
        let new_labels: Vec<Option<AirId>> = cfg::jump_targets(air, *id)
            .iter()
            .map(|label| destinations.get(label).copied())
            .collect();
        let Some(op) = air.op_mut(*id) else {
            continue;
        };
        for (label, new_label) in
            op.jump_labels_mut().into_iter().zip(new_labels)
        {
            *label = new_label.unwrap_or(*label);
        }
    }

    cfg::remove_unreachable_blocks(air, body);
    cfg::remove_useless_labels(air, body);
    turn_round_jumps(air, body);
    cfg::remove_useless_labels(air, body);
}

// Makes a conditional jump which only goes past another one do that jump instead.
fn turn_round_jumps(air: &mut AirArena, body: &mut Vec<AirId>) {
    let mut removed = HashSet::new();
    for pos in 0..body.len() {
        let Some(Op::JumpIf { expr, when, label }) = air.op(body[pos]) else {
            continue;
        };
        let (expr, when, past) = (*expr, !*when, air.label(*label));
        let next = skip_meta(air, body, pos + 1);
        let is_reached = body[pos + 1..next]
            .iter()
            .any(|id| air.label(*id).is_some());
        let Some(Op::Jump(label)) = body.get(next).and_then(|id| air.op(*id))
        else {
            continue;
        };
        let label = *label;
        let after = next + 1..skip_meta(air, body, next + 1);
        if !is_reached && body[after].iter().any(|id| air.label(*id) == past) {
            body[pos] = air.new_op(Op::JumpIf { expr, when, label });
            removed.insert(body[next]);
        }
    }
    body.retain(|id| !removed.contains(id));
}

pub fn run(stage: &mut AirStage) {
    ssa::remove_phis(stage);
    stage.air.update_functions(|air, _, body| {
        shorten_jumps(air, body);
        let blocks = cfg::build(air, body);
        // Nothing could go after a block which runs off the end of the function.
        // Functions always end with a return, so this is only to make sure.
        let Some(last) = blocks.last() else {
            return;
        };
        if blocks.len() < 3 || falls_through(air, body, last) {
            return;
        }
        let order = choose_order(air, body, &blocks);
        if order.iter().enumerate().all(|(pos, idx)| pos == *idx) {
            return;
        }
        *body = reorder(air, body, &blocks, &order);
        cfg::remove_useless_labels(air, body);
    });
}
