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

use super::{Vars, is_volatile_access, sources};
use crate::air::cfg;
use crate::air::tac::*;
use crate::bitset::BitSet;

struct Liveness<'a> {
    vars: &'a Vars,
    aliased: BitSet,
    statics: BitSet,
}

impl Liveness<'_> {
    // Updates which variables are live from those after an instruction to
    // those before it.
    fn update(&self, op: &Op, live: &mut BitSet) {
        // Writing to part of an object leaves the rest of it as it was.
        if !matches!(op, Op::CopyToOffset { .. })
            && let Some(dst) = op.target().and_then(|id| self.vars.get(id))
        {
            live.remove(dst);
        }

        if matches!(op, Op::Call { .. } | Op::Load { .. } | Op::VaArg { .. }) {
            live.union(&self.aliased);
        }
        if matches!(op, Op::Return(..)) {
            *live = self.statics.clone();
        }

        for src in sources(op) {
            if let Some(var) = self.vars.get(src) {
                live.insert(var);
            }
        }
    }

    fn is_dead(&self, tac: &TacArena, op: &Op, live: &BitSet) -> bool {
        !matches!(op, Op::Call { .. } | Op::VaArg { .. })
            && !is_volatile_access(tac, op)
            && op
                .target()
                .and_then(|id| self.vars.get(id))
                .is_some_and(|dst| !live.contains(dst))
    }
}

pub fn run(tac: &TacArena, body: &mut Vec<TacId>, vars: &Vars) -> bool {
    let liveness = Liveness {
        vars,
        aliased: BitSet::from_flags(&vars.aliased),
        statics: BitSet::from_flags(&vars.is_static),
    };
    let blocks = cfg::build(tac, body);
    let mut starts = vec![BitSet::empty(vars.len()); blocks.len()];
    let mut ends = starts.clone();
    let mut changed = true;

    while changed {
        changed = false;

        for (idx, block) in blocks.iter().enumerate().rev() {
            for succ in &block.succs {
                ends[idx].union(&starts[*succ]);
            }

            let mut live = ends[idx].clone();
            for id in body[block.ops.clone()].iter().rev() {
                if let Tac::Op(op) = &tac[*id] {
                    liveness.update(op, &mut live);
                }
            }

            if live != starts[idx] {
                starts[idx] = live;
                changed = true;
            }
        }
    }

    let mut keep = vec![true; body.len()];

    for (block, mut live) in blocks.iter().zip(ends) {
        for pos in block.ops.clone().rev() {
            if let Tac::Op(op) = &tac[body[pos]] {
                keep[pos] = !liveness.is_dead(tac, op, &live);
                liveness.update(op, &mut live);
            }
        }
    }

    let len = body.len();
    let mut keep = keep.into_iter();
    body.retain(|_| keep.next().unwrap());

    body.len() != len
}
