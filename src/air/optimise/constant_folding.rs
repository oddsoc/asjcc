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
use crate::air::tac::*;
use crate::types::*;

#[derive(Clone, Copy)]
enum Const {
    Int { bits: u64, size: usize },
    Float(f32),
    Double(f64),
}

enum Folded {
    No,
    Value(Const),
    // Where it always jumps to, or nothing if it never does.
    Jump(Option<TacId>),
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
fn extend(bits: u64, size: usize, signed: bool) -> u64 {
    let shift = 64 - size.min(8) as u32 * 8;

    if signed {
        (((bits << shift) as i64) >> shift) as u64
    } else {
        (bits << shift) >> shift
    }
}

fn constant(tac: &TacArena, id: TacId) -> Option<Const> {
    match &tac[id] {
        Tac::Operand(Operand::Integer { ty, value }) => Some(Const::Int {
            bits: *value,
            size: size_of(ty),
        }),
        Tac::Operand(Operand::Float(value)) => Some(Const::Float(*value)),
        Tac::Operand(Operand::Double(value)) => Some(Const::Double(*value)),
        _ => None,
    }
}

fn is_true(op: &Op, ordering: Option<std::cmp::Ordering>) -> bool {
    match op {
        Op::Equal { .. } => ordering.is_some_and(|o| o.is_eq()),
        Op::NotEq { .. } => ordering.is_none_or(|o| o.is_ne()),
        Op::Less { .. } => ordering.is_some_and(|o| o.is_lt()),
        Op::LessOrEq { .. } => ordering.is_some_and(|o| o.is_le()),
        Op::Greater { .. } => ordering.is_some_and(|o| o.is_gt()),
        Op::GreaterOrEq { .. } => ordering.is_some_and(|o| o.is_ge()),
        _ => unreachable!(),
    }
}

fn fold_fp_binary(op: &Op, lhs: f64, rhs: f64) -> Option<Const> {
    let value = match op {
        Op::Add { .. } => lhs + rhs,
        Op::Sub { .. } => lhs - rhs,
        Op::Mul { .. } => lhs * rhs,
        Op::Div { .. } => lhs / rhs,
        Op::Xor { .. } => f64::from_bits(lhs.to_bits() ^ rhs.to_bits()),
        Op::Equal { .. }
        | Op::NotEq { .. }
        | Op::Less { .. }
        | Op::LessOrEq { .. }
        | Op::Greater { .. }
        | Op::GreaterOrEq { .. } => {
            return Some(Const::bool(is_true(op, lhs.partial_cmp(&rhs))));
        }
        _ => return None,
    };

    Some(Const::Double(value))
}

fn fold_divide(
    lhs: u64,
    rhs: u64,
    size: usize,
    signed: bool,
    remainder: bool,
) -> Option<u64> {
    if !signed {
        return if remainder {
            lhs.checked_rem(rhs)
        } else {
            lhs.checked_div(rhs)
        };
    }

    let (lhs, rhs) = (lhs as i64, rhs as i64);
    let quotient = lhs.checked_div(rhs)?;

    // Dividing the most negative value by -1 traps, so leave it to do that.
    if extend(quotient as u64, size, true) != quotient as u64 {
        return None;
    }

    Some(if remainder { lhs % rhs } else { quotient } as u64)
}

fn fold_int_binary(op: &Op, lhs: u64, rhs: u64, size: usize) -> Option<Const> {
    let signed = match op {
        Op::Div { ty, .. }
        | Op::Mod { ty, .. }
        | Op::RightShift { ty, .. }
        | Op::Less { ty, .. }
        | Op::LessOrEq { ty, .. }
        | Op::Greater { ty, .. }
        | Op::GreaterOrEq { ty, .. } => is_signed(ty),
        _ => false,
    };
    // The processor ignores the upper bits of a shift count.
    let count = rhs as u32 & (size.max(4) as u32 * 8 - 1);
    let (lhs, rhs) = (extend(lhs, size, signed), extend(rhs, size, signed));

    let bits = match op {
        Op::Add { .. } => lhs.wrapping_add(rhs),
        Op::Sub { .. } => lhs.wrapping_sub(rhs),
        Op::Mul { .. } => lhs.wrapping_mul(rhs),
        Op::Div { .. } => fold_divide(lhs, rhs, size, signed, false)?,
        Op::Mod { .. } => fold_divide(lhs, rhs, size, signed, true)?,
        Op::LeftShift { .. } => lhs << count,
        Op::RightShift { .. } if signed => ((lhs as i64) >> count) as u64,
        Op::RightShift { .. } => lhs >> count,
        Op::And { .. } => lhs & rhs,
        Op::Or { .. } => lhs | rhs,
        Op::Xor { .. } => lhs ^ rhs,
        Op::AddPtr { scale, .. } => {
            lhs.wrapping_add(rhs.wrapping_mul(*scale as u64))
        }
        Op::Equal { .. }
        | Op::NotEq { .. }
        | Op::Less { .. }
        | Op::LessOrEq { .. }
        | Op::Greater { .. }
        | Op::GreaterOrEq { .. } => {
            let ordering = if signed {
                (lhs as i64).cmp(&(rhs as i64))
            } else {
                lhs.cmp(&rhs)
            };
            return Some(Const::bool(is_true(op, Some(ordering))));
        }
        _ => return None,
    };

    Some(Const::Int { bits, size })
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

fn fold_unary(tac: &TacArena, op: &Op, src: TacId) -> Option<Const> {
    let value = constant(tac, src)?;

    // Conversions to a long double are left until run time.
    let dst = op.target()?;
    if is_long_double_type(&tac.operand_type(dst)) {
        return None;
    }

    if let Op::Not { .. } = op {
        return Some(Const::bool(value.is_zero()));
    }

    let fold_fp = |value: f64| match op {
        Op::FpToInt { ty, .. } | Op::FpToUlong { ty, .. } => {
            fp_to_int(value, size_of(ty))
        }
        Op::FpToFp { dst, .. } => {
            Some(Const::fp(&tac.operand_type(*dst), value))
        }
        _ => None,
    };

    match value {
        Const::Float(value) => fold_fp(value as f64),
        Const::Double(value) => fold_fp(value),
        Const::Int { bits, size } => {
            let signed = is_signed(&tac.operand_type(src));
            let value = extend(bits, size, signed);

            Some(match op {
                Op::Inv { .. } => Const::Int { bits: !value, size },
                Op::Neg { .. } => Const::Int {
                    bits: value.wrapping_neg(),
                    size,
                },
                Op::SignExt { .. } | Op::ZeroExt { .. } => Const::Int {
                    bits: value,
                    size: 8,
                },
                Op::Truncate { .. } => Const::Int { bits: value, size },
                Op::IntToFp { dst, .. } => {
                    // Going via double could round to a float twice.
                    match (is_float_type(&tac.operand_type(*dst)), signed) {
                        (true, true) => Const::Float(value as i64 as f32),
                        (true, false) => Const::Float(value as f32),
                        (false, true) => Const::Double(value as i64 as f64),
                        (false, false) => Const::Double(value as f64),
                    }
                }
                Op::Copy { dst, .. } => {
                    // Give the constant the type of what it's copied to.
                    let dst_ty = tac.operand_type(*dst);
                    if super::is_interchangeable(
                        &tac.operand_type(src),
                        &dst_ty,
                    ) {
                        return None;
                    }
                    Const::Int { bits: value, size }
                }
                _ => return None,
            })
        }
    }
}

fn fold(tac: &TacArena, op: &Op) -> Folded {
    let value = match op {
        Op::JumpOnZero { expr, label } => {
            return constant(tac, *expr).map_or(Folded::No, |c| {
                Folded::Jump(c.is_zero().then_some(*label))
            });
        }
        Op::JumpOnNotZero { expr, label } => {
            return constant(tac, *expr).map_or(Folded::No, |c| {
                Folded::Jump((!c.is_zero()).then_some(*label))
            });
        }
        Op::Switch {
            ty,
            expr,
            cases,
            default,
        } => {
            let Some(Const::Int { bits, size }) = constant(tac, *expr) else {
                return Folded::No;
            };
            let value = extend(bits, size, is_signed(ty));
            let case = cases.iter().find(|(case, _)| *case == value);
            return Folded::Jump(Some(case.map_or(*default, |c| c.1)));
        }
        Op::FpToInt { src, .. }
        | Op::FpToUlong { src, .. }
        | Op::FpToFp { src, .. }
        | Op::IntToFp { src, .. }
        | Op::SignExt { src, .. }
        | Op::ZeroExt { src, .. }
        | Op::Truncate { src, .. }
        | Op::Inv { src, .. }
        | Op::Neg { src, .. }
        | Op::Not { src, .. }
        | Op::Copy { src, .. } => fold_unary(tac, op, *src),
        Op::Mul { lhs, rhs, .. }
        | Op::Div { lhs, rhs, .. }
        | Op::Mod { lhs, rhs, .. }
        | Op::Add { lhs, rhs, .. }
        | Op::AddPtr { lhs, rhs, .. }
        | Op::Sub { lhs, rhs, .. }
        | Op::LeftShift { lhs, rhs, .. }
        | Op::RightShift { lhs, rhs, .. }
        | Op::And { lhs, rhs, .. }
        | Op::Or { lhs, rhs, .. }
        | Op::Xor { lhs, rhs, .. }
        | Op::Equal { lhs, rhs, .. }
        | Op::NotEq { lhs, rhs, .. }
        | Op::Less { lhs, rhs, .. }
        | Op::LessOrEq { lhs, rhs, .. }
        | Op::Greater { lhs, rhs, .. }
        | Op::GreaterOrEq { lhs, rhs, .. } => {
            match (constant(tac, *lhs), constant(tac, *rhs)) {
                (Some(Const::Double(lhs)), Some(Const::Double(rhs))) => {
                    fold_fp_binary(op, lhs, rhs)
                }
                // Rounding the result for doubles gives the one for floats.
                (Some(Const::Float(lhs)), Some(Const::Float(rhs))) => {
                    match fold_fp_binary(op, lhs as f64, rhs as f64) {
                        Some(Const::Double(value)) => {
                            Some(Const::Float(value as f32))
                        }
                        value => value,
                    }
                }
                (
                    Some(Const::Int { bits: lhs, size }),
                    Some(Const::Int { bits: rhs, .. }),
                ) => fold_int_binary(op, lhs, rhs, size),
                _ => None,
            }
        }
        Op::Call { .. }
        | Op::CopyToOffset { .. }
        | Op::CopyFromOffset { .. }
        | Op::Jump(_)
        | Op::Return(..)
        | Op::GetAddr { .. }
        | Op::Load { .. }
        | Op::Store { .. }
        | Op::Capability { .. }
        | Op::VaStart { .. }
        | Op::VaArg { .. }
        | Op::Phi { .. } => None,
    };

    value.map_or(Folded::No, Folded::Value)
}

pub fn run(tac: &mut TacArena, body: &mut Vec<TacId>) -> bool {
    let mut changed = false;
    let mut has_new_jumps = false;

    body.retain(|id| {
        let Tac::Op(op) = &tac[*id] else {
            return true;
        };

        let new_op = match fold(tac, op) {
            Folded::No => return true,
            Folded::Jump(None) => {
                has_new_jumps = true;
                return false;
            }
            Folded::Jump(Some(label)) => {
                has_new_jumps = true;
                Op::Jump(label)
            }
            Folded::Value(value) => {
                let dst = op.target().unwrap();
                let ty = tac.operand_type(dst);
                let operand = match value {
                    Const::Float(value) => Operand::Float(value),
                    Const::Double(value) => Operand::Double(value),
                    Const::Int { bits, .. } => Operand::Integer {
                        ty: ty.clone(),
                        value: extend(bits, size_of(&ty), is_signed(&ty)),
                    },
                };
                let src = tac.alloc(Tac::Operand(operand));
                Op::Copy { ty, src, dst }
            }
        };

        tac.arena[id.0] = Tac::Op(new_op);
        changed = true;
        true
    });

    if has_new_jumps {
        cfg::prune_phis(tac, body);
    }

    changed || has_new_jumps
}
