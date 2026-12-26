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
use std::ops::Range;

use crate::air::tac::*;

pub struct Block {
    pub ops: Range<usize>,
    pub preds: Vec<usize>,
    pub succs: Vec<usize>,
}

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

// Splits a function into basic blocks, the first of which is where it starts.
pub fn build(tac: &TacArena, body: &[TacId]) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut labels: HashMap<usize, usize> = HashMap::new();
    let mut start = 0;

    let mut push = |ops: Range<usize>| {
        if !ops.is_empty() {
            blocks.push(Block {
                ops,
                preds: Vec::new(),
                succs: Vec::new(),
            });
        }
        blocks.len()
    };

    for (pos, id) in body.iter().enumerate() {
        if let Some(label) = label_idx(tac, *id) {
            labels.insert(label, push(start..pos));
            start = pos;
        } else if !jump_targets(tac, *id).is_empty()
            || matches!(&tac[*id], Tac::Op(Op::Return(..)))
        {
            push(start..pos + 1);
            start = pos + 1;
        }
    }
    push(start..body.len());

    for idx in 0..blocks.len() {
        let last = body[blocks[idx].ops.end - 1];
        let falls_through = !matches!(
            &tac[last],
            Tac::Op(Op::Jump(_) | Op::Switch { .. } | Op::Return(..))
        );

        for label in jump_targets(tac, last) {
            let target = labels[&label];
            blocks[idx].succs.push(target);
            blocks[target].preds.push(idx);
        }
        if falls_through && idx + 1 < blocks.len() {
            blocks[idx].succs.push(idx + 1);
            blocks[idx + 1].preds.push(idx);
        }
    }

    blocks
}

pub fn remove_unreachable_blocks(tac: &TacArena, body: &mut Vec<TacId>) {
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
}

pub fn remove_useless_labels(tac: &TacArena, body: &mut Vec<TacId>) {
    let targets: HashSet<usize> =
        body.iter().flat_map(|id| jump_targets(tac, *id)).collect();

    body.retain(|id| {
        label_idx(tac, *id).is_none_or(|label| targets.contains(&label))
    });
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
