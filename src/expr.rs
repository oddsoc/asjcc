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

mod complex;

use std::cmp::Ordering;
use std::ops::{Add, Div, Mul, Sub};

use crate::ast::*;
use crate::errors::{Error, SemanticError};
use crate::long_double::LongDouble;
use crate::symtab::*;
use crate::types::*;
use crate::walk::Pass;

// The value of a constant. Integers are extended to 64 bits, and a float is held
// as a double. Rounding the result of an operation on doubles back to a float
// gives the same answer as doing it on floats.
#[derive(Clone, Copy)]
enum Value {
    Signed(i64),
    Unsigned(u64),
    Double(f64),
    LongDouble(LongDouble),
    Complex(complex::Complex),
}

impl Value {
    fn of(arena: &AstArena, id: AstId) -> Option<Value> {
        Self::from_kind(&arena[id].kind)
    }

    fn from_kind(kind: &AstKind) -> Option<Value> {
        match *kind {
            AstKind::ConstChar(n) => Some(Value::Signed(n as i64)),
            AstKind::ConstUnsignedChar(n) => Some(Value::Unsigned(n as u64)),
            AstKind::ConstInt(n) => Some(Value::Signed(n as i64)),
            AstKind::ConstUnsignedInt(n) => Some(Value::Unsigned(n as u64)),
            AstKind::ConstLong(n) => Some(Value::Signed(n)),
            AstKind::ConstUnsignedLong(n) => Some(Value::Unsigned(n)),
            AstKind::ConstFloat(n) => Some(Value::Double(n as f64)),
            AstKind::ConstDouble(n) => Some(Value::Double(n)),
            AstKind::ConstLongDouble(n) => Some(Value::LongDouble(n)),
            AstKind::ConstComplex(parts) => Some(Value::Complex(parts)),
            _ => None,
        }
    }

    fn is_non_zero(self) -> bool {
        match self {
            Value::Signed(n) => n != 0,
            Value::Unsigned(n) => n != 0,
            Value::Double(n) => n != 0.0,
            Value::LongDouble(n) => !n.is_zero(),
            Value::Complex(parts) => parts.iter().any(|n| !n.is_zero()),
        }
    }

    fn bits(self) -> Option<u64> {
        match self {
            Value::Signed(n) => Some(n as u64),
            Value::Unsigned(n) => Some(n),
            Value::Double(_) | Value::LongDouble(_) | Value::Complex(_) => None,
        }
    }

    // The real part, which no other kind of value has any more bits than.
    fn real(self) -> LongDouble {
        match self {
            Value::Signed(n) => LongDouble::from_integer(n as i128),
            Value::Unsigned(n) => LongDouble::from_integer(n as i128),
            Value::Double(n) => LongDouble::from_f64(n),
            Value::LongDouble(n) | Value::Complex([n, _]) => n,
        }
    }

    fn parts(self) -> complex::Parts<LongDouble> {
        match self {
            Value::Complex([real, imaginary]) => (real, Some(imaginary)),
            _ => (self.real(), None),
        }
    }

    // The constant of a type which has this value, if there can be one.
    fn convert_to(self, ty: &TypeRef) -> Option<AstKind> {
        if is_complex_type(ty) {
            let part = |n: LongDouble| {
                let kind = Value::LongDouble(n).convert_to(&real_type(ty))?;
                Some(Value::from_kind(&kind)?.real())
            };
            let (real, imaginary) = self.parts();
            let imaginary = imaginary.unwrap_or(LongDouble::from_integer(0));
            return Some(AstKind::ConstComplex([
                part(real)?,
                part(imaginary)?,
            ]));
        }

        if is_float_type(ty) {
            return Some(AstKind::ConstFloat(match self {
                Value::Signed(n) => n as f32,
                Value::Unsigned(n) => n as f32,
                Value::Double(n) => n as f32,
                Value::LongDouble(n) | Value::Complex([n, _]) => n.to_f32(),
            }));
        }

        if is_double_type(ty) {
            return Some(AstKind::ConstDouble(match self {
                Value::Signed(n) => n as f64,
                Value::Unsigned(n) => n as f64,
                Value::Double(n) => n,
                Value::LongDouble(n) | Value::Complex([n, _]) => n.to_f64(),
            }));
        }

        if is_long_double_type(ty) {
            return Some(AstKind::ConstLongDouble(self.real()));
        }

        // Anything other than zero is true, however small it is.
        if is_bool_type(ty) {
            return Some(AstKind::ConstInt(self.is_non_zero() as i32));
        }

        let bits = match self {
            Value::Signed(n) => n as u64,
            Value::Unsigned(n) => n,
            Value::Double(n) => clamped_bits(n as i128, ty),
            Value::LongDouble(n) | Value::Complex([n, _]) => {
                clamped_bits(n.to_integer(), ty)
            }
        };

        match (&ty.kind, is_signed(ty)) {
            (TypeKind::Char | TypeKind::SignedChar, true) => {
                Some(AstKind::ConstChar(bits as i8))
            }
            (TypeKind::Char | TypeKind::UnsignedChar, _) => {
                Some(AstKind::ConstUnsignedChar(bits as u8))
            }
            // There aren't any constants with these types, but an int can hold
            // all of their values.
            (TypeKind::Short, true) => {
                Some(AstKind::ConstInt(bits as i16 as i32))
            }
            (TypeKind::Short, false) => {
                Some(AstKind::ConstInt(bits as u16 as i32))
            }
            (TypeKind::Int, true) => Some(AstKind::ConstInt(bits as i32)),
            (TypeKind::Int, false) => {
                Some(AstKind::ConstUnsignedInt(bits as u32))
            }
            (TypeKind::Long | TypeKind::LongLong | TypeKind::IntCap, true) => {
                Some(AstKind::ConstLong(bits as i64))
            }
            (TypeKind::Long | TypeKind::LongLong | TypeKind::IntCap, false) => {
                Some(AstKind::ConstUnsignedLong(bits))
            }
            _ => None,
        }
    }
}

// The closest value to a number which an integer type has, or for those which
// are smaller than an int, which that does.
fn clamped_bits(value: i128, ty: &TypeRef) -> u64 {
    let (min, max) = match (size_of(ty).min(8), is_signed(ty)) {
        (8, true) => (i64::MIN as i128, i64::MAX as i128),
        (8, false) => (0, u64::MAX as i128),
        (4, false) => (0, u32::MAX as i128),
        _ => (i32::MIN as i128, i32::MAX as i128),
    };
    value.clamp(min, max) as u64
}

impl BinaryOp {
    // Whether a comparison is true, given the order of its operands. There
    // isn't one when either is a NaN.
    pub fn is_true(self, order: Option<Ordering>) -> bool {
        match self {
            Self::Equal => order.is_some_and(|o| o.is_eq()),
            Self::NotEq => order.is_none_or(|o| o.is_ne()),
            Self::Less => order.is_some_and(|o| o.is_lt()),
            Self::LessOrEq => order.is_some_and(|o| o.is_le()),
            Self::Greater => order.is_some_and(|o| o.is_gt()),
            Self::GreaterOrEq => order.is_some_and(|o| o.is_ge()),
            _ => unreachable!(),
        }
    }

    // The integers are extended to 64 bits, and so is the result.
    pub fn fold_int(self, lhs: u64, rhs: u64, is_signed: bool) -> Option<u64> {
        let (l, r) = (lhs as i64, rhs as i64);

        Some(match self {
            Self::Add => lhs.wrapping_add(rhs),
            Self::Subtract => lhs.wrapping_sub(rhs),
            Self::Multiply => lhs.wrapping_mul(rhs),
            Self::MultiplyHigh if is_signed => {
                ((l as i128 * r as i128) >> 64) as u64
            }
            Self::MultiplyHigh => ((lhs as u128 * rhs as u128) >> 64) as u64,
            Self::Divide | Self::Modulo if rhs == 0 => return None,
            Self::Divide if is_signed => l.wrapping_div(r) as u64,
            Self::Divide => lhs / rhs,
            Self::Modulo if is_signed => l.wrapping_rem(r) as u64,
            Self::Modulo => lhs % rhs,
            Self::LeftShift => lhs << rhs,
            Self::RightShift if is_signed => (l >> rhs) as u64,
            Self::RightShift => lhs >> rhs,
            Self::And => lhs & rhs,
            Self::Or => lhs | rhs,
            Self::Xor => lhs ^ rhs,
            _ if is_signed => self.is_true(Some(l.cmp(&r))) as u64,
            _ => self.is_true(Some(lhs.cmp(&rhs))) as u64,
        })
    }

    pub fn fold_fp<T>(self, lhs: T, rhs: T) -> Option<T>
    where
        T: Add<Output = T>
            + Sub<Output = T>
            + Mul<Output = T>
            + Div<Output = T>,
    {
        match self {
            Self::Add => Some(lhs + rhs),
            Self::Subtract => Some(lhs - rhs),
            Self::Multiply => Some(lhs * rhs),
            Self::Divide => Some(lhs / rhs),
            _ => None,
        }
    }
}

fn fold_binary(
    op: BinaryOp,
    ty: &TypeRef,
    lhs: Value,
    rhs: Value,
) -> Option<Value> {
    let is_signed = matches!(lhs, Value::Signed(_));

    if let (Some(l), Some(mut r)) = (lhs.bits(), rhs.bits()) {
        if matches!(op, BinaryOp::LeftShift | BinaryOp::RightShift) {
            r %= size_of(ty).min(8) as u64 * 8;
        }
        let bits = op.fold_int(l, r, is_signed)?;
        return Some(if is_signed || op.is_comparison() {
            Value::Signed(bits as i64)
        } else {
            Value::Unsigned(bits)
        });
    }

    if matches!(lhs, Value::Complex(_)) || matches!(rhs, Value::Complex(_)) {
        let (l, r) = (lhs.parts(), rhs.parts());
        if !op.is_comparison() {
            return complex::fold(op, &real_type(ty), l, r).map(Value::Complex);
        }
        let zero = LongDouble::from_integer(0);
        let (l_part, r_part) = (l.1.unwrap_or(zero), r.1.unwrap_or(zero));
        let is_equal = BinaryOp::Equal.is_true(l.0.partial_cmp(&r.0))
            && BinaryOp::Equal.is_true(l_part.partial_cmp(&r_part));
        let value = is_equal == (op == BinaryOp::Equal);
        return Some(Value::Signed(value as i64));
    }

    if op.is_comparison() {
        let order = match (lhs, rhs) {
            (Value::Double(l), Value::Double(r)) => l.partial_cmp(&r),
            (Value::LongDouble(l), Value::LongDouble(r)) => l.partial_cmp(&r),
            _ => return None,
        };
        return Some(Value::Signed(op.is_true(order) as i64));
    }

    match (lhs, rhs) {
        (Value::Double(l), Value::Double(r)) => {
            op.fold_fp(l, r).map(Value::Double)
        }
        (Value::LongDouble(l), Value::LongDouble(r)) => {
            op.fold_fp(l, r).map(Value::LongDouble)
        }
        _ => None,
    }
}

// The value of an expression whose operands have already been folded.
fn fold_value(arena: &AstArena, id: AstId) -> Option<Value> {
    let kind = &arena[id].kind;

    match kind {
        AstKind::LogicAnd { left, right } => {
            let value = Value::of(arena, *left)?.is_non_zero()
                && Value::of(arena, *right)?.is_non_zero();
            Some(Value::Signed(value as i64))
        }
        AstKind::LogicOr { left, right } => {
            let value = Value::of(arena, *left)?.is_non_zero()
                || Value::of(arena, *right)?.is_non_zero();
            Some(Value::Signed(value as i64))
        }
        AstKind::Binary { op, left, right } => fold_binary(
            *op,
            &arena[id].ty,
            Value::of(arena, *left)?,
            Value::of(arena, *right)?,
        ),
        AstKind::Not { expr } => {
            let value = !Value::of(arena, *expr)?.is_non_zero();
            Some(Value::Signed(value as i64))
        }
        AstKind::Negate { expr } => Some(match Value::of(arena, *expr)? {
            Value::Signed(n) => Value::Signed(n.wrapping_neg()),
            Value::Unsigned(n) => Value::Unsigned(n.wrapping_neg()),
            Value::Double(n) => Value::Double(-n),
            Value::LongDouble(n) => Value::LongDouble(-n),
            Value::Complex(parts) => Value::Complex(parts.map(|n| -n)),
        }),
        AstKind::Complement { expr } => match Value::of(arena, *expr)? {
            Value::Signed(n) => Some(Value::Signed(!n)),
            Value::Unsigned(n) => Some(Value::Unsigned(!n)),
            Value::Double(_) | Value::LongDouble(_) | Value::Complex(_) => None,
        },
        AstKind::Complex { real, imaginary } => Some(Value::Complex([
            Value::of(arena, *real)?.real(),
            Value::of(arena, *imaginary)?.real(),
        ])),
        AstKind::SwapBytes { size, expr } => {
            let bits = Value::of(arena, *expr)?.bits()?;
            let unused_bits = 64 - size * 8;
            Some(Value::Unsigned(bits.swap_bytes() >> unused_bits))
        }
        // There's no answer for zero.
        AstKind::LeadingZeros { size, expr } => {
            let bits = Value::of(arena, *expr)?.bits()?;
            let unused_bits = 64 - *size as u32 * 8;
            (bits != 0).then(|| {
                Value::Signed((bits.leading_zeros() - unused_bits) as i64)
            })
        }
        AstKind::Plus { expr } | AstKind::Cast { expr, .. } => {
            Value::of(arena, *expr)
        }
        AstKind::SizeOf { size, .. } => {
            size.map(|size| Value::Unsigned(size as u64))
        }
        AstKind::AlignOf { alignment, .. } => {
            Some(Value::Unsigned(*alignment as u64))
        }
        _ => None,
    }
}

// The value of a pointer which is converted to an integer, if it isn't to
// something which only gets an address when linking.
fn fold_address(arena: &AstArena, symtab: &SymTab, id: AstId) -> Option<Value> {
    let AstKind::Cast { expr, .. } = arena[id].kind else {
        return None;
    };
    if !is_int_type(&arena[id].ty) || !is_pointer_type(&arena[expr].ty) {
        return None;
    }

    let address = const_address(arena, symtab, id)?;
    matches!(address.base, AddressBase::None)
        .then_some(Value::Signed(address.offset))
}

// The values which an integer type has.
fn int_range(ty: &TypeRef) -> (i128, i128) {
    let nr_bits = size_of(ty).min(8) * 8;
    if is_signed(ty) {
        (-(1 << (nr_bits - 1)), (1 << (nr_bits - 1)) - 1)
    } else {
        (0, (1 << nr_bits) - 1)
    }
}

// Whether a constant expression's value doesn't fit in its type, given that its
// operands have been folded. Only a conversion can do that for an unsigned type.
fn is_overflow(arena: &AstArena, id: AstId) -> bool {
    let ty = &arena[id].ty;
    if !is_int_type(ty) || is_bool_type(ty) {
        return false;
    }

    let value = match arena[id].kind {
        AstKind::Cast { expr, .. } => match Value::of(arena, expr) {
            Some(Value::Double(n)) => Some(n as i128),
            Some(Value::LongDouble(n) | Value::Complex([n, _])) => {
                Some(n.to_integer())
            }
            _ => None,
        },
        AstKind::Negate { expr } if is_signed(ty) => {
            const_int_value(arena, expr).map(|n| -n)
        }
        AstKind::Binary { op, left, right } if is_signed(ty) => {
            match (const_int_value(arena, left), const_int_value(arena, right))
            {
                (Some(l), Some(r)) => match op {
                    BinaryOp::Add => Some(l + r),
                    BinaryOp::Subtract => Some(l - r),
                    BinaryOp::Multiply => Some(l * r),
                    BinaryOp::Divide => l.checked_div(r),
                    _ => None,
                },
                _ => None,
            }
        }
        _ => None,
    };

    let (min, max) = int_range(ty);
    value.is_some_and(|value| value < min || value > max)
}

// Whether something is shifted by a negative amount, or by all of its bits.
fn is_shift_out_of_range(arena: &AstArena, id: AstId) -> bool {
    let AstKind::Binary {
        op: BinaryOp::LeftShift | BinaryOp::RightShift,
        right,
        ..
    } = arena[id].kind
    else {
        return false;
    };
    let nr_bits = size_of(&arena[id].ty).min(8) as i128 * 8;
    const_int_value(arena, right)
        .is_some_and(|count| !(0..nr_bits).contains(&count))
}

// Keeps track of what has overflowed in a node which is about to be folded.
fn note_overflows(arena: &mut AstArena, id: AstId) {
    if is_overflow(arena, id) {
        arena.add_overflow(id, SemanticError::Overflow);
    }
    if is_shift_out_of_range(arena, id) {
        arena.add_overflow(id, SemanticError::ShiftOutOfRange);
    }

    let unused = match arena[id].kind {
        AstKind::SizeOf { operand, .. } => Some(operand),
        AstKind::LogicAnd { left, right } => Value::of(arena, left)
            .filter(|value| !value.is_non_zero())
            .map(|_| right),
        AstKind::LogicOr { left, right } => Value::of(arena, left)
            .filter(|value| value.is_non_zero())
            .map(|_| right),
        _ => None,
    };
    if let Some(unused) = unused {
        arena.remove_overflows(unused);
    }

    let mut index = 0;
    while let Some(child) = arena.child(id, index) {
        arena.move_overflows(child, id);
        index += 1;
    }
}

fn fold_node(arena: &mut AstArena, symtab: &SymTab, id: AstId) {
    // The type still has to be reached, for its length to be worked out.
    if let AstKind::Cast {
        type_spec: Some(type_spec),
        ..
    } = arena[id].kind
        && arena.variable_type(type_spec).is_some()
    {
        return;
    }

    if let AstKind::Ternary {
        left,
        middle,
        right,
    } = arena[id].kind
    {
        if let Some(cond) = Value::of(arena, left) {
            let (taken, unused) = if cond.is_non_zero() {
                (middle, right)
            } else {
                (right, middle)
            };
            arena.remove_overflows(unused);
            arena.move_overflows(left, id);
            arena.move_overflows(taken, id);
            arena.keep_loc(id);
            arena[id] = arena[taken].clone();
        }
    } else if let Some(value) =
        fold_value(arena, id).or_else(|| fold_address(arena, symtab, id))
        && let Some(kind) = value.convert_to(&arena[id].ty)
    {
        note_overflows(arena, id);
        arena.keep_loc(id);
        arena[id].kind = kind;
    }
}

fn fold_tree(arena: &mut AstArena, symtab: &SymTab, id: AstId) {
    let mut index = 0;
    while let Some(child) = arena.child(id, index) {
        // A length which isn't constant doesn't have a type while parsing.
        if !has_type(arena, child) {
            index += 1;
            continue;
        }
        fold_tree(arena, symtab, child);
        index += 1;
    }

    fold_node(arena, symtab, id);
}

// Uses the type annotator while the file is still being parsed.
fn annotate_while_parsing(
    arena: &mut AstArena,
    annotate: impl FnOnce(
        &mut TypeAnnotator,
        &mut AstArena,
    ) -> Result<TypeRef, Error>,
) -> Result<TypeRef, Error> {
    let mut annotator = TypeAnnotator::while_parsing();
    let ty = annotate(&mut annotator, arena);
    annotator.undo(arena);
    ty
}

// Finds the type of an expression's value.
pub fn value_type_while_parsing(
    arena: &mut AstArena,
    symtab: &SymTab,
    id: AstId,
) -> Result<TypeRef, Error> {
    annotate_while_parsing(arena, |annotator, arena| {
        annotator.value(arena, symtab, id)
    })
}

// Finds the type which a type name stands for.
pub fn type_while_parsing(
    arena: &mut AstArena,
    symtab: &SymTab,
    type_spec: AstId,
) -> Result<TypeRef, Error> {
    annotate_while_parsing(arena, |annotator, arena| {
        annotator.annotate(arena, symtab, type_spec)
    })
}

// Replaces an expression with its value while its file is still being parsed.
// It's left as an expression if it isn't constant. Returns whether standard C
// allows it as an integer constant, which not everything with a value is.
pub fn eval_while_parsing(
    arena: &mut AstArena,
    symtab: &SymTab,
    id: AstId,
) -> Result<bool, Error> {
    if Value::of(arena, id).is_some() {
        return Ok(is_int_type(&arena[id].ty));
    }

    let mut annotator = TypeAnnotator::while_parsing();
    let annotated = annotator.annotate(arena, symtab, id);

    let is_standard = annotated.is_ok() && is_int_const_expr(arena, id);
    if annotated.is_ok() {
        fold_tree(arena, symtab, id);
    }
    let folded = arena[id].clone();
    annotator.undo(arena);
    annotated?;

    arena[id] = folded;
    Ok(is_standard)
}

pub fn is_lvalue(arena: &AstArena, id: AstId) -> bool {
    match &arena[id].kind {
        AstKind::Identifier { .. }
        | AstKind::Deref { .. }
        | AstKind::Subscript { .. }
        | AstKind::CompoundLiteral { .. }
        | AstKind::ConstString(..) => true,
        AstKind::Member { expr, .. } => is_lvalue(arena, *expr),
        _ => false,
    }
}

// The value of a constant, however it's converted.
fn const_value(arena: &AstArena, id: AstId) -> Option<Value> {
    match &arena[id].kind {
        AstKind::Initialiser {
            value: Some(expr), ..
        }
        | AstKind::Cast { expr, .. } => const_value(arena, *expr),
        kind => Value::from_kind(kind),
    }
}

pub fn const_int_value(arena: &AstArena, id: AstId) -> Option<i128> {
    match const_value(arena, id)? {
        Value::Signed(n) => Some(n as i128),
        Value::Unsigned(n) => Some(n as i128),
        Value::Double(_) | Value::LongDouble(_) | Value::Complex(_) => None,
    }
}

// Whether a string is what __func__ stands for.
pub fn is_function_name(arena: &AstArena, id: AstId) -> bool {
    let ty = &arena[id].ty;
    matches!(arena[id].kind, AstKind::ConstString(..))
        && is_array_type(ty)
        && qualifiers_of(&as_base_type(ty)) != 0
}

pub fn is_const_string_expr(arena: &AstArena, id: AstId) -> bool {
    match &arena[id].kind {
        AstKind::Initialiser {
            value: Some(subexpr),
            ..
        } => is_const_string_expr(arena, *subexpr),
        AstKind::Cast { expr: subexpr, .. } => {
            is_pointer_type(&arena[id].ty)
                && is_const_string_expr(arena, *subexpr)
        }
        AstKind::AddrOf { expr: subexpr } => {
            matches!(&arena[*subexpr].kind, AstKind::ConstString(..))
        }
        AstKind::ConstString(..) => true,
        _ => false,
    }
}

// What the address of something with static storage is relative to.
#[derive(Clone, Copy)]
pub enum AddressBase {
    // The identifier of a variable or function, or a compound literal.
    Name(AstId),
    String(AstId),
    // There isn't one, so the offset is the whole address.
    None,
}

#[derive(Clone, Copy)]
pub struct Address {
    pub base: AddressBase,
    pub offset: i64,
}

impl Address {
    fn add(self, count: i64, size: usize) -> Address {
        Address {
            base: self.base,
            offset: self.offset.wrapping_add(count.wrapping_mul(size as i64)),
        }
    }
}

fn const_offset(arena: &AstArena, id: AstId) -> Option<i64> {
    Some(Value::of(arena, id)?.bits()? as i64)
}

// The value of an expression which is an address, or an integer made from one,
// if it's known before the program is run.
pub fn const_address(
    arena: &AstArena,
    symtab: &SymTab,
    id: AstId,
) -> Option<Address> {
    let ty = &arena[id].ty;

    match &arena[id].kind {
        AstKind::Initialiser {
            value: Some(expr), ..
        } => const_address(arena, symtab, *expr),
        AstKind::AddrOf { expr } => object_address(arena, symtab, *expr),
        AstKind::Cast { expr, .. } => {
            let address = const_address(arena, symtab, *expr)?;

            if is_pointer_type(ty) || (is_int_type(ty) && size_of(ty) >= 8) {
                return Some(address);
            }

            // Nothing has an address of zero, and only a number can be made
            // smaller.
            let offset = match address.base {
                AddressBase::None => {
                    let kind = Value::Signed(address.offset).convert_to(ty)?;
                    Value::from_kind(&kind)?.bits()? as i64
                }
                _ if is_bool_type(ty) => 1,
                _ => return None,
            };
            Some(Address {
                base: AddressBase::None,
                offset,
            })
        }
        AstKind::Binary { op, left, right } => {
            let (pointer, count) = match (op, const_offset(arena, *right)) {
                (BinaryOp::Add, Some(count)) => (*left, count),
                (BinaryOp::Add, None) => (*right, const_offset(arena, *left)?),
                (BinaryOp::Subtract, count) => (*left, count?.wrapping_neg()),
                _ => return None,
            };
            let address = const_address(arena, symtab, pointer)?;
            Some(address.add(count, step_size(ty)))
        }
        _ => Some(Address {
            base: AddressBase::None,
            offset: const_offset(arena, id)?,
        }),
    }
}

// How far adding one to a value of this type moves it.
fn step_size(ty: &TypeRef) -> usize {
    if is_pointer_type(ty) {
        size_of(&as_base_type(ty))
    } else {
        1
    }
}

// Whether a compound literal lasts for the whole of the program.
pub fn is_static_literal(arena: &AstArena, id: AstId) -> bool {
    arena[id].scope == FILE_SCOPE
}

fn object_address(
    arena: &AstArena,
    symtab: &SymTab,
    id: AstId,
) -> Option<Address> {
    match &arena[id].kind {
        AstKind::Identifier { .. } => {
            let sym = resolve(symtab, arena, &id)?;
            let is_static = symtab[sym].kind == SymKind::Function
                || has_static_storage_duration(symtab, sym);

            // Where one of these is depends on the thread.
            let is_known = is_static && !symtab[sym].is_thread_local;

            is_known.then_some(Address {
                base: AddressBase::Name(id),
                offset: 0,
            })
        }
        AstKind::CompoundLiteral { .. } => is_static_literal(arena, id)
            .then_some(Address {
                base: AddressBase::Name(id),
                offset: 0,
            }),
        AstKind::ConstString(..) => Some(Address {
            base: AddressBase::String(id),
            offset: 0,
        }),
        AstKind::Deref { expr } => const_address(arena, symtab, *expr),
        AstKind::Subscript { left, right } => {
            let index = const_offset(arena, *right)?;
            let address = const_address(arena, symtab, *left)?;
            Some(address.add(index, size_of(&arena[id].ty)))
        }
        AstKind::Member { expr, name } => {
            let TypeKind::Struct(def) = &arena[*expr].ty.kind else {
                return None;
            };
            let member = def.member(arena.token_str(name))?;
            let address = object_address(arena, symtab, *expr)?;
            Some(address.add(1, member.offset))
        }
        _ => None,
    }
}

pub fn is_const_expr(arena: &AstArena, symtab: &SymTab, id: AstId) -> bool {
    match &arena[id].kind {
        AstKind::CompoundInitialiser(init) => init
            .values()
            .all(|value| is_const_expr(arena, symtab, value)),
        AstKind::Initialiser { value: None, .. } => true,
        _ => {
            const_value(arena, id).is_some()
                || is_const_string_expr(arena, id)
                || const_address(arena, symtab, id).is_some()
        }
    }
}

// Whether an expression is made only of integer constants, and floating point ones
// which are cast to integers. This has to be known before it's folded.
fn is_int_const_expr(arena: &AstArena, id: AstId) -> bool {
    if !is_int_type(&arena[id].ty) {
        return false;
    }

    let is_const = |id: &AstId| is_int_const_expr(arena, *id);
    match &arena[id].kind {
        AstKind::SizeOf { size, .. } => size.is_some(),
        AstKind::AlignOf { .. } => true,
        AstKind::Plus { expr }
        | AstKind::Negate { expr }
        | AstKind::Complement { expr }
        | AstKind::SwapBytes { expr, .. }
        | AstKind::LeadingZeros { expr, .. }
        | AstKind::Not { expr } => is_const(expr),
        AstKind::Cast { expr, .. } => {
            is_const(expr)
                || Value::of(arena, *expr).is_some()
                || arena.offsets.contains(expr)
        }
        AstKind::Binary { left, right, .. }
        | AstKind::LogicAnd { left, right }
        | AstKind::LogicOr { left, right } => is_const(left) && is_const(right),
        AstKind::Ternary {
            left,
            middle,
            right,
        } => [left, middle, right].into_iter().all(is_const),
        _ => Value::of(arena, id).is_some(),
    }
}

// This depends on the value of the expression, so it's folded.
pub fn is_null_pointer_const_expr(
    arena: &mut AstArena,
    symtab: &SymTab,
    id: AstId,
) -> bool {
    let ty = &arena[id].ty;
    let is_void_pointer =
        is_void_pointer_type(ty) && qualifiers_of(&as_base_type(ty)) == 0;

    // The type checker adds a cast of its own inside one which was written.
    let mut operand = id;
    if is_void_pointer {
        if let AstKind::Cast { expr, .. } = arena[id].kind {
            operand = expr;
        }
        if let AstKind::Cast {
            type_spec: None,
            expr,
        } = arena[operand].kind
        {
            operand = expr;
        }
    }
    // This could have been folded already.
    let is_const =
        Value::of(arena, id).is_some() || is_int_const_expr(arena, operand);
    if !is_const {
        return false;
    }
    fold_tree(arena, symtab, id);
    const_int_value(arena, id) == Some(0) && !arena.has_overflow(id)
}

// The constant which has the same value as another one but a different type.
pub fn convert_const(kind: &AstKind, ty: &TypeRef) -> Option<AstKind> {
    Value::from_kind(kind)?.convert_to(ty)
}

pub struct Folder;

impl Pass for Folder {
    fn exit(
        &mut self,
        stage: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        fold_node(&mut stage.arena, &stage.symtab, id);
        Ok(())
    }
}
