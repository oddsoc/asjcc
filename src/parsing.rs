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

use crate::abi::abi;
use crate::ast::*;
use crate::errors::{
    Error,
    ErrorClass::{Parsing, Semantic, TypeChecking},
    ParsingError, SemanticError, TypeCheckingError, error, error_at,
};
use crate::expr::*;
use crate::long_double::LongDouble;
use crate::preprocessing::packing::Packing;
use crate::standard::Standard;
use crate::symtab::*;
use crate::tokenising::{BuiltinFn, Token, TokenTag as Tag, Tokeniser};
use crate::types::*;

macro_rules! accept {
    ($parser:expr, $tag:path) => {
        if let Some(token) = &$parser.state.tokens[1] {
            if matches!(token.tag, $tag) {
                #[cfg(feature = "tracing")]
                println!("  {}", token.as_str($parser.buf));
                $parser.advance()?;
                true
            } else {
                false
            }
        } else {
            false
        }
    };

    ($parser:expr, $tag:path, $_:tt) => {
        if let Some(token) = &$parser.state.tokens[1] {
            if matches!(token.tag, $tag(_)) {
                #[cfg(feature = "tracing")]
                println!("  {}", token.as_str($parser.buf));
                $parser.advance()?;
                true
            } else {
                false
            }
        } else {
            false
        }
    };
}

macro_rules! expect {
    ($parser:expr, $tag:path) => {
        if let Some(token) = &$parser.state.tokens[1] {
            if !matches!(token.tag, $tag) {
                return Err(error_at(
                    token.loc,
                    Parsing(ParsingError::ExpectedTokButGot(
                        token.tag.to_string(),
                    )),
                ));
            } else {
                #[cfg(feature = "tracing")]
                println!("  {}", token.as_str($parser.buf));
                $parser.advance()?;
            }
        } else {
            return Err(error(Parsing(ParsingError::UnexpectedEof)));
        }
    };

    ($parser:expr, $tag:path, $_:tt) => {
        if let Some(token) = &$parser.state.tokens[1] {
            if !matches!(token.tag, $tag(_)) {
                return Err(error_at(
                    token.loc,
                    Parsing(ParsingError::ExpectedTokButGot(
                        token.tag.to_string(),
                    )),
                ));
            } else {
                #[cfg(feature = "tracing")]
                println!("  {}", token.as_str($parser.buf));
                $parser.advance()?;
            }
        } else {
            return Err(error(Parsing(ParsingError::UnexpectedEof)));
        }
    };
}

macro_rules! peek {
    ($parser:expr, $tag:path) => {
        if let Some(token) = &$parser.state.tokens[1] {
            if matches!(token.tag, $tag) {
                true
            } else {
                false
            }
        } else {
            false
        }
    };

    ($parser:expr, $tag:path, $_:tt) => {
        if let Some(token) = &$parser.state.tokens[1] {
            if matches!(token.tag, $tag(_)) {
                true
            } else {
                false
            }
        } else {
            false
        }
    };
}

macro_rules! peek2 {
    ($parser:expr, $tag:path) => {
        if let Some(token) = &$parser.state.tokens[2] {
            if matches!(token.tag, $tag) {
                true
            } else {
                false
            }
        } else {
            false
        }
    };

    ($parser:expr, $tag:path, $_:tt) => {
        if let Some(token) = $parser.state.tokens[2] {
            if matches!(token.tag, $tag(_)) {
                true
            } else {
                false
            }
        } else {
            false
        }
    };
}

macro_rules! peek_tag {
    ($parser:expr) => {
        if let Some(token) = &$parser.state.tokens[1] {
            token.tag.clone()
        } else {
            Tag::End
        }
    };
}

macro_rules! yank {
    ($parser:expr, $tag:path) => {
        if let Some(token) = &$parser.state.tokens[0] {
            match &token.tag {
                $tag(data) => data.clone(),
                _ => panic!(
                    "expected {:?} but got {:?}",
                    stringify!($tag),
                    token.tag
                ),
            }
        } else {
            panic!("parser bug");
        }
    };
}

mod recovery;

#[derive(Clone)]
struct ParserState<'buf> {
    tokeniser: Tokeniser<'buf>,
    tokens: [Option<Token>; 3],
    fn_param: bool,
    backtracking: bool,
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
    // The undeclared names which don't need to be reported again, and whether that's
    // so for the rest of the file rather than only for this declaration.
    undeclared: HashMap<String, bool>,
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

struct DeclSpecs {
    type_spec: AstId,
    storage_class: Option<StorageClass>,
    is_inline: bool,
    // Whether the type was given by the name of a typedef.
    is_typedef: bool,
    alignment: Option<Alignment>,
    // The _Thread_local, if there is one.
    thread_local: Option<Token>,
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
    value: u32,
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

// These have the values of the __ATOMIC macros.
#[derive(Clone, Copy)]
enum MemoryOrder {
    Relaxed = 0,
    Consume = 1,
    Acquire = 2,
    Release = 3,
    SeqCst = 5,
}

const MAX_ALIGNMENT: i64 = 1 << 28;
// What an attribute asks for if it doesn't say.
const DEFAULT_ALIGNMENT: u32 = 16;

// Attributes can also be spelled with underscores around them.
pub fn attribute_name(name: &str) -> &str {
    name.strip_prefix("__")
        .and_then(|name| name.strip_suffix("__"))
        .unwrap_or(name)
}

// Whether an attribute does something, rather than being ignored.
pub fn supports_attribute(name: &str) -> bool {
    matches!(attribute_name(name), "aligned" | "packed")
}

fn precedence_of(tag: &Tag) -> i32 {
    match tag {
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
        | Tag::RightShiftEq => 1,
        _ => 0,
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
                fn_param: false,
                backtracking: false,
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
        };

        parser.preload().map_err(|mut e| {
            parser.locate(&mut e);
            e
        })?;

        Ok(parser)
    }

    fn open_scope(&mut self, tag: ScopeKind) {
        let new_scope = self.symtab.open_scope(self.state.scope, tag);
        self.state.scope = new_scope;
    }

    fn close_scope(&mut self) {
        self.state.scope = self.symtab.close_scope(self.state.scope);
    }

    fn alloc(&mut self, kind: AstKind) -> AstId {
        self.arena.alloc(kind, None, self.state.scope)
    }

    pub fn parse(
        &mut self,
    ) -> Result<(AstArena<'buf>, Vec<AstId>), Vec<Error>> {
        let top = self.translation_unit();
        if !self.errors.is_empty() {
            return Err(std::mem::take(&mut self.errors));
        }

        self.symtab.reset_struct_tags();
        let buf = self.buf;
        let arena = std::mem::replace(&mut self.arena, AstArena::new(buf));
        Ok((arena, top))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn translation_unit(&mut self) -> Vec<AstId> {
        let mut prog: Vec<AstId> = vec![];

        while !self.eof() {
            self.undeclared.retain(|_, is_global| *is_global);
            let start = self.start();
            let result = match self.external_declaration() {
                Ok(decls) => {
                    prog.extend(decls);
                    Ok(())
                }
                Err(e) => self.recover(e, &start),
            };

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
        if accept!(self, Tag::Semicolon) {
            return Ok(vec![]);
        }

        self.skip_extension()?;
        self.declaration()
    }

    #[allow(unused)]
    pub fn errors(&self) -> &[Error] {
        &self.errors
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn pointer(&mut self, type_spec: AstId) -> Result<AstId, Error> {
        let mut qualifiers = 0;

        expect!(self, Tag::Asterisk);

        loop {
            if self.is_type_qualifier() {
                qualifiers |= self.type_qualifier()?;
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
            AstKind::Array { .. } => true,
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
            return Err(self.error_at_next(ParsingError::InvalidTypeQualifier));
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
    fn array(&mut self, type_spec: AstId) -> Result<AstId, Error> {
        let mut dimensions = Vec::new();
        let mut qualifiers = 0;

        while accept!(self, Tag::LeftBracket) {
            // A parameter is really a pointer, which these are about.
            if self.state.fn_param && dimensions.is_empty() {
                let mut is_static = false;
                while self.is_type_qualifier() || peek!(self, Tag::Static) {
                    if accept!(self, Tag::Static) {
                        is_static = true;
                    } else {
                        qualifiers |= self.type_qualifier()?;
                    }
                }
                if is_static && peek!(self, Tag::RightBracket) {
                    return Err(
                        self.error_at_next(ParsingError::MalformedExpression)
                    );
                }
            }

            let dimension = if accept!(self, Tag::RightBracket) {
                None
            } else {
                let dim = self.assignment_expr()?;
                expect!(self, Tag::RightBracket);
                Some(dim)
            };
            dimensions.push(dimension);
        }

        let mut elem_type_spec = type_spec;
        for (idx, dim) in dimensions.into_iter().enumerate().rev() {
            let len = if let Some(d) = dim {
                eval_while_parsing(&mut self.arena, self.symtab, d)?;
                Self::array_dimension(&self.arena, d)?
            } else {
                0
            };

            if idx == 0 && qualifiers != 0 {
                let pointer = self.alloc(AstKind::Pointer {
                    base_type_spec: elem_type_spec,
                });
                return self.qualified(pointer, qualifiers, false);
            }

            elem_type_spec = self.alloc(AstKind::Array {
                type_spec: elem_type_spec,
                dimension: dim,
                len: Cell::new(len),
            });
        }

        Ok(elem_type_spec)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn type_suffix(
        &mut self,
        type_spec: AstId,
        storage_class: Option<StorageClass>,
        name: Option<Token>,
    ) -> Result<AstId, Error> {
        if peek!(self, Tag::LeftParen) {
            self.function(type_spec, storage_class, name)
        } else if peek!(self, Tag::LeftBracket) {
            let array = self.array(type_spec)?;

            if let Some(ident) = &name {
                self.variable(array, storage_class, *ident)
            } else {
                Ok(array)
            }
        } else if let Some(ident) = &name {
            let is_function =
                matches!(self.arena[type_spec].kind, AstKind::Function { .. });

            if is_function && self.state.fn_param {
                self.function_parameter(type_spec, storage_class, *ident)
            } else if is_function
                && storage_class != Some(StorageClass::Typedef)
            {
                // A typedef can be used to declare more than one function.
                let type_spec = self.arena.alloc_clone(type_spec);
                let AstKind::Function { name, sym, .. } =
                    &mut self.arena[type_spec].kind
                else {
                    unreachable!()
                };

                if !self.state.backtracking {
                    let s = self.symtab.declare_sym(SymDecl {
                        id: self.state.scope,
                        name: ident.as_str(self.buf),
                        kind: SymKind::Function,
                        storage_class,
                        definition: None,
                        node: Some(type_spec),
                        token: *ident,
                    })?;

                    *sym = Some(s);
                }

                *name = Some(*ident);

                Ok(type_spec)
            } else {
                self.variable(type_spec, storage_class, *ident)
            }
        } else {
            Ok(type_spec)
        }
    }

    fn skip_declarator(&mut self, allow_name: bool) -> Result<(), Error> {
        let scope = self.state.scope;
        self.open_scope(ScopeKind::Block);
        let tmp_type_spec = self.alloc(AstKind::Void);
        let backtracking = self.state.backtracking;
        self.state.backtracking = true;
        self.declarator(tmp_type_spec, None, allow_name)?;
        self.state.backtracking = backtracking;

        loop {
            if self.state.scope == scope {
                break;
            } else {
                self.close_scope();
            }
        }

        Ok(())
    }

    #[inline]
    fn snapshot(&self) -> ParserState<'buf> {
        self.state.clone()
    }

    fn restore_state(&mut self, state: &ParserState<'buf>) {
        let buf = self.buf;
        let arena = std::mem::replace(&mut self.arena, AstArena::new(buf));
        let scope = self.state.scope;
        self.state = state.clone();
        self.arena = arena;
        self.state.scope = scope;
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn direct_declarator(
        &mut self,
        type_spec: AstId,
        storage_class: Option<StorageClass>,
        allow_name: bool,
    ) -> Result<AstId, Error> {
        let mut inner_type_spec = type_spec;
        let mut name: Option<Token> = None;

        // Without a name, these can be the parameters of a function.
        let is_params = (self.state.fn_param || !allow_name)
            && peek!(self, Tag::LeftParen)
            && (peek2!(self, Tag::RightParen) || self.is_type_after_next());

        if !is_params && accept!(self, Tag::LeftParen) {
            let start = self.snapshot();
            self.skip_declarator(allow_name)?;

            expect!(self, Tag::RightParen);

            inner_type_spec =
                self.type_suffix(inner_type_spec, storage_class, None)?;

            let end = self.snapshot();

            self.restore_state(&start);

            let decl =
                self.declarator(inner_type_spec, storage_class, allow_name)?;

            self.restore_state(&end);

            return Ok(decl);
        }

        if accept!(self, Tag::Identifier) {
            if !allow_name {
                return Err(error(Parsing(
                    ParsingError::AbstractDeclaratorCannotHaveIdentifier,
                )));
            }
            name = Some(*self.state.tokens[0].as_ref().unwrap());
        }

        inner_type_spec =
            self.type_suffix(inner_type_spec, storage_class, name)?;

        Ok(inner_type_spec)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn declarator(
        &mut self,
        mut type_spec: AstId,
        storage_class: Option<StorageClass>,
        allow_name: bool,
    ) -> Result<AstId, Error> {
        self.ignored_attributes()?;

        if peek!(self, Tag::Asterisk) {
            type_spec = self.pointer(type_spec)?;
        }

        self.direct_declarator(type_spec, storage_class, allow_name)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn abstract_declarator(
        &mut self,
        type_spec: AstId,
    ) -> Result<AstId, Error> {
        self.declarator(type_spec, None, false)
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
            return Err(error(Parsing(
                ParsingError::TypeNamesCannotHaveStorageClass,
            )));
        }

        let type_spec = self.abstract_declarator(specs.type_spec)?;
        Ok((type_spec, specs))
    }

    fn array_dimension(arena: &AstArena, expr: AstId) -> Result<usize, Error> {
        if !is_int_type(&arena[expr].ty) {
            return Err(error(Parsing(
                ParsingError::ArrayDimensionMustBeConstantIntegerExpression,
            )));
        }

        if is_const_unsigned_int_expr(arena, expr) {
            return Ok(const_unsigned_int_value(arena, expr) as usize);
        }

        if is_const_int_expr(arena, expr) {
            let v = const_int_value(arena, expr);
            return if v < 0 {
                Err(error(Parsing(
                    ParsingError::ArrayDimensionCannotBeNegative(v),
                )))
            } else {
                Ok(v as usize)
            };
        }

        Err(error(Parsing(
            ParsingError::ArrayDimensionMustBeConstantIntegerExpression,
        )))
    }

    fn is_aggregate(&self, type_spec: AstId) -> bool {
        matches!(
            &self.arena[type_spec].kind,
            AstKind::Array { .. } | AstKind::Struct { .. }
        )
    }

    fn is_struct(&self, type_spec: AstId) -> bool {
        matches!(&self.arena[type_spec].kind, AstKind::Struct { .. })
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
                AstKind::Variable { type_spec, .. } => !matches!(
                    &self.arena[*type_spec].kind,
                    AstKind::Array {
                        dimension: None,
                        ..
                    }
                ),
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
            AstKind::Array { dimension, .. } => dimension
                .map(|expr| Self::array_dimension(&self.arena, expr))
                .transpose(),
            AstKind::Struct { def, .. } => {
                let len = self.named_members(def).count();
                Ok(Some(if def.is_union { len.min(1) } else { len }))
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

    fn pointee_type_spec(&self, type_spec: AstId) -> Option<AstId> {
        match &self.arena[type_spec].kind {
            AstKind::Pointer { base_type_spec, .. } => Some(*base_type_spec),
            AstKind::Array { type_spec, .. } => Some(*type_spec),
            _ => None,
        }
    }

    fn member_type_spec(
        &self,
        type_spec: AstId,
        name: &Token,
    ) -> Option<AstId> {
        let AstKind::Struct { def, .. } = &self.arena[type_spec].kind else {
            return None;
        };

        def.member_nodes.get()?.iter().find_map(|&member| {
            match &self.arena[member].kind {
                AstKind::Variable {
                    name: member_name,
                    type_spec,
                    ..
                } if member_name.as_str(self.buf) == name.as_str(self.buf) => {
                    Some(*type_spec)
                }
                AstKind::Struct { .. } => self.member_type_spec(member, name),
                _ => None,
            }
        })
    }

    // Finds the declared type of an expression, as far as is needed to tell
    // which struct or union it has the type of. Types proper haven't been
    // worked out yet, but where the braces around a nested initialiser are left
    // out its meaning depends on this.
    fn expr_type_spec(&self, expr: AstId) -> Option<AstId> {
        match &self.arena[expr].kind {
            AstKind::Identifier { sym, .. } => {
                let node = self.symtab[(*sym)?].node?;
                match &self.arena[node].kind {
                    AstKind::Variable { type_spec, .. }
                    | AstKind::Parameter { type_spec, .. } => Some(*type_spec),
                    _ => Some(node),
                }
            }
            AstKind::Call { expr, .. } => {
                match &self.arena[self.expr_type_spec(*expr)?].kind {
                    AstKind::Function { type_spec, .. } => Some(*type_spec),
                    _ => None,
                }
            }
            AstKind::Member { expr, name } => {
                self.member_type_spec(self.expr_type_spec(*expr)?, name)
            }
            AstKind::Deref { expr } => match &self.arena[*expr].kind {
                AstKind::AddrOf { expr } => self.expr_type_spec(*expr),
                _ => self.pointee_type_spec(self.expr_type_spec(*expr)?),
            },
            AstKind::Subscript { left, right } => {
                [*left, *right].into_iter().find_map(|expr| {
                    self.pointee_type_spec(self.expr_type_spec(expr)?)
                })
            }
            AstKind::Add { left, right }
            | AstKind::Subtract { left, right } => {
                [*left, *right].into_iter().find_map(|expr| {
                    let type_spec = self.expr_type_spec(expr)?;
                    self.pointee_type_spec(type_spec).and(Some(type_spec))
                })
            }
            AstKind::Ternary { middle, right, .. } => self
                .expr_type_spec(*middle)
                .or_else(|| self.expr_type_spec(*right)),
            AstKind::Assign { left: expr, .. }
            | AstKind::CompoundAssign { left: expr, .. }
            | AstKind::PreIncr { expr }
            | AstKind::PreDecr { expr }
            | AstKind::PostIncr { expr }
            | AstKind::PostDecr { expr } => self.expr_type_spec(*expr),
            AstKind::Comma { right, .. } => self.expr_type_spec(*right),
            AstKind::Cast { type_spec, .. } => *type_spec,
            AstKind::CompoundLiteral { type_spec, .. } => Some(*type_spec),
            _ => None,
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
        self.restore_state(&start);

        Ok(self.expr_type_spec(expr).is_some_and(|type_spec| {
            matches!(
                &self.arena[type_spec].kind,
                AstKind::Struct { def: other, .. } if *other == def
            )
        }))
    }

    fn build_initialiser_for_aggregate(&mut self, type_spec: AstId) -> AstId {
        self.alloc(AstKind::CompoundInitialiser(CompoundInitialiser {
            type_spec,
            initialisers: Vec::new(),
        }))
    }

    fn build_initialiser_for(&mut self, type_spec: AstId) -> AstId {
        if self.is_aggregate(type_spec) {
            self.build_initialiser_for_aggregate(type_spec)
        } else {
            self.alloc(AstKind::Initialiser {
                type_spec,
                value: None,
            })
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn init_declarator(&mut self, specs: &DeclSpecs) -> Result<AstId, Error> {
        let DeclSpecs {
            type_spec,
            storage_class,
            is_inline,
            ..
        } = *specs;
        let decl = self.declarator(type_spec, storage_class, true)?;

        if peek!(self, Tag::Attribute) {
            self.declaration_attributes(decl)?;
        }

        if !matches!(
            self.arena[decl].kind,
            AstKind::Variable { .. }
                | AstKind::Typedef { .. }
                | AstKind::Function { name: Some(_), .. }
        ) {
            return Err(self.error_at_next(ParsingError::MissingName));
        }
        self.align_declaration(decl, specs)?;
        self.set_thread_local(decl, specs)?;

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
                    return Err(self.error_at_next(ParsingError::InvalidInline));
                }
            }
        }

        let is_typedef_function =
            matches!(self.arena[type_spec].kind, AstKind::Function { .. });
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
                    self.symtab.update_sym(
                        self.state.scope,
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
                let ts = *ts;
                let definition = self.determine_definition_type(storage_class);
                let s = *sym;

                if let Some(s) = s {
                    self.symtab.update_sym(
                        self.state.scope,
                        s,
                        definition,
                        *name,
                    )?;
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
            let fn_param = self.state.fn_param;
            self.state.scope = self.arena[decl].scope;
            self.state.fn_param = true;

            while !peek!(self, Tag::LeftBrace) {
                self.parameter_declaration(&mut params)?;
            }

            self.state.scope = scope;
            self.state.fn_param = fn_param;
        }

        for &param in &params {
            if let AstKind::Parameter {
                name, sym: None, ..
            } = self.arena[param].kind
            {
                return Err(error_at(
                    name.loc,
                    Parsing(ParsingError::MissingParameterType(
                        name.to_string(self.buf),
                    )),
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
            let decl = self.parameter_declarator(&specs)?;
            let AstKind::Parameter { name, .. } = self.arena[decl].kind else {
                return Err(self.error_at_next(ParsingError::MissingName));
            };
            let name = name.as_str(self.buf);

            let param = params.iter_mut().find(|param| {
                matches!(&self.arena[**param].kind,
                    AstKind::Parameter { name: other, .. }
                        if other.as_str(self.buf) == name)
            });
            let Some(param) = param else {
                let class =
                    Parsing(ParsingError::UndeclaredIdentifier(name.into()));
                return Err(match token {
                    Some(token) => error_at(token.loc, class),
                    None => error(class),
                });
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
        if matches!(
            &self.arena[initialiser].kind,
            AstKind::CompoundInitialiser(_)
        ) {
            if self.string_initialiser(initialiser, ts)? {
            } else if peek!(self, Tag::ConstString, _)
                || (self.is_struct(ts) && !peek!(self, Tag::LeftBrace))
            {
                // A string which can't initialise this is left to
                // the type checker to reject.
                let value = Some(self.assignment_expr()?);
                self.arena[initialiser].kind = AstKind::Initialiser {
                    type_spec: ts,
                    value,
                };
            } else {
                self.aggregate_initialiser_braced(initialiser)?;
            }
        } else {
            self.initialiser(initialiser, ts)?;
        }
        Ok(())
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

            if let AstKind::Function { block, .. } = &self.arena[decl].kind
                && block.is_some()
            {
                if decls.len() > 1 {
                    return Err(error(Parsing(
                            ParsingError::ADeclaratorListCannotContainFunctionDefinition,
                        )));
                } else {
                    return Ok(decls);
                }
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

        let specs = self.declaration_specifiers()?;

        // Without a name this only declares something if it's a struct or enum.
        if !specs.is_inline && accept!(self, Tag::Semicolon) {
            return Ok(if self.is_struct(specs.type_spec) {
                vec![specs.type_spec]
            } else {
                vec![]
            });
        }

        self.init_declarator_list(&specs)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn static_assert(&mut self) -> Result<(), Error> {
        expect!(self, Tag::StaticAssert);
        let token = self.state.tokens[0].unwrap();

        expect!(self, Tag::LeftParen);
        let value = self.constant(&token)?;
        expect!(self, Tag::Comma);
        let message = self.message()?;
        expect!(self, Tag::RightParen);

        if value == 0 {
            return Err(error_at(
                token.loc,
                Parsing(ParsingError::StaticAssertionFailed(message)),
            ));
        }

        expect!(self, Tag::Semicolon);
        Ok(())
    }

    fn message(&mut self) -> Result<String, Error> {
        if !peek!(self, Tag::ConstString, _) {
            return Err(self.error_at_next(ParsingError::ExpectedMessage));
        }

        let bytes = self.string_bytes()?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn is_storage_class(&self) -> bool {
        peek!(self, Tag::Static)
            || peek!(self, Tag::Extern)
            || peek!(self, Tag::Auto)
            || peek!(self, Tag::Register)
            || peek!(self, Tag::TypeDef)
    }

    fn is_declspec(&self) -> bool {
        self.is_type_spec()
            || self.is_type_qualifier()
            || self.is_storage_class()
            || peek!(self, Tag::Inline)
            || peek!(self, Tag::AlignAs)
            || peek!(self, Tag::ThreadLocal)
            || peek!(self, Tag::Attribute)
            || self.typedef_at(1).is_some()
    }

    // Whether a declaration is next in a block.
    fn is_declaration(&mut self) -> Result<bool, Error> {
        // Attributes on their own are a statement.
        if peek!(self, Tag::Attribute) {
            let start = self.snapshot();
            self.attributes()?;
            let is_statement = peek!(self, Tag::Semicolon);
            self.restore_state(&start);
            return Ok(!is_statement);
        }

        // A label can have the same name as a type.
        Ok(peek!(self, Tag::StaticAssert)
            || (self.is_declspec() && !self.is_label()))
    }

    fn is_type_after_next(&self) -> bool {
        self.typedef_at(2).is_some()
            || self.state.tokens[2].as_ref().is_some_and(|token| {
                Self::is_type_spec_tag(&token.tag)
                    || Self::is_type_qualifier_tag(&token.tag)
            })
    }

    // The type which one of the next tokens stands for, if it names one.
    fn typedef_at(&self, idx: usize) -> Option<AstId> {
        let token = self.state.tokens[idx].as_ref()?;

        if !matches!(token.tag, Tag::Identifier) {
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

    fn normalise_type_spec(
        &mut self,
        type_specs: &[String],
    ) -> Result<AstId, Error> {
        let mut is_signed = false;
        let mut is_unsigned = false;
        let mut has_int = false;
        let mut long_count = 0;
        let mut has_double = false;
        let mut has_char = false;
        let mut has_short = false;

        for spec in type_specs {
            match spec.as_str() {
                "signed" => {
                    if is_unsigned || is_signed || has_double {
                        return Err(error(Parsing(
                            ParsingError::InvalidTypeSpecifier,
                        )));
                    }
                    is_signed = true;
                }
                "unsigned" => {
                    if is_signed || is_unsigned || has_double {
                        return Err(error(Parsing(
                            ParsingError::InvalidTypeSpecifier,
                        )));
                    }
                    is_unsigned = true;
                }
                "int" => {
                    if has_int || has_double || has_char {
                        return Err(error(Parsing(
                            ParsingError::InvalidTypeSpecifier,
                        )));
                    }
                    has_int = true;
                }
                "long" => {
                    if long_count >= 2 || has_double || has_char || has_short {
                        return Err(error(Parsing(
                            ParsingError::InvalidTypeSpecifier,
                        )));
                    }
                    long_count += 1;
                }
                "short" => {
                    if has_short || has_double || has_char || long_count > 0 {
                        return Err(error(Parsing(
                            ParsingError::InvalidTypeSpecifier,
                        )));
                    }
                    has_short = true;
                }
                "float" => {
                    if type_specs.len() > 1 {
                        return Err(error(Parsing(
                            ParsingError::InvalidTypeSpecifier,
                        )));
                    }
                    let node = self.alloc(AstKind::Double);
                    self.arena[node].ty = float_type();
                    return Ok(node);
                }
                "double" => {
                    if has_double || has_short {
                        return Err(error(Parsing(
                            ParsingError::InvalidTypeSpecifier,
                        )));
                    }
                    has_double = true;
                }
                "char" => {
                    if has_char
                        || has_int
                        || has_double
                        || has_short
                        || long_count > 0
                    {
                        return Err(error(Parsing(
                            ParsingError::InvalidTypeSpecifier,
                        )));
                    }
                    has_char = true;
                }
                "void" => {
                    if type_specs.len() > 1 {
                        return Err(error(Parsing(
                            ParsingError::InvalidTypeSpecifier,
                        )));
                    }
                    return Ok(self.alloc(AstKind::Void));
                }
                "_Bool" => {
                    if type_specs.len() > 1 {
                        return Err(error(Parsing(
                            ParsingError::InvalidTypeSpecifier,
                        )));
                    }
                    let node = self.alloc(AstKind::Int);
                    self.arena[node].ty = bool_type();
                    return Ok(node);
                }
                "__builtin_va_list" => {
                    if type_specs.len() > 1 {
                        return Err(error(Parsing(
                            ParsingError::InvalidTypeSpecifier,
                        )));
                    }
                    let node = self.alloc(AstKind::VaList);
                    self.arena[node].ty = abi().va_list_type();
                    return Ok(node);
                }
                _ => unreachable!("unexpected token tag"),
            }
        }

        if has_double {
            if is_signed || is_unsigned || has_int || has_char {
                return Err(error(Parsing(ParsingError::InvalidTypeSpecifier)));
            }

            let ty = if long_count == 1 {
                long_double_type()
            } else if long_count == 0 {
                double_type()
            } else {
                return Err(error(Parsing(ParsingError::InvalidTypeSpecifier)));
            };

            let node = self.alloc(AstKind::Double);
            self.arena[node].ty = ty;
            return Ok(node);
        }

        if has_char {
            // Plain char is a distinct type from both signed and unsigned char.
            let ty = if is_signed {
                signed_char_type()
            } else if is_unsigned {
                unsigned_char_type()
            } else {
                char_type()
            };

            let node = self.alloc(AstKind::Char);
            self.arena[node].ty = ty;
            return Ok(node);
        }

        if !is_unsigned {
            is_signed = true;
        }

        let ty = match long_count {
            _ if has_short => short_type(is_signed),
            0 => int_type(is_signed),
            1 => long_type(is_signed),
            2 => long_long_type(is_signed),
            _ => unreachable!(),
        };

        let node = self.alloc(AstKind::Int);
        self.arena[node].ty = ty;
        Ok(node)
    }

    // Those of anything which can't be inline or thread-local.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn object_specifiers(&mut self) -> Result<DeclSpecs, Error> {
        let specs = self.declaration_specifiers()?;

        if specs.is_inline {
            return Err(self.error_at_next(ParsingError::InvalidInline));
        }
        if let Some(token) = specs.thread_local {
            return Err(error_at(
                token.loc,
                Parsing(ParsingError::InvalidThreadLocal),
            ));
        }

        Ok(specs)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn declaration_specifiers(&mut self) -> Result<DeclSpecs, Error> {
        let mut type_specs: Vec<String> = vec![];
        let mut storage_classes: Vec<StorageClass> = vec![];
        // A struct, union, enum or typedef, which can't be combined with others.
        let mut complete_spec: Option<AstId> = None;
        let mut is_typedef = false;
        let mut qualifiers = 0;
        let mut is_inline = false;
        let mut attributes = Attributes::default();
        let mut attributes_at = None;
        let mut alignment = None;
        let mut thread_local = None;

        loop {
            if self.is_type_spec() {
                let is_enum = peek!(self, Tag::Enum);
                let is_tagged = is_enum
                    || peek!(self, Tag::Struct)
                    || peek!(self, Tag::Union);

                if complete_spec.is_some()
                    || (is_tagged && !type_specs.is_empty())
                {
                    return Err(
                        self.error_at_next(ParsingError::InvalidTypeSpecifier)
                    );
                }

                if is_enum {
                    complete_spec = Some(self.enum_specifier()?);
                } else if is_tagged {
                    complete_spec = Some(self.struct_specifier()?);
                } else {
                    type_specs.push(self.type_specifier()?);
                }
            } else if type_specs.is_empty()
                && complete_spec.is_none()
                && let Some(type_spec) = self.typedef_at(1)
            {
                expect!(self, Tag::Identifier);
                complete_spec = Some(type_spec);
                is_typedef = true;
            } else if self.is_type_qualifier() {
                qualifiers |= self.type_qualifier()?;
            } else if self.is_storage_class() {
                storage_classes.push(self.storage_class()?);
            } else if thread_local.is_none() && accept!(self, Tag::ThreadLocal)
            {
                thread_local = self.state.tokens[0];
            } else if accept!(self, Tag::Inline) {
                is_inline = true;
            } else if peek!(self, Tag::AlignAs) {
                let asked = self.align_as()?;
                alignment = Some(asked.stricter(alignment));
            } else if peek!(self, Tag::Attribute) {
                attributes_at = self.state.tokens[1];
                attributes.merge(self.attributes()?);
            } else {
                break;
            }
        }

        if type_specs.is_empty() && complete_spec.is_none() {
            return Err(self.error_at_next(ParsingError::InvalidTypeSpecifier));
        }

        let type_spec = match complete_spec {
            Some(type_spec) => type_spec,
            None => self.normalise_type_spec(&type_specs)?,
        };
        let type_spec = self.qualified(type_spec, qualifiers, is_typedef)?;

        if let Some(token) = attributes_at {
            if attributes.is_packed {
                return Err(error_at(
                    token.loc,
                    Parsing(ParsingError::UnsupportedAttribute(
                        "packed".to_string(),
                    )),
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
            return Err(error(Parsing(ParsingError::InvalidStorageClass)));
        }

        Ok(DeclSpecs {
            type_spec,
            storage_class: storage_classes.first().copied(),
            is_inline,
            is_typedef,
            alignment,
            thread_local,
        })
    }

    fn error_at_next(&self, class: ParsingError) -> Error {
        match &self.state.tokens[1] {
            Some(tok) => error_at(tok.loc, Parsing(class)),
            None => error(Parsing(class)),
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn struct_specifier(&mut self) -> Result<AstId, Error> {
        let is_union = accept!(self, Tag::Union);
        if !is_union {
            expect!(self, Tag::Struct);
        }
        let mut attributes = self.attributes()?;

        let tag = if peek!(self, Tag::LeftBrace) {
            None
        } else {
            expect!(self, Tag::Identifier);
            self.state.tokens[0]
        };

        let is_definition = peek!(self, Tag::LeftBrace);
        let scope = self.state.scope;

        // A definition, or a tag on its own, always declares the tag in this
        // scope. Otherwise it refers to the one in scope, if there is one.
        let def = match &tag {
            Some(tag) => {
                let name = tag.as_str(self.buf);
                let visible = if is_definition || peek!(self, Tag::Semicolon) {
                    None
                } else {
                    self.symtab.get_tag(scope, name)
                };
                let def = match visible {
                    Some(TagDef::Struct(def)) => Some(def),
                    Some(TagDef::Enum(_)) => None,
                    None => {
                        self.symtab.declare_struct_tag(scope, name, is_union)
                    }
                };
                def.ok_or(error_at(
                    tag.loc,
                    TypeChecking(TypeCheckingError::TagKindMismatch),
                ))?
            }
            None => StructRef::new(StructType::new(None, is_union)),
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
                    TypeChecking(TypeCheckingError::TagRedefinition),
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
            is_union,
            members,
        }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn enum_specifier(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::Enum);
        self.ignored_attributes()?;

        let tag = if peek!(self, Tag::LeftBrace) {
            None
        } else {
            expect!(self, Tag::Identifier);
            self.state.tokens[0]
        };
        let scope = self.state.scope;

        let ty = if peek!(self, Tag::LeftBrace) {
            let has_negative = self.enumerator_list()?;
            let ty = int_type(has_negative);

            if let Some(tag) = &tag {
                let name = tag.as_str(self.buf);
                if !self.symtab.declare_enum_tag(scope, name, &ty) {
                    return Err(error_at(
                        tag.loc,
                        Parsing(ParsingError::EnumRedefinition(
                            name.to_string(),
                        )),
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
                        TypeChecking(TypeCheckingError::TagKindMismatch),
                    ));
                }
                None => {
                    return Err(error_at(
                        tag.loc,
                        Parsing(ParsingError::UndefinedEnum(name.to_string())),
                    ));
                }
            }
        };

        let node = self.alloc(AstKind::Enum);
        self.arena[node].ty = ty;
        Ok(node)
    }

    // Returns whether any of the enumerators are negative.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn enumerator_list(&mut self) -> Result<bool, Error> {
        let mut has_negative = false;
        let mut value: i64 = 0;

        expect!(self, Tag::LeftBrace);

        if peek!(self, Tag::RightBrace) {
            return Err(self.error_at_next(ParsingError::EmptyEnumeratorList));
        }

        while !accept!(self, Tag::RightBrace) {
            expect!(self, Tag::Identifier);
            let token = self.state.tokens[0].unwrap();
            let name = token.as_str(self.buf);
            self.ignored_attributes()?;

            if accept!(self, Tag::Assign) {
                value = self.constant(&token)?;
            }

            let Ok(int_value) = i32::try_from(value) else {
                return Err(error_at(
                    token.loc,
                    Parsing(ParsingError::EnumeratorOutOfRange(
                        name.to_string(),
                    )),
                ));
            };

            let node = self.alloc(AstKind::ConstInt(int_value));
            self.arena[node].ty = int_type(true);
            self.symtab.declare_sym(SymDecl {
                id: self.state.scope,
                name,
                kind: SymKind::Enumerator,
                storage_class: None,
                definition: None,
                node: Some(node),
                token,
            })?;

            has_negative |= value < 0;
            value += 1;

            if !peek!(self, Tag::RightBrace) {
                expect!(self, Tag::Comma);
            }
        }

        Ok(has_negative)
    }

    // The value of an integer constant expression. Errors are reported at the
    // given token.
    fn constant(&mut self, token: &Token) -> Result<i64, Error> {
        let expr = self.assignment_expr()?;
        self.constant_value(expr, token)
    }

    fn constant_value(
        &mut self,
        expr: AstId,
        token: &Token,
    ) -> Result<i64, Error> {
        eval_while_parsing(&mut self.arena, self.symtab, expr)?;

        if is_int_type(&self.arena[expr].ty) {
            if is_const_int_expr(&self.arena, expr) {
                return Ok(const_int_value(&self.arena, expr));
            }
            if is_const_unsigned_int_expr(&self.arena, expr) {
                let value = const_unsigned_int_value(&self.arena, expr);
                return Ok(i64::try_from(value).unwrap_or(i64::MAX));
            }
        }

        Err(error_at(
            token.loc,
            Semantic(SemanticError::NotAConstExpression),
        ))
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

                let name = self.state.tokens[1]
                    .ok_or(error(Parsing(ParsingError::UnexpectedEof)))?;
                self.advance()?;

                let name_str = attribute_name(name.as_str(self.buf));
                match name_str {
                    "packed" => attributes.is_packed = true,
                    "aligned" => {
                        let alignment = self.alignment(&name)?;
                        attributes.alignment =
                            attributes.alignment.max(alignment);
                    }
                    _ if UNSUPPORTED_ATTRIBUTES.contains(&name_str) => {
                        return Err(error_at(
                            name.loc,
                            Parsing(ParsingError::UnsupportedAttribute(
                                name_str.to_string(),
                            )),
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
            Parsing(ParsingError::UnsupportedAttribute(name.to_string())),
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
        let is_type_name = self.is_type_after_next();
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

    fn alignment(&mut self, name: &Token) -> Result<u32, Error> {
        if !accept!(self, Tag::LeftParen) {
            return Ok(DEFAULT_ALIGNMENT);
        }

        let alignment = self.constant(name)?;
        expect!(self, Tag::RightParen);

        Self::checked_alignment(alignment, name)
    }

    fn checked_alignment(alignment: i64, name: &Token) -> Result<u32, Error> {
        if (1..=MAX_ALIGNMENT).contains(&alignment)
            && alignment.count_ones() == 1
        {
            Ok(alignment as u32)
        } else {
            Err(error_at(
                name.loc,
                Parsing(ParsingError::UnsupportedAlignment),
            ))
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
                return Err(error(Parsing(ParsingError::UnexpectedEof)));
            } else {
                self.advance()?;
            }
        }

        Ok(())
    }

    // Reads the attributes of something other than a struct or its members.
    fn declaration_attributes(&mut self, decl: AstId) -> Result<(), Error> {
        let token = self.state.tokens[1].unwrap();
        let attributes = self.attributes()?;

        let type_spec = match &self.arena[decl].kind {
            AstKind::Variable { sym, .. } => {
                self.align_symbol(*sym, attributes.alignment);
                return Ok(());
            }
            AstKind::Typedef { type_spec, .. } => {
                // This is the only name which the struct has.
                if let AstKind::Struct {
                    tag: None,
                    members: Some(_),
                    def,
                    ..
                } = &self.arena[*type_spec].kind
                {
                    def.name_alignment.set(attributes.alignment);
                    return Ok(());
                }
                *type_spec
            }
            _ => decl,
        };

        self.expect_natural(type_spec, attributes.alignment, &token)
    }

    // The only alignment which can be asked for is what the type already has.
    fn expect_natural(
        &mut self,
        type_spec: AstId,
        alignment: u32,
        token: &Token,
    ) -> Result<(), Error> {
        if alignment > 1
            && self.natural_alignment(type_spec, token)? < alignment as i64
        {
            Err(error_at(
                token.loc,
                Parsing(ParsingError::UnsupportedAlignment),
            ))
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
    ) -> Result<u32, Error> {
        let Some(alignment) = &specs.alignment else {
            return Ok(0);
        };

        if alignment.is_alignas && alignment.value > 0 {
            // The type might not be complete yet, and need no more than this
            // so far.
            let ty =
                type_while_parsing(&mut self.arena, self.symtab, type_spec)?;

            if alignment_of(&ty) > alignment.value as usize {
                return Err(error_at(
                    alignment.token.loc,
                    Parsing(ParsingError::AlignmentTooSmall),
                ));
            }
        }

        Ok(alignment.value)
    }

    fn expect_no_alignment(&mut self, specs: &DeclSpecs) -> Result<(), Error> {
        match &specs.alignment {
            None => Ok(()),
            Some(alignment) if alignment.is_alignas => Err(error_at(
                alignment.token.loc,
                Parsing(ParsingError::MisplacedAlignment),
            )),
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
            return Err(error_at(
                token.loc,
                Parsing(ParsingError::InvalidThreadLocal),
            ));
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

    fn align_symbol(&mut self, sym: Option<SymId>, alignment: u32) {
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
            return Err(self.error_at_next(ParsingError::EmptyMemberList));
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
            return Err(self.error_at_next(ParsingError::EmptyMemberList));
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
            return Err(self.error_at_next(ParsingError::InvalidStorageClass));
        }

        if self.is_anonymous_member(&specs) {
            expect!(self, Tag::Semicolon);
            let alignment = self.object_alignment(type_spec, &specs)?;
            members.push(MemberDecl {
                node: type_spec,
                attributes: Attributes {
                    is_packed: false,
                    alignment,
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
                is_packed: false,
                alignment: self.object_alignment(member_type_spec, &specs)?,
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
        let fn_param = self.state.fn_param;
        let backtracking = self.state.backtracking;

        // Members aren't symbols, so the declarator mustn't declare any.
        self.state.fn_param = false;
        self.state.backtracking = true;
        let decl = self.declarator(type_spec, None, true);

        self.state.scope = scope;
        self.state.fn_param = fn_param;
        self.state.backtracking = backtracking;

        let decl = decl?;
        if matches!(&self.arena[decl].kind, AstKind::Variable { .. }) {
            Ok(decl)
        } else {
            Err(self.error_at_next(ParsingError::InvalidMemberDeclarator))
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
            return Err(error_at(
                token.loc,
                Parsing(ParsingError::InvalidBitFieldWidth),
            ));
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

        let fn_param = self.state.fn_param;
        self.state.fn_param = true;

        if !accept!(self, Tag::RightParen) {
            if peek!(self, Tag::Void) && peek2!(self, Tag::RightParen) {
                expect!(self, Tag::Void);
                expect!(self, Tag::RightParen);
            } else {
                loop {
                    params.push(self.parameter()?);

                    if accept!(self, Tag::RightParen) {
                        break;
                    }

                    expect!(self, Tag::Comma);

                    if accept!(self, Tag::Ellipsis) {
                        is_variadic = true;
                        expect!(self, Tag::RightParen);
                        break;
                    }
                }
            }
        }

        // The void can also come from a typedef.
        if let [param] = params[..]
            && !is_variadic
            && matches!(self.arena[param].kind, AstKind::Void)
        {
            params.clear();
        }

        self.state.fn_param = fn_param;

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
            expect!(self, Tag::Identifier);
            let name = self.state.tokens[0].unwrap();
            // The type is replaced once it's known.
            let type_spec = self.alloc(AstKind::Int);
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

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn parameter(&mut self) -> Result<AstId, Error> {
        let specs = self.parameter_specifiers()?;
        self.parameter_declarator(&specs)
    }

    fn parameter_specifiers(&mut self) -> Result<DeclSpecs, Error> {
        let specs = self.object_specifiers()?;

        if specs.storage_class.is_some() {
            if let Some(StorageClass::Register) = specs.storage_class {
            } else {
                return Err(error(Parsing(ParsingError::InvalidStorageClass)));
            }
        }

        self.expect_no_alignment(&specs)?;
        Ok(specs)
    }

    fn parameter_declarator(
        &mut self,
        specs: &DeclSpecs,
    ) -> Result<AstId, Error> {
        let param =
            self.declarator(specs.type_spec, specs.storage_class, true)?;
        self.ignored_attributes()?;

        Ok(param)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn function(
        &mut self,
        type_spec: AstId,
        storage_class: Option<StorageClass>,
        name: Option<Token>,
    ) -> Result<AstId, Error> {
        // The parameters are also in scope in the body, which goes back to this
        // scope using that of the function's node.
        self.open_scope(ScopeKind::Function);
        let ParameterList {
            params,
            is_variadic,
            has_prototype,
        } = self.parameter_list()?;
        let mut sym: Option<SymId> = None;
        let is_typedef = storage_class == Some(StorageClass::Typedef);
        let is_param = self.state.fn_param;

        if let Some(ident) = &name
            && !self.state.backtracking
            && !is_typedef
            && !is_param
        {
            sym = Some(self.symtab.declare_sym(SymDecl {
                id: self.symtab.parent_of(self.state.scope),
                name: ident.as_str(self.buf),
                kind: SymKind::Function,
                storage_class,
                definition: if peek!(self, Tag::LeftBrace) {
                    Some(Definition::Concrete)
                } else {
                    None
                },
                node: None,
                token: *ident,
            })?);
        }

        let decl = self.alloc(AstKind::Function {
            name: name.filter(|_| !is_typedef && !is_param),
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
            return self.function_parameter(decl, storage_class, name);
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
        storage_class: Option<StorageClass>,
        name: Token,
    ) -> Result<AstId, Error> {
        let pointer = self.alloc(AstKind::Pointer {
            base_type_spec: type_spec,
        });
        self.variable(pointer, storage_class, name)
    }

    fn determine_definition_type(
        &self,
        storage_class: Option<StorageClass>,
    ) -> Option<Definition> {
        if peek!(self, Tag::Assign) {
            Some(Definition::Concrete)
        } else if let Some(StorageClass::Static) = storage_class {
            Some(Definition::Tentative)
        } else if let Some(StorageClass::Extern) = storage_class {
            None
        } else if !self.symtab.has_parent(self.state.scope) {
            Some(Definition::Tentative)
        } else {
            None
        }
    }

    fn peek_designator(&self) -> bool {
        peek!(self, Tag::Dot) || peek!(self, Tag::LeftBracket)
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
                expect!(self, Tag::LeftBracket);
                let token = self.state.tokens[0].unwrap();
                let index = self.constant(&token)?;
                expect!(self, Tag::RightBracket);

                let len = self.max_initialisers(type_spec)?;
                usize::try_from(index)
                    .ok()
                    .filter(|index| len.is_none_or(|len| *index < len))
                    .ok_or(error_at(
                        token.loc,
                        Parsing(ParsingError::DesignatorOutOfRange),
                    ))
            }
            AstKind::Struct { def, .. } if peek!(self, Tag::Dot) => {
                let def = def.clone();
                if def.member_nodes.get().is_none() {
                    return Err(self.error_at_next(
                        ParsingError::InitialisingIncompleteType,
                    ));
                }

                let start = self.snapshot();
                expect!(self, Tag::Dot);
                expect!(self, Tag::Identifier);
                let name = self.state.tokens[0].unwrap();

                let Some((index, is_anonymous)) =
                    self.member_index(&def, &name)
                else {
                    return Err(error_at(
                        name.loc,
                        TypeChecking(TypeCheckingError::NoSuchMember(
                            name.to_string(self.buf),
                        )),
                    ));
                };

                // The same name is then looked for in the anonymous one.
                if is_anonymous {
                    self.restore_state(&start);
                }
                Ok(index)
            }
            _ => Err(self.error_at_next(ParsingError::InvalidDesignator)),
        }
    }

    // What an initialiser for only part of an aggregate adds to, if there has
    // already been one for it.
    fn partial_initialiser(
        &mut self,
        existing: AstId,
        type_spec: AstId,
    ) -> Result<AstId, Error> {
        let bytes = match &self.arena[existing].kind {
            AstKind::CompoundInitialiser(_) => return Ok(existing),
            AstKind::Initialiser {
                value: Some(value), ..
            } if let AstKind::ConstString(bytes) = &self.arena[*value].kind => {
                bytes.clone()
            }
            // Only some of an expression's value can't be used.
            _ => return Ok(self.build_initialiser_for_aggregate(type_spec)),
        };

        // Each character of a string can be replaced.
        let len = self.max_initialisers(type_spec)?.unwrap_or(bytes.len());
        let elem_type_spec = self.elem_type_spec(type_spec, 0);
        let mut initialisers = Vec::new();
        for (index, byte) in bytes.into_iter().take(len).enumerate() {
            let char = self.alloc(AstKind::ConstInt(byte as i32));
            self.arena[char].ty = int_type(true);
            let value = self.alloc(AstKind::Initialiser {
                type_spec: elem_type_spec,
                value: Some(char),
            });
            initialisers.push(ElementInitialiser { index, value });
        }

        Ok(
            self.alloc(AstKind::CompoundInitialiser(CompoundInitialiser {
                type_spec,
                initialisers,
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
            return Err(error(Parsing(if is_incomplete {
                ParsingError::InitialisingIncompleteType
            } else {
                ParsingError::ExcessElementsInInitialiser
            })));
        }

        // Only one member of a union can be initialised.
        let is_union = matches!(
            &self.arena[type_spec].kind,
            AstKind::Struct { def, .. } if def.is_union
        );
        if is_union {
            ci.initialisers.retain(|elem| elem.index == index);
        }

        let elem_type_spec = self.elem_type_spec(type_spec, index);

        let elem = match ci.get(index) {
            Some(existing) if self.is_aggregate(elem_type_spec) => {
                self.partial_initialiser(existing, elem_type_spec)?
            }
            _ => self.build_initialiser_for(elem_type_spec),
        };
        ci.set(index, elem);

        if is_designated && self.peek_designator() {
            if !self.is_aggregate(elem_type_spec) {
                return Err(self.error_at_next(ParsingError::InvalidDesignator));
            }
            self.aggregate_initialiser(elem)?;
        } else {
            if is_designated {
                expect!(self, Tag::Assign);
            }
            self.initialiser(elem, elem_type_spec)?;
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
        ci.initialisers.clear();

        expect!(self, Tag::LeftBrace);

        if peek!(self, Tag::RightBrace) {
            // It doesn't say how long an array is.
            if matches!(
                self.arena[ci.type_spec].kind,
                AstKind::Array {
                    dimension: None,
                    ..
                }
            ) {
                return Err(error(Parsing(ParsingError::EmptyInitialiserList)));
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

        // An array without a length is as long as it needs to be.
        if let AstKind::Array {
            dimension: None,
            len,
            ..
        } = &self.arena[ci.type_spec].kind
        {
            len.set(ci.initialisers.last().map_or(0, |elem| elem.index + 1));
        }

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
                || peek2!(self, Tag::RightBrace)
                || peek2!(self, Tag::Dot)
                || peek2!(self, Tag::LeftBracket);
            if is_last {
                break;
            }
            expect!(self, Tag::Comma);
        }

        self.arena[initialiser].kind = AstKind::CompoundInitialiser(ci);

        Ok(())
    }

    fn is_char_array(&self, type_spec: AstId) -> bool {
        if let AstKind::Array {
            type_spec: elem_type_spec,
            ..
        } = &self.arena[type_spec].kind
        {
            matches!(&self.arena[*elem_type_spec].kind, AstKind::Char)
        } else {
            false
        }
    }

    fn accept_string_initialiser(
        &mut self,
        type_spec: AstId,
    ) -> Result<Option<AstId>, Error> {
        let is_braced =
            peek!(self, Tag::LeftBrace) && peek2!(self, Tag::ConstString, _);

        if !self.is_char_array(type_spec)
            || !(is_braced || peek!(self, Tag::ConstString, _))
        {
            return Ok(None);
        }

        let start = self.snapshot();

        if is_braced {
            expect!(self, Tag::LeftBrace);
        }

        let string = self.const_string()?;

        let is_whole = if is_braced {
            accept!(self, Tag::Comma);
            accept!(self, Tag::RightBrace)
        } else {
            peek!(self, Tag::Comma)
                || peek!(self, Tag::RightBrace)
                || peek!(self, Tag::Semicolon)
        };

        if is_whole {
            Ok(Some(string))
        } else {
            self.restore_state(&start);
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

        if let AstKind::Array {
            dimension: None,
            len,
            ..
        } = &self.arena[type_spec].kind
            && let AstKind::ConstString(bytes) = &self.arena[string].kind
        {
            len.set(bytes.len() + 1);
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
                type_spec,
                initialisers,
            }),
        };

        Ok(())
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn expr_initialiser(
        &mut self,
        initialiser: AstId,
        _type_spec: AstId,
    ) -> Result<(), Error> {
        let expr = self.assignment_expr()?;

        match &mut self.arena[initialiser].kind {
            AstKind::Initialiser {
                type_spec: _,
                value,
            } => {
                *value = Some(expr);
            }
            _ => {
                todo!()
            }
        }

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
                self.arena[initialiser].kind = AstKind::Initialiser {
                    type_spec,
                    value: None,
                };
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
        match &self.arena[type_spec].kind {
            AstKind::Array {
                dimension: None, ..
            } => self.arena.alloc_clone(type_spec),
            _ => type_spec,
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn variable(
        &mut self,
        type_spec: AstId,
        storage_class: Option<StorageClass>,
        name: Token,
    ) -> Result<AstId, Error> {
        if storage_class == Some(StorageClass::Typedef) {
            return self.typedef(type_spec, name);
        }

        let type_spec = self.own_type_spec(type_spec);

        let sym = if !self.state.backtracking {
            Some(self.symtab.declare_sym(SymDecl {
                id: self.state.scope,
                name: name.as_str(self.buf),
                kind: SymKind::Variable,
                storage_class,
                definition: None,
                node: None,
                token: name,
            })?)
        } else {
            None
        };

        let var = if self.state.fn_param {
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
        let scope = self.state.scope;
        let mut previous = None;

        if !self.state.backtracking {
            let existing = self
                .symtab
                .current_scope_decl(scope, name.as_str(self.buf))
                .filter(|&sym| self.symtab[sym].kind == SymKind::Typedef);

            // It can be repeated, as long as the type is the same.
            if let Some(sym) = existing {
                previous = self.symtab[sym].node;
            } else {
                self.symtab.declare_sym(SymDecl {
                    id: scope,
                    name: name.as_str(self.buf),
                    kind: SymKind::Typedef,
                    storage_class: Some(StorageClass::Typedef),
                    definition: None,
                    node: Some(type_spec),
                    token: name,
                })?;
            }
        }

        Ok(self.alloc(AstKind::Typedef {
            name,
            type_spec,
            previous,
        }))
    }

    fn is_type_spec(&self) -> bool {
        Self::is_type_spec_tag(&peek_tag!(self))
    }

    fn is_type_spec_tag(tag: &Tag) -> bool {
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
                | Tag::VaList
                | Tag::Void
                | Tag::_Bool
                | Tag::Struct
                | Tag::Union
                | Tag::Enum
        )
    }

    fn is_type_qualifier(&self) -> bool {
        self.state.tokens[1]
            .as_ref()
            .is_some_and(|token| Self::is_type_qualifier_tag(&token.tag))
    }

    fn is_type_qualifier_tag(tag: &Tag) -> bool {
        matches!(tag, Tag::Const | Tag::Volatile | Tag::Restrict)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn type_qualifier(&mut self) -> Result<u8, Error> {
        if accept!(self, Tag::Const) {
            Ok(CONST)
        } else if accept!(self, Tag::Volatile) {
            Ok(VOLATILE)
        } else if accept!(self, Tag::Restrict) {
            Ok(RESTRICT)
        } else {
            Err(error(Parsing(ParsingError::InvalidTypeQualifier)))
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn type_specifier(&mut self) -> Result<String, Error> {
        if accept!(self, Tag::Char) {
            Ok("char".to_string())
        } else if accept!(self, Tag::Short) {
            Ok("short".to_string())
        } else if accept!(self, Tag::Int) {
            Ok("int".to_string())
        } else if accept!(self, Tag::Long) {
            Ok("long".to_string())
        } else if accept!(self, Tag::Signed) {
            Ok("signed".to_string())
        } else if accept!(self, Tag::Unsigned) {
            Ok("unsigned".to_string())
        } else if accept!(self, Tag::Float) {
            Ok("float".to_string())
        } else if accept!(self, Tag::Double) {
            Ok("double".to_string())
        } else if accept!(self, Tag::VaList) {
            Ok("__builtin_va_list".to_string())
        } else if accept!(self, Tag::Void) {
            Ok("void".to_string())
        } else if accept!(self, Tag::_Bool) {
            Ok("_Bool".to_string())
        } else {
            Err(error(Parsing(ParsingError::InvalidTypeSpecifier)))
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn storage_class(&mut self) -> Result<StorageClass, Error> {
        if accept!(self, Tag::Static) {
            Ok(StorageClass::Static)
        } else if accept!(self, Tag::Extern) {
            Ok(StorageClass::Extern)
        } else if accept!(self, Tag::Auto) {
            Ok(StorageClass::Auto)
        } else if accept!(self, Tag::Register) {
            Ok(StorageClass::Register)
        } else if accept!(self, Tag::TypeDef) {
            Ok(StorageClass::Typedef)
        } else {
            Err(error(Parsing(ParsingError::UnknownStorageClassSpecifier)))
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn statement(&mut self) -> Result<AstId, Error> {
        let start = self.start();
        match self.any_statement() {
            Err(e) => {
                self.recover(e, &start)?;
                Ok(self.alloc(AstKind::EmptyStmt))
            }
            stmt => stmt,
        }
    }

    fn any_statement(&mut self) -> Result<AstId, Error> {
        if peek!(self, Tag::LeftBrace) {
            self.block()
        } else if self.is_label() {
            self.labelled_stmt(false)
        } else if peek!(self, Tag::Return) {
            self.return_stmt()
        } else if peek!(self, Tag::If) {
            self.if_stmt()
        } else if peek!(self, Tag::While) {
            self.while_stmt()
        } else if peek!(self, Tag::Do) {
            self.do_while_stmt()
        } else if peek!(self, Tag::For) {
            self.for_stmt()
        } else if peek!(self, Tag::Switch) {
            self.switch_stmt()
        } else if peek!(self, Tag::GoTo) {
            self.goto_stmt()
        } else if peek!(self, Tag::Break) {
            self.break_stmt()
        } else if peek!(self, Tag::Continue) {
            self.continue_stmt()
        } else if peek!(self, Tag::Attribute) {
            self.ignored_attributes()?;
            expect!(self, Tag::Semicolon);
            Ok(self.alloc(AstKind::EmptyStmt))
        } else if accept!(self, Tag::Semicolon) {
            Ok(self.alloc(AstKind::EmptyStmt))
        } else {
            self.expr_stmt()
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
    fn while_stmt(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::While);
        let cond = self.condition()?;
        self.open_scope(ScopeKind::Loop);
        let body = self.statement()?;
        self.close_scope();

        Ok(self.alloc(AstKind::While { cond, body }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn do_while_stmt(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::Do);
        self.open_scope(ScopeKind::Loop);
        let body = self.statement()?;
        self.close_scope();
        expect!(self, Tag::While);
        let cond = self.condition()?;
        expect!(self, Tag::Semicolon);

        Ok(self.alloc(AstKind::DoWhile { cond, body }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn for_init(&mut self) -> Result<AstId, Error> {
        if self.is_declspec() {
            let specs = self.object_specifiers()?;

            if specs.storage_class.is_some() {
                return Err(error(Parsing(
                    ParsingError::LoopInitialDeclarationIsInvalid,
                )));
            }

            let decls = self.init_declarator_list(&specs)?;

            let all_variables = decls.iter().all(|&decl| {
                matches!(self.arena[decl].kind, AstKind::Variable { .. })
            });

            if !all_variables {
                return Err(error(Parsing(
                    ParsingError::LoopInitialDeclarationIsInvalid,
                )));
            }

            if let [decl] = decls[..] {
                Ok(decl)
            } else {
                Ok(self.alloc(AstKind::Block { body: decls }))
            }
        } else {
            let init_expr = self.expr(0)?;
            let init = self.alloc(AstKind::ExprStmt { expr: init_expr });
            expect!(self, Tag::Semicolon);
            Ok(init)
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn for_stmt(&mut self) -> Result<AstId, Error> {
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

        let body = self.statement()?;

        self.close_scope();

        Ok(self.alloc(AstKind::For {
            init,
            cond,
            post,
            body,
        }))
    }

    // The three parts between the parentheses of a for loop.
    fn for_header(&mut self) -> Result<[Option<AstId>; 3], Error> {
        expect!(self, Tag::LeftParen);

        let init: Option<AstId> = if accept!(self, Tag::Semicolon) {
            None
        } else {
            Some(self.for_init()?)
        };

        let cond: Option<AstId> = if accept!(self, Tag::Semicolon) {
            None
        } else {
            let c = Some(self.expr(0)?);
            expect!(self, Tag::Semicolon);
            c
        };

        let post: Option<AstId> = if peek!(self, Tag::RightParen) {
            None
        } else {
            let post_expr = self.expr(0)?;
            Some(self.alloc(AstKind::ExprStmt { expr: post_expr }))
        };

        expect!(self, Tag::RightParen);

        Ok([init, cond, post])
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn switch_stmt(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::Switch);
        let expr = self.condition()?;

        self.state.cases.push(vec![]);
        self.open_scope(ScopeKind::Switch);
        let stmt = self.statement()?;
        self.close_scope();

        let cases = self.state.cases.pop().unwrap();

        Ok(self.alloc(AstKind::Switch {
            cond: expr,
            body: stmt,
            cases,
        }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn break_stmt(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::Break);
        expect!(self, Tag::Semicolon);

        Ok(self.alloc(AstKind::Break { to: None }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn continue_stmt(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::Continue);
        expect!(self, Tag::Semicolon);

        Ok(self.alloc(AstKind::Continue { to: None }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn labelled_stmt(&mut self, in_block: bool) -> Result<AstId, Error> {
        if accept!(self, Tag::Identifier) {
            let label = *self.state.tokens[0].as_ref().unwrap();
            expect!(self, Tag::Colon);
            self.ignored_attributes()?;
            let stmt = self.after_label(in_block)?;
            self.symtab.add_label(
                self.state.scope,
                label.as_str(self.buf),
                stmt,
                label,
            )?;

            Ok(self.alloc(AstKind::Label { name: label, stmt }))
        } else if accept!(self, Tag::Case) {
            let expr = self.assignment_expr()?;
            expect!(self, Tag::Colon);
            let stmt = self.after_label(in_block)?;
            let case_stmt = self.alloc(AstKind::Case { expr, stmt, idx: 0 });

            if let Some(cases) = self.state.cases.last_mut() {
                cases.push(case_stmt);
            }
            Ok(case_stmt)
        } else {
            expect!(self, Tag::Default);
            expect!(self, Tag::Colon);
            let stmt = self.after_label(in_block)?;
            let dflt_stmt = self.alloc(AstKind::Default { stmt });
            if let Some(cases) = self.state.cases.last_mut() {
                cases.push(dflt_stmt);
            }
            Ok(dflt_stmt)
        }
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
        } else if peek!(self, Tag::RightBrace) {
            self.expect_c23(
                "a label at the end of a block",
                self.state.tokens[1],
            )?;
            Ok(self.alloc(AstKind::EmptyStmt))
        } else if self.is_declaration()? {
            self.expect_c23(
                "a label before a declaration",
                self.state.tokens[1],
            )?;
            Ok(self.alloc(AstKind::EmptyStmt))
        } else {
            self.statement()
        }
    }

    fn is_label(&self) -> bool {
        (peek!(self, Tag::Identifier) && peek2!(self, Tag::Colon))
            || peek!(self, Tag::Case)
            || peek!(self, Tag::Default)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn block(&mut self) -> Result<AstId, Error> {
        self.open_scope(ScopeKind::Block);
        let body = self.block_items()?;
        self.close_scope();

        Ok(self.alloc(AstKind::Block { body }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn function_body(&mut self) -> Result<AstId, Error> {
        let body = self.block_items()?;

        Ok(self.alloc(AstKind::Block { body }))
    }

    fn block_items(&mut self) -> Result<Vec<AstId>, Error> {
        let mut body: Vec<AstId> = vec![];

        expect!(self, Tag::LeftBrace);

        while !accept!(self, Tag::RightBrace) {
            if self.eof() {
                return Err(error(Parsing(ParsingError::UnexpectedEof)));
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
    fn if_stmt(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::If);
        let cond = self.condition()?;
        let then = self.statement()?;
        let otherwise = if accept!(self, Tag::Else) {
            Some(self.statement()?)
        } else {
            None
        };

        Ok(self.alloc(AstKind::If {
            cond,
            then,
            otherwise,
        }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn goto_stmt(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::GoTo);
        expect!(self, Tag::Identifier);
        let label = *self.state.tokens[0].as_ref().unwrap();
        expect!(self, Tag::Semicolon);

        Ok(self.alloc(AstKind::GoTo { label }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn return_stmt(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::Return);
        let expr = if accept!(self, Tag::Semicolon) {
            None
        } else {
            let value = self.expr(0)?;
            expect!(self, Tag::Semicolon);
            Some(value)
        };
        Ok(self.alloc(AstKind::Return { expr }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn expr_stmt(&mut self) -> Result<AstId, Error> {
        let expr = self.expr(0)?;
        let stmt = self.alloc(AstKind::ExprStmt { expr });
        expect!(self, Tag::Semicolon);
        Ok(stmt)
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
    fn argument_list(&mut self) -> Result<Vec<AstId>, Error> {
        let mut args: Vec<AstId> = vec![];

        if !accept!(self, Tag::RightParen) {
            loop {
                args.push(self.assignment_expr()?);

                if accept!(self, Tag::RightParen) {
                    break;
                } else {
                    expect!(self, Tag::Comma);
                }
            }
        }

        Ok(args)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn call(&mut self, expr: AstId) -> Result<AstId, Error> {
        let args = self.argument_list()?;

        Ok(self.alloc(AstKind::Call { expr, args }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn member(&mut self, expr: AstId) -> Result<AstId, Error> {
        expect!(self, Tag::Identifier);
        let name = self.state.tokens[0].unwrap();

        Ok(self.alloc(AstKind::Member { expr, name }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn subscript(&mut self, expr: AstId) -> Result<AstId, Error> {
        expect!(self, Tag::LeftBracket);

        let idx_expr = self.expr(0)?;

        expect!(self, Tag::RightBracket);

        Ok(self.alloc(AstKind::Subscript {
            left: expr,
            right: idx_expr,
        }))
    }

    // An expression which stops at a comma, for lists of expressions.
    fn assignment_expr(&mut self) -> Result<AstId, Error> {
        self.expr(precedence_of(&Tag::Assign))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn expr(&mut self, min_prec: i32) -> Result<AstId, Error> {
        let mut left = self.factor()?;
        let mut prec: i32;

        while {
            prec = precedence_of(&peek_tag!(self));
            self.peek_binop() && prec >= min_prec
        } {
            if accept!(self, Tag::Assign) {
                let right = self.expr(prec)?;
                left = self.assignment(left, right)?;
            } else if accept!(self, Tag::PlusEq) {
                let right = self.expr(prec)?;
                left = self.plus_eq(left, right)?;
            } else if accept!(self, Tag::MinusEq) {
                let right = self.expr(prec)?;
                left = self.minus_eq(left, right)?;
            } else if accept!(self, Tag::MultEq) {
                let right = self.expr(prec)?;
                left = self.mult_eq(left, right)?;
            } else if accept!(self, Tag::DivideEq) {
                let right = self.expr(prec)?;
                left = self.div_eq(left, right)?;
            } else if accept!(self, Tag::ModEq) {
                let right = self.expr(prec)?;
                left = self.mod_eq(left, right)?;
            } else if accept!(self, Tag::AndEq) {
                let right = self.expr(prec)?;
                left = self.and_eq(left, right)?;
            } else if accept!(self, Tag::OrEq) {
                let right = self.expr(prec)?;
                left = self.or_eq(left, right)?;
            } else if accept!(self, Tag::XorEq) {
                let right = self.expr(prec)?;
                left = self.xor_eq(left, right)?;
            } else if accept!(self, Tag::LeftShiftEq) {
                let right = self.expr(prec)?;
                left = self.lshift_eq(left, right)?;
            } else if accept!(self, Tag::RightShiftEq) {
                let right = self.expr(prec)?;
                left = self.rshift_eq(left, right)?;
            } else if accept!(self, Tag::Question) {
                left = self.conditional(left, prec)?;
            } else if accept!(self, Tag::Comma) {
                let right = self.assignment_expr()?;
                left = self.alloc(AstKind::Comma { left, right });
            } else {
                left = self.binop(left, precedence_of(&peek_tag!(self)) + 1)?;
            }
        }

        Ok(left)
    }

    fn peek_binop(&self) -> bool {
        matches!(
            peek_tag!(self),
            Tag::Asterisk
                | Tag::ForwardSlash
                | Tag::Percent
                | Tag::Plus
                | Tag::Minus
                | Tag::LeftShift
                | Tag::RightShift
                | Tag::Ampersand
                | Tag::Bar
                | Tag::Caret
                | Tag::LAnd
                | Tag::LOr
                | Tag::Eq
                | Tag::NotEq
                | Tag::Less
                | Tag::LessOrEq
                | Tag::Greater
                | Tag::GreaterOrEq
                | Tag::PlusEq
                | Tag::MinusEq
                | Tag::MultEq
                | Tag::DivideEq
                | Tag::ModEq
                | Tag::AndEq
                | Tag::OrEq
                | Tag::XorEq
                | Tag::LeftShiftEq
                | Tag::RightShiftEq
                | Tag::Assign
                | Tag::Question
                | Tag::Comma
        )
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn binop(&mut self, left: AstId, prec: i32) -> Result<AstId, Error> {
        if accept!(self, Tag::Asterisk) {
            let right = self.expr(prec + 1)?;
            Ok(self.alloc(AstKind::Multiply { left, right }))
        } else if accept!(self, Tag::ForwardSlash) {
            let right = self.expr(prec + 1)?;
            Ok(self.alloc(AstKind::Divide { left, right }))
        } else if accept!(self, Tag::Percent) {
            let right = self.expr(prec + 1)?;
            Ok(self.alloc(AstKind::Modulo { left, right }))
        } else if accept!(self, Tag::Plus) {
            let right = self.expr(prec + 1)?;
            Ok(self.alloc(AstKind::Add { left, right }))
        } else if accept!(self, Tag::Minus) {
            let right = self.expr(prec + 1)?;
            Ok(self.alloc(AstKind::Subtract { left, right }))
        } else if accept!(self, Tag::LeftShift) {
            let right = self.expr(prec + 1)?;
            Ok(self.alloc(AstKind::LeftShift { left, right }))
        } else if accept!(self, Tag::RightShift) {
            let right = self.expr(prec + 1)?;
            Ok(self.alloc(AstKind::RightShift { left, right }))
        } else if accept!(self, Tag::Ampersand) {
            let right = self.expr(prec + 1)?;
            Ok(self.alloc(AstKind::And { left, right }))
        } else if accept!(self, Tag::Bar) {
            let right = self.expr(prec + 1)?;
            Ok(self.alloc(AstKind::Or { left, right }))
        } else if accept!(self, Tag::Caret) {
            let right = self.expr(prec + 1)?;
            Ok(self.alloc(AstKind::Xor { left, right }))
        } else if accept!(self, Tag::LAnd) {
            let right = self.expr(prec + 1)?;
            Ok(self.alloc(AstKind::LogicAnd { left, right }))
        } else if accept!(self, Tag::LOr) {
            let right = self.expr(prec + 1)?;
            Ok(self.alloc(AstKind::LogicOr { left, right }))
        } else if accept!(self, Tag::Eq) {
            let right = self.expr(prec + 1)?;
            Ok(self.alloc(AstKind::Equal { left, right }))
        } else if accept!(self, Tag::NotEq) {
            let right = self.expr(prec + 1)?;
            Ok(self.alloc(AstKind::NotEq { left, right }))
        } else if accept!(self, Tag::Less) {
            let right = self.expr(prec + 1)?;
            Ok(self.alloc(AstKind::Less { left, right }))
        } else if accept!(self, Tag::LessOrEq) {
            let right = self.expr(prec + 1)?;
            Ok(self.alloc(AstKind::LessOrEq { left, right }))
        } else if accept!(self, Tag::Greater) {
            let right = self.expr(prec + 1)?;
            Ok(self.alloc(AstKind::Greater { left, right }))
        } else if accept!(self, Tag::GreaterOrEq) {
            let right = self.expr(prec + 1)?;
            Ok(self.alloc(AstKind::GreaterOrEq { left, right }))
        } else if let Some(tok) = &self.state.tokens[1] {
            Err(error_at(
                tok.loc,
                Parsing(ParsingError::MalformedBinaryExpression),
            ))
        } else {
            Err(error(Parsing(ParsingError::MalformedBinaryExpression)))
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn assignment(
        &mut self,
        left: AstId,
        right: AstId,
    ) -> Result<AstId, Error> {
        Ok(self.alloc(AstKind::Assign { left, right }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn addr_of(&mut self, expr: AstId) -> Result<AstId, Error> {
        Ok(self.alloc(AstKind::AddrOf { expr }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn deref(&mut self, expr: AstId) -> Result<AstId, Error> {
        Ok(self.alloc(AstKind::Deref { expr }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn pre_incr(&mut self, expr: AstId) -> Result<AstId, Error> {
        Ok(self.alloc(AstKind::PreIncr { expr }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn pre_decr(&mut self, expr: AstId) -> Result<AstId, Error> {
        Ok(self.alloc(AstKind::PreDecr { expr }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn plus_eq(&mut self, left: AstId, right: AstId) -> Result<AstId, Error> {
        let cloned = self.arena.alloc_clone(left);
        let inner = self.alloc(AstKind::Add {
            left: cloned,
            right,
        });
        Ok(self.alloc(AstKind::CompoundAssign { left, right: inner }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn minus_eq(&mut self, left: AstId, right: AstId) -> Result<AstId, Error> {
        let cloned = self.arena.alloc_clone(left);
        let inner = self.alloc(AstKind::Subtract {
            left: cloned,
            right,
        });
        Ok(self.alloc(AstKind::CompoundAssign { left, right: inner }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn mult_eq(&mut self, left: AstId, right: AstId) -> Result<AstId, Error> {
        let cloned = self.arena.alloc_clone(left);
        let inner = self.alloc(AstKind::Multiply {
            left: cloned,
            right,
        });
        Ok(self.alloc(AstKind::CompoundAssign { left, right: inner }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn div_eq(&mut self, left: AstId, right: AstId) -> Result<AstId, Error> {
        let cloned = self.arena.alloc_clone(left);
        let inner = self.alloc(AstKind::Divide {
            left: cloned,
            right,
        });
        Ok(self.alloc(AstKind::CompoundAssign { left, right: inner }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn mod_eq(&mut self, left: AstId, right: AstId) -> Result<AstId, Error> {
        let cloned = self.arena.alloc_clone(left);
        let inner = self.alloc(AstKind::Modulo {
            left: cloned,
            right,
        });
        Ok(self.alloc(AstKind::CompoundAssign { left, right: inner }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn and_eq(&mut self, left: AstId, right: AstId) -> Result<AstId, Error> {
        let cloned = self.arena.alloc_clone(left);
        let inner = self.alloc(AstKind::And {
            left: cloned,
            right,
        });
        Ok(self.alloc(AstKind::CompoundAssign { left, right: inner }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn or_eq(&mut self, left: AstId, right: AstId) -> Result<AstId, Error> {
        let cloned = self.arena.alloc_clone(left);
        let inner = self.alloc(AstKind::Or {
            left: cloned,
            right,
        });
        Ok(self.alloc(AstKind::CompoundAssign { left, right: inner }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn xor_eq(&mut self, left: AstId, right: AstId) -> Result<AstId, Error> {
        let cloned = self.arena.alloc_clone(left);
        let inner = self.alloc(AstKind::Xor {
            left: cloned,
            right,
        });
        Ok(self.alloc(AstKind::CompoundAssign { left, right: inner }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn lshift_eq(&mut self, left: AstId, right: AstId) -> Result<AstId, Error> {
        let cloned = self.arena.alloc_clone(left);
        let inner = self.alloc(AstKind::LeftShift {
            left: cloned,
            right,
        });
        Ok(self.alloc(AstKind::CompoundAssign { left, right: inner }))
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn rshift_eq(&mut self, left: AstId, right: AstId) -> Result<AstId, Error> {
        let cloned = self.arena.alloc_clone(left);
        let inner = self.alloc(AstKind::RightShift {
            left: cloned,
            right,
        });
        Ok(self.alloc(AstKind::CompoundAssign { left, right: inner }))
    }

    fn peek_postfix_op(&self) -> bool {
        matches!(
            peek_tag!(self),
            Tag::Incr
                | Tag::Decr
                | Tag::LeftParen
                | Tag::LeftBracket
                | Tag::Dot
                | Tag::Arrow
        )
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn postfix(&mut self, mut expr: AstId) -> Result<AstId, Error> {
        while self.peek_postfix_op() {
            if accept!(self, Tag::LeftParen) {
                expr = self.call(expr)?;
            } else if peek!(self, Tag::LeftBracket) {
                expr = self.subscript(expr)?;
            } else if accept!(self, Tag::Incr) {
                expr = self.alloc(AstKind::PostIncr { expr });
            } else if accept!(self, Tag::Decr) {
                expr = self.alloc(AstKind::PostDecr { expr });
            } else if accept!(self, Tag::Dot) {
                expr = self.member(expr)?;
            } else if accept!(self, Tag::Arrow) {
                // p->x is another way to write (*p).x
                let object = self.deref(expr)?;
                expr = self.member(object)?;
            } else {
                return Err(error(Parsing(
                    ParsingError::InvalidPostfixExpression,
                )));
            }
        }

        Ok(expr)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn factor(&mut self) -> Result<AstId, Error> {
        let mut expr = if peek!(self, Tag::ConstInt, _) {
            self.const_int()?
        } else if peek!(self, Tag::ConstUnsignedInt, _) {
            self.const_unsigned_int()?
        } else if peek!(self, Tag::ConstLong, _) {
            self.const_long()?
        } else if peek!(self, Tag::ConstLongLong, _) {
            self.const_long_long()?
        } else if peek!(self, Tag::ConstUnsignedLong, _) {
            self.const_unsigned_long()?
        } else if peek!(self, Tag::ConstUnsignedLongLong, _) {
            self.const_unsigned_long_long()?
        } else if peek!(self, Tag::ConstFloat, _) {
            self.const_float()?
        } else if peek!(self, Tag::ConstDouble, _) {
            self.const_double()?
        } else if peek!(self, Tag::ConstLongDouble) {
            self.const_long_double()?
        } else if peek!(self, Tag::ConstChar, _) {
            self.const_char()?
        } else if peek!(self, Tag::ConstString, _) {
            self.const_string()?
        } else if accept!(self, Tag::False) {
            self.const_bool(false)
        } else if accept!(self, Tag::True) {
            self.const_bool(true)
        } else if accept!(self, Tag::Tilde) {
            let subexpr = self.factor()?;
            return Ok(self.alloc(AstKind::Complement { expr: subexpr }));
        } else if accept!(self, Tag::Minus) {
            let subexpr = self.factor()?;
            return Ok(self.alloc(AstKind::Negate { expr: subexpr }));
        } else if accept!(self, Tag::Plus) {
            let subexpr = self.factor()?;
            return Ok(self.alloc(AstKind::Plus { expr: subexpr }));
        } else if accept!(self, Tag::Bang) {
            let subexpr = self.factor()?;
            return Ok(self.alloc(AstKind::Not { expr: subexpr }));
        } else if accept!(self, Tag::Ampersand) {
            let subexpr = self.factor()?;
            return self.addr_of(subexpr);
        } else if accept!(self, Tag::Asterisk) {
            let subexpr = self.factor()?;
            return self.deref(subexpr);
        } else if accept!(self, Tag::Incr) {
            let subexpr = self.factor()?;
            return self.pre_incr(subexpr);
        } else if accept!(self, Tag::Decr) {
            let subexpr = self.factor()?;
            return self.pre_decr(subexpr);
        } else if peek!(self, Tag::Extension) {
            self.skip_extension()?;
            return self.factor();
        } else if accept!(self, Tag::SizeOf) {
            return self.size_of();
        } else if accept!(self, Tag::AlignOf) {
            return self.align_of();
        } else if accept!(self, Tag::LeftParen) {
            if self.is_declspec() {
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
        } else if peek!(self, Tag::Builtin, _) {
            self.builtin()?
        } else if accept!(self, Tag::FunctionName) {
            self.function_name()?
        } else if accept!(self, Tag::Identifier) {
            let name = *self.state.tokens[0].as_ref().unwrap();

            let Some(sym) =
                self.symtab.get_sym(self.state.scope, name.as_str(self.buf))
            else {
                return Err(error_at(
                    name.loc,
                    Parsing(ParsingError::UndeclaredIdentifier(
                        name.to_string(self.buf),
                    )),
                ));
            };

            match self.symtab[sym].kind {
                SymKind::Enumerator => {
                    let value = self.symtab[sym].node.unwrap();
                    self.arena.alloc_clone(value)
                }
                SymKind::Typedef => {
                    return Err(error_at(
                        name.loc,
                        Parsing(ParsingError::MalformedExpression),
                    ));
                }
                _ => self.alloc(AstKind::Identifier {
                    name,
                    sym: Some(sym),
                }),
            }
        } else if let Some(tok) = &self.state.tokens[1] {
            return Err(error_at(
                tok.loc,
                Parsing(ParsingError::MalformedExpression),
            ));
        } else {
            return Err(error(Parsing(ParsingError::MalformedExpression)));
        };

        while self.peek_postfix_op() {
            expr = self.postfix(expr)?;
        }

        Ok(expr)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn builtin(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::Builtin, _);
        let builtin = yank!(self, Tag::Builtin);
        let token = self.state.tokens[0].unwrap();

        expect!(self, Tag::LeftParen);
        let kind = match builtin {
            BuiltinFn::VaStart => self.va_start()?,
            BuiltinFn::VaCopy => self.va_copy()?,
            BuiltinFn::VaEnd => self.va_end()?,
            BuiltinFn::VaArg => self.va_arg()?,
            BuiltinFn::OffsetOf => self.offset_of()?,
            BuiltinFn::AtomicLoad => self.atomic_load(&token)?,
            BuiltinFn::AtomicStore => self.atomic_store(&token)?,
        };
        expect!(self, Tag::RightParen);

        Ok(self.alloc(kind))
    }

    fn atomic_load(&mut self, name: &Token) -> Result<AstKind, Error> {
        let pointer = self.assignment_expr()?;
        expect!(self, Tag::Comma);
        self.memory_order(
            name,
            &[
                MemoryOrder::Relaxed,
                MemoryOrder::Consume,
                MemoryOrder::Acquire,
                MemoryOrder::SeqCst,
            ],
        )?;

        Ok(AstKind::AtomicLoad { pointer })
    }

    fn atomic_store(&mut self, name: &Token) -> Result<AstKind, Error> {
        let pointer = self.assignment_expr()?;
        expect!(self, Tag::Comma);
        let value = self.assignment_expr()?;
        expect!(self, Tag::Comma);
        // The strictest order would need a fence.
        self.memory_order(name, &[MemoryOrder::Relaxed, MemoryOrder::Release])?;

        Ok(AstKind::AtomicStore { pointer, value })
    }

    // Every order which is supported is what an ordinary access has, so there's
    // no need to keep it.
    fn memory_order(
        &mut self,
        name: &Token,
        supported: &[MemoryOrder],
    ) -> Result<(), Error> {
        let order = self.constant(name)?;

        if supported.iter().any(|o| *o as i64 == order) {
            Ok(())
        } else {
            Err(error_at(
                name.loc,
                Parsing(ParsingError::UnsupportedMemoryOrder),
            ))
        }
    }

    // The offset of a member is its address in a struct which is at zero.
    fn offset_of(&mut self) -> Result<AstKind, Error> {
        let base_type_spec = self.type_name()?;
        expect!(self, Tag::Comma);

        let zero = self.alloc(AstKind::ConstInt(0));
        self.arena[zero].ty = int_type(true);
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
        let type_spec = self.alloc(AstKind::Int);
        self.arena[type_spec].ty = long_type(false);

        Ok(AstKind::Cast {
            type_spec: Some(type_spec),
            expr: address,
        })
    }

    fn va_start(&mut self) -> Result<AstKind, Error> {
        let list = self.assignment_expr()?;
        // This names the last parameter, which isn't needed.
        if accept!(self, Tag::Comma) {
            self.assignment_expr()?;
        }

        Ok(AstKind::VaOp {
            op: VaOp::Start,
            list,
            src: None,
        })
    }

    fn va_copy(&mut self) -> Result<AstKind, Error> {
        let list = self.assignment_expr()?;
        expect!(self, Tag::Comma);
        let src = self.assignment_expr()?;

        Ok(AstKind::VaOp {
            op: VaOp::Copy,
            list,
            src: Some(src),
        })
    }

    fn va_end(&mut self) -> Result<AstKind, Error> {
        Ok(AstKind::VaOp {
            op: VaOp::End,
            list: self.assignment_expr()?,
            src: None,
        })
    }

    fn va_arg(&mut self) -> Result<AstKind, Error> {
        let list = self.assignment_expr()?;
        expect!(self, Tag::Comma);
        let type_spec = self.type_name()?;

        Ok(AstKind::VaArg { list, type_spec })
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
                None if default.is_some() => {
                    Some(ParsingError::DuplicateDefaultAssociation)
                }
                Some(ty) if !is_complete_type(ty) => {
                    Some(ParsingError::InvalidAssociation)
                }
                Some(ty) if types.iter().any(|t| is_same_type(t, ty)) => {
                    Some(ParsingError::DuplicateAssociation)
                }
                _ => None,
            };
            if let (Some(error), Some(start)) = (error, start) {
                return Err(error_at(start.loc, Parsing(error)));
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

        chosen
            .or(default)
            .ok_or(error_at(token.loc, Parsing(ParsingError::NoAssociation)))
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
        if matches!(self.arena[type_spec].kind, AstKind::Function { .. }) {
            return Err(self.error_at_next(ParsingError::InvalidTypeSpecifier));
        }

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
        let is_type_name =
            peek!(self, Tag::LeftParen) && self.is_type_after_next();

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

        Ok(self.alloc(AstKind::SizeOf { operand, size: 0 }))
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

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn const_int(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::ConstInt, _);
        let value = yank!(self, Tag::ConstInt);
        let node = self.alloc(AstKind::ConstInt(value as i32));
        self.arena[node].ty = int_type(true);

        Ok(node)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn const_unsigned_int(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::ConstUnsignedInt, _);
        let value = yank!(self, Tag::ConstUnsignedInt);
        let node = self.alloc(AstKind::ConstUnsignedInt(value as u32));
        self.arena[node].ty = int_type(false);

        Ok(node)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn const_long(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::ConstLong, _);
        let value = yank!(self, Tag::ConstLong);
        let node = self.alloc(AstKind::ConstLong(value));
        self.arena[node].ty = long_type(true);

        Ok(node)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn const_long_long(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::ConstLongLong, _);
        let value = yank!(self, Tag::ConstLongLong);
        let node = self.alloc(AstKind::ConstLong(value));
        self.arena[node].ty = long_long_type(true);

        Ok(node)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn const_unsigned_long_long(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::ConstUnsignedLongLong, _);
        let value = yank!(self, Tag::ConstUnsignedLongLong);
        let node = self.alloc(AstKind::ConstUnsignedLong(value));
        self.arena[node].ty = long_long_type(false);

        Ok(node)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn const_unsigned_long(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::ConstUnsignedLong, _);
        let value = yank!(self, Tag::ConstUnsignedLong);
        let node = self.alloc(AstKind::ConstUnsignedLong(value));
        self.arena[node].ty = long_type(false);

        Ok(node)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn const_float(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::ConstFloat, _);
        let value = yank!(self, Tag::ConstFloat);
        let node = self.alloc(AstKind::ConstFloat(value));
        self.arena[node].ty = float_type();

        Ok(node)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn const_double(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::ConstDouble, _);
        let value = yank!(self, Tag::ConstDouble);
        let node = self.alloc(AstKind::ConstDouble(value));
        self.arena[node].ty = double_type();

        Ok(node)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn const_long_double(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::ConstLongDouble);
        let token = self.state.tokens[0].unwrap();
        let text = token.as_str(self.buf).trim_end_matches(['l', 'L']);
        let value = LongDouble::parse(text);
        let node = self.alloc(AstKind::ConstLongDouble(value));
        self.arena[node].ty = long_double_type();

        Ok(node)
    }

    // There aren't any constants with this type, so it's converted from an int.
    fn const_bool(&mut self, value: bool) -> AstId {
        let type_spec = self.alloc(AstKind::Int);
        self.arena[type_spec].ty = bool_type();
        let expr = self.alloc(AstKind::ConstInt(value as i32));
        self.alloc(AstKind::Cast {
            type_spec: Some(type_spec),
            expr,
        })
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn const_char(&mut self) -> Result<AstId, Error> {
        expect!(self, Tag::ConstChar, _);
        let value: i32 = yank!(self, Tag::ConstChar);

        // A character constant is an int, but the value of one that fits in a
        // byte is that of a (signed) char converted to an int.
        let value = if (0..=0xFF).contains(&value) {
            value as i8 as i32
        } else {
            value
        };

        let node = self.alloc(AstKind::ConstInt(value));
        self.arena[node].ty = int_type(true);

        Ok(node)
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    fn const_string(&mut self) -> Result<AstId, Error> {
        let bytes = self.string_bytes()?;
        Ok(self.string(bytes))
    }

    fn string_bytes(&mut self) -> Result<Vec<u8>, Error> {
        let mut bytes: Vec<u8> = Vec::new();

        // Adjacent string literals are concatenated. Each one is decoded on its
        // own so that an escape sequence can't run on into the next literal.
        while accept!(self, Tag::ConstString, _) {
            let token = self.state.tokens[0].unwrap();
            let literal = token.as_str(self.buf);

            if yank!(self, Tag::ConstString) {
                bytes.extend(
                    Tokeniser::string_literal_bytes(literal)
                        .map_err(|e| error_at(token.loc, e.class))?,
                );
            } else {
                let contents = &literal[1..literal.len() - 1];
                bytes.extend_from_slice(contents.as_bytes());
            }
        }

        Ok(bytes)
    }

    fn function_name(&mut self) -> Result<AstId, Error> {
        let token = self.state.tokens[0].unwrap();
        let Some(function) = self.state.function else {
            return Err(error_at(
                token.loc,
                Parsing(ParsingError::UndeclaredIdentifier(
                    token.to_string(self.buf),
                )),
            ));
        };

        Ok(self.string(function.as_str(self.buf).as_bytes().to_vec()))
    }

    fn string(&mut self, bytes: Vec<u8>) -> AstId {
        let ty = array_type(&char_type(), bytes.len() + 1);
        let node = self.alloc(AstKind::ConstString(bytes));
        self.arena[node].ty = ty;
        node
    }

    fn eof(&self) -> bool {
        self.state.tokens[1].is_none()
    }

    fn preload(&mut self) -> Result<(), Error> {
        for _ in 0..2 {
            for i in 0..2 {
                self.state.tokens[i] = self.state.tokens[i + 1];
            }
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
        match self.state.tokeniser.iter().next() {
            Some(res) => match res {
                Ok(token) => {
                    self.state.tokens[2] = Some(*token);
                    Ok(())
                }
                Err(e) => {
                    self.state.tokens[2] = None;
                    Err(e)
                }
            },
            None => {
                self.state.tokens[2] = None;
                Ok(())
            }
        }
    }

    fn advance(&mut self) -> Result<(), Error> {
        if self.state.tokens[1].is_none() {
            panic!("attempt to read past end of file");
        }
        self.count_brackets();

        for i in 0..2 {
            self.state.tokens[i] = self.state.tokens[i + 1];
        }

        self.pull_token()
    }
}
