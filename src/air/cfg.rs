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

use crate::air::*;
use crate::flow::{self, Flow};

pub use crate::flow::{Block, immediate_dominators};

// Functions which can return again after something else is called. Some have names
// which start with underscores as well.
const RETURNS_TWICE: [&str; 5] =
    ["setjmp", "sigsetjmp", "savectx", "vfork", "getcontext"];

pub fn returns_twice(air: &AirArena, func: AirId) -> bool {
    matches!(&air[func],
        Air::Operand(Operand::Sym(_, name))
            if RETURNS_TWICE.contains(&name.trim_start_matches('_')))
}

// Whether a function calls one of those, so that it can go back to there from any
// call after it. Blocks don't show this.
pub fn can_go_back(air: &AirArena, body: &[AirId]) -> bool {
    air.ops(body).any(|op| match op {
        Op::Call { func, .. } => returns_twice(air, *func),
        _ => false,
    })
}

pub fn jump_targets(air: &AirArena, id: AirId) -> Vec<usize> {
    let labels = air.op(id).map(|op| op.jump_labels()).unwrap_or_default();
    labels.into_iter().filter_map(|id| air.label(id)).collect()
}

pub fn build(air: &AirArena, body: &[AirId]) -> Vec<Block> {
    let flow: Vec<Flow> = body
        .iter()
        .map(|id| match &air[*id] {
            Air::Meta(Meta::Label(idx)) => Flow::Label(*idx),
            Air::Op(
                Op::Jump(_)
                | Op::Switch { .. }
                | Op::TailCall { .. }
                | Op::Return(..),
            ) => Flow::Jump(jump_targets(air, *id), false),
            Air::Op(Op::JumpIf { .. }) => {
                Flow::Jump(jump_targets(air, *id), true)
            }
            _ => Flow::Next,
        })
        .collect();

    flow::find_blocks(&flow)
}

pub fn remove_unreachable_blocks(air: &mut AirArena, body: &mut Vec<AirId>) {
    let blocks = build(air, body);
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
    prune_phis(air, body);
}

// What comes straight after a position, if there's anything.
fn next_op(body: &[AirId], pos: usize) -> &[AirId] {
    &body[pos + 1..body.len().min(pos + 2)]
}

fn has_phis(air: &AirArena, body: &[AirId]) -> bool {
    body.iter().any(|id| air[*id].is_phi())
}

// Makes phis forget about the blocks which no longer lead to them.
pub fn prune_phis(air: &mut AirArena, body: &[AirId]) {
    if !has_phis(air, body) {
        return;
    }

    let blocks = build(air, body);
    for block in &blocks {
        let ops = &body[block.ops.clone()];
        if !has_phis(air, ops) {
            continue;
        }
        let preds: Vec<Option<usize>> = block
            .preds
            .iter()
            .map(|pred| air.label(body[blocks[*pred].ops.start]))
            .collect();
        for id in ops {
            let Air::Op(Op::Phi { srcs, .. }) = &air[*id] else {
                continue;
            };
            let mut srcs = srcs.clone();
            srcs.retain(|(label, _)| preds.contains(&air.label(*label)));
            if let Some(Op::Phi { srcs: old, .. }) = air.op_mut(*id) {
                *old = srcs;
            }
        }
    }
}

pub fn remove_useless_labels(air: &AirArena, body: &mut Vec<AirId>) {
    let targets: HashSet<usize> = body
        .iter()
        .flat_map(|id| match &air[*id] {
            Air::Op(Op::Phi { srcs, .. }) => srcs
                .iter()
                .filter_map(|(label, _)| air.label(*label))
                .collect(),
            _ => jump_targets(air, *id),
        })
        .collect();

    // A phi needs the label of its own block as well.
    let is_useless = |pos: usize| {
        air.label(body[pos]).is_some_and(|label| {
            !targets.contains(&label) && !has_phis(air, next_op(body, pos))
        })
    };
    *body = (0..body.len())
        .filter(|pos| !is_useless(*pos))
        .map(|pos| body[pos])
        .collect();
}

// The block which each label is at the start of.
pub fn label_blocks(
    air: &AirArena,
    body: &[AirId],
    blocks: &[Block],
) -> HashMap<usize, usize> {
    blocks
        .iter()
        .enumerate()
        .filter_map(|(idx, block)| {
            Some((air.label(body[block.ops.start])?, idx))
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

// For changing what's in several blocks of a function, or going from one to another.
pub struct BlockEditor<'a> {
    pub air: &'a mut AirArena,
    // How the blocks were to begin with.
    pub blocks: Vec<Block>,
    // What's in each block now.
    pub contents: Vec<Vec<AirId>>,
}

impl<'a> BlockEditor<'a> {
    pub fn new(air: &'a mut AirArena, body: &[AirId]) -> Self {
        let blocks = build(air, body);
        let contents = blocks
            .iter()
            .map(|block| body[block.ops.clone()].to_vec())
            .collect();
        Self {
            air,
            blocks,
            contents,
        }
    }

    pub fn finish(self) -> Vec<AirId> {
        self.contents.concat()
    }

    pub fn ops(&self, idx: usize) -> impl Iterator<Item = &Op> {
        self.air.ops(&self.contents[idx])
    }

    pub fn label(&self, idx: usize) -> Option<usize> {
        self.air.label(*self.contents[idx].first()?)
    }

    // The label of a block, which is given one if it doesn't have any.
    pub fn label_block(&mut self, idx: usize) -> AirId {
        if self.label(idx).is_none() {
            let label = self.air.new_label();
            self.contents[idx].insert(0, label);
        }
        self.contents[idx][0]
    }

    // Everywhere that the end of a block could jump to.
    pub fn jump_targets(&self, idx: usize) -> Vec<usize> {
        self.contents[idx]
            .last()
            .map(|id| jump_targets(self.air, *id))
            .unwrap_or_default()
    }

    // Whether there's somewhere that's only run when going from one block to
    // another.
    pub fn can_insert_between(&self, from: usize, to: usize) -> bool {
        let is_jump = || {
            let label = self.label(to);
            self.jump_targets(from).iter().any(|t| Some(*t) == label)
        };
        self.blocks[from].succs.len() == 1
            || (to != 0 && self.blocks[to].preds.len() == 1)
            || (from + 1 == to && !is_jump())
    }

    pub fn insert_between(&mut self, from: usize, to: usize, ops: Vec<AirId>) {
        if self.blocks[from].succs.len() == 1 {
            // It could end with a jump.
            let has_jump = !self.jump_targets(from).is_empty();
            let end = self.contents[from].len() - has_jump as usize;
            self.contents[from].splice(end..end, ops);
            return;
        }
        if self.blocks[to].preds.len() == 1 {
            let start = self.contents[to]
                .iter()
                .take_while(|id| {
                    self.air.label(**id).is_some() || self.air[**id].is_phi()
                })
                .count();
            self.contents[to].splice(start..start, ops);
            return;
        }

        // This makes another block, so the phis after it have to know.
        let old_label = self.label(from);
        let new_label = self.air.new_label();
        for id in &self.contents[to] {
            if self.air[*id].is_phi() {
                self.air.redirect(*id, old_label, new_label);
            }
        }
        self.contents[from].push(new_label);
        self.contents[from].extend(ops);
    }
}

// Whether each phi is at the start of a block, and only has values for those
// which lead to it.
pub fn are_phis_valid(air: &AirArena, body: &[AirId]) -> bool {
    let blocks = build(air, body);

    blocks.iter().all(|block| {
        let ops = &body[block.ops.clone()];
        let is_labelled = air.label(ops[0]).is_some();
        let nr_phis = ops[1..]
            .iter()
            .take_while(|id| has_phis(air, &[**id]))
            .count();

        ops.iter().enumerate().all(|(pos, id)| {
            let Air::Op(Op::Phi { srcs, .. }) = &air[*id] else {
                return true;
            };
            is_labelled
                && (1..=nr_phis).contains(&pos)
                && srcs.iter().all(|(label, _)| {
                    let label = air.label(*label);
                    block.preds.iter().any(|pred| {
                        air.label(body[blocks[*pred].ops.start]) == label
                    })
                })
        })
    })
}
