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

use super::Simplifier;
use crate::air::tac::*;
use crate::ast::BinaryOp;
use crate::types::*;

// Multiplying by this and then dividing by a power of two gives the same result as
// a division, after rounding down.
struct Multiplier {
    value: u128,
    // How many bits to shift the upper half of the product by.
    shift: u32,
}

impl Multiplier {
    // Finds the smallest which is right for every number with this many bits, when
    // the product has twice the bits of a type. It can need one more bit than the
    // type has.
    fn new(divisor: u64, type_bits: u32, nr_bits: u32) -> Self {
        let divisor = divisor as u128;
        let mut shift = u128::BITS - (divisor - 1).leading_zeros();
        let scale = 1u128 << (type_bits + shift);
        let mut low = scale / divisor;
        let mut high = (scale + (1 << (type_bits + shift - nr_bits))) / divisor;

        while shift > 0 && low / 2 < high / 2 {
            low /= 2;
            high /= 2;
            shift -= 1;
        }
        Self { value: high, shift }
    }
}

impl Simplifier<'_> {
    fn binary(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
    ) -> TacId {
        let dst = self.tmp(ty);
        self.emit(Op::Binary {
            op,
            ty: ty.clone(),
            lhs,
            rhs,
            dst,
        });
        dst
    }

    fn by_constant(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: TacId,
        value: u64,
    ) -> TacId {
        let dst = self.tmp(ty);
        self.with_constant(op, ty, lhs, value, dst);
        dst
    }

    fn convert(&mut self, op: UnaryOp, src: TacId, ty: &TypeRef) -> TacId {
        let dst = self.tmp(ty);
        self.emit(Op::Unary { op, src, dst });
        dst
    }

    // The product of two 32 bit numbers fits in 64 bits.
    fn divide_int(&mut self, ty: &TypeRef, lhs: TacId, divisor: u64) -> TacId {
        let signed = is_signed(ty);
        let long_ty = long_type(signed);
        let extend = if signed {
            UnaryOp::SignExt
        } else {
            UnaryOp::ZeroExt
        };
        let multiplier = Multiplier::new(divisor, 32, 32 - signed as u32);
        let wide = self.convert(extend, lhs, &long_ty);

        let result = if multiplier.value <= 1 << 32 {
            let value = multiplier.value as u64;
            let shift = 32 + multiplier.shift as u64;
            let product =
                self.by_constant(BinaryOp::Multiply, &long_ty, wide, value);
            self.by_constant(BinaryOp::RightShift, &long_ty, product, shift)
        } else {
            // With this many bits to spare, there's no need to shift it.
            let value = u64::MAX / divisor + 1;
            self.by_constant(BinaryOp::MultiplyHigh, &long_ty, wide, value)
        };
        self.convert(UnaryOp::Truncate, result, ty)
    }

    fn divide_long(&mut self, ty: &TypeRef, lhs: TacId, divisor: u64) -> TacId {
        let multiplier =
            Multiplier::new(divisor, 64, 64 - is_signed(ty) as u32);
        let value = multiplier.value as u64;
        let mut shift = multiplier.shift as u64;
        let mut high = self.by_constant(BinaryOp::MultiplyHigh, ty, lhs, value);

        if is_signed(ty) {
            // The multiplier was taken to be negative if it uses the last bit.
            if value >> 63 != 0 {
                high = self.binary(BinaryOp::Add, ty, high, lhs);
            }
        } else if multiplier.value >> 64 != 0 {
            // Adds the rest of the product without going past the last bit.
            let rest = self.binary(BinaryOp::Subtract, ty, lhs, high);
            let half = self.by_constant(BinaryOp::RightShift, ty, rest, 1);
            high = self.binary(BinaryOp::Add, ty, half, high);
            shift -= 1;
        }
        self.by_constant(BinaryOp::RightShift, ty, high, shift)
    }

    // Divides by a positive number which isn't a power of two.
    pub(super) fn divide_by_multiplying(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: TacId,
        divisor: u64,
        dst: TacId,
    ) {
        let mut result = if size_of(ty) == 4 {
            self.divide_int(ty, lhs, divisor)
        } else {
            self.divide_long(ty, lhs, divisor)
        };
        // That rounded down, but negative numbers have to be rounded up.
        if is_signed(ty) {
            let last_bit = size_of(ty) as u64 * 8 - 1;
            let sign =
                self.by_constant(BinaryOp::RightShift, ty, lhs, last_bit);
            result = self.binary(BinaryOp::Subtract, ty, result, sign);
        }

        if op == BinaryOp::Divide {
            self.emit(Op::Copy { src: result, dst });
        } else {
            let rhs = self.by_constant(BinaryOp::Multiply, ty, result, divisor);
            self.emit(Op::Binary {
                op: BinaryOp::Subtract,
                ty: ty.clone(),
                lhs,
                rhs,
                dst,
            });
        }
    }
}
