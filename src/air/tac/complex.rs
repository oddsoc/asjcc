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

// Works out complex numbers from their parts. A real operand isn't given an
// imaginary part, as an infinity multiplied by that would be a NaN.

use super::*;
use crate::long_double::Format;

impl TacGenerator<'_> {
    pub(super) fn complex(&mut self, parts: [TacId; 2]) -> TacId {
        let part_ty = unqualified_type(&self.operand_type(parts[0]));
        let dst = self.tmp_var(complex_type(&part_ty));
        for (idx, src) in parts.into_iter().enumerate() {
            self.emit_op(Op::CopyToOffset {
                ty: part_ty.clone(),
                src,
                dst,
                off: idx * size_of(&part_ty),
            });
        }
        self.complex_parts.insert(dst, parts);
        dst
    }

    fn parts(&mut self, val: TacId) -> [TacId; 2] {
        // Reading them back isn't needed if they've just been worked out.
        if let Some(parts) = self.complex_parts.get(&val) {
            return *parts;
        }
        let ty = real_type(&self.operand_type(val));
        [0, size_of(&ty)].map(|off| {
            let dst = self.tmp_var(ty.clone());
            self.emit_op(Op::CopyFromOffset {
                ty: ty.clone(),
                src: val,
                off,
                dst,
            });
            dst
        })
    }

    // The real part, and the imaginary one if it can have one.
    fn operand_parts(&mut self, val: TacId) -> (TacId, Option<TacId>) {
        if is_complex_type(&self.operand_type(val)) {
            let [real, imaginary] = self.parts(val);
            (real, Some(imaginary))
        } else {
            (val, None)
        }
    }

    pub(super) fn complex_constant(
        &mut self,
        ty: &TypeRef,
        parts: &[LongDouble; 2],
    ) -> TacId {
        let parts =
            parts.map(|part| self.operand(part_constant(&real_type(ty), part)));
        self.complex(parts)
    }

    // Either type can be complex.
    pub(super) fn cast_complex(
        &mut self,
        from_ty: &TypeRef,
        to_ty: &TypeRef,
        src: TacId,
    ) -> TacId {
        let part_ty = &real_type(to_ty);
        let (real, imaginary) = self.operand_parts(src);
        let from_part_ty = &real_type(from_ty);
        let real = self.cast(from_part_ty, part_ty, real);
        if !is_complex_type(to_ty) {
            return real;
        }
        let imaginary = match imaginary {
            Some(imaginary) => self.cast(from_part_ty, part_ty, imaginary),
            None => self.const_fp(part_ty, 0.0),
        };
        self.complex([real, imaginary])
    }

    pub(super) fn negate_complex(&mut self, val: TacId) -> TacId {
        let part_ty = real_type(&self.operand_type(val));
        let parts = self.parts(val);
        let parts = parts.map(|part| self.negate_value(&part_ty, part));
        self.complex(parts)
    }

    // An operation which has at least one complex operand. The parts of both have
    // the same type.
    pub(super) fn complex_op(
        &mut self,
        op: BinaryOp,
        lhs: TacId,
        rhs: TacId,
    ) -> TacId {
        let ty = &unqualified_type(&real_type(&self.operand_type(lhs)));
        let (a, b) = self.operand_parts(lhs);
        let (c, d) = self.operand_parts(rhs);

        if op.is_comparison() {
            let zero = self.const_fp(ty, 0.0);
            let real = self.binary(op, ty, a, c);
            let (b, d) = (b.unwrap_or(zero), d.unwrap_or(zero));
            let imaginary = self.binary(op, ty, b, d);
            let both = if op == BinaryOp::Equal {
                BinaryOp::And
            } else {
                BinaryOp::Or
            };
            return self.binary(both, &int_type(true), real, imaginary);
        }

        let parts = match (op, b, d) {
            (BinaryOp::Multiply, Some(b), Some(d)) => {
                return self.multiply_complex(ty, [a, b], [c, d]);
            }
            (BinaryOp::Divide, _, Some(d)) => {
                let b = b.unwrap_or_else(|| self.const_fp(ty, 0.0));
                return self.call_libgcc("div", ty, [a, b, c, d]);
            }
            (BinaryOp::Multiply | BinaryOp::Divide, Some(b), None) => {
                [self.binary(op, ty, a, c), self.binary(op, ty, b, c)]
            }
            (BinaryOp::Multiply, None, Some(d)) => {
                [self.binary(op, ty, a, c), self.binary(op, ty, a, d)]
            }
            (_, Some(b), Some(d)) => {
                [self.binary(op, ty, a, c), self.binary(op, ty, b, d)]
            }
            (_, Some(b), None) => [self.binary(op, ty, a, c), b],
            (BinaryOp::Subtract, None, Some(d)) => {
                [self.binary(op, ty, a, c), self.negate_value(ty, d)]
            }
            (_, None, Some(d)) => [self.binary(op, ty, a, c), d],
            (_, None, None) => unreachable!(),
        };
        self.complex(parts)
    }

    // If both parts are NaNs it could be because of an infinity, which a function
    // is left to sort out.
    fn multiply_complex(
        &mut self,
        ty: &TypeRef,
        [a, b]: [TacId; 2],
        [c, d]: [TacId; 2],
    ) -> TacId {
        let [ac, bd, ad, bc] = [(a, c), (b, d), (a, d), (b, c)]
            .map(|(l, r)| self.binary(BinaryOp::Multiply, ty, l, r));
        let real = self.binary(BinaryOp::Subtract, ty, ac, bd);
        let imaginary = self.binary(BinaryOp::Add, ty, ad, bc);

        let end = self.tac.new_label();
        let result = [real, imaginary].map(|part| {
            let result = self.tmp_var(ty.clone());
            self.emit_copy(part, result);
            result
        });
        for part in [real, imaginary] {
            let is_nan = self.binary(BinaryOp::NotEq, ty, part, part);
            self.jump_when(is_nan, false, end);
        }
        let called = self.call_libgcc("mul", ty, [a, b, c, d]);
        for (src, dst) in self.parts(called).into_iter().zip(result) {
            self.emit_copy(src, dst);
        }
        self.emit(end);
        self.complex(result)
    }

    fn call_libgcc(
        &mut self,
        name: &str,
        ty: &TypeRef,
        args: [TacId; 4],
    ) -> TacId {
        let mode = match abi().long_double_format {
            _ if is_float_type(ty) => 's',
            _ if is_double_type(ty) => 'd',
            Format::Extended => 'x',
            Format::Quad => 't',
        };
        let params = vec![ty.clone(); args.len()];
        self.call_function(
            &format!("__{name}{mode}c3"),
            params,
            args.to_vec(),
            complex_type(ty),
        )
    }
}

// A part of a constant which has this type.
pub(super) fn part_constant(ty: &TypeRef, part: LongDouble) -> Operand {
    if is_float_type(ty) {
        Operand::Float(part.to_f32())
    } else if is_double_type(ty) {
        Operand::Double(part.to_f64())
    } else {
        Operand::LongDouble(part)
    }
}
