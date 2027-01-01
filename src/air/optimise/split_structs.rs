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

// Splits structs, complex numbers and short arrays into their parts, so that each
// part can be a value instead of being in memory. A copy of the whole thing is then
// a copy of each part. Padding isn't copied.
//
// A call or a return needs everything in one place, so a new variable is filled in
// for those. If that's more work than it saves then nothing is split.

use super::{VarId, Vars, is_interchangeable, is_volatile_access};
use crate::air::*;

// Something with more parts than this is quicker to copy as a whole. On CHERI, this
// also leaves out any array of bytes which is large enough for a capability.
const MAX_PARTS: usize = 8;

#[derive(Clone)]
struct Part {
    off: usize,
    ty: TypeRef,
}

// Lists the parts of a type, returning false if it can't be split.
fn add_parts(ty: &TypeRef, off: usize, parts: &mut Vec<Part>) -> bool {
    if is_atomic(ty) || is_volatile(ty) {
        return false;
    }

    let mut add_elements = |len: usize| {
        let elem_ty = as_base_type(ty);
        len <= MAX_PARTS
            && (0..len).all(|i| {
                add_parts(&elem_ty, off + i * size_of(&elem_ty), parts)
            })
    };
    match &ty.kind {
        TypeKind::Array(len) => add_elements(*len),
        TypeKind::Complex => add_elements(2),
        TypeKind::Struct(def) => {
            !def.is_union()
                && def.members().iter().all(|member| {
                    member.bits.is_none()
                        && add_parts(&member.ty, off + member.offset, parts)
                })
        }
        _ => {
            parts.push(Part {
                off,
                ty: ty.clone(),
            });
            parts.len() <= MAX_PARTS
                && fits_in_register(ty)
                && off.is_multiple_of(alignment_of(ty))
        }
    }
}

fn parts_of(ty: &TypeRef) -> Option<Vec<Part>> {
    let mut parts = Vec::new();
    (add_parts(ty, 0, &mut parts) && !parts.is_empty()).then_some(parts)
}

pub(super) fn can_split(ty: &TypeRef) -> bool {
    (is_in_parts(ty) || is_array_type(ty)) && parts_of(ty).is_some()
}

#[derive(Clone, Copy)]
enum Place {
    // All of an operand.
    Whole(AirId),
    // At an offset into a variable.
    Part(AirId, usize),
    Pointer(AirId),
}

// The type which an instruction copies, and where from and to.
fn as_copy(air: &AirArena, op: &Op) -> Option<(TypeRef, Place, Place)> {
    use Place::*;

    Some(match op {
        Op::Copy { src, dst } => {
            (air.operand_type(*dst), Whole(*src), Whole(*dst))
        }
        Op::CopyToOffset { ty, src, dst, off } => {
            (ty.clone(), Whole(*src), Part(*dst, *off))
        }
        Op::CopyFromOffset { ty, src, off, dst } => {
            (ty.clone(), Part(*src, *off), Whole(*dst))
        }
        Op::Load { ty, src, dst } => (ty.clone(), Pointer(*src), Whole(*dst)),
        Op::Store { ty, src, dst } => (ty.clone(), Whole(*src), Pointer(*dst)),
        _ => return None,
    })
}

// The parts of each variable which is going to be split.
struct Splitter<'a> {
    vars: &'a Vars,
    parts: Vec<Option<Vec<Part>>>,
}

impl Splitter<'_> {
    fn split_var(&self, id: AirId) -> Option<VarId> {
        self.vars.get(id).filter(|var| self.parts[*var].is_some())
    }

    // The variable at one end of a copy, and which of its parts are used, if it's
    // being split. The parts are missing if they don't match the type.
    fn find_parts(
        &self,
        place: Place,
        ty: &TypeRef,
    ) -> Option<(VarId, Option<usize>)> {
        let (id, off) = match place {
            Place::Whole(id) => (id, 0),
            Place::Part(id, off) => (id, off),
            Place::Pointer(_) => return None,
        };
        let var = self.split_var(id)?;
        let parts = self.parts[var].as_ref()?;

        let first = parts.iter().position(|part| part.off == off);
        let is_match = |first: &usize| {
            parts_of(ty).is_some_and(|used| {
                used.len() <= parts.len() - first
                    && used.iter().zip(&parts[*first..]).all(|(used, part)| {
                        off + used.off == part.off
                            && is_interchangeable(&used.ty, &part.ty)
                    })
            })
        };
        Some((var, first.filter(is_match)))
    }

    // Leaves out anything which is used in a way that needs it to be in memory.
    fn check_uses(&mut self, air: &AirArena, body: &[AirId]) {
        for op in air.ops(body) {
            let used: Vec<VarId> = op
                .operands()
                .into_iter()
                .filter_map(|id| self.split_var(id))
                .collect();
            if used.is_empty() {
                continue;
            }

            let mut can_split = !is_volatile_access(air, op);
            if let Some((ty, src, dst)) = as_copy(air, op) {
                can_split &= [src, dst].iter().all(|place| {
                    self.find_parts(*place, &ty)
                        .is_none_or(|(_, first)| first.is_some())
                });
            } else {
                can_split &= matches!(
                    op,
                    Op::Call { .. } | Op::VaArg { .. } | Op::Return(..)
                );
            }
            if !can_split {
                for var in used {
                    self.parts[var] = None;
                }
            }
        }
    }

    // How many more loads and stores there are now than if each was split.
    fn savings(
        &self,
        air: &AirArena,
        params: &[AirId],
        body: &[AirId],
    ) -> Vec<isize> {
        let mut savings = vec![0; self.vars.len()];
        let nr_parts = |var: VarId| {
            self.parts[var].as_ref().map_or(0, |parts| parts.len()) as isize
        };

        for var in params.iter().filter_map(|id| self.split_var(*id)) {
            savings[var] -= nr_parts(var);
        }
        for op in air.ops(body) {
            let Some((ty, src, dst)) = as_copy(air, op) else {
                // The parts of an argument probably have to be loaded as well,
                // since few registers are kept across a call.
                let cost = if matches!(op, Op::Call { .. }) { 2 } else { 1 };
                for var in
                    op.sources().iter().filter_map(|id| self.split_var(*id))
                {
                    savings[var] -= cost * nr_parts(var);
                }
                if let Some(var) = op.target().and_then(|id| self.split_var(id))
                {
                    savings[var] -= nr_parts(var);
                }
                continue;
            };

            let ends = [src, dst].map(|place| self.find_parts(place, &ty));
            let is_whole = is_in_parts(&ty) || is_array_type(&ty);
            let old = if is_whole {
                2 * size_of(&ty).div_ceil(8)
            } else {
                1
            };
            // The other end of the copy might still be in memory.
            let new = match ends {
                [Some(_), Some(_)] => 0,
                _ if is_whole => parts_of(&ty).map_or(0, |parts| parts.len()),
                _ => 0,
            };
            for (var, _) in ends.into_iter().flatten() {
                savings[var] += old as isize - new as isize;
            }
        }
        savings
    }

    // Splitting one can depend on whether another is split.
    fn choose(&mut self, air: &AirArena, params: &[AirId], body: &[AirId]) {
        loop {
            let mut changed = false;
            let savings = self.savings(air, params, body);
            for (parts, saved) in self.parts.iter_mut().zip(savings) {
                if parts.is_some() && saved <= 0 {
                    *parts = None;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
    }
}

// Rewrites the instructions which use what's been split.
struct Rewriter<'a> {
    air: &'a mut AirArena,
    splitter: Splitter<'a>,
    // The new variables for each part.
    values: Vec<Vec<AirId>>,
    body: Vec<AirId>,
}

impl Rewriter<'_> {
    fn emit(&mut self, op: Op) {
        let id = self.air.new_op(op);
        self.body.push(id);
    }

    // The variable or constant which is one of the parts of what's being copied, if
    // it isn't in memory with the others.
    fn value_at(
        &self,
        place: Place,
        ty: &TypeRef,
        idx: usize,
    ) -> Option<AirId> {
        if let Some((var, first)) = self.splitter.find_parts(place, ty) {
            return Some(self.values[var][first? + idx]);
        }
        match place {
            Place::Whole(id) if !is_in_parts(ty) && !is_array_type(ty) => {
                Some(id)
            }
            _ => None,
        }
    }

    fn pointer_to(&mut self, ptr: AirId, off: usize) -> AirId {
        if off == 0 {
            return ptr;
        }
        let dst = self.air.new_var_like(ptr, "tmp");
        let id = self.air.new_offset(ptr, off as i64, dst);
        self.body.push(id);
        dst
    }

    // Copies one part at a time.
    fn copy(&mut self, ty: &TypeRef, from: Place, to: Place) {
        for (idx, part) in parts_of(ty).unwrap().into_iter().enumerate() {
            let src = self.value_at(from, ty, idx);
            let dst = self.value_at(to, ty, idx);
            let ty = part.ty;

            let op = match (src, dst, from, to) {
                (Some(src), Some(dst), ..) => Op::Copy { src, dst },
                (Some(src), None, _, Place::Whole(dst)) => {
                    let off = part.off;
                    Op::CopyToOffset { ty, src, dst, off }
                }
                (Some(src), None, _, Place::Part(dst, off)) => {
                    let off = off + part.off;
                    Op::CopyToOffset { ty, src, dst, off }
                }
                (Some(src), None, _, Place::Pointer(ptr)) => {
                    let dst = self.pointer_to(ptr, part.off);
                    Op::Store { ty, src, dst }
                }
                (None, Some(dst), Place::Whole(src), _) => {
                    let off = part.off;
                    Op::CopyFromOffset { ty, src, off, dst }
                }
                (None, Some(dst), Place::Part(src, off), _) => {
                    let off = off + part.off;
                    Op::CopyFromOffset { ty, src, off, dst }
                }
                (None, Some(dst), Place::Pointer(ptr), _) => {
                    let src = self.pointer_to(ptr, part.off);
                    Op::Load { ty, src, dst }
                }
                (None, None, ..) => unreachable!(),
            };
            self.emit(op);
        }
    }

    // Copies all of something which has been split to or from another variable.
    fn copy_whole(&mut self, src: AirId, dst: AirId) {
        let ty = self.air.operand_type(dst);
        self.copy(&ty, Place::Whole(src), Place::Whole(dst));
    }

    fn rewrite(&mut self, id: AirId) {
        let op = self.air.op(id).filter(|op| {
            op.operands()
                .iter()
                .any(|id| self.splitter.split_var(*id).is_some())
        });
        let Some(mut op) = op.cloned() else {
            self.body.push(id);
            return;
        };
        if let Some((ty, from, to)) = as_copy(self.air, &op) {
            self.copy(&ty, from, to);
            return;
        }

        for src in op.sources_mut() {
            if self.splitter.split_var(*src).is_some() {
                let whole = self.air.new_var_like(*src, "whole");
                self.copy_whole(*src, whole);
                *src = whole;
            }
        }
        let mut result = None;
        if let Some(dst) = op.target_mut()
            && self.splitter.split_var(*dst).is_some()
        {
            let whole = self.air.new_var_like(*dst, "whole");
            result = Some((whole, *dst));
            *dst = whole;
        }

        self.air[id] = Air::Op(op);
        self.body.push(id);
        if let Some((whole, dst)) = result {
            self.copy_whole(whole, dst);
        }
    }
}

// The new variables can be set more than once, so SSA form has to be built again if
// this changes anything.
pub fn run(
    air: &mut AirArena,
    params: &[AirId],
    body: &mut Vec<AirId>,
    vars: &Vars,
) -> bool {
    let parts = (0..vars.len())
        .map(|var| {
            let ty = &vars.types[var];
            (!vars.aliased[var] && can_split(ty)).then(|| parts_of(ty))?
        })
        .collect();
    let mut splitter = Splitter { vars, parts };
    splitter.check_uses(air, body);
    splitter.choose(air, params, body);
    if splitter.parts.iter().all(|parts| parts.is_none()) {
        return false;
    }

    let values = splitter
        .parts
        .iter()
        .map(|parts| {
            let parts = parts.iter().flatten();
            parts.map(|part| air.new_var(&part.ty, "part")).collect()
        })
        .collect();
    let mut rewriter = Rewriter {
        air,
        splitter,
        values,
        body: Vec::with_capacity(body.len()),
    };

    // A parameter still arrives in one piece.
    for param in params {
        if let Some(var) = rewriter.splitter.split_var(*param) {
            for (idx, part) in
                parts_of(&vars.types[var]).unwrap().into_iter().enumerate()
            {
                let dst = rewriter.values[var][idx];
                rewriter.emit(Op::CopyFromOffset {
                    ty: part.ty,
                    src: *param,
                    off: part.off,
                    dst,
                });
            }
        }
    }
    for id in body.iter() {
        rewriter.rewrite(*id);
    }
    *body = rewriter.body;
    true
}
