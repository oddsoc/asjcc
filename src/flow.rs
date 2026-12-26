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

// Basic blocks, which are the same whatever kind of instruction is in them.

use std::collections::HashMap;
use std::hash::Hash;
use std::ops::Range;

use crate::bitset::BitSet;

// The blocks which come before and after are in order, without any repeats.
pub struct Block {
    pub ops: Range<usize>,
    pub preds: Vec<usize>,
    pub succs: Vec<usize>,
}

// What an instruction means for the blocks around it.
pub enum Flow<L> {
    Next,
    Label(L),
    // Ends a block, with everywhere it can jump to and whether it can also
    // carry on with what comes next.
    Jump(Vec<L>, bool),
}

// Splits a function into blocks, the first of which is where it starts.
pub fn find_blocks<L: Eq + Hash>(ops: &[Flow<L>]) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut labels: HashMap<&L, usize> = HashMap::new();
    let mut start = 0;

    for (pos, op) in ops.iter().enumerate() {
        let end = match op {
            Flow::Next => continue,
            Flow::Jump(..) => pos + 1,
            Flow::Label(_) => pos,
        };
        if start < end {
            blocks.push(Block {
                ops: start..end,
                preds: Vec::new(),
                succs: Vec::new(),
            });
            start = end;
        }
        if let Flow::Label(label) = op {
            labels.insert(label, blocks.len());
        }
    }
    if start < ops.len() {
        blocks.push(Block {
            ops: start..ops.len(),
            preds: Vec::new(),
            succs: Vec::new(),
        });
    }

    for idx in 0..blocks.len() {
        let (targets, falls_through) = match &ops[blocks[idx].ops.end - 1] {
            Flow::Jump(targets, falls_through) => {
                (targets.as_slice(), *falls_through)
            }
            _ => (&[][..], true),
        };
        let mut succs: Vec<usize> =
            targets.iter().map(|label| labels[label]).collect();
        if falls_through && idx + 1 < blocks.len() {
            succs.push(idx + 1);
        }
        succs.sort();
        succs.dedup();

        for succ in &succs {
            blocks[*succ].preds.push(idx);
        }
        blocks[idx].succs = succs;
    }

    blocks
}

// What's live at the start and end of each block.
pub struct Live {
    pub starts: Vec<BitSet>,
    pub ends: Vec<BitSet>,
}

// Finds what's live from what already is at the end of each block, and how a
// block changes that going from its end to its start.
pub fn find_live(
    blocks: &[Block],
    mut ends: Vec<BitSet>,
    update: impl Fn(usize, &mut BitSet),
) -> Live {
    let mut starts: Vec<Option<BitSet>> = vec![None; blocks.len()];
    let mut changed = true;

    while changed {
        changed = false;

        for (idx, block) in blocks.iter().enumerate().rev() {
            for start in block.succs.iter().filter_map(|b| starts[*b].as_ref())
            {
                ends[idx].union(start);
            }

            let mut live = ends[idx].clone();
            update(idx, &mut live);

            if starts[idx].as_ref() != Some(&live) {
                starts[idx] = Some(live);
                changed = true;
            }
        }
    }

    Live {
        starts: starts.into_iter().map(Option::unwrap).collect(),
        ends,
    }
}
