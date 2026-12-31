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

// Works out the length of a string literal, instead of calling strlen. This has to
// know what sets each value, so it can't be done along with the other constants.

use super::Vars;
use crate::air::inline::called_name;
use crate::air::*;

// Whether the program has its own version of a function, which could do something else.
pub(super) fn is_defined(air: &AirArena, name: &str) -> bool {
    air.top_level
        .iter()
        .filter_map(|id| air.function(*id))
        .any(|function| function.name == name)
}

fn literal_length(air: &AirArena, name: &str) -> Option<u64> {
    let data = air.top_level.iter().find_map(|id| match &air[*id] {
        Air::Object(Object::Data(data)) if data.name == name => Some(data),
        _ => None,
    })?;
    let [(_, value)] = data.inits[..] else {
        return None;
    };
    let Air::Operand(Operand::Str(bytes)) = &air[value] else {
        return None;
    };
    let length = bytes.iter().position(|byte| *byte == 0);
    Some(length.unwrap_or(bytes.len()) as u64)
}

fn is_strlen(air: &AirArena, op: &Op) -> bool {
    matches!(op, Op::Call { ty, func, args, .. }
        if called_name(air, *func) == Some("strlen")
            && args.len() == 1
            && is_unqualified_match(ty, &long_type(false)))
}

pub(super) fn run(air: &mut AirArena, body: &[AirId], vars: &Vars) -> bool {
    if !air.ops(body).any(|op| is_strlen(air, op)) || is_defined(air, "strlen")
    {
        return false;
    }

    let set_by = vars.setters(air, body);
    let length = |air: &AirArena, op: &Op| {
        let Op::Call { args, dst, .. } = op else {
            return None;
        };
        let setter = set_by[vars.value(args[0])?]?;
        let Some(Op::GetAddr { src, .. }) = air.op(setter) else {
            return None;
        };
        let Air::Operand(Operand::Sym(_, name)) = &air[*src] else {
            return None;
        };
        // Anything else could be changed.
        if !name.starts_with(STRING_PREFIX) {
            return None;
        }
        Some((literal_length(air, name)?, (*dst)?))
    };

    let mut changed = false;
    for id in body {
        if let Some(op) = air.op(*id).filter(|op| is_strlen(air, op))
            && let Some((length, dst)) = length(air, op)
        {
            let src = air.new_integer(long_type(false), length);
            air[*id] = Air::Op(Op::Copy { src, dst });
            changed = true;
        }
    }
    changed
}
