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

use std::collections::{HashMap, HashSet};

use crate::air::tac::*;
use crate::flow::{self, Flow, Loop};

pub use crate::flow::{Block, immediate_dominators};

pub fn jump_targets(tac: &TacArena, id: TacId) -> Vec<usize> {
    let labels = tac.op(id).map(|op| op.jump_labels()).unwrap_or_default();
    labels.into_iter().filter_map(|id| tac.label(id)).collect()
}

pub fn build(tac: &TacArena, body: &[TacId]) -> Vec<Block> {
    let flow: Vec<Flow> = body
        .iter()
        .map(|id| match &tac[*id] {
            Tac::Meta(Meta::Label(idx)) => Flow::Label(*idx),
            Tac::Op(Op::Jump(_) | Op::Switch { .. } | Op::Return(..)) => {
                Flow::Jump(jump_targets(tac, *id), false)
            }
            Tac::Op(Op::JumpIf { .. }) => {
                Flow::Jump(jump_targets(tac, *id), true)
            }
            _ => Flow::Next,
        })
        .collect();

    flow::find_blocks(&flow)
}

pub fn remove_unreachable_blocks(tac: &mut TacArena, body: &mut Vec<TacId>) {
    let blocks = build(tac, body);
    let mut reachable = vec![false; blocks.len()];
    let mut pending = vec![0];

    while let Some(idx) = pending.pop() {
        if !reachable[idx] {
            reachable[idx] = true;
            pending.extend(&blocks[idx].succs);
        }
    }

    *body = blocks
        .iter()
        .zip(reachable)
        .filter(|(_, reachable)| *reachable)
        .flat_map(|(block, _)| body[block.ops.clone()].iter().copied())
        .collect();
    prune_phis(tac, body);
}

// What comes straight after a position, if there's anything.
fn next_op(body: &[TacId], pos: usize) -> &[TacId] {
    &body[pos + 1..body.len().min(pos + 2)]
}

fn has_phis(tac: &TacArena, body: &[TacId]) -> bool {
    body.iter().any(|id| tac[*id].is_phi())
}

// Makes phis forget about the blocks which no longer lead to them.
pub fn prune_phis(tac: &mut TacArena, body: &[TacId]) {
    if !has_phis(tac, body) {
        return;
    }

    let blocks = build(tac, body);
    for block in &blocks {
        let ops = &body[block.ops.clone()];
        if !has_phis(tac, ops) {
            continue;
        }
        let preds: Vec<Option<usize>> = block
            .preds
            .iter()
            .map(|pred| tac.label(body[blocks[*pred].ops.start]))
            .collect();
        for id in ops {
            let Tac::Op(Op::Phi { srcs, .. }) = &tac[*id] else {
                continue;
            };
            let mut srcs = srcs.clone();
            srcs.retain(|(label, _)| preds.contains(&tac.label(*label)));
            if let Some(Op::Phi { srcs: old, .. }) = tac.op_mut(*id) {
                *old = srcs;
            }
        }
    }
}

pub fn remove_useless_labels(tac: &TacArena, body: &mut Vec<TacId>) {
    let targets: HashSet<usize> = body
        .iter()
        .flat_map(|id| match &tac[*id] {
            Tac::Op(Op::Phi { srcs, .. }) => srcs
                .iter()
                .filter_map(|(label, _)| tac.label(*label))
                .collect(),
            _ => jump_targets(tac, *id),
        })
        .collect();

    // A phi needs the label of its own block as well.
    let is_useless = |pos: usize| {
        tac.label(body[pos]).is_some_and(|label| {
            !targets.contains(&label) && !has_phis(tac, next_op(body, pos))
        })
    };
    *body = (0..body.len())
        .filter(|pos| !is_useless(*pos))
        .map(|pos| body[pos])
        .collect();
}

// The block which each label is at the start of.
pub fn label_blocks(
    tac: &TacArena,
    body: &[TacId],
    blocks: &[Block],
) -> HashMap<usize, usize> {
    blocks
        .iter()
        .enumerate()
        .filter_map(|(idx, block)| {
            Some((tac.label(body[block.ops.start])?, idx))
        })
        .collect()
}

// Finds where each block stops dominating what follows it, which is where the
// values it sets can meet others.
pub fn dominance_frontiers(
    blocks: &[Block],
    idoms: &[usize],
) -> Vec<Vec<usize>> {
    let mut frontiers = vec![Vec::new(); blocks.len()];

    for (idx, block) in blocks.iter().enumerate() {
        if block.preds.len() < 2 {
            continue;
        }
        for pred in &block.preds {
            let mut runner = *pred;
            while runner != idoms[idx] {
                if !frontiers[runner].contains(&idx) {
                    frontiers[runner].push(idx);
                }
                runner = idoms[runner];
            }
        }
    }

    frontiers
}

// The block which is always run just before a loop, if there's only one.
pub fn block_before(blocks: &[Block], each: &Loop) -> Option<usize> {
    let mut outside = blocks[each.first]
        .preds
        .iter()
        .filter(|pred| !each.blocks.contains(**pred));
    let before = *outside.next()?;
    outside.next().is_none().then_some(before)
}

// Whether there's somewhere that's only run when going from one block to another.
// This is given what's in each block now, which can be more than there was.
pub fn can_insert_between(
    tac: &TacArena,
    blocks: &[Block],
    contents: &[Vec<TacId>],
    from: usize,
    to: usize,
) -> bool {
    let is_jump = || {
        let label = tac.label(contents[to][0]);
        contents[from].last().is_some_and(|id| {
            jump_targets(tac, *id).iter().any(|t| Some(*t) == label)
        })
    };
    blocks[from].succs.len() == 1
        || (to != 0 && blocks[to].preds.len() == 1)
        || (from + 1 == to && !is_jump())
}

pub fn insert_between(
    tac: &mut TacArena,
    blocks: &[Block],
    contents: &mut [Vec<TacId>],
    from: usize,
    to: usize,
    ops: Vec<TacId>,
) {
    if blocks[from].succs.len() == 1 {
        // It could end with a jump.
        let has_jump = contents[from]
            .last()
            .is_some_and(|id| !jump_targets(tac, *id).is_empty());
        let end = contents[from].len() - has_jump as usize;
        contents[from].splice(end..end, ops);
        return;
    }
    if blocks[to].preds.len() == 1 {
        let start = contents[to]
            .iter()
            .take_while(|id| tac.label(**id).is_some() || tac[**id].is_phi())
            .count();
        contents[to].splice(start..start, ops);
        return;
    }

    // This makes another block, so the phis after it have to know.
    let old_label = tac.label(contents[from][0]);
    let new_label = tac.new_label();
    for id in &contents[to] {
        if let Some(Op::Phi { srcs, dst }) = tac.op(*id) {
            let (mut srcs, dst) = (srcs.clone(), *dst);
            for (label, _) in &mut srcs {
                if tac.label(*label) == old_label {
                    *label = new_label;
                }
            }
            tac.arena[id.0] = Tac::Op(Op::Phi { srcs, dst });
        }
    }
    contents[from].push(new_label);
    contents[from].extend(ops);
}

// Whether each phi is at the start of a block, and only has values for those
// which lead to it.
pub fn are_phis_valid(tac: &TacArena, body: &[TacId]) -> bool {
    let blocks = build(tac, body);

    blocks.iter().all(|block| {
        let ops = &body[block.ops.clone()];
        let is_labelled = tac.label(ops[0]).is_some();
        let nr_phis = ops[1..]
            .iter()
            .take_while(|id| has_phis(tac, &[**id]))
            .count();

        ops.iter().enumerate().all(|(pos, id)| {
            let Tac::Op(Op::Phi { srcs, .. }) = &tac[*id] else {
                return true;
            };
            is_labelled
                && (1..=nr_phis).contains(&pos)
                && srcs.iter().all(|(label, _)| {
                    let label = tac.label(*label);
                    block.preds.iter().any(|pred| {
                        tac.label(body[blocks[*pred].ops.start]) == label
                    })
                })
        })
    })
}
