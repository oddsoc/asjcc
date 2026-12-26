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

use super::{VarId, Vars, is_volatile_access, sources};
use crate::air::cfg;
use crate::air::tac::*;
use crate::bitset::BitSet;

// This is only for what's in memory. Whether a value is ever used doesn't
// depend on where it's set.
struct Liveness<'a> {
    vars: &'a Vars,
    values: &'a BitSet,
    aliased: BitSet,
    statics: BitSet,
}

impl Liveness<'_> {
    fn get(&self, id: TacId) -> Option<VarId> {
        self.vars.get(id).filter(|var| !self.values.contains(*var))
    }

    // Updates which variables are live from those after an instruction to
    // those before it.
    fn update(&self, op: &Op, live: &mut BitSet) {
        // Writing to part of an object leaves the rest of it as it was.
        if !matches!(op, Op::CopyToOffset { .. })
            && let Some(dst) = op.target().and_then(|id| self.get(id))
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
            if let Some(var) = self.get(src) {
                live.insert(var);
            }
        }
    }

    fn is_dead(&self, tac: &TacArena, op: &Op, live: &BitSet) -> bool {
        can_remove(tac, op)
            && op
                .target()
                .and_then(|id| self.get(id))
                .is_some_and(|dst| !live.contains(dst))
    }
}

// Whether setting its target is all that an instruction does.
fn can_remove(tac: &TacArena, op: &Op) -> bool {
    !matches!(op, Op::Call { .. } | Op::VaArg { .. })
        && !is_volatile_access(tac, op)
}

// Starts from what has to be kept and finds the values it needs, so that phis
// which are only used by each other are removed.
fn remove_unused_values(
    tac: &TacArena,
    body: &mut Vec<TacId>,
    vars: &Vars,
    values: &BitSet,
) {
    let value = |id: TacId| vars.get(id).filter(|var| values.contains(*var));
    let removable = |id: TacId| match &tac[id] {
        Tac::Op(op) if can_remove(tac, op) => op.target().and_then(value),
        _ => None,
    };

    let mut set_by: Vec<Option<TacId>> = vec![None; vars.len()];
    let mut pending = Vec::new();
    for id in body.iter() {
        match removable(*id) {
            Some(var) => set_by[var] = Some(*id),
            None => pending.push(*id),
        }
    }

    let mut is_used = vec![false; vars.len()];
    while let Some(id) = pending.pop() {
        let Tac::Op(op) = &tac[id] else {
            continue;
        };
        for var in sources(op).into_iter().filter_map(value) {
            if !is_used[var] {
                is_used[var] = true;
                pending.extend(set_by[var]);
            }
        }
    }

    body.retain(|id| removable(*id).is_none_or(|var| is_used[var]));
}

pub fn run(
    tac: &TacArena,
    body: &mut Vec<TacId>,
    vars: &Vars,
    values: &BitSet,
) -> bool {
    let liveness = Liveness {
        vars,
        values,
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
    remove_unused_values(tac, body, vars, values);

    body.len() != len
}
