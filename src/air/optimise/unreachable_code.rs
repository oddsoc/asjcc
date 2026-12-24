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

use std::collections::HashSet;

use super::cfg;
use crate::air::tac::*;

fn remove_unreachable_blocks(tac: &TacArena, body: &mut Vec<TacId>) {
    let blocks = cfg::build(tac, body);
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

fn remove_useless_jumps(tac: &TacArena, body: &mut Vec<TacId>) {
    let is_useless = |pos: usize| {
        let targets = cfg::jump_targets(tac, body[pos]);
        let is_next = |target: &usize| {
            body[pos + 1..]
                .iter()
                .map_while(|id| cfg::label_idx(tac, *id))
                .any(|label| label == *target)
        };
        !targets.is_empty() && targets.iter().all(is_next)
    };

    *body = (0..body.len())
        .filter(|pos| !is_useless(*pos))
        .map(|pos| body[pos])
        .collect();
}

fn remove_useless_labels(tac: &TacArena, body: &mut Vec<TacId>) {
    let targets: HashSet<usize> = body
        .iter()
        .flat_map(|id| cfg::jump_targets(tac, *id))
        .collect();

    body.retain(|id| {
        cfg::label_idx(tac, *id).is_none_or(|label| targets.contains(&label))
    });
}

pub fn run(tac: &TacArena, body: &mut Vec<TacId>) -> bool {
    let len = body.len();

    remove_unreachable_blocks(tac, body);
    remove_useless_jumps(tac, body);
    remove_useless_labels(tac, body);

    body.len() != len
}
