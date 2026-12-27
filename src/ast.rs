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

use std::cell::Cell;
use std::collections::HashMap;
use std::fmt;

use crate::errors::{Error, ErrorClass, SourceLoc, error, error_at};
use crate::long_double::LongDouble;
use crate::symtab::*;
use crate::tokenising::{CapabilityFn, Encoding, Token};
use crate::types::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AstId(pub usize);

// Changes to the layout of a struct or one of its members.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Attributes {
    pub is_packed: bool,
    // This is zero if there isn't one.
    pub alignment: usize,
}

impl Attributes {
    pub fn merge(&mut self, other: Attributes) {
        self.is_packed |= other.is_packed;
        self.alignment = self.alignment.max(other.alignment);
    }
}

// A declaration in a struct or union.
pub struct MemberDecl {
    pub node: AstId,
    pub attributes: Attributes,
}

#[derive(Clone)]
pub struct Ast {
    pub ty: TypeRef,
    pub kind: AstKind,
    pub scope: ScopeId,
    // Those of a type, such as const.
    pub qualifiers: u8,
}

impl fmt::Debug for Ast {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ast")
            .field("ty", &self.ty)
            .field("kind", &self.kind)
            .finish()
    }
}

// The initialiser of an element of an array, or a member of a struct.
#[derive(Debug, Clone)]
pub struct ElementInitialiser {
    pub index: usize,
    pub value: AstId,
}

#[derive(Debug, Clone)]
pub struct CompoundInitialiser {
    pub type_spec: AstId,
    // These are in order. Anything which isn't here is zero.
    pub initialisers: Vec<ElementInitialiser>,
}

impl CompoundInitialiser {
    pub fn get(&self, index: usize) -> Option<AstId> {
        let pos = self.initialisers.binary_search_by_key(&index, |e| e.index);
        pos.ok().map(|pos| self.initialisers[pos].value)
    }

    // Replaces the initialiser of an element which already has one.
    pub fn set(&mut self, index: usize, value: AstId) {
        let elem = ElementInitialiser { index, value };
        match self.initialisers.binary_search_by_key(&index, |e| e.index) {
            Ok(pos) => self.initialisers[pos] = elem,
            Err(pos) => self.initialisers.insert(pos, elem),
        }
    }
}

// What can be done with a va_list, other than getting an argument from it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VaOp {
    Start,
    Copy,
    End,
}

#[derive(Debug, Clone)]
#[allow(unused)]
pub enum AstKind {
    Initialiser {
        type_spec: AstId,
        value: Option<AstId>,
    },
    CompoundInitialiser(CompoundInitialiser),
    ConstChar(i8),
    ConstUnsignedChar(u8),
    ConstInt(i32),
    ConstUnsignedInt(u32),
    ConstLong(i64),
    ConstUnsignedLong(u64),
    ConstFloat(f32),
    ConstDouble(f64),
    ConstLongDouble(LongDouble),
    // The bytes of the elements, without the zero at the end.
    ConstString(Encoding, Vec<u8>),
    // An object without a name, which is made where it's used.
    CompoundLiteral {
        type_spec: AstId,
        init: AstId,
        // This is zero if it wasn't asked for.
        alignment: usize,
    },
    Void,
    Char,
    Int,
    Enum,
    Double,
    VaList,
    Struct {
        tag: Option<Token>,
        def: StructRef,
        is_union: bool,
        members: Option<Vec<AstId>>,
    },
    Pointer {
        base_type_spec: AstId,
    },
    Function {
        name: Option<Token>,
        sym: Option<SymId>,
        params: Vec<AstId>,
        is_variadic: bool,
        // Whether the parameters were given with their types.
        has_prototype: bool,
        block: Option<AstId>,
        type_spec: AstId,
    },
    // A member of a struct or union, which can only be unnamed if it's there
    // for the layout of the others.
    BitField {
        name: Option<Token>,
        type_spec: AstId,
        width: usize,
    },
    Block {
        body: Vec<AstId>,
    },
    Variable {
        name: Token,
        sym: Option<SymId>,
        type_spec: AstId,
        init: Option<AstId>,
    },
    Parameter {
        name: Token,
        sym: Option<SymId>,
        type_spec: AstId,
    },
    Typedef {
        name: Token,
        type_spec: AstId,
        previous: Option<AstId>,
    },
    Array {
        type_spec: AstId,
        dimension: Option<AstId>,
        len: Cell<usize>,
    },
    Identifier {
        name: Token,
        sym: Option<SymId>,
    },
    Return {
        expr: Option<AstId>,
    },
    If {
        cond: AstId,
        then: AstId,
        otherwise: Option<AstId>,
    },
    Break {
        to: Option<AstId>,
    },
    Continue {
        to: Option<AstId>,
    },
    While {
        cond: AstId,
        body: AstId,
    },
    DoWhile {
        cond: AstId,
        body: AstId,
    },
    For {
        init: Option<AstId>,
        cond: Option<AstId>,
        post: Option<AstId>,
        body: AstId,
    },
    Switch {
        cond: AstId,
        body: AstId,
        cases: Vec<AstId>,
    },
    ExprStmt {
        expr: AstId,
    },
    GoTo {
        label: Token,
    },
    Label {
        name: Token,
        stmt: AstId,
    },
    Case {
        expr: AstId,
        stmt: AstId,
        idx: usize,
    },
    Default {
        stmt: AstId,
    },
    EmptyStmt,
    Ternary {
        left: AstId,
        middle: AstId,
        right: AstId,
    },
    Complement {
        expr: AstId,
    },
    Negate {
        expr: AstId,
    },
    Plus {
        expr: AstId,
    },
    Not {
        expr: AstId,
    },
    PreIncr {
        expr: AstId,
    },
    PreDecr {
        expr: AstId,
    },
    PostIncr {
        expr: AstId,
    },
    PostDecr {
        expr: AstId,
    },
    Add {
        left: AstId,
        right: AstId,
    },
    Subtract {
        left: AstId,
        right: AstId,
    },
    Multiply {
        left: AstId,
        right: AstId,
    },
    Divide {
        left: AstId,
        right: AstId,
    },
    Modulo {
        left: AstId,
        right: AstId,
    },
    LeftShift {
        left: AstId,
        right: AstId,
    },
    RightShift {
        left: AstId,
        right: AstId,
    },
    And {
        left: AstId,
        right: AstId,
    },
    Or {
        left: AstId,
        right: AstId,
    },
    Xor {
        left: AstId,
        right: AstId,
    },
    LogicAnd {
        left: AstId,
        right: AstId,
    },
    LogicOr {
        left: AstId,
        right: AstId,
    },
    Equal {
        left: AstId,
        right: AstId,
    },
    NotEq {
        left: AstId,
        right: AstId,
    },
    Less {
        left: AstId,
        right: AstId,
    },
    LessOrEq {
        left: AstId,
        right: AstId,
    },
    Greater {
        left: AstId,
        right: AstId,
    },
    GreaterOrEq {
        left: AstId,
        right: AstId,
    },
    Assign {
        left: AstId,
        right: AstId,
    },
    CompoundAssign {
        left: AstId,
        right: AstId,
    },
    Comma {
        left: AstId,
        right: AstId,
    },
    Call {
        expr: AstId,
        args: Vec<AstId>,
    },
    Subscript {
        left: AstId,
        right: AstId,
    },
    Member {
        expr: AstId,
        name: Token,
    },
    Cast {
        type_spec: Option<AstId>,
        expr: AstId,
    },
    VaOp {
        op: VaOp,
        list: AstId,
        // What a list is copied from.
        src: Option<AstId>,
    },
    VaArg {
        list: AstId,
        type_spec: AstId,
    },
    SizeOf {
        operand: AstId,
        size: usize,
    },
    AlignOf {
        type_spec: AstId,
        alignment: usize,
    },
    AtomicLoad {
        pointer: AstId,
    },
    AtomicStore {
        pointer: AstId,
        value: AstId,
    },
    // One of the builtin functions which use capabilities.
    Capability {
        function: CapabilityFn,
        value: AstId,
        argument: Option<AstId>,
    },
    AddrOf {
        expr: AstId,
    },
    Deref {
        expr: AstId,
    },
}

#[derive(Debug, Clone, Default)]
pub struct AstArena<'src> {
    pub arena: Vec<Ast>,
    pub source: &'src str,
    // Where each statement starts and ends.
    stmt_locs: HashMap<usize, SourceLoc>,
}

#[derive(Debug, Clone)]
pub struct AstStage<'src> {
    pub arena: AstArena<'src>,
    pub root: Vec<AstId>,
    pub symtab: SymTab,
}

impl<'src> AstArena<'src> {
    pub fn new(source: &'src str) -> Self {
        AstArena {
            arena: Vec::new(),
            source,
            stmt_locs: HashMap::new(),
        }
    }

    pub fn token_str(&self, token: &Token) -> &str {
        &self.source[token.loc.start..token.loc.end]
    }

    pub fn set_stmt_loc(&mut self, id: AstId, loc: SourceLoc) {
        self.stmt_locs.insert(id.0, loc);
    }

    pub fn stmt_loc(&self, id: AstId) -> Option<SourceLoc> {
        self.stmt_locs.get(&id.0).copied()
    }

    pub fn alloc(
        &mut self,
        kind: AstKind,
        ty: Option<TypeRef>,
        scope: ScopeId,
    ) -> AstId {
        let id = AstId(self.arena.len());
        self.arena.push(Ast {
            ty: ty.unwrap_or_else(undefined_type),
            kind,
            scope,
            qualifiers: 0,
        });
        id
    }

    pub fn type_spec_of_member(&self, member: AstId) -> AstId {
        match &self[member].kind {
            AstKind::Variable { type_spec, .. }
            | AstKind::BitField { type_spec, .. } => *type_spec,
            // An anonymous struct or union.
            AstKind::Struct { .. } => member,
            _ => unreachable!(),
        }
    }

    // Makes one node the same as another.
    pub fn replace(&mut self, id: AstId, with: AstId) {
        self[id] = self[with].clone();
    }

    pub fn alloc_clone(&mut self, node: AstId) -> AstId {
        let id = AstId(self.arena.len());
        self.arena.push(self.arena[node.0].clone());
        id
    }
}

impl<'src> std::ops::Index<AstId> for AstArena<'src> {
    type Output = Ast;

    fn index(&self, id: AstId) -> &Ast {
        &self.arena[id.0]
    }
}

impl<'src> std::ops::IndexMut<AstId> for AstArena<'src> {
    fn index_mut(&mut self, id: AstId) -> &mut Ast {
        &mut self.arena[id.0]
    }
}

impl<'src> AstArena<'src> {
    pub fn key_token(&self, id: AstId) -> Option<Token> {
        let kind = &self[id].kind;
        match kind {
            AstKind::Function { name, .. } => *name,
            AstKind::Struct { tag, .. } => *tag,
            AstKind::Member { name, .. } => Some(*name),
            AstKind::Variable { name, .. } => Some(*name),
            AstKind::Typedef { name, .. } => Some(*name),
            AstKind::BitField { name, .. } => *name,
            AstKind::Parameter { name, .. } => Some(*name),
            AstKind::Identifier { name, .. } => Some(*name),
            AstKind::GoTo { label } => Some(*label),
            AstKind::Label { name, .. } => Some(*name),
            AstKind::Return { expr } => expr.and_then(|e| self.key_token(e)),
            AstKind::If { cond, .. } => self.key_token(*cond),
            AstKind::While { cond, .. } => self.key_token(*cond),
            AstKind::DoWhile { cond, .. } => self.key_token(*cond),
            AstKind::For { init, cond, .. } => init
                .and_then(|i| self.key_token(i))
                .or_else(|| cond.and_then(|c| self.key_token(c))),
            AstKind::Switch { cond, .. } => self.key_token(*cond),
            AstKind::ExprStmt { expr } => self.key_token(*expr),
            AstKind::Case { expr, .. } => self.key_token(*expr),
            AstKind::Default { stmt } => self.key_token(*stmt),
            AstKind::Block { body } => {
                body.first().and_then(|&id| self.key_token(id))
            }
            AstKind::Ternary { left, .. } => self.key_token(*left),
            AstKind::Assign { left, .. } => self.key_token(*left),
            AstKind::CompoundAssign { left, .. } => self.key_token(*left),
            AstKind::Comma { left, .. } => self.key_token(*left),
            AstKind::LogicAnd { left, .. } => self.key_token(*left),
            AstKind::LogicOr { left, .. } => self.key_token(*left),
            AstKind::Equal { left, .. } => self.key_token(*left),
            AstKind::NotEq { left, .. } => self.key_token(*left),
            AstKind::Less { left, .. } => self.key_token(*left),
            AstKind::LessOrEq { left, .. } => self.key_token(*left),
            AstKind::Greater { left, .. } => self.key_token(*left),
            AstKind::GreaterOrEq { left, .. } => self.key_token(*left),
            AstKind::Add { left, .. } => self.key_token(*left),
            AstKind::Subtract { left, .. } => self.key_token(*left),
            AstKind::Multiply { left, .. } => self.key_token(*left),
            AstKind::Divide { left, .. } => self.key_token(*left),
            AstKind::Modulo { left, .. } => self.key_token(*left),
            AstKind::And { left, .. } => self.key_token(*left),
            AstKind::Or { left, .. } => self.key_token(*left),
            AstKind::Xor { left, .. } => self.key_token(*left),
            AstKind::LeftShift { left, .. } => self.key_token(*left),
            AstKind::RightShift { left, .. } => self.key_token(*left),
            AstKind::Subscript { left, .. } => self.key_token(*left),
            AstKind::Call { expr, .. } => self.key_token(*expr),
            AstKind::Cast { expr, .. } => self.key_token(*expr),
            AstKind::Complement { expr } => self.key_token(*expr),
            AstKind::Negate { expr } => self.key_token(*expr),
            AstKind::Plus { expr } => self.key_token(*expr),
            AstKind::Not { expr } => self.key_token(*expr),
            AstKind::SizeOf { operand, .. } => self.key_token(*operand),
            AstKind::AlignOf { type_spec, .. } => self.key_token(*type_spec),
            AstKind::AtomicLoad { pointer }
            | AstKind::AtomicStore { pointer, .. } => self.key_token(*pointer),
            AstKind::Capability { value, .. } => self.key_token(*value),
            AstKind::VaOp { list, .. } => self.key_token(*list),
            AstKind::VaArg { list, .. } => self.key_token(*list),
            AstKind::AddrOf { expr } => self.key_token(*expr),
            AstKind::Deref { expr } => self.key_token(*expr),
            AstKind::PreIncr { expr } => self.key_token(*expr),
            AstKind::PreDecr { expr } => self.key_token(*expr),
            AstKind::PostIncr { expr } => self.key_token(*expr),
            AstKind::PostDecr { expr } => self.key_token(*expr),
            AstKind::Initialiser { value, .. } => {
                value.and_then(|v| self.key_token(v))
            }
            AstKind::CompoundInitialiser(inner) => {
                self.key_token(inner.type_spec)
            }
            AstKind::CompoundLiteral { init, .. } => self.key_token(*init),
            AstKind::Array { type_spec, .. } => self.key_token(*type_spec),
            AstKind::Pointer { base_type_spec, .. } => {
                self.key_token(*base_type_spec)
            }
            _ => None,
        }
    }

    pub fn node_error(&self, id: AstId, class: ErrorClass) -> Error {
        match self.key_token(id) {
            Some(token) => error_at(token.loc, class),
            None => error(class),
        }
    }
}
