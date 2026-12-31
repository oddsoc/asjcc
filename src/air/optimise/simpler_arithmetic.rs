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

mod division;

use super::constant_folding::int_constant;
use super::{Vars, is_interchangeable, is_volatile_access};
use crate::air::*;
use crate::ast::BinaryOp;

// The furthest which a constant can be from the rest of an address, in bytes. On CHERI
// a pointer can't be used again if it's gone too far outside what it points into.
const MAX_OFFSET: u64 = 2047;

struct Simplifier<'a> {
    air: &'a mut AirArena,
    body: Vec<AirId>,
    vars: &'a Vars,
    // The instruction which sets each value.
    set_by: Vec<Option<AirId>>,
    // Which values are only used to find something in an array.
    is_index: Vec<bool>,
}

impl Simplifier<'_> {
    fn emit(&mut self, op: Op) {
        let id = self.air.new_op(op);
        self.body.push(id);
    }

    fn integer(&mut self, ty: &TypeRef, value: u64) -> AirId {
        self.air.new_integer(unqualified_type(ty), value)
    }

    fn emit_binary(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: AirId,
        rhs: AirId,
        dst: AirId,
    ) {
        let ty = ty.clone();
        self.emit(Op::Binary {
            op,
            ty,
            lhs,
            rhs,
            dst,
        });
    }

    fn copy_constant(&mut self, ty: &TypeRef, value: u64, dst: AirId) {
        let src = self.integer(ty, value);
        self.emit(Op::Copy { src, dst });
    }

    fn with_constant(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: AirId,
        value: u64,
        dst: AirId,
    ) {
        let rhs = self.integer(ty, value);
        self.emit_binary(op, ty, lhs, rhs, dst);
    }

    fn tmp(&mut self, ty: &TypeRef) -> AirId {
        self.air.new_var(ty, "simpler")
    }

    // Shifting rounds down, but division rounds towards zero. Adding one less than
    // the divisor to a negative number first makes them the same.
    fn divide_signed(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: AirId,
        divisor: u64,
        dst: AirId,
    ) {
        let last_bit = size_of(ty) as u64 * 8 - 1;
        let (sign, bias, sum) = (self.tmp(ty), self.tmp(ty), self.tmp(ty));
        self.with_constant(BinaryOp::RightShift, ty, lhs, last_bit, sign);
        self.with_constant(BinaryOp::And, ty, sign, divisor - 1, bias);
        self.emit_binary(BinaryOp::Add, ty, lhs, bias, sum);

        if op == BinaryOp::Divide {
            let count = divisor.ilog2() as u64;
            self.with_constant(BinaryOp::RightShift, ty, sum, count, dst);
        } else {
            let low = self.tmp(ty);
            self.with_constant(BinaryOp::And, ty, sum, divisor - 1, low);
            self.emit_binary(BinaryOp::Subtract, ty, low, bias, dst);
        }
    }

    // Emits something simpler than an operation with a constant on the right, if
    // there is anything.
    fn simplify(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: AirId,
        value: u64,
        dst: AirId,
    ) -> bool {
        use BinaryOp::*;

        let all_bits = u64::MAX >> (64 - size_of(ty) * 8);
        let value = value & all_bits;
        let is_positive = !is_signed(ty) || value <= all_bits >> 1;
        let is_power = value.is_power_of_two() && is_positive;

        match (op, value) {
            (Add | Subtract | Or | Xor | LeftShift | RightShift, 0)
            | (Multiply | Divide, 1) => {
                self.emit(Op::Copy { src: lhs, dst });
            }
            (And, _) if value == all_bits => {
                self.emit(Op::Copy { src: lhs, dst });
            }
            (Multiply | And, 0) | (Modulo, 1) => {
                self.copy_constant(ty, 0, dst);
            }
            (Multiply, _) if value.is_power_of_two() => {
                let count = value.ilog2() as u64;
                self.with_constant(LeftShift, ty, lhs, count, dst);
            }
            (Divide | Modulo, _) if is_power && is_signed(ty) => {
                self.divide_signed(op, ty, lhs, value, dst);
            }
            (Divide, _) if is_power => {
                let count = value.ilog2() as u64;
                self.with_constant(RightShift, ty, lhs, count, dst);
            }
            (Modulo, _) if is_power => {
                self.with_constant(And, ty, lhs, value - 1, dst);
            }
            // Anything larger than this only goes into a number once, if at all.
            (Divide | Modulo, 3..) if value <= all_bits >> 1 => {
                self.divide_by_multiplying(op, ty, lhs, value, dst);
            }
            _ => return false,
        }
        true
    }

    // What sets a value, if that only uses things which can't have changed since.
    fn setter(&self, id: AirId) -> Option<Op> {
        let op = self.air.op(self.set_by[self.vars.value(id)?]?)?;
        let is_fixed = |id: &AirId| {
            self.vars.value(*id).is_some()
                || matches!(
                    &self.air[*id],
                    Air::Operand(
                        Operand::Integer { .. }
                            | Operand::Float(_)
                            | Operand::Double(_)
                    )
                )
        };
        op.sources().iter().all(is_fixed).then(|| op.clone())
    }

    // Does the same as an instruction and the one which sets its operand, if they
    // undo each other or can be done together.
    fn replace_unary(&mut self, op: UnaryOp, src: AirId, dst: AirId) -> bool {
        match (op, self.setter(src)) {
            (
                UnaryOp::Complement | UnaryOp::Negate,
                Some(Op::Unary {
                    op: first,
                    src: value,
                    ..
                }),
            ) if op == first => {
                let types =
                    [value, src, dst].map(|id| self.air.operand_type(id));
                if is_fp_type(&types[0])
                    || !is_interchangeable(&types[0], &types[1])
                    || !is_interchangeable(&types[0], &types[2])
                {
                    return false;
                }
                self.emit(Op::Copy { src: value, dst });
            }
            (
                UnaryOp::Not,
                Some(Op::Unary {
                    op: UnaryOp::Not,
                    src: value,
                    ..
                }),
            ) => {
                let ty = self.air.operand_type(value);
                if is_fp_type(&ty) || is_in_parts(&ty) {
                    return false;
                }
                self.with_constant(BinaryOp::NotEq, &ty, value, 0, dst);
            }
            (
                UnaryOp::Not,
                Some(Op::Binary {
                    op, ty, lhs, rhs, ..
                }),
            ) => {
                let Some(opposite) = op
                    .opposite()
                    .filter(|_| op.is_equality() || !is_fp_type(&ty))
                else {
                    return false;
                };
                self.emit_binary(opposite, &ty, lhs, rhs, dst);
            }
            _ => return false,
        }
        true
    }

    // Adds the constant part of an index last, since that can be done as part of using
    // the address. What's before it might then be the same for other elements.
    fn split_index(
        &mut self,
        lhs: AirId,
        rhs: AirId,
        scale: usize,
        dst: AirId,
    ) -> bool {
        let is_index = |id: AirId| {
            self.vars
                .value(id)
                .is_some_and(|var| self.is_index.get(var) == Some(&true))
        };
        // Adding to an int is only the same afterwards if it can't wrap round.
        let (sum, extends) = match self.setter(rhs) {
            Some(Op::Unary {
                op: UnaryOp::SignExt,
                src,
                ..
            }) => (src, true),
            _ => (rhs, false),
        };
        let Some(Op::Binary {
            op,
            ty,
            lhs: index,
            rhs: constant,
            ..
        }) = self.setter(sum)
        else {
            return false;
        };
        let can_wrap = size_of(&ty) != 8
            && !(extends && size_of(&ty) == 4 && is_signed(&ty));
        if is_fp_type(&ty) || can_wrap || !is_index(rhs) || !is_index(sum) {
            return false;
        }
        let Some(constant) = int_constant(self.air, constant) else {
            return false;
        };
        let constant = match op {
            BinaryOp::Add => constant as i64,
            BinaryOp::Subtract => (constant as i64).wrapping_neg(),
            _ => return false,
        };
        let Some(off) = constant
            .checked_mul(scale as i64)
            .filter(|off| off.unsigned_abs() <= MAX_OFFSET)
        else {
            return false;
        };

        let index = if extends {
            let long = self.air.new_var_like(rhs, "index");
            self.emit(Op::Unary {
                op: UnaryOp::SignExt,
                src: index,
                dst: long,
            });
            long
        } else {
            index
        };
        let elem = self.air.new_var_like(dst, "elem");
        self.emit(Op::AddPtr {
            lhs,
            rhs: index,
            scale,
            dst: elem,
        });
        let add = self.air.new_offset(elem, off, dst);
        self.body.push(add);
        true
    }

    // Does the same as an instruction in a simpler way, if there is one.
    fn replace(&mut self, id: AirId) -> bool {
        let op = self
            .air
            .op(id)
            .filter(|op| !is_volatile_access(self.air, op))
            .cloned();
        let (op, ty, lhs, rhs, dst) = match op {
            Some(Op::Unary { op, src, dst }) => {
                return self.replace_unary(op, src, dst);
            }
            Some(Op::Binary {
                op,
                ty,
                lhs,
                rhs,
                dst,
            }) => (op, ty, lhs, rhs, dst),
            Some(Op::AddPtr {
                lhs,
                rhs,
                scale,
                dst,
            }) => return self.split_index(lhs, rhs, scale, dst),
            _ => return false,
        };
        if is_fp_type(&ty) || !matches!(size_of(&ty), 4 | 8) {
            return false;
        }

        if let Some(value) = int_constant(self.air, rhs) {
            return self.simplify(op, &ty, lhs, value, dst);
        }

        // Constants go on the right.
        let is_commutative = matches!(
            op,
            BinaryOp::Add
                | BinaryOp::Multiply
                | BinaryOp::And
                | BinaryOp::Or
                | BinaryOp::Xor
        );
        match int_constant(self.air, lhs) {
            Some(value) if is_commutative => {
                if !self.simplify(op, &ty, rhs, value, dst) {
                    self.with_constant(op, &ty, rhs, value, dst);
                }
                true
            }
            _ => false,
        }
    }
}

// Finds which values are only used as an index, or are extended for that.
fn find_indices(air: &AirArena, body: &[AirId], vars: &Vars) -> Vec<bool> {
    let mut is_index = vec![true; vars.len()];
    let mut extended = Vec::new();
    for op in air.ops(body) {
        let others = match op {
            Op::AddPtr { lhs, .. } => vec![*lhs],
            Op::Unary {
                op: UnaryOp::SignExt,
                src,
                dst,
            } => {
                extended.push((*src, *dst));
                Vec::new()
            }
            op => op.sources(),
        };
        for var in others.into_iter().filter_map(|id| vars.get(id)) {
            is_index[var] = false;
        }
    }
    for (src, dst) in extended {
        if let (Some(src), Some(dst)) = (vars.get(src), vars.get(dst)) {
            is_index[src] &= is_index[dst];
        }
    }
    is_index
}

// This makes new variables if it changes anything.
pub(super) fn run(
    air: &mut AirArena,
    body: &mut Vec<AirId>,
    vars: &Vars,
) -> bool {
    let mut simplifier = Simplifier {
        set_by: vars.setters(air, body),
        is_index: find_indices(air, body, vars),
        vars,
        air,
        body: Vec::with_capacity(body.len()),
    };
    let mut changed = false;

    for id in body.iter() {
        if simplifier.replace(*id) {
            changed = true;
        } else {
            simplifier.body.push(*id);
        }
    }

    *body = simplifier.body;
    changed
}
