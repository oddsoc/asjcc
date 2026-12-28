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

// Writes what a debugger needs in version 4 of DWARF. The assembler makes the
// table of lines, and the tables for finding the callers of functions.

use std::collections::HashMap;
use std::fmt::Write;
use std::rc::Rc;

use crate::air::tac::length_name;
use crate::asm::syntax::escape_ascii;
use crate::asm::syntax::symbol_name;
use crate::debug::{
    DebugInfo, Function, Line, Place, Storage, Typedef, Variable,
};
use crate::mir::x86_64::sysv::mir::{Cfi, Register};
use crate::symtab::ScopeId;
use crate::types::{
    CONST, EnumType, RESTRICT, StructType, TypeKind, TypeRef, VOLATILE,
    as_base_type, has_variable_size, is_complex_type, is_signed, qualifiers_of,
    size_of, unqualified_type,
};

const PRODUCER: &str = "asjcc 0.1.0";
const LANG_C99: u64 = 0x0c;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Tag {
    ArrayType = 0x01,
    EnumerationType = 0x04,
    FormalParameter = 0x05,
    LexicalBlock = 0x0b,
    Member = 0x0d,
    PointerType = 0x0f,
    CompileUnit = 0x11,
    StructureType = 0x13,
    SubroutineType = 0x15,
    Typedef = 0x16,
    UnionType = 0x17,
    UnspecifiedParameters = 0x18,
    SubrangeType = 0x21,
    BaseType = 0x24,
    ConstType = 0x26,
    Enumerator = 0x28,
    Subprogram = 0x2e,
    Variable = 0x34,
    VolatileType = 0x35,
    RestrictType = 0x37,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum At {
    Location = 0x02,
    Name = 0x03,
    ByteSize = 0x0b,
    StmtList = 0x10,
    LowPc = 0x11,
    HighPc = 0x12,
    Language = 0x13,
    CompDir = 0x1b,
    ConstValue = 0x1c,
    Producer = 0x25,
    Prototyped = 0x27,
    Count = 0x37,
    DataMemberLocation = 0x38,
    DeclFile = 0x3a,
    DeclLine = 0x3b,
    Declaration = 0x3c,
    Encoding = 0x3e,
    External = 0x3f,
    FrameBase = 0x40,
    Type = 0x49,
    BitSize = 0x0d,
    DataBitOffset = 0x6b,
}

const OP_ADDR: u8 = 0x03;
const OP_DEREF: u8 = 0x06;
const OP_CONST8U: u8 = 0x0e;
const OP_PLUS_UCONST: u8 = 0x23;
const OP_REG0: u8 = 0x50;
const OP_BREG0: u8 = 0x70;
const OP_FBREG: u8 = 0x91;
const OP_PUSH_TLS_ADDRESS: u8 = 0xe0;

const CFA_DEF_CFA_EXPRESSION: u8 = 0x0f;
const CFA_EXPRESSION: u8 = 0x10;

// The number which stands for an entry for a type.
type TypeId = usize;

enum Value {
    Number(u64),
    Signed(i64),
    Text(String),
    Flag,
    Type(TypeId),
    Address(String),
    // The distance between two labels.
    Length(String, String),
    Section(&'static str),
    // The directives for an expression, and its size.
    Expr(String, usize),
}

impl Value {
    fn form(&self) -> u8 {
        match self {
            Self::Address(_) => 0x01,
            Self::Length(..) => 0x07,
            Self::Text(_) => 0x08,
            Self::Signed(_) => 0x0d,
            Self::Number(_) => 0x0f,
            Self::Type(_) => 0x13,
            Self::Section(_) => 0x17,
            Self::Expr(..) => 0x18,
            Self::Flag => 0x19,
        }
    }

    fn bytes(bytes: &[u8]) -> Self {
        Self::Expr(format!("\t.byte {}\n", fmt_bytes(bytes)), bytes.len())
    }

    fn write(&self, out: &mut String) {
        match self {
            Self::Number(n) => writeln!(out, "\t.uleb128 {n}"),
            Self::Signed(n) => writeln!(out, "\t.sleb128 {n}"),
            Self::Text(text) => {
                writeln!(out, "\t.string \"{}\"", escape_ascii(text.as_bytes()))
            }
            Self::Flag => Ok(()),
            Self::Type(id) => {
                writeln!(out, "\t.long .Ldebug_type{id}-.Ldebug_info0")
            }
            Self::Address(label) => writeln!(out, "\t.quad {label}"),
            Self::Length(start, end) => {
                writeln!(out, "\t.quad {end}-{start}")
            }
            Self::Section(label) => writeln!(out, "\t.long {label}"),
            Self::Expr(text, size) => {
                write!(out, "\t.uleb128 {size}\n{text}")
            }
        }
        .unwrap();
    }
}

fn fmt_bytes(bytes: &[u8]) -> String {
    let bytes: Vec<String> =
        bytes.iter().map(|b| format!("{b:#04x}")).collect();
    bytes.join(", ")
}

fn sleb128(mut value: i32) -> Vec<u8> {
    let mut bytes = Vec::new();

    loop {
        let byte = value as u8 & 0x7f;
        value >>= 7;
        // The sign of the last byte is copied into the bits above it.
        if value == -((byte >> 6) as i32) {
            bytes.push(byte);
            return bytes;
        }
        bytes.push(byte | 0x80);
    }
}

// An entry, along with those inside it.
struct Entry {
    // Only types are referred to by others.
    id: Option<TypeId>,
    tag: Tag,
    attributes: Vec<(At, Value)>,
    children: Vec<Entry>,
}

impl Entry {
    fn new(tag: Tag) -> Self {
        Self {
            id: None,
            tag,
            attributes: Vec::new(),
            children: Vec::new(),
        }
    }

    fn with(mut self, at: At, value: Value) -> Self {
        self.attributes.push((at, value));
        self
    }

    fn with_some(self, at: At, value: Option<Value>) -> Self {
        match value {
            Some(value) => self.with(at, value),
            None => self,
        }
    }

    fn with_flag(self, at: At, is_set: bool) -> Self {
        self.with_some(at, is_set.then_some(Value::Flag))
    }

    fn with_name(self, name: Option<&str>) -> Self {
        self.with_some(At::Name, name.map(|n| Value::Text(n.to_string())))
    }

    fn with_type(self, id: Option<TypeId>) -> Self {
        self.with_some(At::Type, id.map(Value::Type))
    }

    fn with_place(self, place: Option<Place>) -> Self {
        match place {
            // The files are numbered from one.
            Some(place) => self
                .with(At::DeclFile, Value::Number(place.file as u64 + 1))
                .with(At::DeclLine, Value::Number(place.line as u64)),
            None => self,
        }
    }
}

// The tag of an entry, whether there are any inside it, and what's known about
// it. Those with the same shape share an abbreviation.
type Shape = (Tag, bool, Vec<(At, u8)>);

#[derive(Default)]
struct Abbreviations {
    codes: HashMap<Shape, usize>,
    text: String,
}

impl Abbreviations {
    fn code(&mut self, entry: &Entry) -> usize {
        let has_children = !entry.children.is_empty();
        let attributes = entry
            .attributes
            .iter()
            .map(|(at, value)| (*at, value.form()))
            .collect();
        let shape = (entry.tag, has_children, attributes);

        if let Some(code) = self.codes.get(&shape) {
            return *code;
        }

        let code = self.codes.len() + 1;
        let out = &mut self.text;
        writeln!(out, "\t.uleb128 {code}").unwrap();
        writeln!(out, "\t.uleb128 {:#x}", entry.tag as u8).unwrap();
        writeln!(out, "\t.byte {}", has_children as u8).unwrap();
        for (at, form) in &shape.2 {
            writeln!(out, "\t.uleb128 {:#x}", *at as u8).unwrap();
            writeln!(out, "\t.uleb128 {form:#x}").unwrap();
        }
        writeln!(out, "\t.byte 0, 0").unwrap();
        self.codes.insert(shape, code);
        code
    }

    fn write(&mut self, entry: &Entry, out: &mut String) {
        if let Some(id) = entry.id {
            writeln!(out, ".Ldebug_type{id}:").unwrap();
        }
        writeln!(out, "\t.uleb128 {}", self.code(entry)).unwrap();
        for (_, value) in &entry.attributes {
            value.write(out);
        }
        for child in &entry.children {
            self.write(child, out);
        }
        if !entry.children.is_empty() {
            writeln!(out, "\t.byte 0").unwrap();
        }
    }
}

// What makes a type different from any other. Void doesn't have an entry.
#[derive(PartialEq, Eq, Hash)]
enum TypeKey {
    Base(&'static str),
    Qualified(Tag, Option<TypeId>),
    Pointer(Option<TypeId>),
    Array(Option<TypeId>, usize),
    VariableArray(Option<TypeId>, usize),
    Function(Vec<Option<TypeId>>, bool, bool, Option<TypeId>),
    Struct(*const StructType),
    Enum(*const EnumType),
    Typedef(String, Option<TypeId>),
}

#[derive(Default)]
struct Types {
    ids: HashMap<TypeKey, TypeId>,
    // One which is still being made isn't here yet.
    entries: Vec<Option<Entry>>,
    // The structs and enums which are only known by a typedef.
    struct_names: HashMap<*const StructType, Typedef>,
    // Where the lengths which aren't constant are on the stack.
    lengths: HashMap<String, i32>,
    enum_names: HashMap<*const EnumType, Typedef>,
}

impl Types {
    fn new(typedefs: &[Typedef]) -> Self {
        let mut types = Self::default();

        for typedef in typedefs {
            if qualifiers_of(&typedef.ty) != 0 {
                continue;
            }
            if let TypeKind::Struct(def) = &typedef.ty.kind
                && def.tag.is_none()
            {
                types
                    .struct_names
                    .entry(Rc::as_ptr(def))
                    .or_insert_with(|| typedef.clone());
            } else if let Some(def) = &typedef.ty.enum_def
                && def.tag.is_none()
            {
                types
                    .enum_names
                    .entry(Rc::as_ptr(def))
                    .or_insert_with(|| typedef.clone());
            }
        }

        types
    }

    fn add(
        &mut self,
        key: TypeKey,
        make: impl FnOnce(&mut Self) -> Entry,
    ) -> TypeId {
        if let Some(id) = self.ids.get(&key) {
            return *id;
        }

        // A struct can refer back to itself, so it's given an id first.
        let id = self.entries.len();
        self.ids.insert(key, id);
        self.entries.push(None);
        let mut entry = make(self);
        entry.id = Some(id);
        self.entries[id] = Some(entry);
        id
    }

    fn typedef(&mut self, typedef: &Typedef, id: Option<TypeId>) -> TypeId {
        let key = TypeKey::Typedef(typedef.name.clone(), id);
        self.add(key, |_| {
            Entry::new(Tag::Typedef)
                .with_name(Some(&typedef.name))
                .with_place(typedef.place)
                .with_type(id)
        })
    }

    fn named_typedef(&mut self, typedef: &Typedef) {
        let id = self.get_unnamed(&typedef.ty);
        self.typedef(typedef, id);
    }

    // The entry for a type, by the name of its typedef if it has no other.
    fn get(&mut self, ty: &TypeRef) -> Option<TypeId> {
        let id = self.get_unnamed(ty);
        if qualifiers_of(ty) != 0 {
            return id;
        }

        let typedef = match (&ty.kind, &ty.enum_def) {
            (TypeKind::Struct(def), _) => {
                self.struct_names.get(&Rc::as_ptr(def))
            }
            (_, Some(def)) => self.enum_names.get(&Rc::as_ptr(def)),
            _ => None,
        };
        match typedef.cloned() {
            Some(typedef) => Some(self.typedef(&typedef, id)),
            None => id,
        }
    }

    fn get_unnamed(&mut self, ty: &TypeRef) -> Option<TypeId> {
        let qualifiers = qualifiers_of(ty);
        if qualifiers != 0 {
            let mut id = self.get(&unqualified_type(ty));
            // This version of DWARF has nothing for an atomic type.
            for (qualifier, tag) in [
                (RESTRICT, Tag::RestrictType),
                (VOLATILE, Tag::VolatileType),
                (CONST, Tag::ConstType),
            ] {
                if qualifiers & qualifier != 0 {
                    let key = TypeKey::Qualified(tag, id);
                    id = Some(self.add(key, |_| Entry::new(tag).with_type(id)));
                }
            }
            return id;
        }

        if let Some(def) = &ty.enum_def {
            return Some(self.enumeration(ty, def));
        }

        match &ty.kind {
            TypeKind::Void | TypeKind::Undefined => None,
            TypeKind::Pointer => {
                let base = self.get(&as_base_type(ty));
                Some(self.add(TypeKey::Pointer(base), |_| {
                    Entry::new(Tag::PointerType)
                        .with(At::ByteSize, Value::Number(8))
                        .with_type(base)
                }))
            }
            TypeKind::Array(len) => {
                let elem = self.get(&as_base_type(ty));
                Some(self.add(TypeKey::Array(elem, *len), |_| {
                    // One without a length is at the end of a struct.
                    let count = (*len > 0).then_some(Value::Number(*len as _));
                    let mut entry = Entry::new(Tag::ArrayType).with_type(elem);
                    entry.children.push(
                        Entry::new(Tag::SubrangeType)
                            .with_some(At::Count, count),
                    );
                    entry
                }))
            }
            TypeKind::VariableArray(dimension) => {
                let elem = self.get(&as_base_type(ty));
                let key = TypeKey::VariableArray(elem, dimension.0);
                Some(self.add(key, |types| {
                    let count = types
                        .lengths
                        .get(&length_name(*dimension))
                        .map(|off| stack_value(*off, true));
                    let mut entry = Entry::new(Tag::ArrayType).with_type(elem);
                    entry.children.push(
                        Entry::new(Tag::SubrangeType)
                            .with_some(At::Count, count),
                    );
                    entry
                }))
            }
            TypeKind::Function {
                param_tys,
                is_variadic,
                has_prototype,
                return_ty,
            } => {
                let params: Vec<_> =
                    param_tys.iter().map(|ty| self.get(ty)).collect();
                let return_id = self.get(return_ty);
                let key = TypeKey::Function(
                    params.clone(),
                    *is_variadic,
                    *has_prototype,
                    return_id,
                );
                Some(self.add(key, |_| {
                    let mut entry = Entry::new(Tag::SubroutineType)
                        .with_flag(At::Prototyped, *has_prototype)
                        .with_type(return_id);
                    entry.children.extend(params.into_iter().map(|param| {
                        Entry::new(Tag::FormalParameter).with_type(param)
                    }));
                    if *is_variadic || !has_prototype {
                        entry
                            .children
                            .push(Entry::new(Tag::UnspecifiedParameters));
                    }
                    entry
                }))
            }
            TypeKind::Struct(def) => {
                let size = size_of(ty);
                Some(self.add(TypeKey::Struct(Rc::as_ptr(def)), |types| {
                    types.structure(def, size)
                }))
            }
            _ => Some(self.base(ty)),
        }
    }

    fn base(&mut self, ty: &TypeRef) -> TypeId {
        let (name, encoding) = base_type(ty);
        self.add(TypeKey::Base(name), |_| {
            Entry::new(Tag::BaseType)
                .with_name(Some(name))
                .with(At::Encoding, Value::Number(encoding))
                .with(At::ByteSize, Value::Number(size_of(ty) as u64))
        })
    }

    fn structure(&mut self, def: &StructType, size: usize) -> Entry {
        let tag = if def.is_union {
            Tag::UnionType
        } else {
            Tag::StructureType
        };
        let entry = Entry::new(tag).with_name(def.tag.as_deref());
        if !def.is_complete() {
            return entry.with_flag(At::Declaration, true);
        }

        let mut entry = entry.with(At::ByteSize, Value::Number(size as u64));
        for member in def.members() {
            let id = self.get(&member.ty);
            let child = Entry::new(Tag::Member)
                .with_name(member.name.as_deref())
                .with_type(id);
            entry.children.push(match member.bits {
                Some(bits) => child
                    .with(At::BitSize, Value::Number(bits.width as u64))
                    .with(At::DataBitOffset, Value::Number(bits.start as u64)),
                None => child.with(
                    At::DataMemberLocation,
                    Value::Number(member.offset as u64),
                ),
            });
        }
        entry
    }

    fn enumeration(&mut self, ty: &TypeRef, def: &Rc<EnumType>) -> TypeId {
        self.add(TypeKey::Enum(Rc::as_ptr(def)), |types| {
            let base = types.base(ty);
            let mut entry = Entry::new(Tag::EnumerationType)
                .with_name(def.tag.as_deref())
                .with(At::ByteSize, Value::Number(size_of(ty) as u64))
                .with_type(Some(base));
            entry.children.extend(def.enumerators.iter().map(
                |(name, value)| {
                    Entry::new(Tag::Enumerator)
                        .with_name(Some(name))
                        .with(At::ConstValue, Value::Signed(*value as i64))
                },
            ));
            entry
        })
    }
}

// The name of an arithmetic type, and how it's encoded.
fn base_type(ty: &TypeRef) -> (&'static str, u64) {
    const BOOLEAN: u64 = 0x02;
    const COMPLEX_FLOAT: u64 = 0x03;
    const FLOAT: u64 = 0x04;
    const SIGNED: u64 = 0x05;
    const SIGNED_CHAR: u64 = 0x06;
    const UNSIGNED: u64 = 0x07;
    const UNSIGNED_CHAR: u64 = 0x08;

    if is_complex_type(ty) {
        let name = match as_base_type(ty).kind {
            TypeKind::Float => "complex float",
            TypeKind::Double => "complex double",
            _ => "complex long double",
        };
        return (name, COMPLEX_FLOAT);
    }

    match (&ty.kind, is_signed(ty)) {
        (TypeKind::Char, _) => ("char", SIGNED_CHAR),
        (TypeKind::SignedChar, _) => ("signed char", SIGNED_CHAR),
        (TypeKind::UnsignedChar, _) => ("unsigned char", UNSIGNED_CHAR),
        (TypeKind::Bool, _) => ("_Bool", BOOLEAN),
        (TypeKind::Short, true) => ("short", SIGNED),
        (TypeKind::Short, false) => ("unsigned short", UNSIGNED),
        (TypeKind::Int, true) => ("int", SIGNED),
        (TypeKind::Int, false) => ("unsigned int", UNSIGNED),
        (TypeKind::Long, true) => ("long", SIGNED),
        (TypeKind::Long, false) => ("unsigned long", UNSIGNED),
        (TypeKind::LongLong, true) => ("long long", SIGNED),
        (TypeKind::LongLong, false) => ("unsigned long long", UNSIGNED),
        (TypeKind::Float, _) => ("float", FLOAT),
        (TypeKind::Double, _) => ("double", FLOAT),
        (TypeKind::LongDouble, _) => ("long double", FLOAT),
        _ => unreachable!(),
    }
}

// The code of a function, and which scope each part of it is in.
pub struct FunctionCode<'a> {
    info: &'a DebugInfo,
    function: &'a Function,
    id: usize,
    // Each scope which the code goes into, in order.
    scopes: Vec<ScopeId>,
}

impl FunctionCode<'_> {
    fn start_label(&self) -> String {
        format!(".Ldebug_func{}", self.id)
    }

    // Where the code goes into another scope, or the function ends.
    fn scope_label(&self, idx: usize) -> String {
        if idx < self.scopes.len() {
            format!(".Ldebug_scope{}_{idx}", self.id)
        } else {
            format!(".Ldebug_func{}_end", self.id)
        }
    }

    pub fn start(&self) -> String {
        let mut out = format!("{}:\n", self.start_label());
        if let Some(place) = &self.function.place {
            out += &fmt_loc(place);
            out.push('\n');
        }
        out
    }

    pub fn line(&mut self, line: &Line) -> String {
        let mut out = String::new();

        if self.scopes.last() != Some(&line.scope) {
            self.scopes.push(line.scope);
            let label = self.scope_label(self.scopes.len() - 1);
            writeln!(out, "{label}:").unwrap();
        }
        out += &fmt_loc(&line.place);
        if line.is_body_start {
            out += " prologue_end";
        }
        out.push('\n');
        out
    }

    pub fn end(&self) -> String {
        format!("{}:\n", self.scope_label(self.scopes.len()))
    }

    fn entry(&self, types: &mut Types) -> Entry {
        let function = self.function;
        let TypeKind::Function {
            is_variadic,
            has_prototype,
            return_ty,
            ..
        } = &function.ty.kind
        else {
            unreachable!()
        };

        let start = self.start_label();
        let end = self.scope_label(self.scopes.len());
        let mut entry = Entry::new(Tag::Subprogram)
            .with_flag(At::External, function.is_global)
            .with_name(Some(&function.name))
            .with_place(function.place)
            .with_flag(At::Prototyped, *has_prototype)
            .with_type(types.get(return_ty))
            .with(At::LowPc, Value::Address(start.clone()))
            .with(At::HighPc, Value::Length(start, end))
            .with(
                At::FrameBase,
                Value::bytes(&[OP_REG0 + dwarf_reg(Register::Rbp)]),
            );

        let mut scopes = vec![function.scope];
        for variable in &function.variables {
            if !scopes.contains(&variable.scope) {
                scopes.push(variable.scope);
            }
        }
        self.add_scope(function.scope, &scopes, types, &mut entry);
        if *is_variadic {
            entry.children.push(Entry::new(Tag::UnspecifiedParameters));
        }
        entry
    }

    // Adds what's in a scope to its entry. Only those with variables are given.
    fn add_scope(
        &self,
        scope: ScopeId,
        scopes: &[ScopeId],
        types: &mut Types,
        entry: &mut Entry,
    ) {
        let variables = &self.function.variables;
        entry.children.extend(
            variables
                .iter()
                .filter(|variable| variable.scope == scope)
                .map(|variable| variable_entry(variable, types)),
        );

        for &inner in scopes {
            // The closest one which it's in has to be this one.
            let parent = std::iter::successors(
                self.info.scope_parents[inner.0],
                |scope| self.info.scope_parents[scope.0],
            )
            .find(|scope| scopes.contains(scope));
            if inner == self.function.scope || parent != Some(scope) {
                continue;
            }

            let is_inside = |s: &ScopeId| self.info.is_within(*s, inner);
            // Without any code, there's nowhere to see the variables from.
            let (Some(first), Some(last)) = (
                self.scopes.iter().position(is_inside),
                self.scopes.iter().rposition(is_inside),
            ) else {
                continue;
            };
            let start = self.scope_label(first);
            let end = self.scope_label(last + 1);
            let mut block = Entry::new(Tag::LexicalBlock)
                .with(At::LowPc, Value::Address(start.clone()))
                .with(At::HighPc, Value::Length(start, end));
            self.add_scope(inner, scopes, types, &mut block);
            entry.children.push(block);
        }
    }
}

// Where something is on the stack, or where that says something is.
fn stack_value(offset: i32, is_indirect: bool) -> Value {
    let mut expr = vec![OP_FBREG];
    expr.extend(sleb128(offset));
    if is_indirect {
        expr.push(OP_DEREF);
    }
    Value::bytes(&expr)
}

fn variable_entry(variable: &Variable, types: &mut Types) -> Entry {
    let tag = if variable.is_param {
        Tag::FormalParameter
    } else {
        Tag::Variable
    };
    let symbol = symbol_name(&variable.symbol);
    let location = match variable.storage {
        // What's there for one of these is a pointer to it.
        Storage::Stack(offset) => offset
            .map(|offset| stack_value(offset, has_variable_size(&variable.ty))),
        Storage::Static => Some(Value::Expr(
            format!("\t.byte {OP_ADDR:#04x}\n\t.quad {symbol}\n"),
            9,
        )),
        Storage::ThreadLocal => Some(Value::Expr(
            format!(
                "\t.byte {OP_CONST8U:#04x}\n\t.long {symbol}@dtpoff, 0\n\
                 \t.byte {OP_PUSH_TLS_ADDRESS:#04x}\n"
            ),
            10,
        )),
    };

    Entry::new(tag)
        .with_name(Some(&variable.name))
        .with_place(variable.place)
        .with_type(types.get(&variable.ty))
        .with_flag(At::External, variable.is_global)
        .with_some(At::Location, location)
}

pub struct Dwarf<'a> {
    info: &'a DebugInfo,
    functions: Vec<FunctionCode<'a>>,
}

impl<'a> Dwarf<'a> {
    pub fn new(info: &'a DebugInfo) -> Self {
        Self {
            info,
            functions: Vec::new(),
        }
    }

    // What has to come before any of the code.
    pub fn start(&self) -> String {
        let mut out = String::new();
        for (idx, file) in self.info.files.iter().enumerate() {
            let name = escape_ascii(file.as_bytes());
            writeln!(out, "\t.file {} \"{name}\"", idx + 1).unwrap();
        }
        out + ".Ldebug_text0:\n"
    }

    // Starts the next function.
    pub fn function(&mut self, name: &str) -> Option<&mut FunctionCode<'a>> {
        let id = self.functions.len();
        let function = self.info.functions.get(id)?;
        debug_assert_eq!(function.name, name);
        self.functions.push(FunctionCode {
            info: self.info,
            function,
            id,
            scopes: Vec::new(),
        });
        self.functions.last_mut()
    }

    pub fn finish(self) -> String {
        let info = self.info;
        let mut types = Types::new(&info.typedefs);
        types.lengths = self
            .functions
            .iter()
            .flat_map(|code| &code.function.lengths)
            .filter_map(|(name, off)| Some((name.clone(), (*off)?)))
            .collect();
        let text = ".Ldebug_text0".to_string();
        let mut unit = Entry::new(Tag::CompileUnit)
            .with(At::Producer, Value::Text(PRODUCER.to_string()))
            .with(At::Language, Value::Number(LANG_C99))
            .with_name(Some(&info.main_file))
            .with(At::CompDir, Value::Text(info.directory.clone()))
            .with(At::LowPc, Value::Address(text.clone()))
            .with(
                At::HighPc,
                Value::Length(text, ".Ldebug_text_end".to_string()),
            )
            .with(At::StmtList, Value::Section(".Ldebug_line0"));

        for typedef in &info.typedefs {
            types.named_typedef(typedef);
        }
        for ty in &info.enums {
            types.get(ty);
        }
        for variable in &info.variables {
            unit.children.push(variable_entry(variable, &mut types));
        }
        for function in &self.functions {
            unit.children.push(function.entry(&mut types));
        }

        let children = std::mem::take(&mut unit.children);
        unit.children = types.entries.into_iter().flatten().collect();
        unit.children.extend(children);

        let mut abbreviations = Abbreviations::default();
        let mut entries = String::new();
        abbreviations.write(&unit, &mut entries);

        format!(
            "\t.text\n\
             .Ldebug_text_end:\n\
             \t.section .debug_info,\"\",@progbits\n\
             .Ldebug_info0:\n\
             \t.long .Ldebug_info_end-.Ldebug_info_start\n\
             .Ldebug_info_start:\n\
             \t.value 4\n\
             \t.long .Ldebug_abbrev0\n\
             \t.byte 8\n\
             {entries}\
             .Ldebug_info_end:\n\
             \t.section .debug_abbrev,\"\",@progbits\n\
             .Ldebug_abbrev0:\n\
             {}\
             \t.byte 0\n\
             \t.section .debug_line,\"\",@progbits\n\
             .Ldebug_line0:\n",
            abbreviations.text
        )
    }
}

fn fmt_loc(place: &Place) -> String {
    let Place { file, line, column } = place;
    format!("\t.loc {} {line} {column}", file + 1)
}

// What DWARF numbers a register as.
fn dwarf_reg(reg: Register) -> u8 {
    match reg {
        Register::Rax => 0,
        Register::Rdx => 1,
        Register::Rcx => 2,
        Register::Rbx => 3,
        Register::Rsi => 4,
        Register::Rdi => 5,
        Register::Rbp => 6,
        Register::Rsp => 7,
        Register::R8 => 8,
        Register::R9 => 9,
        Register::R10 => 10,
        Register::R11 => 11,
        Register::R12 => 12,
        Register::R13 => 13,
        Register::R14 => 14,
        Register::R15 => 15,
        _ => unreachable!(),
    }
}

pub fn fmt_cfi(cfi: &Cfi) -> String {
    let address = |reg: Register, off: i32| {
        let mut expr = vec![OP_BREG0 + dwarf_reg(reg)];
        expr.extend(sleb128(off));
        expr
    };

    match cfi {
        Cfi::Frame(reg, off) => {
            format!(".cfi_def_cfa {}, {off}", dwarf_reg(*reg))
        }
        Cfi::FrameSaved(reg, off) => {
            let mut expr = address(*reg, *off);
            expr.extend([OP_DEREF, OP_PLUS_UCONST, 8]);
            let mut bytes = vec![CFA_DEF_CFA_EXPRESSION, expr.len() as u8];
            bytes.extend(expr);
            format!(".cfi_escape {}", fmt_bytes(&bytes))
        }
        Cfi::Saved(reg, off) => {
            format!(".cfi_offset {}, {off}", dwarf_reg(*reg))
        }
        Cfi::SavedByRbp(reg, off) => {
            let expr = address(Register::Rbp, *off);
            let mut bytes =
                vec![CFA_EXPRESSION, dwarf_reg(*reg), expr.len() as u8];
            bytes.extend(expr);
            format!(".cfi_escape {}", fmt_bytes(&bytes))
        }
        Cfi::Restored(reg) => format!(".cfi_restore {}", dwarf_reg(*reg)),
        Cfi::Remember => ".cfi_remember_state".to_string(),
        Cfi::Recall => ".cfi_restore_state".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_signed_numbers() {
        assert_eq!(sleb128(0), [0]);
        assert_eq!(sleb128(63), [63]);
        assert_eq!(sleb128(64), [0xc0, 0]);
        assert_eq!(sleb128(-1), [0x7f]);
        assert_eq!(sleb128(-64), [0x40]);
        assert_eq!(sleb128(-65), [0xbf, 0x7f]);
        assert_eq!(sleb128(-129), [0xff, 0x7e]);
    }
}
