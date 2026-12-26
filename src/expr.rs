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

use crate::ast::*;
use crate::errors::Error;
use crate::long_double::LongDouble;
use crate::symtab::*;
use crate::types::*;
use crate::walk::ast::AstVisitor;

// The value of a constant. Integers are extended to 64 bits, and a float is held
// as a double. Rounding the result of an operation on doubles back to a float
// gives the same answer as doing it on floats.
#[derive(Clone, Copy)]
enum Value {
    Signed(i64),
    Unsigned(u64),
    Double(f64),
    LongDouble(LongDouble),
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
            _ => None,
        }
    }

    fn is_non_zero(self) -> bool {
        match self {
            Value::Signed(n) => n != 0,
            Value::Unsigned(n) => n != 0,
            Value::Double(n) => n != 0.0,
            Value::LongDouble(n) => !n.is_zero(),
        }
    }

    fn bits(self) -> Option<u64> {
        match self {
            Value::Signed(n) => Some(n as u64),
            Value::Unsigned(n) => Some(n),
            Value::Double(_) | Value::LongDouble(_) => None,
        }
    }

    // The constant of a type which has this value, if there can be one.
    fn convert_to(self, ty: &TypeRef) -> Option<AstKind> {
        if is_float_type(ty) {
            return Some(AstKind::ConstFloat(match self {
                Value::Signed(n) => n as f32,
                Value::Unsigned(n) => n as f32,
                Value::Double(n) => n as f32,
                Value::LongDouble(n) => n.to_f32(),
            }));
        }

        if is_double_type(ty) {
            return Some(AstKind::ConstDouble(match self {
                Value::Signed(n) => n as f64,
                Value::Unsigned(n) => n as f64,
                Value::Double(n) => n,
                Value::LongDouble(n) => n.to_f64(),
            }));
        }

        if is_long_double_type(ty) {
            return Some(AstKind::ConstLongDouble(match self {
                Value::Signed(n) => LongDouble::from_integer(n as i128),
                Value::Unsigned(n) => LongDouble::from_integer(n as i128),
                Value::Double(n) => LongDouble::from_f64(n),
                Value::LongDouble(n) => n,
            }));
        }

        // Anything other than zero is true, however small it is.
        if is_bool_type(ty) {
            return Some(AstKind::ConstInt(self.is_non_zero() as i32));
        }

        let bits = match self {
            Value::Signed(n) => n as u64,
            Value::Unsigned(n) => n,
            Value::Double(n) => match (size_of(ty), is_signed(ty)) {
                (8, true) => n as i64 as u64,
                (8, false) => n as u64,
                (4, false) => n as u32 as u64,
                _ => n as i32 as u64,
            },
            Value::LongDouble(n) => {
                let n = n.to_integer();
                match (size_of(ty), is_signed(ty)) {
                    (8, true) => {
                        n.clamp(i64::MIN as i128, i64::MAX as i128) as u64
                    }
                    (8, false) => n.clamp(0, u64::MAX as i128) as u64,
                    (4, false) => n.clamp(0, u32::MAX as i128) as u64,
                    _ => n.clamp(i32::MIN as i128, i32::MAX as i128) as u64,
                }
            }
        };

        match (&ty.kind, is_signed(ty)) {
            (TypeKind::Char | TypeKind::SignedChar, _) => {
                Some(AstKind::ConstChar(bits as i8))
            }
            (TypeKind::UnsignedChar, _) => {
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
            (TypeKind::Long | TypeKind::LongLong, true) => {
                Some(AstKind::ConstLong(bits as i64))
            }
            (TypeKind::Long | TypeKind::LongLong, false) => {
                Some(AstKind::ConstUnsignedLong(bits))
            }
            _ => None,
        }
    }
}

fn fold_arithmetic(kind: &AstKind, lhs: Value, rhs: Value) -> Option<Value> {
    match (lhs, rhs) {
        (Value::Signed(l), Value::Signed(r)) => {
            let value = match kind {
                AstKind::Add { .. } => l.wrapping_add(r),
                AstKind::Subtract { .. } => l.wrapping_sub(r),
                AstKind::Multiply { .. } => l.wrapping_mul(r),
                AstKind::Divide { .. } if r != 0 => l.wrapping_div(r),
                AstKind::Modulo { .. } if r != 0 => l.wrapping_rem(r),
                AstKind::And { .. } => l & r,
                AstKind::Or { .. } => l | r,
                AstKind::Xor { .. } => l ^ r,
                _ => return None,
            };
            Some(Value::Signed(value))
        }
        (Value::Unsigned(l), Value::Unsigned(r)) => {
            let value = match kind {
                AstKind::Add { .. } => l.wrapping_add(r),
                AstKind::Subtract { .. } => l.wrapping_sub(r),
                AstKind::Multiply { .. } => l.wrapping_mul(r),
                AstKind::Divide { .. } if r != 0 => l / r,
                AstKind::Modulo { .. } if r != 0 => l % r,
                AstKind::And { .. } => l & r,
                AstKind::Or { .. } => l | r,
                AstKind::Xor { .. } => l ^ r,
                _ => return None,
            };
            Some(Value::Unsigned(value))
        }
        (Value::Double(l), Value::Double(r)) => {
            let value = match kind {
                AstKind::Add { .. } => l + r,
                AstKind::Subtract { .. } => l - r,
                AstKind::Multiply { .. } => l * r,
                AstKind::Divide { .. } => l / r,
                _ => return None,
            };
            Some(Value::Double(value))
        }
        (Value::LongDouble(l), Value::LongDouble(r)) => {
            let value = match kind {
                AstKind::Add { .. } => l + r,
                AstKind::Subtract { .. } => l - r,
                AstKind::Multiply { .. } => l * r,
                AstKind::Divide { .. } => l / r,
                _ => return None,
            };
            Some(Value::LongDouble(value))
        }
        _ => None,
    }
}

fn fold_shift(
    kind: &AstKind,
    ty: &TypeRef,
    lhs: Value,
    rhs: Value,
) -> Option<Value> {
    let count = rhs.bits()? as u32 % (size_of(ty) as u32 * 8);

    match (kind, lhs) {
        (AstKind::LeftShift { .. }, Value::Signed(n)) => {
            Some(Value::Signed(n << count))
        }
        (AstKind::LeftShift { .. }, Value::Unsigned(n)) => {
            Some(Value::Unsigned(n << count))
        }
        (AstKind::RightShift { .. }, Value::Signed(n)) => {
            Some(Value::Signed(n >> count))
        }
        (AstKind::RightShift { .. }, Value::Unsigned(n)) => {
            Some(Value::Unsigned(n >> count))
        }
        _ => None,
    }
}

fn fold_comparison(kind: &AstKind, lhs: Value, rhs: Value) -> Option<Value> {
    let order = match (lhs, rhs) {
        (Value::Signed(l), Value::Signed(r)) => Some(l.cmp(&r)),
        (Value::Unsigned(l), Value::Unsigned(r)) => Some(l.cmp(&r)),
        // There is no order when either is a NaN.
        (Value::Double(l), Value::Double(r)) => l.partial_cmp(&r),
        (Value::LongDouble(l), Value::LongDouble(r)) => l.partial_cmp(&r),
        _ => return None,
    };
    let result = match kind {
        AstKind::Equal { .. } => order.is_some_and(|o| o.is_eq()),
        AstKind::NotEq { .. } => order.is_none_or(|o| o.is_ne()),
        AstKind::Less { .. } => order.is_some_and(|o| o.is_lt()),
        AstKind::LessOrEq { .. } => order.is_some_and(|o| o.is_le()),
        AstKind::Greater { .. } => order.is_some_and(|o| o.is_gt()),
        AstKind::GreaterOrEq { .. } => order.is_some_and(|o| o.is_ge()),
        _ => return None,
    };

    Some(Value::Signed(result as i64))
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
        AstKind::Add { left, right }
        | AstKind::Subtract { left, right }
        | AstKind::Multiply { left, right }
        | AstKind::Divide { left, right }
        | AstKind::Modulo { left, right }
        | AstKind::And { left, right }
        | AstKind::Or { left, right }
        | AstKind::Xor { left, right } => fold_arithmetic(
            kind,
            Value::of(arena, *left)?,
            Value::of(arena, *right)?,
        ),
        AstKind::LeftShift { left, right }
        | AstKind::RightShift { left, right } => fold_shift(
            kind,
            &arena[id].ty,
            Value::of(arena, *left)?,
            Value::of(arena, *right)?,
        ),
        AstKind::Equal { left, right }
        | AstKind::NotEq { left, right }
        | AstKind::Less { left, right }
        | AstKind::LessOrEq { left, right }
        | AstKind::Greater { left, right }
        | AstKind::GreaterOrEq { left, right } => fold_comparison(
            kind,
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
        }),
        AstKind::Complement { expr } => match Value::of(arena, *expr)? {
            Value::Signed(n) => Some(Value::Signed(!n)),
            Value::Unsigned(n) => Some(Value::Unsigned(!n)),
            Value::Double(_) | Value::LongDouble(_) => None,
        },
        AstKind::Plus { expr } | AstKind::Cast { expr, .. } => {
            Value::of(arena, *expr)
        }
        AstKind::SizeOf { size, .. } => Some(Value::Unsigned(*size as u64)),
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

fn fold_node(arena: &mut AstArena, symtab: &SymTab, id: AstId) {
    if let AstKind::Ternary {
        left,
        middle,
        right,
    } = arena[id].kind
    {
        if let Some(cond) = Value::of(arena, left) {
            let taken = if cond.is_non_zero() { middle } else { right };
            arena[id] = arena[taken].clone();
        }
    } else if let Some(value) =
        fold_value(arena, id).or_else(|| fold_address(arena, symtab, id))
        && let Some(kind) = value.convert_to(&arena[id].ty)
    {
        arena[id].kind = kind;
    }
}

fn fold_tree(arena: &mut AstArena, symtab: &SymTab, id: AstId) {
    let mut index = 0;
    while let Some(child) = arena.child(id, index) {
        fold_tree(arena, symtab, child);
        index += 1;
    }

    fold_node(arena, symtab, id);
}

// Finds the type of an expression's value while its file is still being parsed.
pub fn value_type_while_parsing(
    arena: &mut AstArena,
    symtab: &SymTab,
    id: AstId,
) -> Result<TypeRef, Error> {
    let mut annotator = TypeAnnotator::while_parsing();
    let ty = annotator.value_type(arena, symtab, id);
    annotator.undo(arena);
    ty
}

// Finds the type which a type name stands for in the same way.
pub fn type_while_parsing(
    arena: &mut AstArena,
    symtab: &SymTab,
    type_spec: AstId,
) -> Result<TypeRef, Error> {
    let mut annotator = TypeAnnotator::while_parsing();
    let result = annotator.annotate(arena, symtab, type_spec);
    annotator.undo(arena);
    result.map(|(_, ty)| ty)
}

// Replaces an expression with its value while its file is still being parsed.
// It's left as an expression if it isn't constant.
pub fn eval_while_parsing(
    arena: &mut AstArena,
    symtab: &SymTab,
    id: AstId,
) -> Result<(), Error> {
    if Value::of(arena, id).is_some() {
        return Ok(());
    }

    let mut annotator = TypeAnnotator::while_parsing();
    let annotated = annotator.annotate(arena, symtab, id);

    if annotated.is_ok() {
        fold_tree(arena, symtab, id);
    }
    let folded = arena[id].clone();
    annotator.undo(arena);
    annotated?;

    arena[id] = folded;
    Ok(())
}

pub fn is_lvalue(arena: &AstArena, id: AstId) -> bool {
    match &arena[id].kind {
        AstKind::Identifier { .. }
        | AstKind::Deref { .. }
        | AstKind::Subscript { .. }
        | AstKind::CompoundLiteral { .. }
        | AstKind::ConstString(_) => true,
        AstKind::Member { expr, .. } => is_lvalue(arena, *expr),
        _ => false,
    }
}

pub fn is_const_unsigned_int_expr(arena: &AstArena, id: AstId) -> bool {
    match &arena[id].kind {
        AstKind::Initialiser {
            type_spec: _,
            value,
        } => {
            if let Some(subexpr) = value {
                is_const_unsigned_int_expr(arena, *subexpr)
            } else {
                true
            }
        }
        AstKind::Cast { expr: subexpr, .. } => {
            is_const_unsigned_int_expr(arena, *subexpr)
        }
        AstKind::ConstUnsignedChar(_)
        | AstKind::ConstUnsignedInt(_)
        | AstKind::ConstUnsignedLong(_) => true,
        _ => false,
    }
}

pub fn is_const_int_expr(arena: &AstArena, id: AstId) -> bool {
    match &arena[id].kind {
        AstKind::Initialiser {
            type_spec: _,
            value,
        } => {
            if let Some(subexpr) = value {
                is_const_int_expr(arena, *subexpr)
            } else {
                true
            }
        }
        AstKind::Cast { expr: subexpr, .. } => {
            is_const_int_expr(arena, *subexpr)
        }
        AstKind::ConstChar(_)
        | AstKind::ConstInt(_)
        | AstKind::ConstLong(_) => true,
        _ => false,
    }
}

pub fn is_const_fp_expr(arena: &AstArena, id: AstId) -> bool {
    match &arena[id].kind {
        AstKind::Initialiser {
            type_spec: _,
            value,
        } => {
            if let Some(subexpr) = value {
                is_const_fp_expr(arena, *subexpr)
            } else {
                true
            }
        }
        AstKind::Cast { expr: subexpr, .. } => {
            is_const_fp_expr(arena, *subexpr)
        }
        AstKind::ConstFloat(_)
        | AstKind::ConstDouble(_)
        | AstKind::ConstLongDouble(_) => true,
        _ => false,
    }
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
            matches!(&arena[*subexpr].kind, AstKind::ConstString(_))
        }
        AstKind::ConstString(_) => true,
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

            if is_pointer_type(ty) || (is_int_type(ty) && size_of(ty) == 8) {
                return Some(address);
            }

            // Nothing has an address of zero.
            let is_number = matches!(address.base, AddressBase::None);
            if is_bool_type(ty) && !is_number {
                return Some(Address {
                    base: AddressBase::None,
                    offset: 1,
                });
            }

            // Only a number can be made smaller.
            let AddressBase::None = address.base else {
                return None;
            };
            let kind = Value::Signed(address.offset).convert_to(ty)?;
            let offset = Value::from_kind(&kind)?.bits()? as i64;
            Some(Address { offset, ..address })
        }
        AstKind::Add { left, right } => {
            if let Some(count) = const_offset(arena, *right) {
                let address = const_address(arena, symtab, *left)?;
                Some(address.add(count, step_size(ty)))
            } else {
                let count = const_offset(arena, *left)?;
                let address = const_address(arena, symtab, *right)?;
                Some(address.add(count, step_size(ty)))
            }
        }
        AstKind::Subtract { left, right } => {
            let count = const_offset(arena, *right)?;
            let address = const_address(arena, symtab, *left)?;
            Some(address.add(count.wrapping_neg(), step_size(ty)))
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
    arena[id].scope == ScopeId(0)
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
        AstKind::ConstString(_) => Some(Address {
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
        AstKind::CompoundInitialiser(initialiser) => {
            for elem in &initialiser.initialisers {
                if !is_const_expr(arena, symtab, elem.value) {
                    return false;
                }
            }

            true
        }
        _ => {
            is_const_int_expr(arena, id)
                || is_const_unsigned_int_expr(arena, id)
                || is_const_fp_expr(arena, id)
                || is_const_string_expr(arena, id)
                || const_address(arena, symtab, id).is_some()
        }
    }
}

pub fn is_null_pointer_const_expr(arena: &AstArena, id: AstId) -> bool {
    let ty = &arena[id].ty;

    let is_void_pointer =
        is_void_pointer_type(ty) && qualifiers_of(&as_base_type(ty)) == 0;

    if !is_int_type(ty) && !is_void_pointer {
        false
    } else if is_const_int_expr(arena, id) && const_int_value(arena, id) == 0 {
        true
    } else {
        is_const_unsigned_int_expr(arena, id)
            && const_unsigned_int_value(arena, id) == 0
    }
}

pub fn const_int_value(arena: &AstArena, id: AstId) -> i64 {
    assert!(is_const_int_expr(arena, id));
    match &arena[id].kind {
        AstKind::Initialiser {
            type_spec: _,
            value: Some(subexpr),
        } => const_int_value(arena, *subexpr),
        AstKind::Cast { expr: subexpr, .. } => const_int_value(arena, *subexpr),
        AstKind::ConstChar(value) => *value as i64,
        AstKind::ConstInt(value) => *value as i64,
        AstKind::ConstLong(value) => *value,
        _ => {
            unreachable!()
        }
    }
}

pub fn const_unsigned_int_value(arena: &AstArena, id: AstId) -> u64 {
    assert!(is_const_unsigned_int_expr(arena, id));
    match &arena[id].kind {
        AstKind::Initialiser {
            type_spec: _,
            value,
        } => {
            if let Some(subexpr) = value {
                const_unsigned_int_value(arena, *subexpr)
            } else {
                unreachable!()
            }
        }
        AstKind::Cast { expr: subexpr, .. } => {
            const_unsigned_int_value(arena, *subexpr)
        }
        AstKind::ConstUnsignedChar(value) => *value as u64,
        AstKind::ConstUnsignedInt(value) => *value as u64,
        AstKind::ConstUnsignedLong(value) => *value,
        _ => unreachable!(),
    }
}

// The constant which has the same value as another one but a different type.
pub fn convert_const(kind: &AstKind, ty: &TypeRef) -> Option<AstKind> {
    Value::from_kind(kind)?.convert_to(ty)
}

pub struct Folder;

impl Folder {
    pub fn new() -> Folder {
        Folder
    }

    fn fold(
        &mut self,
        stage: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        fold_node(&mut stage.arena, &stage.symtab, id);
        Ok(())
    }
}

impl AstVisitor for Folder {
    fn visit_logic_and(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_logic_or(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_add(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_subtract(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_multiply(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_divide(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_modulo(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_left_shift(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_right_shift(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_and(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_or(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_xor(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_equal(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_not_eq(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_less(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_less_or_eq(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_greater(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_greater_or_eq(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_ternary(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_not(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_negate(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_plus(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_complement(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_size_of(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_align_of(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }

    fn visit_cast(
        &mut self,
        s: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.fold(s, id)
    }
}
