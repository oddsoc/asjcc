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

use crate::abi::abi;

// Both of the formats have an exponent of 15 bits.
const SIGN: u16 = 0x8000;
const MAX_EXPONENT: u16 = 0x7fff;

// A value has to be less than two to the power of this.
const LIMIT: i32 = 16384;

// What a long double is depends on the target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    // x87 extended precision, which stores the top bit of the mantissa.
    Extended,
    // IEEE 754 binary128.
    Quad,
}

impl Format {
    fn precision(self) -> i32 {
        match self {
            Self::Extended => 64,
            Self::Quad => 113,
        }
    }

    // The power of two which the lowest bit of the smallest value is worth.
    fn min_low_bit(self) -> i32 {
        3 - LIMIT - self.precision()
    }
}

// The value of a long double, which there isn't a Rust type for. It's always
// one which the target's format can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LongDouble {
    is_negative: bool,
    magnitude: Magnitude,
}

// When a number is finite this is the mantissa multiplied by a power of two, and
// the top bit of the mantissa is set unless they're both zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Magnitude {
    Finite(u128, i32),
    Infinite,
    Nan,
}

// The top half of a product, and whether any of the rest of it is set.
fn multiply(a: u128, b: u128) -> (u128, bool) {
    let low = |n: u128| n & u64::MAX as u128;
    let (a0, a1, b0, b1) = (low(a), a >> 64, low(b), b >> 64);

    let bottom = a0 * b0;
    let middle = a1 * b0 + (bottom >> 64);
    let (middle, carry) = (a0 * b1).overflowing_add(middle);
    let top = a1 * b1 + (middle >> 64) + ((carry as u128) << 64);
    (top, low(bottom) | low(middle) != 0)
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
    const NAN: Self = Self {
        is_negative: false,
        magnitude: Magnitude::Nan,
    };

    fn infinity(is_negative: bool) -> Self {
        Self {
            is_negative,
            magnitude: Magnitude::Infinite,
        }
    }

    fn zero(is_negative: bool) -> Self {
        Self {
            is_negative,
            magnitude: Magnitude::Finite(0, 0),
        }
    }

    fn rounded(
        is_negative: bool,
        mantissa: u128,
        exponent: i32,
        is_inexact: bool,
    ) -> Self {
        let format = abi().long_double_format();
        let (mantissa, exponent) = round(
            mantissa,
            exponent,
            is_inexact,
            format.precision(),
            format.min_low_bit(),
        );
        if mantissa == 0 {
            return Self::zero(is_negative);
        }

        let unused = mantissa.leading_zeros() as i32;
        let exponent = exponent - unused;
        if exponent + 128 > LIMIT {
            return Self::infinity(is_negative);
        }
        Self {
            is_negative,
            magnitude: Magnitude::Finite(mantissa << unused, exponent),
        }
    }

    pub fn is_zero(self) -> bool {
        matches!(self.magnitude, Magnitude::Finite(0, _))
    }

    // Whether all of the bits are zero, which they aren't for negative zero.
    pub fn is_all_zeros(self) -> bool {
        self.is_zero() && !self.is_negative
    }

    // The exponent as it's stored, and as much of the mantissa as there's room
    // for. The top bit of that is only clear if the stored exponent is zero.
    fn encode(self, format: Format) -> (u16, u128) {
        let top = 1 << (format.precision() - 1);
        match self.magnitude {
            Magnitude::Nan => (MAX_EXPONENT, top | top >> 1),
            Magnitude::Infinite => (MAX_EXPONENT, top),
            Magnitude::Finite(0, _) => (0, 0),
            Magnitude::Finite(mantissa, exponent) => {
                let min_low_bit = format.min_low_bit();
                let low_bit =
                    (exponent + 128 - format.precision()).max(min_low_bit);
                let mantissa = mantissa >> (low_bit - exponent);
                let exponent = if mantissa & top != 0 {
                    low_bit - min_low_bit + 1
                } else {
                    0
                };
                (exponent as u16, mantissa)
            }
        }
    }

    fn sign(self) -> u16 {
        if self.is_negative { SIGN } else { 0 }
    }

    // The sign and exponent, and the mantissa.
    pub fn to_extended(self) -> (u16, u64) {
        let (exponent, mantissa) = self.encode(Format::Extended);
        (exponent | self.sign(), mantissa as u64)
    }

    // The top bit of the mantissa isn't stored.
    pub fn to_quad(self) -> u128 {
        let (exponent, mantissa) = self.encode(Format::Quad);
        let fraction = mantissa & ((1 << 112) - 1);
        ((exponent | self.sign()) as u128) << 112 | fraction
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
        let is_negative = value.is_sign_negative();
        let bits = value.to_bits();
        let exponent = (bits >> 52) as i32 & 0x7ff;
        let fraction = bits & ((1 << 52) - 1);

        if value.is_nan() {
            Self {
                is_negative,
                ..Self::NAN
            }
        } else if value.is_infinite() {
            Self::infinity(is_negative)
        } else {
            let implicit = ((exponent != 0) as u64) << 52;
            let mantissa = (fraction | implicit) as u128;
            Self::rounded(is_negative, mantissa, exponent.max(1) - 1075, false)
        }
    }

    pub fn from_integer(value: i128) -> Self {
        Self::rounded(value < 0, value.unsigned_abs(), 0, false)
    }

    // The bits of the nearest number in a smaller format, apart from its sign.
    fn narrow(self, precision: i32, min_low_bit: i32, infinity: u64) -> u64 {
        match self.magnitude {
            Magnitude::Nan => infinity | infinity >> 1,
            Magnitude::Infinite => infinity,
            Magnitude::Finite(mantissa, exponent) => round_to_bits(
                mantissa,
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
        f64::from_bits(bits | (self.is_negative as u64) << 63)
    }

    pub fn to_f32(self) -> f32 {
        let bits = self.narrow(24, -149, f32::INFINITY.to_bits() as u64);
        f32::from_bits(bits as u32 | (self.is_negative as u32) << 31)
    }

    // Without any fraction. One which is too big for any integer type is just
    // given as a large number.
    pub fn to_integer(self) -> i128 {
        let value = match self.magnitude {
            Magnitude::Nan => return 0,
            Magnitude::Infinite => 1 << 100,
            Magnitude::Finite(_, exponent) if exponent + 128 > 100 => 1 << 100,
            Magnitude::Finite(mantissa, exponent) => {
                mantissa.checked_shr(-exponent as u32).unwrap_or(0) as i128
            }
        };
        if self.is_negative { -value } else { value }
    }
}

impl std::ops::Neg for LongDouble {
    type Output = Self;

    fn neg(self) -> Self {
        Self {
            is_negative: !self.is_negative,
            ..self
        }
    }
}

impl std::ops::Add for LongDouble {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        let negative = self.is_negative;
        let is_subtraction = negative != other.is_negative;

        let ((m0, e0), (m1, e1)) = match (self.magnitude, other.magnitude) {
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

        // Line up the smaller number with the larger one. The lowest bits aren't
        // used, so this leaves enough room.
        if (e0, m0) < (e1, m1) {
            return other + self;
        }
        let large = m0 >> 2;
        let unshifted = m1 >> 2;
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
        Self::rounded(negative, sum, e0 + 2, is_inexact)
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
        let negative = self.is_negative != other.is_negative;

        match (self.magnitude, other.magnitude) {
            (Magnitude::Finite(m0, e0), Magnitude::Finite(m1, e1)) => {
                let (product, is_inexact) = multiply(m0, m1);
                Self::rounded(negative, product, e0 + e1 + 128, is_inexact)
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
        let negative = self.is_negative != other.is_negative;

        match (self.magnitude, other.magnitude) {
            (Magnitude::Nan, _)
            | (_, Magnitude::Nan)
            | (Magnitude::Infinite, Magnitude::Infinite)
            | (Magnitude::Finite(0, _), Magnitude::Finite(0, _)) => Self::NAN,
            (Magnitude::Infinite, _) | (_, Magnitude::Finite(0, _)) => {
                Self::infinity(negative)
            }
            (_, Magnitude::Infinite) => Self::zero(negative),
            (Magnitude::Finite(m0, e0), Magnitude::Finite(m1, e1)) => {
                let (quotient, exponent, is_inexact) =
                    Big::from_u128(m0).divide(Big::from_u128(m1));
                let exponent = exponent + e0 - e1;
                Self::rounded(negative, quotient, exponent, is_inexact)
            }
        }
    }
}

impl PartialOrd for LongDouble {
    // There is no order when either is a NaN.
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        let key = |value: Self| {
            let (exponent, mantissa) = match value.magnitude {
                Magnitude::Nan => return None,
                Magnitude::Infinite => (i32::MAX, 0),
                Magnitude::Finite(0, _) => (i32::MIN, 0),
                Magnitude::Finite(mantissa, exponent) => (exponent, mantissa),
            };
            let is_negative = value.is_negative && !value.is_zero();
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

    fn from_u128(value: u128) -> Self {
        let mut words: Vec<u32> =
            (0..4).map(|idx| (value >> (idx * 32)) as u32).collect();
        while words.last() == Some(&0) {
            words.pop();
        }
        Self(words)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::set_abi;
    use crate::target::Target;

    #[test]
    fn multiplies_every_part() {
        let max = u128::MAX;
        assert_eq!(multiply(max, max), (max - 1, true));
        assert_eq!(multiply(1 << 127, 1 << 127), (1 << 126, false));
        assert_eq!(multiply(max, 1 << 64), (u64::MAX as u128, true));
        assert_eq!(multiply(3, 5), (0, true));
    }

    // These would be the same on any target.
    #[test]
    fn encodes_both_formats() {
        set_abi(Target::default().abi());
        for (text, extended, quad) in [
            ("1", (0x3fff, 1 << 63), 0x3fff << 112),
            ("1.5", (0x3fff, 3 << 62), 0x3fff8 << 108),
            // The smallest which Extended has, which isn't for Quad.
            ("0x1p-16445", (0, 1), 1 << 49),
            ("0", (0, 0), 0),
        ] {
            let value = LongDouble::parse(text);
            assert_eq!(value.to_extended(), extended);
            assert_eq!(value.to_quad(), quad);
            assert_eq!((-value).to_quad(), quad | 1 << 127);
        }
    }
}
