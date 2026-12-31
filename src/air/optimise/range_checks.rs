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

// Finds whether a number is in a range with one comparison instead of two. Taking
// away the lowest number in the range makes anything below it wrap round, so that
// without a sign it's more than the size of the range.

use super::constant_folding::{extend, int_constant};
use super::copy_propagation::value_of;
use super::{VarId, Vars};
use crate::air::cfg::{self, BlockEditor};
use crate::air::*;
use crate::ast::BinaryOp;

// The end of a range.
#[derive(Clone, Copy)]
enum Limit {
    Lowest(u64),
    Highest(u64),
}

// What a comparison says about a value.
struct Check {
    value: AirId,
    var: VarId,
    ty: TypeRef,
    limit: Limit,
}

// A block which ends with a test, and where it goes.
struct Test {
    expr: AirId,
    on_true: usize,
    on_false: usize,
}

impl Test {
    fn leads_to(&self, idx: usize) -> bool {
        self.on_true == idx || self.on_false == idx
    }
}

struct Joiner<'a> {
    code: BlockEditor<'a>,
    vars: &'a Vars,
    // The instruction which sets each value.
    set_by: Vec<Option<AirId>>,
}

impl Joiner<'_> {
    fn test(&self, idx: usize) -> Option<Test> {
        let last = *self.code.contents[idx].last()?;
        let Op::JumpIf { expr, when, label } = self.code.air.op(last)? else {
            return None;
        };
        let [a, b] = self.code.blocks[idx].succs[..] else {
            return None;
        };
        let is_target =
            |idx| self.code.label(idx) == self.code.air.label(*label);
        let (on_true, on_false) = if is_target(a) == *when {
            (a, b)
        } else {
            (b, a)
        };
        Some(Test {
            expr: *expr,
            on_true,
            on_false,
        })
    }

    // What's known about a value if a comparison of it with a constant is true, or
    // if it's false.
    fn check(&self, expr: AirId, is_true: bool) -> Option<Check> {
        let air = &*self.code.air;
        let Op::Binary {
            op, ty, lhs, rhs, ..
        } = air.op(self.set_by[self.vars.value(expr)?]?)?
        else {
            return None;
        };
        let size = size_of(ty);
        if is_fp_type(ty)
            || is_pointer_type(ty)
            || !matches!(size, 4 | 8)
            || size_of(&air.operand_type(*lhs)) != size
        {
            return None;
        }

        // The constant can have a different sign from the comparison.
        let signed = is_signed(ty);
        let constant = extend(int_constant(air, *rhs)?, size, signed);
        let highest = u64::MAX >> (64 - size * 8 + signed as usize);
        let lowest = if signed { !highest } else { 0 };
        let op = if is_true { *op } else { op.opposite()? };
        let limit = match op {
            BinaryOp::LessOrEq => Limit::Highest(constant),
            BinaryOp::GreaterOrEq => Limit::Lowest(constant),
            // Nothing is outside these.
            BinaryOp::Less if constant != lowest => {
                Limit::Highest(constant.wrapping_sub(1))
            }
            BinaryOp::Greater if constant != highest => {
                Limit::Lowest(constant.wrapping_add(1))
            }
            _ => return None,
        };
        Some(Check {
            value: *lhs,
            var: self.vars.value(*lhs)?,
            ty: ty.clone(),
            limit,
        })
    }

    // Whether a block only has a comparison and a jump which depends on it.
    fn only_compares(&self, idx: usize) -> bool {
        let ops: Vec<&Op> = self.code.ops(idx).collect();
        let [Op::Binary { op, dst, .. }, Op::JumpIf { expr, .. }] = ops[..]
        else {
            return false;
        };
        op.is_comparison()
            && self.vars.value(*dst).is_some()
            && self.vars.value(*dst) == self.vars.value(*expr)
    }

    // Whether the phis of a block get the same values from two others.
    fn is_same_from(&self, idx: usize, from: [usize; 2]) -> bool {
        let from = from.map(|idx| self.code.label(idx));
        self.code.ops(idx).all(|op| {
            let Op::Phi { srcs, .. } = op else {
                return true;
            };
            let [a, b] = from.map(|from| {
                srcs.iter()
                    .find(|(label, _)| self.code.air.label(*label) == from)
                    .and_then(|(_, src)| {
                        value_of(self.code.air, self.vars, *src)
                    })
            });
            a.is_some() && a == b
        })
    }

    // Makes the second of two tests do both of them, if together they find out
    // whether something is in a range. Gives which block that's in.
    fn join(&mut self, first: usize) -> Option<usize> {
        let test = self.test(first)?;
        let is_second = |idx: &usize| {
            *idx != 0
                && *idx != first
                && self.code.blocks[*idx].preds == [first]
                && self.only_compares(*idx)
        };
        let second =
            [test.on_true, test.on_false].into_iter().find(is_second)?;
        let outside = if test.on_true == second {
            test.on_false
        } else {
            test.on_true
        };
        let next = self.test(second)?;
        if !next.leads_to(outside)
            || !self.is_same_from(outside, [first, second])
        {
            return None;
        }

        // What's true of anything in the range.
        let is_true_inside = next.on_false == outside;
        let a = self.check(test.expr, test.on_true == second)?;
        let b = self.check(next.expr, is_true_inside)?;
        let signed = is_signed(&a.ty);
        if a.var != b.var
            || signed != is_signed(&b.ty)
            || size_of(&a.ty) != size_of(&b.ty)
        {
            return None;
        }
        let ((Limit::Lowest(lowest), Limit::Highest(highest))
        | (Limit::Highest(highest), Limit::Lowest(lowest))) =
            (a.limit, b.limit)
        else {
            return None;
        };
        let is_empty = if signed {
            lowest as i64 > highest as i64
        } else {
            lowest > highest
        };
        if is_empty {
            return None;
        }

        let in_range = self.add_range_check(
            second,
            &a,
            lowest,
            highest.wrapping_sub(lowest),
        );
        let last = *self.code.contents[second].last().unwrap();
        if let Some(Op::JumpIf { expr, when, .. }) = self.code.air.op_mut(last)
        {
            *expr = in_range;
            *when = *when == is_true_inside;
        }
        let label = self.code.label_block(second);
        let jump = self.code.air.new_op(Op::Jump(label));
        *self.code.contents[first].last_mut().unwrap() = jump;
        Some(second)
    }

    // Adds a comparison to the end of a block, before the jump.
    fn add_range_check(
        &mut self,
        idx: usize,
        check: &Check,
        lowest: u64,
        length: u64,
    ) -> AirId {
        let air = &mut *self.code.air;
        let size = size_of(&check.ty);
        let ty = if size == 8 {
            long_type(false)
        } else {
            int_type(false)
        };
        let mut ops = Vec::new();
        let mut value = check.value;
        if lowest != 0 {
            let offset = air.new_var(&ty, "offset");
            let subtract = Op::Binary {
                op: BinaryOp::Subtract,
                ty: ty.clone(),
                lhs: value,
                rhs: air.new_integer(ty.clone(), extend(lowest, size, false)),
                dst: offset,
            };
            ops.push(air.new_op(subtract));
            value = offset;
        }
        let in_range = air.new_var(&int_type(true), "in_range");
        let compare = Op::Binary {
            op: BinaryOp::LessOrEq,
            ty: ty.clone(),
            lhs: value,
            rhs: air.new_integer(ty, length),
            dst: in_range,
        };
        ops.push(air.new_op(compare));

        let end = self.code.contents[idx].len() - 1;
        self.code.contents[idx].splice(end..end, ops);
        in_range
    }
}

// This makes new variables if it changes anything.
pub(super) fn run(
    air: &mut AirArena,
    body: &mut Vec<AirId>,
    vars: &Vars,
) -> bool {
    let mut joiner = Joiner {
        set_by: vars.setters(air, body),
        code: BlockEditor::new(air, body),
        vars,
    };
    let mut joined = vec![false; joiner.code.blocks.len()];
    for idx in 0..joined.len() {
        if !joined[idx]
            && let Some(second) = joiner.join(idx)
        {
            joined[second] = true;
        }
    }
    if !joined.contains(&true) {
        return false;
    }

    *body = joiner.code.finish();
    cfg::prune_phis(air, body);
    true
}
