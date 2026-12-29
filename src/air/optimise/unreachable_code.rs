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
use crate::air::*;

fn remove_useless_jumps(air: &AirArena, body: &mut Vec<AirId>) {
    // This starts from the end, as removing one can make those before it useless.
    let mut kept: Vec<AirId> = Vec::with_capacity(body.len());

    for id in body.iter().rev() {
        let targets = cfg::jump_targets(air, *id);
        let is_next = |target: &usize| {
            let nr_skipped = kept
                .iter()
                .rev()
                .map_while(|id| air.label(*id))
                .position(|label| label == *target);

            // Going through another block would change what a phi gets.
            nr_skipped.is_some_and(|nr_skipped| {
                let after = kept.iter().rev().nth(nr_skipped + 1);
                nr_skipped == 0 || !after.is_some_and(|id| air[*id].is_phi())
            })
        };
        if targets.is_empty() || !targets.iter().all(is_next) {
            kept.push(*id);
        }
    }

    kept.reverse();
    *body = kept;
}

pub fn run(air: &mut AirArena, body: &mut Vec<AirId>) -> bool {
    let len = body.len();

    cfg::remove_unreachable_blocks(air, body);
    remove_useless_jumps(air, body);
    cfg::remove_useless_labels(air, body);

    body.len() != len
}
