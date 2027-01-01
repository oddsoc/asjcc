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

use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::errors::{
    Error, ErrorClass, SemanticError, SourceLoc, error, error_at,
};
use crate::long_double::LongDouble;
use crate::symtab::*;
use crate::tokenising::{
    AtomicFn, AtomicObject, CapabilityFn, Encoding, Token,
};
use crate::types::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AstId(pub usize);

// Changes to a function, or to the layout of a struct or one of its members.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Attributes {
    pub is_packed: bool,
    // This is zero if there isn't one.
    pub alignment: usize,
    pub is_noinline: bool,
}

impl Attributes {
    pub fn merge(&mut self, other: Attributes) {
        self.is_packed |= other.is_packed;
        self.alignment = self.alignment.max(other.alignment);
        self.is_noinline |= other.is_noinline;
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
    // These are in order.
    pub initialisers: Vec<ElementInitialiser>,
    pub rest: Rest,
    // Those which later ones replaced. They aren't used, but still have to be valid.
    pub overridden: Vec<AstId>,
}

// What anything without an initialiser of its own gets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Rest {
    Zero,
    // Its part of an expression for the whole struct or union.
    Value(AstId),
    // The same, but for an expression from further out.
    Kept,
}

impl CompoundInitialiser {
    pub fn new(type_spec: AstId, rest: Rest) -> Self {
        Self {
            type_spec,
            initialisers: Vec::new(),
            rest,
            overridden: Vec::new(),
        }
    }

    // Forgets all of what there is so far, when something replaces it.
    pub fn clear(&mut self) {
        if let Rest::Value(value) = self.rest {
            self.overridden.push(value);
        }
        self.rest = Rest::Zero;
        let values = self.initialisers.drain(..).map(|elem| elem.value);
        self.overridden.extend(values);
    }

    // Everything in it, whether or not it's used. There can be a lot of them, so
    // this doesn't go through those before the one which is wanted.
    pub fn value(&self, index: usize) -> Option<AstId> {
        let index = match self.rest {
            Rest::Value(value) if index == 0 => return Some(value),
            Rest::Value(_) => index - 1,
            _ => index,
        };
        match self.initialisers.get(index) {
            Some(elem) => Some(elem.value),
            None => {
                let index = index - self.initialisers.len();
                self.overridden.get(index).copied()
            }
        }
    }

    pub fn values(&self) -> impl Iterator<Item = AstId> {
        (0..).map_while(|index| self.value(index))
    }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinaryOp {
    Add,
    Subtract,
    Multiply,
    Divide,
    Modulo,
    LeftShift,
    RightShift,
    And,
    Or,
    Xor,
    Equal,
    NotEq,
    Less,
    LessOrEq,
    Greater,
    GreaterOrEq,
    // The upper half of the product of two longs, which only the optimiser uses.
    MultiplyHigh,
}

impl BinaryOp {
    pub fn is_equality(self) -> bool {
        matches!(self, Self::Equal | Self::NotEq)
    }

    pub fn is_comparison(self) -> bool {
        self.is_equality()
            || matches!(
                self,
                Self::Less | Self::LessOrEq | Self::Greater | Self::GreaterOrEq
            )
    }

    // The comparison which is true when this one isn't, unless one of the numbers
    // is a NaN. If it's for equality, that makes no difference.
    pub fn opposite(self) -> Option<Self> {
        Some(match self {
            Self::Equal => Self::NotEq,
            Self::NotEq => Self::Equal,
            Self::Less => Self::GreaterOrEq,
            Self::LessOrEq => Self::Greater,
            Self::Greater => Self::LessOrEq,
            Self::GreaterOrEq => Self::Less,
            _ => return None,
        })
    }
}

// How many elements an array has.
#[derive(Debug, Clone, Copy)]
pub enum ArrayLength {
    // There's nothing between the brackets, so this is how many its initialiser has,
    // or 0 without one.
    FromInitialiser(usize),
    Constant { expr: AstId, value: usize },
    // This isn't known until the program runs, as far as C is concerned. It still has
    // a value if that's only because of how it was written.
    Variable { expr: AstId, value: Option<usize> },
    // It was given as *.
    Unspecified,
}

impl ArrayLength {
    pub fn is_variable(&self) -> bool {
        matches!(self, Self::Variable { .. } | Self::Unspecified)
    }

    // The expression for it, if it has one.
    pub fn expr(&self) -> Option<AstId> {
        match self {
            Self::Constant { expr, .. } | Self::Variable { expr, .. } => {
                Some(*expr)
            }
            Self::FromInitialiser(_) | Self::Unspecified => None,
        }
    }
}

#[derive(Debug, Clone)]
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
    // The real part and the imaginary one, whichever type they have.
    ConstComplex([LongDouble; 2]),
    // The bytes of the elements, without the zero at the end.
    ConstString(Encoding, Vec<u8>),
    // An object without a name, which is made where it's used.
    CompoundLiteral {
        type_spec: AstId,
        init: AstId,
        // This is zero if it wasn't asked for.
        alignment: usize,
    },
    // A type which isn't made from others, and is the one which the node has.
    BasicType,
    Struct {
        tag: Option<Token>,
        def: StructRef,
        members: Option<Vec<AstId>>,
        // What a typedef of it asked for, or zero.
        alignment: usize,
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
        length: ArrayLength,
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
    Break,
    Continue,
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
    Binary {
        op: BinaryOp,
        left: AstId,
        right: AstId,
    },
    // These add or subtract one, and have the value from after or before that.
    PreStep {
        op: BinaryOp,
        expr: AstId,
    },
    PostStep {
        op: BinaryOp,
        expr: AstId,
    },
    LogicAnd {
        left: AstId,
        right: AstId,
    },
    LogicOr {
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
    // Makes a complex number from its parts.
    Complex {
        real: AstId,
        imaginary: AstId,
    },
    VaArg {
        list: AstId,
        type_spec: AstId,
    },
    SizeOf {
        operand: AstId,
        // There isn't one before the type is known, or if it depends on
        // something which isn't known until the program runs.
        size: Option<usize>,
    },
    AlignOf {
        type_spec: AstId,
        alignment: usize,
    },
    // A pointer to this many bytes of the stack.
    Alloca {
        size: AstId,
    },
    // An integer of some number of bytes, with them in the opposite order.
    SwapBytes {
        size: usize,
        expr: AstId,
    },
    // Some statements in an expression, which value_of_body finds the value of.
    StatementExpr {
        body: Vec<AstId>,
    },
    // How many zeros are above the highest bit which is set.
    LeadingZeros {
        size: usize,
        expr: AstId,
    },
    // One of the builtin functions which are atomic.
    Atomic {
        function: AtomicFn,
        object: AtomicObject,
        args: Vec<AstId>,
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
    // Where each number is, including those which expressions were folded to.
    number_locs: HashMap<usize, SourceLoc>,
    // The lengths with a type in them which has its own length given as *.
    pub unspecified_lengths: HashSet<AstId>,
    // What offsetof takes the address of a member with.
    pub offsets: HashSet<AstId>,
    // The parts of an expression which overflowed when it was folded. Those in
    // a part which turns out to be unused are removed.
    overflows: HashMap<usize, Vec<Error>>,
    pub warnings: Vec<Error>,
    // Whether there are any arrays with a length that isn't constant.
    pub has_variable_lengths: bool,
    // The variable-length array which a statement goes back to before, if
    // running it or jumping from it leaves the scope of one.
    pub left_arrays: HashMap<AstId, AstId>,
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
            number_locs: HashMap::new(),
            unspecified_lengths: HashSet::new(),
            offsets: HashSet::new(),
            overflows: HashMap::new(),
            warnings: Vec::new(),
            has_variable_lengths: false,
            left_arrays: HashMap::new(),
        }
    }

    pub fn token_str(&self, token: &Token) -> &str {
        &self.source[token.loc.start..token.loc.end]
    }

    pub fn set_stmt_loc(&mut self, id: AstId, loc: SourceLoc) {
        self.stmt_locs.insert(id.0, loc);
    }

    pub fn set_number_loc(&mut self, id: AstId, loc: SourceLoc) {
        self.number_locs.insert(id.0, loc);
    }

    // Used when a node is about to be folded, as it won't have its children then.
    pub fn keep_loc(&mut self, id: AstId) {
        if let Some(loc) = self.first_number_loc(id) {
            self.set_number_loc(id, loc);
        }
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

    // The expression which gives some statements in an expression their value. That's
    // the last of them, if it's an expression.
    pub fn value_of_body(&self, body: &[AstId]) -> Option<AstId> {
        match self[*body.last()?].kind {
            AstKind::ExprStmt { expr } => Some(expr),
            _ => None,
        }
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

    // The same type, if its length or that of what it points to is worked out
    // when the program runs.
    pub fn variable_type(&self, type_spec: AstId) -> Option<AstId> {
        if !self.has_variable_lengths {
            return None;
        }

        let inner = match &self[type_spec].kind {
            AstKind::Array { length, .. } if length.is_variable() => {
                return Some(type_spec);
            }
            AstKind::Array { type_spec, .. }
            | AstKind::Function { type_spec, .. }
            | AstKind::Pointer {
                base_type_spec: type_spec,
            } => *type_spec,
            _ => return None,
        };
        self.variable_type(inner).map(|_| type_spec)
    }

    // Whether a length was given as * somewhere in a type.
    pub fn has_unspecified_length(&self, type_spec: AstId) -> bool {
        match &self[type_spec].kind {
            AstKind::Array {
                length: ArrayLength::Unspecified,
                ..
            } => true,
            AstKind::Array { length, .. }
                if length
                    .expr()
                    .is_some_and(|e| self.unspecified_lengths.contains(&e)) =>
            {
                true
            }
            AstKind::Array { type_spec, .. }
            | AstKind::Pointer {
                base_type_spec: type_spec,
            } => self.has_unspecified_length(*type_spec),
            _ => false,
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
    // The token which best says where a node is, or where its first part is.
    pub fn key_token(&self, id: AstId) -> Option<Token> {
        match &self[id].kind {
            AstKind::Function { name, .. }
            | AstKind::Struct { tag: name, .. }
            | AstKind::BitField { name, .. } => *name,
            AstKind::Member { name, .. }
            | AstKind::Variable { name, .. }
            | AstKind::Typedef { name, .. }
            | AstKind::Parameter { name, .. }
            | AstKind::Identifier { name, .. }
            | AstKind::GoTo { label: name }
            | AstKind::Label { name, .. } => Some(*name),
            AstKind::For { init, cond, .. } => init
                .and_then(|i| self.key_token(i))
                .or_else(|| cond.and_then(|c| self.key_token(c))),
            AstKind::CompoundInitialiser(CompoundInitialiser {
                type_spec,
                ..
            })
            | AstKind::Array { type_spec, .. }
            | AstKind::Pointer {
                base_type_spec: type_spec,
                ..
            } => self.key_token(*type_spec),
            _ => self.child(id, 0).and_then(|child| self.key_token(child)),
        }
    }

    // Where a node is, which is the first number in it if there's nothing better.
    fn node_loc(&self, id: AstId) -> Option<SourceLoc> {
        self.key_token(id)
            .map(|token| token.loc)
            .or_else(|| self.first_number_loc(id))
    }

    fn first_number_loc(&self, id: AstId) -> Option<SourceLoc> {
        self.number_locs
            .get(&id.0)
            .copied()
            .or_else(|| self.first_number_loc(self.child(id, 0)?))
    }

    pub fn node_error(&self, id: AstId, class: ErrorClass) -> Error {
        match self.node_loc(id) {
            Some(loc) => error_at(loc, class),
            None => error(class),
        }
    }

    pub fn add_overflow(&mut self, id: AstId, class: SemanticError) {
        let warning = self.node_error(id, class.into());
        self.overflows.entry(id.0).or_default().push(warning);
    }

    pub fn has_overflow(&self, id: AstId) -> bool {
        self.overflows.contains_key(&id.0)
    }

    // Used when a node is about to be replaced by a value made from another one.
    pub fn move_overflows(&mut self, from: AstId, to: AstId) {
        if let Some(mut locs) = self.overflows.remove(&from.0) {
            self.overflows.entry(to.0).or_default().append(&mut locs);
        }
    }

    // Used for part of an expression which is never evaluated.
    pub fn remove_overflows(&mut self, id: AstId) {
        if self.overflows.is_empty() {
            return;
        }
        self.overflows.remove(&id.0);

        let mut index = 0;
        while let Some(child) = self.child(id, index) {
            self.remove_overflows(child);
            index += 1;
        }
    }

    // Everything to warn about, in the order of the file.
    pub fn take_warnings(&mut self) -> Vec<Error> {
        let mut warnings = std::mem::take(&mut self.warnings);
        let overflows = std::mem::take(&mut self.overflows);
        warnings.extend(overflows.into_values().flatten());

        // The same part of a file can be checked more than once.
        let key = |warning: &Error| {
            let start = warning.loc.map(|loc| loc.start);
            (start, warning.class.message())
        };
        warnings.sort_by_cached_key(key);
        warnings.dedup_by_key(|warning| key(warning));
        warnings
    }
}
