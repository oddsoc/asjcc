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

use std::collections::HashMap;

use crate::abi::abi;
use crate::ast::*;
use crate::errors::ParsingError::*;
use crate::errors::{
    Error, ErrorClass, ParsingError, SemanticError, SourceLoc,
    TypeCheckingError, error, error_at,
};
use crate::expr::*;
use crate::long_double::LongDouble;
use crate::preprocessing::packing::Packing;
use crate::standard::Standard;
use crate::symtab::*;
use crate::tokenising::{
    AtomicFn, AtomicObject, BuiltinFn, Encoding, Token, TokenTag as Tag,
    Tokeniser, is_too_large,
};
use crate::types::*;

// Whether the next token is one of some kinds.
macro_rules! peek {
    ($parser:expr, $tag:pat) => {
        matches!($parser.state.tokens[1], Some(Token { tag: $tag, .. }))
    };
}

// The same for the one after that.
macro_rules! peek2 {
    ($parser:expr, $tag:pat) => {
        matches!($parser.state.tokens[2], Some(Token { tag: $tag, .. }))
    };
}

// Moves past the next token if it's of some kind.
macro_rules! accept {
    ($parser:expr, $tag:pat) => {
        peek!($parser, $tag) && {
            $parser.advance()?;
            true
        }
    };
}

// The next token, which has to be of some kind.
macro_rules! expect {
    ($parser:expr, $tag:pat) => {
        if peek!($parser, $tag) {
            $parser.advance()?
        } else {
            return Err($parser.unexpected());
        }
    };
}

mod recovery;

#[derive(Clone)]
struct ParserState<'buf> {
    tokeniser: Tokeniser<'buf>,
    tokens: [Option<Token>; 3],
    // For a declarator which is only being looked past, or is of a member, neither
    // of which declares a symbol.
    without_symbols: bool,
    in_parameters: bool,
    scope: ScopeId,
    cases: Vec<Vec<AstId>>,
    // How many of these have been opened but not closed.
    braces: usize,
    parens: usize,
    // The name of the function whose body this is.
    function: Option<Token>,
}

pub struct Parser<'buf, 'sym> {
    buf: &'buf str,
    standard: Standard,
    packing: &'buf Packing,
    state: ParserState<'buf>,
    arena: AstArena<'buf>,
    symtab: &'sym mut SymTab,
    errors: Vec<Error>,
    // The undeclared names which don't need to be reported again.
    undeclared: HashMap<String, Silenced>,
    // How many lengths have been given as *.
    nr_unspecified: usize,
}

// How much of the file an undeclared name isn't reported in again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Silenced {
    ThisDeclaration,
    WholeFile,
}

// Attributes which change what a program does.
const UNSUPPORTED_ATTRIBUTES: [&str; 17] = [
    "alias",
    "cleanup",
    "constructor",
    "destructor",
    "gnu_inline",
    "ifunc",
    "mode",
    "ms_abi",
    "ms_struct",
    "naked",
    "scalar_storage_order",
    "section",
    "tls_model",
    "transparent_union",
    "vector_size",
    "visibility",
    "weakref",
];

// What a declarator is for.
#[derive(Clone, Copy, PartialEq)]
enum Declares {
    Object(Option<StorageClass>),
    Parameter(Option<StorageClass>),
    Member,
    // Nothing, as it only gives a type.
    TypeName,
}

impl Declares {
    const TYPEDEF: Self = Self::Object(Some(StorageClass::Typedef));

    fn is_parameter(self) -> bool {
        matches!(self, Self::Parameter(_))
    }

    fn storage_class(self) -> Option<StorageClass> {
        match self {
            Self::Object(class) | Self::Parameter(class) => class,
            Self::Member | Self::TypeName => None,
        }
    }
}

struct DeclSpecs {
    type_spec: AstId,
    storage_class: Option<StorageClass>,
    is_inline: bool,
    is_noinline: bool,
    // Where it was declared not to return, which only functions can be.
    noreturn: Option<Token>,
    // Whether the type was given by the name of a typedef.
    is_typedef: bool,
    alignment: Option<Alignment>,
    // The _Thread_local, if there is one.
    thread_local: Option<Token>,
    // Whether it declares something without needing a name after it.
    declares_type: bool,
    has_one_specifier: bool,
}

// Without a prototype, the parameters are only names, if there are any.
#[derive(Default)]
struct ParameterList {
    params: Vec<AstId>,
    is_variadic: bool,
    has_prototype: bool,
}

// What the variables or members in a declaration were asked to be aligned to.
#[derive(Clone, Copy)]
struct Alignment {
    value: usize,
    // Whether it's from _Alignas, which is stricter than an attribute.
    is_alignas: bool,
    token: Token,
}

impl Alignment {
    fn stricter(self, other: Option<Self>) -> Self {
        let Some(other) = other else {
            return self;
        };

        Self {
            value: self.value.max(other.value),
            is_alignas: self.is_alignas || other.is_alignas,
            token: if self.is_alignas {
                self.token
            } else {
                other.token
            },
        }
    }
}

const MAX_ALIGNMENT: i64 = 1 << 28;
// What an attribute asks for if it doesn't say.
const DEFAULT_ALIGNMENT: usize = 16;

// Attributes can also be spelled with underscores around them.
pub fn attribute_name(name: &str) -> &str {
    name.strip_prefix("__")
        .and_then(|name| name.strip_suffix("__"))
        .unwrap_or(name)
}

// Whether an attribute does something, rather than being ignored.
pub fn supports_attribute(name: &str) -> bool {
    matches!(attribute_name(name), "aligned" | "noinline" | "packed")
}

const ASSIGNMENT_PRECEDENCE: i32 = 1;

// An integer constant with a type which its value fits in.
fn integer_constant(value: i128, ty: &TypeRef) -> AstKind {
    match (size_of(ty), is_signed(ty)) {
        (4, true) => AstKind::ConstInt(value as i32),
        (4, false) => AstKind::ConstUnsignedInt(value as u32),
        (_, true) => AstKind::ConstLong(value as i64),
        (_, false) => AstKind::ConstUnsignedLong(value as u64),
    }
}

// How tightly what comes after an expression binds, if it carries it on.
fn precedence_of(tag: &Tag) -> Option<i32> {
    Some(match tag {
        Tag::Asterisk | Tag::ForwardSlash | Tag::Percent => 50,
        Tag::Plus | Tag::Minus => 45,
        Tag::LeftShift | Tag::RightShift => 40,
        Tag::Less | Tag::LessOrEq | Tag::Greater | Tag::GreaterOrEq => 35,
        Tag::Eq | Tag::NotEq => 30,
        Tag::Ampersand => 25,
        Tag::Caret => 20,
        Tag::Bar => 15,
        Tag::LAnd => 10,
        Tag::LOr => 5,
        Tag::Question => 3,
        Tag::Assign
        | Tag::PlusEq
        | Tag::MinusEq
        | Tag::MultEq
        | Tag::DivideEq
        | Tag::ModEq
        | Tag::OrEq
        | Tag::XorEq
        | Tag::AndEq
        | Tag::LeftShiftEq
        | Tag::RightShiftEq => ASSIGNMENT_PRECEDENCE,
        Tag::Comma => 0,
        _ => return None,
    })
}

fn step_op(tag: Tag) -> BinaryOp {
    match tag {
        Tag::Incr => BinaryOp::Add,
        _ => BinaryOp::Subtract,
    }
}

fn binary_op(tag: &Tag) -> BinaryOp {
    match tag {
        Tag::Asterisk | Tag::MultEq => BinaryOp::Multiply,
        Tag::ForwardSlash | Tag::DivideEq => BinaryOp::Divide,
        Tag::Percent | Tag::ModEq => BinaryOp::Modulo,
        Tag::Plus | Tag::PlusEq => BinaryOp::Add,
        Tag::Minus | Tag::MinusEq => BinaryOp::Subtract,
        Tag::LeftShift | Tag::LeftShiftEq => BinaryOp::LeftShift,
        Tag::RightShift | Tag::RightShiftEq => BinaryOp::RightShift,
        Tag::Ampersand | Tag::AndEq => BinaryOp::And,
        Tag::Bar | Tag::OrEq => BinaryOp::Or,
        Tag::Caret | Tag::XorEq => BinaryOp::Xor,
        Tag::Eq => BinaryOp::Equal,
        Tag::NotEq => BinaryOp::NotEq,
        Tag::Less => BinaryOp::Less,
        Tag::LessOrEq => BinaryOp::LessOrEq,
        Tag::Greater => BinaryOp::Greater,
        Tag::GreaterOrEq => BinaryOp::GreaterOrEq,
        _ => unreachable!(),
    }
}

fn is_type_spec(tag: Tag) -> bool {
    matches!(
        tag,
        Tag::Unsigned
            | Tag::Signed
            | Tag::Char
            | Tag::Short
            | Tag::Int
            | Tag::Long
            | Tag::Float
            | Tag::Double
            | Tag::_Complex
            | Tag::VaList
            | Tag::IntCap
            | Tag::Void
            | Tag::_Bool
            | Tag::Struct
            | Tag::Union
            | Tag::Enum
    )
}

fn qualifier_of(tag: Tag) -> Option<u8> {
    match tag {
        Tag::Const => Some(CONST),
        Tag::Volatile => Some(VOLATILE),
        Tag::Restrict => Some(RESTRICT),
        Tag::Atomic => Some(ATOMIC),
        _ => None,
    }
}

fn storage_class_of(tag: Tag) -> Option<StorageClass> {
    match tag {
        Tag::Static => Some(StorageClass::Static),
        Tag::Extern => Some(StorageClass::Extern),
        Tag::Auto => Some(StorageClass::Auto),
        Tag::Register => Some(StorageClass::Register),
        Tag::TypeDef => Some(StorageClass::Typedef),
        _ => None,
    }
}

impl<'buf, 'sym> Parser<'buf, 'sym> {
    pub fn new(
        buf: &'buf str,
        standard: Standard,
        packing: &'buf Packing,
        symtab: &'sym mut SymTab,
    ) -> Result<Self, Error> {
        let mut parser = Self {
            buf,
            standard,
            packing,
            state: ParserState {
                tokeniser: Tokeniser::new(buf).with_standard(standard),
                tokens: [None, None, None],
                without_symbols: false,
                in_parameters: false,
                scope: ScopeId(0),
                cases: vec![],
                braces: 0,
                parens: 0,
                function: None,
            },
            arena: AstArena::new(buf),
            symtab,
            errors: vec![],
            undeclared: HashMap::new(),
            nr_unspecified: 0,
        };

        parser.preload().map_err(|mut e| {
            parser.locate(&mut e);
            e
        })?;

        Ok(parser)
    }

    fn open_scope(&mut self, tag: ScopeKind) {
        self.state.scope = self.symtab.open_scope(self.state.scope, tag);
    }

    fn close_scope(&mut self) {
        self.state.scope = self.symtab.parent_of(self.state.scope);
    }

    fn alloc(&mut self, kind: AstKind) -> AstId {
        self.arena.alloc(kind, None, self.state.scope)
    }

    fn alloc_typed(&mut self, kind: AstKind, ty: TypeRef) -> AstId {
        self.arena.alloc(kind, Some(ty), self.state.scope)
    }

    pub fn parse(
        &mut self,
    ) -> Result<(AstArena<'buf>, Vec<AstId>), Vec<Error>> {
        let top = self.translation_unit();
        if !self.errors.is_empty() {
            return Err(std::mem::take(&mut self.errors));
        }

        self.symtab.reset_struct_tags();
        let arena = AstArena::new(self.buf);
        Ok((std::mem::replace(&mut self.arena, arena), top))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn translation_unit(&mut self) -> Vec<AstId> {
        let mut prog: Vec<AstId> = vec![];

        while !self.eof() {
            self.undeclared
                .retain(|_, until| *until == Silenced::WholeFile);
            let start = self.start();
            let result = self
                .external_declaration()
                .map(|decls| prog.extend(decls))
                .or_else(|e| self.recover(e, &start));

            if let Err(mut e) = result {
                self.locate(&mut e);
                self.errors.push(e);
                break;
            }
        }

        prog
    }

    fn external_declaration(&mut self) -> Result<Vec<AstId>, Error> {
        // Macros can leave these behind.
        if peek!(self, Tag::Semicolon) {
            let token = expect!(self, Tag::Semicolon);
            self.warn_at(Some(token), SemanticError::ExtraSemicolon);
            return Ok(vec![]);
        }

        self.skip_extension()?;
        self.declaration()
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn pointer(&mut self, type_spec: AstId) -> Result<AstId, Error> {
        let mut qualifiers = 0;

        expect!(self, Tag::Asterisk);

        loop {
            if let Some(qualifier) = self.type_qualifier()? {
                qualifiers |= qualifier;
            } else if peek!(self, Tag::Attribute) {
                self.ignored_attributes()?;
            } else {
                break;
            }
        }

        let mut pointer = self.alloc(AstKind::Pointer {
            base_type_spec: type_spec,
        });
        pointer = self.qualified(pointer, qualifiers, false)?;

        if peek!(self, Tag::Asterisk) {
            pointer = self.pointer(pointer)?;
        }

        Ok(pointer)
    }

    fn qualified(
        &mut self,
        type_spec: AstId,
        qualifiers: u8,
        is_shared: bool,
    ) -> Result<AstId, Error> {
        if qualifiers == 0 {
            return Ok(type_spec);
        }

        let is_allowed = match &self.arena[type_spec].kind {
            AstKind::Function { .. } => false,
            AstKind::Array { .. } => qualifiers & ATOMIC == 0,
            AstKind::Pointer { base_type_spec } => {
                qualifiers & RESTRICT == 0
                    || !matches!(
                        self.arena[*base_type_spec].kind,
                        AstKind::Function { .. }
                    )
            }
            _ => qualifiers & RESTRICT == 0,
        };

        if !is_allowed {
            return Err(self.error_at_next(InvalidTypeQualifier));
        }

        // The specifier which defines a struct has to be kept.
        if let AstKind::Struct {
            members: Some(_), ..
        } = &self.arena[type_spec].kind
            && !is_shared
        {
            self.arena[type_spec].qualifiers |= qualifiers;
            return Ok(type_spec);
        }

        // The same type can be used elsewhere without the qualifiers.
        let node = self.arena.alloc_clone(type_spec);
        let mut elem = None;

        match &mut self.arena[node].kind {
            AstKind::Array { type_spec, .. } => elem = Some(*type_spec),
            AstKind::Struct { members, .. } => *members = None,
            _ => {}
        }

        if let Some(elem) = elem {
            let elem = self.qualified(elem, qualifiers, true)?;
            if let AstKind::Array { type_spec, .. } = &mut self.arena[node].kind
            {
                *type_spec = elem;
            }
            return Ok(node);
        }

        self.arena[node].qualifiers |= qualifiers;
        if has_type(&self.arena, node) {
            self.arena[node].ty =
                qualified_type(&self.arena[node].ty, qualifiers);
        }

        Ok(node)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn array(
        &mut self,
        type_spec: AstId,
        declares: Declares,
    ) -> Result<AstId, Error> {
        let mut lengths = Vec::new();
        let mut qualifiers = 0;

        while accept!(self, Tag::LeftBracket) {
            // A parameter is really a pointer, which these are about.
            if declares.is_parameter() && lengths.is_empty() {
                let mut is_static = false;
                loop {
                    if accept!(self, Tag::Static) {
                        is_static = true;
                    } else if let Some(qualifier) = self.type_qualifier()? {
                        qualifiers |= qualifier;
                    } else {
                        break;
                    }
                }
                let has_length = !peek!(self, Tag::RightBracket)
                    && !(peek!(self, Tag::Asterisk)
                        && peek2!(self, Tag::RightBracket));
                if is_static && !has_length {
                    return Err(self.error_at_next(MalformedExpression));
                }
            }

            // This can also be in the type name of a cast or sizeof, if that's
            // in the length of a parameter.
            let is_unspecified = (declares.is_parameter()
                || (declares == Declares::TypeName
                    && self.state.in_parameters))
                && peek!(self, Tag::Asterisk)
                && peek2!(self, Tag::RightBracket);

            lengths.push(if accept!(self, Tag::RightBracket) {
                ArrayLength::FromInitialiser(0)
            } else if is_unspecified {
                expect!(self, Tag::Asterisk);
                expect!(self, Tag::RightBracket);
                self.nr_unspecified += 1;
                ArrayLength::Unspecified
            } else {
                let nr_unspecified = self.nr_unspecified;
                let length = self.array_length(declares)?;
                if self.nr_unspecified != nr_unspecified {
                    self.arena.unspecified_lengths.extend(length.expr());
                }
                expect!(self, Tag::RightBracket);
                length
            });
        }

        let mut elem_type_spec = type_spec;
        for (idx, length) in lengths.into_iter().enumerate().rev() {
            if idx == 0 && qualifiers != 0 {
                let pointer = self.alloc(AstKind::Pointer {
                    base_type_spec: elem_type_spec,
                });
                return self.qualified(pointer, qualifiers, false);
            }

            elem_type_spec = self.alloc(AstKind::Array {
                type_spec: elem_type_spec,
                length,
            });
            self.arena.has_variable_lengths |= length.is_variable();
        }

        Ok(elem_type_spec)
    }

    // C has a narrower idea of what's constant than whether the value is known.
    fn array_length(
        &mut self,
        declares: Declares,
    ) -> Result<ArrayLength, Error> {
        let start = self.snapshot();
        let expr = self.assignment_expr()?;
        let is_standard =
            eval_while_parsing(&mut self.arena, self.symtab, expr)?;
        let value = Self::length_value(&self.arena, expr)?;

        let is_static = matches!(
            declares.storage_class(),
            Some(StorageClass::Static | StorageClass::Extern)
        );
        let is_local = self.symtab.has_parent(self.state.scope);
        let is_type_name = declares == Declares::TypeName;
        let can_vary = declares != Declares::Member && is_local && !is_static;

        if let Some(value) = value
            && (is_standard || !can_vary)
        {
            if !is_standard && !is_type_name {
                self.warn_not_standard(expr);
            }
            return Ok(ArrayLength::Constant { expr, value });
        }
        // The size of a type name might not be used.
        if declares == Declares::Member || !(is_local || is_type_name) {
            return Err(error(ArrayDimensionMustBeConstantIntegerExpression));
        }

        // Trying to evaluate it has changed it.
        self.restore_state(start);
        let expr = self.assignment_expr()?;
        Ok(ArrayLength::Variable { expr, value })
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn type_suffix(
        &mut self,
        type_spec: AstId,
        declares: Declares,
        name: Option<Token>,
    ) -> Result<AstId, Error> {
        if peek!(self, Tag::LeftParen) {
            return self.function(type_spec, declares, name);
        }

        let is_array = peek!(self, Tag::LeftBracket);
        let type_spec = if is_array {
            self.array(type_spec, declares)?
        } else {
            type_spec
        };
        let Some(ident) = name else {
            return Ok(type_spec);
        };

        let is_function = !is_array && self.is_function(type_spec);
        if is_function && declares.is_parameter() {
            return self.function_parameter(type_spec, declares, ident);
        }
        if !is_function || declares == Declares::TYPEDEF {
            return self.variable(type_spec, declares, ident);
        }

        // A typedef can be used to declare more than one function.
        let type_spec = self.arena.alloc_clone(type_spec);
        let declared = self.declare(
            ident,
            SymKind::Function,
            declares.storage_class(),
            Some(type_spec),
        )?;
        if let AstKind::Function { name, sym, .. } =
            &mut self.arena[type_spec].kind
        {
            *name = Some(ident);
            *sym = declared;
        }
        Ok(type_spec)
    }

    // Declares a symbol in this scope, unless what's being parsed doesn't.
    fn declare(
        &mut self,
        token: Token,
        kind: SymKind,
        storage_class: Option<StorageClass>,
        node: Option<AstId>,
    ) -> Result<Option<SymId>, Error> {
        if self.state.without_symbols {
            return Ok(None);
        }

        let is_defined =
            kind == SymKind::Function && peek!(self, Tag::LeftBrace);
        let decl = SymDecl {
            id: self.state.scope,
            name: token.as_str(self.buf),
            kind,
            storage_class,
            definition: is_defined.then_some(Definition::Concrete),
            node,
            token,
        };
        self.symtab.declare_sym(decl).map(Some)
    }

    fn skip_declarator(&mut self, declares: Declares) -> Result<(), Error> {
        let scope = self.state.scope;
        self.open_scope(ScopeKind::Block);
        let tmp_type_spec = self.alloc_typed(AstKind::BasicType, void_type());
        let without_symbols = self.state.without_symbols;
        self.state.without_symbols = true;
        self.declarator(tmp_type_spec, declares)?;
        self.state.without_symbols = without_symbols;
        self.state.scope = scope;

        Ok(())
    }

    fn snapshot(&self) -> ParserState<'buf> {
        self.state.clone()
    }

    // Goes back to an earlier token, or on to a later one.
    fn restore_state(&mut self, state: ParserState<'buf>) {
        let scope = self.state.scope;
        self.state = state;
        self.state.scope = scope;
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn direct_declarator(
        &mut self,
        type_spec: AstId,
        declares: Declares,
    ) -> Result<AstId, Error> {
        // Without a name, these can be the parameters of a function.
        let is_params =
            !matches!(declares, Declares::Object(_) | Declares::Member)
                && peek!(self, Tag::LeftParen)
                && (peek2!(self, Tag::RightParen) || self.is_type_after(2));

        if !is_params && accept!(self, Tag::LeftParen) {
            let start = self.snapshot();
            self.skip_declarator(declares)?;

            expect!(self, Tag::RightParen);

            let inner_type_spec =
                self.type_suffix(type_spec, declares, None)?;

            let end = self.snapshot();
            self.restore_state(start);
            let decl = self.declarator(inner_type_spec, declares)?;
            self.restore_state(end);

            return Ok(decl);
        }

        let name = if peek!(self, Tag::Identifier) {
            let name = self.advance()?;
            if declares == Declares::TypeName {
                return Err(error(AbstractDeclaratorCannotHaveIdentifier));
            }
            Some(name)
        } else {
            None
        };

        self.type_suffix(type_spec, declares, name)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn declarator(
        &mut self,
        mut type_spec: AstId,
        declares: Declares,
    ) -> Result<AstId, Error> {
        self.ignored_attributes()?;

        if peek!(self, Tag::Asterisk) {
            type_spec = self.pointer(type_spec)?;
        }

        self.direct_declarator(type_spec, declares)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn type_name(&mut self) -> Result<AstId, Error> {
        let (type_spec, specs) = self.literal_type_name()?;
        self.expect_no_alignment(&specs)?;
        Ok(type_spec)
    }

    // One which could be that of a compound literal, which can have an
    // alignment.
    fn literal_type_name(&mut self) -> Result<(AstId, DeclSpecs), Error> {
        let specs = self.object_specifiers()?;

        if specs.storage_class.is_some() {
            return Err(error(TypeNamesCannotHaveStorageClass));
        }

        let type_spec = self.declarator(specs.type_spec, Declares::TypeName)?;
        Ok((type_spec, specs))
    }

    fn length_value(
        arena: &AstArena,
        expr: AstId,
    ) -> Result<Option<usize>, Error> {
        if !is_int_type(&arena[expr].ty) {
            return Err(error(ArrayDimensionMustBeConstantIntegerExpression));
        }

        match const_int_value(arena, expr) {
            Some(len) if len < 0 => {
                Err(error(ArrayDimensionCannotBeNegative(len as i64)))
            }
            len => Ok(len.map(|len| len as usize)),
        }
    }

    fn is_aggregate(&self, type_spec: AstId) -> bool {
        matches!(
            &self.arena[type_spec].kind,
            AstKind::Array { .. } | AstKind::Struct { .. }
        )
    }

    fn is_function(&self, type_spec: AstId) -> bool {
        matches!(&self.arena[type_spec].kind, AstKind::Function { .. })
    }

    fn is_void(&self, type_spec: AstId) -> bool {
        matches!(&self.arena[type_spec].kind, AstKind::BasicType)
            && is_void_type(&self.arena[type_spec].ty)
    }

    fn is_struct(&self, type_spec: AstId) -> bool {
        matches!(&self.arena[type_spec].kind, AstKind::Struct { .. })
    }

    fn has_no_length(&self, type_spec: AstId) -> bool {
        matches!(
            &self.arena[type_spec].kind,
            AstKind::Array {
                length: ArrayLength::FromInitialiser(_),
                ..
            }
        )
    }

    // The type of something which is initialised, so can't have a variable length. A
    // length which is only variable because of how it was written is made constant.
    fn fixed_type_spec(&mut self, type_spec: AstId) -> Result<AstId, Error> {
        let AstKind::Array {
            type_spec: elem,
            length,
        } = self.arena[type_spec].kind
        else {
            return Ok(type_spec);
        };

        let fixed_length = match length {
            ArrayLength::Variable {
                expr,
                value: Some(value),
            } if value > 0 => {
                self.warn_not_standard(expr);
                ArrayLength::Constant { expr, value }
            }
            _ if length.is_variable() => {
                return Err(self.error_at_next(VariableLengthInitialiser));
            }
            _ => length,
        };

        let fixed_elem = self.fixed_type_spec(elem)?;
        if !length.is_variable() && fixed_elem == elem {
            return Ok(type_spec);
        }

        // It could be shared with something which isn't initialised.
        let node = self.arena.alloc_clone(type_spec);
        self.arena[node].kind = AstKind::Array {
            type_spec: fixed_elem,
            length: fixed_length,
        };
        Ok(node)
    }

    // Gives an array without a length the one from an earlier declaration.
    fn declared_length(&mut self, type_spec: AstId, sym: SymId) -> AstId {
        if !self.has_no_length(type_spec)
            || self.symtab[sym].at_scope != FILE_SCOPE
        {
            return type_spec;
        }

        let known = self.symtab.visible_decls(FILE_SCOPE, sym).find_map(|s| {
            let AstKind::Variable { type_spec, .. } =
                self.arena[self.symtab[s].node?].kind
            else {
                return None;
            };
            match self.arena[type_spec].kind {
                AstKind::Array {
                    length: length @ ArrayLength::Constant { .. },
                    ..
                } => Some(length),
                _ => None,
            }
        });
        let Some(known) = known else {
            return type_spec;
        };

        let node = self.arena.alloc_clone(type_spec);
        if let AstKind::Array { length, .. } = &mut self.arena[node].kind {
            *length = known;
        }
        node
    }

    // Gives an array a length if it wasn't declared with one.
    fn set_length(&mut self, type_spec: AstId, new_len: usize) {
        if let AstKind::Array {
            length: ArrayLength::FromInitialiser(len),
            ..
        } = &mut self.arena[type_spec].kind
        {
            *len = new_len;
        }
    }

    // The members which can be initialised. An array without a length can't be.
    fn named_members<'a>(
        &'a self,
        def: &'a StructRef,
    ) -> impl Iterator<Item = AstId> + 'a {
        def.member_nodes
            .get()
            .into_iter()
            .flatten()
            .copied()
            .filter(|member| match &self.arena[*member].kind {
                AstKind::BitField { name, .. } => name.is_some(),
                AstKind::Variable { type_spec, .. } => {
                    !self.has_no_length(*type_spec)
                }
                _ => true,
            })
    }

    // The most elements which can initialise an aggregate, or nothing if it's
    // an array whose length comes from the initialiser.
    fn max_initialisers(
        &self,
        type_spec: AstId,
    ) -> Result<Option<usize>, Error> {
        match &self.arena[type_spec].kind {
            AstKind::Array { length, .. } => Ok(match length {
                ArrayLength::Constant { value, .. } => Some(*value),
                ArrayLength::Variable { value, .. } => value.or(Some(0)),
                ArrayLength::FromInitialiser(_) | ArrayLength::Unspecified => {
                    None
                }
            }),
            AstKind::Struct { def, .. } => {
                let len = self.named_members(def).count();
                Ok(Some(if def.is_union() { len.min(1) } else { len }))
            }
            _ => unreachable!(),
        }
    }

    fn elem_type_spec(&self, type_spec: AstId, idx: usize) -> AstId {
        match &self.arena[type_spec].kind {
            AstKind::Array { type_spec, .. } => *type_spec,
            AstKind::Struct { def, .. } => {
                let member = self.named_members(def).nth(idx).unwrap();
                self.arena.type_spec_of_member(member)
            }
            _ => unreachable!(),
        }
    }

    // Whether the next initialiser is an expression for the whole of the struct
    // or union, rather than one for its first member.
    fn is_struct_value_next(
        &mut self,
        type_spec: AstId,
    ) -> Result<bool, Error> {
        let AstKind::Struct { def, .. } = &self.arena[type_spec].kind else {
            return Ok(false);
        };
        let def = def.clone();

        // It's going to be parsed again, so mustn't declare anything here.
        let start = self.snapshot();
        self.open_scope(ScopeKind::Block);
        let expr = self.assignment_expr()?;
        self.close_scope();
        self.restore_state(start);

        // Any mistakes in it are found once it's used.
        Ok(value_type_while_parsing(&mut self.arena, self.symtab, expr)
            .is_ok_and(|ty| {
                matches!(&ty.kind, TypeKind::Struct(other) if *other == def)
            }))
    }

    fn build_initialiser_for(&mut self, type_spec: AstId) -> AstId {
        self.alloc(if self.is_aggregate(type_spec) {
            AstKind::CompoundInitialiser(CompoundInitialiser::new(
                type_spec,
                Rest::Zero,
            ))
        } else {
            AstKind::Initialiser {
                type_spec,
                value: None,
            }
        })
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn init_declarator(&mut self, specs: &DeclSpecs) -> Result<AstId, Error> {
        let DeclSpecs {
            type_spec,
            storage_class,
            is_inline,
            ..
        } = *specs;
        let decl =
            self.declarator(type_spec, Declares::Object(storage_class))?;

        let assembly_name = self.assembly_name()?;
        if peek!(self, Tag::Attribute) {
            self.declaration_attributes(decl)?;
        }

        if !matches!(
            self.arena[decl].kind,
            AstKind::Variable { .. }
                | AstKind::Typedef { .. }
                | AstKind::Function { name: Some(_), .. }
        ) {
            return Err(self.error_at_next(MissingName));
        }
        self.align_declaration(decl, specs)?;
        self.set_thread_local(decl, specs)?;
        if let Some((name, token)) = assembly_name {
            let (AstKind::Variable { sym: Some(sym), .. }
            | AstKind::Function { sym: Some(sym), .. }) = self.arena[decl].kind
            else {
                return Err(error_at(token.loc, InvalidAssemblyName));
            };
            self.symtab.set_assembly_name(sym, name, token)?;
        }

        if specs.is_noinline {
            self.forbid_inlining(decl);
        }
        if is_inline {
            match &self.arena[decl].kind {
                AstKind::Function {
                    name: Some(name),
                    sym: Some(sym),
                    ..
                } if name.as_str(self.buf) != "main" => {
                    self.symtab[*sym].is_inline =
                        storage_class != Some(StorageClass::Extern);
                }
                _ => {
                    return Err(self.error_at_next(InvalidInline));
                }
            }
        }

        if let Some(token) = specs.noreturn
            && !self.is_function(decl)
        {
            return Err(error_at(token.loc, InvalidNoReturn));
        }

        // A copy of a typedef has its scope, unlike something which only uses the
        // typedef, such as a function returning a pointer to one.
        let is_typedef_function = self.is_function(type_spec)
            && self.arena[decl].scope == self.arena[type_spec].scope;
        if !is_typedef_function {
            self.old_style_parameters(decl)?;
        }
        let kind = self.arena[decl].kind.clone();

        match &kind {
            AstKind::Function {
                name, sym, params, ..
            } if peek!(self, Tag::LeftBrace) && !is_typedef_function => {
                if params.iter().any(|&param| {
                    !matches!(self.arena[param].kind, AstKind::Parameter { .. })
                }) {
                    self.expect_c23("a parameter without a name", *name)?;
                }

                // A name in parentheses is declared before the body is seen.
                if let (Some(name), Some(sym)) = (name, sym)
                    && self.symtab[*sym].definition.is_none()
                {
                    self.symtab.define_sym(
                        *sym,
                        Some(Definition::Concrete),
                        *name,
                    )?;
                }

                let scope = self.state.scope;
                self.state.scope = self.arena[decl].scope;
                self.state.function = *name;
                let body = self.function_body()?;
                self.state.function = None;
                self.state.scope = scope;

                if let AstKind::Function { block, .. } =
                    &mut self.arena[decl].kind
                {
                    *block = Some(body);
                }
            }
            AstKind::Variable {
                type_spec: ts,
                sym,
                name,
                ..
            } => {
                let mut ts = *ts;
                let definition = self.determine_definition_type(storage_class);

                if let Some(sym) = *sym {
                    self.symtab.define_sym(sym, definition, *name)?;
                }

                if peek!(self, Tag::Assign) {
                    ts = self.fixed_type_spec(ts)?;
                    ts = sym.map_or(ts, |sym| self.declared_length(ts, sym));
                    if let AstKind::Variable { type_spec, .. } =
                        &mut self.arena[decl].kind
                    {
                        *type_spec = ts;
                    }
                }
                let initialiser = self.build_initialiser_for(ts);

                if accept!(self, Tag::Assign) {
                    let start = self.start();
                    if let Err(e) = self.variable_initialiser(initialiser, ts) {
                        self.recover_initialiser(e, &start)?;
                    }
                    if let AstKind::Variable { init, .. } =
                        &mut self.arena[decl].kind
                    {
                        *init = Some(initialiser);
                    }
                }
            }
            _ => {}
        }

        Ok(decl)
    }

    // What's in the __asm__ after a declarator, which is what the assembler and
    // linker know it as.
    fn assembly_name(&mut self) -> Result<Option<(String, Token)>, Error> {
        if !peek!(self, Tag::Asm) {
            return Ok(None);
        }
        let token = expect!(self, Tag::Asm);
        expect!(self, Tag::LeftParen);
        let name = self.message()?;
        expect!(self, Tag::RightParen);
        Ok(Some((name, token)))
    }

    // The parameters of a definition such as int f(a) int a; {}, which are only
    // names so far.
    fn old_style_parameters(&mut self, decl: AstId) -> Result<(), Error> {
        let AstKind::Function {
            params,
            has_prototype: false,
            ..
        } = &self.arena[decl].kind
        else {
            return Ok(());
        };
        let mut params = params.clone();
        let is_definition = peek!(self, Tag::LeftBrace) || self.is_declspec();

        if params.is_empty() {
            return Ok(());
        }

        if is_definition {
            let scope = self.state.scope;
            self.state.scope = self.arena[decl].scope;

            while !peek!(self, Tag::LeftBrace) {
                self.parameter_declaration(&mut params)?;
            }

            self.state.scope = scope;
        }

        for &param in &params {
            if let AstKind::Parameter {
                name, sym: None, ..
            } = self.arena[param].kind
            {
                return Err(error_at(
                    name.loc,
                    MissingParameterType(name.to_string(self.buf)),
                ));
            }
        }

        if let AstKind::Function {
            params: old_params, ..
        } = &mut self.arena[decl].kind
        {
            *old_params = params;
        }

        Ok(())
    }

    // Replaces the names of some parameters with what they're declared as.
    fn parameter_declaration(
        &mut self,
        params: &mut [AstId],
    ) -> Result<(), Error> {
        let specs = self.parameter_specifiers()?;

        loop {
            let token = self.state.tokens[1];
            let decl = self.parameter(&specs)?;
            let AstKind::Parameter { name, .. } = self.arena[decl].kind else {
                return Err(self.error_at_next(MissingName));
            };
            let name = name.as_str(self.buf);

            let param = params.iter_mut().find(|param| {
                matches!(&self.arena[**param].kind,
                    AstKind::Parameter { name: other, .. }
                        if other.as_str(self.buf) == name)
            });
            let Some(param) = param else {
                return Err(Self::error_at_token(
                    token,
                    UndeclaredIdentifier(name.into()),
                ));
            };
            *param = decl;

            if !accept!(self, Tag::Comma) {
                break;
            }
        }

        expect!(self, Tag::Semicolon);
        Ok(())
    }

    fn variable_initialiser(
        &mut self,
        initialiser: AstId,
        ts: AstId,
    ) -> Result<(), Error> {
        if !self.is_aggregate(ts) || peek!(self, Tag::LeftBrace) {
            return self.initialiser(initialiser, ts);
        }

        if self.string_initialiser(initialiser, ts)? {
            Ok(())
        } else if peek!(self, Tag::ConstString(_)) || self.is_struct(ts) {
            // A string which can't initialise this is left to the type checker
            // to reject.
            self.expr_initialiser(initialiser, ts)
        } else {
            // The braces can only be left out inside others.
            self.aggregate_initialiser_braced(initialiser)
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn init_declarator_list(
        &mut self,
        specs: &DeclSpecs,
    ) -> Result<Vec<AstId>, Error> {
        let mut decls: Vec<AstId> = Vec::new();

        loop {
            let decl = self.init_declarator(specs)?;
            decls.push(decl);

            if let AstKind::Function { block: Some(_), .. } =
                &self.arena[decl].kind
            {
                return if decls.len() > 1 {
                    Err(error(ADeclaratorListCannotContainFunctionDefinition))
                } else {
                    Ok(decls)
                };
            }

            if !accept!(self, Tag::Comma) {
                break;
            }
        }

        expect!(self, Tag::Semicolon);

        Ok(decls)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn declaration(&mut self) -> Result<Vec<AstId>, Error> {
        if peek!(self, Tag::StaticAssert) {
            self.static_assert()?;
            return Ok(vec![]);
        }

        let start = self.state.tokens[1];
        let specs = self.declaration_specifiers()?;

        // Without a name this only declares something if it's a struct or enum.
        if !specs.is_inline
            && specs.noreturn.is_none()
            && accept!(self, Tag::Semicolon)
        {
            self.check_nameless(&specs, start)?;
            return Ok(if self.is_struct(specs.type_spec) {
                vec![specs.type_spec]
            } else {
                vec![]
            });
        }

        self.init_declarator_list(&specs)
    }

    // Looks for what isn't used in a declaration without a name.
    fn check_nameless(
        &mut self,
        specs: &DeclSpecs,
        start: Option<Token>,
    ) -> Result<(), Error> {
        let is_local_class = matches!(
            specs.storage_class,
            Some(StorageClass::Auto | StorageClass::Register)
        );
        if is_local_class && self.state.scope == FILE_SCOPE {
            return Err(Self::error_at_token(start, InvalidStorageClass));
        }

        if !specs.declares_type {
            self.warn_at(start, SemanticError::DeclaresNothing);
        } else if !specs.has_one_specifier {
            self.warn_at(start, SemanticError::UnusedSpecifiers);
        }
        Ok(())
    }

    fn warn_at(&mut self, token: Option<Token>, class: SemanticError) {
        let loc = token.map(|token| token.loc);
        let class = class.into();
        self.arena.warnings.push(Error { loc, class });
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn static_assert(&mut self) -> Result<(), Error> {
        let token = expect!(self, Tag::StaticAssert);

        expect!(self, Tag::LeftParen);
        let value = self.constant(&token)?;
        expect!(self, Tag::Comma);
        let message = self.message()?;
        expect!(self, Tag::RightParen);

        if value == 0 {
            return Err(error_at(token.loc, StaticAssertionFailed(message)));
        }

        expect!(self, Tag::Semicolon);
        Ok(())
    }

    fn message(&mut self) -> Result<String, Error> {
        if !peek!(self, Tag::ConstString(_)) {
            return Err(self.error_at_next(ExpectedMessage));
        }

        let literals = self.string_literals()?;
        let bytes = self.string_bytes(&literals, Encoding::Plain)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn is_declspec(&self) -> bool {
        peek!(
            self,
            Tag::Inline
                | Tag::NoReturn
                | Tag::AlignAs
                | Tag::ThreadLocal
                | Tag::Attribute
        ) || self.is_type_after(1)
            || storage_class_of(self.next_tag()).is_some()
    }

    // Whether a declaration is next in a block.
    fn is_declaration(&mut self) -> Result<bool, Error> {
        // Attributes on their own are a statement.
        if peek!(self, Tag::Attribute) {
            let start = self.snapshot();
            self.attributes()?;
            let is_statement = peek!(self, Tag::Semicolon);
            self.restore_state(start);
            return Ok(!is_statement);
        }

        // A label can have the same name as a type.
        Ok(peek!(self, Tag::StaticAssert)
            || (self.is_declspec() && !self.is_label()))
    }

    // Whether one of the next tokens is the start of a type.
    fn is_type_after(&self, idx: usize) -> bool {
        self.typedef_at(idx).is_some()
            || self.state.tokens[idx].is_some_and(|token| {
                is_type_spec(token.tag) || qualifier_of(token.tag).is_some()
            })
    }

    // The type which one of the next tokens stands for, if it names one.
    fn typedef_at(&self, idx: usize) -> Option<AstId> {
        let token = self.state.tokens[idx]?;
        if token.tag != Tag::Identifier {
            return None;
        }

        let sym = self
            .symtab
            .get_sym(self.state.scope, token.as_str(self.buf))?;

        if self.symtab[sym].kind == SymKind::Typedef {
            self.symtab[sym].node
        } else {
            None
        }
    }

    // The type which some specifiers stand for, whatever order they're in.
    fn normalise_type_spec(&mut self, specs: &[Tag]) -> Result<AstId, Error> {
        let ty = match specs {
            [Tag::Void] => void_type(),
            [Tag::_Bool] => bool_type(),
            [Tag::Float] => float_type(),
            [Tag::VaList] => (abi().va_list_type)(),
            _ => {
                Self::combined_type(specs).ok_or(error(InvalidTypeSpecifier))?
            }
        };

        Ok(self.alloc_typed(AstKind::BasicType, ty))
    }

    fn combined_type(specs: &[Tag]) -> Option<TypeRef> {
        if specs.contains(&Tag::_Complex) {
            let part_ty = match specs.len() {
                2 if specs.contains(&Tag::Float) => float_type(),
                2 if specs.contains(&Tag::Double) => double_type(),
                3 if specs.contains(&Tag::Long)
                    && specs.contains(&Tag::Double) =>
                {
                    long_double_type()
                }
                _ => return None,
            };
            return Some(complex_type(&part_ty));
        }

        let count = |tag: Tag| specs.iter().filter(|t| **t == tag).count();
        let nr_ints = count(Tag::Int);
        let nr_longs = count(Tag::Long);

        let sign = match (count(Tag::Signed), count(Tag::Unsigned)) {
            (0, 0) => None,
            (1, 0) => Some(true),
            (0, 1) => Some(false),
            _ => return None,
        };
        let is_signed = sign.unwrap_or(true);

        let mut rest = specs.iter().filter(|tag| {
            !matches!(tag, Tag::Signed | Tag::Unsigned | Tag::Int | Tag::Long)
        });
        let base = rest.next();
        if rest.next().is_some() || nr_ints > 1 {
            return None;
        }

        Some(match (base, nr_longs, sign) {
            (None, 0, _) => int_type(is_signed),
            (None, 1, _) => long_type(is_signed),
            (None, 2, _) => long_long_type(is_signed),
            (Some(Tag::Short), 0, _) => short_type(is_signed),
            _ if nr_ints > 0 => return None,
            (Some(Tag::IntCap), 0, _) if abi().has_capabilities() => {
                intcap_type(is_signed)
            }
            // Plain char is a distinct type from both signed and unsigned char.
            (Some(Tag::Char), 0, None) => char_type(),
            (Some(Tag::Char), 0, Some(true)) => signed_char_type(),
            (Some(Tag::Char), 0, Some(false)) => unsigned_char_type(),
            (Some(Tag::Double), 0, None) => double_type(),
            (Some(Tag::Double), 1, None) => long_double_type(),
            _ => return None,
        })
    }

    // Those of anything which can't be inline or thread-local.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn object_specifiers(&mut self) -> Result<DeclSpecs, Error> {
        let specs = self.declaration_specifiers()?;

        if specs.is_inline {
            return Err(self.error_at_next(InvalidInline));
        }
        if let Some(token) = specs.noreturn {
            return Err(error_at(token.loc, InvalidNoReturn));
        }
        if let Some(token) = specs.thread_local {
            return Err(error_at(token.loc, InvalidThreadLocal));
        }

        Ok(specs)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn declaration_specifiers(&mut self) -> Result<DeclSpecs, Error> {
        let mut type_specs: Vec<Tag> = vec![];
        let mut storage_classes: Vec<StorageClass> = vec![];
        // A struct, union, enum or typedef, which can't be combined with others.
        let mut complete_spec: Option<AstId> = None;
        let mut is_typedef = false;
        // Whether the type is used elsewhere, without these qualifiers.
        let mut is_shared = false;
        let mut qualifiers = 0;
        let mut is_inline = false;
        let mut noreturn = None;
        let mut attributes = Attributes::default();
        let mut attributes_at = None;
        let mut alignment = None;
        let mut thread_local = None;
        let mut declares_type = false;
        let mut nr_specifiers = 0;

        loop {
            let tag = self.next_tag();

            if is_type_spec(tag) {
                let is_tagged =
                    matches!(tag, Tag::Enum | Tag::Struct | Tag::Union);

                if complete_spec.is_some()
                    || (is_tagged && !type_specs.is_empty())
                {
                    return Err(self.error_at_next(InvalidTypeSpecifier));
                }

                if tag == Tag::Enum {
                    complete_spec = Some(self.enum_specifier()?);
                    // Only a definition declares anything.
                    declares_type = matches!(
                        self.state.tokens[0],
                        Some(token) if token.tag == Tag::RightBrace
                    );
                } else if is_tagged {
                    let type_spec =
                        self.struct_specifier(nr_specifiers == 0)?;
                    declares_type = matches!(
                        self.arena[type_spec].kind,
                        AstKind::Struct { tag: Some(_), .. }
                    );
                    complete_spec = Some(type_spec);
                } else {
                    type_specs.push(tag);
                    self.advance()?;
                }
            } else if type_specs.is_empty()
                && complete_spec.is_none()
                && let Some(type_spec) = self.typedef_at(1)
            {
                self.advance()?;
                complete_spec = Some(type_spec);
                is_typedef = true;
                is_shared = true;
            } else if self.is_atomic_specifier() {
                if !type_specs.is_empty() || complete_spec.is_some() {
                    return Err(self.error_at_next(InvalidTypeSpecifier));
                }
                complete_spec = Some(self.atomic_specifier()?);
                qualifiers |= ATOMIC;
                is_shared = true;
            } else if let Some(qualifier) = self.type_qualifier()? {
                qualifiers |= qualifier;
            } else if let Some(storage_class) = storage_class_of(tag) {
                self.advance()?;
                storage_classes.push(storage_class);
            } else if thread_local.is_none() && accept!(self, Tag::ThreadLocal)
            {
                thread_local = self.state.tokens[0];
            } else if accept!(self, Tag::Inline) {
                is_inline = true;
            } else if accept!(self, Tag::NoReturn) {
                noreturn = self.state.tokens[0];
            } else if peek!(self, Tag::AlignAs) {
                let asked = self.align_as()?;
                alignment = Some(asked.stricter(alignment));
            } else if peek!(self, Tag::Attribute) {
                attributes_at = self.state.tokens[1];
                attributes.merge(self.attributes()?);
            } else {
                break;
            }

            nr_specifiers += (tag != Tag::Attribute) as usize;
        }

        if type_specs.is_empty() && complete_spec.is_none() {
            return Err(self.error_at_next(InvalidTypeSpecifier));
        }

        let type_spec = match complete_spec {
            Some(type_spec) => type_spec,
            None => self.normalise_type_spec(&type_specs)?,
        };
        let type_spec = self.qualified(type_spec, qualifiers, is_shared)?;

        if let Some(token) = attributes_at {
            if attributes.is_packed {
                return Err(error_at(
                    token.loc,
                    UnsupportedAttribute("packed".to_string()),
                ));
            }
            if attributes.alignment > 0 {
                let asked = Alignment {
                    value: attributes.alignment,
                    is_alignas: false,
                    token,
                };
                alignment = Some(asked.stricter(alignment));
            }
        }

        if storage_classes.len() > 1 {
            return Err(error(InvalidStorageClass));
        }

        Ok(DeclSpecs {
            type_spec,
            storage_class: storage_classes.first().copied(),
            is_inline,
            is_noinline: attributes.is_noinline,
            noreturn,
            is_typedef,
            alignment,
            thread_local,
            declares_type,
            has_one_specifier: nr_specifiers == 1,
        })
    }

    // What's wrong when the next token isn't one which could be here.
    fn unexpected(&self) -> Error {
        self.error_at_next(match self.state.tokens[1] {
            Some(token) => ExpectedTokButGot(token.tag.to_string()),
            None => UnexpectedEof,
        })
    }

    fn error_at_next(&self, class: ParsingError) -> Error {
        Self::error_at_token(self.state.tokens[1], class)
    }

    // There isn't a token to point at if the file ends too early.
    fn error_at_token(token: Option<Token>, class: ParsingError) -> Error {
        match token {
            Some(token) => error_at(token.loc, class),
            None => error(class),
        }
    }

    // The name of a struct, union or enum, which its definition doesn't need.
    fn optional_tag(&mut self) -> Result<Option<Token>, Error> {
        if peek!(self, Tag::LeftBrace) {
            return Ok(None);
        }

        expect!(self, Tag::Identifier);
        Ok(self.state.tokens[0])
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn struct_specifier(&mut self, is_first: bool) -> Result<AstId, Error> {
        let kind = if accept!(self, Tag::Union) {
            StructKind::Union
        } else {
            expect!(self, Tag::Struct);
            StructKind::Struct
        };
        let mut attributes = self.attributes()?;

        let tag = self.optional_tag()?;

        let is_definition = peek!(self, Tag::LeftBrace);
        let scope = self.state.scope;

        // A definition, or a declaration of only the tag, always declares the tag in this
        // scope. Otherwise it refers to the one in scope, if there is one.
        let def = match &tag {
            Some(tag) => {
                let name = tag.as_str(self.buf);
                let visible = if is_definition
                    || (is_first && peek!(self, Tag::Semicolon))
                {
                    None
                } else {
                    self.symtab.get_tag(scope, name)
                };
                let def = match visible {
                    Some(TagDef::Struct(def)) => Some(def),
                    Some(TagDef::Enum(_)) => None,
                    None => self.symtab.declare_struct_tag(scope, name, kind),
                };
                let def = def.filter(|def| def.kind == kind);
                def.ok_or(error_at(
                    tag.loc,
                    TypeCheckingError::TagKindMismatch,
                ))?
            }
            None => StructRef::new(StructType::new(None, kind)),
        };

        let members = if is_definition {
            let members = self.member_list()?;
            let end = self.state.tokens[0].unwrap().loc.start;
            attributes.merge(self.attributes()?);

            if def.member_nodes.get().is_some()
                && let Some(tag) = &tag
            {
                return Err(error_at(
                    tag.loc,
                    TypeCheckingError::TagRedefinition,
                ));
            }
            complete_struct(
                &mut self.arena,
                self.symtab,
                &def,
                &members,
                attributes,
                self.packing.limit_at(end),
            )?;
            // A struct with a mistake in it stays incomplete.
            let nodes: Vec<AstId> = members.iter().map(|m| m.node).collect();
            def.member_nodes.get_or_init(|| nodes.clone());
            Some(nodes)
        } else {
            None
        };

        Ok(self.alloc(AstKind::Struct {
            tag,
            def,
            members,
            alignment: 0,
        }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn enum_specifier(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::Enum);
        self.ignored_attributes()?;

        let tag = self.optional_tag()?;
        let scope = self.state.scope;

        let ty = if peek!(self, Tag::LeftBrace) {
            let enumerators = self.enumerator_list()?;
            let ty = enum_type(EnumType {
                tag: tag.map(|tag| tag.to_string(self.buf)),
                enumerators,
            });
            self.symtab.enums.push((scope, ty.clone()));

            if let Some(tag) = &tag {
                let name = tag.as_str(self.buf);
                if !self.symtab.declare_enum_tag(scope, name, &ty) {
                    return Err(error_at(
                        tag.loc,
                        EnumRedefinition(name.to_string()),
                    ));
                }
            }

            ty
        } else {
            let tag = tag.unwrap();
            let name = tag.as_str(self.buf);
            match self.symtab.get_tag(scope, name) {
                Some(TagDef::Enum(ty)) => ty,
                Some(TagDef::Struct(_)) => {
                    return Err(error_at(
                        tag.loc,
                        TypeCheckingError::TagKindMismatch,
                    ));
                }
                None => {
                    return Err(error_at(
                        tag.loc,
                        UndefinedEnum(name.to_string()),
                    ));
                }
            }
        };

        Ok(self.alloc_typed(AstKind::BasicType, ty))
    }

    // Returns the name and value of each enumerator.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn enumerator_list(&mut self) -> Result<Vec<(String, i128)>, Error> {
        let mut enumerators = Vec::new();
        let mut nodes = Vec::new();
        let mut too_large = None;
        let mut value: i128 = 0;

        expect!(self, Tag::LeftBrace);

        if peek!(self, Tag::RightBrace) {
            return Err(self.error_at_next(EmptyEnumeratorList));
        }

        while !accept!(self, Tag::RightBrace) {
            let token = expect!(self, Tag::Identifier);
            let name = token.as_str(self.buf);
            self.ignored_attributes()?;

            if accept!(self, Tag::Assign) {
                let expr = self.assignment_expr()?;
                value = self.full_constant_value(expr, &token)?;
            }

            if i32::try_from(value).is_err() {
                too_large.get_or_insert(token);
            }
            enumerators.push((name.to_string(), value));

            // Until the end of the list, each has a type which suits its value.
            let Some(ty) = enumerator_type(value, value) else {
                return Err(error_at(
                    token.loc,
                    EnumeratorTooLarge(name.to_string()),
                ));
            };
            let node = self.alloc_typed(integer_constant(value, &ty), ty);
            self.declare(token, SymKind::Enumerator, None, Some(node))?;
            nodes.push((node, value));
            value += 1;

            if !peek!(self, Tag::RightBrace) {
                expect!(self, Tag::Comma);
            }
        }

        // If they don't all fit in an int, they all have the type of the enum.
        if let Some(token) = too_large {
            let name = token.as_str(self.buf).to_string();
            if self.standard < Standard::C23 {
                self.warn_at(
                    Some(token),
                    SemanticError::EnumeratorOutOfRange(name.clone()),
                );
            }
            let Some(ty) = enum_range_type(&enumerators) else {
                return Err(error_at(token.loc, EnumeratorTooLarge(name)));
            };
            for (node, value) in nodes {
                self.arena[node].kind = integer_constant(value, &ty);
                self.arena[node].ty = ty.clone();
            }
        }

        Ok(enumerators)
    }

    // The value of an integer constant expression. Errors are reported at the
    // given token.
    fn constant(&mut self, token: &Token) -> Result<i64, Error> {
        let expr = self.assignment_expr()?;
        self.constant_value(expr, token)
    }

    fn warn_not_standard(&mut self, expr: AstId) {
        let class = SemanticError::NotAnIntegerConstant.into();
        let warning = self.arena.node_error(expr, class);
        self.arena.warnings.push(warning);
    }

    // The expression after a case. What's wrong with one is reported later.
    fn case_value(&mut self) -> Result<AstId, Error> {
        let start = self.snapshot();
        let expr = self.assignment_expr()?;
        let evaluated = eval_while_parsing(&mut self.arena, self.symtab, expr);

        if let Ok(is_standard) = evaluated
            && const_int_value(&self.arena, expr).is_some()
        {
            if !is_standard && is_int_type(&self.arena[expr].ty) {
                self.warn_not_standard(expr);
            }
            return Ok(expr);
        }

        // Trying to evaluate it has changed it.
        self.restore_state(start);
        self.assignment_expr()
    }

    fn constant_value(
        &mut self,
        expr: AstId,
        token: &Token,
    ) -> Result<i64, Error> {
        let value = self.full_constant_value(expr, token)?;
        Ok(value.min(i64::MAX as i128) as i64)
    }

    fn full_constant_value(
        &mut self,
        expr: AstId,
        token: &Token,
    ) -> Result<i128, Error> {
        let is_standard =
            eval_while_parsing(&mut self.arena, self.symtab, expr)?;

        if is_int_type(&self.arena[expr].ty)
            && let Some(value) = const_int_value(&self.arena, expr)
        {
            if !is_standard {
                self.warn_not_standard(expr);
            }
            return Ok(value);
        }

        Err(error_at(token.loc, SemanticError::NotAConstExpression))
    }

    // Most attributes only affect warnings and optimisation, so are ignored.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn attributes(&mut self) -> Result<Attributes, Error> {
        let mut attributes = Attributes::default();

        while accept!(self, Tag::Attribute) {
            expect!(self, Tag::LeftParen);
            expect!(self, Tag::LeftParen);

            while !accept!(self, Tag::RightParen) {
                if accept!(self, Tag::Comma) {
                    continue;
                }

                let name = self.state.tokens[1].ok_or(error(UnexpectedEof))?;
                self.advance()?;

                let name_str = attribute_name(name.as_str(self.buf));
                match name_str {
                    "packed" => attributes.is_packed = true,
                    "noinline" => attributes.is_noinline = true,
                    "aligned" => {
                        let alignment = self.alignment(&name)?;
                        attributes.alignment =
                            attributes.alignment.max(alignment);
                    }
                    _ if UNSUPPORTED_ATTRIBUTES.contains(&name_str) => {
                        return Err(error_at(
                            name.loc,
                            UnsupportedAttribute(name_str.to_string()),
                        ));
                    }
                    _ => self.skip_attribute_args()?,
                }
            }

            expect!(self, Tag::RightParen);
        }

        Ok(attributes)
    }

    // Attributes where there's nothing that has a layout for them to change.
    fn ignored_attributes(&mut self) -> Result<(), Error> {
        let token = self.state.tokens[1];
        let attributes = self.attributes()?;

        let name = if attributes.is_packed {
            "packed"
        } else if attributes.alignment > 0 {
            "aligned"
        } else {
            return Ok(());
        };

        Err(error_at(
            token.unwrap().loc,
            UnsupportedAttribute(name.to_string()),
        ))
    }

    // This only stops gcc from warning about what comes after it.
    fn skip_extension(&mut self) -> Result<(), Error> {
        while accept!(self, Tag::Extension) {}
        Ok(())
    }

    // Reads an _Alignas, which is given either a number or a type.
    fn align_as(&mut self) -> Result<Alignment, Error> {
        let token = self.state.tokens[1].unwrap();
        expect!(self, Tag::AlignAs);
        let is_type_name = self.is_type_after(2);
        expect!(self, Tag::LeftParen);

        let value = if is_type_name {
            let type_spec = self.type_name()?;
            self.natural_alignment(type_spec, &token)?
        } else {
            self.constant(&token)?
        };
        expect!(self, Tag::RightParen);

        // Zero asks for nothing.
        let value = if value == 0 {
            0
        } else {
            Self::checked_alignment(value, &token)?
        };

        Ok(Alignment {
            value,
            is_alignas: true,
            token,
        })
    }

    fn alignment(&mut self, name: &Token) -> Result<usize, Error> {
        if !accept!(self, Tag::LeftParen) {
            return Ok(DEFAULT_ALIGNMENT);
        }

        let alignment = self.constant(name)?;
        expect!(self, Tag::RightParen);

        Self::checked_alignment(alignment, name)
    }

    fn checked_alignment(alignment: i64, name: &Token) -> Result<usize, Error> {
        if (1..=MAX_ALIGNMENT).contains(&alignment)
            && alignment.count_ones() == 1
        {
            Ok(alignment as usize)
        } else {
            Err(error_at(name.loc, UnsupportedAlignment))
        }
    }

    fn skip_attribute_args(&mut self) -> Result<(), Error> {
        let mut depth = 0;

        while depth > 0 || peek!(self, Tag::LeftParen) {
            if accept!(self, Tag::LeftParen) {
                depth += 1;
            } else if accept!(self, Tag::RightParen) {
                depth -= 1;
            } else if self.eof() {
                return Err(error(UnexpectedEof));
            } else {
                self.advance()?;
            }
        }

        Ok(())
    }

    fn forbid_inlining(&mut self, decl: AstId) {
        if let AstKind::Function { sym: Some(sym), .. } = self.arena[decl].kind
        {
            self.symtab[sym].is_noinline = true;
        }
    }

    // Reads the attributes of something other than a struct or its members.
    fn declaration_attributes(&mut self, decl: AstId) -> Result<(), Error> {
        let token = self.state.tokens[1].unwrap();
        let attributes = self.attributes()?;
        if attributes.is_noinline {
            self.forbid_inlining(decl);
        }

        let type_spec = match &self.arena[decl].kind {
            AstKind::Variable { sym, .. } => {
                self.align_symbol(*sym, attributes.alignment);
                return Ok(());
            }
            AstKind::Typedef {
                name,
                type_spec,
                previous,
            } => {
                let (name, type_spec) = (*name, *type_spec);
                if self.is_struct(type_spec) {
                    // If it's repeated, the strictest of them is used.
                    let previous = previous.map_or(0, |id| self.asked_for(id));
                    let alignment = attributes.alignment.max(previous);
                    self.align_typedef(name, type_spec, alignment);
                    return Ok(());
                }
                type_spec
            }
            _ => decl,
        };

        self.expect_natural(type_spec, attributes.alignment, &token)
    }

    // The alignment which a typedef of a struct asked for, or zero.
    fn asked_for(&self, type_spec: AstId) -> usize {
        match self.arena[type_spec].kind {
            AstKind::Struct { alignment, .. } => alignment,
            _ => 0,
        }
    }

    // Gives an alignment to what a typedef of a struct stands for. The struct can
    // have other names, which this doesn't change.
    fn align_typedef(
        &mut self,
        name: Token,
        type_spec: AstId,
        new_alignment: usize,
    ) {
        let name = name.as_str(self.buf);
        let sym = self.symtab.current_scope_decl(self.state.scope, name);
        let Some(sym) = sym.filter(|_| new_alignment > 0) else {
            return;
        };

        let node = self.arena.alloc_clone(type_spec);
        self.arena[node].ty = undefined_type();
        if let AstKind::Struct {
            members, alignment, ..
        } = &mut self.arena[node].kind
        {
            *members = None;
            *alignment = new_alignment;
        }
        self.symtab[sym].node = Some(node);
    }

    // The only alignment which can be asked for is what the type already has.
    fn expect_natural(
        &mut self,
        type_spec: AstId,
        alignment: usize,
        token: &Token,
    ) -> Result<(), Error> {
        if alignment > 1
            && self.natural_alignment(type_spec, token)? < alignment as i64
        {
            Err(error_at(token.loc, UnsupportedAlignment))
        } else {
            Ok(())
        }
    }

    fn natural_alignment(
        &mut self,
        type_spec: AstId,
        token: &Token,
    ) -> Result<i64, Error> {
        let natural = self.alloc(AstKind::AlignOf {
            type_spec,
            alignment: 0,
        });
        self.constant_value(natural, token)
    }

    // Finds what a variable or member has to be aligned to, or zero if that's
    // only up to its type.
    fn object_alignment(
        &mut self,
        type_spec: AstId,
        specs: &DeclSpecs,
    ) -> Result<usize, Error> {
        let Some(alignment) = &specs.alignment else {
            return Ok(0);
        };

        if alignment.is_alignas && alignment.value > 0 {
            // The type might not be complete yet, and need no more than this
            // so far.
            let ty =
                type_while_parsing(&mut self.arena, self.symtab, type_spec)?;

            if alignment_of(&ty) > alignment.value {
                return Err(error_at(alignment.token.loc, AlignmentTooSmall));
            }
        }

        Ok(alignment.value)
    }

    fn expect_no_alignment(&mut self, specs: &DeclSpecs) -> Result<(), Error> {
        match &specs.alignment {
            None => Ok(()),
            Some(alignment) if alignment.is_alignas => {
                Err(error_at(alignment.token.loc, MisplacedAlignment))
            }
            Some(alignment) => self.expect_natural(
                specs.type_spec,
                alignment.value,
                &alignment.token,
            ),
        }
    }

    fn align_declaration(
        &mut self,
        decl: AstId,
        specs: &DeclSpecs,
    ) -> Result<(), Error> {
        if let AstKind::Variable { sym, type_spec, .. } = self.arena[decl].kind
            && specs.storage_class != Some(StorageClass::Register)
        {
            let alignment = self.object_alignment(type_spec, specs)?;
            self.align_symbol(sym, alignment);
            Ok(())
        } else {
            self.expect_no_alignment(specs)
        }
    }

    fn set_thread_local(
        &mut self,
        decl: AstId,
        specs: &DeclSpecs,
    ) -> Result<(), Error> {
        let is_variable =
            matches!(self.arena[decl].kind, AstKind::Variable { .. });
        let is_static = match specs.storage_class {
            Some(StorageClass::Static | StorageClass::Extern) => true,
            None => !self.symtab.has_parent(self.state.scope),
            _ => false,
        };

        if let Some(token) = specs.thread_local
            && !(is_variable && is_static)
        {
            return Err(error_at(token.loc, InvalidThreadLocal));
        }

        if let AstKind::Variable {
            name,
            sym: Some(sym),
            ..
        } = self.arena[decl].kind
        {
            let is_thread_local = specs.thread_local.is_some();
            self.symtab.set_thread_local(sym, is_thread_local, name)?;
        }

        Ok(())
    }

    fn align_symbol(&mut self, sym: Option<SymId>, alignment: usize) {
        if let Some(sym) = sym {
            let sym = &mut self.symtab[sym];
            sym.alignment = sym.alignment.max(alignment);
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn member_list(&mut self) -> Result<Vec<MemberDecl>, Error> {
        let mut members: Vec<MemberDecl> = Vec::new();

        expect!(self, Tag::LeftBrace);

        if peek!(self, Tag::RightBrace) {
            return Err(self.error_at_next(EmptyMemberList));
        }

        let mut is_valid = true;
        while !accept!(self, Tag::RightBrace) {
            let start = self.start();
            if let Err(e) = self.member_declaration(&mut members) {
                self.recover(e, &start)?;
                is_valid = false;
            }
        }

        // There might only have been assertions.
        if members.is_empty() && is_valid {
            return Err(self.error_at_next(EmptyMemberList));
        }

        Ok(members)
    }

    // Reads one or more members of the same type.
    fn member_declaration(
        &mut self,
        members: &mut Vec<MemberDecl>,
    ) -> Result<(), Error> {
        self.skip_extension()?;
        if peek!(self, Tag::StaticAssert) {
            return self.static_assert();
        }

        let specs = self.object_specifiers()?;
        let type_spec = specs.type_spec;

        if specs.storage_class.is_some() {
            return Err(self.error_at_next(InvalidStorageClass));
        }

        if self.is_anonymous_member(&specs) {
            expect!(self, Tag::Semicolon);
            let alignment = self.object_alignment(type_spec, &specs)?;
            members.push(MemberDecl {
                node: type_spec,
                attributes: Attributes {
                    alignment,
                    ..Attributes::default()
                },
            });
            return Ok(());
        }

        loop {
            let member = if peek!(self, Tag::Colon) {
                None
            } else {
                Some(self.member_declarator(type_spec)?)
            };

            let node = if accept!(self, Tag::Colon) {
                if specs.alignment.is_some_and(|a| a.is_alignas) {
                    self.expect_no_alignment(&specs)?;
                }
                self.bit_field(type_spec, member)?
            } else {
                member.unwrap()
            };
            let mut attributes = self.attributes()?;
            let member_type_spec = self.arena.type_spec_of_member(node);
            attributes.merge(Attributes {
                alignment: self.object_alignment(member_type_spec, &specs)?,
                ..Attributes::default()
            });
            members.push(MemberDecl { node, attributes });

            if !accept!(self, Tag::Comma) {
                break;
            }
        }

        expect!(self, Tag::Semicolon);

        Ok(())
    }

    // Whether these are all there is of a member, which is a struct or union
    // with neither a tag nor a name. The name of a type doesn't declare one.
    fn is_anonymous_member(&self, specs: &DeclSpecs) -> bool {
        peek!(self, Tag::Semicolon)
            && !specs.is_typedef
            && matches!(
                &self.arena[specs.type_spec].kind,
                AstKind::Struct { tag: None, .. }
            )
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn member_declarator(&mut self, type_spec: AstId) -> Result<AstId, Error> {
        let scope = self.state.scope;
        let without_symbols = self.state.without_symbols;

        // Members aren't symbols, so the declarator mustn't declare any.
        self.state.without_symbols = true;
        let decl = self.declarator(type_spec, Declares::Member);

        self.state.scope = scope;
        self.state.without_symbols = without_symbols;

        let decl = decl?;
        if matches!(&self.arena[decl].kind, AstKind::Variable { .. }) {
            Ok(decl)
        } else {
            Err(self.error_at_next(InvalidMemberDeclarator))
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn bit_field(
        &mut self,
        mut type_spec: AstId,
        member: Option<AstId>,
    ) -> Result<AstId, Error> {
        let token = self.state.tokens[0].unwrap();
        let mut name = None;

        if let Some(member) = member
            && let AstKind::Variable {
                name: member_name,
                type_spec: member_type_spec,
                ..
            } = &self.arena[member].kind
        {
            name = Some(*member_name);
            type_spec = *member_type_spec;
        }

        // Only an unnamed one can have no width.
        let min_width = name.is_some() as i64;
        let width = self.constant(&token)?;
        if width < min_width {
            return Err(error_at(token.loc, InvalidBitFieldWidth));
        }

        Ok(self.alloc(AstKind::BitField {
            name,
            type_spec,
            width: width as usize,
        }))
    }

    // The parameters, and whether they're followed by an ellipsis.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn parameter_list(&mut self) -> Result<ParameterList, Error> {
        let mut params: Vec<AstId> = vec![];
        let mut is_variadic = false;
        expect!(self, Tag::LeftParen);

        if self.standard < Standard::C23 {
            if accept!(self, Tag::RightParen) {
                return Ok(ParameterList::default());
            }
            if self.is_identifier_list() {
                return self.identifier_list();
            }
        }

        if peek!(self, Tag::Void) && peek2!(self, Tag::RightParen) {
            self.advance()?;
        }
        let start = self.state.tokens[1];
        let mut is_register = false;
        while !accept!(self, Tag::RightParen) {
            if !params.is_empty() {
                expect!(self, Tag::Comma);
                if accept!(self, Tag::Ellipsis) {
                    is_variadic = true;
                    expect!(self, Tag::RightParen);
                    break;
                }
            }
            let specs = self.parameter_specifiers()?;
            is_register = specs.storage_class.is_some();
            params.push(self.parameter(&specs)?);
        }

        // The void can also come from a typedef.
        if let [param] = params[..]
            && !is_variadic
            && self.is_void(param)
        {
            if is_register || self.arena[param].qualifiers != 0 {
                return Err(Self::error_at_token(start, QualifiedVoidParam));
            }
            params.clear();
        }

        Ok(ParameterList {
            params,
            is_variadic,
            has_prototype: true,
        })
    }

    // Whether the parameters are only given as names.
    fn is_identifier_list(&self) -> bool {
        peek!(self, Tag::Identifier)
            && (peek2!(self, Tag::Comma) || peek2!(self, Tag::RightParen))
            && self.typedef_at(1).is_none()
    }

    fn identifier_list(&mut self) -> Result<ParameterList, Error> {
        let mut params = vec![];

        loop {
            let name = expect!(self, Tag::Identifier);
            // The type is replaced once it's known.
            let type_spec =
                self.alloc_typed(AstKind::BasicType, int_type(true));
            params.push(self.alloc(AstKind::Parameter {
                name,
                sym: None,
                type_spec,
            }));

            if !accept!(self, Tag::Comma) {
                break;
            }
        }

        expect!(self, Tag::RightParen);
        Ok(ParameterList {
            params,
            ..Default::default()
        })
    }

    fn parameter(&mut self, specs: &DeclSpecs) -> Result<AstId, Error> {
        let declares = Declares::Parameter(specs.storage_class);
        let param = self.declarator(specs.type_spec, declares)?;
        self.ignored_attributes()?;
        Ok(param)
    }

    fn parameter_specifiers(&mut self) -> Result<DeclSpecs, Error> {
        let specs = self.object_specifiers()?;

        if !matches!(specs.storage_class, None | Some(StorageClass::Register)) {
            return Err(error(InvalidStorageClass));
        }

        self.expect_no_alignment(&specs)?;
        Ok(specs)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn function(
        &mut self,
        type_spec: AstId,
        declares: Declares,
        name: Option<Token>,
    ) -> Result<AstId, Error> {
        // The parameters are also in scope in the body, which goes back to this
        // scope using that of the function's node.
        self.open_scope(ScopeKind::Function);
        let scope = self.state.scope;
        // The length of an array can use the parameters before it, even if this
        // is for a member of a struct.
        let without_symbols =
            std::mem::replace(&mut self.state.without_symbols, false);
        let in_parameters =
            std::mem::replace(&mut self.state.in_parameters, true);
        let list = self.parameter_list();
        self.state.in_parameters = in_parameters;
        self.state.without_symbols = without_symbols;
        let ParameterList {
            params,
            is_variadic,
            has_prototype,
        } = list?;
        self.close_scope();
        let is_typedef = declares == Declares::TYPEDEF;
        let is_param = declares.is_parameter();
        // Neither of those declares a function.
        let fn_name = name.filter(|_| !is_typedef && !is_param);

        let sym = match fn_name {
            Some(name) => self.declare(
                name,
                SymKind::Function,
                declares.storage_class(),
                None,
            )?,
            None => None,
        };

        self.state.scope = scope;
        let decl = self.alloc(AstKind::Function {
            name: fn_name,
            sym,
            params,
            is_variadic,
            has_prototype,
            block: None,
            type_spec,
        });

        self.close_scope();

        if is_typedef && let Some(name) = name {
            return self.typedef(decl, name);
        }

        if is_param && let Some(name) = name {
            return self.function_parameter(decl, declares, name);
        }

        if let Some(sym) = sym {
            self.symtab[sym].node = Some(decl);
        }

        Ok(decl)
    }

    // A parameter declared as a function is a pointer to one.
    fn function_parameter(
        &mut self,
        type_spec: AstId,
        declares: Declares,
        name: Token,
    ) -> Result<AstId, Error> {
        let pointer = self.alloc(AstKind::Pointer {
            base_type_spec: type_spec,
        });
        self.variable(pointer, declares, name)
    }

    fn determine_definition_type(
        &self,
        storage_class: Option<StorageClass>,
    ) -> Option<Definition> {
        match storage_class {
            _ if peek!(self, Tag::Assign) => Some(Definition::Concrete),
            Some(StorageClass::Static) => Some(Definition::Tentative),
            Some(StorageClass::Extern) => None,
            _ if self.symtab.has_parent(self.state.scope) => None,
            _ => Some(Definition::Tentative),
        }
    }

    fn peek_designator(&self) -> bool {
        peek!(self, Tag::Dot | Tag::LeftBracket)
    }

    // The index of the member which a name belongs to, and whether that's an
    // anonymous struct or union with the named one somewhere inside it.
    fn member_index(
        &self,
        def: &StructRef,
        name: &Token,
    ) -> Option<(usize, bool)> {
        self.named_members(def).enumerate().find_map(
            |(idx, member)| match &self.arena[member].kind {
                AstKind::Struct { def, .. } => {
                    self.member_index(def, name).map(|_| (idx, true))
                }
                AstKind::Variable {
                    name: member_name, ..
                }
                | AstKind::BitField {
                    name: Some(member_name),
                    ..
                } if member_name.as_str(self.buf) == name.as_str(self.buf) => {
                    Some((idx, false))
                }
                _ => None,
            },
        )
    }

    // The index of the element or member which a designator refers to.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn designator(&mut self, type_spec: AstId) -> Result<usize, Error> {
        match &self.arena[type_spec].kind {
            AstKind::Array { .. } if peek!(self, Tag::LeftBracket) => {
                let token = expect!(self, Tag::LeftBracket);
                let index = self.constant(&token)?;
                expect!(self, Tag::RightBracket);

                let len = self.max_initialisers(type_spec)?;
                usize::try_from(index)
                    .ok()
                    .filter(|index| len.is_none_or(|len| *index < len))
                    .ok_or(error_at(token.loc, DesignatorOutOfRange))
            }
            AstKind::Struct { def, .. } if peek!(self, Tag::Dot) => {
                let def = def.clone();
                if def.member_nodes.get().is_none() {
                    return Err(self.error_at_next(InitialisingIncompleteType));
                }

                let start = self.snapshot();
                expect!(self, Tag::Dot);
                let name = expect!(self, Tag::Identifier);

                let Some((index, is_anonymous)) =
                    self.member_index(&def, &name)
                else {
                    return Err(error_at(
                        name.loc,
                        TypeCheckingError::NoSuchMember(
                            name.to_string(self.buf),
                        ),
                    ));
                };

                // The same name is then looked for in the anonymous one.
                if is_anonymous {
                    self.restore_state(start);
                }
                Ok(index)
            }
            _ => Err(self.error_at_next(InvalidDesignator)),
        }
    }

    // What an initialiser for only part of an aggregate adds to, if there has
    // already been one for it.
    fn partial_initialiser(
        &mut self,
        existing: AstId,
        type_spec: AstId,
    ) -> Result<AstId, Error> {
        let (encoding, bytes) = match &self.arena[existing].kind {
            AstKind::CompoundInitialiser(_) => return Ok(existing),
            AstKind::Initialiser {
                value: Some(value), ..
            } if let AstKind::ConstString(encoding, bytes) =
                &self.arena[*value].kind =>
            {
                (*encoding, bytes.clone())
            }
            // The rest of the expression's value is still used.
            _ => {
                let rest = Rest::Value(existing);
                let ci = CompoundInitialiser::new(type_spec, rest);
                return Ok(self.alloc(AstKind::CompoundInitialiser(ci)));
            }
        };

        // Each character of a string can be replaced.
        let size = encoding.size();
        let len = self
            .max_initialisers(type_spec)?
            .unwrap_or(bytes.len() / size);
        let elem_type_spec = self.elem_type_spec(type_spec, 0);
        let mut initialisers = Vec::new();
        for (index, elem) in bytes.chunks(size).take(len).enumerate() {
            let mut value = [0; 4];
            value[..size].copy_from_slice(elem);
            let value = AstKind::ConstInt(i32::from_le_bytes(value));
            let char = self.alloc_typed(value, int_type(true));
            let value = self.alloc(AstKind::Initialiser {
                type_spec: elem_type_spec,
                value: Some(char),
            });
            initialisers.push(ElementInitialiser { index, value });
        }

        Ok(
            self.alloc(AstKind::CompoundInitialiser(CompoundInitialiser {
                initialisers,
                ..CompoundInitialiser::new(type_spec, Rest::Zero)
            })),
        )
    }

    // Initialises an element, which is the given one unless there's a
    // designator. Returns the index of the one which comes after it.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn element_initialiser(
        &mut self,
        ci: &mut CompoundInitialiser,
        next: usize,
    ) -> Result<usize, Error> {
        let type_spec = ci.type_spec;
        let is_designated = self.peek_designator();

        let index = if is_designated {
            self.designator(type_spec)?
        } else {
            next
        };

        let max = self.max_initialisers(type_spec)?;
        if !is_designated && max.is_some_and(|max| index >= max) {
            let is_incomplete = matches!(
                &self.arena[type_spec].kind,
                AstKind::Struct { def, .. }
                    if def.member_nodes.get().is_none()
            );
            return Err(error(if is_incomplete {
                InitialisingIncompleteType
            } else {
                ExcessElementsInInitialiser
            }));
        }

        // Only one member of a union can be initialised.
        let is_union = matches!(
            &self.arena[type_spec].kind,
            AstKind::Struct { def, .. } if def.is_union()
        );
        if is_union {
            let others = ci.initialisers.extract_if(.., |e| e.index != index);
            ci.overridden.extend(others.map(|elem| elem.value));
        }

        let elem_type_spec = self.elem_type_spec(type_spec, index);

        let is_aggregate = self.is_aggregate(elem_type_spec);
        let existing = ci.get(index);
        let elem = match existing {
            Some(existing) if is_aggregate => {
                self.partial_initialiser(existing, elem_type_spec)?
            }
            None if is_aggregate && ci.rest != Rest::Zero => {
                let ci = CompoundInitialiser::new(elem_type_spec, Rest::Kept);
                self.alloc(AstKind::CompoundInitialiser(ci))
            }
            _ => self.build_initialiser_for(elem_type_spec),
        };
        // An expression could replace all of it.
        let replaced = existing.map(|existing| {
            if is_aggregate {
                self.arena.alloc_clone(elem)
            } else {
                existing
            }
        });
        ci.set(index, elem);

        if is_designated && self.peek_designator() {
            if !self.is_aggregate(elem_type_spec) {
                return Err(self.error_at_next(InvalidDesignator));
            }
            self.aggregate_initialiser(elem)?;
        } else {
            if is_designated {
                expect!(self, Tag::Assign);
            }
            self.initialiser(elem, elem_type_spec)?;
        }

        let is_compound =
            matches!(self.arena[elem].kind, AstKind::CompoundInitialiser(_));
        if !(is_compound && is_aggregate) {
            ci.overridden.extend(replaced);
        }

        Ok(if is_union { 1 } else { index + 1 })
    }

    fn compound_initialiser(&self, initialiser: AstId) -> CompoundInitialiser {
        match &self.arena[initialiser].kind {
            AstKind::CompoundInitialiser(ci) => ci.clone(),
            _ => unreachable!(),
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn aggregate_initialiser_braced(
        &mut self,
        initialiser: AstId,
    ) -> Result<(), Error> {
        let mut ci = self.compound_initialiser(initialiser);
        // This replaces all of whatever there was before.
        ci.clear();

        expect!(self, Tag::LeftBrace);

        if peek!(self, Tag::RightBrace) {
            // It doesn't say how long an array is.
            if self.has_no_length(ci.type_spec) {
                return Err(error(EmptyInitialiserList));
            }
            self.expect_c23("an empty initialiser", self.state.tokens[1])?;
        }

        let mut next = 0;
        while !peek!(self, Tag::RightBrace) {
            next = self.element_initialiser(&mut ci, next)?;

            if !accept!(self, Tag::Comma) {
                break;
            }
        }

        expect!(self, Tag::RightBrace);

        let len = ci.initialisers.last().map_or(0, |elem| elem.index + 1);
        self.set_length(ci.type_spec, len);

        self.arena[initialiser].kind = AstKind::CompoundInitialiser(ci);

        Ok(())
    }

    // One without braces of its own, which the enclosing list carries on from.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn aggregate_initialiser(
        &mut self,
        initialiser: AstId,
    ) -> Result<(), Error> {
        let mut ci = self.compound_initialiser(initialiser);
        let max = self.max_initialisers(ci.type_spec)?;

        let mut next = 0;
        loop {
            next = self.element_initialiser(&mut ci, next)?;

            // A designator is always for something in the enclosing list.
            let is_last = max.is_some_and(|max| next >= max)
                || !peek!(self, Tag::Comma)
                || peek2!(self, Tag::RightBrace | Tag::Dot | Tag::LeftBracket);
            if is_last {
                break;
            }
            expect!(self, Tag::Comma);
        }

        self.arena[initialiser].kind = AstKind::CompoundInitialiser(ci);

        Ok(())
    }

    // The type of an array's elements, if some kind of string could initialise it.
    fn string_elem_type(&self, type_spec: AstId) -> Option<TypeRef> {
        let AstKind::Array { type_spec, .. } = &self.arena[type_spec].kind
        else {
            return None;
        };
        let elem = &self.arena[*type_spec];
        (matches!(elem.kind, AstKind::BasicType) && is_int_type(&elem.ty))
            .then(|| elem.ty.clone())
    }

    fn accept_string_initialiser(
        &mut self,
        type_spec: AstId,
    ) -> Result<Option<AstId>, Error> {
        let is_braced =
            peek!(self, Tag::LeftBrace) && peek2!(self, Tag::ConstString(_));

        if !(is_braced || peek!(self, Tag::ConstString(_))) {
            return Ok(None);
        }
        let Some(elem_type) = self.string_elem_type(type_spec) else {
            return Ok(None);
        };

        let start = self.snapshot();

        if is_braced {
            expect!(self, Tag::LeftBrace);
        }

        let string = self.const_string()?;
        let is_match = matches!(&self.arena[string].kind,
            AstKind::ConstString(encoding, _)
                if is_string_element(*encoding, &elem_type));

        let is_whole = if is_braced {
            let _ = accept!(self, Tag::Comma);
            accept!(self, Tag::RightBrace)
        } else {
            peek!(self, Tag::Comma | Tag::RightBrace | Tag::Semicolon)
        };

        if is_match && is_whole {
            Ok(Some(string))
        } else {
            self.restore_state(start);
            Ok(None)
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn string_initialiser(
        &mut self,
        initialiser: AstId,
        type_spec: AstId,
    ) -> Result<bool, Error> {
        let Some(string) = self.accept_string_initialiser(type_spec)? else {
            return Ok(false);
        };

        if let AstKind::ConstString(encoding, bytes) = &self.arena[string].kind
        {
            self.set_length(type_spec, bytes.len() / encoding.size() + 1);
        }

        self.arena[initialiser].kind = AstKind::Initialiser {
            type_spec,
            value: Some(string),
        };

        Ok(true)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn scalar_initialiser_braced(
        &mut self,
        initialiser: AstId,
        type_spec: AstId,
    ) -> Result<(), Error> {
        let mut initialisers: Vec<ElementInitialiser> = Vec::new();

        expect!(self, Tag::LeftBrace);

        if peek!(self, Tag::RightBrace) {
            self.expect_c23("an empty initialiser", self.state.tokens[1])?;
        }

        while !peek!(self, Tag::RightBrace) {
            let elem_initialiser = self.build_initialiser_for(type_spec);
            self.initialiser(elem_initialiser, type_spec)?;
            initialisers.push(ElementInitialiser {
                index: initialisers.len(),
                value: elem_initialiser,
            });

            if !accept!(self, Tag::Comma) {
                break;
            }
        }

        expect!(self, Tag::RightBrace);

        self.arena[initialiser].kind = match initialisers[..] {
            [] => AstKind::Initialiser {
                type_spec,
                value: Some(self.alloc(AstKind::ConstInt(0))),
            },
            // The braces make no difference to a single value.
            [ElementInitialiser { value, .. }] => {
                self.arena[value].kind.clone()
            }
            _ => AstKind::CompoundInitialiser(CompoundInitialiser {
                initialisers,
                ..CompoundInitialiser::new(type_spec, Rest::Zero)
            }),
        };

        Ok(())
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn expr_initialiser(
        &mut self,
        initialiser: AstId,
        type_spec: AstId,
    ) -> Result<(), Error> {
        let value = Some(self.assignment_expr()?);
        self.arena[initialiser].kind =
            AstKind::Initialiser { type_spec, value };

        Ok(())
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn initialiser(
        &mut self,
        initialiser: AstId,
        type_spec: AstId,
    ) -> Result<(), Error> {
        let is_compound = matches!(
            &self.arena[initialiser].kind,
            AstKind::CompoundInitialiser(_)
        );

        if is_compound {
            if self.string_initialiser(initialiser, type_spec)? {
                Ok(())
            } else if peek!(self, Tag::LeftBrace) {
                self.aggregate_initialiser_braced(initialiser)
            } else if self.is_struct_value_next(type_spec)? {
                self.expr_initialiser(initialiser, type_spec)
            } else {
                self.aggregate_initialiser(initialiser)
            }
        } else if peek!(self, Tag::LeftBrace) {
            self.scalar_initialiser_braced(initialiser, type_spec)
        } else {
            self.expr_initialiser(initialiser, type_spec)
        }
    }

    // The length of an array can come from its initialiser, so its type can't be
    // shared with other objects which use the same typedef.
    fn own_type_spec(&mut self, type_spec: AstId) -> AstId {
        if self.has_no_length(type_spec) {
            self.arena.alloc_clone(type_spec)
        } else {
            type_spec
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn variable(
        &mut self,
        type_spec: AstId,
        declares: Declares,
        name: Token,
    ) -> Result<AstId, Error> {
        if declares == Declares::TYPEDEF {
            return self.typedef(type_spec, name);
        }

        let type_spec = self.own_type_spec(type_spec);

        let sym = self.declare(
            name,
            SymKind::Variable,
            declares.storage_class(),
            None,
        )?;

        let var = if declares.is_parameter() {
            self.alloc(AstKind::Parameter {
                name,
                sym,
                type_spec,
            })
        } else {
            self.alloc(AstKind::Variable {
                name,
                sym,
                type_spec,
                init: None,
            })
        };

        if let Some(sym) = sym {
            self.symtab[sym].node = Some(var);
        }

        Ok(var)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn typedef(
        &mut self,
        type_spec: AstId,
        name: Token,
    ) -> Result<AstId, Error> {
        let mut previous = None;

        // It can be repeated, as long as the type is the same.
        if !self.state.without_symbols
            && let Some(sym) = self
                .symtab
                .current_scope_decl(self.state.scope, name.as_str(self.buf))
            && self.symtab[sym].kind == SymKind::Typedef
        {
            previous = self.symtab[sym].node;
        } else {
            let storage_class = Some(StorageClass::Typedef);
            let node = Some(type_spec);
            self.declare(name, SymKind::Typedef, storage_class, node)?;
        }

        Ok(self.alloc(AstKind::Typedef {
            name,
            type_spec,
            previous,
        }))
    }

    // Whether an _Atomic has the type it's for after it, in parentheses.
    fn is_atomic_specifier(&self) -> bool {
        peek!(self, Tag::Atomic)
            && self.state.tokens[2]
                .is_some_and(|token| token.tag == Tag::LeftParen)
    }

    fn atomic_specifier(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::Atomic);
        expect!(self, Tag::LeftParen);
        let start = self.state.tokens[1];
        let type_spec = self.type_name()?;
        if self.arena[type_spec].qualifiers != 0 {
            return Err(Self::error_at_token(start, InvalidTypeQualifier));
        }
        expect!(self, Tag::RightParen);
        Ok(type_spec)
    }

    // Reads a qualifier, if that's what is next.
    fn type_qualifier(&mut self) -> Result<Option<u8>, Error> {
        if self.is_atomic_specifier() {
            return Ok(None);
        }
        let qualifier = qualifier_of(self.next_tag());
        if qualifier.is_some() {
            self.advance()?;
        }
        Ok(qualifier)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn statement(&mut self) -> Result<AstId, Error> {
        let start = self.start();
        let first = self.state.tokens[1];
        match self.any_statement() {
            Err(e) => {
                self.recover(e, &start)?;
                Ok(self.alloc(AstKind::EmptyStmt))
            }
            Ok(stmt) => {
                self.set_stmt_loc(stmt, first);
                Ok(stmt)
            }
        }
    }

    // Records where a statement is, once all of it has been read.
    fn set_stmt_loc(&mut self, stmt: AstId, first: Option<Token>) {
        if let (Some(first), Some(last)) = (first, self.state.tokens[0]) {
            let loc = SourceLoc {
                start: first.loc.start,
                end: last.loc.end,
            };
            self.arena.set_stmt_loc(stmt, loc);
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn any_statement(&mut self) -> Result<AstId, Error> {
        if self.is_label() {
            return self.labelled_stmt(false);
        }

        // Each of these is a block, even without any braces.
        let is_block = matches!(
            self.next_tag(),
            Tag::LeftBrace | Tag::If | Tag::While | Tag::Do | Tag::Switch
        );
        if is_block {
            self.open_scope(ScopeKind::Block);
        }

        let kind = match self.next_tag() {
            Tag::LeftBrace => {
                let body = self.block_items()?;
                AstKind::Block { body }
            }
            Tag::If => {
                self.advance()?;
                let cond = self.condition()?;
                let then = self.body(ScopeKind::Block)?;
                let otherwise = if accept!(self, Tag::Else) {
                    Some(self.body(ScopeKind::Block)?)
                } else {
                    None
                };
                AstKind::If {
                    cond,
                    then,
                    otherwise,
                }
            }
            Tag::While => {
                self.advance()?;
                let cond = self.condition()?;
                let body = self.body(ScopeKind::Loop)?;
                AstKind::While { cond, body }
            }
            Tag::Do => {
                self.advance()?;
                let body = self.body(ScopeKind::Loop)?;
                expect!(self, Tag::While);
                let cond = self.condition()?;
                expect!(self, Tag::Semicolon);
                AstKind::DoWhile { cond, body }
            }
            Tag::For => self.for_stmt()?,
            Tag::Switch => {
                self.advance()?;
                let cond = self.condition()?;
                self.state.cases.push(vec![]);
                let body = self.body(ScopeKind::Switch)?;
                let cases = self.state.cases.pop().unwrap();
                AstKind::Switch { cond, body, cases }
            }
            Tag::GoTo => {
                self.advance()?;
                let label = expect!(self, Tag::Identifier);
                expect!(self, Tag::Semicolon);
                AstKind::GoTo { label }
            }
            Tag::Break => {
                self.advance()?;
                expect!(self, Tag::Semicolon);
                AstKind::Break
            }
            Tag::Continue => {
                self.advance()?;
                expect!(self, Tag::Semicolon);
                AstKind::Continue
            }
            Tag::Return => {
                self.advance()?;
                let expr = self.optional_expr(Tag::Semicolon)?;
                expect!(self, Tag::Semicolon);
                AstKind::Return { expr }
            }
            Tag::Attribute | Tag::Semicolon => {
                self.ignored_attributes()?;
                expect!(self, Tag::Semicolon);
                AstKind::EmptyStmt
            }
            _ => {
                let expr = self.expr(0)?;
                let stmt = self.alloc(AstKind::ExprStmt { expr });
                expect!(self, Tag::Semicolon);
                return Ok(stmt);
            }
        };

        if is_block {
            self.close_scope();
        }
        Ok(self.alloc(kind))
    }

    // The statement which an if, a loop or a switch is for.
    fn body(&mut self, kind: ScopeKind) -> Result<AstId, Error> {
        self.open_scope(kind);
        let body = self.statement()?;
        self.close_scope();
        Ok(body)
    }

    // An expression, unless what would come after it is already next.
    fn optional_expr(&mut self, end: Tag) -> Result<Option<AstId>, Error> {
        if self.next_tag() == end {
            Ok(None)
        } else {
            self.expr(0).map(Some)
        }
    }

    // The expression in parentheses which decides what a statement does.
    fn condition(&mut self) -> Result<AstId, Error> {
        let start = self.start();
        match self.parenthesised_expr() {
            Err(e) => {
                self.recover_header(e, &start, false)?;
                Ok(self.alloc(AstKind::EmptyStmt))
            }
            cond => cond,
        }
    }

    fn parenthesised_expr(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::LeftParen);
        let expr = self.expr(0)?;
        expect!(self, Tag::RightParen);
        Ok(expr)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn for_init(&mut self) -> Result<AstId, Error> {
        if self.is_declspec() {
            let specs = self.object_specifiers()?;

            if !matches!(
                specs.storage_class,
                None | Some(StorageClass::Auto | StorageClass::Register)
            ) {
                return Err(error(LoopInitialDeclarationIsInvalid));
            }

            let decls = self.init_declarator_list(&specs)?;

            let are_variables = decls.iter().all(|&decl| {
                matches!(self.arena[decl].kind, AstKind::Variable { .. })
            });
            if !are_variables {
                return Err(error(LoopInitialDeclarationIsInvalid));
            }

            Ok(match decls[..] {
                [decl] => decl,
                _ => self.alloc(AstKind::Block { body: decls }),
            })
        } else {
            let init_expr = self.expr(0)?;
            let init = self.alloc(AstKind::ExprStmt { expr: init_expr });
            expect!(self, Tag::Semicolon);
            Ok(init)
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn for_stmt(&mut self) -> Result<AstKind, Error> {
        expect!(self, Tag::For);
        let start = self.start();
        self.open_scope(ScopeKind::Loop);

        let loop_scope = self.state.scope;
        let [init, cond, post] = match self.for_header() {
            Ok(header) => header,
            Err(e) => {
                self.recover_header(e, &start, true)?;
                self.state.scope = loop_scope;
                [None; 3]
            }
        };

        let body = self.body(ScopeKind::Block)?;
        self.close_scope();

        Ok(AstKind::For {
            init,
            cond,
            post,
            body,
        })
    }

    // The three parts between the parentheses of a for loop.
    fn for_header(&mut self) -> Result<[Option<AstId>; 3], Error> {
        expect!(self, Tag::LeftParen);

        let start = self.state.tokens[1];
        let is_declaration =
            peek!(self, Tag::StaticAssert) || self.is_declspec();

        let init = if accept!(self, Tag::Semicolon) {
            None
        } else if peek!(self, Tag::StaticAssert) {
            self.static_assert()?;
            None
        } else {
            Some(self.for_init()?)
        };
        if is_declaration
            && self.standard < Standard::C23
            && self.symtab.has_type_decls(self.state.scope)
        {
            self.warn_at(start, SemanticError::LoopDeclaresType);
        }
        let cond = self.optional_expr(Tag::Semicolon)?;
        expect!(self, Tag::Semicolon);
        let post = self
            .optional_expr(Tag::RightParen)?
            .map(|expr| self.alloc(AstKind::ExprStmt { expr }));
        expect!(self, Tag::RightParen);

        Ok([init, cond, post])
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn labelled_stmt(&mut self, in_block: bool) -> Result<AstId, Error> {
        if peek!(self, Tag::Identifier) {
            let name = self.advance()?;
            expect!(self, Tag::Colon);
            self.ignored_attributes()?;
            let stmt = self.after_label(in_block)?;
            let name_str = name.as_str(self.buf);
            self.symtab
                .add_label(self.state.scope, name_str, stmt, name)?;
            return Ok(self.alloc(AstKind::Label { name, stmt }));
        }

        let expr = if accept!(self, Tag::Case) {
            Some(self.case_value()?)
        } else {
            expect!(self, Tag::Default);
            None
        };
        expect!(self, Tag::Colon);
        let stmt = self.after_label(in_block)?;
        let case = self.alloc(match expr {
            Some(expr) => AstKind::Case { expr, stmt },
            None => AstKind::Default { stmt },
        });

        if let Some(cases) = self.state.cases.last_mut() {
            cases.push(case);
        }
        Ok(case)
    }

    // The statement which a label is on. One which is straight inside a block can
    // also be on a declaration, or the end of the block. It's then on an empty
    // statement, and the block carries on from there.
    fn after_label(&mut self, in_block: bool) -> Result<AstId, Error> {
        if !in_block {
            return self.statement();
        }

        self.skip_extension()?;
        if self.is_label() {
            self.labelled_stmt(true)
        } else if peek!(self, Tag::RightBrace) || self.is_declaration()? {
            let feature = if peek!(self, Tag::RightBrace) {
                "a label at the end of a block"
            } else {
                "a label before a declaration"
            };
            self.expect_c23(feature, self.state.tokens[1])?;
            Ok(self.alloc(AstKind::EmptyStmt))
        } else {
            self.statement()
        }
    }

    fn is_label(&self) -> bool {
        peek!(self, Tag::Case | Tag::Default)
            || (peek!(self, Tag::Identifier) && peek2!(self, Tag::Colon))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn function_body(&mut self) -> Result<AstId, Error> {
        let first = self.state.tokens[1];
        let body = self.block_items()?;
        let block = self.alloc(AstKind::Block { body });
        self.set_stmt_loc(block, first);

        Ok(block)
    }

    fn block_items(&mut self) -> Result<Vec<AstId>, Error> {
        let mut body: Vec<AstId> = vec![];

        expect!(self, Tag::LeftBrace);

        while !accept!(self, Tag::RightBrace) {
            if self.eof() {
                return Err(error(UnexpectedEof));
            }

            let start = self.start();
            match self.block_item() {
                Ok(items) => body.extend(items),
                Err(e) => self.recover(e, &start)?,
            }
        }

        Ok(body)
    }

    fn block_item(&mut self) -> Result<Vec<AstId>, Error> {
        self.skip_extension()?;
        if self.is_declaration()? {
            self.declaration()
        } else if self.is_label() {
            Ok(vec![self.labelled_stmt(true)?])
        } else {
            Ok(vec![self.statement()?])
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn conditional(
        &mut self,
        expr: AstId,
        min_prec: i32,
    ) -> Result<AstId, Error> {
        let middle = self.expr(0)?;
        expect!(self, Tag::Colon);
        let right = self.expr(min_prec)?;

        Ok(self.alloc(AstKind::Ternary {
            left: expr,
            middle,
            right,
        }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn call(&mut self, expr: AstId) -> Result<AstId, Error> {
        let mut args = vec![];

        while !accept!(self, Tag::RightParen) {
            if !args.is_empty() {
                expect!(self, Tag::Comma);
            }
            args.push(self.assignment_expr()?);
        }

        Ok(self.alloc(AstKind::Call { expr, args }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn member(&mut self, expr: AstId) -> Result<AstId, Error> {
        let name = expect!(self, Tag::Identifier);

        Ok(self.alloc(AstKind::Member { expr, name }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn subscript(&mut self, expr: AstId) -> Result<AstId, Error> {
        expect!(self, Tag::LeftBracket);

        let right = self.expr(0)?;
        expect!(self, Tag::RightBracket);

        Ok(self.alloc(AstKind::Subscript { left: expr, right }))
    }

    // An expression which stops at a comma, for lists of expressions.
    fn assignment_expr(&mut self) -> Result<AstId, Error> {
        self.expr(ASSIGNMENT_PRECEDENCE)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn expr(&mut self, min_prec: i32) -> Result<AstId, Error> {
        let mut left = self.factor()?;

        loop {
            let tag = self.next_tag();
            let Some(prec) = precedence_of(&tag).filter(|p| *p >= min_prec)
            else {
                return Ok(left);
            };
            self.advance()?;

            if let Tag::Question = tag {
                left = self.conditional(left, prec)?;
                continue;
            }
            // Only assignments are grouped from the right.
            let is_assignment = prec == ASSIGNMENT_PRECEDENCE;
            let right = self.expr(prec + !is_assignment as i32)?;
            let kind = match tag {
                Tag::Comma => AstKind::Comma { left, right },
                Tag::Assign => AstKind::Assign { left, right },
                Tag::LAnd => AstKind::LogicAnd { left, right },
                Tag::LOr => AstKind::LogicOr { left, right },
                _ if is_assignment => {
                    let object = left;
                    let left = self.arena.alloc_clone(object);
                    let op = binary_op(&tag);
                    let value = self.alloc(AstKind::Binary { op, left, right });
                    AstKind::CompoundAssign {
                        left: object,
                        right: value,
                    }
                }
                _ => AstKind::Binary {
                    op: binary_op(&tag),
                    left,
                    right,
                },
            };
            left = self.alloc(kind);
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn postfix(&mut self, mut expr: AstId) -> Result<AstId, Error> {
        loop {
            if accept!(self, Tag::LeftParen) {
                expr = self.call(expr)?;
            } else if peek!(self, Tag::LeftBracket) {
                expr = self.subscript(expr)?;
            } else if peek!(self, Tag::Incr | Tag::Decr) {
                let op = step_op(self.advance()?.tag);
                expr = self.alloc(AstKind::PostStep { op, expr });
            } else if accept!(self, Tag::Dot) {
                expr = self.member(expr)?;
            } else if accept!(self, Tag::Arrow) {
                // p->x is another way to write (*p).x
                let object = self.alloc(AstKind::Deref { expr });
                expr = self.member(object)?;
            } else {
                return Ok(expr);
            }
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn factor(&mut self) -> Result<AstId, Error> {
        let has_extension = self.state.tokens[0]
            .is_some_and(|token| token.tag == Tag::Extension);
        let expr = if let Some(number) = self.number()? {
            number
        } else if peek!(self, Tag::ConstString(_)) {
            self.const_string()?
        } else if peek!(self, Tag::False | Tag::True) {
            let is_true = self.advance()?.tag == Tag::True;
            self.const_small(is_true as i32, bool_type())
        } else if peek!(
            self,
            Tag::Tilde
                | Tag::Minus
                | Tag::Plus
                | Tag::Bang
                | Tag::Ampersand
                | Tag::Asterisk
                | Tag::Incr
                | Tag::Decr
        ) {
            let tag = self.advance()?.tag;
            let expr = self.factor()?;
            return Ok(self.alloc(match tag {
                Tag::Tilde => AstKind::Complement { expr },
                Tag::Minus => AstKind::Negate { expr },
                Tag::Plus => AstKind::Plus { expr },
                Tag::Bang => AstKind::Not { expr },
                Tag::Ampersand => AstKind::AddrOf { expr },
                Tag::Asterisk => AstKind::Deref { expr },
                _ => {
                    let op = step_op(tag);
                    AstKind::PreStep { op, expr }
                }
            }));
        } else if peek!(self, Tag::Extension) {
            self.skip_extension()?;
            return self.factor();
        } else if accept!(self, Tag::SizeOf) {
            return self.size_of();
        } else if accept!(self, Tag::AlignOf) {
            return self.align_of();
        } else if accept!(self, Tag::LeftParen) {
            if peek!(self, Tag::LeftBrace) {
                self.statement_expr(has_extension)?
            } else if self.is_declspec() {
                let (type_spec, specs) = self.literal_type_name()?;
                expect!(self, Tag::RightParen);

                if !peek!(self, Tag::LeftBrace) {
                    self.expect_no_alignment(&specs)?;
                    return self.cast_expr(type_spec);
                }
                self.compound_literal(type_spec, &specs)?
            } else {
                let inner_expr = self.expr(0)?;
                expect!(self, Tag::RightParen);
                inner_expr
            }
        } else if accept!(self, Tag::Generic) {
            self.generic_selection()?
        } else if peek!(self, Tag::Builtin(_)) {
            self.builtin()?
        } else if accept!(self, Tag::FunctionName) {
            self.function_name()?
        } else if peek!(self, Tag::Identifier) {
            let name = self.advance()?;
            let Some(sym) =
                self.symtab.get_sym(self.state.scope, name.as_str(self.buf))
            else {
                return Err(self.undeclared(name));
            };

            match self.symtab[sym].kind {
                SymKind::Enumerator => {
                    let value = self.symtab[sym].node.unwrap();
                    self.arena.alloc_clone(value)
                }
                SymKind::Typedef => {
                    return Err(error_at(name.loc, MalformedExpression));
                }
                _ => self.alloc(AstKind::Identifier {
                    name,
                    sym: Some(sym),
                }),
            }
        } else {
            return Err(self.error_at_next(MalformedExpression));
        };

        self.postfix(expr)
    }

    // The rest of a ({ }), which has the value of its last statement if that's an
    // expression. Headers put __extension__ before one to avoid a warning.
    fn statement_expr(&mut self, has_extension: bool) -> Result<AstId, Error> {
        let brace = self.state.tokens[1];
        let scope = self.state.scope;
        if self.symtab.upto(scope, &[ScopeKind::Function]).is_none() {
            return Err(Self::error_at_token(brace, StatementsOutsideFunction));
        }
        if !has_extension {
            self.warn_at(brace, SemanticError::StatementsInExpression);
        }

        // A case in here can't be for a switch which is outside.
        self.state.cases.push(vec![]);
        self.open_scope(ScopeKind::Expression);
        let body = self.block_items()?;
        let cases = self.state.cases.pop().unwrap();
        if let Some(&case) = cases.first() {
            let error = SemanticError::JumpIntoExpression;
            return Err(self.arena.node_error(case, error.into()));
        }

        let expr = self.alloc(AstKind::StatementExpr { body });
        self.close_scope();
        expect!(self, Tag::RightParen);
        Ok(expr)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn builtin(&mut self) -> Result<AstId, Error> {
        let token = expect!(self, Tag::Builtin(_));
        let Tag::Builtin(builtin) = token.tag else {
            unreachable!()
        };

        expect!(self, Tag::LeftParen);
        let kind = match builtin {
            BuiltinFn::VaStart => {
                let list = self.assignment_expr()?;
                // This names the last parameter, which isn't needed.
                if accept!(self, Tag::Comma) {
                    self.assignment_expr()?;
                }
                let (op, src) = (VaOp::Start, None);
                AstKind::VaOp { op, list, src }
            }
            BuiltinFn::VaCopy => {
                let list = self.assignment_expr()?;
                expect!(self, Tag::Comma);
                let (op, src) = (VaOp::Copy, Some(self.assignment_expr()?));
                AstKind::VaOp { op, list, src }
            }
            BuiltinFn::VaEnd => {
                let list = self.assignment_expr()?;
                let (op, src) = (VaOp::End, None);
                AstKind::VaOp { op, list, src }
            }
            BuiltinFn::VaArg => {
                let list = self.assignment_expr()?;
                expect!(self, Tag::Comma);
                let type_spec = self.type_name()?;
                AstKind::VaArg { list, type_spec }
            }
            BuiltinFn::OffsetOf => self.offset_of()?,
            BuiltinFn::Complex => {
                let real = self.assignment_expr()?;
                expect!(self, Tag::Comma);
                let imaginary = self.assignment_expr()?;
                AstKind::Complex { real, imaginary }
            }
            BuiltinFn::Alloca => {
                let size = self.assignment_expr()?;
                AstKind::Alloca { size }
            }
            BuiltinFn::SwapBytes(size) => {
                let expr = self.assignment_expr()?;
                AstKind::SwapBytes { size, expr }
            }
            BuiltinFn::LeadingZeros(_, size) => {
                let expr = self.assignment_expr()?;
                AstKind::LeadingZeros { size, expr }
            }
            BuiltinFn::Atomic(function, object) => {
                self.atomic_builtin(function, object)?
            }
            BuiltinFn::Capability(function) => {
                let value = self.assignment_expr()?;
                let argument = if function.has_second_argument() {
                    expect!(self, Tag::Comma);
                    Some(self.assignment_expr()?)
                } else {
                    None
                };
                AstKind::Capability {
                    function,
                    value,
                    argument,
                }
            }
        };
        expect!(self, Tag::RightParen);

        Ok(self.alloc(kind))
    }

    fn atomic_builtin(
        &mut self,
        function: AtomicFn,
        object: AtomicObject,
    ) -> Result<AstKind, Error> {
        let mut args = vec![self.assignment_expr()?];
        while args.len() < function.nr_args(object) {
            expect!(self, Tag::Comma);
            args.push(self.assignment_expr()?);
        }
        Ok(AstKind::Atomic {
            function,
            object,
            args,
        })
    }

    // The offset of a member is its address in a struct which is at zero.
    fn offset_of(&mut self) -> Result<AstKind, Error> {
        let base_type_spec = self.type_name()?;
        expect!(self, Tag::Comma);

        let zero = self.alloc_typed(AstKind::ConstInt(0), int_type(true));
        let pointer = self.alloc(AstKind::Pointer { base_type_spec });
        let pointer = self.alloc(AstKind::Cast {
            type_spec: Some(pointer),
            expr: zero,
        });

        let object = self.alloc(AstKind::Deref { expr: pointer });
        let mut member = self.member(object)?;
        loop {
            if accept!(self, Tag::Dot) {
                member = self.member(member)?;
            } else if peek!(self, Tag::LeftBracket) {
                member = self.subscript(member)?;
            } else {
                break;
            }
        }

        let address = self.alloc(AstKind::AddrOf { expr: member });
        self.arena.offsets.insert(address);
        let type_spec = self.alloc_typed(AstKind::BasicType, long_type(false));

        Ok(AstKind::Cast {
            type_spec: Some(type_spec),
            expr: address,
        })
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn cast_expr(&mut self, type_spec: AstId) -> Result<AstId, Error> {
        let expr = self.factor()?;

        Ok(self.alloc(AstKind::Cast {
            type_spec: Some(type_spec),
            expr,
        }))
    }

    // The rest of a _Generic. The type is known already, so all that's left of it is
    // the expression which that chooses.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn generic_selection(&mut self) -> Result<AstId, Error> {
        let token = self.state.tokens[0].unwrap();

        expect!(self, Tag::LeftParen);
        let control = self.assignment_expr()?;
        let control_ty =
            value_type_while_parsing(&mut self.arena, self.symtab, control)?;

        let mut types: Vec<TypeRef> = vec![];
        let mut default = None;
        let mut chosen = None;
        let mut unused = vec![];

        while accept!(self, Tag::Comma) {
            let start = self.state.tokens[1];
            let ty = self.association_type()?;

            let error = match &ty {
                None if default.is_some() => Some(DuplicateDefaultAssociation),
                Some(ty) if !is_complete_type(ty) || is_variable_type(ty) => {
                    Some(InvalidAssociation)
                }
                Some(ty) if types.iter().any(|t| is_same_type(t, ty)) => {
                    Some(DuplicateAssociation)
                }
                _ => None,
            };
            if let (Some(error), Some(start)) = (error, start) {
                return Err(error_at(start.loc, error));
            }

            expect!(self, Tag::Colon);
            let expr = self.assignment_expr()?;

            let Some(ty) = ty else {
                default = Some(expr);
                continue;
            };
            if is_same_type(&ty, &control_ty) {
                chosen = Some(expr);
            } else {
                unused.push(expr);
            }
            types.push(ty);
        }
        expect!(self, Tag::RightParen);

        if chosen.is_some() {
            unused.extend(default);
        }
        // These still have to be valid.
        for expr in unused {
            value_type_while_parsing(&mut self.arena, self.symtab, expr)?;
        }

        chosen.or(default).ok_or(error_at(token.loc, NoAssociation))
    }

    // The type before the : in a _Generic, or nothing if it's the default.
    fn association_type(&mut self) -> Result<Option<TypeRef>, Error> {
        if accept!(self, Tag::Default) {
            return Ok(None);
        }

        let type_spec = self.type_name()?;
        type_while_parsing(&mut self.arena, self.symtab, type_spec).map(Some)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn compound_literal(
        &mut self,
        type_spec: AstId,
        specs: &DeclSpecs,
    ) -> Result<AstId, Error> {
        if self.is_function(type_spec) {
            return Err(self.error_at_next(InvalidTypeSpecifier));
        }
        let type_spec = self.fixed_type_spec(type_spec)?;
        let type_spec = self.own_type_spec(type_spec);
        let init = self.build_initialiser_for(type_spec);
        self.variable_initialiser(init, type_spec)?;

        let alignment = self.object_alignment(type_spec, specs)?;
        Ok(self.alloc(AstKind::CompoundLiteral {
            type_spec,
            init,
            alignment,
        }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn size_of(&mut self) -> Result<AstId, Error> {
        let is_type_name = peek!(self, Tag::LeftParen) && self.is_type_after(2);

        let operand = if is_type_name {
            expect!(self, Tag::LeftParen);
            let (type_spec, specs) = self.literal_type_name()?;
            expect!(self, Tag::RightParen);

            if peek!(self, Tag::LeftBrace) {
                let literal = self.compound_literal(type_spec, &specs)?;
                self.postfix(literal)?
            } else {
                self.expect_no_alignment(&specs)?;
                type_spec
            }
        } else {
            self.factor()?
        };

        Ok(self.alloc(AstKind::SizeOf {
            operand,
            size: None,
        }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn align_of(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::LeftParen);
        let type_spec = self.type_name()?;
        expect!(self, Tag::RightParen);

        Ok(self.alloc(AstKind::AlignOf {
            type_spec,
            alignment: 0,
        }))
    }

    // This is kept out of factor(), so that it doesn't make each level of a nested
    // expression use more of the stack.
    #[inline(never)]
    fn number(&mut self) -> Result<Option<AstId>, Error> {
        let Some((kind, ty)) = self.next_number() else {
            return Ok(None);
        };

        self.advance()?;
        let token = self.state.tokens[0].unwrap();
        if let Tag::ConstChar(value) = token.tag
            && Encoding::split(token.as_str(self.buf)).0 == Encoding::Utf16
        {
            let ty = encoded_char_type(Encoding::Utf16);
            return Ok(Some(self.const_small(value, ty)));
        }
        if let Tag::ConstUnsignedLongLong(value) = token.tag
            && is_too_large(token.as_str(self.buf), value)
        {
            self.warn_too_large(&token);
        }
        let number = self.alloc_typed(kind, ty);
        self.arena.set_number_loc(number, token.loc);
        Ok(Some(number))
    }

    fn warn_too_large(&mut self, token: &Token) {
        // Some expressions are parsed more than once.
        let is_known = self.arena.warnings.iter().any(|warning| {
            matches!(
                warning.class,
                ErrorClass::Semantic(SemanticError::ConstantTooLarge)
            ) && warning.loc.is_some_and(|loc| loc.start == token.loc.start)
        });
        if !is_known {
            self.warn_at(Some(*token), SemanticError::ConstantTooLarge);
        }
    }

    // The constant and its type which the next token stands for, if it's a number
    // or a character.
    fn next_number(&self) -> Option<(AstKind, TypeRef)> {
        let token = self.state.tokens[1].as_ref()?;

        Some(match token.tag {
            Tag::ConstInt(value) => {
                (AstKind::ConstInt(value as i32), int_type(true))
            }
            Tag::ConstUnsignedInt(value) => {
                (AstKind::ConstUnsignedInt(value as u32), int_type(false))
            }
            Tag::ConstLong(value) => {
                (AstKind::ConstLong(value), long_type(true))
            }
            Tag::ConstUnsignedLong(value) => {
                (AstKind::ConstUnsignedLong(value), long_type(false))
            }
            Tag::ConstLongLong(value) => {
                (AstKind::ConstLong(value), long_long_type(true))
            }
            Tag::ConstUnsignedLongLong(value) => {
                (AstKind::ConstUnsignedLong(value), long_long_type(false))
            }
            Tag::ConstFloat(value) => {
                (AstKind::ConstFloat(value), float_type())
            }
            Tag::ConstDouble(value) => {
                (AstKind::ConstDouble(value), double_type())
            }
            Tag::ConstLongDouble => {
                let text = token.as_str(self.buf);
                let value =
                    LongDouble::parse(text.trim_end_matches(['l', 'L']));
                (AstKind::ConstLongDouble(value), long_double_type())
            }
            // A plain character constant is an int, but the value of one that
            // fits in a byte is that of a char converted to an int.
            Tag::ConstChar(value) => {
                match Encoding::split(token.as_str(self.buf)).0 {
                    Encoding::Plain if (0..=0xFF).contains(&value) => {
                        let value = if abi().is_char_signed {
                            value as i8 as i32
                        } else {
                            value
                        };
                        (AstKind::ConstInt(value), int_type(true))
                    }
                    Encoding::Utf32 => (
                        AstKind::ConstUnsignedInt(value as u32),
                        int_type(false),
                    ),
                    _ => (AstKind::ConstInt(value), int_type(true)),
                }
            }
            _ => return None,
        })
    }

    // There aren't any constants with types like these, so it's converted from an
    // int.
    fn const_small(&mut self, value: i32, ty: TypeRef) -> AstId {
        let type_spec = self.alloc_typed(AstKind::BasicType, ty);
        let expr = self.alloc(AstKind::ConstInt(value));
        self.alloc(AstKind::Cast {
            type_spec: Some(type_spec),
            expr,
        })
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn const_string(&mut self) -> Result<AstId, Error> {
        let literals = self.string_literals()?;
        let mut encoding = Encoding::Plain;

        // Those without a prefix are joined on to any which have one.
        for token in &literals {
            let (prefix, _) = Encoding::split(token.as_str(self.buf));
            if encoding == Encoding::Plain {
                encoding = prefix;
            } else if prefix != Encoding::Plain && prefix != encoding {
                return Err(error_at(token.loc, MixedStringPrefixes));
            }
        }

        // These were made of plain chars before C23.
        if encoding == Encoding::Utf8 && self.standard < Standard::C23 {
            encoding = Encoding::Plain;
        }

        let bytes = self.string_bytes(&literals, encoding)?;
        Ok(self.string(encoding, bytes))
    }

    fn string_literals(&mut self) -> Result<Vec<Token>, Error> {
        let mut literals = Vec::new();
        while accept!(self, Tag::ConstString(_)) {
            literals.push(self.state.tokens[0].unwrap());
        }
        Ok(literals)
    }

    // Adjacent string literals are concatenated. Each one is decoded on its own so
    // that an escape sequence can't run on into the next literal.
    fn string_bytes(
        &self,
        literals: &[Token],
        encoding: Encoding,
    ) -> Result<Vec<u8>, Error> {
        let mut bytes: Vec<u8> = Vec::new();

        for token in literals {
            let (_, literal) = Encoding::split(token.as_str(self.buf));
            let contents = &literal[1..literal.len() - 1];
            let is_escaped = matches!(token.tag, Tag::ConstString(true));

            if is_escaped || encoding.size() > 1 {
                bytes.extend(
                    Tokeniser::string_bytes(contents, encoding)
                        .map_err(|e| error_at(token.loc, e.class))?,
                );
            } else {
                bytes.extend_from_slice(contents.as_bytes());
            }
        }

        Ok(bytes)
    }

    fn function_name(&mut self) -> Result<AstId, Error> {
        let token = self.state.tokens[0].unwrap();
        let Some(function) = self.state.function else {
            return Err(self.undeclared(token));
        };

        let name = function.as_str(self.buf).as_bytes().to_vec();
        let ty = qualified_type(&string_type(Encoding::Plain, &name), CONST);
        let node =
            self.alloc_typed(AstKind::ConstString(Encoding::Plain, name), ty);
        self.arena.set_number_loc(node, token.loc);
        Ok(node)
    }

    fn undeclared(&self, name: Token) -> Error {
        error_at(name.loc, UndeclaredIdentifier(name.to_string(self.buf)))
    }

    fn string(&mut self, encoding: Encoding, bytes: Vec<u8>) -> AstId {
        let ty = string_type(encoding, &bytes);
        self.alloc_typed(AstKind::ConstString(encoding, bytes), ty)
    }

    fn next_tag(&self) -> Tag {
        self.state.tokens[1].map_or(Tag::End, |token| token.tag)
    }

    fn eof(&self) -> bool {
        self.state.tokens[1].is_none()
    }

    fn preload(&mut self) -> Result<(), Error> {
        for _ in 0..2 {
            self.state.tokens.rotate_left(1);
            self.pull_token()?;
        }

        Ok(())
    }

    fn count_brackets(&mut self) {
        let ParserState {
            tokens,
            braces,
            parens,
            ..
        } = &mut self.state;
        match tokens[1].as_ref().map(|token| &token.tag) {
            Some(Tag::LeftBrace) => *braces += 1,
            Some(Tag::RightBrace) => *braces = braces.saturating_sub(1),
            Some(Tag::LeftParen) => *parens += 1,
            Some(Tag::RightParen) => *parens = parens.saturating_sub(1),
            _ => {}
        }
    }

    fn pull_token(&mut self) -> Result<(), Error> {
        self.state.tokens[2] = None;
        self.state.tokens[2] =
            self.state.tokeniser.iter().next().transpose()?.copied();
        Ok(())
    }

    // Moves past the next token, which is returned.
    fn advance(&mut self) -> Result<Token, Error> {
        let Some(token) = self.state.tokens[1] else {
            panic!("attempt to read past end of file");
        };
        #[cfg(feature = "tracing")]
        println!("  {}", token.as_str(self.buf));
        self.count_brackets();

        self.state.tokens.rotate_left(1);
        self.pull_token()?;
        Ok(token)
    }
}
