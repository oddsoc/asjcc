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

use crate::air::cfg;
use crate::air::*;
use crate::ast::BinaryOp;

#[derive(Clone, Copy)]
pub(super) enum Const {
    Int { bits: u64, size: usize },
    Float(f32),
    Double(f64),
}

pub(super) enum Folded {
    No,
    Value(Const),
    // Where it always jumps to, or nothing if it never does.
    Jump(Option<LabelId>),
    // It's the same as this.
    Copy(AirId),
}

impl Const {
    fn bool(value: bool) -> Self {
        Self::Int {
            bits: value as u64,
            size: 4,
        }
    }

    fn is_zero(self) -> bool {
        match self {
            Self::Int { bits, size } => extend(bits, size, false) == 0,
            Self::Float(value) => value == 0.0,
            Self::Double(value) => value == 0.0,
        }
    }

    fn fp(ty: &TypeRef, value: f64) -> Self {
        if is_float_type(ty) {
            Self::Float(value as f32)
        } else {
            Self::Double(value)
        }
    }
}

// Extends a value of some size to 64 bits. Nothing larger has more than that.
pub(super) fn extend(bits: u64, size: usize, signed: bool) -> u64 {
    let shift = 64 - size.min(8) as u32 * 8;

    if signed {
        (((bits << shift) as i64) >> shift) as u64
    } else {
        (bits << shift) >> shift
    }
}

fn constant(air: &AirArena, id: AirId) -> Option<Const> {
    match &air[id] {
        Air::Operand(Operand::Integer { ty, value }) => Some(Const::Int {
            bits: *value,
            size: size_of(ty),
        }),
        Air::Operand(Operand::Float(value)) => Some(Const::Float(*value)),
        Air::Operand(Operand::Double(value)) => Some(Const::Double(*value)),
        _ => None,
    }
}

// The value of an integer constant, extended to 64 bits.
pub(super) fn int_constant(air: &AirArena, id: AirId) -> Option<u64> {
    match constant(air, id)? {
        Const::Int { bits, size } => {
            Some(extend(bits, size, is_signed(&air.operand_type(id))))
        }
        _ => None,
    }
}

fn fold_binary(
    op: BinaryOp,
    ty: &TypeRef,
    lhs: Const,
    rhs: Const,
) -> Option<Const> {
    let fold_fp = |lhs: f64, rhs: f64| {
        if op.is_comparison() {
            return Some(Const::bool(op.is_true(lhs.partial_cmp(&rhs))));
        }
        let value = match op {
            BinaryOp::Xor => f64::from_bits(lhs.to_bits() ^ rhs.to_bits()),
            _ => op.fold_fp(lhs, rhs)?,
        };
        Some(Const::Double(value))
    };

    match (lhs, rhs) {
        (Const::Double(lhs), Const::Double(rhs)) => fold_fp(lhs, rhs),
        // Rounding the result for doubles gives the one for floats.
        (Const::Float(lhs), Const::Float(rhs)) => {
            match fold_fp(lhs as f64, rhs as f64) {
                Some(Const::Double(value)) => Some(Const::Float(value as f32)),
                value => value,
            }
        }
        (Const::Int { bits: lhs, size }, Const::Int { bits: rhs, .. }) => {
            let signed = is_signed(ty);
            let lhs = extend(lhs, size, signed);
            let rhs = match op {
                // The processor ignores the upper bits of a shift count.
                BinaryOp::LeftShift | BinaryOp::RightShift => {
                    rhs & (size.max(4) as u64 * 8 - 1)
                }
                _ => extend(rhs, size, signed),
            };

            // Dividing the most negative value by -1 traps, so leave it to do
            // that.
            if matches!(op, BinaryOp::Divide | BinaryOp::Modulo)
                && signed
                && rhs == u64::MAX
                && lhs == extend(1 << (size * 8 - 1), size, true)
            {
                return None;
            }

            let bits = op.fold_int(lhs, rhs, signed)?;
            Some(if op.is_comparison() {
                Const::bool(bits != 0)
            } else {
                Const::Int { bits, size }
            })
        }
        _ => None,
    }
}

// Out of range conversions are left alone as their result is undefined.
fn fp_to_int(value: f64, size: usize) -> Option<Const> {
    let limit = 2f64.powi(size as i32 * 8 - 1);
    let value = value.trunc();

    (-limit..limit).contains(&value).then_some(Const::Int {
        bits: value as i64 as u64,
        size,
    })
}

fn fold_unary(
    air: &AirArena,
    op: UnaryOp,
    src: AirId,
    dst: AirId,
) -> Option<Const> {
    let value = constant(air, src)?;

    // Conversions to a long double are left until run time.
    let dst_ty = air.operand_type(dst);
    if is_long_double_type(&dst_ty) {
        return None;
    }

    if op == UnaryOp::Not {
        return Some(Const::bool(value.is_zero()));
    }

    let fold_fp = |value: f64| match op {
        UnaryOp::FpToInt => fp_to_int(value, size_of(&dst_ty)),
        UnaryOp::FpToFp => Some(Const::fp(&dst_ty, value)),
        UnaryOp::SquareRoot if value >= 0.0 => {
            Some(Const::fp(&dst_ty, value.sqrt()))
        }
        UnaryOp::Absolute => Some(Const::fp(&dst_ty, value.abs())),
        _ => None,
    };

    match value {
        Const::Float(value) => fold_fp(value as f64),
        Const::Double(value) => fold_fp(value),
        Const::Int { bits, size } => {
            let signed = is_signed(&air.operand_type(src));
            let value = extend(bits, size, signed);

            let bits = match op {
                UnaryOp::Complement => !value,
                UnaryOp::Negate => value.wrapping_neg(),
                UnaryOp::Truncate => value,
                UnaryOp::SignExt | UnaryOp::ZeroExt => {
                    return Some(Const::Int {
                        bits: value,
                        size: 8,
                    });
                }
                UnaryOp::IntToFp => {
                    // Going via double could round to a float twice.
                    return Some(match (is_float_type(&dst_ty), signed) {
                        (true, true) => Const::Float(value as i64 as f32),
                        (true, false) => Const::Float(value as f32),
                        (false, true) => Const::Double(value as i64 as f64),
                        (false, false) => Const::Double(value as f64),
                    });
                }
                _ => return None,
            };
            Some(Const::Int { bits, size })
        }
    }
}

// Gives a constant the type of what it's copied to.
fn fold_copy(air: &AirArena, src: AirId, dst: AirId) -> Option<Const> {
    let Const::Int { bits, size } = constant(air, src)? else {
        return None;
    };
    let (src_ty, dst_ty) = (air.operand_type(src), air.operand_type(dst));
    let bits = extend(bits, size, is_signed(&src_ty));

    (!is_long_double_type(&dst_ty)
        && !super::is_interchangeable(&src_ty, &dst_ty))
    .then_some(Const::Int { bits, size })
}

pub(super) fn fold(air: &AirArena, op: &Op) -> Folded {
    let value = match op {
        Op::JumpIf { expr, when, label } => {
            return constant(air, *expr).map_or(Folded::No, |c| {
                Folded::Jump((c.is_zero() != *when).then_some(*label))
            });
        }
        Op::Switch {
            expr,
            cases,
            default,
        } => {
            let Some(Const::Int { bits, size }) = constant(air, *expr) else {
                return Folded::No;
            };
            let value = extend(bits, size, is_signed(&air.operand_type(*expr)));
            let case = cases.iter().find(|(case, _)| *case == value);
            return Folded::Jump(Some(case.map_or(*default, |c| c.1)));
        }
        Op::Unary { op, src, dst } => fold_unary(air, *op, *src, *dst),
        Op::Copy { src, dst } => fold_copy(air, *src, *dst),
        Op::Binary {
            op, ty, lhs, rhs, ..
        } => constant(air, *lhs)
            .zip(constant(air, *rhs))
            .and_then(|(lhs, rhs)| fold_binary(*op, ty, lhs, rhs)),
        Op::Select {
            op,
            ty,
            lhs,
            rhs,
            on_true,
            on_false,
            ..
        } => {
            return constant(air, *lhs)
                .zip(constant(air, *rhs))
                .and_then(|(lhs, rhs)| fold_binary(*op, ty, lhs, rhs))
                .map_or(Folded::No, |c| {
                    Folded::Copy(if c.is_zero() { *on_false } else { *on_true })
                });
        }
        Op::AddPtr {
            lhs, rhs, scale, ..
        } => match (constant(air, *lhs), constant(air, *rhs)) {
            (
                Some(Const::Int { bits: lhs, size }),
                Some(Const::Int { bits: rhs, .. }),
            ) => {
                let off = extend(rhs, size, false).wrapping_mul(*scale as u64);
                let bits = extend(lhs, size, false).wrapping_add(off);
                Some(Const::Int { bits, size })
            }
            _ => None,
        },
        _ => None,
    };

    value.map_or(Folded::No, Folded::Value)
}

// Makes an operand of some type for a constant.
pub(super) fn new_operand(
    air: &mut AirArena,
    value: Const,
    ty: TypeRef,
) -> AirId {
    let operand = match value {
        Const::Float(value) => Operand::Float(value),
        Const::Double(value) => Operand::Double(value),
        Const::Int { bits, .. } => Operand::Integer {
            value: extend(bits, size_of(&ty), is_signed(&ty)),
            ty,
        },
    };
    air.new_operand(operand)
}

pub fn run(air: &mut AirArena, body: &mut Vec<AirId>) -> bool {
    let mut changed = false;
    let mut has_new_jumps = false;

    body.retain(|id| {
        let Some(op) = air.op(*id) else {
            return true;
        };

        let new_op = match fold(air, op) {
            Folded::No => return true,
            Folded::Jump(None) => {
                has_new_jumps = true;
                return false;
            }
            Folded::Jump(Some(label)) => {
                has_new_jumps = true;
                Op::Jump(label)
            }
            Folded::Copy(src) => Op::Copy {
                src,
                dst: op.target().unwrap(),
            },
            Folded::Value(value) => {
                let dst = op.target().unwrap();
                let ty = air.operand_type(dst);
                let src = new_operand(air, value, ty);
                Op::Copy { src, dst }
            }
        };

        air[*id] = Air::Op(new_op);
        changed = true;
        true
    });

    if has_new_jumps {
        cfg::prune_phis(air, body);
    }

    changed || has_new_jumps
}
