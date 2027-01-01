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

use std::cell::{Cell, OnceCell};
use std::collections::HashSet;
use std::fmt;
use std::rc::Rc;

use crate::abi::{INT_SIZE, LONG_SIZE, abi};
use crate::ast::*;
use crate::errors::TypeCheckingError::*;
use crate::errors::{Error, ErrorClass::TypeChecking, TypeCheckingError};
use crate::expr::{is_function_name, is_lvalue, is_null_pointer_const_expr};
use crate::symtab::*;
use crate::tokenising::{AtomicFn, AtomicObject, CapabilityFn, Encoding};
use crate::walk::Pass;

pub type TypeRef = Rc<Type>;
pub type StructRef = Rc<StructType>;

const IS_SIGNED: u8 = 1;
const IS_SCALAR: u8 = 1 << 1;
const IS_ARITHMETIC: u8 = 1 << 2;

// Qualifiers are kept in the flags of a type. Those of an array are always kept
// in its element type instead.
pub const CONST: u8 = 1 << 3;
pub const VOLATILE: u8 = 1 << 4;
pub const RESTRICT: u8 = 1 << 5;
// Unlike the others, this makes a different type.
pub const ATOMIC: u8 = 1 << 6;
const QUALIFIERS: u8 = CONST | VOLATILE | RESTRICT | ATOMIC;

#[derive(Debug, Clone)]
pub struct Type {
    pub kind: TypeKind,
    pub basetype: Option<TypeRef>,
    // For a struct, this is only what the typedef it's from asked for, if it did.
    alignment: usize,
    pub size: usize,
    pub flags: u8,
    // The enum which this integer type stands for, if it does.
    pub enum_def: Option<Rc<EnumType>>,
}

// An enum is the same type as its integer type, so which one it is only matters
// to a debugger. The alignment follows from the rest, unless a typedef asked for
// more, and that doesn't make it a different type.
impl PartialEq for Type {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.basetype == other.basetype
            && self.size == other.size
            && self.flags == other.flags
    }
}

#[derive(Debug)]
pub struct EnumType {
    pub tag: Option<String>,
    pub enumerators: Vec<(String, i128)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeKind {
    Undefined,
    Pointer,
    Void,
    Char,
    SignedChar,
    UnsignedChar,
    Bool,
    Short,
    Int,
    Long,
    LongLong,
    // An integer which can also hold a pointer, when that's a capability. Only
    // the address is used by arithmetic.
    IntCap,
    Float,
    Double,
    LongDouble,
    // Its parts have the base type.
    Complex,
    Array(usize),
    // One whose length is worked out by an expression, when the program reaches
    // where the type is written.
    VariableArray(AstId),
    Function {
        param_tys: Vec<TypeRef>,
        // Whether it can be called with more arguments than these.
        is_variadic: bool,
        // Without this, nothing is known about the parameters.
        has_prototype: bool,
        return_ty: TypeRef,
    },
    Struct(StructRef),
}

// The difference between two pointers has to fit in a ptrdiff_t.
const MAX_SIZE: usize = i64::MAX as usize;

// Where a bit-field is, in bits from the start of its struct.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BitField {
    pub start: usize,
    pub width: usize,
    // Whether it can be anywhere, instead of within a unit of its type.
    pub is_packed: bool,
}

impl BitField {
    // The bit after the last one.
    pub fn end(&self) -> usize {
        self.start + self.width
    }
}

#[derive(Debug, Clone)]
pub struct Member {
    // An anonymous struct or union doesn't have one.
    pub name: Option<String>,
    pub ty: TypeRef,
    pub offset: usize,
    pub bits: Option<BitField>,
}

// A member as it was declared. Only a bit-field has a width.
struct Field {
    name: Option<String>,
    ty: TypeRef,
    width: Option<usize>,
    attributes: Attributes,
}

struct StructLayout {
    members: Vec<Member>,
    unnamed: Vec<BitField>,
    alignment: usize,
    size: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StructKind {
    Struct,
    Union,
}

// A struct or union type is only ever equal to itself, however similar its
// members are to another's. The layout is filled in when the type is completed,
// so types which referred to it while it was incomplete see it too.
pub struct StructType {
    pub tag: Option<String>,
    pub kind: StructKind,
    pub member_nodes: OnceCell<Vec<AstId>>,
    layout: OnceCell<StructLayout>,
    // Whether the definition comes before what's being parsed or type checked.
    is_complete: Cell<bool>,
}

impl StructType {
    pub fn new(tag: Option<String>, kind: StructKind) -> Self {
        Self {
            tag,
            kind,
            member_nodes: OnceCell::new(),
            layout: OnceCell::new(),
            is_complete: Cell::new(false),
        }
    }

    pub fn is_union(&self) -> bool {
        self.kind == StructKind::Union
    }

    pub fn is_complete(&self) -> bool {
        self.is_complete.get()
    }

    pub fn set_complete(&self, is_complete: bool) {
        self.is_complete.set(is_complete);
    }

    // The members can't be aligned to more than the maximum, if there is one. This
    // returns whether it isn't too large.
    fn complete(
        &self,
        fields: Vec<Field>,
        struct_attributes: Attributes,
        max_alignment: Option<u8>,
    ) -> bool {
        let max_align = max_alignment.map_or(usize::MAX, usize::from);
        let mut members = Vec::new();
        let mut unnamed = Vec::new();
        let mut alignment = 1;
        // How many bits have been used so far. There can be more of them than fit
        // in a usize.
        let mut end: u128 = 0;

        for Field {
            name,
            ty,
            width,
            attributes,
        } in fields
        {
            let is_packed = attributes.is_packed || struct_attributes.is_packed;
            let min_align = attributes.alignment.max(1);
            let natural_align = alignment_of(&ty);
            let member_align = if is_packed {
                min_align
            } else {
                natural_align.max(min_align)
            }
            .min(max_align);
            let unit = size_of(&ty) as u128 * 8;
            let width_bits = width.map(|width| width as u128);
            // A bit-field only starts on a new byte if it was asked to.
            let bit_align =
                (attributes.alignment.min(max_align) as u128 * 8).max(1);
            // With a maximum, they all follow on from each other.
            let is_loose = is_packed || max_alignment.is_some();

            let start = match width_bits {
                _ if self.is_union() => 0,
                Some(0) => end.next_multiple_of(natural_align as u128 * 8),
                Some(width) => {
                    let start = end.next_multiple_of(bit_align);

                    // A bit-field follows on from the member before it, unless
                    // it would cross a boundary of its type.
                    if is_loose || start / unit == (start + width - 1) / unit {
                        start
                    } else {
                        start.next_multiple_of(unit.max(bit_align))
                    }
                }
                None => end.next_multiple_of(member_align as u128 * 8),
            };
            end = end.max(start + width_bits.unwrap_or(unit));

            let bits = width.map(|width| BitField {
                start: start as usize,
                width,
                is_packed: is_loose,
            });

            if name.is_some() || width.is_none() {
                alignment = alignment.max(member_align);
                // With a maximum, a packed bit-field still aligns the struct.
                if width.is_some() && max_alignment.is_some() {
                    alignment = alignment.max(natural_align.min(max_align));
                }
                members.push(Member {
                    name,
                    ty,
                    offset: (start / 8) as usize,
                    bits,
                });
            } else {
                unnamed.extend(bits.filter(|bits| bits.width > 0));
            }
        }

        alignment = alignment.max(struct_attributes.alignment);

        let size = end.div_ceil(8).next_multiple_of(alignment as u128);
        if size > MAX_SIZE as u128 {
            return false;
        }
        let size = size as usize;

        let layout = StructLayout {
            members,
            unnamed,
            alignment,
            size,
        };

        if self.layout.set(layout).is_err() {
            unreachable!("struct completed twice");
        }
        self.set_complete(true);
        true
    }

    pub fn members(&self) -> &[Member] {
        self.layout.get().map_or(&[], |layout| &layout.members)
    }

    // The unnamed bit-fields, other than those without a width.
    pub fn unnamed_bit_fields(&self) -> &[BitField] {
        self.layout.get().map_or(&[], |layout| &layout.unnamed)
    }

    // Finds a member by name. The members of an anonymous struct or union can
    // be used as if they belonged to the one it's in.
    pub fn member(&self, name: &str) -> Option<Member> {
        self.members().iter().find_map(|member| {
            if let Some(member_name) = &member.name {
                return (member_name == name).then(|| member.clone());
            }

            let TypeKind::Struct(def) = &member.ty.kind else {
                return None;
            };
            let inner = def.member(name)?;

            Some(Member {
                ty: qualified_type(&inner.ty, member_qualifiers(&member.ty)),
                offset: member.offset + inner.offset,
                bits: inner.bits.map(|bits| BitField {
                    start: member.offset * 8 + bits.start,
                    width: bits.width,
                    is_packed: bits.is_packed
                        || member.offset % alignment_of(&member.ty) != 0,
                }),
                name: inner.name,
            })
        })
    }

    // The names which can be used for its members.
    fn member_names(&self) -> Vec<String> {
        self.members()
            .iter()
            .flat_map(|member| usable_names(&member.name, &member.ty))
            .collect()
    }
}

// The names which a member adds to those of the struct or union it's in.
fn usable_names(name: &Option<String>, ty: &TypeRef) -> Vec<String> {
    match (name, &ty.kind) {
        (Some(name), _) => vec![name.clone()],
        (None, TypeKind::Struct(def)) => def.member_names(),
        _ => vec![],
    }
}

impl PartialEq for StructType {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

// Members can point back to the struct, so only print its name.
impl fmt::Debug for StructType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = if self.is_union() { "union" } else { "struct" };
        write!(f, "{} {}", kind, self.tag.as_deref().unwrap_or("<unnamed>"))
    }
}

fn new_type(
    kind: TypeKind,
    basetype: Option<TypeRef>,
    size: usize,
    alignment: usize,
    flags: u8,
) -> TypeRef {
    Rc::new(Type {
        kind,
        basetype,
        alignment,
        size,
        flags,
        enum_def: None,
    })
}

pub fn undefined_type() -> TypeRef {
    new_type(TypeKind::Undefined, None, 0, 0, 0)
}

fn arithmetic_type(kind: TypeKind, is_signed: bool, size: usize) -> TypeRef {
    let sign = if is_signed { IS_SIGNED } else { 0 };
    new_type(kind, None, size, size, sign | IS_SCALAR | IS_ARITHMETIC)
}

pub fn char_type() -> TypeRef {
    arithmetic_type(TypeKind::Char, abi().is_char_signed, 1)
}

// The type of a string's elements.
pub fn encoded_char_type(encoding: Encoding) -> TypeRef {
    match encoding {
        Encoding::Plain => char_type(),
        Encoding::Utf8 => unsigned_char_type(),
        Encoding::Utf16 => short_type(false),
        Encoding::Utf32 => int_type(false),
        Encoding::Wide => int_type(true),
    }
}

pub fn string_type(encoding: Encoding, bytes: &[u8]) -> TypeRef {
    let len = bytes.len() / encoding.size() + 1;
    array_type(&encoded_char_type(encoding), len)
}

// Whether a string can initialise an array which has elements of a type.
pub fn is_string_element(encoding: Encoding, ty: &TypeRef) -> bool {
    match encoding {
        _ if is_atomic(ty) => false,
        Encoding::Plain | Encoding::Utf8 => is_char_type(ty),
        _ => is_unqualified_match(ty, &encoded_char_type(encoding)),
    }
}

pub fn signed_char_type() -> TypeRef {
    arithmetic_type(TypeKind::SignedChar, true, 1)
}

pub fn unsigned_char_type() -> TypeRef {
    arithmetic_type(TypeKind::UnsignedChar, false, 1)
}

pub fn bool_type() -> TypeRef {
    arithmetic_type(TypeKind::Bool, false, 1)
}

pub fn short_type(is_signed: bool) -> TypeRef {
    arithmetic_type(TypeKind::Short, is_signed, 2)
}

pub fn int_type(is_signed: bool) -> TypeRef {
    arithmetic_type(TypeKind::Int, is_signed, INT_SIZE)
}

// The smallest type an enumerator can have for some values, if there is one. An int
// is used whenever it can be.
pub fn enumerator_type(min: i128, max: i128) -> Option<TypeRef> {
    [
        int_type(true),
        int_type(false),
        long_type(true),
        long_type(false),
    ]
    .into_iter()
    .find(|ty| {
        let bits = size_of(ty) * 8;
        let (low, high) = if is_signed(ty) {
            (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
        } else {
            (0, (1i128 << bits) - 1)
        };
        low <= min && max <= high
    })
}

// The type of an enum, which is unsigned unless any of its values are negative.
pub fn enum_range_type(enumerators: &[(String, i128)]) -> Option<TypeRef> {
    let values = || enumerators.iter().map(|(_, value)| *value);
    let min = values().min().unwrap_or(0);
    let ty = enumerator_type(min, values().max().unwrap_or(0))?;
    Some(if min < 0 {
        ty
    } else {
        unsigned_type(size_of(&ty))
    })
}

pub fn enum_type(def: EnumType) -> TypeRef {
    let ty = enum_range_type(&def.enumerators).unwrap();
    Rc::new(Type {
        enum_def: Some(Rc::new(def)),
        ..Type::clone(&ty)
    })
}

pub fn long_type(is_signed: bool) -> TypeRef {
    arithmetic_type(TypeKind::Long, is_signed, LONG_SIZE)
}

pub fn long_long_type(is_signed: bool) -> TypeRef {
    arithmetic_type(TypeKind::LongLong, is_signed, LONG_SIZE)
}

pub fn intcap_type(is_signed: bool) -> TypeRef {
    arithmetic_type(TypeKind::IntCap, is_signed, abi().pointer_size)
}

pub fn float_type() -> TypeRef {
    arithmetic_type(TypeKind::Float, false, 4)
}

pub fn double_type() -> TypeRef {
    arithmetic_type(TypeKind::Double, false, 8)
}

pub fn long_double_type() -> TypeRef {
    arithmetic_type(TypeKind::LongDouble, false, 16)
}

pub fn complex_type(part_ty: &TypeRef) -> TypeRef {
    let size = size_of(part_ty);
    let basetype = Some(part_ty.clone());
    new_type(TypeKind::Complex, basetype, size * 2, size, IS_ARITHMETIC)
}

// The unsigned integer type which has a size.
pub fn unsigned_type(size: usize) -> TypeRef {
    match size {
        1 => unsigned_char_type(),
        2 => short_type(false),
        4 => int_type(false),
        8 => long_type(false),
        _ => unreachable!(),
    }
}

pub fn is_undefined_type(ty: &TypeRef) -> bool {
    matches!(ty.kind, TypeKind::Undefined)
}

pub fn is_signed(ty: &TypeRef) -> bool {
    ty.flags & IS_SIGNED != 0
}

// This can't be used for a type whose size isn't constant.
pub fn size_of(ty: &TypeRef) -> usize {
    debug_assert!(!has_variable_size(ty));
    match &ty.kind {
        TypeKind::Struct(def) => def.layout.get().map_or(0, |l| l.size),
        _ => ty.size,
    }
}

pub fn alignment_of(ty: &TypeRef) -> usize {
    own_alignment_of(ty).max(ty.alignment)
}

// The alignment of a type whatever name is used for it. This is what decides where
// an argument goes, as a function and its caller could use different names.
pub fn own_alignment_of(ty: &TypeRef) -> usize {
    let alignment = match &ty.kind {
        TypeKind::Struct(def) => def.layout.get().map_or(1, |l| l.alignment),
        TypeKind::Array(_) | TypeKind::VariableArray(_) => {
            own_alignment_of(&as_base_type(ty))
        }
        _ => ty.alignment,
    };

    // An instruction can only use something in one go if it's aligned.
    let size = if is_atomic(ty) { size_of(ty) } else { 0 };
    if size <= 16 && size.is_power_of_two() {
        alignment.max(size)
    } else {
        alignment
    }
}

pub fn void_type() -> TypeRef {
    new_type(TypeKind::Void, None, 1, 1, 0)
}

pub fn pointer_type(basetype: &TypeRef) -> TypeRef {
    let size = abi().pointer_size;
    let basetype = Some(basetype.clone());
    new_type(TypeKind::Pointer, basetype, size, size, IS_SCALAR)
}

pub fn function_type(param_tys: Vec<TypeRef>, return_ty: TypeRef) -> TypeRef {
    let kind = TypeKind::Function {
        param_tys,
        is_variadic: false,
        has_prototype: true,
        return_ty,
    };
    new_type(kind, None, 1, 8, 0)
}

pub fn struct_type(def: &StructRef) -> TypeRef {
    struct_type_aligned(def, 0)
}

// The type which a typedef of a struct stands for, if it asked for an alignment.
// That doesn't change the size.
fn struct_type_aligned(def: &StructRef, alignment: usize) -> TypeRef {
    new_type(TypeKind::Struct(def.clone()), None, 0, alignment, 0)
}

// A complete struct type, which wasn't declared by the program.
pub fn struct_type_with(tag: &str, members: Vec<(String, TypeRef)>) -> TypeRef {
    let def = StructType::new(Some(tag.to_string()), StructKind::Struct);
    def.complete(
        members
            .into_iter()
            .map(|(name, ty)| Field {
                name: Some(name),
                ty,
                width: None,
                attributes: Attributes::default(),
            })
            .collect(),
        Attributes::default(),
        None,
    );
    struct_type(&Rc::new(def))
}

pub fn array_type(basetype: &TypeRef, len: usize) -> TypeRef {
    let size = if has_variable_size(basetype) {
        0
    } else {
        size_of(basetype) * len
    };
    new_type(
        TypeKind::Array(len),
        Some(basetype.clone()),
        size,
        alignment_of(basetype),
        0,
    )
}

pub fn variable_array_type(basetype: &TypeRef, dimension: AstId) -> TypeRef {
    let kind = TypeKind::VariableArray(dimension);
    let alignment = alignment_of(basetype);
    new_type(kind, Some(basetype.clone()), 0, alignment, 0)
}

// Whether the size isn't known until the program runs.
pub fn has_variable_size(ty: &TypeRef) -> bool {
    match &ty.kind {
        TypeKind::VariableArray(_) => true,
        TypeKind::Array(_) => {
            ty.basetype.as_ref().is_some_and(has_variable_size)
        }
        _ => false,
    }
}

// Whether that's so for the type, or for what it's made from.
pub fn is_variable_type(ty: &TypeRef) -> bool {
    match &ty.kind {
        TypeKind::VariableArray(_) => true,
        TypeKind::Array(_) | TypeKind::Pointer => {
            ty.basetype.as_ref().is_some_and(is_variable_type)
        }
        TypeKind::Function { return_ty, .. } => is_variable_type(return_ty),
        _ => false,
    }
}

// What a pointer points to, or the type of an array's elements.
pub fn as_base_type(ty: &TypeRef) -> TypeRef {
    ty.basetype.as_ref().unwrap_or(ty).clone()
}

pub fn qualifiers_of(ty: &TypeRef) -> u8 {
    ty.flags & QUALIFIERS
}

// Those which each member of a struct or union has as well.
fn member_qualifiers(ty: &TypeRef) -> u8 {
    qualifiers_of(ty) & !ATOMIC
}

pub fn qualified_type(ty: &TypeRef, qualifiers: u8) -> TypeRef {
    if qualifiers == 0 {
        return ty.clone();
    }

    let mut ty = Type::clone(ty);

    if let TypeKind::Array(_) | TypeKind::VariableArray(_) = ty.kind {
        ty.basetype = ty.basetype.map(|elem| qualified_type(&elem, qualifiers));
    } else {
        ty.flags |= qualifiers;
    }

    Rc::new(ty)
}

pub fn unqualified_type(ty: &TypeRef) -> TypeRef {
    if qualifiers_of(ty) == 0 {
        return ty.clone();
    }

    let mut ty = Type::clone(ty);
    ty.flags &= !QUALIFIERS;
    Rc::new(ty)
}

pub fn is_atomic(ty: &TypeRef) -> bool {
    ty.flags & ATOMIC != 0
}

pub fn is_volatile(ty: &TypeRef) -> bool {
    ty.flags & VOLATILE != 0
}

// Whether an object, or any part of it, has a qualifier.
pub fn has_qualifier(ty: &TypeRef, qualifier: u8) -> bool {
    ty.flags & qualifier != 0
        || match &ty.kind {
            TypeKind::Array(_) | TypeKind::VariableArray(_) => {
                has_qualifier(&as_base_type(ty), qualifier)
            }
            TypeKind::Struct(def) => def
                .members()
                .iter()
                .any(|member| has_qualifier(&member.ty, qualifier)),
            _ => false,
        }
}

pub fn is_compatible(ty0: &TypeRef, ty1: &TypeRef) -> bool {
    (has_one_value(ty0) && has_one_value(ty1)) || is_unqualified_match(ty0, ty1)
}

// Whether types are the same apart from any qualifiers, including those of what
// they point to.
pub fn is_unqualified_match(ty0: &TypeRef, ty1: &TypeRef) -> bool {
    match (&ty0.kind, &ty1.kind) {
        (TypeKind::Pointer, TypeKind::Pointer) => {
            is_unqualified_match(&as_base_type(ty0), &as_base_type(ty1))
        }
        (TypeKind::VariableArray(len0), TypeKind::VariableArray(len1)) => {
            len0 == len1
                && is_unqualified_match(&as_base_type(ty0), &as_base_type(ty1))
        }
        (TypeKind::Array(len0), TypeKind::Array(len1)) => {
            len0 == len1
                && is_unqualified_match(&as_base_type(ty0), &as_base_type(ty1))
        }
        _ => is_match(&unqualified_type(ty0), &unqualified_type(ty1)),
    }
}

// Whether types could be from declarations of the same thing.
pub fn is_same_type(ty0: &TypeRef, ty1: &TypeRef) -> bool {
    composite_type(ty0, ty1).is_some()
}

// Whether pointers are to the same type, which can be qualified differently.
fn is_pointee_match(ty0: &TypeRef, ty1: &TypeRef) -> bool {
    common_pointee(ty0, ty1).is_some()
}

fn common_pointee(ty0: &TypeRef, ty1: &TypeRef) -> Option<TypeRef> {
    let [ty0, ty1] = [ty0, ty1].map(|ty| kept_type(&as_base_type(ty)));
    composite_type(&ty0, &ty1)
}

// The type without the qualifiers which don't make it a different one.
fn kept_type(ty: &TypeRef) -> TypeRef {
    qualified_type(&unqualified_type(ty), qualifiers_of(ty) & ATOMIC)
}

// Combines what's known from two declarations of the same thing, such as the
// length of an array, which only one of them has to give. There's nothing to
// return if the types aren't compatible.
fn composite_type(ty0: &TypeRef, ty1: &TypeRef) -> Option<TypeRef> {
    if is_match(ty0, ty1) {
        return Some(ty0.clone());
    }

    let ty = match (&ty0.kind, &ty1.kind) {
        (TypeKind::Array(len0), TypeKind::Array(len1))
            if len0 == len1 || *len0 == 0 || *len1 == 0 =>
        {
            let elem = composite_type(&as_base_type(ty0), &as_base_type(ty1))?;
            array_type(&elem, *len0.max(len1))
        }
        // A length which isn't known could be the same as any other.
        (
            TypeKind::Array(_) | TypeKind::VariableArray(_),
            TypeKind::VariableArray(_),
        )
        | (TypeKind::VariableArray(_), TypeKind::Array(_)) => {
            let elem = composite_type(&as_base_type(ty0), &as_base_type(ty1))?;
            match (&ty0.kind, &ty1.kind) {
                (TypeKind::Array(len), _) | (_, TypeKind::Array(len))
                    if *len > 0 =>
                {
                    array_type(&elem, *len)
                }
                (TypeKind::VariableArray(dimension), _)
                | (_, TypeKind::VariableArray(dimension)) => {
                    variable_array_type(&elem, *dimension)
                }
                _ => return None,
            }
        }
        (TypeKind::Pointer, TypeKind::Pointer)
            if qualifiers_of(ty0) == qualifiers_of(ty1) =>
        {
            let base = composite_type(&as_base_type(ty0), &as_base_type(ty1))?;
            qualified_type(&pointer_type(&base), qualifiers_of(ty0))
        }
        (
            TypeKind::Function {
                param_tys: params0,
                is_variadic: variadic0,
                has_prototype: prototype0,
                return_ty: return0,
            },
            TypeKind::Function {
                param_tys: params1,
                is_variadic: variadic1,
                has_prototype: prototype1,
                return_ty: return1,
            },
        ) => {
            let param_tys = if *prototype0 && *prototype1 {
                if params0.len() != params1.len() || variadic0 != variadic1 {
                    return None;
                }
                params0
                    .iter()
                    .zip(params1)
                    .map(|(ty0, ty1)| composite_type(ty0, ty1))
                    .collect::<Option<_>>()?
            } else {
                // Without a prototype, it can only be called with arguments of
                // the types they're promoted to.
                let params = if *prototype0 { params0 } else { params1 };
                let is_promoted = params.iter().all(|ty| {
                    is_unqualified_match(ty, &promoted_param_type(ty))
                });
                if *variadic0 || *variadic1 || !is_promoted {
                    return None;
                }
                params.clone()
            };
            let kind = TypeKind::Function {
                param_tys,
                is_variadic: *variadic0,
                has_prototype: *prototype0 || *prototype1,
                return_ty: composite_type(return0, return1)?,
            };
            Rc::new(Type {
                kind,
                ..Type::clone(ty0)
            })
        }
        _ => return None,
    };

    Some(ty)
}

// The type of a variable or function, using each of its declarations which has
// been given a type.
pub fn declared_type(
    arena: &AstArena,
    symtab: &SymTab,
    sym: SymId,
) -> Option<TypeRef> {
    combined_type(arena, symtab, symtab.decls(sym).iter().copied())
}

fn combined_type(
    arena: &AstArena,
    symtab: &SymTab,
    decls: impl Iterator<Item = SymId>,
) -> Option<TypeRef> {
    decls
        .filter_map(|decl| sym_as_node(symtab, decl))
        .filter(|&node| has_type(arena, node))
        .map(|node| type_of(arena, node))
        .reduce(|ty0, ty1| composite_type(&ty0, &ty1).unwrap_or(ty0))
}

// Whether a typedef can be repeated with another type. The lengths of variable
// arrays in the parameters of a function don't matter, as they're never used.
fn is_same_typedef(ty0: &TypeRef, ty1: &TypeRef) -> bool {
    match (&ty0.kind, &ty1.kind) {
        (TypeKind::VariableArray(_), TypeKind::VariableArray(_))
        | (TypeKind::Pointer, TypeKind::Pointer) => {
            qualifiers_of(ty0) == qualifiers_of(ty1)
                && is_same_typedef(&as_base_type(ty0), &as_base_type(ty1))
        }
        (TypeKind::Array(len0), TypeKind::Array(len1)) => {
            len0 == len1
                && is_same_typedef(&as_base_type(ty0), &as_base_type(ty1))
        }
        (
            TypeKind::Function {
                param_tys: params0,
                is_variadic: variadic0,
                has_prototype: prototype0,
                return_ty: return0,
            },
            TypeKind::Function {
                param_tys: params1,
                is_variadic: variadic1,
                has_prototype: prototype1,
                return_ty: return1,
            },
        ) => {
            variadic0 == variadic1
                && prototype0 == prototype1
                && params0.len() == params1.len()
                && params0
                    .iter()
                    .zip(params1)
                    .all(|(ty0, ty1)| is_same_typedef(ty0, ty1))
                && is_same_typedef(return0, return1)
        }
        _ => is_match(ty0, ty1),
    }
}

pub fn is_match(ty0: &TypeRef, ty1: &TypeRef) -> bool {
    *ty0 == *ty1
}

pub fn is_char_type(ty: &TypeRef) -> bool {
    matches!(
        ty.kind,
        TypeKind::Char | TypeKind::SignedChar | TypeKind::UnsignedChar
    )
}

pub fn is_bool_type(ty: &TypeRef) -> bool {
    matches!(ty.kind, TypeKind::Bool)
}

pub fn is_int_type(ty: &TypeRef) -> bool {
    is_char_type(ty)
        || matches!(
            ty.kind,
            TypeKind::Bool
                | TypeKind::Short
                | TypeKind::Int
                | TypeKind::Long
                | TypeKind::LongLong
                | TypeKind::IntCap
        )
}

pub fn is_intcap_type(ty: &TypeRef) -> bool {
    matches!(ty.kind, TypeKind::IntCap)
}

// Whether this is converted to int before being used in an expression.
pub fn is_smaller_than_int(ty: &TypeRef) -> bool {
    is_int_type(ty) && size_of(ty) < INT_SIZE
}

pub fn is_fp_type(ty: &TypeRef) -> bool {
    is_float_type(ty) || is_double_type(ty) || is_long_double_type(ty)
}

pub fn is_float_type(ty: &TypeRef) -> bool {
    matches!(ty.kind, TypeKind::Float)
}

pub fn is_double_type(ty: &TypeRef) -> bool {
    matches!(ty.kind, TypeKind::Double)
}

pub fn is_long_double_type(ty: &TypeRef) -> bool {
    matches!(ty.kind, TypeKind::LongDouble)
}

pub fn is_complex_type(ty: &TypeRef) -> bool {
    matches!(ty.kind, TypeKind::Complex)
}

// The type of a complex number's parts, or of a real number itself.
pub fn real_type(ty: &TypeRef) -> TypeRef {
    if is_complex_type(ty) {
        as_base_type(ty)
    } else {
        ty.clone()
    }
}

// Whether objects have more than one part, so aren't ever in a register.
pub fn is_in_parts(ty: &TypeRef) -> bool {
    is_struct_type(ty) || is_complex_type(ty)
}

pub fn is_pointer_type(ty: &TypeRef) -> bool {
    matches!(ty.kind, TypeKind::Pointer)
}

pub fn is_void_type(ty: &TypeRef) -> bool {
    matches!(ty.kind, TypeKind::Void)
}

// Whether it can point to anything, which a pointer to atomic void can't.
pub fn is_void_pointer_type(ty: &TypeRef) -> bool {
    let base = as_base_type(ty);
    is_pointer_type(ty) && is_void_type(&base) && !is_atomic(&base)
}

pub fn is_complete_type(ty: &TypeRef) -> bool {
    match &ty.kind {
        TypeKind::Void | TypeKind::Function { .. } | TypeKind::Array(0) => {
            false
        }
        TypeKind::Struct(def) => def.is_complete(),
        _ => true,
    }
}

// Whether something the size of a capability has one in it.
pub fn has_pointer(ty: &TypeRef) -> bool {
    match &ty.kind {
        TypeKind::Pointer | TypeKind::IntCap => true,
        TypeKind::Array(_) | TypeKind::VariableArray(_) => {
            has_pointer(&as_base_type(ty))
        }
        TypeKind::Struct(def) => {
            def.members().iter().any(|member| has_pointer(&member.ty))
        }
        _ => false,
    }
}

pub fn is_struct_type(ty: &TypeRef) -> bool {
    matches!(ty.kind, TypeKind::Struct(_))
}

pub fn is_incomplete_struct_type(ty: &TypeRef) -> bool {
    is_struct_type(ty) && !is_complete_type(ty)
}

pub fn is_array_type(ty: &TypeRef) -> bool {
    matches!(ty.kind, TypeKind::Array(_) | TypeKind::VariableArray(_))
}

pub fn is_function_type(ty: &TypeRef) -> bool {
    matches!(ty.kind, TypeKind::Function { .. })
}

pub fn has_prototype(ty: &TypeRef) -> bool {
    matches!(
        ty.kind,
        TypeKind::Function {
            has_prototype: true,
            ..
        }
    )
}

pub fn is_variadic_type(ty: &TypeRef) -> bool {
    matches!(
        ty.kind,
        TypeKind::Function {
            is_variadic: true,
            ..
        }
    )
}

// The parameters of a function, other than any variadic ones.
pub fn param_types(ty: &TypeRef) -> &[TypeRef] {
    match &ty.kind {
        TypeKind::Function { param_tys, .. } => param_tys,
        _ => unreachable!(),
    }
}

// Whether something of this type can be called.
pub fn is_callable_type(ty: &TypeRef) -> bool {
    is_function_type(ty)
        || (is_pointer_type(ty) && is_function_type(&as_base_type(ty)))
}

// Complex numbers aren't included, as they're used as two values.
pub fn is_scalar_type(ty: &TypeRef) -> bool {
    ty.flags & IS_SCALAR != 0
}

// Whether it's a number or a pointer, as far as the program can tell.
fn has_one_value(ty: &TypeRef) -> bool {
    is_scalar_type(ty) || is_complex_type(ty)
}

// Whether a variable can be kept in a register, if nothing uses its address.
pub fn fits_in_register(ty: &TypeRef) -> bool {
    is_scalar_type(ty) && !is_long_double_type(ty) && !is_volatile(ty)
}

pub fn is_arithmetic_type(ty: &TypeRef) -> bool {
    ty.flags & IS_ARITHMETIC != 0
}

// The order of the types which are at least as big as an int. They can have the
// same size and still not be the same type.
fn int_type_rank(ty: &TypeRef) -> usize {
    match ty.kind {
        TypeKind::IntCap => 3,
        TypeKind::LongLong => 2,
        TypeKind::Long => 1,
        _ => 0,
    }
}

// The type which the argument for a parameter is passed as when the function
// doesn't have a prototype.
pub fn promoted_param_type(ty: &TypeRef) -> TypeRef {
    if is_float_type(ty) {
        double_type()
    } else if is_smaller_than_int(ty) {
        int_type(true)
    } else {
        unqualified_type(ty)
    }
}

// Converts an argument which has no parameter to give it a type.
fn promote_argument(arena: &mut AstArena, id: AstId) -> Result<(), Error> {
    let ty = type_of(arena, id);
    expect_complete_struct(arena, id, &ty)?;
    check(arena, id, !is_void_type(&ty), CannotConvertTypeForAssign)?;

    let ty = if is_float_type(&ty) {
        double_type()
    } else {
        promoted_type(arena, id)
    };
    cast_to(arena, id, &ty);
    Ok(())
}

// Gives a string the type of the array which it initialises.
fn set_string_type(
    arena: &mut AstArena,
    expr: AstId,
    ty: &TypeRef,
) -> Result<(), Error> {
    let error = match (&arena[expr].kind, &ty.kind) {
        (AstKind::ConstString(encoding, bytes), TypeKind::Array(len))
            if is_string_element(*encoding, &as_base_type(ty)) =>
        {
            if bytes.len() / encoding.size() <= *len {
                arena[expr].ty = ty.clone();
                return Ok(());
            }
            StringInitialiserTooLong
        }
        _ => InvalidArrayInitialiser,
    };

    Err(type_error(arena, expr, error))
}

// Whether a pointer can be converted to the type of another without a cast,
// other than for the qualifiers of what they point to.
fn is_convertible_pointer(ty0: &TypeRef, ty1: &TypeRef) -> bool {
    is_pointer_type(ty0)
        && is_pointer_type(ty1)
        && (is_pointee_match(ty0, ty1)
            || is_void_pointer_type(ty0)
            || is_void_pointer_type(ty1))
}

// Warns if a pointer to a function is used as a void pointer, or the other way
// around.
fn warn_if_function(
    arena: &mut AstArena,
    id: AstId,
    ty0: &TypeRef,
    ty1: &TypeRef,
) {
    let is_function = |ty: &TypeRef| is_function_type(&as_base_type(ty));

    if is_function(ty0) != is_function(ty1) {
        let warning = type_error(arena, id, FunctionToVoidPointer);
        arena.warnings.push(warning);
    }
}

// Converts an expression to the type of what it's assigned to.
fn assign_to(
    arena: &mut AstArena,
    symtab: &SymTab,
    id: AstId,
    ty: &TypeRef,
) -> Result<(), Error> {
    let ty = &unqualified_type(ty);
    let from_ty = &unqualified_type(&type_of(arena, id));

    if from_ty == ty {
        return Ok(());
    }

    let is_convertible = (is_arithmetic_type(from_ty)
        && is_arithmetic_type(ty))
        || (is_pointer_type(ty)
            && is_null_pointer_const_expr(arena, symtab, id))
        || (is_pointer_type(from_ty) && is_bool_type(ty));

    if !is_convertible {
        let is_pointer = is_convertible_pointer(from_ty, ty);
        check(arena, id, is_pointer, CannotConvertTypeForAssign)?;
        warn_if_function(arena, id, from_ty, ty);

        let discarded = qualifiers_of(&as_base_type(from_ty))
            & !(qualifiers_of(&as_base_type(ty)) | ATOMIC);
        if discarded != 0 {
            let warning = type_error(arena, id, DiscardedQualifier);
            arena.warnings.push(warning);
        }
    }

    cast_to(arena, id, ty);
    Ok(())
}

fn get_common_pointer_type(
    arena: &mut AstArena,
    symtab: &SymTab,
    e0: AstId,
    e1: AstId,
) -> Result<TypeRef, Error> {
    let ty0 = unqualified_type(&type_of(arena, e0));
    let ty1 = unqualified_type(&type_of(arena, e1));

    if *ty0 == *ty1 {
        Ok(ty0.clone())
    } else if is_pointer_type(&ty1)
        && is_null_pointer_const_expr(arena, symtab, e0)
    {
        Ok(ty1.clone())
    } else if is_pointer_type(&ty0)
        && is_null_pointer_const_expr(arena, symtab, e1)
    {
        Ok(ty0.clone())
    } else if is_convertible_pointer(&ty0, &ty1) {
        warn_if_function(arena, e0, &ty0, &ty1);
        // This points to something with the qualifiers of both.
        let base_ty0 = as_base_type(&ty0);
        let base_ty1 = as_base_type(&ty1);
        let base_ty = common_pointee(&ty0, &ty1).unwrap_or(void_type());
        let mut qualifiers =
            qualifiers_of(&base_ty0) | qualifiers_of(&base_ty1);
        if !is_atomic(&base_ty) {
            qualifiers &= !ATOMIC;
        }

        Ok(pointer_type(&qualified_type(&base_ty, qualifiers)))
    } else {
        Err(type_error(arena, e0, IncompatibleExprTypes))
    }
}

fn type_error(arena: &AstArena, id: AstId, error: TypeCheckingError) -> Error {
    arena.node_error(id, TypeChecking(error))
}

fn check(
    arena: &AstArena,
    id: AstId,
    is_valid: bool,
    error: TypeCheckingError,
) -> Result<(), Error> {
    if is_valid {
        Ok(())
    } else {
        Err(type_error(arena, id, error))
    }
}

fn expect_scalar(
    arena: &AstArena,
    id: AstId,
    ty: &TypeRef,
) -> Result<(), Error> {
    check(arena, id, has_one_value(ty), ExpectedScalarType)
}

fn expect_integer(
    arena: &AstArena,
    id: AstId,
    ty: &TypeRef,
) -> Result<(), Error> {
    check(arena, id, is_int_type(ty), ExpectedIntegerType)
}

fn expect_arithmetic(
    arena: &AstArena,
    id: AstId,
    ty: &TypeRef,
) -> Result<(), Error> {
    check(arena, id, is_arithmetic_type(ty), ExpectedArithmeticType)
}

fn expect_real(arena: &AstArena, id: AstId, ty: &TypeRef) -> Result<(), Error> {
    check(arena, id, !is_complex_type(ty), ExpectedRealType)
}

// Only a pointer to something with a size can be added to.
fn expect_arithmetic_pointer(
    arena: &AstArena,
    id: AstId,
    ty: &TypeRef,
) -> Result<(), Error> {
    let is_valid = !is_pointer_type(ty) || is_complete_type(&as_base_type(ty));
    check(arena, id, is_valid, PointerToIncompleteType)
}

fn expect_complete_struct(
    arena: &AstArena,
    id: AstId,
    ty: &TypeRef,
) -> Result<(), Error> {
    check(arena, id, !is_incomplete_struct_type(ty), IncompleteStruct)
}

fn expect_modifiable(
    arena: &AstArena,
    id: AstId,
    ty: &TypeRef,
) -> Result<(), Error> {
    check(arena, id, !has_qualifier(ty, CONST), CannotModifyConst)
}

// Whether a struct has an array without a length at its end, or a union has one of
// those in it.
fn is_flexible(ty: &TypeRef) -> bool {
    let TypeKind::Struct(def) = &ty.kind else {
        return false;
    };
    if def.is_union() {
        def.members().iter().any(|member| is_flexible(&member.ty))
    } else {
        def.members()
            .last()
            .is_some_and(|last| matches!(last.ty.kind, TypeKind::Array(0)))
    }
}

// There can't be anything after an array without a length, so what has one
// shouldn't be inside something else.
fn warn_if_flexible(arena: &mut AstArena, id: AstId, ty: &TypeRef) {
    if is_flexible(ty) {
        let warning = type_error(arena, id, FlexibleInside);
        arena.warnings.push(warning);
    }
}

// Whether something was declared as an array with nothing between the brackets.
fn has_unknown_length(arena: &AstArena, type_spec: AstId) -> bool {
    matches!(
        arena[type_spec].kind,
        AstKind::Array {
            length: ArrayLength::FromInitialiser(_),
            ..
        }
    )
}

fn is_tentative(symtab: &SymTab, sym: SymId) -> bool {
    symtab[sym].linkage == Some(Linkage::External)
        && symtab[sym].definition == Some(Definition::Tentative)
}

// The width of an expression which has the value of a bit-field.
fn bit_field_width(arena: &AstArena, id: AstId) -> Option<usize> {
    match &arena[id].kind {
        AstKind::Member { expr, name } => {
            let TypeKind::Struct(def) = &arena[*expr].ty.kind else {
                return None;
            };
            let member = def.member(arena.token_str(name))?;
            member.bits.map(|bits| bits.width)
        }
        AstKind::Assign { left: expr, .. }
        | AstKind::CompoundAssign { left: expr, .. }
        | AstKind::Comma { right: expr, .. }
        | AstKind::PreStep { expr, .. }
        | AstKind::PostStep { expr, .. } => bit_field_width(arena, *expr),
        _ => None,
    }
}

fn is_bit_field(arena: &AstArena, id: AstId) -> bool {
    matches!(&arena[id].kind, AstKind::Member { .. })
        && bit_field_width(arena, id).is_some()
}

// The type an expression is converted to before being used in arithmetic.
fn promoted_type(arena: &AstArena, id: AstId) -> TypeRef {
    let ty = unqualified_type(&type_of(arena, id));
    let int_bits = INT_SIZE * 8;

    match bit_field_width(arena, id) {
        Some(width) if width < int_bits => int_type(true),
        Some(width) if width == int_bits => int_type(is_signed(&ty)),
        _ if is_smaller_than_int(&ty) => int_type(true),
        _ => ty,
    }
}

fn get_common_type(arena: &AstArena, id0: AstId, id1: AstId) -> TypeRef {
    let ty0 = &promoted_type(arena, id0);
    let ty1 = &promoted_type(arena, id1);
    let ty = common_real_type(&real_type(ty0), &real_type(ty1));

    if is_complex_type(ty0) || is_complex_type(ty1) {
        complex_type(&ty)
    } else {
        ty
    }
}

fn common_real_type(ty0: &TypeRef, ty1: &TypeRef) -> TypeRef {
    if *ty0 == *ty1 {
        return ty0.clone();
    }

    if is_long_double_type(ty0) || is_long_double_type(ty1) {
        return long_double_type();
    }

    if is_double_type(ty0) || is_double_type(ty1) {
        return double_type();
    }

    if is_float_type(ty0) || is_float_type(ty1) {
        return float_type();
    }

    let rank0 = int_type_rank(ty0);
    let rank1 = int_type_rank(ty1);
    let (high, low) = if rank0 > rank1 {
        (ty0, ty1)
    } else {
        (ty1, ty0)
    };

    if is_signed(high) == is_signed(low) || !is_signed(high) {
        high.clone()
    } else if rank0 == rank1 {
        low.clone()
    } else if is_intcap_type(high) && size_of(low) == LONG_SIZE {
        intcap_type(false)
    } else if size_of(high) > size_of(low) {
        high.clone()
    } else {
        // Neither can hold all of the other's values.
        long_long_type(false)
    }
}

pub fn type_of(arena: &AstArena, id: AstId) -> TypeRef {
    arena[id].ty.clone()
}

pub fn has_type(arena: &AstArena, id: AstId) -> bool {
    !is_undefined_type(&arena[id].ty)
}

// Converts an expression to a type.
fn cast_to(arena: &mut AstArena, id: AstId, ty: &TypeRef) {
    // The value is the same whatever its qualifiers.
    if is_unqualified_match(&type_of(arena, id), ty) {
        return;
    }

    let expr = arena.alloc_clone(id);
    let cast = AstKind::Cast {
        type_spec: None,
        expr,
    };
    let scope = arena[id].scope;
    let cast = arena.alloc(cast, Some(unqualified_type(ty)), scope);
    arena.replace(id, cast);
}

// Swaps an integer with the pointer which it's being added to.
fn put_pointer_first(arena: &mut AstArena, integer: AstId, pointer: AstId) {
    let index = arena.alloc_clone(integer);
    arena.replace(integer, pointer);
    arena.replace(pointer, index);
    cast_to(arena, pointer, &long_type(true));
}

// The type which an expression has once its value is used.
fn converted_type(ty: &TypeRef) -> TypeRef {
    if is_array_type(ty) {
        pointer_type(&as_base_type(ty))
    } else if is_function_type(ty) {
        pointer_type(ty)
    } else {
        unqualified_type(ty)
    }
}

// Uses the address of an array or a function in place of it. This isn't inlined, so
// that deeply nested expressions need less of the stack.
#[inline(never)]
fn replace_with_address(arena: &mut AstArena, id: AstId, ty: &TypeRef) {
    let expr = arena.alloc_clone(id);
    let scope = arena[id].scope;
    let address =
        arena.alloc(AstKind::AddrOf { expr }, Some(ty.clone()), scope);
    arena.replace(id, address);
}

#[derive(Default)]
pub struct TypeAnnotator {
    decls: HashSet<String>,
    current_fn: Option<SymId>,
    // What's been given a type, if this is for a constant expression in a file
    // which is still being parsed. It has to be undone, as it's too early.
    to_undo: Option<Vec<AstId>>,
}

impl TypeAnnotator {
    pub fn while_parsing() -> TypeAnnotator {
        TypeAnnotator {
            to_undo: Some(Vec::new()),
            ..Self::default()
        }
    }

    pub fn undo(self, arena: &mut AstArena) {
        for id in self.to_undo.into_iter().flatten() {
            arena[id].ty = undefined_type();
        }
    }

    fn check_decls(
        &self,
        decls: &[SymId],
        arena: &AstArena,
        symtab: &SymTab,
    ) -> Result<(), Error> {
        let mut prev_ty: Option<TypeRef> = None;

        for &decl in decls {
            if let Some(node) = sym_as_node(symtab, decl) {
                let decl_ty = arena[node].ty.clone();

                if is_tentative(symtab, decl) {
                    expect_complete_struct(arena, node, &decl_ty)?;
                }

                prev_ty = match &prev_ty {
                    Some(ty) => composite_type(ty, &decl_ty),
                    None => Some(decl_ty),
                };

                check(arena, node, prev_ty.is_some(), TypeMismatch)?;
            }
        }

        match prev_ty {
            Some(ty) if has_prototype(&ty) => {
                self.check_definition(decls, &ty, arena, symtab)
            }
            _ => Ok(()),
        }
    }

    // Checks a definition which isn't a prototype against one from elsewhere.
    fn check_definition(
        &self,
        decls: &[SymId],
        prototype: &TypeRef,
        arena: &AstArena,
        symtab: &SymTab,
    ) -> Result<(), Error> {
        let TypeKind::Function { param_tys, .. } = &prototype.kind else {
            return Ok(());
        };

        for &decl in decls {
            if let Some(node) = sym_as_node(symtab, decl)
                && let AstKind::Function {
                    params,
                    has_prototype: false,
                    block: Some(_),
                    ..
                } = &arena[node].kind
            {
                let is_same = params.len() == param_tys.len()
                    && params.iter().zip(param_tys).all(|(&param, ty)| {
                        let param_ty = type_of(arena, param);
                        let promoted = qualified_type(
                            &promoted_param_type(&param_ty),
                            qualifiers_of(&param_ty) & ATOMIC,
                        );
                        is_same_type(&promoted, &kept_type(ty))
                    });

                check(arena, node, is_same, TypeMismatch)?;
            }
        }

        Ok(())
    }

    // Finds the type of a node, and converts its operands to those they need.
    pub fn annotate(
        &mut self,
        arena: &mut AstArena,
        symtab: &SymTab,
        id: AstId,
    ) -> Result<TypeRef, Error> {
        if has_type(arena, id) {
            return Ok(type_of(arena, id));
        }

        let kind = arena[id].kind.clone();
        let ty = self.type_of_node(arena, symtab, id, &kind)?;
        let ty = qualified_type(&ty, arena[id].qualifiers);
        arena[id].ty = ty.clone();

        if let Some(to_undo) = &mut self.to_undo {
            to_undo.push(id);
        }

        Ok(ty)
    }

    fn type_of_node(
        &mut self,
        arena: &mut AstArena,
        symtab: &SymTab,
        id: AstId,
        kind: &AstKind,
    ) -> Result<TypeRef, Error> {
        Ok(match kind {
            AstKind::Function { .. } => {
                return self.function(arena, symtab, id, kind);
            }

            AstKind::Block { body } => {
                for &stmt in body {
                    self.annotate(arena, symtab, stmt)?;
                }
                undefined_type()
            }

            AstKind::Variable {
                type_spec,
                init,
                name,
                sym,
            } => {
                let ty = self.annotate(arena, symtab, *type_spec)?;

                // A declaration which refers to a variable defined elsewhere
                // can have an incomplete type. A tentative definition can too,
                // but the type has to be complete by the end of the file.
                let is_elsewhere = sym.is_some_and(|s| {
                    has_linkage(symtab, s) && symtab[s].definition.is_none()
                });
                let can_be_incomplete = is_elsewhere
                    || sym.is_some_and(|s| is_tentative(symtab, s));
                check(
                    arena,
                    id,
                    !is_void_type(&ty) || is_elsewhere,
                    VoidVariable,
                )?;

                if !can_be_incomplete {
                    expect_complete_struct(arena, id, &ty)?;
                }

                // A static pointer to one is fine.
                let is_shared = sym.is_some_and(|s| {
                    has_linkage(symtab, s)
                        || (has_static_storage_duration(symtab, s)
                            && has_variable_size(&ty))
                });
                let is_valid = !is_shared || !is_variable_type(&ty);
                check(arena, id, is_valid, VariableLengthLinkage)?;

                if init.is_none()
                    && self.to_undo.is_none()
                    && let Some(sym) = *sym
                    && has_unknown_length(arena, *type_spec)
                {
                    let linkage = &symtab[sym].linkage;
                    check(arena, id, linkage.is_some(), ArrayWithoutLength)?;
                    if *linkage == Some(Linkage::Internal) {
                        let warning =
                            type_error(arena, id, StaticWithoutLength);
                        arena.warnings.push(warning);
                    }
                }

                arena[id].ty = ty.clone();
                self.decls.insert(arena.token_str(name).to_string());

                if let Some(init) = init
                    && self.to_undo.is_none()
                {
                    self.annotate(arena, symtab, *init)?;
                }
                ty
            }

            AstKind::CompoundLiteral {
                type_spec, init, ..
            } => {
                let ty = self.annotate(arena, symtab, *type_spec)?;
                check(arena, id, !is_void_type(&ty), VoidVariable)?;
                expect_complete_struct(arena, id, &ty)?;
                self.annotate(arena, symtab, *init)?;
                ty
            }

            AstKind::Typedef {
                type_spec,
                previous,
                ..
            } => {
                let ty = self.annotate(arena, symtab, *type_spec)?;
                if let Some(previous) = previous {
                    let previous_ty =
                        self.annotate(arena, symtab, *previous)?;
                    let is_same = is_same_typedef(&ty, &previous_ty);
                    check(arena, id, is_same, TypeMismatch)?;
                    let is_fixed = !is_variable_type(&ty);
                    check(arena, id, is_fixed, VariableLengthTypedef)?;
                }
                ty
            }

            AstKind::Parameter {
                type_spec, name, ..
            } => {
                let mut ty = self.annotate(arena, symtab, *type_spec)?;
                if is_array_type(&ty) {
                    ty = converted_type(&ty);
                }
                check(arena, id, !is_void_type(&ty), VoidVariable)?;

                self.decls.insert(arena.token_str(name).to_string());
                ty
            }

            AstKind::Return { expr } => {
                let mut ty = undefined_type();
                if let Some(sym) = self.current_fn
                    && let Some(f) = sym_as_node(symtab, sym)
                    && let TypeKind::Function { return_ty, .. } =
                        &arena[f].ty.kind
                {
                    ty = return_ty.clone();
                }

                let is_void = is_void_type(&ty);
                if let Some(expr) = expr {
                    check(arena, id, !is_void, ReturnValueFromVoidFunction)?;
                    self.value(arena, symtab, *expr)?;
                    assign_to(arena, symtab, *expr, &ty)?;
                } else {
                    check(arena, id, is_void, MissingReturnValue)?;
                }
                ty
            }

            AstKind::If {
                cond,
                then,
                otherwise,
            } => {
                self.scalar(arena, symtab, id, *cond)?;
                self.annotate(arena, symtab, *then)?;
                if let Some(otherwise) = otherwise {
                    self.annotate(arena, symtab, *otherwise)?;
                }
                undefined_type()
            }

            AstKind::DoWhile { cond, body } | AstKind::While { cond, body } => {
                self.scalar(arena, symtab, id, *cond)?;
                self.annotate(arena, symtab, *body)?;
                undefined_type()
            }

            AstKind::For {
                init,
                cond,
                post,
                body,
            } => {
                if let Some(init) = init {
                    self.annotate(arena, symtab, *init)?;
                }
                if let Some(cond) = cond {
                    self.scalar(arena, symtab, id, *cond)?;
                }
                if let Some(post) = post {
                    self.annotate(arena, symtab, *post)?;
                }
                self.annotate(arena, symtab, *body)?;
                undefined_type()
            }

            AstKind::ExprStmt { expr } => {
                self.value(arena, symtab, *expr)?;
                undefined_type()
            }

            AstKind::Label { stmt, .. } | AstKind::Default { stmt } => {
                self.annotate(arena, symtab, *stmt)?;
                undefined_type()
            }

            AstKind::Case { expr, stmt, .. } => {
                let ty = self.value(arena, symtab, *expr)?;
                check(arena, id, is_int_type(&ty), NonIntegerSwitchExprType)?;
                self.annotate(arena, symtab, *stmt)?;
                undefined_type()
            }

            AstKind::Switch { cond, body, cases } => {
                let ty = self.value(arena, symtab, *cond)?;
                check(arena, id, is_int_type(&ty), NonIntegerSwitchExprType)?;
                let cond_ty = promoted_type(arena, *cond);
                cast_to(arena, *cond, &cond_ty);

                for &case in cases {
                    let AstKind::Case { expr, .. } = arena[case].kind else {
                        continue;
                    };
                    let ty = self.value(arena, symtab, expr)?;
                    let is_int = is_int_type(&ty);
                    check(arena, case, is_int, NonIntegerSwitchExprType)?;
                    cast_to(arena, expr, &cond_ty);
                }

                self.annotate(arena, symtab, *body)?;
                undefined_type()
            }

            AstKind::Struct {
                def,
                members,
                alignment,
                ..
            } => {
                if let Some(members) = members {
                    // These can define structs of their own.
                    for &member in members {
                        let type_spec = arena.type_spec_of_member(member);
                        self.annotate(arena, symtab, type_spec)?;
                    }
                    def.set_complete(true);
                }
                struct_type_aligned(def, *alignment)
            }

            AstKind::Pointer { base_type_spec } => {
                pointer_type(&self.annotate(arena, symtab, *base_type_spec)?)
            }

            AstKind::Identifier { .. } => {
                if let Some(sym) = resolve(symtab, arena, &id)
                    && let Some(sym_node) = sym_as_node(symtab, sym)
                {
                    let ty = self.annotate(arena, symtab, sym_node)?;
                    if has_linkage(symtab, sym) {
                        let scope = arena[id].scope;
                        self.linked_type(arena, symtab, sym, scope)?
                    } else {
                        ty
                    }
                } else {
                    undefined_type()
                }
            }

            AstKind::LogicAnd { left, right }
            | AstKind::LogicOr { left, right } => {
                let lhs_ty = self.value(arena, symtab, *left)?;
                let rhs_ty = self.value(arena, symtab, *right)?;
                expect_scalar(arena, id, &lhs_ty)?;
                expect_scalar(arena, id, &rhs_ty)?;
                int_type(true)
            }

            AstKind::CompoundAssign { left, right }
            | AstKind::Assign { left, right } => {
                let ty = self.value(arena, symtab, *left)?;
                let rhs_ty = self.value(arena, symtab, *right)?;

                let is_lvalue = is_lvalue(arena, *left);
                check(arena, id, is_lvalue, CannotAssignToNonLvalue)?;
                expect_modifiable(arena, id, &type_of(arena, *left))?;
                if !is_struct_type(&ty) {
                    expect_scalar(arena, id, &ty)?;
                    expect_scalar(arena, id, &rhs_ty)?;
                }

                assign_to(arena, symtab, *right, &ty)?;
                ty
            }

            AstKind::Member { expr, name } => {
                let ty = self.annotate(arena, symtab, *expr)?;
                let TypeKind::Struct(def) = &ty.kind else {
                    return Err(type_error(arena, id, ExpectedStructType));
                };
                expect_complete_struct(arena, id, &ty)?;

                let name = arena.token_str(name);
                let Some(member) = def.member(name) else {
                    let error = NoSuchMember(name.to_string());
                    return Err(type_error(arena, id, error));
                };
                if is_atomic(&ty) {
                    let warning = type_error(arena, id, AtomicMember);
                    arena.warnings.push(warning);
                }
                qualified_type(&member.ty, member_qualifiers(&ty))
            }

            AstKind::Subscript { left, right } => {
                let lhs_ty = self.value(arena, symtab, *left)?;
                let rhs_ty = self.value(arena, symtab, *right)?;
                expect_arithmetic_pointer(arena, id, &lhs_ty)?;
                expect_arithmetic_pointer(arena, id, &rhs_ty)?;

                if is_pointer_type(&lhs_ty) && is_int_type(&rhs_ty) {
                    cast_to(arena, *right, &long_type(true));
                    as_base_type(&lhs_ty)
                } else {
                    let is_swapped =
                        is_int_type(&lhs_ty) && is_pointer_type(&rhs_ty);
                    check(arena, id, is_swapped, InvalidSubscriptOperands)?;
                    put_pointer_first(arena, *left, *right);
                    as_base_type(&rhs_ty)
                }
            }

            AstKind::Binary { op, left, right } => {
                return self.binary(arena, symtab, id, *op, *left, *right);
            }

            AstKind::Ternary {
                left,
                middle,
                right,
            } => {
                self.scalar(arena, symtab, id, *left)?;
                let mhs_ty = self.value(arena, symtab, *middle)?;
                let rhs_ty = self.value(arena, symtab, *right)?;

                // Neither void nor a struct can be converted to anything else.
                if mhs_ty == rhs_ty
                    && (is_void_type(&mhs_ty) || is_struct_type(&mhs_ty))
                {
                    return Ok(mhs_ty);
                }
                expect_scalar(arena, id, &mhs_ty)?;
                expect_scalar(arena, id, &rhs_ty)?;

                let ty = if is_pointer_type(&mhs_ty) || is_pointer_type(&rhs_ty)
                {
                    get_common_pointer_type(arena, symtab, *middle, *right)?
                } else {
                    get_common_type(arena, *middle, *right)
                };
                cast_to(arena, *middle, &ty);
                cast_to(arena, *right, &ty);
                ty
            }

            AstKind::Comma { left, right } => {
                self.value(arena, symtab, *left)?;
                self.value(arena, symtab, *right)?
            }

            AstKind::Not { expr } => {
                self.scalar(arena, symtab, id, *expr)?;
                int_type(true)
            }

            AstKind::Complement { expr }
            | AstKind::Negate { expr }
            | AstKind::Plus { expr } => {
                let ty = self.value(arena, symtab, *expr)?;
                if let AstKind::Complement { .. } = kind {
                    expect_integer(arena, id, &ty)?;
                } else {
                    let is_valid = is_arithmetic_type(&ty);
                    check(arena, id, is_valid, ExpectedScalarType)?;
                }

                let ty = promoted_type(arena, *expr);
                cast_to(arena, *expr, &ty);
                ty
            }

            AstKind::AddrOf { expr } => {
                let ty = self.annotate(arena, symtab, *expr)?;
                // There's no such thing as a void object without qualifiers, but
                // this undoes a dereference.
                let is_void = is_void_type(&ty)
                    && qualifiers_of(&ty) == 0
                    && matches!(arena[*expr].kind, AstKind::Identifier { .. });
                let is_lvalue = is_lvalue(arena, *expr) && !is_void;
                check(arena, id, is_lvalue, DereferencingRvalue)?;
                let is_bit_field = is_bit_field(arena, *expr);
                check(arena, id, !is_bit_field, AddressOfBitField)?;
                pointer_type(&ty)
            }

            AstKind::Deref { expr } => {
                let ty = self.value(arena, symtab, *expr)?;
                check(arena, id, is_pointer_type(&ty), ExpectedPointerType)?;
                as_base_type(&ty)
            }

            AstKind::PreStep { expr, .. } | AstKind::PostStep { expr, .. } => {
                let ty = self.value(arena, symtab, *expr)?;
                let is_valid = is_arithmetic_type(&ty) || is_pointer_type(&ty);
                check(arena, id, is_valid, ExpectedArithmeticType)?;
                expect_real(arena, id, &ty)?;
                expect_arithmetic_pointer(arena, id, &ty)?;
                expect_modifiable(arena, id, &type_of(arena, *expr))?;
                ty
            }

            AstKind::Cast { type_spec, expr } => {
                let from_ty = self.value(arena, symtab, *expr)?;
                let Some(type_spec) = type_spec else {
                    return Ok(undefined_type());
                };
                let ty = self.annotate(arena, symtab, *type_spec)?;

                let is_from_pointer =
                    is_pointer_type(&from_ty) && is_fp_type(&real_type(&ty));
                check(arena, id, !is_from_pointer, CannotCastFpToPointer)?;
                let is_from_fp =
                    is_pointer_type(&ty) && is_fp_type(&real_type(&from_ty));
                check(arena, id, !is_from_fp, CannotCastPointerToFp)?;

                if !is_void_type(&ty) {
                    expect_scalar(arena, id, &ty)?;
                    expect_scalar(arena, id, &from_ty)?;
                    cast_to(arena, *expr, &ty);
                }
                unqualified_type(&ty)
            }

            AstKind::VaOp { op, list, src } => {
                self.va_list(arena, symtab, *list, true)?;
                if let Some(src) = src {
                    self.va_list(arena, symtab, *src, false)?;
                }

                let is_variadic = self
                    .current_fn
                    .and_then(|sym| sym_as_node(symtab, sym))
                    .is_some_and(|f| is_variadic_type(&arena[f].ty));
                let is_valid = *op != VaOp::Start || is_variadic;
                check(arena, id, is_valid, NotVariadic)?;
                void_type()
            }

            AstKind::Complex { real, imaginary } => {
                let ty = unqualified_type(&self.value(arena, symtab, *real)?);
                let other = self.value(arena, symtab, *imaginary)?;
                let is_valid =
                    is_fp_type(&ty) && is_unqualified_match(&ty, &other);
                check(arena, id, is_valid, InvalidComplexParts)?;
                complex_type(&ty)
            }

            AstKind::Alloca { size } => {
                let ty = self.value(arena, symtab, *size)?;
                expect_integer(arena, id, &ty)?;
                cast_to(arena, *size, &long_type(false));
                pointer_type(&void_type())
            }

            AstKind::SwapBytes { size, expr } => {
                let ty = self.value(arena, symtab, *expr)?;
                expect_integer(arena, id, &ty)?;
                let ty = unsigned_type(*size);
                cast_to(arena, *expr, &ty);
                ty
            }

            AstKind::VaArg { list, type_spec } => {
                self.va_list(arena, symtab, *list, true)?;
                let ty = self.annotate(arena, symtab, *type_spec)?;
                let is_valid = is_complete_type(&ty) && !is_array_type(&ty);
                check(arena, id, is_valid, InvalidVaArgType)?;
                unqualified_type(&ty)
            }

            AstKind::StatementExpr { body } => {
                self.statement_expr(arena, symtab, body)?
            }

            AstKind::LeadingZeros { size, expr } => {
                let ty = self.value(arena, symtab, *expr)?;
                expect_integer(arena, id, &ty)?;
                cast_to(arena, *expr, &unsigned_type(*size));
                int_type(true)
            }

            AstKind::Atomic {
                function,
                object,
                args,
            } => self.atomic(arena, symtab, *function, *object, args)?,

            AstKind::Capability {
                function,
                value,
                argument,
            } => {
                let ty = self.capability(arena, symtab, *value)?;

                if let Some(argument) = argument {
                    if *function == CapabilityFn::IsSame {
                        self.capability(arena, symtab, *argument)?;
                    } else {
                        let ty = self.value(arena, symtab, *argument)?;
                        expect_integer(arena, id, &ty)?;
                        cast_to(arena, *argument, &long_type(false));
                    }
                }

                match function {
                    CapabilityFn::GetTag
                    | CapabilityFn::IsSealed
                    | CapabilityFn::IsSame => bool_type(),
                    CapabilityFn::GetType => long_type(true),
                    _ if function.is_change() => unqualified_type(&ty),
                    _ => long_type(false),
                }
            }

            // Folding the operand can change its type, so the size has to be
            // recorded now.
            AstKind::SizeOf { operand, .. } => {
                let ty = self.annotate(arena, symtab, *operand)?;
                let is_bit_field = is_bit_field(arena, *operand);
                check(arena, id, !is_bit_field, SizeOfBitField)?;
                check(arena, id, is_complete_type(&ty), IncompleteType)?;
                arena[id].kind = AstKind::SizeOf {
                    operand: *operand,
                    size: (!has_variable_size(&ty)).then(|| size_of(&ty)),
                };
                long_type(false)
            }

            AstKind::AlignOf { type_spec, .. } => {
                let ty = self.annotate(arena, symtab, *type_spec)?;
                check(arena, id, is_complete_type(&ty), IncompleteType)?;
                arena[id].kind = AstKind::AlignOf {
                    type_spec: *type_spec,
                    alignment: alignment_of(&ty),
                };
                long_type(false)
            }

            AstKind::Call { expr, args } => {
                return self.call(arena, symtab, id, *expr, args);
            }

            AstKind::Array { type_spec, length } => {
                let ty = self.annotate(arena, symtab, *type_spec)?;
                check(arena, id, !is_function_type(&ty), FunctionArray)?;
                let is_complete = is_complete_type(&ty);
                check(arena, id, is_complete, IncompleteArrayElement)?;
                let place = length.expr().unwrap_or(id);
                let is_aligned = has_variable_size(&ty)
                    || size_of(&ty).is_multiple_of(alignment_of(&ty));
                check(arena, place, is_aligned, MisalignedArrayElement)?;
                warn_if_flexible(arena, id, &ty);

                if let ArrayLength::Constant { value: len, .. }
                | ArrayLength::FromInitialiser(len) = *length
                {
                    let size = if has_variable_size(&ty) {
                        Some(0)
                    } else {
                        size_of(&ty).checked_mul(len)
                    };
                    let fits = size.is_some_and(|size| size <= MAX_SIZE);
                    check(arena, place, fits, TypeTooLarge)?;
                    array_type(&ty, len)
                } else {
                    // Parsing only has to know that it isn't constant.
                    if let Some(expr) = length.expr()
                        && self.to_undo.is_none()
                    {
                        let len_ty = self.value(arena, symtab, expr)?;
                        expect_integer(arena, id, &len_ty)?;
                        cast_to(arena, expr, &long_type(false));
                    }
                    variable_array_type(&ty, place)
                }
            }

            AstKind::ConstChar(_) => char_type(),
            AstKind::ConstUnsignedChar(_) => unsigned_char_type(),
            // Only the name of a function is const.
            AstKind::ConstString(..) if is_function_name(arena, id) => {
                arena[id].ty.clone()
            }
            AstKind::ConstString(encoding, bytes) => {
                string_type(*encoding, bytes)
            }
            AstKind::ConstInt(_) => int_type(true),
            AstKind::ConstLong(_) => long_type(true),
            AstKind::ConstUnsignedInt(_) => int_type(false),
            AstKind::ConstUnsignedLong(_) => long_type(false),

            AstKind::Initialiser { type_spec, value } => {
                let ty = self.annotate(arena, symtab, *type_spec)?;
                if let Some(expr) = value {
                    if is_array_type(&ty) {
                        set_string_type(arena, *expr, &ty)?;
                    } else {
                        self.value(arena, symtab, *expr)?;
                        assign_to(arena, symtab, *expr, &ty)?;
                    }
                }
                ty
            }

            AstKind::CompoundInitialiser(initialiser) => {
                let ty = self.annotate(arena, symtab, initialiser.type_spec)?;
                let is_aggregate = is_array_type(&ty) || is_struct_type(&ty);
                check(arena, id, is_aggregate, CompoundInitialiserForScalar)?;

                for value in initialiser.values() {
                    self.annotate(arena, symtab, value)?;
                }
                for elem in &initialiser.initialisers {
                    let elem_ty = self.annotate(arena, symtab, elem.value)?;

                    // Each member is initialised using its own type.
                    if is_array_type(&ty) {
                        let base_ty = as_base_type(&ty);
                        check(
                            arena,
                            id,
                            is_compatible(&base_ty, &elem_ty),
                            IncompatibleElementInArrayInitialiser,
                        )?;
                        cast_to(arena, elem.value, &base_ty);
                    }
                }
                ty
            }

            _ => undefined_type(),
        })
    }

    fn function(
        &mut self,
        arena: &mut AstArena,
        symtab: &SymTab,
        id: AstId,
        kind: &AstKind,
    ) -> Result<TypeRef, Error> {
        let AstKind::Function {
            name,
            sym,
            params,
            is_variadic,
            has_prototype,
            block,
            type_spec,
            ..
        } = kind
        else {
            unreachable!()
        };

        // Only a definition can have names without types.
        let has_types = *has_prototype || params.is_empty() || block.is_some();
        check(arena, id, has_types, MissingParameterTypes)?;

        let mut param_tys = Vec::new();
        for &param in params {
            let ty = self.annotate(arena, symtab, param)?;
            let is_kept = is_atomic(&ty) && !is_void_type(&ty);
            param_tys.push(if is_kept {
                kept_type(&ty)
            } else {
                converted_type(&ty)
            });
        }

        if param_tys.iter().any(is_void_type) {
            let is_only = param_tys.len() == 1 && !is_variadic;
            check(arena, id, is_only, SurplusVoidParam)?;
            param_tys.clear();
        }

        let return_ty = self.annotate(arena, symtab, *type_spec)?;
        let return_ty = if is_void_type(&return_ty) {
            unqualified_type(&return_ty)
        } else {
            kept_type(&return_ty)
        };
        check(arena, id, !is_array_type(&return_ty), CannotReturnArray)?;
        let is_function = is_function_type(&return_ty);
        check(arena, id, !is_function, CannotReturnFunction)?;
        let is_variable = name.is_some() && is_variable_type(&return_ty);
        check(arena, id, !is_variable, VariableLengthReturned)?;

        if block.is_some() {
            expect_complete_struct(arena, id, &return_ty)?;
            for (param, ty) in params.iter().zip(&param_tys) {
                expect_complete_struct(arena, *param, ty)?;
                let type_spec = match arena[*param].kind {
                    AstKind::Parameter { type_spec, .. } => type_spec,
                    _ => *param,
                };
                let is_known = !arena.has_unspecified_length(type_spec);
                check(arena, *param, is_known, UnspecifiedLength)?;
            }
        }

        if !has_prototype {
            param_tys.clear();
        }

        let kind = TypeKind::Function {
            param_tys,
            is_variadic: *is_variadic,
            has_prototype: *has_prototype,
            return_ty,
        };
        let ty = new_type(kind, None, 1, 8, 0);
        arena[id].ty = ty.clone();

        if let Some(name) = name {
            self.decls.insert(arena.token_str(name).to_string());
        }

        if let Some(body) = block
            && self.to_undo.is_none()
        {
            self.current_fn = *sym;
            self.annotate(arena, symtab, *body)?;
            self.current_fn = None;
        }

        Ok(ty)
    }

    fn call(
        &mut self,
        arena: &mut AstArena,
        symtab: &SymTab,
        id: AstId,
        function: AstId,
        args: &[AstId],
    ) -> Result<TypeRef, Error> {
        let mut ty = self.annotate(arena, symtab, function)?;

        // A function can be called by name, or through a pointer.
        if !is_function_type(&ty) {
            ty = as_base_type(&self.value(arena, symtab, function)?);
        }

        let TypeKind::Function {
            param_tys,
            is_variadic,
            has_prototype,
            return_ty,
        } = &ty.kind
        else {
            return Ok(undefined_type());
        };
        expect_complete_struct(arena, id, return_ty)?;

        let can_have_more = *is_variadic || !has_prototype;
        let is_too_many = args.len() > param_tys.len() && !can_have_more;
        check(arena, id, !is_too_many, TooManyArguments)?;
        check(arena, id, args.len() >= param_tys.len(), TooFewArguments)?;

        for (idx, &arg) in args.iter().enumerate() {
            self.value(arena, symtab, arg)?;
            match param_tys.get(idx) {
                Some(ty) => assign_to(arena, symtab, arg, ty)?,
                None => promote_argument(arena, arg)?,
            }
        }
        Ok(unqualified_type(return_ty))
    }

    // The type which something with linkage has so far, as seen from a scope. The
    // declarations before this point have already been annotated, except while
    // parsing.
    fn linked_type(
        &mut self,
        arena: &mut AstArena,
        symtab: &SymTab,
        sym: SymId,
        scope: ScopeId,
    ) -> Result<TypeRef, Error> {
        let decls: Vec<SymId> = symtab.visible_decls(scope, sym).collect();

        if self.to_undo.is_some() {
            for node in decls.iter().filter_map(|&d| sym_as_node(symtab, d)) {
                self.annotate(arena, symtab, node)?;
            }
        }

        Ok(combined_type(arena, symtab, decls.into_iter()).unwrap())
    }

    // The members of a struct, once they've been checked.
    fn fields(
        &mut self,
        arena: &mut AstArena,
        symtab: &SymTab,
        def: &StructRef,
        members: &[MemberDecl],
    ) -> Result<Vec<Field>, Error> {
        let mut fields: Vec<Field> = Vec::new();
        let mut names: Vec<String> = Vec::new();

        for (idx, member) in members.iter().enumerate() {
            let node = member.node;
            let type_spec = arena.type_spec_of_member(node);
            let (name, width) = match &arena[node].kind {
                AstKind::Variable { name, .. } => (Some(*name), None),
                AstKind::BitField { name, width, .. } => (*name, Some(*width)),
                _ => (None, None),
            };

            let name = name.map(|name| arena.token_str(&name).to_string());
            let ty = self.annotate(arena, symtab, type_spec)?;

            // The last member of a struct can be an array without a length, as
            // long as it isn't the only one.
            let is_flexible_array = matches!(ty.kind, TypeKind::Array(0))
                && !def.is_union()
                && !names.is_empty()
                && idx + 1 == members.len();

            let max_width = if is_bool_type(&ty) {
                1
            } else if has_variable_size(&ty) {
                0
            } else {
                size_of(&ty).saturating_mul(8)
            };

            let error = if is_variable_type(&ty) {
                VariableLengthMember
            } else if width.is_some() && is_atomic(&ty) {
                AtomicBitField
            } else if width.is_some() && !is_int_type(&ty) {
                InvalidBitFieldType
            } else if width.is_some_and(|width| width > max_width) {
                BitFieldTooWide
            } else if !is_complete_type(&ty) && !is_flexible_array {
                IncompleteMember(name.unwrap_or_default())
            } else if let Some(name) = usable_names(&name, &ty)
                .into_iter()
                .find(|name| names.contains(name))
            {
                DuplicateMember(name)
            } else {
                names.extend(usable_names(&name, &ty));
                if !def.is_union() {
                    warn_if_flexible(arena, node, &ty);
                }
                fields.push(Field {
                    name,
                    ty,
                    width,
                    attributes: member.attributes,
                });
                continue;
            };

            return Err(type_error(arena, node, error));
        }

        Ok(fields)
    }

    // When a va_list is an array, what's used is a pointer to its element.
    fn va_list(
        &mut self,
        arena: &mut AstArena,
        symtab: &SymTab,
        id: AstId,
        is_modified: bool,
    ) -> Result<(), Error> {
        let mut list_ty = (abi().va_list_type)();
        let is_array = is_array_type(&list_ty);

        let mut ty = if is_array || !is_modified {
            self.value(arena, symtab, id)?
        } else {
            self.annotate(arena, symtab, id)?
        };
        let mut is_valid = is_array || !is_modified || is_lvalue(arena, id);
        if is_array {
            is_valid = is_pointer_type(&ty);
            ty = as_base_type(&ty);
            list_ty = as_base_type(&list_ty);
        }

        is_valid &= is_unqualified_match(&ty, &list_ty)
            && !(is_modified && has_qualifier(&ty, CONST));
        check(arena, id, is_valid, ExpectedVaList)
    }

    fn capability(
        &mut self,
        arena: &mut AstArena,
        symtab: &SymTab,
        id: AstId,
    ) -> Result<TypeRef, Error> {
        let ty = self.value(arena, symtab, id)?;
        let is_valid = is_pointer_type(&ty) || is_intcap_type(&ty);
        check(arena, id, is_valid, ExpectedCapability)?;
        Ok(ty)
    }

    fn statement_expr(
        &mut self,
        arena: &mut AstArena,
        symtab: &SymTab,
        body: &[AstId],
    ) -> Result<TypeRef, Error> {
        // While parsing, only the type of the value is needed.
        if self.to_undo.is_none() {
            for &stmt in body {
                self.annotate(arena, symtab, stmt)?;
            }
        }
        Ok(match arena.value_of_body(body) {
            Some(value) => unqualified_type(&self.value(arena, symtab, value)?),
            None => void_type(),
        })
    }

    fn atomic(
        &mut self,
        arena: &mut AstArena,
        symtab: &SymTab,
        function: AtomicFn,
        object: AtomicObject,
        args: &[AstId],
    ) -> Result<TypeRef, Error> {
        let mut tys = Vec::new();
        for &arg in args {
            tys.push(self.value(arena, symtab, arg)?);
        }
        let (operands, orders) =
            args.split_at(args.len() - function.nr_orders());
        for (&order, ty) in orders.iter().zip(&tys[operands.len()..]) {
            expect_integer(arena, order, ty)?;
        }

        let pointer = match function {
            AtomicFn::ThreadFence | AtomicFn::SignalFence => {
                return Ok(void_type());
            }
            AtomicFn::IsLockFree => {
                expect_integer(arena, args[0], &tys[0])?;
                let is_pointer = is_pointer_type(&tys[1]);
                check(arena, args[1], is_pointer, ExpectedPointerType)?;
                return Ok(bool_type());
            }
            _ => args[0],
        };

        let object_ty = as_base_type(&tys[0]);
        let is_pointer = is_pointer_type(&tys[0]);
        let is_simple = is_int_type(&object_ty) || is_pointer_type(&object_ty);
        let is_plain = object == AtomicObject::Plain;
        if is_plain {
            check(arena, pointer, is_pointer && is_simple, InvalidAtomic)?;
        } else {
            let is_valid = is_pointer
                && is_atomic(&object_ty)
                && is_complete_type(&object_ty);
            check(arena, pointer, is_valid, ExpectedAtomicPointer)?;
        }
        if function != AtomicFn::Load {
            expect_modifiable(arena, pointer, &object_ty)?;
        }

        let ty = unqualified_type(&object_ty);
        match function {
            // Unlike the others, gcc's don't multiply by the size of what a
            // pointer is to.
            AtomicFn::FetchAdd
            | AtomicFn::FetchSub
            | AtomicFn::AddFetch
            | AtomicFn::SubFetch
                if is_plain =>
            {
                let is_valid = is_int_type(&ty) && !is_bool_type(&ty);
                check(arena, pointer, is_valid, ExpectedIntegerType)?;
                assign_to(arena, symtab, args[1], &ty)?;
            }
            AtomicFn::FetchAdd | AtomicFn::FetchSub => {
                check(arena, pointer, is_simple, InvalidAtomic)?;
                expect_arithmetic_pointer(arena, pointer, &ty)?;
                if is_pointer_type(&ty) {
                    expect_integer(arena, args[1], &tys[1])?;
                    cast_to(arena, args[1], &long_type(true));
                } else {
                    assign_to(arena, symtab, args[1], &ty)?;
                }
            }
            AtomicFn::FetchAnd
            | AtomicFn::FetchOr
            | AtomicFn::FetchXor
            | AtomicFn::AndFetch
            | AtomicFn::OrFetch
            | AtomicFn::XorFetch => {
                expect_integer(arena, pointer, &ty)?;
                assign_to(arena, symtab, args[1], &ty)?;
            }
            AtomicFn::CompareExchange => {
                assign_to(arena, symtab, args[1], &pointer_type(&ty))?;
                assign_to(arena, symtab, args[2], &ty)?;
                if is_plain {
                    expect_scalar(arena, args[3], &tys[3])?;
                }
                return Ok(bool_type());
            }
            _ => {
                if let Some(&value) = operands.get(1) {
                    assign_to(arena, symtab, value, &ty)?;
                }
            }
        }

        Ok(match function {
            AtomicFn::Store => void_type(),
            _ => ty,
        })
    }

    fn binary(
        &mut self,
        arena: &mut AstArena,
        symtab: &SymTab,
        id: AstId,
        op: BinaryOp,
        left: AstId,
        right: AstId,
    ) -> Result<TypeRef, Error> {
        let lhs_ty = self.value(arena, symtab, left)?;
        let rhs_ty = self.value(arena, symtab, right)?;
        let are_pointers = (is_pointer_type(&lhs_ty), is_pointer_type(&rhs_ty));

        let expect = match op {
            BinaryOp::Multiply | BinaryOp::Divide => expect_arithmetic,
            BinaryOp::Modulo
            | BinaryOp::And
            | BinaryOp::Or
            | BinaryOp::Xor
            | BinaryOp::LeftShift
            | BinaryOp::RightShift => expect_integer,
            _ => expect_scalar,
        };
        expect(arena, id, &lhs_ty)?;
        expect(arena, id, &rhs_ty)?;
        if op.is_comparison() && !op.is_equality() {
            expect_real(arena, id, &lhs_ty)?;
            expect_real(arena, id, &rhs_ty)?;
        }

        if matches!(op, BinaryOp::LeftShift | BinaryOp::RightShift) {
            let ty = promoted_type(arena, left);
            cast_to(arena, left, &ty);
            let count_ty = promoted_type(arena, right);
            cast_to(arena, right, &count_ty);
            return Ok(ty);
        }

        if matches!(op, BinaryOp::Add | BinaryOp::Subtract) {
            expect_arithmetic_pointer(arena, id, &lhs_ty)?;
            expect_arithmetic_pointer(arena, id, &rhs_ty)?;
        }

        let mut is_null = |expr| {
            op.is_equality() && is_null_pointer_const_expr(arena, symtab, expr)
        };
        let ty = match (op, are_pointers) {
            (_, (false, false)) => get_common_type(arena, left, right),
            (BinaryOp::Add | BinaryOp::Subtract, (true, false))
                if is_int_type(&rhs_ty) =>
            {
                cast_to(arena, right, &long_type(true));
                return Ok(lhs_ty);
            }
            (BinaryOp::Add, (false, true)) if is_int_type(&lhs_ty) => {
                put_pointer_first(arena, left, right);
                return Ok(rhs_ty);
            }
            (BinaryOp::Add, _) => {
                return Err(type_error(arena, id, InvalidAddOperands));
            }
            (BinaryOp::Subtract, (true, true)) => {
                let is_same = is_pointee_match(&lhs_ty, &rhs_ty);
                check(arena, id, is_same, SubtractingDifferingPointers)?;
                return Ok(long_type(true));
            }
            (BinaryOp::Subtract, _) => {
                return Err(type_error(arena, id, InvalidSubtractOperands));
            }
            (_, (true, true)) => {
                let is_valid =
                    op.is_equality() || is_pointee_match(&lhs_ty, &rhs_ty);
                check(arena, id, is_valid, IncompatibleExprTypes)?;
                get_common_pointer_type(arena, symtab, left, right)?
            }
            (_, (true, false)) if is_null(right) => lhs_ty,
            (_, (false, true)) if is_null(left) => rhs_ty,
            _ => {
                return Err(type_error(
                    arena,
                    id,
                    ComparePointerNonZeroInteger,
                ));
            }
        };
        // A real operand stays real when the other is complex.
        for operand in [left, right] {
            if is_complex_type(&type_of(arena, operand)) {
                cast_to(arena, operand, &ty);
            } else {
                cast_to(arena, operand, &real_type(&ty));
            }
        }

        Ok(if op.is_comparison() {
            int_type(true)
        } else {
            ty
        })
    }

    // Finds the type which an expression has once its value is used, and
    // converts it to that.
    pub fn value(
        &mut self,
        arena: &mut AstArena,
        symtab: &SymTab,
        id: AstId,
    ) -> Result<TypeRef, Error> {
        let ty = self.annotate(arena, symtab, id)?;
        expect_complete_struct(arena, id, &ty)?;
        let value_ty = converted_type(&ty);

        if is_array_type(&ty) || is_function_type(&ty) {
            replace_with_address(arena, id, &value_ty);
        }
        Ok(value_ty)
    }

    // The same, for one which has to be a scalar for a node to use it.
    fn scalar(
        &mut self,
        arena: &mut AstArena,
        symtab: &SymTab,
        id: AstId,
        expr: AstId,
    ) -> Result<(), Error> {
        let ty = self.value(arena, symtab, expr)?;
        expect_scalar(arena, id, &ty)
    }

    pub fn verify_decls(&self, stage: &AstStage) -> Result<(), Error> {
        let AstStage { arena, symtab, .. } = stage;

        // The names aren't in any order, so look for the first error in the file.
        let first_error = self
            .decls
            .iter()
            .filter_map(|name| {
                let decls = symtab.linked_decls(name);
                self.check_decls(decls, arena, symtab).err()
            })
            .min_by_key(|error| error.loc.map(|loc| loc.start));

        first_error.map_or(Ok(()), Err)
    }
}

// Gives a struct its layout, once all of its definition has been parsed.
pub fn complete_struct(
    arena: &mut AstArena,
    symtab: &SymTab,
    def: &StructRef,
    members: &[MemberDecl],
    attributes: Attributes,
    max_alignment: Option<u8>,
) -> Result<(), Error> {
    let mut annotator = TypeAnnotator::while_parsing();
    let fields = annotator.fields(arena, symtab, def, members);
    annotator.undo(arena);

    let fits = def.complete(fields?, attributes, max_alignment);
    let last = members.last().map(|member| member.node);
    last.map_or(Ok(()), |node| check(arena, node, fits, TypeTooLarge))
}

impl Pass for TypeAnnotator {
    fn enter(
        &mut self,
        stage: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.annotate(&mut stage.arena, &stage.symtab, id)?;
        Ok(())
    }
}
