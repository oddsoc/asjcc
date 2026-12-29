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

// Finds out what the bounds of capabilities need to be.

use std::collections::{HashMap, HashSet};

use super::lower::extend;
use crate::air::{self, Air, AirArena, AirId};
use crate::mir::addressing::pseudo_name;
use crate::types::size_of;

// This includes the variables which are only used through a pointer, and what a
// call returns even if that isn't used.
pub fn largest_object(air: &AirArena, body: &[AirId]) -> usize {
    let size_of_objects = |op: &air::Op| {
        let pointee = match op {
            air::Op::GetAddr { src, .. } => Some(*src),
            _ => None,
        };
        let result = match op {
            air::Op::Call { ty, .. } => size_of(ty),
            _ => 0,
        };
        op.sources()
            .into_iter()
            .chain(op.target())
            .chain(pointee)
            .filter(|id| pseudo_name(air, *id).is_some())
            .map(|id| size_of(&air.operand_type(id)))
            .fold(result, usize::max)
    };
    air.ops(body).map(size_of_objects).max().unwrap_or(0)
}

// Finds the pointers to variables which are only ever used at a known offset
// that's inside the variable, which are fine without bounds.
pub fn find_contained(
    air: &AirArena,
    body: &[AirId],
    foldable: &HashSet<String>,
) -> HashSet<String> {
    struct Pointer<'a> {
        origin: &'a str,
        size: usize,
        off: i64,
    }
    let mut pointers: HashMap<&str, Pointer> = HashMap::new();
    let mut origins = HashSet::new();
    let mut escaped = HashSet::new();

    let foldable_name =
        |id| pseudo_name(air, id).filter(|name| foldable.contains(*name));

    for op in air.ops(body) {
        let (ptr, size) = match op {
            air::Op::GetAddr { src, dst, .. } => {
                if let Some(origin) = foldable_name(*dst) {
                    let size = size_of(&air.operand_type(*src));
                    let off = 0;
                    pointers.insert(origin, Pointer { origin, size, off });
                    origins.insert(origin);
                }
                continue;
            }
            air::Op::AddPtr {
                lhs,
                rhs,
                scale,
                dst,
            } => {
                let Some(ptr) =
                    pseudo_name(air, *lhs).and_then(|p| pointers.get(p))
                else {
                    continue;
                };
                let Pointer { origin, size, off } = *ptr;
                match (&air[*rhs], foldable_name(*dst)) {
                    (
                        Air::Operand(air::Operand::Integer { ty, value }),
                        Some(name),
                    ) => {
                        let distance =
                            extend(*value, ty).wrapping_mul(*scale as i64);
                        let off = off.wrapping_add(distance);
                        pointers.insert(name, Pointer { origin, size, off });
                    }
                    _ => {
                        escaped.insert(origin);
                    }
                }
                continue;
            }
            air::Op::Load { src, dst, .. } => {
                (*src, size_of(&air.operand_type(*dst)))
            }
            air::Op::Store { ty, dst, .. } => (*dst, size_of(ty)),
            _ => continue,
        };

        if let Some(ptr) = pseudo_name(air, ptr).and_then(|p| pointers.get(p))
            && (ptr.off < 0 || ptr.off as usize + size > ptr.size)
        {
            escaped.insert(ptr.origin);
        }
    }

    origins
        .difference(&escaped)
        .map(|s| s.to_string())
        .collect()
}
