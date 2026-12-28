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

use super::copy_propagation::{Value, value_of};
use super::{VarId, Vars, is_volatile_access};
use crate::air::cfg;
use crate::air::tac::*;
use crate::ast::BinaryOp;
use crate::types::*;

#[derive(PartialEq, Eq, Hash)]
enum Kind {
    Unary(UnaryOp),
    Binary(BinaryOp),
    // Adds a multiple of this.
    AddPtr(usize),
    AddressOf(VarId),
}

// The size of a type, whether it's signed, and whether it's floating point.
type Shape = (usize, bool, bool);

fn shape_of(ty: &TypeRef) -> Shape {
    (size_of(ty), is_signed(ty), is_fp_type(ty))
}

// Two instructions with the same one of these give the same result.
#[derive(PartialEq, Eq, Hash)]
struct Expression {
    kind: Kind,
    operands: Vec<Value>,
    from: Option<Shape>,
    to: Shape,
}

impl Expression {
    fn new(tac: &TacArena, vars: &Vars, op: &Op) -> Option<Self> {
        if is_volatile_access(tac, op) {
            return None;
        }

        let (kind, from) = match op {
            // Comparing something again is better than keeping the result, since
            // it's usually part of a jump.
            _ if op.is_comparison() => return None,
            Op::Unary { op, src, .. } => {
                (Kind::Unary(*op), Some(tac.operand_type(*src)))
            }
            Op::Binary { op, ty, .. } => (Kind::Binary(*op), Some(ty.clone())),
            Op::AddPtr { scale, .. } => (Kind::AddPtr(*scale), None),
            Op::GetAddr { src, .. } => (Kind::AddressOf(vars.get(*src)?), None),
            _ => return None,
        };

        // What's in memory could be different the next time.
        let operands: Option<Vec<Value>> = op
            .sources()
            .into_iter()
            .map(|src| {
                value_of(tac, vars, src).filter(|value| match value {
                    Value::Var(var) => vars.values.contains(*var),
                    Value::Const(_) => true,
                })
            })
            .collect();

        Some(Self {
            kind,
            operands: operands?,
            from: from.as_ref().map(shape_of),
            to: shape_of(&tac.operand_type(op.target()?)),
        })
    }
}

// Uses the result of an instruction again if a later one in the same block does the
// same thing. Keeping results for longer than that takes registers from other
// things.
pub fn run(tac: &mut TacArena, body: &[TacId], vars: &Vars) -> bool {
    let mut changed = false;

    for block in cfg::build(tac, body) {
        let mut results: HashMap<Expression, TacId> = HashMap::new();

        for id in &body[block.ops] {
            let Some(op) = tac.op(*id) else {
                continue;
            };
            let Some(dst) = op.target().filter(|id| vars.value(*id).is_some())
            else {
                continue;
            };
            let Some(expression) = Expression::new(tac, vars, op) else {
                continue;
            };

            if let Some(src) = results.get(&expression) {
                tac.arena[id.0] = Tac::Op(Op::Copy { src: *src, dst });
                changed = true;
            } else {
                results.insert(expression, dst);
            }
        }
    }

    changed
}
