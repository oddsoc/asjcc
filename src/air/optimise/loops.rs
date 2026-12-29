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

// What the optimisations of loops have in common.

use super::{VarId, Vars};
use crate::air::cfg::BlockEditor;
use crate::air::*;
use crate::flow::{self, Loop};

pub struct LoopEditor<'a> {
    pub code: BlockEditor<'a>,
    pub vars: &'a Vars,
    // The block and instruction which set each value.
    set_by: Vec<Option<(usize, AirId)>>,
}

impl LoopEditor<'_> {
    pub fn setter(&self, var: VarId) -> Option<&Op> {
        self.set_by[var].and_then(|(_, id)| self.code.air.op(id))
    }

    pub fn is_from_loop(&self, var: VarId, each: &Loop) -> bool {
        self.set_by[var].is_some_and(|(idx, _)| each.blocks.contains(idx))
    }

    // Records that what sets a value has moved to another block, returning which
    // one it was in.
    pub fn move_setter(&mut self, var: VarId, to: usize) -> Option<usize> {
        let (idx, _) = self.set_by[var].as_mut()?;
        Some(std::mem::replace(idx, to))
    }
}

// Changes the loops of a function, those inside others first. It's given a function
// which does that, and says whether it changed anything.
pub fn edit_loops(
    air: &mut AirArena,
    body: &mut Vec<AirId>,
    vars: &Vars,
    edit: impl FnOnce(&mut LoopEditor, &[Loop]) -> bool,
) -> bool {
    let code = BlockEditor::new(air, body);
    let mut loops = flow::find_loops(&code.blocks);
    loops.sort_by_key(|each| each.blocks.iter().count());

    let mut set_by = vec![None; vars.len()];
    for (idx, ops) in code.contents.iter().enumerate() {
        for id in ops {
            let dst = code.air.op(*id).and_then(|op| op.target());
            if let Some(var) = dst.and_then(|dst| vars.value(dst)) {
                set_by[var] = Some((idx, *id));
            }
        }
    }

    let mut editor = LoopEditor { code, vars, set_by };
    let changed = edit(&mut editor, &loops);
    if changed {
        *body = editor.code.finish();
    }
    changed
}
