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

use super::constant_folding::int_constant;
use super::{VarId, Vars, is_interchangeable, is_volatile_access};
use crate::air::cfg::{self, Block};
use crate::air::tac::*;
use crate::flow::{self, Loop};
use crate::types::*;

// What the distance to something in memory is from.
#[derive(Clone, Copy, PartialEq)]
enum Root {
    Object(VarId),
    // Where this value points to.
    Pointer(VarId),
}

// Something in memory which an instruction uses.
#[derive(Clone)]
struct Access {
    root: Root,
    off: i64,
    ty: TypeRef,
    // The variable that this is part of, if it's known.
    object: Option<VarId>,
    is_store: bool,
    // The object or pointer, as an operand.
    operand: TacId,
}

impl Access {
    fn is_same(&self, other: &Self) -> bool {
        self.root == other.root
            && self.off == other.off
            && is_interchangeable(&self.ty, &other.ty)
    }

    fn could_overlap(&self, other: &Self, vars: &Vars) -> bool {
        if self.root == other.root {
            let end = |access: &Self| access.off + size_of(&access.ty) as i64;
            return self.off < end(other) && other.off < end(self);
        }
        match (self.object, other.object) {
            (Some(a), Some(b)) => a == b,
            // A pointer could be to any variable which has had its address taken.
            (Some(var), None) | (None, Some(var)) => vars.aliased[var],
            (None, None) => true,
        }
    }
}

struct Finder<'a> {
    tac: &'a mut TacArena,
    vars: &'a Vars,
    blocks: &'a [Block],
    // What's in each block now.
    contents: Vec<Vec<TacId>>,
    // The block and instruction which set each value.
    set_by: Vec<Option<(usize, TacId)>>,
}

impl Finder<'_> {
    fn setter(&self, var: VarId) -> Option<&Op> {
        self.set_by[var].and_then(|(_, id)| self.tac.op(id))
    }

    // The variable which a pointer points into, if it's known.
    fn object(&self, mut ptr: TacId) -> Option<VarId> {
        loop {
            match self.setter(self.vars.value(ptr)?)? {
                Op::AddPtr { lhs, .. } => ptr = *lhs,
                Op::GetAddr { src, .. } => return self.vars.get(*src),
                _ => return None,
            }
        }
    }

    fn through_pointer(
        &self,
        mut ptr: TacId,
        ty: &TypeRef,
        is_store: bool,
    ) -> Option<Access> {
        let object = self.object(ptr);
        let mut off = 0i64;

        let (root, operand) = loop {
            let var = self.vars.value(ptr)?;
            match self.setter(var) {
                Some(Op::AddPtr {
                    lhs, rhs, scale, ..
                }) if let Some(index) = int_constant(self.tac, *rhs) => {
                    off = (index as i64)
                        .checked_mul(*scale as i64)
                        .and_then(|distance| off.checked_add(distance))?;
                    ptr = *lhs;
                }
                Some(Op::GetAddr { src, .. }) => {
                    break (Root::Object(self.vars.get(*src)?), *src);
                }
                _ => break (Root::Pointer(var), ptr),
            }
        };
        Some(Access {
            root,
            off,
            ty: ty.clone(),
            object,
            is_store,
            operand,
        })
    }

    // Uses part of a variable by name.
    fn by_name(
        &self,
        operand: TacId,
        off: usize,
        ty: &TypeRef,
        is_store: bool,
    ) -> Option<Access> {
        let var = self.vars.get(operand)?;
        (!self.vars.values.contains(var)).then(|| Access {
            root: Root::Object(var),
            off: off as i64,
            ty: ty.clone(),
            object: Some(var),
            is_store,
            operand,
        })
    }

    // Everything in memory which an instruction uses, or nothing if it isn't known.
    fn accesses(&self, op: &Op) -> Option<Vec<Access>> {
        let mut accesses = Vec::new();

        match op {
            Op::Call { .. }
            | Op::GetStack { .. }
            | Op::SetStack { .. }
            | Op::VaStart { .. }
            | Op::VaArg { .. } => return None,
            _ if op.synchronises() || is_volatile_access(self.tac, op) => {
                return None;
            }
            Op::Load { ty, src, .. } => {
                accesses.push(self.through_pointer(*src, ty, false)?);
            }
            Op::Store { ty, dst, .. } => {
                accesses.push(self.through_pointer(*dst, ty, true)?);
            }
            _ => {}
        }

        let (part, is_store) = match op {
            Op::CopyFromOffset { ty, src, off, .. } => {
                (Some((*src, *off, ty)), false)
            }
            Op::CopyToOffset { ty, dst, off, .. } => {
                (Some((*dst, *off, ty)), true)
            }
            _ => (None, false),
        };
        if let Some((operand, off, ty)) = part {
            accesses.extend(self.by_name(operand, off, ty, is_store));
        }

        let named = op.sources().into_iter().map(|id| (id, false));
        let target = op.target().into_iter().map(|id| (id, true));
        for (id, is_store) in named.chain(target) {
            if part.is_none_or(|(operand, ..)| operand != id) {
                let ty = self.tac.operand_type(id);
                accesses.extend(self.by_name(id, 0, &ty, is_store));
            }
        }
        Some(accesses)
    }

    fn is_from_loop(&self, var: VarId, each: &Loop) -> bool {
        self.set_by[var].is_some_and(|(idx, _)| each.blocks.contains(idx))
    }

    fn is_whole(&self, access: &Access) -> bool {
        let ty = self.tac.operand_type(access.operand);
        is_interchangeable(&ty, &access.ty) && !is_array_type(&ty)
    }

    // A variable without any parts might not be in memory itself, so it can't be
    // used as if it had another type.
    fn can_copy(&self, access: &Access) -> bool {
        let ty = self.tac.operand_type(access.operand);
        matches!(access.root, Root::Pointer(_))
            || self.is_whole(access)
            || is_in_parts(&ty)
            || is_array_type(&ty)
    }

    // Whether something could be kept in a register for the whole loop, given
    // everything which that uses.
    fn can_keep(&self, access: &Access, all: &[Access], each: &Loop) -> bool {
        fits_in_register(&access.ty)
            && self.can_copy(access)
            && access.off >= 0
            && !access.object.is_some_and(|var| self.vars.is_kept[var])
            && !matches!(access.root,
                Root::Pointer(var) if self.is_from_loop(var, each))
            && all.iter().all(|other| {
                access.is_same(other) || !access.could_overlap(other, self.vars)
            })
    }

    // Makes instructions which copy between memory and a register.
    fn copy(
        &mut self,
        access: &Access,
        kept: TacId,
        is_store: bool,
    ) -> Vec<TacId> {
        let ty = access.ty.clone();
        let mut ops = Vec::new();

        let op = match access.root {
            Root::Object(_) => {
                let is_whole = self.is_whole(access);
                let (object, off) = (access.operand, access.off as usize);
                match (is_whole, is_store) {
                    (true, true) => Op::Copy {
                        src: kept,
                        dst: object,
                    },
                    (true, false) => Op::Copy {
                        src: object,
                        dst: kept,
                    },
                    (false, true) => Op::CopyToOffset {
                        ty,
                        src: kept,
                        dst: object,
                        off,
                    },
                    (false, false) => Op::CopyFromOffset {
                        ty,
                        src: object,
                        off,
                        dst: kept,
                    },
                }
            }
            Root::Pointer(_) => {
                let mut ptr = access.operand;
                if access.off != 0 {
                    let rhs = self.tac.alloc(Tac::Operand(Operand::Integer {
                        ty: long_type(true),
                        value: access.off as u64,
                    }));
                    let dst = self.new_var(&self.tac.operand_type(ptr));
                    ops.push(self.tac.alloc(Tac::Op(Op::AddPtr {
                        lhs: ptr,
                        rhs,
                        scale: 1,
                        dst,
                    })));
                    ptr = dst;
                }
                if is_store {
                    Op::Store {
                        ty,
                        src: kept,
                        dst: ptr,
                    }
                } else {
                    Op::Load {
                        ty,
                        src: ptr,
                        dst: kept,
                    }
                }
            }
        };
        ops.push(self.tac.alloc(Tac::Op(op)));
        ops
    }

    fn new_var(&mut self, ty: &TypeRef) -> TacId {
        let name = format!(".kept.{}", self.tac.arena.len());
        let var = Operand::pseudo(unqualified_type(ty), name);
        self.tac.alloc(Tac::Operand(var))
    }

    // Uses a register instead of memory in an instruction.
    fn use_register(&mut self, id: TacId, access: &Access, kept: TacId) {
        let Some(op) = self.tac.op(id) else {
            return;
        };
        let found = self.accesses(op).unwrap_or_default();
        if !found.iter().any(|other| access.is_same(other)) {
            return;
        }

        let new_op = match op.clone() {
            Op::Load { dst, .. } => Op::Copy { src: kept, dst },
            Op::Store { src, .. } => Op::Copy { src, dst: kept },
            Op::CopyFromOffset { dst, .. } => Op::Copy { src: kept, dst },
            Op::CopyToOffset { src, .. } => Op::Copy { src, dst: kept },
            mut op => {
                op.update_operands(|id| {
                    if self.vars.get(*id) == access.object {
                        *id = kept;
                    }
                });
                op
            }
        };
        self.tac.arena[id.0] = Tac::Op(new_op);
    }

    // The only way out of a loop, if that's all there is.
    fn exit(&self, each: &Loop) -> Option<(usize, usize)> {
        let mut exits = each
            .blocks
            .iter()
            .flat_map(|idx| {
                let succs = self.blocks[idx].succs.iter();
                succs.map(move |succ| (idx, *succ))
            })
            .filter(|(_, to)| !each.blocks.contains(*to));
        let exit = exits.next()?;
        exits.next().is_none().then_some(exit)
    }

    // Finds something to keep in a register. The loop has to be sure to store it, or
    // it would be wrong to do so afterwards.
    fn find_total(&self, each: &Loop, exit: usize) -> Option<Access> {
        // If it can only end after a whole round, then all of the first one is run.
        let is_at_end = each.always_run.contains(exit)
            && self.blocks[exit].succs.contains(&each.first);
        let mut all = Vec::new();
        let mut certain = Vec::new();

        for idx in each.blocks.iter() {
            let is_certain = idx == each.first
                || (is_at_end && each.always_run.contains(idx));
            for op in self.tac.ops(&self.contents[idx]) {
                let accesses = self.accesses(op)?;
                if is_certain {
                    certain.extend(
                        accesses.iter().filter(|a| a.is_store).cloned(),
                    );
                }
                all.extend(accesses);
            }
        }
        certain
            .into_iter()
            .find(|access| self.can_keep(access, &all, each))
    }

    fn keep_total(&mut self, each: &Loop) -> bool {
        let Some(before) = cfg::block_before(self.blocks, each) else {
            return false;
        };
        let Some((from, to)) = self.exit(each) else {
            return false;
        };
        let edges = [(before, each.first), (from, to)];
        if !edges.iter().all(|(from, to)| {
            cfg::can_insert_between(
                self.tac,
                self.blocks,
                &self.contents,
                *from,
                *to,
            )
        }) {
            return false;
        }
        let Some(access) = self.find_total(each, from) else {
            return false;
        };

        let kept = self.new_var(&access.ty);
        for idx in each.blocks.iter() {
            for id in self.contents[idx].clone() {
                self.use_register(id, &access, kept);
            }
        }
        for ((from, to), is_store) in edges.into_iter().zip([false, true]) {
            let ops = self.copy(&access, kept, is_store);
            cfg::insert_between(
                self.tac,
                self.blocks,
                &mut self.contents,
                from,
                to,
                ops,
            );
        }
        true
    }
}

// Keeps something which a loop changes in memory in a register, until the loop ends.
// SSA form has to be built again if this changes anything.
pub fn run(tac: &mut TacArena, body: &mut Vec<TacId>, vars: &Vars) -> bool {
    let blocks = cfg::build(tac, body);
    let mut loops = flow::find_loops(&blocks);
    // Those inside others come first, so that things can move out of both.
    loops.sort_by_key(|each| each.blocks.iter().count());

    let contents: Vec<Vec<TacId>> = blocks
        .iter()
        .map(|block| body[block.ops.clone()].to_vec())
        .collect();
    let mut set_by = vec![None; vars.len()];
    for (idx, ops) in contents.iter().enumerate() {
        for id in ops {
            let dst = tac.op(*id).and_then(|op| op.target());
            if let Some(var) = dst.and_then(|dst| vars.value(dst)) {
                set_by[var] = Some((idx, *id));
            }
        }
    }

    let mut finder = Finder {
        tac,
        vars,
        blocks: &blocks,
        contents,
        set_by,
    };
    // Only one is done at a time, as the blocks aren't the same afterwards.
    let changed = loops.iter().any(|each| finder.keep_total(each));
    if changed {
        *body = finder.contents.concat();
    }
    changed
}
