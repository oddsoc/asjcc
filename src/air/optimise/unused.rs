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

use crate::air::*;

// What a function or some data refers to by name.
pub fn references<'a>(air: &'a AirArena, object: &'a Object) -> Vec<&'a str> {
    let mut names = Vec::new();
    let mut pending: Vec<AirId> = match object {
        Object::Function(function) => air
            .ops(&function.body)
            .flat_map(|op| op.operands())
            .collect(),
        Object::Data(data) => {
            data.inits.iter().map(|(_, value)| *value).collect()
        }
    };

    while let Some(id) = pending.pop() {
        match &air[id] {
            Air::Operand(Operand::SubObject { base, .. }) => {
                pending.push(*base)
            }
            Air::Operand(
                Operand::Sym(_, name) | Operand::ThreadLocal(_, name),
            ) => names.push(name.as_str()),
            _ => {}
        }
    }

    names
}

// Removes the functions and data which only this file could use, but doesn't, and
// those which could only be inlined.
pub fn remove(air: &mut AirArena) {
    let mut local: HashMap<&str, usize> = HashMap::new();
    let mut pending = Vec::new();

    for (idx, object) in air.objects.iter().enumerate() {
        match object {
            Object::Function(Function {
                visibility: Visibility::InlineOnly,
                ..
            }) => {}
            Object::Function(Function {
                name,
                visibility: Visibility::File,
                ..
            })
            | Object::Data(Data {
                name,
                is_global: false,
                ..
            }) => {
                local.insert(name, idx);
            }
            _ => pending.push(idx),
        }
    }

    let mut used = vec![false; air.objects.len()];
    pending.iter().for_each(|idx| used[*idx] = true);
    while let Some(idx) = pending.pop() {
        for name in references(air, &air.objects[idx]) {
            if let Some(idx) = local.get(name)
                && !std::mem::replace(&mut used[*idx], true)
            {
                pending.push(*idx);
            }
        }
    }

    let mut used = used.into_iter();
    air.objects.retain(|_| used.next() == Some(true));
}
