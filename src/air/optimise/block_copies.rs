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

// Copies or sets a few bytes with loads and stores, instead of calling memcpy,
// memmove or memset. Nothing says how the pointers are aligned, so this is only for
// processors which don't mind.

use super::constant_folding::int_constant;
use super::is_volatile_access;
use super::string_lengths::is_defined;
use crate::air::inline::called_name;
use crate::air::*;

// The most loads and stores of each kind to use instead of a call.
const MAX_PIECES: usize = 4;

#[derive(Clone, Copy, PartialEq)]
enum Function {
    Copy,
    // What's copied from can overlap where it goes.
    Move,
    Set,
}

fn function(name: &str) -> Option<Function> {
    match name {
        "memcpy" => Some(Function::Copy),
        "memmove" => Some(Function::Move),
        "memset" => Some(Function::Set),
        _ => None,
    }
}

// Splits some bytes into integers, giving where each is and its type.
fn pieces(size: u64) -> Option<Vec<(i64, TypeRef)>> {
    let mut pieces = Vec::new();
    let mut off = 0;
    while off < size {
        if pieces.len() == MAX_PIECES {
            return None;
        }
        let ty = match size - off {
            8.. => long_type(false),
            4.. => int_type(false),
            2.. => short_type(false),
            _ => unsigned_char_type(),
        };
        pieces.push((off as i64, ty.clone()));
        off += size_of(&ty) as u64;
    }
    Some(pieces)
}

struct Copier<'a> {
    air: &'a mut AirArena,
    body: Vec<AirId>,
}

impl Copier<'_> {
    fn emit(&mut self, op: Op) {
        let id = self.air.new_op(op);
        self.body.push(id);
    }

    fn offset(&mut self, ptr: AirId, off: i64) -> AirId {
        if off == 0 {
            return ptr;
        }
        let place = self.air.new_var_like(ptr, "piece");
        let add = self.air.new_offset(ptr, off, place);
        self.body.push(add);
        place
    }

    fn load(&mut self, ptr: AirId, off: i64, ty: &TypeRef) -> AirId {
        let src = self.offset(ptr, off);
        let dst = self.air.new_var(ty, "copied");
        let ty = ty.clone();
        self.emit(Op::Load { ty, src, dst });
        dst
    }

    fn store(&mut self, src: AirId, ptr: AirId, off: i64, ty: &TypeRef) {
        let dst = self.offset(ptr, off);
        let ty = ty.clone();
        self.emit(Op::Store { ty, src, dst });
    }

    // Does the same as a call without making it, if that's possible.
    fn replace(&mut self, id: AirId) -> bool {
        let Some(
            op @ Op::Call {
                func, args, dst, ..
            },
        ) = self.air.op(id)
        else {
            return false;
        };
        let (&[to, from, size], dst) = (&args[..], *dst) else {
            return false;
        };
        let Some(name) = called_name(self.air, *func) else {
            return false;
        };
        let Some(function) = function(name)
            .filter(|_| !is_volatile_access(self.air, op))
            .filter(|_| !is_defined(self.air, name))
        else {
            return false;
        };
        let is_pointer =
            |id: AirId| is_pointer_type(&self.air.operand_type(id));
        let has_pointers =
            is_pointer(to) && (function == Function::Set || is_pointer(from));
        let Some(pieces) = int_constant(self.air, size).and_then(pieces) else {
            return false;
        };
        if !has_pointers {
            return false;
        }

        match function {
            Function::Copy => {
                for (off, ty) in pieces {
                    let value = self.load(from, off, &ty);
                    self.store(value, to, off, &ty);
                }
            }
            Function::Move => {
                let values: Vec<AirId> = pieces
                    .iter()
                    .map(|(off, ty)| self.load(from, *off, ty))
                    .collect();
                for (value, (off, ty)) in values.into_iter().zip(pieces) {
                    self.store(value, to, off, &ty);
                }
            }
            Function::Set => {
                let Some(byte) = int_constant(self.air, from) else {
                    return false;
                };
                // The same byte all the way along.
                let bits = (byte & 0xff) * (u64::MAX / 0xff);
                for (off, ty) in pieces {
                    let bits = bits >> (64 - size_of(&ty) * 8);
                    let value = self.air.new_integer(ty.clone(), bits);
                    self.store(value, to, off, &ty);
                }
            }
        }
        if let Some(dst) = dst {
            self.emit(Op::Copy { src: to, dst });
        }
        true
    }
}

// This makes new variables if it changes anything.
pub fn run(air: &mut AirArena, body: &mut Vec<AirId>) -> bool {
    let is_wanted = |op: &Op| {
        matches!(op, Op::Call { func, .. }
            if called_name(air, *func).and_then(function).is_some())
    };
    if !air.ops(body).any(is_wanted) {
        return false;
    }

    let mut copier = Copier {
        air,
        body: Vec::with_capacity(body.len()),
    };
    let mut changed = false;
    for id in body.iter() {
        if copier.replace(*id) {
            changed = true;
        } else {
            copier.body.push(*id);
        }
    }

    *body = copier.body;
    changed
}
