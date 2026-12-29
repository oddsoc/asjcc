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
use super::is_volatile_access;
use crate::air::tac::*;
use crate::ast::BinaryOp;
use crate::types::*;

struct Simplifier<'a> {
    tac: &'a mut TacArena,
    body: Vec<TacId>,
}

impl Simplifier<'_> {
    fn emit(&mut self, op: Op) {
        let id = self.tac.alloc(Tac::Op(op));
        self.body.push(id);
    }

    fn integer(&mut self, ty: &TypeRef, value: u64) -> TacId {
        let ty = unqualified_type(ty);
        self.tac.alloc(Tac::Operand(Operand::Integer { ty, value }))
    }

    fn copy_constant(&mut self, ty: &TypeRef, value: u64, dst: TacId) {
        let src = self.integer(ty, value);
        self.emit(Op::Copy { src, dst });
    }

    fn with_constant(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: TacId,
        value: u64,
        dst: TacId,
    ) {
        let (ty, rhs) = (ty.clone(), self.integer(ty, value));
        self.emit(Op::Binary {
            op,
            ty,
            lhs,
            rhs,
            dst,
        });
    }

    fn tmp(&mut self, ty: &TypeRef) -> TacId {
        let name = format!(".simpler.{}", self.tac.arena.len());
        let tmp = Operand::pseudo(unqualified_type(ty), name);
        self.tac.alloc(Tac::Operand(tmp))
    }

    // Shifting rounds down, but division rounds towards zero. Adding one less than
    // the divisor to a negative number first makes them the same.
    fn divide_signed(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: TacId,
        divisor: u64,
        dst: TacId,
    ) {
        let last_bit = size_of(ty) as u64 * 8 - 1;
        let (sign, bias, sum) = (self.tmp(ty), self.tmp(ty), self.tmp(ty));
        self.with_constant(BinaryOp::RightShift, ty, lhs, last_bit, sign);
        self.with_constant(BinaryOp::And, ty, sign, divisor - 1, bias);
        self.emit(Op::Binary {
            op: BinaryOp::Add,
            ty: ty.clone(),
            lhs,
            rhs: bias,
            dst: sum,
        });

        if op == BinaryOp::Divide {
            let count = divisor.ilog2() as u64;
            self.with_constant(BinaryOp::RightShift, ty, sum, count, dst);
        } else {
            let low = self.tmp(ty);
            self.with_constant(BinaryOp::And, ty, sum, divisor - 1, low);
            self.emit(Op::Binary {
                op: BinaryOp::Subtract,
                ty: ty.clone(),
                lhs: low,
                rhs: bias,
                dst,
            });
        }
    }

    // Emits something simpler than an operation with a constant on the right, if
    // there is anything.
    fn simplify(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: TacId,
        value: u64,
        dst: TacId,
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

    // Does the same as an instruction in a simpler way, if there is one.
    fn replace(&mut self, id: TacId) -> bool {
        let Some(Op::Binary {
            op,
            ty,
            lhs,
            rhs,
            dst,
        }) = self
            .tac
            .op(id)
            .filter(|op| !is_volatile_access(self.tac, op))
            .cloned()
        else {
            return false;
        };
        if is_fp_type(&ty) || !matches!(size_of(&ty), 4 | 8) {
            return false;
        }

        if let Some(value) = int_constant(self.tac, rhs) {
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
        match int_constant(self.tac, lhs) {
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

// This makes new variables if it changes anything.
pub fn run(tac: &mut TacArena, body: &mut Vec<TacId>) -> bool {
    let mut simplifier = Simplifier {
        tac,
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
