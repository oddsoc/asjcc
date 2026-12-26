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
use crate::flow::{self, Flow};

pub use crate::flow::Block;

pub fn label_idx(tac: &TacArena, id: TacId) -> Option<usize> {
    match &tac[id] {
        Tac::Meta(Meta::Label(idx)) => Some(*idx),
        _ => None,
    }
}

pub fn jump_targets(tac: &TacArena, id: TacId) -> Vec<usize> {
    match &tac[id] {
        Tac::Op(op) => op
            .jump_labels()
            .into_iter()
            .filter_map(|id| label_idx(tac, id))
            .collect(),
        _ => Vec::new(),
    }
}

pub fn build(tac: &TacArena, body: &[TacId]) -> Vec<Block> {
    let flow: Vec<Flow<usize>> = body
        .iter()
        .map(|id| match &tac[*id] {
            Tac::Meta(Meta::Label(idx)) => Flow::Label(*idx),
            Tac::Op(Op::Jump(_) | Op::Switch { .. } | Op::Return(..)) => {
                Flow::Jump(jump_targets(tac, *id), false)
            }
            Tac::Op(Op::JumpOnZero { .. } | Op::JumpOnNotZero { .. }) => {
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
            .map(|pred| label_idx(tac, body[blocks[*pred].ops.start]))
            .collect();
        for id in ops {
            let Tac::Op(Op::Phi { srcs, .. }) = &tac[*id] else {
                continue;
            };
            let mut srcs = srcs.clone();
            srcs.retain(|(label, _)| {
                let label = label_idx(tac, *label);
                preds.contains(&label)
            });
            if let Tac::Op(Op::Phi { srcs: old, .. }) = &mut tac.arena[id.0] {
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
                .filter_map(|(label, _)| label_idx(tac, *label))
                .collect(),
            _ => jump_targets(tac, *id),
        })
        .collect();

    // A phi needs the label of its own block as well.
    let is_useless = |pos: usize| {
        label_idx(tac, body[pos]).is_some_and(|label| {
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
            Some((label_idx(tac, body[block.ops.start])?, idx))
        })
        .collect()
}

// Orders the blocks so that each comes before those it leads to, other than
// when going round a loop. All of them have to be reachable.
fn reverse_postorder(blocks: &[Block]) -> Vec<usize> {
    let mut visited = vec![false; blocks.len()];
    let mut order = Vec::with_capacity(blocks.len());
    // Each block being visited, and how many of its successors have been.
    let mut path = vec![(0, 0)];
    visited[0] = true;

    while let Some((idx, nr_visited)) = path.last_mut() {
        if let Some(&succ) = blocks[*idx].succs.get(*nr_visited) {
            *nr_visited += 1;
            if !visited[succ] {
                visited[succ] = true;
                path.push((succ, 0));
            }
        } else {
            order.push(*idx);
            path.pop();
        }
    }

    order.reverse();
    order
}

// Finds the closest block to each which is always run before it. The first
// block is given itself.
pub fn immediate_dominators(blocks: &[Block]) -> Vec<usize> {
    let order = reverse_postorder(blocks);
    let mut positions = vec![0; blocks.len()];
    for (pos, idx) in order.iter().enumerate() {
        positions[*idx] = pos;
    }

    let mut idoms: Vec<Option<usize>> = vec![None; blocks.len()];
    idoms[0] = Some(0);
    let mut changed = true;

    while changed {
        changed = false;

        for idx in &order[1..] {
            let mut idom: Option<usize> = None;
            for pred in &blocks[*idx].preds {
                if idoms[*pred].is_none() {
                    continue;
                }
                // Goes up from both until they meet.
                let mut a = *pred;
                let mut b = idom.unwrap_or(a);
                while a != b {
                    if positions[a] > positions[b] {
                        a = idoms[a].unwrap();
                    } else {
                        b = idoms[b].unwrap();
                    }
                }
                idom = Some(a);
            }

            if idoms[*idx] != idom {
                idoms[*idx] = idom;
                changed = true;
            }
        }
    }

    idoms.into_iter().map(Option::unwrap).collect()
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

// Whether each phi is at the start of a block, and only has values for those
// which lead to it.
pub fn are_phis_valid(tac: &TacArena, body: &[TacId]) -> bool {
    let blocks = build(tac, body);

    blocks.iter().all(|block| {
        let ops = &body[block.ops.clone()];
        let is_labelled = label_idx(tac, ops[0]).is_some();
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
                    let label = label_idx(tac, *label);
                    block.preds.iter().any(|pred| {
                        label_idx(tac, body[blocks[*pred].ops.start]) == label
                    })
                })
        })
    })
}
