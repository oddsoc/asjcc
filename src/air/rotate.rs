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

// Makes loops test whether to carry on at the end, rather than jumping back to a test
// at the start. That's still done once before the loop, so what's in it is only
// reached if it's going to be run. This is done before SSA form is built, when an
// instruction can simply be copied.

use crate::air::cfg::{self, Block};
use crate::air::*;
use crate::flow::{self, Loop};

// The most instructions which a test can have for there to be two of it.
const MAX_SIZE: usize = 12;

struct Rotator<'a> {
    air: &'a mut AirArena,
    blocks: &'a [Block],
    // What's in each block now.
    contents: Vec<Vec<AirId>>,
}

impl Rotator<'_> {
    // The test at the start of a loop, if the loop always ends there. Gives when to
    // leave it, and where for.
    fn test(&self, each: &Loop) -> Option<(AirId, bool, AirId)> {
        let ops = &self.contents[each.first];
        let Op::JumpIf { expr, when, label } = self.air.op(*ops.last()?)?
        else {
            return None;
        };
        let nr_inside = self.blocks[each.first]
            .succs
            .iter()
            .filter(|succ| each.blocks.contains(**succ))
            .count();

        (self.air.ops(ops).count() <= MAX_SIZE
            && self.blocks[each.first].succs.len() == 2
            && nr_inside == 1
            && each.blocks.contains(each.first + 1))
        .then_some((*expr, *when, *label))
    }

    fn redirect(&mut self, jump: AirId, from: usize, to: AirId) {
        let Some(mut op) = self.air.op(jump).cloned() else {
            return;
        };
        for label in op.jump_labels_mut() {
            if self.air.label(*label) == Some(from) {
                *label = to;
            }
        }
        self.air.arena[jump.0] = Air::Op(op);
    }

    // Copies the test to the last place which jumps back to it, and makes any others
    // jump there.
    fn rotate(&mut self, each: &Loop, first_label: usize) -> Option<()> {
        let (expr, when, exit) = self.test(each)?;
        let ends: Vec<usize> = self.blocks[each.first]
            .preds
            .iter()
            .copied()
            .filter(|pred| each.blocks.contains(*pred))
            .collect();
        let end = *ends.last()?;
        let jump = *self.contents[end].last()?;
        if !matches!(self.air.op(jump), Some(Op::Jump(_)))
            || ends.contains(&each.first.wrapping_sub(1))
        {
            return None;
        }

        let test_label = self.air.new_label();
        for idx in ends {
            if let Some(jump) = self.contents[idx].last().copied() {
                self.redirect(jump, first_label, test_label);
            }
        }

        let start_label = self.air.new_label();
        let mut test = self.contents[each.first].clone();
        test.pop();
        test.retain(|id| self.air.label(*id).is_none());
        for id in &mut test {
            *id = self.air.alloc(self.air[*id].clone());
        }
        let jump_back = Op::JumpIf {
            expr,
            when: !when,
            label: start_label,
        };
        let jump_back = self.air.alloc(Air::Op(jump_back));
        let leave = self.air.alloc(Air::Op(Op::Jump(exit)));

        let ops = &mut self.contents[end];
        ops.pop();
        ops.push(test_label);
        ops.extend(test);
        ops.extend([jump_back, leave]);
        self.contents[each.first + 1].insert(0, start_label);
        Some(())
    }
}

pub fn run(stage: &mut AirStage) {
    stage.air.update_functions(|air, _, body| {
        let blocks = cfg::build(air, body);
        let loops = flow::find_loops(&blocks);
        if loops.is_empty() {
            return;
        }

        let labels: Vec<Option<usize>> = blocks
            .iter()
            .map(|block| air.label(body[block.ops.start]))
            .collect();
        let contents = blocks
            .iter()
            .map(|block| body[block.ops.clone()].to_vec())
            .collect();
        let mut rotator = Rotator {
            air,
            blocks: &blocks,
            contents,
        };
        for each in &loops {
            if let Some(label) = labels[each.first] {
                rotator.rotate(each, label);
            }
        }
        *body = rotator.contents.concat();
    });
}
