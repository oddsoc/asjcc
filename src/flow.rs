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
use std::ops::Range;

use crate::bitset::BitSet;

// The blocks which come before and after are in order, without any repeats.
#[derive(Default)]
pub struct Block {
    pub ops: Range<usize>,
    pub preds: Vec<usize>,
    pub succs: Vec<usize>,
}

// What an instruction means for the blocks around it.
pub enum Flow {
    Next,
    Label(usize),
    // These end a block, with everywhere they can jump to. Only the second can also
    // carry on with what comes next.
    Jump(Vec<usize>),
    Branch(Vec<usize>),
}

// Splits a function into blocks, the first of which is where it starts.
pub fn find_blocks(ops: &[Flow]) -> Vec<Block> {
    let mut ranges = Vec::new();
    let mut labels: HashMap<usize, usize> = HashMap::new();
    let mut start = 0;

    for (pos, op) in ops.iter().enumerate() {
        let end = match op {
            Flow::Next => continue,
            Flow::Jump(_) | Flow::Branch(_) => pos + 1,
            Flow::Label(_) => pos,
        };
        if start < end {
            ranges.push(start..end);
            start = end;
        }
        if let Flow::Label(label) = op {
            labels.insert(*label, ranges.len());
        }
    }
    if start < ops.len() {
        ranges.push(start..ops.len());
    }
    let mut blocks: Vec<Block> = ranges
        .into_iter()
        .map(|ops| Block {
            ops,
            ..Block::default()
        })
        .collect();

    for idx in 0..blocks.len() {
        let (targets, falls_through) = match &ops[blocks[idx].ops.end - 1] {
            Flow::Jump(targets) => (targets.as_slice(), false),
            Flow::Branch(targets) => (targets.as_slice(), true),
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

// Orders the blocks so that each comes before those it leads to, other than
// when going round a loop. Those which can't be reached are left out.
pub fn reverse_postorder(blocks: &[Block]) -> Vec<usize> {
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
// block is given itself, and so are any which can't be reached.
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

    idoms
        .into_iter()
        .enumerate()
        .map(|(idx, idom)| idom.unwrap_or(idx))
        .collect()
}

// Whether a block is always run before another one, or is the same one.
pub fn dominates(idoms: &[usize], block: usize, mut other: usize) -> bool {
    while other != block && other != idoms[other] {
        other = idoms[other];
    }
    other == block
}

// The first block is the only way in.
pub struct Loop {
    pub first: usize,
    // The block which is always run just before it, if there's only one.
    pub before: Option<usize>,
    // Those which jump back to the start.
    pub ends: Vec<usize>,
    pub blocks: BitSet,
    // Those which are run every time round.
    pub always_run: BitSet,
}

// Finds the loops which are always entered at the same place.
pub fn find_loops(blocks: &[Block]) -> Vec<Loop> {
    let idoms = immediate_dominators(blocks);
    let mut loops = Vec::new();

    for (first, block) in blocks.iter().enumerate() {
        let (ends, outside): (Vec<usize>, Vec<usize>) = block
            .preds
            .iter()
            .partition(|pred| dominates(&idoms, first, **pred));
        if ends.is_empty() {
            continue;
        }

        let mut pending = ends.clone();
        let mut found = BitSet::empty(blocks.len());
        found.insert(first);
        while let Some(idx) = pending.pop() {
            if !found.contains(idx) {
                found.insert(idx);
                pending.extend(&blocks[idx].preds);
            }
        }
        let mut always_run = BitSet::empty(blocks.len());
        for idx in found.iter() {
            if ends.iter().all(|end| dominates(&idoms, idx, *end)) {
                always_run.insert(idx);
            }
        }
        loops.push(Loop {
            first,
            before: match outside[..] {
                [before] => Some(before),
                _ => None,
            },
            ends,
            blocks: found,
            always_run,
        });
    }

    loops
}

// Finds every loop, unless there's one which can be entered in more than one place.
pub fn find_all_loops(blocks: &[Block]) -> Option<Vec<Loop>> {
    let idoms = immediate_dominators(blocks);
    let mut positions = vec![0; blocks.len()];
    for (pos, idx) in reverse_postorder(blocks).into_iter().enumerate() {
        positions[idx] = pos;
    }

    let is_entered_once = blocks.iter().enumerate().all(|(idx, block)| {
        block.succs.iter().all(|succ| {
            positions[*succ] > positions[idx] || dominates(&idoms, *succ, idx)
        })
    });
    is_entered_once.then(|| find_loops(blocks))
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
