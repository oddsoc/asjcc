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

use crate::air::cfg;
use crate::air::tac::*;

fn remove_useless_jumps(tac: &TacArena, body: &mut Vec<TacId>) {
    let is_useless = |pos: usize| {
        let targets = cfg::jump_targets(tac, body[pos]);
        let is_next = |target: &usize| {
            let nr_skipped = body[pos + 1..]
                .iter()
                .map_while(|id| cfg::label_idx(tac, *id))
                .position(|label| label == *target);

            // Going through another block would change what a phi gets.
            nr_skipped.is_some_and(|nr_skipped| {
                let after = body.get(pos + nr_skipped + 2);
                nr_skipped == 0
                    || !after.is_some_and(|id| {
                        matches!(&tac[*id], Tac::Op(Op::Phi { .. }))
                    })
            })
        };
        !targets.is_empty() && targets.iter().all(is_next)
    };

    *body = (0..body.len())
        .filter(|pos| !is_useless(*pos))
        .map(|pos| body[pos])
        .collect();
}

pub fn run(tac: &mut TacArena, body: &mut Vec<TacId>) -> bool {
    let len = body.len();

    cfg::remove_unreachable_blocks(tac, body);
    remove_useless_jumps(tac, body);
    cfg::remove_useless_labels(tac, body);

    body.len() != len
}
