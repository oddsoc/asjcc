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
