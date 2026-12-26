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

use crate::abi::abi;
use crate::ast::*;
use crate::errors::{Error, ErrorClass::TypeChecking, TypeCheckingError};
use crate::expr::{is_lvalue, is_null_pointer_const_expr};
use crate::symtab::*;
use crate::walk::ast::AstVisitor;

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
const QUALIFIERS: u8 = CONST | VOLATILE | RESTRICT;

#[derive(Debug, Clone, PartialEq)]
pub struct Type {
    pub kind: TypeKind,
    pub basetype: Option<TypeRef>,
    pub alignment: usize,
    pub size: usize,
    pub flags: u8,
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
    Float,
    Double,
    LongDouble,
    Array(usize),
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

// A struct or union type is only ever equal to itself, however similar its
// members are to another's. The layout is filled in when the type is completed,
// so types which referred to it while it was incomplete see it too.
pub struct StructType {
    pub tag: Option<String>,
    pub is_union: bool,
    pub member_nodes: OnceCell<Vec<AstId>>,
    // The alignment given to a typedef of it, which doesn't change its size.
    pub name_alignment: Cell<u32>,
    layout: OnceCell<StructLayout>,
    // Whether the definition comes before what's being parsed or type checked.
    is_complete: Cell<bool>,
}

impl StructType {
    pub fn new(tag: Option<String>, is_union: bool) -> Self {
        Self {
            tag,
            is_union,
            member_nodes: OnceCell::new(),
            name_alignment: Cell::default(),
            layout: OnceCell::new(),
            is_complete: Cell::new(false),
        }
    }

    pub fn is_complete(&self) -> bool {
        self.is_complete.get()
    }

    pub fn set_complete(&self, is_complete: bool) {
        self.is_complete.set(is_complete);
    }

    // The members can't be aligned to more than the maximum, if there is one.
    fn complete(
        &self,
        fields: Vec<Field>,
        struct_attributes: Attributes,
        max_alignment: Option<u8>,
    ) {
        let max_align = max_alignment.map_or(usize::MAX, usize::from);
        let mut members = Vec::new();
        let mut unnamed = Vec::new();
        let mut alignment = 1;
        // How many bits have been used so far.
        let mut end = 0;

        for Field {
            name,
            ty,
            width,
            attributes,
        } in fields
        {
            let is_packed = attributes.is_packed || struct_attributes.is_packed;
            let min_align = (attributes.alignment as usize).max(1);
            let natural_align = alignment_of(&ty);
            let member_align = if is_packed {
                min_align
            } else {
                natural_align.max(min_align)
            }
            .min(max_align);
            let unit = size_of(&ty) * 8;
            // A bit-field only starts on a new byte if it was asked to.
            let bit_align =
                ((attributes.alignment as usize).min(max_align) * 8).max(1);
            // With a maximum, they all follow on from each other.
            let is_loose = is_packed || max_alignment.is_some();

            let start = match width {
                _ if self.is_union => 0,
                Some(0) => usize::next_multiple_of(end, natural_align * 8),
                Some(width) => {
                    let start = usize::next_multiple_of(end, bit_align);

                    // A bit-field follows on from the member before it, unless
                    // it would cross a boundary of its type.
                    if is_loose || start / unit == (start + width - 1) / unit {
                        start
                    } else {
                        usize::next_multiple_of(start, unit.max(bit_align))
                    }
                }
                None => usize::next_multiple_of(end, member_align * 8),
            };
            end = end.max(start + width.unwrap_or(unit));

            let bits = width.map(|width| BitField {
                start,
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
                    offset: start / 8,
                    bits,
                });
            } else {
                unnamed.extend(bits.filter(|bits| bits.width > 0));
            }
        }

        alignment = alignment.max(struct_attributes.alignment as usize);

        let size = end.div_ceil(8).next_multiple_of(alignment);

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
                ty: qualified_type(&inner.ty, qualifiers_of(&member.ty)),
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
        let kind = if self.is_union { "union" } else { "struct" };
        write!(f, "{} {}", kind, self.tag.as_deref().unwrap_or("<unnamed>"))
    }
}

pub fn undefined_type() -> TypeRef {
    Rc::new(Type {
        kind: TypeKind::Undefined,
        basetype: None,
        alignment: 0,
        size: 0,
        flags: 0,
    })
}

fn base_char_type(kind: TypeKind, flags: u8) -> TypeRef {
    Rc::new(Type {
        kind,
        basetype: None,
        alignment: abi().char_alignment(),
        size: abi().char_size(),
        flags: flags | IS_SCALAR | IS_ARITHMETIC,
    })
}

pub fn char_type() -> TypeRef {
    base_char_type(TypeKind::Char, IS_SIGNED)
}

pub fn signed_char_type() -> TypeRef {
    base_char_type(TypeKind::SignedChar, IS_SIGNED)
}

pub fn unsigned_char_type() -> TypeRef {
    base_char_type(TypeKind::UnsignedChar, 0)
}

pub fn bool_type() -> TypeRef {
    base_char_type(TypeKind::Bool, 0)
}

pub fn short_type(is_signed: bool) -> TypeRef {
    let flags = if is_signed {
        IS_SIGNED | IS_SCALAR | IS_ARITHMETIC
    } else {
        IS_SCALAR | IS_ARITHMETIC
    };

    Rc::new(Type {
        kind: TypeKind::Short,
        basetype: None,
        alignment: abi().short_alignment(),
        size: abi().short_size(),
        flags,
    })
}

pub fn int_type(is_signed: bool) -> TypeRef {
    let flags = if is_signed {
        IS_SIGNED | IS_SCALAR | IS_ARITHMETIC
    } else {
        IS_SCALAR | IS_ARITHMETIC
    };

    Rc::new(Type {
        kind: TypeKind::Int,
        basetype: None,
        alignment: abi().int_alignment(),
        size: abi().int_size(),
        flags,
    })
}

pub fn long_type(is_signed: bool) -> TypeRef {
    let flags = if is_signed {
        IS_SIGNED | IS_SCALAR | IS_ARITHMETIC
    } else {
        IS_SCALAR | IS_ARITHMETIC
    };

    Rc::new(Type {
        kind: TypeKind::Long,
        basetype: None,
        alignment: abi().long_alignment(),
        size: abi().long_size(),
        flags,
    })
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

pub fn long_long_type(is_signed: bool) -> TypeRef {
    let flags = if is_signed {
        IS_SIGNED | IS_SCALAR | IS_ARITHMETIC
    } else {
        IS_SCALAR | IS_ARITHMETIC
    };

    Rc::new(Type {
        kind: TypeKind::LongLong,
        basetype: None,
        alignment: abi().long_long_alignment(),
        size: abi().long_long_size(),
        flags,
    })
}

pub fn is_undefined_type(ty: &TypeRef) -> bool {
    matches!(ty.kind, TypeKind::Undefined)
}

pub fn is_signed(ty: &TypeRef) -> bool {
    ty.flags & IS_SIGNED != 0
}

pub fn size_of(ty: &TypeRef) -> usize {
    match &ty.kind {
        TypeKind::Struct(def) => def.layout.get().map_or(0, |l| l.size),
        _ => ty.size,
    }
}

pub fn alignment_of(ty: &TypeRef) -> usize {
    match &ty.kind {
        TypeKind::Struct(def) => {
            let alignment = def.layout.get().map_or(1, |l| l.alignment);
            alignment.max(def.name_alignment.get() as usize)
        }
        _ => ty.alignment,
    }
}

pub fn float_type() -> TypeRef {
    let flags = IS_SCALAR | IS_ARITHMETIC;

    Rc::new(Type {
        kind: TypeKind::Float,
        basetype: None,
        alignment: abi().float_alignment(),
        size: abi().float_size(),
        flags,
    })
}

pub fn double_type() -> TypeRef {
    let flags = IS_SCALAR | IS_ARITHMETIC;

    Rc::new(Type {
        kind: TypeKind::Double,
        basetype: None,
        alignment: abi().double_alignment(),
        size: abi().double_size(),
        flags,
    })
}

pub fn long_double_type() -> TypeRef {
    let flags = IS_SCALAR | IS_ARITHMETIC;

    Rc::new(Type {
        kind: TypeKind::LongDouble,
        basetype: None,
        alignment: abi().long_double_alignment(),
        size: abi().long_double_size(),
        flags,
    })
}

pub fn void_type() -> TypeRef {
    Rc::new(Type {
        kind: TypeKind::Void,
        basetype: None,
        alignment: abi().void_alignment(),
        size: abi().void_size(),
        flags: 0,
    })
}

pub fn pointer_type(basetype: &TypeRef) -> TypeRef {
    Rc::new(Type {
        kind: TypeKind::Pointer,
        basetype: Some(basetype.clone()),
        alignment: abi().pointer_alignment(),
        size: abi().pointer_size(),
        flags: IS_SCALAR,
    })
}

pub fn struct_type(def: &StructRef) -> TypeRef {
    Rc::new(Type {
        kind: TypeKind::Struct(def.clone()),
        basetype: None,
        alignment: 0,
        size: 0,
        flags: 0,
    })
}

// A complete struct type, which wasn't declared by the program.
pub fn struct_type_with(tag: &str, members: Vec<(String, TypeRef)>) -> TypeRef {
    let def = StructType::new(Some(tag.to_string()), false);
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
    Rc::new(Type {
        kind: TypeKind::Array(len),
        basetype: Some(basetype.clone()),
        alignment: alignment_of(basetype),
        size: size_of(basetype) * len,
        flags: 0,
    })
}

pub fn base_type(ty: &TypeRef) -> Option<TypeRef> {
    ty.basetype.clone()
}

pub fn as_base_type(ty: &TypeRef) -> TypeRef {
    if let Some(base_ty) = ty.basetype.clone() {
        base_ty
    } else {
        ty.clone()
    }
}

pub fn qualifiers_of(ty: &TypeRef) -> u8 {
    ty.flags & QUALIFIERS
}

pub fn qualified_type(ty: &TypeRef, qualifiers: u8) -> TypeRef {
    if qualifiers == 0 {
        return ty.clone();
    }

    let mut ty = Type::clone(ty);

    if let TypeKind::Array(_) = ty.kind {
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

pub fn is_volatile(ty: &TypeRef) -> bool {
    ty.flags & VOLATILE != 0
}

// Whether an object, or any part of it, has a qualifier.
pub fn has_qualifier(ty: &TypeRef, qualifier: u8) -> bool {
    ty.flags & qualifier != 0
        || match &ty.kind {
            TypeKind::Array(_) => has_qualifier(&as_base_type(ty), qualifier),
            TypeKind::Struct(def) => def
                .members()
                .iter()
                .any(|member| has_qualifier(&member.ty, qualifier)),
            _ => false,
        }
}

pub fn is_compatible(ty0: &TypeRef, ty1: &TypeRef) -> bool {
    (is_scalar_type(ty0) && is_scalar_type(ty1))
        || is_unqualified_match(ty0, ty1)
}

// Whether types are the same apart from any qualifiers, including those of what
// they point to.
pub fn is_unqualified_match(ty0: &TypeRef, ty1: &TypeRef) -> bool {
    match (&ty0.kind, &ty1.kind) {
        (TypeKind::Pointer, TypeKind::Pointer) => {
            is_unqualified_match(&as_base_type(ty0), &as_base_type(ty1))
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
    composite_type(
        &unqualified_type(&as_base_type(ty0)),
        &unqualified_type(&as_base_type(ty1)),
    )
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
                has_prototype: true,
                return_ty: return0,
            },
            TypeKind::Function {
                param_tys: params1,
                is_variadic: variadic1,
                has_prototype: true,
                return_ty: return1,
            },
        ) if params0.len() == params1.len() && variadic0 == variadic1 => {
            let param_tys = params0
                .iter()
                .zip(params1)
                .map(|(ty0, ty1)| composite_type(ty0, ty1))
                .collect::<Option<_>>()?;
            let return_ty = composite_type(return0, return1)?;
            Rc::new(Type {
                kind: TypeKind::Function {
                    param_tys,
                    is_variadic: *variadic0,
                    has_prototype: true,
                    return_ty,
                },
                ..Type::clone(ty0)
            })
        }
        // At least one of these doesn't have a prototype. It can only be called
        // with arguments of the types they're promoted to.
        (
            TypeKind::Function {
                has_prototype: prototype0,
                return_ty: return0,
                ..
            },
            TypeKind::Function {
                has_prototype: prototype1,
                return_ty: return1,
                ..
            },
        ) if !prototype0 || !prototype1 => {
            let mut ty = Type::clone(if *prototype0 { ty0 } else { ty1 });
            let TypeKind::Function {
                param_tys,
                is_variadic,
                return_ty,
                ..
            } = &mut ty.kind
            else {
                unreachable!()
            };

            let is_promoted = param_tys
                .iter()
                .all(|ty| is_unqualified_match(ty, &promoted_param_type(ty)));
            if *is_variadic || !is_promoted {
                return None;
            }
            *return_ty = composite_type(return0, return1)?;
            Rc::new(ty)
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
    symtab
        .decls(&symtab[sym].name)?
        .iter()
        .filter_map(|&decl| sym_as_node(symtab, decl))
        .filter(|&node| has_type(arena, node))
        .map(|node| type_of(arena, node))
        .reduce(|ty0, ty1| composite_type(&ty0, &ty1).unwrap_or(ty0))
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
        )
}

// Whether this is converted to int before being used in an expression.
pub fn is_smaller_than_int(ty: &TypeRef) -> bool {
    is_int_type(ty) && size_of(ty) < abi().int_size()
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

#[allow(unused)]
pub fn is_pointer_type(ty: &TypeRef) -> bool {
    matches!(ty.kind, TypeKind::Pointer)
}

pub fn is_void_type(ty: &TypeRef) -> bool {
    matches!(ty.kind, TypeKind::Void)
}

pub fn is_void_pointer_type(ty: &TypeRef) -> bool {
    is_pointer_type(ty) && is_void_type(&as_base_type(ty))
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

pub fn is_struct_type(ty: &TypeRef) -> bool {
    matches!(ty.kind, TypeKind::Struct(_))
}

pub fn is_incomplete_struct_type(ty: &TypeRef) -> bool {
    is_struct_type(ty) && !is_complete_type(ty)
}

pub fn is_array_type(ty: &TypeRef) -> bool {
    matches!(ty.kind, TypeKind::Array(_))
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

// Whether something of this type can be called.
pub fn is_callable_type(ty: &TypeRef) -> bool {
    is_function_type(ty)
        || (is_pointer_type(ty) && is_function_type(&as_base_type(ty)))
}

pub fn is_scalar_type(ty: &TypeRef) -> bool {
    ty.flags & IS_SCALAR != 0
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
fn promote_argument(arena: &mut AstArena, id: AstId) -> Result<AstId, Error> {
    let ty = type_of(arena, id);
    expect_complete_struct(arena, id, &ty)?;

    if is_void_type(&ty) {
        Err(arena.node_error(
            id,
            TypeChecking(TypeCheckingError::CannotConvertTypeForAssign),
        ))
    } else if is_float_type(&ty) {
        Ok(cast_to(arena, id, &double_type()))
    } else {
        let ty = promoted_type(arena, id);
        Ok(cast_to(arena, id, &ty))
    }
}

fn convert_by_assignment(
    arena: &mut AstArena,
    id: AstId,
    ty: &TypeRef,
) -> Result<AstId, Error> {
    let ty = &unqualified_type(ty);
    let from_ty = &unqualified_type(&type_of(arena, id));

    if from_ty == ty {
        Ok(id)
    } else if (is_arithmetic_type(from_ty) && is_arithmetic_type(ty))
        || (is_null_pointer_const_expr(arena, id) && is_pointer_type(ty))
        || (is_pointer_type(from_ty) && is_bool_type(ty))
    {
        Ok(cast_to(arena, id, ty))
    } else if is_pointer_type(from_ty)
        && is_pointer_type(ty)
        && (is_pointee_match(from_ty, ty)
            || is_void_pointer_type(from_ty)
            || is_void_pointer_type(ty))
    {
        let from_qualifiers = qualifiers_of(&as_base_type(from_ty));
        let qualifiers = qualifiers_of(&as_base_type(ty));

        if from_qualifiers & !qualifiers != 0 {
            return Err(arena.node_error(
                id,
                TypeChecking(TypeCheckingError::DiscardedQualifier),
            ));
        }

        Ok(cast_to(arena, id, ty))
    } else {
        Err(arena.node_error(
            id,
            TypeChecking(TypeCheckingError::CannotConvertTypeForAssign),
        ))
    }
}

fn get_common_pointer_type(
    arena: &AstArena,
    e0: AstId,
    e1: AstId,
) -> Result<TypeRef, Error> {
    let ty0 = unqualified_type(&type_of(arena, e0));
    let ty1 = unqualified_type(&type_of(arena, e1));

    if *ty0 == *ty1 {
        Ok(ty0.clone())
    } else if is_pointer_type(&ty1) && is_null_pointer_const_expr(arena, e0) {
        Ok(ty1.clone())
    } else if is_pointer_type(&ty0) && is_null_pointer_const_expr(arena, e1) {
        Ok(ty0.clone())
    } else if is_pointer_type(&ty0)
        && is_pointer_type(&ty1)
        && (is_pointee_match(&ty0, &ty1)
            || is_void_pointer_type(&ty0)
            || is_void_pointer_type(&ty1))
    {
        // This points to something with the qualifiers of both.
        let base_ty0 = as_base_type(&ty0);
        let base_ty1 = as_base_type(&ty1);
        let base_ty = if is_void_type(&base_ty1) {
            base_ty1.clone()
        } else {
            common_pointee(&ty0, &ty1).unwrap_or(base_ty0.clone())
        };
        let qualifiers = qualifiers_of(&base_ty0) | qualifiers_of(&base_ty1);

        Ok(pointer_type(&qualified_type(&base_ty, qualifiers)))
    } else {
        Err(arena.node_error(
            e0,
            TypeChecking(TypeCheckingError::IncompatibleExprTypes),
        ))
    }
}

fn expect_arithmetic_pointer(
    arena: &AstArena,
    id: AstId,
    ty: &TypeRef,
) -> Result<(), Error> {
    if is_pointer_type(ty) && !is_complete_type(&as_base_type(ty)) {
        Err(arena.node_error(
            id,
            TypeChecking(TypeCheckingError::PointerToIncompleteType),
        ))
    } else {
        Ok(())
    }
}

fn is_tentative(symtab: &SymTab, sym: SymId) -> bool {
    symtab[sym].linkage == Some(Linkage::External)
        && symtab[sym].definition == Some(Definition::Tentative)
}

fn expect_complete_struct(
    arena: &AstArena,
    id: AstId,
    ty: &TypeRef,
) -> Result<(), Error> {
    if is_incomplete_struct_type(ty) {
        Err(arena
            .node_error(id, TypeChecking(TypeCheckingError::IncompleteStruct)))
    } else {
        Ok(())
    }
}

fn expect_modifiable(
    arena: &AstArena,
    id: AstId,
    ty: &TypeRef,
) -> Result<(), Error> {
    if has_qualifier(ty, CONST) {
        Err(arena
            .node_error(id, TypeChecking(TypeCheckingError::CannotModifyConst)))
    } else {
        Ok(())
    }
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
        | AstKind::PreIncr { expr }
        | AstKind::PreDecr { expr }
        | AstKind::PostIncr { expr }
        | AstKind::PostDecr { expr } => bit_field_width(arena, *expr),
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
    let int_bits = abi().int_size() * 8;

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

fn cast_to(arena: &mut AstArena, expr: AstId, ty: &TypeRef) -> AstId {
    // The value is the same whatever its qualifiers.
    if is_unqualified_match(&type_of(arena, expr), ty) {
        return expr;
    }

    let ty = unqualified_type(ty);

    let scope = scope_of(arena, expr);

    let subexpr_id = arena.alloc_clone(expr);
    arena.alloc(
        AstKind::Cast {
            type_spec: None,
            expr: subexpr_id,
        },
        Some(ty),
        scope,
    )
}

pub struct TypeAnnotator {
    decls: HashSet<String>,
    current_fn: Option<SymId>,
    // Whether this is for a constant expression in a file which is still being
    // parsed. Everything it does then has to be undone, as it's too early.
    is_parsing: bool,
    annotated: Vec<AstId>,
}

impl TypeAnnotator {
    pub fn new() -> TypeAnnotator {
        TypeAnnotator {
            decls: HashSet::new(),
            current_fn: None,
            is_parsing: false,
            annotated: Vec::new(),
        }
    }

    pub fn while_parsing() -> TypeAnnotator {
        TypeAnnotator {
            is_parsing: true,
            ..Self::new()
        }
    }

    // The type which an expression has once its value is used.
    pub fn value_type(
        &mut self,
        arena: &mut AstArena,
        symtab: &SymTab,
        id: AstId,
    ) -> Result<TypeRef, Error> {
        let (_, ty) = self.annotate_and_convert(arena, symtab, id)?;
        Ok(unqualified_type(&ty))
    }

    pub fn undo(self, arena: &mut AstArena) {
        for id in self.annotated {
            arena[id].ty = undefined_type();
        }
    }

    fn check_decls(
        &self,
        decls: &Vec<SymId>,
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

                if prev_ty.is_none() {
                    return Err(arena.node_error(
                        node,
                        TypeChecking(TypeCheckingError::TypeMismatch),
                    ));
                }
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
                        is_same_type(
                            &promoted_param_type(&param_ty),
                            &unqualified_type(ty),
                        )
                    });

                if !is_same {
                    return Err(arena.node_error(
                        node,
                        TypeChecking(TypeCheckingError::TypeMismatch),
                    ));
                }
            }
        }

        Ok(())
    }

    pub fn annotate(
        &mut self,
        arena: &mut AstArena,
        symtab: &SymTab,
        id: AstId,
    ) -> Result<(AstId, TypeRef), Error> {
        if has_type(arena, id) {
            return Ok((id, type_of(arena, id)));
        }

        let mut node_ty = type_of(arena, id);
        let kind = arena[id].kind.clone();

        match &kind {
            AstKind::Function {
                name,
                sym,
                params,
                is_variadic,
                has_prototype,
                block,
                type_spec: rty_spec,
                ..
            } => {
                let mut param_tys: Vec<TypeRef> = vec![];

                // Only a definition can have names without types.
                if !has_prototype && !params.is_empty() && block.is_none() {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::MissingParameterTypes),
                    ));
                }

                for &param in params {
                    let (_, par_ty) = self.annotate(arena, symtab, param)?;
                    param_tys.push(self.type_convert(&par_ty)?);
                }

                let has_void =
                    param_tys.iter().any(|p| matches!(p.kind, TypeKind::Void));

                if has_void && (param_tys.len() > 1 || *is_variadic) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::SurplusVoidParam),
                    ));
                } else if has_void {
                    param_tys.clear()
                }

                let (_, return_ty) = self.annotate(arena, symtab, *rty_spec)?;
                let return_ty = unqualified_type(&return_ty);

                if is_array_type(&return_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::CannotReturnArray),
                    ));
                }

                if let TypeKind::Function { .. } = &return_ty.kind {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::CannotReturnFunction),
                    ));
                }

                if block.is_some() {
                    expect_complete_struct(arena, id, &return_ty)?;
                    for (param, ty) in params.iter().zip(&param_tys) {
                        expect_complete_struct(arena, *param, ty)?;
                    }
                }

                if !has_prototype {
                    param_tys.clear();
                }

                let ty = Rc::new(Type {
                    kind: TypeKind::Function {
                        param_tys,
                        is_variadic: *is_variadic,
                        has_prototype: *has_prototype,
                        return_ty: return_ty.clone(),
                    },
                    basetype: None,
                    alignment: abi().function_alignment(),
                    size: abi().function_size(),
                    flags: 0,
                });

                arena[id].ty = ty.clone();
                node_ty = ty;

                if let Some(name) = name {
                    self.decls.insert(arena.token_str(name).to_string());
                }

                if let Some(body) = block
                    && !self.is_parsing
                {
                    self.current_fn = *sym;
                    self.annotate(arena, symtab, *body)?;

                    self.current_fn = None;
                }
            }

            AstKind::Block { body } => {
                for &stmt in body {
                    self.annotate(arena, symtab, stmt)?;
                }
            }

            AstKind::Variable {
                type_spec,
                init,
                name,
                sym,
            } => {
                let (_, ty) = self.annotate(arena, symtab, *type_spec)?;

                if is_void_type(&ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::VoidVariable),
                    ));
                }

                // A declaration which refers to a variable defined elsewhere
                // can have an incomplete type. A tentative definition can too,
                // but the type has to be complete by the end of the file.
                let can_be_incomplete = sym.is_some_and(|s| {
                    (has_linkage(symtab, s) && symtab[s].definition.is_none())
                        || is_tentative(symtab, s)
                });

                if !can_be_incomplete {
                    expect_complete_struct(arena, id, &ty)?;
                }

                arena[id].ty = ty.clone();
                node_ty = ty;

                self.decls.insert(arena.token_str(name).to_string());

                if let Some(init) = init
                    && !self.is_parsing
                {
                    let (_new_init, _init_ty) =
                        self.annotate(arena, symtab, *init)?;
                }
            }

            AstKind::CompoundLiteral {
                type_spec, init, ..
            } => {
                let (_, ty) = self.annotate(arena, symtab, *type_spec)?;

                if is_void_type(&ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::VoidVariable),
                    ));
                }
                expect_complete_struct(arena, id, &ty)?;

                self.annotate(arena, symtab, *init)?;
                node_ty = ty;
            }

            AstKind::Typedef {
                type_spec,
                previous,
                ..
            } => {
                let (_, ty) = self.annotate(arena, symtab, *type_spec)?;

                if let Some(previous) = previous {
                    let (_, previous_ty) =
                        self.annotate(arena, symtab, *previous)?;

                    if !is_match(&ty, &previous_ty) {
                        return Err(arena.node_error(
                            id,
                            TypeChecking(TypeCheckingError::TypeMismatch),
                        ));
                    }
                }

                node_ty = ty;
            }

            AstKind::Parameter {
                type_spec, name, ..
            } => {
                let (_, mut ty) = self.annotate(arena, symtab, *type_spec)?;

                if is_array_type(&ty) {
                    ty = self.type_convert(&ty)?;
                }

                if is_void_type(&ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::VoidVariable),
                    ));
                }

                self.decls.insert(arena.token_str(name).to_string());

                node_ty = ty;
            }

            AstKind::Return { expr } => {
                let mut ty = undefined_type();

                if let Some(sym) = self.current_fn
                    && let Some(f) = sym_as_node(symtab, sym)
                    && let TypeKind::Function { return_ty, .. } =
                        &type_of(arena, f).kind
                {
                    ty = return_ty.clone();
                }

                match expr {
                    Some(_) if is_void_type(&ty) => {
                        return Err(arena.node_error(
                            id,
                            TypeChecking(
                                TypeCheckingError::ReturnValueFromVoidFunction,
                            ),
                        ));
                    }
                    Some(expr) => {
                        let (e, _) =
                            self.annotate_and_convert(arena, symtab, *expr)?;
                        let new_expr = convert_by_assignment(arena, e, &ty)?;
                        arena[*expr] = arena[new_expr].clone();
                    }
                    None if !is_void_type(&ty) => {
                        return Err(arena.node_error(
                            id,
                            TypeChecking(TypeCheckingError::MissingReturnValue),
                        ));
                    }
                    None => {}
                }

                node_ty = ty;
            }

            AstKind::If {
                cond,
                then,
                otherwise,
            } => {
                let (new_cond, cond_ty) =
                    self.annotate_and_convert(arena, symtab, *cond)?;

                if !is_scalar_type(&cond_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedScalarType),
                    ));
                }

                arena[*cond] = arena[new_cond].clone();

                let (new_then, _) = self.annotate(arena, symtab, *then)?;
                arena[*then] = arena[new_then].clone();

                if let Some(otherwise) = otherwise {
                    let (new_otherwise, _) =
                        self.annotate(arena, symtab, *otherwise)?;
                    arena[*otherwise] = arena[new_otherwise].clone();
                }
            }

            AstKind::DoWhile { cond, body } => {
                let (new_cond, cond_ty) =
                    self.annotate_and_convert(arena, symtab, *cond)?;

                if !is_scalar_type(&cond_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedScalarType),
                    ));
                }

                arena[*cond] = arena[new_cond].clone();

                self.annotate(arena, symtab, *body)?;
            }

            AstKind::While { cond, body } => {
                let (new_cond, cond_ty) =
                    self.annotate_and_convert(arena, symtab, *cond)?;

                if !is_scalar_type(&cond_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedScalarType),
                    ));
                }

                arena[*cond] = arena[new_cond].clone();

                self.annotate(arena, symtab, *body)?;
            }

            AstKind::For {
                init,
                cond,
                post,
                body,
            } => {
                if let Some(init) = init {
                    let (new_init, _) = self.annotate(arena, symtab, *init)?;
                    arena[*init] = arena[new_init].clone();
                }

                if let Some(c) = cond {
                    let (new_cond, cond_ty) =
                        self.annotate_and_convert(arena, symtab, *c)?;

                    if !is_scalar_type(&cond_ty) {
                        return Err(arena.node_error(
                            id,
                            TypeChecking(TypeCheckingError::ExpectedScalarType),
                        ));
                    }

                    arena[*c] = arena[new_cond].clone();
                }

                if let Some(post) = post {
                    self.annotate(arena, symtab, *post)?;
                }

                self.annotate(arena, symtab, *body)?;
            }

            AstKind::ExprStmt { expr } => {
                let _ = self.annotate_and_convert(arena, symtab, *expr)?;
            }
            AstKind::GoTo { .. } => {}

            AstKind::Label { stmt, .. } => {
                self.annotate(arena, symtab, *stmt)?;
            }

            AstKind::Case { expr, stmt, .. } => {
                let (new_expr, expr_ty) =
                    self.annotate_and_convert(arena, symtab, *expr)?;

                if !is_int_type(&expr_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(
                            TypeCheckingError::NonIntegerSwitchExprType,
                        ),
                    ));
                }

                arena[*expr] = arena[new_expr].clone();

                self.annotate(arena, symtab, *stmt)?;
            }

            AstKind::Default { stmt } => {
                self.annotate(arena, symtab, *stmt)?;
            }

            AstKind::Switch { cond, body, cases } => {
                let (new_cond, cond_ty) =
                    self.annotate_and_convert(arena, symtab, *cond)?;

                if !is_int_type(&cond_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(
                            TypeCheckingError::NonIntegerSwitchExprType,
                        ),
                    ));
                }

                let cond_ty = promoted_type(arena, new_cond);
                let new_cond = cast_to(arena, new_cond, &cond_ty);
                arena[*cond] = arena[new_cond].clone();

                for &case_id in cases {
                    let case_kind = arena[case_id].kind.clone();
                    if let AstKind::Case { expr, .. } = &case_kind {
                        let (e, expr_ty) =
                            self.annotate_and_convert(arena, symtab, *expr)?;

                        if !is_int_type(&expr_ty) {
                            return Err(arena.node_error(
                                case_id,
                                TypeChecking(
                                    TypeCheckingError::NonIntegerSwitchExprType,
                                ),
                            ));
                        }

                        let e = cast_to(arena, e, &cond_ty);
                        arena[*expr] = arena[e].clone();
                    }
                }

                self.annotate(arena, symtab, *body)?;
            }

            AstKind::Void => {
                node_ty = void_type();
            }

            AstKind::Char => {
                node_ty = char_type();
            }

            AstKind::Int => {
                node_ty = int_type(true);
            }

            AstKind::Struct {
                def,
                is_union,
                members,
                ..
            } => {
                if def.is_union != *is_union {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::TagKindMismatch),
                    ));
                }

                if let Some(members) = members {
                    // These can define structs of their own.
                    for &member in members {
                        let type_spec = arena.type_spec_of_member(member);
                        self.annotate(arena, symtab, type_spec)?;
                    }
                    def.set_complete(true);
                }

                node_ty = struct_type(def);
            }

            AstKind::Pointer { base_type_spec } => {
                let (new_base_type_spec, base_ty) =
                    self.annotate(arena, symtab, *base_type_spec)?;
                arena[*base_type_spec] = arena[new_base_type_spec].clone();
                node_ty = pointer_type(&base_ty);
            }

            AstKind::Identifier { .. } => {
                if let Some(sym) = resolve(symtab, arena, &id)
                    && let Some(sym_node) = sym_as_node(symtab, sym)
                {
                    let (_, ty) = self.annotate(arena, symtab, sym_node)?;
                    node_ty = ty;

                    if has_linkage(symtab, sym) {
                        node_ty = self.linked_type(arena, symtab, sym)?;
                    }
                }
            }

            AstKind::LogicAnd { left, right }
            | AstKind::LogicOr { left, right } => {
                let (lhs, lhs_ty) =
                    self.annotate_and_convert(arena, symtab, *left)?;
                let (rhs, rhs_ty) =
                    self.annotate_and_convert(arena, symtab, *right)?;

                if !is_scalar_type(&lhs_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedScalarType),
                    ));
                }

                if !is_scalar_type(&rhs_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedScalarType),
                    ));
                }

                arena[*left] = arena[lhs].clone();
                arena[*right] = arena[rhs].clone();

                node_ty = int_type(true);
            }

            AstKind::CompoundAssign { left, right }
            | AstKind::Assign { left, right } => {
                let (new_left, lhs_ty) =
                    self.annotate_and_convert(arena, symtab, *left)?;
                let (rhs, rhs_ty) =
                    self.annotate_and_convert(arena, symtab, *right)?;

                if is_array_type(&lhs_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(
                            TypeCheckingError::CannotAssignToArrayType,
                        ),
                    ));
                }

                if !is_lvalue(arena, new_left) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(
                            TypeCheckingError::CannotAssignToNonLvalue,
                        ),
                    ));
                }

                expect_modifiable(arena, id, &type_of(arena, new_left))?;

                if !is_struct_type(&lhs_ty)
                    && (!is_scalar_type(&lhs_ty) || !is_scalar_type(&rhs_ty))
                {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedScalarType),
                    ));
                }

                let new_rhs = convert_by_assignment(arena, rhs, &lhs_ty)?;
                arena[*right] = arena[new_rhs].clone();

                node_ty = lhs_ty;
            }

            AstKind::Member { expr: inner, name } => {
                let (_, inner_ty) = self.annotate(arena, symtab, *inner)?;

                let TypeKind::Struct(def) = &inner_ty.kind else {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedStructType),
                    ));
                };

                expect_complete_struct(arena, id, &inner_ty)?;

                let name = arena.token_str(name);
                let Some(member) = def.member(name) else {
                    let name = name.to_string();
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::NoSuchMember(name)),
                    ));
                };

                node_ty = qualified_type(&member.ty, qualifiers_of(&inner_ty));
            }

            AstKind::Subscript { left, right } => {
                let (lhs, lhs_ty) =
                    self.annotate_and_convert(arena, symtab, *left)?;
                let (rhs, rhs_ty) =
                    self.annotate_and_convert(arena, symtab, *right)?;

                expect_arithmetic_pointer(arena, id, &lhs_ty)?;
                expect_arithmetic_pointer(arena, id, &rhs_ty)?;

                if is_pointer_type(&lhs_ty) && is_int_type(&rhs_ty) {
                    let _cast_rhs = cast_to(arena, rhs, &long_type(true));
                    arena[*right] = arena[_cast_rhs].clone();
                    node_ty = base_type(&lhs_ty).expect("expected a pointer");
                } else if is_int_type(&lhs_ty) && is_pointer_type(&rhs_ty) {
                    let int_cast = cast_to(arena, lhs, &long_type(true));
                    arena[*left] = arena[rhs].clone();
                    arena[*right] = arena[int_cast].clone();
                    node_ty = base_type(&rhs_ty).expect("expected a pointer");
                } else {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(
                            TypeCheckingError::InvalidSubscriptOperands,
                        ),
                    ));
                }
            }

            AstKind::Add { left, right } => {
                let (lhs, lhs_ty) =
                    self.annotate_and_convert(arena, symtab, *left)?;
                let (rhs, rhs_ty) =
                    self.annotate_and_convert(arena, symtab, *right)?;

                if !is_scalar_type(&lhs_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedScalarType),
                    ));
                }

                if !is_scalar_type(&rhs_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedScalarType),
                    ));
                }

                expect_arithmetic_pointer(arena, id, &lhs_ty)?;
                expect_arithmetic_pointer(arena, id, &rhs_ty)?;

                if is_arithmetic_type(&lhs_ty) && is_arithmetic_type(&rhs_ty) {
                    let common_ty = get_common_type(arena, lhs, rhs);

                    let lhs = cast_to(arena, lhs, &common_ty);
                    arena[*left] = arena[lhs].clone();
                    let rhs = cast_to(arena, rhs, &common_ty);
                    arena[*right] = arena[rhs].clone();

                    node_ty = common_ty;
                } else if is_pointer_type(&lhs_ty) && is_int_type(&rhs_ty) {
                    let new_rhs_ty = long_type(true);
                    let rhs = cast_to(arena, rhs, &new_rhs_ty);
                    arena[*right] = arena[rhs].clone();
                    node_ty = lhs_ty;
                } else if is_int_type(&lhs_ty) && is_pointer_type(&rhs_ty) {
                    let int_cast = cast_to(arena, lhs, &long_type(true));
                    arena[*left] = arena[rhs].clone();
                    arena[*right] = arena[int_cast].clone();
                    node_ty = rhs_ty;
                } else {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::InvalidAddOperands),
                    ));
                }
            }

            AstKind::Subtract { left, right } => {
                let (lhs, lhs_ty) =
                    self.annotate_and_convert(arena, symtab, *left)?;
                let (rhs, rhs_ty) =
                    self.annotate_and_convert(arena, symtab, *right)?;

                if !is_scalar_type(&lhs_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedScalarType),
                    ));
                }

                if !is_scalar_type(&rhs_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedScalarType),
                    ));
                }

                expect_arithmetic_pointer(arena, id, &lhs_ty)?;
                expect_arithmetic_pointer(arena, id, &rhs_ty)?;

                if is_arithmetic_type(&lhs_ty) && is_arithmetic_type(&rhs_ty) {
                    let common_ty = get_common_type(arena, lhs, rhs);

                    let lhs = cast_to(arena, lhs, &common_ty);
                    arena[*left] = arena[lhs].clone();
                    let rhs = cast_to(arena, rhs, &common_ty);
                    arena[*right] = arena[rhs].clone();

                    node_ty = common_ty;
                } else if is_pointer_type(&lhs_ty) && is_int_type(&rhs_ty) {
                    let new_rhs_ty = long_type(true);
                    let rhs = cast_to(arena, rhs, &new_rhs_ty);
                    arena[*right] = arena[rhs].clone();
                    node_ty = lhs_ty;
                } else if is_pointer_type(&lhs_ty) && is_pointer_type(&rhs_ty) {
                    if !is_pointee_match(&lhs_ty, &rhs_ty) {
                        return Err(arena.node_error(
                            id,
                            TypeChecking(
                                TypeCheckingError::SubtractingDifferingPointers,
                            ),
                        ));
                    }
                    node_ty = long_type(true);
                } else {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(
                            TypeCheckingError::InvalidSubtractOperands,
                        ),
                    ));
                }
            }

            AstKind::Multiply { left, right }
            | AstKind::Divide { left, right } => {
                let (lhs, lhs_ty) =
                    self.annotate_and_convert(arena, symtab, *left)?;
                let (rhs, rhs_ty) =
                    self.annotate_and_convert(arena, symtab, *right)?;

                if !is_arithmetic_type(&lhs_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedArithmeticType),
                    ));
                }

                if !is_arithmetic_type(&rhs_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedArithmeticType),
                    ));
                }

                let common_ty = get_common_type(arena, lhs, rhs);

                let lhs = cast_to(arena, lhs, &common_ty);
                arena[*left] = arena[lhs].clone();
                let rhs = cast_to(arena, rhs, &common_ty);
                arena[*right] = arena[rhs].clone();

                node_ty = common_ty;
            }

            AstKind::Modulo { left, right }
            | AstKind::And { left, right }
            | AstKind::Or { left, right }
            | AstKind::Xor { left, right } => {
                let (lhs, lhs_ty) =
                    self.annotate_and_convert(arena, symtab, *left)?;
                let (rhs, rhs_ty) =
                    self.annotate_and_convert(arena, symtab, *right)?;

                if !is_int_type(&lhs_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedIntegerType),
                    ));
                }

                if !is_int_type(&rhs_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedIntegerType),
                    ));
                }

                let common_ty = get_common_type(arena, lhs, rhs);

                let lhs = cast_to(arena, lhs, &common_ty);
                arena[*left] = arena[lhs].clone();
                let rhs = cast_to(arena, rhs, &common_ty);
                arena[*right] = arena[rhs].clone();

                node_ty = common_ty;
            }

            AstKind::LeftShift { left, right }
            | AstKind::RightShift { left, right } => {
                let (lhs, lhs_ty) =
                    self.annotate_and_convert(arena, symtab, *left)?;
                let (rhs, rhs_ty) =
                    self.annotate_and_convert(arena, symtab, *right)?;

                if !is_int_type(&lhs_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedIntegerType),
                    ));
                }

                if !is_int_type(&rhs_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedIntegerType),
                    ));
                }

                let lhs_ty = promoted_type(arena, lhs);
                let lhs = cast_to(arena, lhs, &lhs_ty);
                arena[*left] = arena[lhs].clone();
                let rhs_ty = promoted_type(arena, rhs);
                let rhs = cast_to(arena, rhs, &rhs_ty);
                arena[*right] = arena[rhs].clone();

                node_ty = lhs_ty;
            }

            AstKind::Equal { left, right }
            | AstKind::NotEq { left, right }
            | AstKind::Less { left, right }
            | AstKind::LessOrEq { left, right }
            | AstKind::Greater { left, right }
            | AstKind::GreaterOrEq { left, right } => {
                let (lhs, lhs_ty) =
                    self.annotate_and_convert(arena, symtab, *left)?;
                let (rhs, rhs_ty) =
                    self.annotate_and_convert(arena, symtab, *right)?;

                if !is_scalar_type(&lhs_ty) || !is_scalar_type(&rhs_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedScalarType),
                    ));
                }

                let is_equality = matches!(
                    arena[id].kind,
                    AstKind::Equal { .. } | AstKind::NotEq { .. }
                );

                let common_ty = if is_pointer_type(&lhs_ty)
                    || is_pointer_type(&rhs_ty)
                {
                    if is_pointer_type(&lhs_ty) && !is_pointer_type(&rhs_ty) {
                        if !is_equality
                            || !is_null_pointer_const_expr(arena, *right)
                        {
                            return Err(arena.node_error(id, TypeChecking(
                                TypeCheckingError::ComparePointerNonZeroInteger,
                            )));
                        }
                        lhs_ty.clone()
                    } else if !is_pointer_type(&lhs_ty)
                        && is_pointer_type(&rhs_ty)
                    {
                        if !is_equality
                            || !is_null_pointer_const_expr(arena, *left)
                        {
                            return Err(arena.node_error(id, TypeChecking(
                                TypeCheckingError::ComparePointerNonZeroInteger,
                            )));
                        }
                        rhs_ty.clone()
                    } else if !is_equality
                        && !is_pointee_match(&lhs_ty, &rhs_ty)
                    {
                        return Err(arena.node_error(
                            id,
                            TypeChecking(
                                TypeCheckingError::IncompatibleExprTypes,
                            ),
                        ));
                    } else {
                        get_common_pointer_type(arena, lhs, rhs)?
                    }
                } else {
                    get_common_type(arena, lhs, rhs)
                };

                let lhs = cast_to(arena, lhs, &common_ty);
                arena[*left] = arena[lhs].clone();
                let rhs = cast_to(arena, rhs, &common_ty);
                arena[*right] = arena[rhs].clone();

                node_ty = int_type(true);
            }

            AstKind::Ternary {
                left,
                middle,
                right,
            } => {
                let (lhs, lhs_ty) =
                    self.annotate_and_convert(arena, symtab, *left)?;

                if !is_scalar_type(&lhs_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedScalarType),
                    ));
                }

                arena[*left] = arena[lhs].clone();

                let (mhs, mhs_ty) =
                    self.annotate_and_convert(arena, symtab, *middle)?;

                let (rhs, rhs_ty) =
                    self.annotate_and_convert(arena, symtab, *right)?;

                // Neither void nor a struct can be converted to anything else.
                let is_unconverted = is_match(&mhs_ty, &rhs_ty)
                    && (is_void_type(&mhs_ty) || is_struct_type(&mhs_ty));

                if !is_unconverted
                    && (!is_scalar_type(&mhs_ty) || !is_scalar_type(&rhs_ty))
                {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedScalarType),
                    ));
                }

                if !is_compatible(&mhs_ty, &rhs_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::IncompatibleTypes),
                    ));
                }

                let common_ty = if is_unconverted {
                    mhs_ty.clone()
                } else if is_pointer_type(&mhs_ty) || is_pointer_type(&rhs_ty) {
                    get_common_pointer_type(arena, mhs, rhs)?
                } else {
                    get_common_type(arena, mhs, rhs)
                };

                let mhs = cast_to(arena, mhs, &common_ty);
                arena[*middle] = arena[mhs].clone();
                let rhs = cast_to(arena, rhs, &common_ty);
                arena[*right] = arena[rhs].clone();

                node_ty = common_ty;
            }

            AstKind::Comma { left, right } => {
                self.annotate_and_convert(arena, symtab, *left)?;
                let (_, rhs_ty) =
                    self.annotate_and_convert(arena, symtab, *right)?;

                node_ty = rhs_ty;
            }

            AstKind::Not { expr: inner } => {
                let (new_inner, inner_ty) =
                    self.annotate_and_convert(arena, symtab, *inner)?;

                if !is_scalar_type(&inner_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedScalarType),
                    ));
                }

                arena[*inner] = arena[new_inner].clone();

                node_ty = int_type(true);
            }

            AstKind::Complement { expr: inner } => {
                let (new_inner, inner_ty) =
                    self.annotate_and_convert(arena, symtab, *inner)?;

                if !is_int_type(&inner_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedIntegerType),
                    ));
                }

                let inner_ty = promoted_type(arena, new_inner);
                let new_inner = cast_to(arena, new_inner, &inner_ty);
                arena[*inner] = arena[new_inner].clone();

                node_ty = inner_ty;
            }

            AstKind::AddrOf { expr: inner } => {
                let (new_inner, inner_ty) =
                    self.annotate(arena, symtab, *inner)?;

                arena[*inner] = arena[new_inner].clone();

                if !is_lvalue(arena, *inner) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::DereferencingRvalue),
                    ));
                }

                if is_bit_field(arena, *inner) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::AddressOfBitField),
                    ));
                }

                node_ty = pointer_type(&inner_ty);
            }

            AstKind::Deref { expr: inner } => {
                let (new_inner, inner_ty) =
                    self.annotate_and_convert(arena, symtab, *inner)?;

                arena[*inner] = arena[new_inner].clone();

                if !is_pointer_type(&inner_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedPointerType),
                    ));
                }

                node_ty = as_base_type(&inner_ty);
            }

            AstKind::Negate { expr: inner } | AstKind::Plus { expr: inner } => {
                let (new_inner, inner_ty) =
                    self.annotate_and_convert(arena, symtab, *inner)?;

                if !is_arithmetic_type(&inner_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedScalarType),
                    ));
                }

                let inner_ty = promoted_type(arena, new_inner);
                let new_inner = cast_to(arena, new_inner, &inner_ty);
                arena[*inner] = arena[new_inner].clone();

                node_ty = inner_ty;
            }

            AstKind::PreIncr { expr: inner }
            | AstKind::PreDecr { expr: inner }
            | AstKind::PostIncr { expr: inner }
            | AstKind::PostDecr { expr: inner } => {
                let (new_inner, inner_ty) =
                    self.annotate_and_convert(arena, symtab, *inner)?;

                if !is_arithmetic_type(&inner_ty) && !is_pointer_type(&inner_ty)
                {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::ExpectedArithmeticType),
                    ));
                }

                expect_arithmetic_pointer(arena, id, &inner_ty)?;
                expect_modifiable(arena, id, &type_of(arena, new_inner))?;

                arena[*inner] = arena[new_inner].clone();

                node_ty = inner_ty;
            }

            AstKind::Cast {
                type_spec,
                expr: inner,
            } => {
                let (new_inner, inner_ty) =
                    self.annotate_and_convert(arena, symtab, *inner)?;

                if let Some(ty_spec) = type_spec {
                    let (_, ty) = self.annotate(arena, symtab, *ty_spec)?;

                    if is_pointer_type(&inner_ty) && is_fp_type(&ty) {
                        return Err(arena.node_error(
                            id,
                            TypeChecking(
                                TypeCheckingError::CannotCastFpToPointer,
                            ),
                        ));
                    }

                    if is_pointer_type(&ty) && is_fp_type(&inner_ty) {
                        return Err(arena.node_error(
                            id,
                            TypeChecking(
                                TypeCheckingError::CannotCastPointerToFp,
                            ),
                        ));
                    }

                    if !is_void_type(&ty) {
                        if !is_scalar_type(&ty) || !is_scalar_type(&inner_ty) {
                            return Err(arena.node_error(
                                id,
                                TypeChecking(
                                    TypeCheckingError::ExpectedScalarType,
                                ),
                            ));
                        }

                        let new_inner = cast_to(arena, new_inner, &ty);
                        arena[*inner] = arena[new_inner].clone();
                    }

                    node_ty = unqualified_type(&ty);
                }
            }

            AstKind::VaOp { op, list, src } => {
                self.annotate_va_list(arena, symtab, *list, true)?;
                if let Some(src) = src {
                    self.annotate_va_list(arena, symtab, *src, false)?;
                }

                let is_variadic = self
                    .current_fn
                    .and_then(|sym| sym_as_node(symtab, sym))
                    .is_some_and(|f| is_variadic_type(&type_of(arena, f)));

                if *op == VaOp::Start && !is_variadic {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::NotVariadic),
                    ));
                }

                node_ty = void_type();
            }

            AstKind::VaArg { list, type_spec } => {
                self.annotate_va_list(arena, symtab, *list, true)?;
                let (_, ty) = self.annotate(arena, symtab, *type_spec)?;

                if !is_complete_type(&ty) || is_array_type(&ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::InvalidVaArgType),
                    ));
                }

                node_ty = unqualified_type(&ty);
            }

            AstKind::AtomicLoad { pointer } => {
                node_ty = self.annotate_atomic(arena, symtab, *pointer)?;
            }

            AstKind::AtomicStore { pointer, value } => {
                let ty = self.annotate_atomic(arena, symtab, *pointer)?;
                expect_modifiable(arena, id, &ty)?;

                self.annotate_and_convert(arena, symtab, *value)?;
                let new_value = convert_by_assignment(arena, *value, &ty)?;
                arena[*value] = arena[new_value].clone();

                node_ty = void_type();
            }

            AstKind::SizeOf { operand, .. } => {
                let (_, ty) = self.annotate(arena, symtab, *operand)?;

                if is_bit_field(arena, *operand) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::SizeOfBitField),
                    ));
                }

                if !is_complete_type(&ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::IncompleteType),
                    ));
                }

                // Folding the operand can change its type, so the size has to
                // be recorded now.
                arena[id].kind = AstKind::SizeOf {
                    operand: *operand,
                    size: size_of(&ty),
                };
                node_ty = long_type(false);
            }

            AstKind::AlignOf { type_spec, .. } => {
                let (_, ty) = self.annotate(arena, symtab, *type_spec)?;

                if !is_complete_type(&ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::IncompleteType),
                    ));
                }

                arena[id].kind = AstKind::AlignOf {
                    type_spec: *type_spec,
                    alignment: alignment_of(&ty),
                };
                node_ty = long_type(false);
            }

            AstKind::Call { expr: callee, args } => {
                let (_, mut call_ty) = self.annotate(arena, symtab, *callee)?;

                // A function can be called by name, or through a pointer.
                if !is_function_type(&call_ty) {
                    (_, call_ty) =
                        self.annotate_and_convert(arena, symtab, *callee)?;
                    call_ty = as_base_type(&call_ty);
                }

                if let TypeKind::Function {
                    param_tys,
                    is_variadic,
                    has_prototype,
                    return_ty,
                } = &call_ty.kind
                {
                    expect_complete_struct(arena, id, return_ty)?;

                    if args.len() > param_tys.len()
                        && !is_variadic
                        && *has_prototype
                    {
                        return Err(arena.node_error(
                            id,
                            TypeChecking(TypeCheckingError::TooManyArguments),
                        ));
                    } else if args.len() < param_tys.len() {
                        return Err(arena.node_error(
                            id,
                            TypeChecking(TypeCheckingError::TooFewArguments),
                        ));
                    } else {
                        for (arg, param_ty) in args.iter().zip(param_tys.iter())
                        {
                            self.annotate_and_convert(arena, symtab, *arg)?;

                            let new_arg =
                                convert_by_assignment(arena, *arg, param_ty)?;
                            arena[*arg] = arena[new_arg].clone();
                        }
                        for arg in args.iter().skip(param_tys.len()) {
                            self.annotate_and_convert(arena, symtab, *arg)?;

                            let new_arg = promote_argument(arena, *arg)?;
                            arena[*arg] = arena[new_arg].clone();
                        }
                        node_ty = return_ty.clone();
                    }
                }
            }

            AstKind::Array {
                type_spec,
                dimension: _,
                len,
            } => {
                let (new_type_spec, base_ty) =
                    self.annotate(arena, symtab, *type_spec)?;

                if is_function_type(&base_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::FunctionArray),
                    ));
                }

                if !is_complete_type(&base_ty) {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(TypeCheckingError::IncompleteArrayElement),
                    ));
                }

                arena[*type_spec] = arena[new_type_spec].clone();

                node_ty = array_type(&base_ty, len.get());
            }

            AstKind::ConstChar(_) => {
                node_ty = char_type();
            }

            AstKind::ConstUnsignedChar(_) => {
                node_ty = unsigned_char_type();
            }

            AstKind::ConstString(bytes) => {
                node_ty = array_type(&char_type(), bytes.len() + 1);
            }

            AstKind::ConstInt(_) => {
                node_ty = int_type(true);
            }

            AstKind::ConstLong(_) => {
                node_ty = long_type(true);
            }

            AstKind::ConstUnsignedInt(_) => {
                node_ty = int_type(false);
            }

            AstKind::ConstUnsignedLong(_) => {
                node_ty = long_type(false);
            }

            AstKind::Initialiser { type_spec, value } => {
                let (_, type_spec_ty) =
                    self.annotate(arena, symtab, *type_spec)?;
                if is_array_type(&type_spec_ty) {
                    if let Some(expr) = value {
                        self.annotate_string_initialiser(
                            arena,
                            *expr,
                            &type_spec_ty,
                        )?;
                    }
                } else if let Some(expr) = value {
                    let (e, _ty) =
                        self.annotate_and_convert(arena, symtab, *expr)?;
                    let cast_expr =
                        convert_by_assignment(arena, e, &type_spec_ty)?;
                    arena[*expr] = arena[cast_expr].clone();
                }
                node_ty = type_spec_ty;
            }

            AstKind::CompoundInitialiser(initialiser) => {
                let (_, type_spec_ty) =
                    self.annotate(arena, symtab, initialiser.type_spec)?;
                node_ty = type_spec_ty.clone();

                if !is_array_type(&type_spec_ty)
                    && !is_struct_type(&type_spec_ty)
                {
                    return Err(arena.node_error(
                        id,
                        TypeChecking(
                            TypeCheckingError::CompoundInitialiserForScalar,
                        ),
                    ));
                }

                let base_ty = as_base_type(&type_spec_ty);

                for elem in &initialiser.initialisers {
                    let (e, ty) = self.annotate(arena, symtab, elem.value)?;

                    // Each member is initialised using its own type.
                    if is_struct_type(&type_spec_ty) {
                        continue;
                    }

                    if !is_compatible(&base_ty, &ty) {
                        return Err(arena.node_error(id, TypeChecking(
                            TypeCheckingError::IncompatibleElementInArrayInitialiser,
                        )));
                    }

                    let cast_expr = cast_to(arena, e, &base_ty);
                    arena[elem.value] = arena[cast_expr].clone();
                }
            }

            _ => {
                node_ty = undefined_type();
            }
        }

        node_ty = qualified_type(&node_ty, arena[id].qualifiers);
        arena[id].ty = node_ty.clone();

        if self.is_parsing {
            self.annotated.push(id);
        }

        Ok((id, node_ty))
    }

    // The type which something with linkage has so far. The declarations before
    // this point have already been annotated, except while parsing.
    fn linked_type(
        &mut self,
        arena: &mut AstArena,
        symtab: &SymTab,
        sym: SymId,
    ) -> Result<TypeRef, Error> {
        if self.is_parsing {
            let decls = symtab.decls(&symtab[sym].name).unwrap();
            for node in decls.iter().filter_map(|&d| sym_as_node(symtab, d)) {
                self.annotate(arena, symtab, node)?;
            }
        }

        Ok(declared_type(arena, symtab, sym).unwrap())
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
            let (_, ty) = self.annotate(arena, symtab, type_spec)?;

            // The last member of a struct can be an array without a length, as
            // long as it isn't the only one.
            let is_flexible_array = matches!(ty.kind, TypeKind::Array(0))
                && !def.is_union
                && !names.is_empty()
                && idx + 1 == members.len();

            let max_width = if is_bool_type(&ty) {
                1
            } else {
                size_of(&ty) * 8
            };

            let error = if width.is_some() && !is_int_type(&ty) {
                TypeCheckingError::InvalidBitFieldType
            } else if width.is_some_and(|width| width > max_width) {
                TypeCheckingError::BitFieldTooWide
            } else if !is_complete_type(&ty) && !is_flexible_array {
                TypeCheckingError::IncompleteMember(name.unwrap_or_default())
            } else if let Some(name) = usable_names(&name, &ty)
                .into_iter()
                .find(|name| names.contains(name))
            {
                TypeCheckingError::DuplicateMember(name)
            } else {
                names.extend(usable_names(&name, &ty));
                fields.push(Field {
                    name,
                    ty,
                    width,
                    attributes: member.attributes,
                });
                continue;
            };

            return Err(arena.node_error(node, TypeChecking(error)));
        }

        Ok(fields)
    }

    fn annotate_string_initialiser(
        &mut self,
        arena: &mut AstArena,
        expr: AstId,
        ty: &TypeRef,
    ) -> Result<(), Error> {
        let error = match (&arena[expr].kind, &ty.kind) {
            (AstKind::ConstString(bytes), TypeKind::Array(len))
                if is_char_type(&as_base_type(ty)) =>
            {
                if bytes.len() <= *len {
                    arena[expr].ty = ty.clone();
                    return Ok(());
                }
                TypeCheckingError::StringInitialiserTooLong
            }
            _ => TypeCheckingError::InvalidArrayInitialiser,
        };

        Err(arena.node_error(expr, TypeChecking(error)))
    }

    fn type_convert(&mut self, ty: &TypeRef) -> Result<TypeRef, Error> {
        let node_ty = if is_array_type(ty) {
            let base_ty = base_type(ty).expect("array without basetype");
            pointer_type(&base_ty)
        } else if is_function_type(ty) {
            pointer_type(ty)
        } else {
            unqualified_type(ty)
        };

        Ok(node_ty)
    }

    // A va_list is an array, so what's used is a pointer to its element.
    fn annotate_va_list(
        &mut self,
        arena: &mut AstArena,
        symtab: &SymTab,
        id: AstId,
        is_modified: bool,
    ) -> Result<(), Error> {
        let (_, ty) = self.annotate_and_convert(arena, symtab, id)?;
        let elem = as_base_type(&abi().va_list_type());

        let is_va_list = is_pointer_type(&ty) && {
            let pointee = as_base_type(&ty);
            is_unqualified_match(&pointee, &elem)
                && !(is_modified && has_qualifier(&pointee, CONST))
        };

        if is_va_list {
            Ok(())
        } else {
            Err(arena.node_error(
                id,
                TypeChecking(TypeCheckingError::ExpectedVaList),
            ))
        }
    }

    // Returns the type of the object which is loaded or stored.
    fn annotate_atomic(
        &mut self,
        arena: &mut AstArena,
        symtab: &SymTab,
        pointer: AstId,
    ) -> Result<TypeRef, Error> {
        let (_, ty) = self.annotate_and_convert(arena, symtab, pointer)?;

        if is_pointer_type(&ty) {
            let object_ty = as_base_type(&ty);
            if is_int_type(&object_ty) || is_pointer_type(&object_ty) {
                return Ok(object_ty);
            }
        }

        Err(arena.node_error(
            pointer,
            TypeChecking(TypeCheckingError::InvalidAtomic),
        ))
    }

    fn annotate_and_convert(
        &mut self,
        arena: &mut AstArena,
        symtab: &SymTab,
        id: AstId,
    ) -> Result<(AstId, TypeRef), Error> {
        let (node, ty) = self.annotate(arena, symtab, id)?;
        expect_complete_struct(arena, id, &ty)?;
        let conv_ty = self.type_convert(&ty)?;

        if is_array_type(&ty) || is_function_type(&ty) {
            let inner = arena.alloc_clone(node);
            let scope = scope_of(arena, node);
            let addr_of = arena.alloc(
                AstKind::AddrOf { expr: inner },
                Some(conv_ty.clone()),
                scope,
            );
            arena[id] = arena[addr_of].clone();
            Ok((addr_of, conv_ty))
        } else {
            let _cast_node = cast_to(arena, node, &conv_ty);
            arena[id] = arena[_cast_node].clone();
            Ok((node, conv_ty.clone()))
        }
    }

    pub fn verify_decls(&self, stage: &AstStage) -> Result<(), Error> {
        if stage.root.is_empty() {
            return Ok(());
        }

        let scope = stage
            .symtab
            .upto(scope_of(&stage.arena, stage.root[0]), ScopeKind::File)
            .unwrap();

        // The names aren't in any order, so look for the first error in the file.
        let first_error = self
            .decls
            .iter()
            .filter_map(|name| {
                stage.symtab.get_all_named_sym_decls(scope, name)
            })
            .filter_map(|decls| {
                self.check_decls(&decls, &stage.arena, &stage.symtab).err()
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

    def.complete(fields?, attributes, max_alignment);
    Ok(())
}

impl AstVisitor for TypeAnnotator {
    fn enter(
        &mut self,
        stage: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.annotate(&mut stage.arena, &stage.symtab, id)?;
        Ok(())
    }
}

impl Default for TypeAnnotator {
    fn default() -> Self {
        Self::new()
    }
}
