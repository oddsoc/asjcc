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

use std::collections::HashMap;

use super::constant_folding::int_constant;
use super::{VarId, Vars, changes_memory, is_volatile_access};
use crate::air::cfg::{self, Block};
use crate::air::tac::*;
use crate::ast::BinaryOp;
use crate::flow::{self, Loop};
use crate::types::*;

struct Mover<'a> {
    tac: &'a mut TacArena,
    vars: &'a Vars,
    blocks: &'a [Block],
    // What's in each block now.
    contents: Vec<Vec<TacId>>,
    // The block which sets each value, if one does.
    set_in: Vec<Option<usize>>,
}

// What's being moved out of a loop.
struct Moving {
    before: usize,
    moved: Vec<TacId>,
    // Addresses which could move, but only will if something which needs them does.
    free: HashMap<VarId, TacId>,
}

impl Mover<'_> {
    // The block which is always run just before a loop, if there's only one. If it
    // also leads somewhere else, the loop has to come straight after it.
    fn block_before(&self, each: &Loop) -> Option<usize> {
        let mut outside = self.blocks[each.first]
            .preds
            .iter()
            .filter(|pred| !each.blocks.contains(**pred));
        let before = *outside.next()?;

        let label = self.tac.label(self.contents[each.first][0]);
        let is_next = before + 1 == each.first
            && self.contents[before].last().is_some_and(|id| {
                !cfg::jump_targets(self.tac, *id)
                    .iter()
                    .any(|target| Some(*target) == label)
            });
        (outside.next().is_none()
            && (self.blocks[before].succs.len() == 1 || is_next))
            .then_some(before)
    }

    // Puts instructions at the end of a block which only leads to a loop, or
    // between them if it could also go somewhere else.
    fn put_before(&mut self, before: usize, first: usize, moved: Vec<TacId>) {
        if self.blocks[before].succs.len() == 1 {
            // It could end by jumping to the loop.
            let block = &mut self.contents[before];
            let has_jump = block
                .last()
                .and_then(|id| self.tac.op(*id))
                .is_some_and(|op| !op.jump_labels().is_empty());
            let end = block.len() - has_jump as usize;
            block.splice(end..end, moved);
            return;
        }

        let old_label = self.tac.label(self.contents[before][0]);
        let new_label = self.tac.new_label();
        for id in &self.contents[first] {
            if let Some(Op::Phi { srcs, dst }) = self.tac.op(*id) {
                let (mut srcs, dst) = (srcs.clone(), *dst);
                for (label, _) in &mut srcs {
                    if self.tac.label(*label) == old_label {
                        *label = new_label;
                    }
                }
                self.tac.arena[id.0] = Tac::Op(Op::Phi { srcs, dst });
            }
        }
        self.contents[before].push(new_label);
        self.contents[before].extend(moved);
    }

    fn is_memory_fixed(&self, each: &Loop) -> bool {
        each.blocks.iter().all(|idx| {
            self.tac
                .ops(&self.contents[idx])
                .all(|op| !changes_memory(self.vars, op))
        })
    }

    // Whether an instruction only makes an address which can be part of whatever
    // uses it.
    fn is_free(&self, op: &Op) -> bool {
        match op {
            Op::GetAddr { .. } => true,
            Op::AddPtr { rhs, .. } => int_constant(self.tac, *rhs).is_some(),
            _ => false,
        }
    }

    // Whether an instruction does the same thing each time round, and can be done
    // before the loop even if the loop wouldn't have got as far as doing it.
    fn can_move(
        &self,
        op: &Op,
        each: &Loop,
        free: &HashMap<VarId, TacId>,
        can_load: bool,
    ) -> bool {
        let is_allowed = match op {
            // These are usually part of a jump.
            _ if op.is_comparison() => false,
            // Dividing by zero traps, and so can dividing by -1.
            Op::Binary {
                op: BinaryOp::Divide | BinaryOp::Modulo,
                ty,
                rhs,
                ..
            } => {
                is_fp_type(ty)
                    || int_constant(self.tac, *rhs)
                        .is_some_and(|value| value as i64 > 0)
            }
            Op::Unary { .. }
            | Op::Binary { .. }
            | Op::AddPtr { .. }
            | Op::GetAddr { .. } => true,
            Op::Load { .. } => can_load,
            _ => false,
        };

        is_allowed
            && !is_volatile_access(self.tac, op)
            && op
                .target()
                .is_some_and(|dst| self.vars.value(dst).is_some())
            && op.sources().into_iter().all(|src| {
                self.is_fixed(src, each)
                    || self.vars.get(src).is_some_and(|v| free.contains_key(&v))
            })
    }

    // Whether an operand is a constant, or a value from outside the loop.
    fn is_fixed(&self, id: TacId, each: &Loop) -> bool {
        match self.vars.get(id) {
            Some(var) => {
                self.vars.values.contains(var)
                    && self.set_in[var]
                        .is_none_or(|idx| !each.blocks.contains(idx))
            }
            None => true,
        }
    }

    // Moves an instruction, after any free addresses which it uses.
    fn move_with_addresses(&mut self, id: TacId, moving: &mut Moving) {
        let op = self.tac.op(id).unwrap();
        let dst = op.target().and_then(|dst| self.vars.get(dst));
        for var in op.sources().into_iter().filter_map(|id| self.vars.get(id)) {
            if let Some(address) = moving.free.remove(&var) {
                if let Some(idx) = self.set_in[var] {
                    self.contents[idx].retain(|id| *id != address);
                }
                self.move_with_addresses(address, moving);
            }
        }

        if let Some(var) = dst {
            self.set_in[var] = Some(moving.before);
        }
        moving.moved.push(id);
    }

    fn move_from_loop(&mut self, each: &Loop) -> bool {
        let Some(before) = self.block_before(each) else {
            return false;
        };
        let is_memory_fixed = self.is_memory_fixed(each);
        let mut moving = Moving {
            before,
            moved: Vec::new(),
            free: HashMap::new(),
        };

        for idx in each.always_run.iter() {
            // The first block is always run, so a bad pointer would be used anyway.
            let can_load = is_memory_fixed && idx == each.first;

            // What comes after a jump is from a loop inside this one, and might not
            // always be run.
            let mut is_after_jump = false;

            for id in std::mem::take(&mut self.contents[idx]) {
                let op = self.tac.op(id).filter(|op| {
                    is_after_jump |= !op.jump_labels().is_empty();
                    !is_after_jump
                        && self.can_move(op, each, &moving.free, can_load)
                });
                match op {
                    Some(op) if !self.is_free(op) => {
                        self.move_with_addresses(id, &mut moving);
                    }
                    Some(op) => {
                        self.contents[idx].push(id);
                        let var = op.target().and_then(|id| self.vars.get(id));
                        moving.free.extend(var.map(|var| (var, id)));
                    }
                    None => self.contents[idx].push(id),
                }
            }
        }

        let changed = !moving.moved.is_empty();
        if changed {
            self.put_before(before, each.first, moving.moved);
        }
        changed
    }
}

// Moves instructions which do the same thing each time round a loop to before it.
pub fn run(tac: &mut TacArena, body: &mut Vec<TacId>, vars: &Vars) -> bool {
    let blocks = cfg::build(tac, body);
    let mut loops = flow::find_loops(&blocks);
    // Those inside others come first, so that things can move out of both.
    loops.sort_by_key(|each| each.blocks.iter().count());

    let contents: Vec<Vec<TacId>> = blocks
        .iter()
        .map(|block| body[block.ops.clone()].to_vec())
        .collect();
    let mut set_in: Vec<Option<usize>> = vec![None; vars.len()];
    for (idx, ops) in contents.iter().enumerate() {
        for op in tac.ops(ops) {
            if let Some(var) = op.target().and_then(|dst| vars.get(dst)) {
                set_in[var] = Some(idx);
            }
        }
    }

    let mut mover = Mover {
        tac,
        vars,
        blocks: &blocks,
        contents,
        set_in,
    };
    let mut changed = false;
    for each in &loops {
        changed |= mover.move_from_loop(each);
    }

    if changed {
        *body = mover.contents.concat();
    }
    changed
}
