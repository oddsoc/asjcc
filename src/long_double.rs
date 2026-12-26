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

use std::cmp::Ordering;

const SIGN: u16 = 0x8000;
const MAX_EXPONENT: u16 = 0x7fff;

// The power of two which the lowest bit of the smallest value is worth.
const MIN_LOW_BIT: i32 = -16445;

// An x87 extended precision number, which there isn't a Rust type for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LongDouble {
    pub sign_exponent: u16,
    pub mantissa: u64,
}

// The magnitude of a number. When it's finite this is the mantissa multiplied
// by a power of two, and the top bit of the mantissa is set unless it's zero.
#[derive(Clone, Copy)]
enum Magnitude {
    Finite(u64, i32),
    Infinite,
    Nan,
}

// Rounds to the nearest number with some precision, or the even one if there
// are two. Some of the value being inexact means that it's slightly more than
// it seems. Returns the new mantissa and exponent.
fn round(
    mantissa: u128,
    exponent: i32,
    is_inexact: bool,
    precision: i32,
    min_low_bit: i32,
) -> (u128, i32) {
    if mantissa == 0 {
        return (0, min_low_bit);
    }

    let unused = mantissa.leading_zeros() as i32;
    let mantissa = mantissa << unused;
    let exponent = exponent - unused;

    let low_bit = (exponent + 128 - precision).max(min_low_bit);
    let dropped = low_bit - exponent;
    if dropped > 128 {
        return (0, low_bit);
    }

    let kept = mantissa.checked_shr(dropped as u32).unwrap_or(0);
    let rest = mantissa << (128 - dropped);
    let half = 1 << 127;
    let round_up =
        rest > half || (rest == half && (is_inexact || kept & 1 == 1));

    (kept + round_up as u128, low_bit)
}

// The bits of the nearest number in a format smaller than a long double.
fn round_to_bits(
    mantissa: u128,
    exponent: i32,
    is_inexact: bool,
    precision: i32,
    min_low_bit: i32,
    infinity: u64,
) -> u64 {
    let (mantissa, low_bit) =
        round(mantissa, exponent, is_inexact, precision, min_low_bit);
    // The top bit of the mantissa adds one to the exponent.
    let exponent = (low_bit - min_low_bit) as u128;
    let bits = (exponent << (precision - 1)) + mantissa;
    bits.min(infinity as u128) as u64
}

// Reads a hexadecimal number, which has already been checked. Returns an integer,
// the power of two it's multiplied by, and whether it's slightly too small.
fn parse_hex(text: &str) -> (u128, i32, bool) {
    let text = &text[2..];
    let (number, exponent) = text.split_once(['p', 'P']).unwrap_or((text, "0"));
    let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));

    let mut mantissa: u128 = 0;
    let mut nr_unused = 0;
    let mut is_inexact = false;
    for digit in whole.chars().chain(fraction.chars()) {
        let digit = digit.to_digit(16).unwrap() as u128;
        if mantissa >> 124 == 0 {
            mantissa = mantissa << 4 | digit;
        } else {
            nr_unused += 1;
            is_inexact |= digit != 0;
        }
    }

    let exponent =
        parse_exponent(exponent) + 4 * (nr_unused - fraction.len() as i64);
    // Anything past this is either zero or infinite.
    let exponent = exponent.clamp(-100_000, 100_000) as i32;
    (mantissa, exponent, is_inexact)
}

// Only an exponent which is much too big doesn't fit.
fn parse_exponent(exponent: &str) -> i64 {
    let limit = i32::MAX as i64;
    let value = exponent.parse().unwrap_or(if exponent.starts_with('-') {
        -limit
    } else {
        limit
    });
    value.clamp(-limit, limit)
}

pub fn parse_hex_f64(text: &str) -> f64 {
    let (mantissa, exponent, is_inexact) = parse_hex(text);
    let infinity = f64::INFINITY.to_bits();
    let bits =
        round_to_bits(mantissa, exponent, is_inexact, 53, -1074, infinity);
    f64::from_bits(bits)
}

pub fn parse_hex_f32(text: &str) -> f32 {
    let (mantissa, exponent, is_inexact) = parse_hex(text);
    let infinity = f32::INFINITY.to_bits() as u64;
    let bits =
        round_to_bits(mantissa, exponent, is_inexact, 24, -149, infinity);
    f32::from_bits(bits as u32)
}

impl LongDouble {
    const NAN: Self = Self::from_parts(false, MAX_EXPONENT, 3 << 62);

    const fn from_parts(negative: bool, exponent: u16, mantissa: u64) -> Self {
        Self {
            sign_exponent: exponent | if negative { SIGN } else { 0 },
            mantissa,
        }
    }

    fn infinity(negative: bool) -> Self {
        Self::from_parts(negative, MAX_EXPONENT, 1 << 63)
    }

    fn zero(negative: bool) -> Self {
        Self::from_parts(negative, 0, 0)
    }

    fn rounded(
        negative: bool,
        mantissa: u128,
        exponent: i32,
        is_inexact: bool,
    ) -> Self {
        let (mut mantissa, mut low_bit) =
            round(mantissa, exponent, is_inexact, 64, MIN_LOW_BIT);
        if mantissa >> 64 != 0 {
            mantissa >>= 1;
            low_bit += 1;
        }

        // The top bit is only clear for the numbers with the lowest exponent.
        let exponent = if mantissa >> 63 != 0 {
            low_bit - MIN_LOW_BIT + 1
        } else {
            0
        };
        if exponent >= MAX_EXPONENT as i32 {
            Self::infinity(negative)
        } else {
            Self::from_parts(negative, exponent as u16, mantissa as u64)
        }
    }

    fn is_negative(self) -> bool {
        self.sign_exponent & SIGN != 0
    }

    fn magnitude(self) -> Magnitude {
        let exponent = self.sign_exponent & !SIGN;

        if exponent == MAX_EXPONENT {
            if self.mantissa << 1 == 0 {
                Magnitude::Infinite
            } else {
                Magnitude::Nan
            }
        } else if self.mantissa == 0 {
            Magnitude::Finite(0, 0)
        } else {
            let unused = self.mantissa.leading_zeros();
            let low_bit = exponent.max(1) as i32 - 1 + MIN_LOW_BIT;
            Magnitude::Finite(self.mantissa << unused, low_bit - unused as i32)
        }
    }

    pub fn is_zero(self) -> bool {
        matches!(self.magnitude(), Magnitude::Finite(0, _))
    }

    // Reads a number, which has already been checked.
    pub fn parse(text: &str) -> Self {
        if text.starts_with("0x") || text.starts_with("0X") {
            let (mantissa, exponent, is_inexact) = parse_hex(text);
            return Self::rounded(false, mantissa, exponent, is_inexact);
        }

        let (number, exponent) =
            text.split_once(['e', 'E']).unwrap_or((text, "0"));
        let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));

        let mut digits = Big::from(0);
        let mut nr_digits: i64 = 0;
        for digit in whole.bytes().chain(fraction.bytes()) {
            digits.multiply_add(10, (digit - b'0') as u32);
            nr_digits += (nr_digits > 0 || digit != b'0') as i64;
        }

        let exponent = parse_exponent(exponent) - fraction.len() as i64;

        if nr_digits == 0 || nr_digits + exponent < -5000 {
            return Self::zero(false);
        } else if nr_digits + exponent > 5000 {
            return Self::infinity(false);
        }

        let mut divisor = Big::from(1);
        let scaled = if exponent < 0 {
            &mut divisor
        } else {
            &mut digits
        };
        for _ in 0..exponent.abs() {
            scaled.multiply_add(10, 0);
        }

        let (mantissa, exponent, is_inexact) = digits.divide(divisor);
        Self::rounded(false, mantissa, exponent, is_inexact)
    }

    pub fn from_f64(value: f64) -> Self {
        let negative = value.is_sign_negative();
        let bits = value.to_bits();
        let exponent = (bits >> 52) as i32 & 0x7ff;
        let fraction = bits & ((1 << 52) - 1);

        if value.is_nan() {
            Self::from_parts(negative, MAX_EXPONENT, 3 << 62 | fraction << 11)
        } else if value.is_infinite() {
            Self::infinity(negative)
        } else {
            let implicit = ((exponent != 0) as u64) << 52;
            let mantissa = (fraction | implicit) as u128;
            Self::rounded(negative, mantissa, exponent.max(1) - 1075, false)
        }
    }

    pub fn from_integer(value: i128) -> Self {
        Self::rounded(value < 0, value.unsigned_abs(), 0, false)
    }

    // The bits of the nearest number in a smaller format, apart from its sign.
    fn narrow(self, precision: i32, min_low_bit: i32, infinity: u64) -> u64 {
        match self.magnitude() {
            Magnitude::Nan => infinity | infinity >> 1,
            Magnitude::Infinite => infinity,
            Magnitude::Finite(mantissa, exponent) => round_to_bits(
                mantissa as u128,
                exponent,
                false,
                precision,
                min_low_bit,
                infinity,
            ),
        }
    }

    pub fn to_f64(self) -> f64 {
        let bits = self.narrow(53, -1074, f64::INFINITY.to_bits());
        f64::from_bits(bits | (self.is_negative() as u64) << 63)
    }

    pub fn to_f32(self) -> f32 {
        let bits = self.narrow(24, -149, f32::INFINITY.to_bits() as u64);
        f32::from_bits(bits as u32 | (self.is_negative() as u32) << 31)
    }

    // Without any fraction. One which is too big for any integer type is just
    // given as a large number.
    pub fn to_integer(self) -> i128 {
        let value = match self.magnitude() {
            Magnitude::Nan => return 0,
            Magnitude::Infinite => 1 << 100,
            Magnitude::Finite(_, exponent) if exponent > 0 => 1 << 100,
            Magnitude::Finite(mantissa, exponent) => {
                mantissa.checked_shr(-exponent as u32).unwrap_or(0) as i128
            }
        };
        if self.is_negative() { -value } else { value }
    }
}

impl std::ops::Neg for LongDouble {
    type Output = Self;

    fn neg(self) -> Self {
        Self {
            sign_exponent: self.sign_exponent ^ SIGN,
            ..self
        }
    }
}

impl std::ops::Add for LongDouble {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        let negative = self.is_negative();
        let is_subtraction = negative != other.is_negative();

        let ((m0, e0), (m1, e1)) = match (self.magnitude(), other.magnitude()) {
            (Magnitude::Nan, _) | (_, Magnitude::Nan) => return Self::NAN,
            (Magnitude::Infinite, Magnitude::Infinite) if is_subtraction => {
                return Self::NAN;
            }
            (Magnitude::Infinite, _) => return self,
            (_, Magnitude::Infinite) => return other,
            (Magnitude::Finite(0, _), Magnitude::Finite(0, _)) => {
                return Self::zero(negative && !is_subtraction);
            }
            (Magnitude::Finite(0, _), _) => return other,
            (_, Magnitude::Finite(0, _)) => return self,
            (Magnitude::Finite(m0, e0), Magnitude::Finite(m1, e1)) => {
                ((m0, e0), (m1, e1))
            }
        };

        // Line up the smaller number with the larger one.
        if (e0, m0) < (e1, m1) {
            return other + self;
        }
        let large = (m0 as u128) << 62;
        let unshifted = (m1 as u128) << 62;
        let shift = (e0 - e1) as u32;
        let small = unshifted.checked_shr(shift).unwrap_or(0);
        let is_inexact = small.checked_shl(shift).unwrap_or(0) != unshifted;

        let sum = if is_subtraction {
            large - small - is_inexact as u128
        } else {
            large + small
        };
        if sum == 0 {
            return Self::zero(false);
        }
        Self::rounded(negative, sum, e0 - 62, is_inexact)
    }
}

impl std::ops::Sub for LongDouble {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        self + -other
    }
}

impl std::ops::Mul for LongDouble {
    type Output = Self;

    fn mul(self, other: Self) -> Self {
        let negative = self.is_negative() != other.is_negative();

        match (self.magnitude(), other.magnitude()) {
            (Magnitude::Finite(m0, e0), Magnitude::Finite(m1, e1)) => {
                let product = m0 as u128 * m1 as u128;
                Self::rounded(negative, product, e0 + e1, false)
            }
            (Magnitude::Nan, _) | (_, Magnitude::Nan) => Self::NAN,
            _ if self.is_zero() || other.is_zero() => Self::NAN,
            _ => Self::infinity(negative),
        }
    }
}

impl std::ops::Div for LongDouble {
    type Output = Self;

    fn div(self, other: Self) -> Self {
        let negative = self.is_negative() != other.is_negative();

        match (self.magnitude(), other.magnitude()) {
            (Magnitude::Nan, _)
            | (_, Magnitude::Nan)
            | (Magnitude::Infinite, Magnitude::Infinite)
            | (Magnitude::Finite(0, _), Magnitude::Finite(0, _)) => Self::NAN,
            (Magnitude::Infinite, _) | (_, Magnitude::Finite(0, _)) => {
                Self::infinity(negative)
            }
            (_, Magnitude::Infinite) => Self::zero(negative),
            (Magnitude::Finite(m0, e0), Magnitude::Finite(m1, e1)) => {
                let (m0, m1) = ((m0 as u128) << 64, m1 as u128);
                let rest = (m0 % m1) << 32;
                let quotient = ((m0 / m1) << 32) | (rest / m1);
                let is_inexact = rest % m1 != 0;
                Self::rounded(negative, quotient, e0 - e1 - 96, is_inexact)
            }
        }
    }
}

impl PartialOrd for LongDouble {
    // There is no order when either is a NaN.
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        let key = |value: Self| {
            let (exponent, mantissa) = match value.magnitude() {
                Magnitude::Nan => return None,
                Magnitude::Infinite => (i32::MAX, 0),
                Magnitude::Finite(0, _) => (i32::MIN, 0),
                Magnitude::Finite(mantissa, exponent) => (exponent, mantissa),
            };
            let is_negative = value.is_negative() && !value.is_zero();
            Some((is_negative, (exponent, mantissa)))
        };

        let (negative0, size0) = key(*self)?;
        let (negative1, size1) = key(*other)?;
        Some(match (negative0, negative1) {
            (false, false) => size0.cmp(&size1),
            (true, true) => size1.cmp(&size0),
            _ => negative1.cmp(&negative0),
        })
    }
}

// An integer of any size, as groups of 32 bits with the lowest first. The last
// one is never zero.
#[derive(PartialEq, Eq)]
struct Big(Vec<u32>);

impl Big {
    fn from(value: u32) -> Self {
        Self(if value == 0 { vec![] } else { vec![value] })
    }

    fn nr_bits(&self) -> i32 {
        self.0.last().map_or(0, |top| {
            self.0.len() as i32 * 32 - top.leading_zeros() as i32
        })
    }

    fn multiply_add(&mut self, factor: u32, mut carry: u32) {
        for word in &mut self.0 {
            let value = *word as u64 * factor as u64 + carry as u64;
            *word = value as u32;
            carry = (value >> 32) as u32;
        }
        if carry != 0 {
            self.0.push(carry);
        }
    }

    fn shift_left(&mut self, count: i32) {
        self.multiply_add(1 << (count % 32), 0);
        let zeros = std::iter::repeat_n(0, count as usize / 32);
        self.0.splice(0..0, zeros);
    }

    fn is_less(&self, other: &Self) -> bool {
        let order = self.0.len().cmp(&other.0.len());
        order.then_with(|| self.0.iter().rev().cmp(other.0.iter().rev()))
            == Ordering::Less
    }

    // The other must not be larger than this.
    fn subtract(&mut self, other: &Self) {
        let mut borrow = false;
        for (idx, word) in self.0.iter_mut().enumerate() {
            let rhs = other.0.get(idx).copied().unwrap_or(0);
            let (value, borrow0) = word.overflowing_sub(rhs);
            let (value, borrow1) = value.overflowing_sub(borrow as u32);
            *word = value;
            borrow = borrow0 || borrow1;
        }
        while self.0.last() == Some(&0) {
            self.0.pop();
        }
    }

    // The first 128 bits of the quotient, the power of two which the last of
    // them is worth, and whether there are any more.
    fn divide(mut self, mut divisor: Self) -> (u128, i32, bool) {
        let mut exponent = self.nr_bits() - divisor.nr_bits();
        if exponent > 0 {
            divisor.shift_left(exponent);
        } else {
            self.shift_left(-exponent);
        }
        if self.is_less(&divisor) {
            self.shift_left(1);
            exponent -= 1;
        }

        let mut quotient: u128 = 0;
        for _ in 0..128 {
            quotient <<= 1;
            if !self.is_less(&divisor) {
                self.subtract(&divisor);
                quotient |= 1;
            }
            self.shift_left(1);
        }

        (quotient, exponent - 127, !self.0.is_empty())
    }
}
