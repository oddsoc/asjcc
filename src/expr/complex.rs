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

// Arithmetic on complex constants. A real operand isn't given an imaginary part of
// zero, as that could change the sign of a zero, or turn an infinity into a NaN.

use std::ops::{Add, Div, Mul, Neg, Sub};

use crate::ast::BinaryOp;
use crate::long_double::LongDouble;
use crate::types::*;

pub type Complex = [LongDouble; 2];

// Finds what a result should be when both parts of it are NaNs.
type Recover = fn(Complex, Complex) -> Option<Complex>;

// An operand, which has only one part if it's real.
pub type Parts<T> = (T, Option<T>);

// This has the same roundings as the code which would be generated instead.
fn combine<T>(
    op: BinaryOp,
    (a, b): Parts<T>,
    (c, d): Parts<T>,
    round: impl Fn(T) -> T,
) -> Option<[T; 2]>
where
    T: Copy
        + Add<Output = T>
        + Sub<Output = T>
        + Mul<Output = T>
        + Div<Output = T>
        + Neg<Output = T>,
{
    let [real, imaginary] = match (op, b, d) {
        (BinaryOp::Add, Some(b), Some(d)) => [a + c, b + d],
        (BinaryOp::Add, _, _) => [a + c, b.or(d)?],
        (BinaryOp::Subtract, Some(b), Some(d)) => [a - c, b - d],
        (BinaryOp::Subtract, Some(b), None) => [a - c, b],
        (BinaryOp::Subtract, None, _) => [a - c, -d?],
        (BinaryOp::Multiply, Some(b), Some(d)) => {
            [round(a * c) - round(b * d), round(a * d) + round(b * c)]
        }
        (BinaryOp::Multiply, Some(b), None) => [a * c, b * c],
        (BinaryOp::Multiply, None, _) => [a * c, a * d?],
        (BinaryOp::Divide, Some(b), None) => [a / c, b / c],
        _ => return None,
    };
    Some([round(real), round(imaginary)])
}

// Divides by a complex number. A long double has no larger type to use, so has to
// be scaled to stop it from overflowing on the way.
fn divide(ty: &TypeRef, [a, b]: Complex, [c, d]: Complex) -> Complex {
    if is_float_type(ty) {
        let divisor = c * c + d * d;
        [(a * c + b * d) / divisor, (b * c - a * d) / divisor]
    } else if abs(c) >= abs(d) {
        let ratio = d / c;
        let divisor = c + d * ratio;
        [(a + b * ratio) / divisor, (b - a * ratio) / divisor]
    } else {
        let ratio = c / d;
        let divisor = c * ratio + d;
        [(a * ratio + b) / divisor, (b * ratio - a) / divisor]
    }
}

fn abs(n: LongDouble) -> LongDouble {
    if n.is_negative() { -n } else { n }
}

// A number which has the sign of another.
fn with_sign(n: f64, sign: LongDouble) -> LongDouble {
    LongDouble::from_f64(if sign.is_negative() { -n } else { n })
}

// What matters about a number which is multiplied by an infinite one.
fn direction(parts: Complex) -> Complex {
    parts.map(|n| with_sign(n.is_infinite() as u8 as f64, n))
}

fn without_nans(parts: Complex) -> Complex {
    parts.map(|n| if n.is_nan() { with_sign(0.0, n) } else { n })
}

fn is_infinite(parts: Complex) -> bool {
    parts.iter().any(|n| n.is_infinite())
}

fn is_finite(parts: Complex) -> bool {
    parts.iter().all(|n| n.is_finite())
}

// Something with an infinite part is infinite, even if the other is a NaN. These
// find the result when working it out as usual only gave NaNs.
fn multiply_infinite(mut lhs: Complex, mut rhs: Complex) -> Option<Complex> {
    let [[a, b], [c, d]] = [lhs, rhs];
    if is_infinite(lhs) {
        lhs = direction(lhs);
        rhs = without_nans(rhs);
    }
    if is_infinite(rhs) {
        rhs = direction(rhs);
        lhs = without_nans(lhs);
    }
    if !is_infinite([a, b])
        && !is_infinite([c, d])
        && !is_infinite([a * c, b * d])
        && !is_infinite([a * d, b * c])
    {
        return None;
    }

    let infinity = LongDouble::from_f64(f64::INFINITY);
    let [[a, b], [c, d]] = [without_nans(lhs), without_nans(rhs)];
    Some([infinity * (a * c - b * d), infinity * (a * d + b * c)])
}

fn divide_infinite(lhs: Complex, rhs: Complex) -> Option<Complex> {
    let turned = |[a, b]: Complex, [c, d]: Complex, scale: f64| {
        let scale = LongDouble::from_f64(scale);
        Some([scale * (a * c + b * d), scale * (b * c - a * d)])
    };

    if rhs.iter().all(|n| n.is_zero()) {
        let infinity = with_sign(f64::INFINITY, rhs[0]);
        Some(lhs.map(|n| infinity * n))
    } else if is_infinite(lhs) && is_finite(rhs) {
        turned(direction(lhs), rhs, f64::INFINITY)
    } else if is_infinite(rhs) && is_finite(lhs) {
        turned(lhs, direction(rhs), 0.0)
    } else {
        None
    }
}

// The result of an operation on numbers whose parts have this type.
pub fn fold(
    op: BinaryOp,
    ty: &TypeRef,
    lhs: Parts<LongDouble>,
    rhs: Parts<LongDouble>,
) -> Option<Complex> {
    let zero = LongDouble::from_integer(0);
    let whole = |(a, b): Parts<LongDouble>| [a, b.unwrap_or(zero)];
    let is_complex = lhs.1.is_some() && rhs.1.is_some();

    let (result, recover): (Complex, Recover) =
        if op == BinaryOp::Divide && rhs.1.is_some() {
            let result = divide(ty, whole(lhs), whole(rhs));
            (result.map(|n| rounded(ty, n)), divide_infinite)
        } else if is_long_double_type(ty) {
            (combine(op, lhs, rhs, |n| n)?, multiply_infinite)
        } else {
            let narrow =
                |(a, b): Parts<LongDouble>| (a.to_f64(), b.map(|b| b.to_f64()));
            let round = |n: f64| {
                if is_float_type(ty) {
                    n as f32 as f64
                } else {
                    n
                }
            };
            let result = combine(op, narrow(lhs), narrow(rhs), round)?;
            (result.map(LongDouble::from_f64), multiply_infinite)
        };

    let can_recover = op == BinaryOp::Divide && rhs.1.is_some()
        || op == BinaryOp::Multiply && is_complex;
    if can_recover && result.iter().all(|n| n.is_nan()) {
        return Some(recover(whole(lhs), whole(rhs)).unwrap_or(result));
    }
    Some(result)
}

fn rounded(ty: &TypeRef, n: LongDouble) -> LongDouble {
    if is_float_type(ty) {
        LongDouble::from_f64(n.to_f32() as f64)
    } else if is_double_type(ty) {
        LongDouble::from_f64(n.to_f64())
    } else {
        n
    }
}
