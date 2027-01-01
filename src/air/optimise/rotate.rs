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

use crate::air::cfg::BlockEditor;
use crate::air::*;
use crate::flow::{self, Loop};

// The most instructions which a test can have for there to be two of it.
const MAX_SIZE: usize = 12;

impl BlockEditor<'_> {
    // The test at the start of a loop, if the loop always ends there. Gives when to
    // leave it, and where for.
    fn test(&self, each: &Loop) -> Option<(AirId, bool, LabelId)> {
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

    // Copies the test to the last place which jumps back to it, and makes any others
    // jump there.
    fn rotate(&mut self, each: &Loop) -> Option<()> {
        let (expr, when, exit) = self.test(each)?;
        let first_label = self.label(each.first)?;
        let end = *each.ends.last()?;
        let jump = *self.contents[end].last()?;
        if !matches!(self.air.op(jump), Some(Op::Jump(_)))
            || each.ends.contains(&each.first.wrapping_sub(1))
        {
            return None;
        }

        let test_label = self.air.new_label();
        for idx in &each.ends {
            if let Some(jump) = self.contents[*idx].last() {
                self.air.redirect(*jump, first_label, test_label);
            }
        }

        let start_label = self.label_block(each.first + 1);
        let mut test = self.contents[each.first].clone();
        test.pop();
        test.retain(|id| self.air.label(*id).is_none());
        for id in &mut test {
            *id = self.air.alloc(self.air[*id].clone());
        }
        let jump_back = self.air.new_op(Op::JumpIf {
            expr,
            when: !when,
            label: start_label,
        });
        let leave = self.air.new_op(Op::Jump(exit));

        let ops = &mut self.contents[end];
        ops.pop();
        ops.push(self.air.place_label(test_label));
        ops.extend(test);
        ops.extend([jump_back, leave]);
        Some(())
    }
}

pub fn run(air: &mut AirArena) {
    air.update_functions(|air, _, body| {
        let mut editor = BlockEditor::new(air, body);
        for each in &flow::find_loops(&editor.blocks) {
            editor.rotate(each);
        }
        *body = editor.finish();
    });
}
