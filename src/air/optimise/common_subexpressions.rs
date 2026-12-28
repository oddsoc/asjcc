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
use super::{VarId, Vars, is_interchangeable, is_volatile_access};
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
        tac: &TacArena,
        vars: &Vars,
        op: &Op,
        nr_changes: usize,
    ) -> Option<Self> {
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
                .map(|src| fixed_value(tac, vars, src))
                .collect::<Option<_>>()?,
        };

        Some(Self {
            kind,
            operands,
            from: from.as_ref().map(shape_of),
            to: shape_of(&tac.operand_type(op.target()?)),
        })
    }

    // What would read back something which was just stored, and what it would get.
    fn stored(
        tac: &TacArena,
        vars: &Vars,
        op: &Op,
        nr_changes: usize,
    ) -> Option<(Self, TacId)> {
        let (kind, operands, ty, src) = match op {
            Op::Store { ty, src, dst } => {
                let ptr = fixed_value(tac, vars, *dst)?;
                (Kind::Load(nr_changes), vec![ptr], ty, *src)
            }
            Op::CopyToOffset { ty, src, dst, off } => {
                let var = vars.get(*dst)?;
                (Kind::Member(var, *off, nr_changes), Vec::new(), ty, *src)
            }
            _ => return None,
        };
        fixed_value(tac, vars, src)?;

        if is_volatile_access(tac, op)
            || !is_interchangeable(&tac.operand_type(src), ty)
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
fn fixed_value(tac: &TacArena, vars: &Vars, id: TacId) -> Option<Value> {
    value_of(tac, vars, id).filter(|value| match value {
        Value::Var(var) => vars.values.contains(*var),
        Value::Const(_) => true,
    })
}

fn changes_memory(vars: &Vars, op: &Op) -> bool {
    matches!(
        op,
        Op::Call { .. }
            | Op::Store { .. }
            | Op::SetStack { .. }
            | Op::VaStart { .. }
            | Op::VaArg { .. }
    ) || op.synchronises()
        || op.target().is_some_and(|dst| vars.value(dst).is_none())
}

// Uses the result of an instruction again if a later one in the same block does the
// same thing. Keeping results for longer than that takes registers from other
// things.
pub fn run(tac: &mut TacArena, body: &[TacId], vars: &Vars) -> bool {
    let mut changed = false;
    let mut nr_changes = 0;

    for block in cfg::build(tac, body) {
        let mut results: HashMap<Expression, TacId> = HashMap::new();

        for id in &body[block.ops] {
            let Some(op) = tac.op(*id) else {
                continue;
            };
            if changes_memory(vars, op) {
                nr_changes += 1;
            }
            if let Some((expression, src)) =
                Expression::stored(tac, vars, op, nr_changes)
            {
                results.insert(expression, src);
            }

            let Some(dst) = op.target().filter(|id| vars.value(*id).is_some())
            else {
                continue;
            };
            let Some(expression) = Expression::new(tac, vars, op, nr_changes)
            else {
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
