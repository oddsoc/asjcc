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

use std::collections::{HashMap, HashSet};

use crate::air::*;

// What a function or some data refers to by name.
pub fn references(air: &AirArena, object: AirId) -> Vec<&str> {
    let mut names = Vec::new();
    let mut pending = vec![object];

    while let Some(id) = pending.pop() {
        match &air[id] {
            Air::Object(Object::Function(function)) => {
                pending.extend(
                    air.ops(&function.body).flat_map(|op| op.operands()),
                );
            }
            Air::Object(Object::Data { init, .. }) => pending.push(*init),
            Air::Object(Object::StaticInitList(inits)) => pending.extend(inits),
            Air::Object(Object::StaticInit(_, value)) => pending.push(*value),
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
    let mut local: HashMap<&str, AirId> = HashMap::new();
    let mut pending = Vec::new();

    for id in &air.top_level {
        match &air[*id] {
            Air::Object(Object::Function(Function {
                is_inline_definition: true,
                ..
            })) => {}
            Air::Object(
                Object::Function(Function {
                    name,
                    is_global: false,
                    ..
                })
                | Object::Data {
                    name,
                    global: false,
                    ..
                },
            ) => {
                local.insert(name, *id);
            }
            _ => pending.push(*id),
        }
    }

    let mut used: HashSet<AirId> = pending.iter().copied().collect();
    while let Some(id) = pending.pop() {
        for name in references(air, id) {
            if let Some(id) = local.get(name)
                && used.insert(*id)
            {
                pending.push(*id);
            }
        }
    }

    air.top_level.retain(|id| used.contains(id));
}
