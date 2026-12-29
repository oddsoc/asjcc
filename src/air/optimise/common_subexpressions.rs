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
use super::{
    VarId, Vars, changes_memory, is_interchangeable, is_volatile_access,
};
use crate::air::cfg;
use crate::air::*;
use crate::ast::BinaryOp;

#[derive(PartialEq, Eq, Hash)]
enum Kind {
    Unary(UnaryOp),
    Binary(BinaryOp),
    // Adds a multiple of this.
    AddPtr(usize),
    AddressOf(VarId),
    // These read memory, which has been changed this many times.
    Load(usize),
    Member(VarId, usize, usize),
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
    fn new(
        air: &AirArena,
        vars: &Vars,
        op: &Op,
        nr_changes: usize,
    ) -> Option<Self> {
        if is_volatile_access(air, op) {
            return None;
        }

        let (kind, from) = match op {
            // Comparing something again is better than keeping the result, since
            // it's usually part of a jump.
            _ if op.is_comparison() => return None,
            Op::Unary { op, src, .. } => {
                (Kind::Unary(*op), Some(air.operand_type(*src)))
            }
            Op::Binary { op, ty, .. } => (Kind::Binary(*op), Some(ty.clone())),
            Op::AddPtr { scale, .. } => (Kind::AddPtr(*scale), None),
            Op::GetAddr { src, .. } => (Kind::AddressOf(vars.get(*src)?), None),
            Op::Load { ty, .. } => (Kind::Load(nr_changes), Some(ty.clone())),
            Op::CopyFromOffset { ty, src, off, .. } => (
                Kind::Member(vars.get(*src)?, *off, nr_changes),
                Some(ty.clone()),
            ),
            _ => return None,
        };

        let operands = match op {
            Op::CopyFromOffset { .. } => Vec::new(),
            _ => op
                .sources()
                .into_iter()
                .map(|src| fixed_value(air, vars, src))
                .collect::<Option<_>>()?,
        };

        Some(Self {
            kind,
            operands,
            from: from.as_ref().map(shape_of),
            to: shape_of(&air.operand_type(op.target()?)),
        })
    }

    // What would read back something which was just stored, and what it would get.
    fn stored(
        air: &AirArena,
        vars: &Vars,
        op: &Op,
        nr_changes: usize,
    ) -> Option<(Self, AirId)> {
        let (kind, operands, ty, src) = match op {
            Op::Store { ty, src, dst } => {
                let ptr = fixed_value(air, vars, *dst)?;
                (Kind::Load(nr_changes), vec![ptr], ty, *src)
            }
            Op::CopyToOffset { ty, src, dst, off } => {
                let var = vars.get(*dst)?;
                (Kind::Member(var, *off, nr_changes), Vec::new(), ty, *src)
            }
            _ => return None,
        };
        fixed_value(air, vars, src)?;

        if is_volatile_access(air, op)
            || !is_interchangeable(&air.operand_type(src), ty)
        {
            return None;
        }

        let shape = shape_of(ty);
        let expression = Self {
            kind,
            operands,
            from: Some(shape),
            to: shape,
        };
        Some((expression, src))
    }
}

// The value of an operand, unless it's in memory, which could be different the
// next time.
fn fixed_value(air: &AirArena, vars: &Vars, id: AirId) -> Option<Value> {
    value_of(air, vars, id).filter(|value| match value {
        Value::Var(var) => vars.values.contains(*var),
        Value::Const(_) => true,
    })
}

// Uses the result of an instruction again if a later one in the same block does the
// same thing. Keeping results for longer than that takes registers from other
// things.
pub fn run(air: &mut AirArena, body: &[AirId], vars: &Vars) -> bool {
    let mut changed = false;
    let mut nr_changes = 0;

    for block in cfg::build(air, body) {
        let mut results: HashMap<Expression, AirId> = HashMap::new();

        for id in &body[block.ops] {
            let Some(op) = air.op(*id) else {
                continue;
            };
            if changes_memory(vars, op) {
                nr_changes += 1;
            }
            if let Some((expression, src)) =
                Expression::stored(air, vars, op, nr_changes)
            {
                results.insert(expression, src);
            }

            let Some(dst) = op.target().filter(|id| vars.value(*id).is_some())
            else {
                continue;
            };
            let Some(expression) = Expression::new(air, vars, op, nr_changes)
            else {
                continue;
            };

            if let Some(src) = results.get(&expression) {
                air.arena[id.0] = Air::Op(Op::Copy { src: *src, dst });
                changed = true;
            } else {
                results.insert(expression, dst);
            }
        }
    }

    changed
}
