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

// Uses instructions in place of calls to the functions in <math.h> which have one.
// This is done before anything is inlined, so that what calls them is short.

use std::collections::HashSet;

use crate::air::inline::called_name;
use crate::air::*;

// The instruction which does the same as a function, and the type of its argument
// and its result.
fn instruction(name: &str) -> Option<(UnaryOp, TypeRef)> {
    Some(match name {
        "fabs" => (UnaryOp::Absolute, double_type()),
        "fabsf" => (UnaryOp::Absolute, float_type()),
        _ => return None,
    })
}

struct Replacer<'a> {
    air: &'a mut AirArena,
    // A program's own versions of these could do something else.
    defined: &'a HashSet<String>,
}

impl Replacer<'_> {
    // Adds something which does the same as a call, if it's to one of these.
    fn replace(&mut self, id: AirId, body: &mut Vec<AirId>) -> bool {
        let Some(Op::Call {
            ty,
            func,
            args,
            dst: Some(dst),
            ..
        }) = self.air.op(id)
        else {
            return false;
        };
        let Some((op, instruction_ty)) = called_name(self.air, *func)
            .filter(|name| !self.defined.contains(*name))
            .and_then(instruction)
        else {
            return false;
        };
        let &[src] = &args[..] else {
            return false;
        };
        if !is_unqualified_match(ty, &instruction_ty)
            || !is_unqualified_match(
                &self.air.operand_type(src),
                &instruction_ty,
            )
        {
            return false;
        }

        let dst = *dst;
        body.push(self.air.new_op(Op::Unary { op, src, dst }));
        true
    }
}

pub fn run(stage: &mut AirStage) {
    let air = &mut stage.air;
    let defined: HashSet<String> = air
        .top_level
        .iter()
        .filter_map(|id| Some(air.function(*id)?.name.clone()))
        .collect();

    air.update_functions(|air, _, body| {
        let mut replacer = Replacer {
            air,
            defined: &defined,
        };
        for id in std::mem::take(body) {
            if !replacer.replace(id, body) {
                body.push(id);
            }
        }
    });
}
