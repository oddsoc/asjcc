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

use crate::abi::abi;
use crate::air::AirGenerator;
use crate::ast::*;
use crate::debug::{self, DebugBuilder, DebugInfo, Line, Storage};
use crate::expr::{
    AddressBase, const_address, const_int_value, convert_const,
    is_static_literal,
};
use crate::long_double::LongDouble;
use crate::preprocessing::Preprocessor;
use crate::symtab::*;
use crate::tokenising::{CapabilityFn, Encoding, Token};
use crate::types::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TacId(pub usize);

// What can be done to a capability by an instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilityOp {
    GetTag,
    GetBase,
    GetLength,
    GetPermissions,
    GetType,
    // Everything other than the address and the tag.
    GetMetadata,
    SetAddress,
    SetBounds,
    SetExactBounds,
    ClearPermissions,
    // The result doesn't have a tag.
    SetMetadata,
    IsSame,
}

#[derive(Debug, Clone)]
pub enum Op {
    Capability {
        op: CapabilityOp,
        src: TacId,
        argument: Option<TacId>,
        dst: TacId,
    },
    Call {
        ty: TypeRef,
        func: TacId,
        args: Vec<TacId>,
        // How many of the arguments aren't variadic, if any of them could be.
        nr_named: Option<usize>,
        dst: Option<TacId>,
    },
    FpToInt {
        ty: TypeRef,
        src: TacId,
        dst: TacId,
    },
    FpToUlong {
        ty: TypeRef,
        src: TacId,
        dst: TacId,
    },
    // Between the floating point types.
    FpToFp {
        src: TacId,
        dst: TacId,
    },
    IntToFp {
        src: TacId,
        dst: TacId,
    },
    SignExt {
        ty: TypeRef,
        src: TacId,
        dst: TacId,
    },
    ZeroExt {
        ty: TypeRef,
        src: TacId,
        dst: TacId,
    },
    Truncate {
        ty: TypeRef,
        src: TacId,
        dst: TacId,
    },
    Inv {
        src: TacId,
        dst: TacId,
    },
    Neg {
        ty: TypeRef,
        src: TacId,
        dst: TacId,
    },
    Not {
        ty: TypeRef,
        src: TacId,
        dst: TacId,
    },
    Mul {
        ty: TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    },
    Div {
        ty: TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    },
    Mod {
        ty: TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    },
    Add {
        ty: TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    },
    AddPtr {
        lhs: TacId,
        rhs: TacId,
        scale: usize,
        dst: TacId,
    },
    Sub {
        ty: TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    },
    LeftShift {
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    },
    RightShift {
        ty: TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    },
    And {
        ty: TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    },
    Or {
        ty: TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    },
    Xor {
        ty: TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    },
    Equal {
        ty: TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    },
    NotEq {
        ty: TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    },
    Less {
        ty: TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    },
    LessOrEq {
        ty: TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    },
    Greater {
        ty: TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    },
    GreaterOrEq {
        ty: TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    },
    Copy {
        ty: TypeRef,
        src: TacId,
        dst: TacId,
    },
    CopyToOffset {
        ty: TypeRef,
        src: TacId,
        dst: TacId,
        off: usize,
    },
    CopyFromOffset {
        ty: TypeRef,
        src: TacId,
        off: usize,
        dst: TacId,
    },
    Jump(TacId),
    JumpOnZero {
        expr: TacId,
        label: TacId,
    },
    JumpOnNotZero {
        expr: TacId,
        label: TacId,
    },
    // Jumps to the label of the case with the same value as the expression.
    Switch {
        ty: TypeRef,
        expr: TacId,
        cases: Vec<(u64, TacId)>,
        default: TacId,
    },
    Return(TypeRef, Option<TacId>),
    GetAddr {
        ty: TypeRef,
        src: TacId,
        dst: TacId,
    },
    Load {
        ty: TypeRef,
        src: TacId,
        dst: TacId,
    },
    // Points a va_list at the first of the extra arguments.
    VaStart {
        list: TacId,
    },
    // Gets the next argument, and moves the va_list on to the one after it.
    VaArg {
        ty: TypeRef,
        list: TacId,
        dst: TacId,
    },
    Store {
        ty: TypeRef,
        src: TacId,
        dst: TacId,
    },
    // Gets the value for the block which was run before this one, each of which
    // is given by its label. A block which isn't here doesn't have a value.
    // These are only used in SSA form, and come straight after a label.
    Phi {
        srcs: Vec<(TacId, TacId)>,
        dst: TacId,
    },
}

// These work for both shared and mutable references to an instruction.
macro_rules! sources {
    ($op:expr) => {
        match $op {
            Self::Call { func, args, .. } => {
                std::iter::once(func).chain(args).collect()
            }
            Self::FpToInt { src, .. }
            | Self::FpToUlong { src, .. }
            | Self::FpToFp { src, .. }
            | Self::IntToFp { src, .. }
            | Self::SignExt { src, .. }
            | Self::ZeroExt { src, .. }
            | Self::Truncate { src, .. }
            | Self::Inv { src, .. }
            | Self::Neg { src, .. }
            | Self::Not { src, .. }
            | Self::Copy { src, .. }
            | Self::CopyToOffset { src, .. }
            | Self::CopyFromOffset { src, .. }
            | Self::Load { src, .. } => vec![src],
            Self::Store { src, dst, .. } => vec![src, dst],
            Self::VaStart { list } | Self::VaArg { list, .. } => vec![list],
            Self::Mul { lhs, rhs, .. }
            | Self::Div { lhs, rhs, .. }
            | Self::Mod { lhs, rhs, .. }
            | Self::Add { lhs, rhs, .. }
            | Self::AddPtr { lhs, rhs, .. }
            | Self::Sub { lhs, rhs, .. }
            | Self::LeftShift { lhs, rhs, .. }
            | Self::RightShift { lhs, rhs, .. }
            | Self::And { lhs, rhs, .. }
            | Self::Or { lhs, rhs, .. }
            | Self::Xor { lhs, rhs, .. }
            | Self::Equal { lhs, rhs, .. }
            | Self::NotEq { lhs, rhs, .. }
            | Self::Less { lhs, rhs, .. }
            | Self::LessOrEq { lhs, rhs, .. }
            | Self::Greater { lhs, rhs, .. }
            | Self::GreaterOrEq { lhs, rhs, .. } => vec![lhs, rhs],
            Self::JumpOnZero { expr, .. }
            | Self::JumpOnNotZero { expr, .. }
            | Self::Switch { expr, .. } => vec![expr],
            Self::Return(_, expr) => expr.into_iter().collect(),
            Self::Phi { srcs, .. } => {
                srcs.into_iter().map(|(_, src)| src).collect()
            }
            Self::Capability { src, argument, .. } => {
                [src].into_iter().chain(argument).collect()
            }
            Self::Jump(_) | Self::GetAddr { .. } => Vec::new(),
        }
    };
}

macro_rules! target {
    ($op:expr) => {
        match $op {
            Self::Call { dst, .. } => dst.into_iter().next(),
            Self::FpToInt { dst, .. }
            | Self::FpToUlong { dst, .. }
            | Self::FpToFp { dst, .. }
            | Self::IntToFp { dst, .. }
            | Self::SignExt { dst, .. }
            | Self::ZeroExt { dst, .. }
            | Self::Truncate { dst, .. }
            | Self::Inv { dst, .. }
            | Self::Neg { dst, .. }
            | Self::Not { dst, .. }
            | Self::Copy { dst, .. }
            | Self::CopyToOffset { dst, .. }
            | Self::CopyFromOffset { dst, .. }
            | Self::GetAddr { dst, .. }
            | Self::Capability { dst, .. }
            | Self::Load { dst, .. }
            | Self::VaArg { dst, .. }
            | Self::Mul { dst, .. }
            | Self::Div { dst, .. }
            | Self::Mod { dst, .. }
            | Self::Add { dst, .. }
            | Self::AddPtr { dst, .. }
            | Self::Sub { dst, .. }
            | Self::LeftShift { dst, .. }
            | Self::RightShift { dst, .. }
            | Self::And { dst, .. }
            | Self::Or { dst, .. }
            | Self::Xor { dst, .. }
            | Self::Equal { dst, .. }
            | Self::NotEq { dst, .. }
            | Self::Less { dst, .. }
            | Self::LessOrEq { dst, .. }
            | Self::Greater { dst, .. }
            | Self::GreaterOrEq { dst, .. }
            | Self::Phi { dst, .. } => Some(dst),
            Self::Store { .. }
            | Self::VaStart { .. }
            | Self::Jump(_)
            | Self::JumpOnZero { .. }
            | Self::JumpOnNotZero { .. }
            | Self::Switch { .. }
            | Self::Return(..) => None,
        }
    };
}

macro_rules! jump_labels {
    ($op:expr) => {
        match $op {
            Self::Jump(label)
            | Self::JumpOnZero { label, .. }
            | Self::JumpOnNotZero { label, .. } => vec![label],
            Self::Switch { cases, default, .. } => cases
                .into_iter()
                .map(|(_, label)| label)
                .chain([default])
                .collect(),
            _ => Vec::new(),
        }
    };
}

impl Op {
    pub fn is_comparison(&self) -> bool {
        matches!(
            self,
            Self::Not { .. }
                | Self::Equal { .. }
                | Self::NotEq { .. }
                | Self::Less { .. }
                | Self::LessOrEq { .. }
                | Self::Greater { .. }
                | Self::GreaterOrEq { .. }
        )
    }

    // The values which are read. Not what GetAddr points at, as only its
    // address is used.
    pub fn sources(&self) -> Vec<TacId> {
        let sources: Vec<&TacId> = sources!(self);
        sources.into_iter().copied().collect()
    }

    pub fn sources_mut(&mut self) -> Vec<&mut TacId> {
        sources!(self)
    }

    // The object which is written to, unless that's through a pointer.
    pub fn target(&self) -> Option<TacId> {
        target!(self).copied()
    }

    pub fn target_mut(&mut self) -> Option<&mut TacId> {
        target!(self)
    }

    // Everywhere this could jump to.
    pub fn jump_labels(&self) -> Vec<TacId> {
        let labels: Vec<&TacId> = jump_labels!(self);
        labels.into_iter().copied().collect()
    }

    pub fn jump_labels_mut(&mut self) -> Vec<&mut TacId> {
        jump_labels!(self)
    }
}

#[derive(Debug, Clone)]
pub enum Operand {
    Integer {
        ty: TypeRef,
        value: u64,
    },
    Float(f32),
    Double(f64),
    LongDouble(LongDouble),
    Str(Vec<u8>),
    Pseudo {
        ty: TypeRef,
        name: String,
        // This is more than its type needs if that was asked for.
        alignment: usize,
    },
    PlainOperand(TacId),
    DereferencedPtr(TacId),
    SubObject {
        base: TacId,
        off: usize,
    },
    // A bit-field of the struct or union which another operand refers to.
    BitField {
        object: TacId,
        bits: BitField,
    },
    Sym(TypeRef, String),
    // One which each thread has its own of.
    ThreadLocal(TypeRef, String),
}

impl Operand {
    pub fn pseudo(ty: TypeRef, name: String) -> Self {
        let alignment = alignment_of(&ty);
        Self::Pseudo {
            ty,
            name,
            alignment,
        }
    }
}

// What kind of memory something is kept in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Section {
    Data,
    ReadOnly,
    ThreadLocal,
}

#[derive(Debug, Clone)]
pub enum Object {
    StaticInit(TypeRef, TacId),
    StaticInitList(Vec<TacId>),
    Function {
        name: String,
        global: bool,
        return_ty: TypeRef,
        // The most which anything it keeps on the stack needs.
        alignment: usize,
        params: Vec<TacId>,
        tac: Vec<TacId>,
    },
    Data {
        ty: TypeRef,
        name: String,
        global: bool,
        section: Section,
        alignment: usize,
        init: TacId,
    },
}

impl Tac {
    fn operand_type(&self) -> TypeRef {
        match self {
            Self::Operand(
                Operand::Integer { ty, .. }
                | Operand::Pseudo { ty, .. }
                | Operand::Sym(ty, _)
                | Operand::ThreadLocal(ty, _),
            ) => ty.clone(),
            Self::Operand(Operand::Float(_)) => float_type(),
            Self::Operand(Operand::Double(_)) => double_type(),
            Self::Operand(Operand::LongDouble(_)) => long_double_type(),
            _ => unreachable!(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Meta {
    Label(usize),
    // This always comes after any labels on the same code.
    Line(Line),
}

#[derive(Debug, Clone)]
pub enum Tac {
    Op(Op),
    Operand(Operand),
    Object(Object),
    Meta(Meta),
}

impl Tac {
    pub fn is_phi(&self) -> bool {
        matches!(self, Tac::Op(Op::Phi { .. }))
    }
}

#[derive(Debug)]
pub struct TacArena {
    pub arena: Vec<Tac>,
    pub top_level: Vec<TacId>,
    // Whether variables have to stay in memory, for a debugger to find.
    pub keep_variables: bool,
}

impl std::ops::Index<TacId> for TacArena {
    type Output = Tac;

    fn index(&self, id: TacId) -> &Tac {
        &self.arena[id.0]
    }
}

impl TacArena {
    pub fn alloc(&mut self, tac: Tac) -> TacId {
        let id = TacId(self.arena.len());
        self.arena.push(tac);
        id
    }

    pub fn operand_type(&self, id: TacId) -> TypeRef {
        self[id].operand_type()
    }

    // Whether a local variable has to stay in memory. The names of those which
    // aren't in the program start with a dot.
    pub fn is_kept(&self, name: &str) -> bool {
        self.keep_variables && !name.starts_with('.')
    }

    // The first number which isn't used by a label.
    pub fn next_label(&self) -> usize {
        self.arena
            .iter()
            .filter_map(|node| match node {
                Tac::Meta(Meta::Label(idx)) => Some(idx + 1),
                _ => None,
            })
            .max()
            .unwrap_or(0)
    }

    // Changes the body of each function, given its parameters.
    pub fn update_functions(
        &mut self,
        mut update: impl FnMut(&mut Self, &[TacId], &mut Vec<TacId>),
    ) {
        for id in self.top_level.clone() {
            let Tac::Object(Object::Function { params, tac, .. }) =
                &mut self.arena[id.0]
            else {
                continue;
            };
            let params = params.clone();
            let mut body = std::mem::take(tac);

            update(self, &params, &mut body);

            if let Tac::Object(Object::Function { tac, .. }) =
                &mut self.arena[id.0]
            {
                *tac = body;
            }
        }
    }
}

#[derive(Debug)]
pub struct AirStage {
    pub tac: TacArena,
    pub debug: Option<DebugInfo>,
}

pub struct TacGenerator<'a> {
    label_idx: usize,
    tmp_idx: usize,
    label_map: HashMap<String, usize>,
    str_consts: HashMap<(Encoding, Vec<u8>), usize>,
    // The compound literals with static storage which have been used.
    literals: Vec<AstId>,
    pub arena: Vec<Tac>,
    tac_code: Vec<TacId>,
    symtab: Option<SymTab>,
    debug: Option<DebugBuilder<'a>>,
    // What's been made from an integer which can't hold a pointer.
    untagged: HashSet<TacId>,
}

impl AirGenerator for TacGenerator<'_> {
    type Air = AirStage;

    fn new() -> Self {
        Self {
            label_idx: 0,
            tmp_idx: 0,
            label_map: HashMap::new(),
            str_consts: HashMap::new(),
            literals: Vec::new(),
            arena: Vec::new(),
            tac_code: Vec::new(),
            symtab: None,
            debug: None,
            untagged: HashSet::new(),
        }
    }

    fn lower(&mut self, stage: AstStage) -> Self::Air {
        self.symtab = Some(stage.symtab);
        let mut scope: Option<ScopeId> = None;
        self.tac_code.clear();
        for &node_id in &stage.root {
            scope = Some(stage.arena[node_id].scope);
            self.stmt_or_decl(&stage.arena, node_id);
        }
        if let Some(s) = scope {
            let top_scope = self.scopes().upto_top(s);
            let tac_vec = self.symbols(&stage.arena, top_scope);
            self.tac_code.extend(tac_vec);
        }
        let debug = self.debug.take().map(|builder| {
            let symtab = self.scopes();
            let mut info = builder.info;
            info.scope_parents = symtab.scopes.parents();
            info.enums = symtab
                .enums
                .iter()
                .filter(|(scope, _)| !symtab.has_parent(*scope))
                .map(|(_, ty)| ty.clone())
                .collect();
            info
        });
        AirStage {
            tac: TacArena {
                arena: std::mem::take(&mut self.arena),
                top_level: std::mem::take(&mut self.tac_code),
                keep_variables: debug.is_some(),
            },
            debug,
        }
    }
}

impl<'src> TacGenerator<'src> {
    // Also collects what a debugger needs. The preprocessor knows where the
    // code came from.
    pub fn with_debug_info(mut self, preprocessor: &'src Preprocessor) -> Self {
        self.debug = Some(DebugBuilder::new(preprocessor));
        self
    }

    // Records that what follows is from this offset into the source.
    fn emit_line(&mut self, offset: usize, scope: ScopeId) {
        if let Some(place) = self.debug.as_mut().and_then(|d| d.place(offset)) {
            let line = self.alloc(Tac::Meta(Meta::Line(Line {
                place,
                scope,
                is_body_start: false,
            })));
            self.emit(line);
        }
    }

    fn emit_stmt_line(&mut self, arena: &AstArena, stmt: AstId) {
        if let Some(offset) = start_of_stmt(arena, stmt) {
            self.emit_line(offset, arena[stmt].scope);
        }
    }

    // The condition of a loop is run again after the body, so has a line of its
    // own. Without a name to go by, it's taken to be where the loop is.
    fn emit_cond_line(
        &mut self,
        arena: &AstArena,
        cond: AstId,
        offset: Option<usize>,
        scope: ScopeId,
    ) {
        let offset = arena.key_token(cond).map(|t| t.loc.start).or(offset);
        if let Some(offset) = offset {
            self.emit_line(offset, scope);
        }
    }

    // The debugger stops here for a breakpoint on the function.
    fn emit_body_start(
        &mut self,
        arena: &AstArena,
        body: AstId,
        scope: ScopeId,
    ) {
        let AstKind::Block { body: stmts } = &arena[body].kind else {
            unreachable!()
        };
        let offset = stmts
            .iter()
            .find_map(|stmt| self.first_code(arena, *stmt))
            .or_else(|| Some(arena.stmt_loc(body)?.end - 1));
        let start = self.tac_code.len();
        if let Some(offset) = offset {
            self.emit_line(offset, scope);
        }
        for id in &self.tac_code[start..] {
            if let Tac::Meta(Meta::Line(line)) = &mut self.arena[id.0] {
                line.is_body_start = true;
            }
        }
    }

    fn debug_variable(
        &mut self,
        arena: &AstArena,
        sym: SymId,
        name: &Token,
        ty: &TypeRef,
        is_param: bool,
    ) -> Option<debug::Variable> {
        let place = self.debug.as_mut()?.place(name.loc.start);
        let symtab = self.scopes();

        Some(debug::Variable {
            name: arena.token_str(name).to_string(),
            symbol: symtab[sym].name.clone(),
            ty: ty.clone(),
            alignment: alignment_of(ty).max(symtab.alignment(sym)),
            scope: symtab[sym].at_scope,
            place,
            storage: if !has_static_storage_duration(symtab, sym) {
                Storage::Stack(None)
            } else if symtab[sym].is_thread_local {
                Storage::ThreadLocal
            } else {
                Storage::Static
            },
            is_param,
            is_global: has_linkage(symtab, sym)
                && symtab[sym].storage_class != Some(StorageClass::Static),
        })
    }

    // Adds a variable to the function which is being generated.
    fn debug_local(
        &mut self,
        arena: &AstArena,
        sym: SymId,
        name: &Token,
        ty: &TypeRef,
        is_param: bool,
    ) {
        if let Some(variable) =
            self.debug_variable(arena, sym, name, ty, is_param)
            && let Some(debug) = &mut self.debug
            && let Some(function) = debug.info.functions.last_mut()
        {
            function.variables.push(variable);
        }
    }

    fn debug_function(
        &mut self,
        arena: &AstArena,
        name: &Token,
        ty: &TypeRef,
        scope: ScopeId,
        is_global: bool,
    ) {
        if let Some(debug) = &mut self.debug {
            let place = debug.place(name.loc.start);
            debug.info.functions.push(debug::Function {
                name: arena.token_str(name).to_string(),
                ty: ty.clone(),
                scope,
                place,
                is_global,
                variables: Vec::new(),
            });
        }
    }

    fn debug_typedef(&mut self, arena: &AstArena, node: &Ast) {
        let AstKind::Typedef { name, previous, .. } = &node.kind else {
            unreachable!()
        };
        if self.scopes().has_parent(node.scope) || previous.is_some() {
            return;
        }
        if let Some(debug) = &mut self.debug {
            let place = debug.place(name.loc.start);
            debug.info.typedefs.push(debug::Typedef {
                name: arena.token_str(name).to_string(),
                ty: node.ty.clone(),
                place,
            });
        }
    }

    fn alloc(&mut self, tac: Tac) -> TacId {
        let id = TacId(self.arena.len());
        self.arena.push(tac);
        id
    }

    fn emit_op(&mut self, op: Op) {
        let id = self.alloc(Tac::Op(op));
        self.emit(id);
    }

    fn emit_copy(&mut self, ty: &TypeRef, src: TacId, dst: TacId) {
        let ty = ty.clone();
        self.emit_op(Op::Copy { ty, src, dst });
    }

    fn scopes(&self) -> &SymTab {
        self.symtab.as_ref().unwrap()
    }

    fn incr_label_idx(&mut self) -> usize {
        let idx = self.label_idx;
        self.label_idx += 1;
        idx
    }

    // A constant of a floating point type.
    fn const_fp(&mut self, ty: &TypeRef, value: f64) -> TacId {
        self.alloc(Tac::Operand(if is_float_type(ty) {
            Operand::Float(value as f32)
        } else if is_long_double_type(ty) {
            Operand::LongDouble(LongDouble::from_f64(value))
        } else {
            Operand::Double(value)
        }))
    }

    fn const_string(&mut self, encoding: Encoding, bytes: &[u8]) -> TacId {
        let key = (encoding, bytes.to_vec());
        let idx = if let Some(idx) = self.str_consts.get(&key) {
            *idx
        } else {
            let idx = self.incr_label_idx();
            self.str_consts.insert(key, idx);
            idx
        };

        self.alloc(Tac::Operand(Operand::Sym(
            string_type(encoding, bytes),
            format!(".LS{idx}"),
        )))
    }

    fn named_label(&mut self, name: &str) -> TacId {
        if !self.label_map.contains_key(name) {
            let idx = self.incr_label_idx();
            self.label_map.insert(name.to_string(), idx);
        }
        self.alloc(Tac::Meta(Meta::Label(*self.label_map.get(name).unwrap())))
    }

    fn label(&mut self) -> TacId {
        let idx = self.incr_label_idx();
        self.alloc(Tac::Meta(Meta::Label(idx)))
    }

    fn continue_label(&mut self, scope: ScopeId) -> TacId {
        let loop_scope = self.scopes().upto(scope, ScopeKind::Loop).unwrap();
        let label = format!(".continue.{}", loop_scope.0);
        self.named_label(&label)
    }

    fn break_label(&mut self, scope: ScopeId) -> TacId {
        let loop_or_switch = self
            .scopes()
            .upto_any(scope, &[ScopeKind::Loop, ScopeKind::Switch])
            .unwrap();
        let label = format!(".break.{}", loop_or_switch.0);
        self.named_label(&label)
    }

    fn case_label(&mut self, scope: ScopeId, case_idx: usize) -> TacId {
        let switch_scope =
            self.scopes().upto(scope, ScopeKind::Switch).unwrap();
        let label = format!(".case.{}.{}", case_idx, switch_scope.0);
        self.named_label(&label)
    }

    // The most which is needed by the variables used since this point, and the
    // arguments passed.
    fn stack_alignment(&self, start: usize) -> usize {
        let of_operand = |id: &TacId| match &self.arena[id.0] {
            Tac::Operand(Operand::Sym(ty, _) | Operand::ThreadLocal(ty, _)) => {
                alignment_of(ty)
            }
            _ => 1,
        };

        self.arena[start..]
            .iter()
            .map(|node| match node {
                Tac::Operand(Operand::Pseudo { alignment, .. }) => *alignment,
                Tac::Op(Op::Call { args, .. }) => {
                    args.iter().map(of_operand).max().unwrap_or(1)
                }
                _ => 1,
            })
            .max()
            .unwrap_or(1)
    }

    fn tmp_var(&mut self, ty: TypeRef) -> TacId {
        self.tmp_object(unqualified_type(&ty))
    }

    fn tmp_object(&mut self, ty: TypeRef) -> TacId {
        let name = self.tmp_name();
        self.alloc(Tac::Operand(Operand::pseudo(ty, name)))
    }

    fn tmp_name(&mut self) -> String {
        let name = format!(".tmp.{}", self.tmp_idx);
        self.tmp_idx += 1;
        name
    }

    fn variable_operand(&self, sym: SymId, ty: TypeRef) -> Operand {
        let symtab = self.scopes();
        let name = symtab[sym].name.clone();

        if !has_static_storage_duration(symtab, sym) {
            let alignment = alignment_of(&ty).max(symtab.alignment(sym));
            Operand::Pseudo {
                ty,
                name,
                alignment,
            }
        } else if symtab[sym].is_thread_local {
            Operand::ThreadLocal(ty, name)
        } else {
            Operand::Sym(ty, name)
        }
    }

    fn binop(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
        rhs: AstId,
    ) -> (TacId, TacId, TacId) {
        let lhs_val = self.expr_and_convert(arena, lhs);
        let rhs_val = self.expr_and_convert(arena, rhs);
        let dst = self.tmp_var(node.ty.clone());

        (lhs_val, rhs_val, dst)
    }

    fn unop(
        &mut self,
        arena: &AstArena,
        ty: &TypeRef,
        lhs: AstId,
    ) -> (TacId, TacId) {
        let src = self.expr_and_convert(arena, lhs);
        let dst = self.tmp_var(ty.clone());

        (src, dst)
    }

    // Stores a value in an object, returning an operand for the value stored.
    fn store_to(&mut self, loc: TacId, ty: &TypeRef, src: TacId) -> TacId {
        if let Tac::Operand(Operand::BitField { object, bits }) =
            &self.arena[loc.0]
        {
            return self.store_bits(*object, *bits, ty, src);
        }

        let ty = ty.clone();
        let is_volatile = is_volatile(&ty);

        let op = match &self.arena[loc.0] {
            Tac::Operand(Operand::PlainOperand(obj)) => {
                self.emit_copy(&ty, src, *obj);

                // Using the result mustn't read the object again.
                if is_volatile {
                    return self
                        .alloc(Tac::Operand(Operand::PlainOperand(src)));
                }
                return loc;
            }
            Tac::Operand(Operand::DereferencedPtr(ptr)) => {
                Op::Store { ty, src, dst: *ptr }
            }
            Tac::Operand(Operand::SubObject { base, off }) => {
                Op::CopyToOffset {
                    ty,
                    src,
                    dst: *base,
                    off: *off,
                }
            }
            _ => unreachable!(),
        };

        self.emit_op(op);

        self.alloc(Tac::Operand(Operand::PlainOperand(src)))
    }

    fn integer(&mut self, ty: &TypeRef, value: u64) -> TacId {
        self.alloc(Tac::Operand(Operand::Integer {
            ty: ty.clone(),
            value,
        }))
    }

    fn shift_left_by(
        &mut self,
        ty: &TypeRef,
        val: TacId,
        count: usize,
    ) -> TacId {
        if count == 0 {
            return val;
        }
        let count = self.integer(&int_type(true), count as u64);
        let dst = self.tmp_var(ty.clone());
        self.emit_shl(val, count, dst);
        dst
    }

    fn shift_right_by(
        &mut self,
        ty: &TypeRef,
        val: TacId,
        count: usize,
    ) -> TacId {
        if count == 0 {
            return val;
        }
        let count = self.integer(&int_type(true), count as u64);
        let dst = self.tmp_var(ty.clone());
        self.emit_shr(ty, val, count, dst);
        dst
    }

    fn mask(&mut self, ty: &TypeRef, val: TacId, mask: u64) -> TacId {
        let mask = self.integer(ty, mask);
        let dst = self.tmp_var(ty.clone());
        self.emit_and(ty, val, mask, dst);
        dst
    }

    // Gets some of the bits of an unsigned value, as the value of a bit-field.
    fn extract_bits(
        &mut self,
        val: TacId,
        val_ty: &TypeRef,
        bits: BitField,
        ty: &TypeRef,
    ) -> TacId {
        let nr_bits = size_of(val_ty) * 8;
        let high = self.shift_left_by(val_ty, val, nr_bits - bits.end());

        // This copies the sign into the bits above it, if there is one.
        let shift_ty = if is_signed(ty) && nr_bits == 64 {
            long_type(true)
        } else if is_signed(ty) {
            int_type(true)
        } else {
            val_ty.clone()
        };
        let high = self.cast(val_ty, &shift_ty, high);
        let low = self.shift_right_by(&shift_ty, high, nr_bits - bits.width);

        self.cast(&shift_ty, &unqualified_type(ty), low)
    }

    fn load_bits(
        &mut self,
        object: TacId,
        bits: BitField,
        ty: &TypeRef,
    ) -> TacId {
        // The smallest type which can be read with all of the bits in it.
        let size: Option<usize> = [1, 2, 4, 8].into_iter().find(|size| {
            bits.start / (size * 8) == (bits.end() - 1) / (size * 8)
        });
        let Some(size) = size.filter(|size| *size == 1 || !bits.is_packed)
        else {
            return self.load_packed_bits(object, bits, ty);
        };
        let off = bits.start / (size * 8) * size;
        let unit_ty = unsigned_type(size);
        let val_ty = unsigned_type(size.max(4));

        let unit = self.offset_operand(object, off);
        let load_ty = qualified_type(&unit_ty, qualifiers_of(ty));
        let val = self.convert(unit, &load_ty);
        let val = self.cast(&unit_ty, &val_ty, val);

        let bits = BitField {
            start: bits.start - off * 8,
            ..bits
        };
        self.extract_bits(val, &val_ty, bits, ty)
    }

    // Joins up the bytes which a bit-field is in, as reading any more of them
    // could go past the end of a packed struct.
    fn load_packed_bits(
        &mut self,
        object: TacId,
        bits: BitField,
        ty: &TypeRef,
    ) -> TacId {
        let val_ty = unsigned_type(size_of(ty).max(4));
        let last = bits.end().div_ceil(8);
        let mut pos = bits.start / 8;
        let mut val = self.integer(&val_ty, 0);

        while pos < last {
            let size = bit_field_unit(pos, last, size_of(&val_ty));
            let unit_ty = unsigned_type(size);
            let load_ty = qualified_type(&unit_ty, qualifiers_of(ty));

            let unit = self.offset_operand(object, pos);
            let part = self.convert(unit, &load_ty);
            let part = self.cast(&unit_ty, &val_ty, part);
            let part = if bits.start > pos * 8 {
                self.shift_right_by(&val_ty, part, bits.start - pos * 8)
            } else {
                self.shift_left_by(&val_ty, part, pos * 8 - bits.start)
            };

            let joined = self.tmp_var(val_ty.clone());
            self.emit_or(&val_ty, val, part, joined);
            val = joined;
            pos += size;
        }

        self.extract_bits(val, &val_ty, BitField { start: 0, ..bits }, ty)
    }

    // Only the bytes which the bit-field is in are written to, as the others
    // can belong to members which something else is using.
    fn store_bits(
        &mut self,
        object: TacId,
        bits: BitField,
        ty: &TypeRef,
        src: TacId,
    ) -> TacId {
        let val_ty = unsigned_type(size_of(ty).max(4));
        let val = self.cast(&unqualified_type(ty), &val_ty, src);
        let last = bits.end().div_ceil(8);
        let mut pos = bits.start / 8;

        while pos < last {
            let size = bit_field_unit(pos, last, size_of(&val_ty));
            let unit_ty = unsigned_type(size);
            let store_ty = qualified_type(&unit_ty, qualifiers_of(ty));
            let unit = self.offset_operand(object, pos);

            // The part of the bit-field which is in this unit.
            let unit_start = pos * 8;
            let start = bits.start.max(unit_start) - unit_start;
            let end = bits.end().min(unit_start + size * 8) - unit_start;

            let mut part = if bits.start > unit_start {
                self.shift_left_by(&val_ty, val, bits.start - unit_start)
            } else {
                self.shift_right_by(&val_ty, val, unit_start - bits.start)
            };

            if end - start < size * 8 {
                let mask = ((1u64 << (end - start)) - 1) << start;
                let old = self.convert(unit, &store_ty);
                let old = self.cast(&unit_ty, &val_ty, old);
                let old = self.mask(&val_ty, old, !mask);
                let new = self.mask(&val_ty, part, mask);
                part = self.tmp_var(val_ty.clone());
                self.emit_or(&val_ty, old, new, part);
            }

            let part = self.cast(&val_ty, &unit_ty, part);
            self.store_to(unit, &store_ty, part);
            pos += size;
        }

        let bits = BitField { start: 0, ..bits };
        let stored = self.extract_bits(val, &val_ty, bits, ty);
        self.alloc(Tac::Operand(Operand::PlainOperand(stored)))
    }

    fn add_offset(&mut self, ptr: TacId, off: usize) -> TacId {
        if off == 0 {
            return ptr;
        }

        let addr = self.tmp_var(pointer_type(&char_type()));
        let index = self.integer(&long_type(true), off as u64);
        self.emit_op(Op::AddPtr {
            lhs: ptr,
            rhs: index,
            scale: 1,
            dst: addr,
        });

        addr
    }

    fn emit_incr_or_decr(
        &mut self,
        ty: &TypeRef,
        val: TacId,
        incr: bool,
    ) -> TacId {
        if is_bool_type(ty) {
            let int_ty = int_type(true);
            let val = self.cast(ty, &int_ty, val);
            let val = self.emit_incr_or_decr(&int_ty, val, incr);
            return self.cast(&int_ty, ty, val);
        }

        let ty = ty.clone();
        let dst = self.tmp_var(ty.clone());

        let op = if is_pointer_type(&ty) || is_intcap_type(&ty) {
            let step: i64 = if incr { 1 } else { -1 };
            let rhs = self.integer(&long_type(true), step as u64);
            let scale = if is_pointer_type(&ty) {
                size_of(&as_base_type(&ty))
            } else {
                1
            };
            Op::AddPtr {
                lhs: val,
                rhs,
                scale,
                dst,
            }
        } else {
            let one = if is_fp_type(&ty) {
                self.const_fp(&ty, 1.0)
            } else {
                self.integer(&ty, 1)
            };
            if incr {
                Op::Add {
                    ty,
                    lhs: val,
                    rhs: one,
                    dst,
                }
            } else {
                Op::Sub {
                    ty,
                    lhs: val,
                    rhs: one,
                    dst,
                }
            }
        };

        self.emit_op(op);

        dst
    }

    fn pre_incr_or_decr(
        &mut self,
        arena: &AstArena,
        ty: &TypeRef,
        lhs: AstId,
        incr: bool,
    ) -> TacId {
        let loc = self.expr(arena, lhs);
        let loc_ty = type_of(arena, lhs);
        let val = self.convert(loc, &loc_ty);

        let new_val = self.emit_incr_or_decr(ty, val, incr);
        let stored = self.store_to(loc, &loc_ty, new_val);

        // The new value might not have fitted in a bit-field.
        if let Tac::Operand(Operand::BitField { .. }) = &self.arena[loc.0] {
            return self.convert(stored, &unqualified_type(&loc_ty));
        }

        new_val
    }

    fn post_incr_or_decr(
        &mut self,
        arena: &AstArena,
        ty: &TypeRef,
        lhs: AstId,
        incr: bool,
    ) -> TacId {
        let loc = self.expr(arena, lhs);
        let loc_ty = type_of(arena, lhs);
        let val = self.convert(loc, &loc_ty);

        let old_val = self.tmp_var(ty.clone());
        self.emit_copy(ty, val, old_val);

        let new_val = self.emit_incr_or_decr(ty, val, incr);
        self.store_to(loc, &loc_ty, new_val);

        old_val
    }

    // Jumps to a label if a condition is true, or if it's false. Otherwise
    // carries on with what comes next.
    fn jump_if(
        &mut self,
        arena: &AstArena,
        cond: AstId,
        when: bool,
        label: TacId,
    ) {
        match &arena[cond].kind {
            AstKind::Not { expr } => self.jump_if(arena, *expr, !when, label),
            AstKind::LogicAnd { left, right } => {
                self.jump_if_either(arena, *left, *right, false, when, label)
            }
            AstKind::LogicOr { left, right } => {
                self.jump_if_either(arena, *left, *right, true, when, label)
            }
            _ => {
                let expr = self.expr_and_convert(arena, cond);
                self.emit_op(if when {
                    Op::JumpOnNotZero { expr, label }
                } else {
                    Op::JumpOnZero { expr, label }
                });
            }
        }
    }

    // As above for two conditions, where one being the deciding value settles
    // it. The second is only evaluated if the first didn't.
    fn jump_if_either(
        &mut self,
        arena: &AstArena,
        lhs: AstId,
        rhs: AstId,
        deciding: bool,
        when: bool,
        label: TacId,
    ) {
        if deciding == when {
            self.jump_if(arena, lhs, when, label);
            self.jump_if(arena, rhs, when, label);
        } else {
            let end_label = self.label();
            self.jump_if(arena, lhs, deciding, end_label);
            self.jump_if(arena, rhs, when, label);
            self.emit(end_label);
        }
    }

    fn logical(
        &mut self,
        arena: &AstArena,
        ty: &TypeRef,
        lhs: AstId,
        rhs: AstId,
        deciding: bool,
    ) -> TacId {
        let decided_label = self.label();
        let end_label = self.label();
        let result = self.tmp_var(ty.clone());
        self.jump_if(arena, lhs, deciding, decided_label);
        self.jump_if(arena, rhs, deciding, decided_label);
        self.copy_bool(ty, !deciding, result);
        self.emit_op(Op::Jump(end_label));
        self.emit(decided_label);
        self.copy_bool(ty, deciding, result);
        self.emit(end_label);
        result
    }

    fn copy_bool(&mut self, ty: &TypeRef, value: bool, dst: TacId) {
        let src = self.integer(ty, value as u64);
        self.emit_copy(ty, src, dst);
    }

    fn assign(&mut self, arena: &AstArena, lhs: AstId, rhs: AstId) -> TacId {
        let loc = self.expr(arena, lhs);
        let rhs_val = self.expr_and_convert(arena, rhs);

        self.store_to(loc, &type_of(arena, lhs), rhs_val)
    }

    fn compound_assign(&mut self, arena: &AstArena, rhs: AstId) -> TacId {
        let result_ty = arena[rhs].ty.clone();

        let binop_id = match &arena[rhs].kind {
            AstKind::Cast { expr, .. } => *expr,
            _ => rhs,
        };

        let inner = &arena[binop_id];
        let op_ty = inner.ty.clone();

        let (inner_lhs, inner_rhs) = match &inner.kind {
            AstKind::Add { left, right } => (*left, *right),
            AstKind::Subtract { left, right } => (*left, *right),
            AstKind::Multiply { left, right } => (*left, *right),
            AstKind::Divide { left, right } => (*left, *right),
            AstKind::Modulo { left, right } => (*left, *right),
            AstKind::LeftShift { left, right } => (*left, *right),
            AstKind::RightShift { left, right } => (*left, *right),
            AstKind::And { left, right } => (*left, *right),
            AstKind::Or { left, right } => (*left, *right),
            AstKind::Xor { left, right } => (*left, *right),
            _ => unreachable!(),
        };

        let loc_val_ty = type_of(arena, inner_lhs);

        let (loc, loc_ty, val) =
            if let AstKind::Cast { expr, .. } = &arena[inner_lhs].kind {
                let inner_ty = type_of(arena, *expr);
                let loc = self.expr(arena, *expr);
                let val = self.convert(loc, &inner_ty);
                let val = self.cast(&inner_ty, &loc_val_ty, val);
                (loc, inner_ty, val)
            } else {
                let loc = self.expr(arena, inner_lhs);
                let val = self.convert(loc, &loc_val_ty);
                (loc, loc_val_ty.clone(), val)
            };

        let rhs_val = self.expr_and_convert(arena, inner_rhs);

        let result = self.tmp_var(op_ty.clone());

        match &inner.kind {
            AstKind::Add { .. } => {
                self.emit_add(&op_ty, val, rhs_val, result, &loc_val_ty);
            }
            AstKind::Subtract { .. } => {
                self.emit_sub(&op_ty, val, rhs_val, result, &loc_val_ty);
            }
            AstKind::Multiply { .. } => {
                self.emit_mul(&op_ty, val, rhs_val, result);
            }
            AstKind::Divide { .. } => {
                self.emit_div(&op_ty, val, rhs_val, result);
            }
            AstKind::Modulo { .. } => {
                self.emit_mod(&op_ty, val, rhs_val, result);
            }
            AstKind::LeftShift { .. } => {
                self.emit_shl(val, rhs_val, result);
            }
            AstKind::RightShift { .. } => {
                self.emit_shr(&op_ty, val, rhs_val, result);
            }
            AstKind::And { .. } => {
                self.emit_and(&op_ty, val, rhs_val, result);
            }
            AstKind::Or { .. } => {
                self.emit_or(&op_ty, val, rhs_val, result);
            }
            AstKind::Xor { .. } => {
                self.emit_xor(&op_ty, val, rhs_val, result);
            }
            _ => unreachable!(),
        }

        let result = if binop_id != rhs {
            self.cast(&op_ty, &result_ty, result)
        } else {
            result
        };

        self.store_to(loc, &loc_ty, result)
    }

    fn ternary(
        &mut self,
        arena: &AstArena,
        ty: &TypeRef,
        lhs: AstId,
        middle: AstId,
        rhs: AstId,
    ) -> TacId {
        let else_label = self.label();
        self.jump_if(arena, lhs, false, else_label);
        let then_val = self.expr_and_convert(arena, middle);
        let result = self.tmp_var(ty.clone());
        if !is_void_type(ty) {
            self.emit_copy(ty, then_val, result);
        }
        let end_label = self.label();
        self.emit_op(Op::Jump(end_label));
        self.emit(else_label);
        let else_val = self.expr_and_convert(arena, rhs);
        if !is_void_type(ty) {
            self.emit_copy(ty, else_val, result);
        }
        self.emit(end_label);
        result
    }

    fn capability_op(
        &mut self,
        ty: &TypeRef,
        op: CapabilityOp,
        src: TacId,
        argument: Option<TacId>,
    ) -> TacId {
        let dst = self.tmp_var(ty.clone());
        self.emit_op(Op::Capability {
            op,
            src,
            argument,
            dst,
        });
        dst
    }

    fn capability_fn(
        &mut self,
        ty: &TypeRef,
        function: CapabilityFn,
        value: TacId,
        argument: Option<TacId>,
    ) -> TacId {
        let value_ty = self.arena[value.0].operand_type();
        let long_ty = long_type(false);

        let op = match function {
            CapabilityFn::GetAddress => {
                return self.cast(&value_ty, ty, value);
            }
            CapabilityFn::GetOffset => {
                let address = self.cast(&value_ty, ty, value);
                let base =
                    self.capability_op(ty, CapabilityOp::GetBase, value, None);
                let dst = self.tmp_var(ty.clone());
                return self.emit_sub(ty, address, base, dst, ty);
            }
            CapabilityFn::SetOffset => {
                let offset = argument.unwrap();
                let base = self.capability_op(
                    &long_ty,
                    CapabilityOp::GetBase,
                    value,
                    None,
                );
                let address = self.tmp_var(long_ty.clone());
                self.emit_add(&long_ty, base, offset, address, &long_ty);
                let op = CapabilityOp::SetAddress;
                return self.capability_op(ty, op, value, Some(address));
            }
            CapabilityFn::KeepPermissions => {
                let cleared = self.tmp_var(long_ty);
                self.emit_op(Op::Inv {
                    src: argument.unwrap(),
                    dst: cleared,
                });
                let op = CapabilityOp::ClearPermissions;
                return self.capability_op(ty, op, value, Some(cleared));
            }
            CapabilityFn::ClearTag => {
                let op = CapabilityOp::GetMetadata;
                let metadata = self.capability_op(&long_ty, op, value, None);
                let op = CapabilityOp::SetMetadata;
                return self.capability_op(ty, op, value, Some(metadata));
            }
            CapabilityFn::IsSealed => {
                let op = CapabilityOp::GetType;
                let sealed_ty = self.capability_op(&long_ty, op, value, None);
                return self.cast(&long_ty, ty, sealed_ty);
            }
            CapabilityFn::GetTag => CapabilityOp::GetTag,
            CapabilityFn::GetBase => CapabilityOp::GetBase,
            CapabilityFn::GetLength => CapabilityOp::GetLength,
            CapabilityFn::GetPermissions => CapabilityOp::GetPermissions,
            CapabilityFn::GetType => CapabilityOp::GetType,
            CapabilityFn::SetAddress => CapabilityOp::SetAddress,
            CapabilityFn::SetBounds => CapabilityOp::SetBounds,
            CapabilityFn::SetExactBounds => CapabilityOp::SetExactBounds,
            CapabilityFn::IsSame => CapabilityOp::IsSame,
        };
        self.capability_op(ty, op, value, argument)
    }

    // The address which something that can hold a pointer has.
    fn address_part(&mut self, ty: &TypeRef, val: TacId) -> TacId {
        let val_ty = self.arena[val.0].operand_type();
        if !is_intcap_type(&val_ty) {
            return val;
        }
        let dst = self.tmp_var(ty.clone());
        self.emit_op(Op::Truncate {
            ty: ty.clone(),
            src: val,
            dst,
        });
        dst
    }

    // Does something with addresses. The result can be used in the same way as
    // the left operand, unless only the right one can have come from a pointer.
    fn intcap_op(
        &mut self,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
        emit: impl FnOnce(&mut Self, &TypeRef, TacId, TacId, TacId) -> TacId,
    ) -> TacId {
        let is_untagged = |id: &TacId| {
            self.untagged.contains(id)
                || matches!(
                    self.arena[id.0],
                    Tac::Operand(Operand::Integer { .. })
                )
        };
        let rhs_ty = self.arena[rhs.0].operand_type();
        let is_from_right =
            is_intcap_type(&rhs_ty) && is_untagged(&lhs) && !is_untagged(&rhs);
        if is_untagged(&lhs) && !is_from_right {
            self.untagged.insert(dst);
        }

        let long_ty = long_type(is_signed(ty));
        let lhs_address = self.address_part(&long_ty, lhs);
        let rhs_address = self.address_part(&long_ty, rhs);
        let (source, address) = if is_from_right {
            (rhs, rhs_address)
        } else {
            (lhs, lhs_address)
        };
        let result = self.tmp_var(long_ty.clone());
        emit(self, &long_ty, lhs_address, rhs_address, result);
        self.move_intcap(source, address, result, dst)
    }

    // Changes the address of something which can hold a pointer.
    fn move_intcap(
        &mut self,
        src: TacId,
        from: TacId,
        to: TacId,
        dst: TacId,
    ) -> TacId {
        let distance = self.tmp_var(long_type(true));
        self.emit_op(Op::Sub {
            ty: long_type(true),
            lhs: to,
            rhs: from,
            dst: distance,
        });
        self.emit_op(Op::AddPtr {
            lhs: src,
            rhs: distance,
            scale: 1,
            dst,
        });
        dst
    }

    fn intcap_unary_op(
        &mut self,
        ty: &TypeRef,
        src: TacId,
        dst: TacId,
        op: impl FnOnce(TypeRef, TacId, TacId) -> Op,
    ) -> TacId {
        let long_ty = long_type(is_signed(ty));
        let address = self.address_part(&long_ty, src);
        let result = self.tmp_var(long_ty.clone());
        self.emit_op(op(long_ty, address, result));
        self.move_intcap(src, address, result, dst)
    }

    fn emit_add(
        &mut self,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
        lhs_ty: &TypeRef,
    ) -> TacId {
        if is_pointer_type(lhs_ty) {
            let base_ty = as_base_type(lhs_ty);
            let elem_size = size_of(&base_ty);
            self.emit_op(Op::AddPtr {
                lhs,
                rhs,
                scale: elem_size,
                dst,
            });
        } else if is_intcap_type(ty) {
            self.intcap_op(ty, lhs, rhs, dst, |tac, ty, l, r, d| {
                tac.emit_add(ty, l, r, d, ty)
            });
        } else {
            self.emit_op(Op::Add {
                ty: ty.clone(),
                lhs,
                rhs,
                dst,
            });
        }
        dst
    }

    fn emit_sub(
        &mut self,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
        lhs_ty: &TypeRef,
    ) -> TacId {
        if is_pointer_type(lhs_ty) {
            let base_ty = as_base_type(lhs_ty);
            let elem_size = size_of(&base_ty);
            let byte_offset = if elem_size == 1 {
                rhs
            } else {
                let scale = self.integer(&long_type(false), elem_size as u64);
                let scaled = self.tmp_var(long_type(false));
                self.emit_op(Op::Mul {
                    ty: long_type(false),
                    lhs: rhs,
                    rhs: scale,
                    dst: scaled,
                });
                scaled
            };
            let neg = self.tmp_var(long_type(false));
            self.emit_op(Op::Neg {
                ty: long_type(false),
                src: byte_offset,
                dst: neg,
            });
            self.emit_op(Op::AddPtr {
                lhs,
                rhs: neg,
                scale: 1,
                dst,
            });
        } else if is_intcap_type(ty) {
            self.intcap_op(ty, lhs, rhs, dst, |tac, ty, l, r, d| {
                tac.emit_sub(ty, l, r, d, ty)
            });
        } else {
            self.emit_op(Op::Sub {
                ty: ty.clone(),
                lhs,
                rhs,
                dst,
            });
        }
        dst
    }

    fn emit_mul(
        &mut self,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    ) -> TacId {
        if is_intcap_type(ty) {
            return self.intcap_op(ty, lhs, rhs, dst, Self::emit_mul);
        }
        self.emit_op(Op::Mul {
            ty: ty.clone(),
            lhs,
            rhs,
            dst,
        });
        dst
    }

    fn emit_div(
        &mut self,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    ) -> TacId {
        if is_intcap_type(ty) {
            return self.intcap_op(ty, lhs, rhs, dst, Self::emit_div);
        }
        self.emit_op(Op::Div {
            ty: ty.clone(),
            lhs,
            rhs,
            dst,
        });
        dst
    }

    fn emit_mod(
        &mut self,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    ) -> TacId {
        if is_intcap_type(ty) {
            return self.intcap_op(ty, lhs, rhs, dst, Self::emit_mod);
        }
        self.emit_op(Op::Mod {
            ty: ty.clone(),
            lhs,
            rhs,
            dst,
        });
        dst
    }

    fn emit_shl(&mut self, lhs: TacId, rhs: TacId, dst: TacId) -> TacId {
        let ty = self.arena[dst.0].operand_type();
        if is_intcap_type(&ty) {
            return self.intcap_op(&ty, lhs, rhs, dst, |tac, _, l, r, d| {
                tac.emit_shl(l, r, d)
            });
        }
        self.emit_op(Op::LeftShift { lhs, rhs, dst });
        dst
    }

    fn emit_shr(
        &mut self,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    ) -> TacId {
        if is_intcap_type(ty) {
            return self.intcap_op(ty, lhs, rhs, dst, Self::emit_shr);
        }
        self.emit_op(Op::RightShift {
            ty: ty.clone(),
            lhs,
            rhs,
            dst,
        });
        dst
    }

    fn emit_and(
        &mut self,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    ) -> TacId {
        if is_intcap_type(ty) {
            return self.intcap_op(ty, lhs, rhs, dst, Self::emit_and);
        }
        self.emit_op(Op::And {
            ty: ty.clone(),
            lhs,
            rhs,
            dst,
        });
        dst
    }

    fn emit_or(
        &mut self,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    ) -> TacId {
        if is_intcap_type(ty) {
            return self.intcap_op(ty, lhs, rhs, dst, Self::emit_or);
        }
        self.emit_op(Op::Or {
            ty: ty.clone(),
            lhs,
            rhs,
            dst,
        });
        dst
    }

    fn emit_xor(
        &mut self,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    ) -> TacId {
        if is_intcap_type(ty) {
            return self.intcap_op(ty, lhs, rhs, dst, Self::emit_xor);
        }
        self.emit_op(Op::Xor {
            ty: ty.clone(),
            lhs,
            rhs,
            dst,
        });
        dst
    }

    fn multiply(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
        rhs: AstId,
    ) -> TacId {
        let (lhs_val, rhs_val, dst) = self.binop(arena, node, lhs, rhs);
        self.emit_mul(&node.ty, lhs_val, rhs_val, dst)
    }

    fn divide(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
        rhs: AstId,
    ) -> TacId {
        let (lhs_val, rhs_val, dst) = self.binop(arena, node, lhs, rhs);
        self.emit_div(&node.ty, lhs_val, rhs_val, dst)
    }

    fn modulo(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
        rhs: AstId,
    ) -> TacId {
        let (lhs_val, rhs_val, dst) = self.binop(arena, node, lhs, rhs);
        self.emit_mod(&node.ty, lhs_val, rhs_val, dst)
    }

    fn add(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
        rhs: AstId,
    ) -> TacId {
        let (lhs_val, rhs_val, dst) = self.binop(arena, node, lhs, rhs);
        let lhs_ty = type_of(arena, lhs);
        self.emit_add(&node.ty, lhs_val, rhs_val, dst, &lhs_ty)
    }

    fn subtract_ptrs(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
        rhs: AstId,
    ) -> TacId {
        let (lhs_val, rhs_val, dst) = self.binop(arena, node, lhs, rhs);

        let lhs_ty = type_of(arena, lhs);
        let base_ty = as_base_type(&lhs_ty);

        let elem_size =
            self.integer(&long_type(true), size_of(&base_ty) as u64);

        let long_ty = long_type(true);
        let diff = self.tmp_var(long_ty.clone());

        self.emit_op(Op::Sub {
            ty: long_ty.clone(),
            lhs: lhs_val,
            rhs: rhs_val,
            dst: diff,
        });

        self.emit_op(Op::Div {
            ty: long_ty.clone(),
            lhs: diff,
            rhs: elem_size,
            dst,
        });

        dst
    }

    fn subtract(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
        rhs: AstId,
    ) -> TacId {
        let lhs_ty = type_of(arena, lhs);
        let rhs_ty = type_of(arena, rhs);

        if is_pointer_type(&lhs_ty) && is_pointer_type(&rhs_ty) {
            return self.subtract_ptrs(arena, node, lhs, rhs);
        }

        let (lhs_val, rhs_val, dst) = self.binop(arena, node, lhs, rhs);
        self.emit_sub(&node.ty, lhs_val, rhs_val, dst, &lhs_ty)
    }

    fn shift_left(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
        rhs: AstId,
    ) -> TacId {
        let (lhs_val, rhs_val, dst) = self.binop(arena, node, lhs, rhs);
        self.emit_shl(lhs_val, rhs_val, dst)
    }

    fn shift_right(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
        rhs: AstId,
    ) -> TacId {
        let (lhs_val, rhs_val, dst) = self.binop(arena, node, lhs, rhs);
        self.emit_shr(&node.ty, lhs_val, rhs_val, dst)
    }

    fn and(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
        rhs: AstId,
    ) -> TacId {
        let (lhs_val, rhs_val, dst) = self.binop(arena, node, lhs, rhs);
        self.emit_and(&node.ty, lhs_val, rhs_val, dst)
    }

    fn or(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
        rhs: AstId,
    ) -> TacId {
        let (lhs_val, rhs_val, dst) = self.binop(arena, node, lhs, rhs);
        self.emit_or(&node.ty, lhs_val, rhs_val, dst)
    }

    fn xor(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
        rhs: AstId,
    ) -> TacId {
        let (lhs_val, rhs_val, dst) = self.binop(arena, node, lhs, rhs);
        self.emit_xor(&node.ty, lhs_val, rhs_val, dst)
    }

    fn equal(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
        rhs: AstId,
    ) -> TacId {
        let cmp_ty = type_of(arena, lhs);
        let (lhs_val, rhs_val, dst) = self.binop(arena, node, lhs, rhs);

        self.emit_op(Op::Equal {
            ty: cmp_ty,
            lhs: lhs_val,
            rhs: rhs_val,
            dst,
        });

        dst
    }

    fn not_eq(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
        rhs: AstId,
    ) -> TacId {
        let cmp_ty = type_of(arena, lhs);
        let (lhs_val, rhs_val, dst) = self.binop(arena, node, lhs, rhs);

        self.emit_op(Op::NotEq {
            ty: cmp_ty,
            lhs: lhs_val,
            rhs: rhs_val,
            dst,
        });

        dst
    }

    fn less(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
        rhs: AstId,
    ) -> TacId {
        let cmp_ty = type_of(arena, lhs);
        let (lhs_val, rhs_val, dst) = self.binop(arena, node, lhs, rhs);

        self.emit_op(Op::Less {
            ty: cmp_ty,
            lhs: lhs_val,
            rhs: rhs_val,
            dst,
        });

        dst
    }

    fn less_or_eq(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
        rhs: AstId,
    ) -> TacId {
        let (lhs_val, rhs_val, dst) = self.binop(arena, node, lhs, rhs);

        let cmp_ty = type_of(arena, lhs);
        self.emit_op(Op::LessOrEq {
            ty: cmp_ty,
            lhs: lhs_val,
            rhs: rhs_val,
            dst,
        });

        dst
    }

    fn greater(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
        rhs: AstId,
    ) -> TacId {
        let cmp_ty = type_of(arena, lhs);
        let (lhs_val, rhs_val, dst) = self.binop(arena, node, lhs, rhs);

        self.emit_op(Op::Greater {
            ty: cmp_ty,
            lhs: lhs_val,
            rhs: rhs_val,
            dst,
        });

        dst
    }

    fn greater_or_eq(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
        rhs: AstId,
    ) -> TacId {
        let (lhs_val, rhs_val, dst) = self.binop(arena, node, lhs, rhs);

        let cmp_ty = type_of(arena, lhs);
        self.emit_op(Op::GreaterOrEq {
            ty: cmp_ty,
            lhs: lhs_val,
            rhs: rhs_val,
            dst,
        });

        dst
    }

    fn identifier(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        expr_id: AstId,
    ) -> TacId {
        let symtab = self.scopes();
        let sym = resolve(symtab, arena, &expr_id).unwrap();
        let sym_node = &arena[sym_as_node(symtab, sym).unwrap()];

        let operand = match &sym_node.kind {
            AstKind::Function { name, .. } => Operand::Sym(
                sym_node.ty.clone(),
                arena.token_str(name.as_ref().unwrap()).to_string(),
            ),
            _ => self.variable_operand(sym, node.ty.clone()),
        };
        self.alloc(Tac::Operand(operand))
    }

    fn call(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
        args: &[AstId],
    ) -> TacId {
        let mut arg_vals: Vec<TacId> = vec![];

        for &arg in args {
            arg_vals.push(self.expr_and_convert(arena, arg));
        }

        let func_ty = type_of(arena, lhs);
        let is_direct = is_function_type(&func_ty);
        let func_ty = if is_direct {
            func_ty
        } else {
            as_base_type(&func_ty)
        };
        // Without a prototype, it could turn out to be variadic.
        let nr_named = if has_prototype(&func_ty) {
            is_variadic_type(&func_ty).then(|| param_types(&func_ty).len())
        } else {
            Some(args.len())
        };

        let result = self.tmp_var(node.ty.clone());
        let func = if is_direct {
            let loc = self.expr(arena, lhs);
            match &self.arena[loc.0] {
                Tac::Operand(
                    Operand::PlainOperand(func)
                    | Operand::DereferencedPtr(func),
                ) => *func,
                _ => unreachable!(),
            }
        } else {
            self.expr_and_convert(arena, lhs)
        };

        self.emit_op(Op::Call {
            ty: node.ty.clone(),
            func,
            args: arg_vals,
            nr_named,
            dst: (!is_void_type(&node.ty)).then_some(result),
        });

        result
    }

    fn cast_fp_to_ulong(
        &mut self,
        from_ty: &TypeRef,
        ty: &TypeRef,
        lhs: TacId,
        dst: TacId,
    ) {
        let out_of_range = self.label();
        let end = self.label();
        let upper_bound = self.const_fp(from_ty, (i64::MAX as u64 + 1) as f64);

        let too_large = self.tmp_var(int_type(true));
        self.emit_op(Op::GreaterOrEq {
            ty: from_ty.clone(),
            lhs,
            rhs: upper_bound,
            dst: too_large,
        });

        self.emit_op(Op::JumpOnNotZero {
            expr: too_large,
            label: out_of_range,
        });

        self.emit_op(Op::FpToUlong {
            ty: ty.clone(),
            src: lhs,
            dst,
        });
        self.emit_op(Op::Jump(end));

        self.emit(out_of_range);
        let reduced = self.tmp_var(from_ty.clone());
        self.emit_op(Op::Sub {
            ty: from_ty.clone(),
            lhs,
            rhs: upper_bound,
            dst: reduced,
        });
        let converted = self.tmp_var(ty.clone());
        self.emit_op(Op::FpToUlong {
            ty: ty.clone(),
            src: reduced,
            dst: converted,
        });
        let biased = self.tmp_var(ty.clone());
        let bias = self.integer(ty, 9223372036854775808);
        self.emit_op(Op::Add {
            ty: ty.clone(),
            lhs: converted,
            rhs: bias,
            dst: biased,
        });
        self.emit_copy(ty, biased, dst);
        self.emit(end);
    }

    fn cast_ulong_to_fp(&mut self, ty: &TypeRef, lhs: TacId, dst: TacId) {
        let out_of_range = self.label();
        let end = self.label();

        let zero = self.integer(&long_type(false), 0);
        let is_neg = self.tmp_var(int_type(true));
        self.emit_op(Op::Less {
            ty: long_type(true),
            lhs,
            rhs: zero,
            dst: is_neg,
        });

        self.emit_op(Op::JumpOnNotZero {
            expr: is_neg,
            label: out_of_range,
        });

        self.emit_op(Op::IntToFp { src: lhs, dst });
        self.emit_op(Op::Jump(end));

        self.emit(out_of_range);

        let saved = self.tmp_var(long_type(false));

        self.emit_copy(&long_type(false), lhs, saved);

        let shifted_src = self.tmp_var(long_type(false));
        self.emit_copy(&long_type(false), saved, shifted_src);
        let high = self.tmp_var(long_type(false));
        let shift_amount = self.integer(&long_type(false), 1);
        self.emit_op(Op::RightShift {
            ty: long_type(false),
            lhs: shifted_src,
            rhs: shift_amount,
            dst: high,
        });

        let low = self.tmp_var(long_type(false));
        let low_mask = self.integer(&long_type(false), 1);
        self.emit_op(Op::And {
            ty: long_type(false),
            lhs: saved,
            rhs: low_mask,
            dst: low,
        });

        let fixed = self.tmp_var(long_type(false));
        self.emit_op(Op::Or {
            ty: long_type(false),
            lhs: high,
            rhs: low,
            dst: fixed,
        });

        let as_fp = self.tmp_var(ty.clone());
        self.emit_op(Op::IntToFp {
            src: fixed,
            dst: as_fp,
        });

        let doubled = self.tmp_var(ty.clone());
        self.emit_op(Op::Add {
            ty: ty.clone(),
            lhs: as_fp,
            rhs: as_fp,
            dst: doubled,
        });

        self.emit_copy(ty, doubled, dst);

        self.emit(end);
    }

    fn cast_fp_to_uint(&mut self, ty: &TypeRef, lhs: TacId, dst: TacId) {
        let truncated = self.tmp_var(long_type(true));
        self.emit_op(Op::FpToInt {
            ty: long_type(true),
            src: lhs,
            dst: truncated,
        });
        self.emit_op(Op::Truncate {
            ty: ty.clone(),
            src: truncated,
            dst,
        });
    }

    // Anything other than zero is true, so none of the value can be ignored.
    fn cast_to_bool(&mut self, from_ty: &TypeRef, src: TacId) -> TacId {
        let zero = if is_fp_type(from_ty) {
            self.const_fp(from_ty, 0.0)
        } else {
            self.integer(&unqualified_type(from_ty), 0)
        };

        let is_true = self.tmp_var(int_type(true));
        self.emit_op(Op::NotEq {
            ty: from_ty.clone(),
            lhs: src,
            rhs: zero,
            dst: is_true,
        });

        let dst = self.tmp_var(bool_type());
        self.emit_op(Op::Truncate {
            ty: bool_type(),
            src: is_true,
            dst,
        });
        dst
    }

    fn cast(
        &mut self,
        from_ty: &TypeRef,
        to_ty: &TypeRef,
        src: TacId,
    ) -> TacId {
        if is_unqualified_match(from_ty, to_ty) {
            return src;
        }

        if is_bool_type(to_ty) {
            return self.cast_to_bool(from_ty, src);
        }

        // There are no conversions between floating point and types smaller than
        // int, go via int instead.
        if (is_smaller_than_int(from_ty) && is_fp_type(to_ty))
            || (is_fp_type(from_ty) && is_smaller_than_int(to_ty))
        {
            let int_ty = int_type(true);
            let as_int = self.cast(from_ty, &int_ty, src);
            return self.cast(&int_ty, to_ty, as_int);
        }

        // Only the address matters to anything which can't hold a pointer.
        if is_intcap_type(from_ty) && !is_pointer_type(to_ty) {
            let long_ty = long_type(is_signed(from_ty));
            if !is_intcap_type(to_ty) {
                let address = self.address_part(&long_ty, src);
                return self.cast(&long_ty, to_ty, address);
            }
        } else if is_intcap_type(to_ty) && !is_pointer_type(from_ty) {
            let long_ty = long_type(is_signed(to_ty));
            let address = self.cast(from_ty, &long_ty, src);
            let dst = self.tmp_object(to_ty.clone());
            self.emit_op(Op::ZeroExt {
                ty: to_ty.clone(),
                src: address,
                dst,
            });
            self.untagged.insert(dst);
            return dst;
        }

        let dst = self.tmp_object(to_ty.clone());
        let src_is_fp = is_fp_type(from_ty);
        let dst_is_fp = is_fp_type(to_ty);
        let src_is_int = is_int_type(from_ty);
        let dst_is_int = is_int_type(to_ty);

        if src_is_fp && dst_is_int {
            if is_signed(to_ty) {
                self.emit_op(Op::FpToInt {
                    ty: to_ty.clone(),
                    src,
                    dst,
                });
            } else {
                if size_of(to_ty) == 8 {
                    self.cast_fp_to_ulong(from_ty, to_ty, src, dst);
                } else {
                    self.cast_fp_to_uint(to_ty, src, dst);
                }
            }
        } else if src_is_fp && dst_is_fp {
            self.emit_op(Op::FpToFp { src, dst });
        } else if src_is_int && dst_is_fp {
            // A long double can hold any integer.
            if is_signed(from_ty) || is_long_double_type(to_ty) {
                self.emit_op(Op::IntToFp { src, dst });
            } else {
                if size_of(from_ty) == 8 {
                    self.cast_ulong_to_fp(to_ty, src, dst);
                } else {
                    let ext = self.tmp_var(from_ty.clone());
                    self.emit_op(Op::ZeroExt {
                        ty: from_ty.clone(),
                        src,
                        dst: ext,
                    });
                    self.emit_op(Op::IntToFp { src: ext, dst });
                }
            }
        } else if size_of(to_ty) == size_of(from_ty) {
            self.emit_copy(to_ty, src, dst);
        } else if size_of(to_ty) < size_of(from_ty) {
            self.emit_op(Op::Truncate {
                ty: to_ty.clone(),
                src,
                dst,
            });
        } else if is_signed(from_ty) {
            self.emit_op(Op::SignExt {
                ty: to_ty.clone(),
                src,
                dst,
            });
        } else {
            self.emit_op(Op::ZeroExt {
                ty: to_ty.clone(),
                src,
                dst,
            });
        }

        dst
    }

    fn complement(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        lhs: AstId,
    ) -> TacId {
        let (src, dst) = self.unop(arena, &node.ty, lhs);
        if is_intcap_type(&node.ty) {
            return self.intcap_unary_op(&node.ty, src, dst, |_, src, dst| {
                Op::Inv { src, dst }
            });
        }

        self.emit_op(Op::Inv { src, dst });

        dst
    }

    fn negate(&mut self, arena: &AstArena, node: &Ast, lhs: AstId) -> TacId {
        let ty = node.ty.clone();
        let (src, dst) = self.unop(arena, &ty, lhs);
        if is_intcap_type(&ty) {
            return self.intcap_unary_op(&ty, src, dst, |ty, src, dst| {
                Op::Neg { ty, src, dst }
            });
        }

        if is_fp_type(&ty) && !is_long_double_type(&ty) {
            let rhs = self.const_fp(&ty, -0.0);
            self.emit_op(Op::Xor {
                ty,
                lhs: src,
                rhs,
                dst,
            });
        } else {
            self.emit_op(Op::Neg { ty, src, dst });
        }
        dst
    }

    fn not(&mut self, arena: &AstArena, node: &Ast, lhs: AstId) -> TacId {
        let (src, dst) = self.unop(arena, &node.ty, lhs);

        self.emit_op(Op::Not {
            ty: node.ty.clone(),
            src,
            dst,
        });

        dst
    }

    fn deref(&mut self, arena: &AstArena, lhs: AstId) -> TacId {
        let ptr = self.expr_and_convert(arena, lhs);
        self.alloc(Tac::Operand(Operand::DereferencedPtr(ptr)))
    }

    fn addr_of(
        &mut self,
        arena: &AstArena,
        ptr_ty: &TypeRef,
        lhs: AstId,
    ) -> TacId {
        let loc = self.expr(arena, lhs);
        let (obj, off) = match &self.arena[loc.0] {
            Tac::Operand(Operand::PlainOperand(obj)) => (*obj, 0),
            Tac::Operand(Operand::SubObject { base, off }) => (*base, *off),
            Tac::Operand(Operand::DereferencedPtr(ptr)) => {
                let ptr = *ptr;
                return self.alloc(Tac::Operand(Operand::PlainOperand(ptr)));
            }
            _ => unreachable!(),
        };

        let addr = self.tmp_var(ptr_ty.clone());
        self.emit_op(Op::GetAddr {
            ty: ptr_ty.clone(),
            src: obj,
            dst: addr,
        });

        let addr = self.add_offset(addr, off);
        self.alloc(Tac::Operand(Operand::PlainOperand(addr)))
    }

    // A pointer to a va_list, which is what it is already if it's an array.
    fn va_list(&mut self, arena: &AstArena, list: AstId) -> TacId {
        let list_ty = abi().va_list_type();
        if is_array_type(&list_ty) {
            return self.expr_and_convert(arena, list);
        }

        let address = self.addr_of(arena, &pointer_type(&list_ty), list);
        match self.arena[address.0] {
            Tac::Operand(Operand::PlainOperand(address)) => address,
            _ => unreachable!(),
        }
    }

    fn convert(&mut self, operand: TacId, ty: &TypeRef) -> TacId {
        if let Tac::Operand(Operand::BitField { object, bits }) =
            &self.arena[operand.0]
        {
            return self.load_bits(*object, *bits, ty);
        }

        let plain_val = match &self.arena[operand.0] {
            Tac::Operand(Operand::PlainOperand(value)) => Some(*value),
            _ => None,
        };
        if let Some(value) = plain_val {
            if !is_volatile(ty) {
                return value;
            }

            // The object is read once, even if the value isn't used.
            let dst = self.tmp_var(ty.clone());
            self.emit_copy(ty, value, dst);

            return dst;
        }

        if let Tac::Operand(Operand::DereferencedPtr(ptr)) =
            &self.arena[operand.0]
        {
            let ptr = *ptr;
            let dst = self.tmp_var(ty.clone());
            // There's nothing to load through a pointer to void.
            if is_void_type(ty) {
                return dst;
            }
            self.emit_op(Op::Load {
                ty: ty.clone(),
                src: ptr,
                dst,
            });

            return dst;
        }

        if let Tac::Operand(Operand::SubObject { base, off }) =
            &self.arena[operand.0]
        {
            let (src, off) = (*base, *off);
            let dst = self.tmp_var(ty.clone());
            self.emit_op(Op::CopyFromOffset {
                ty: ty.clone(),
                src,
                off,
                dst,
            });

            return dst;
        }

        unreachable!()
    }

    fn member(
        &mut self,
        arena: &AstArena,
        object: AstId,
        name: &Token,
    ) -> TacId {
        let object_ty = type_of(arena, object);
        let TypeKind::Struct(def) = &object_ty.kind else {
            unreachable!()
        };
        let member = def.member(arena.token_str(name)).unwrap();
        let object = self.expr(arena, object);

        match member.bits {
            Some(bits) => {
                self.alloc(Tac::Operand(Operand::BitField { object, bits }))
            }
            None => self.offset_operand(object, member.offset),
        }
    }

    // Refers to what's at an offset into an object.
    fn offset_operand(&mut self, object: TacId, offset: usize) -> TacId {
        let operand = match &self.arena[object.0] {
            Tac::Operand(Operand::PlainOperand(obj)) => Operand::SubObject {
                base: *obj,
                off: offset,
            },
            Tac::Operand(Operand::SubObject { base, off }) => {
                Operand::SubObject {
                    base: *base,
                    off: off + offset,
                }
            }
            Tac::Operand(Operand::DereferencedPtr(ptr)) => {
                let ptr = *ptr;
                Operand::DereferencedPtr(self.add_offset(ptr, offset))
            }
            _ => unreachable!(),
        };

        self.alloc(Tac::Operand(operand))
    }

    fn subscript(&mut self, arena: &AstArena, lhs: AstId, rhs: AstId) -> TacId {
        let ptr_ty = type_of(arena, lhs);
        let base_ty = as_base_type(&ptr_ty);
        let elem_size = size_of(&base_ty);

        let ptr = self.expr_and_convert(arena, lhs);
        let index = self.expr_and_convert(arena, rhs);

        let addr = self.tmp_var(ptr_ty);
        self.emit_op(Op::AddPtr {
            lhs: ptr,
            rhs: index,
            scale: elem_size,
            dst: addr,
        });

        self.alloc(Tac::Operand(Operand::DereferencedPtr(addr)))
    }

    fn expr_and_convert(&mut self, arena: &AstArena, lhs: AstId) -> TacId {
        let operand = self.expr(arena, lhs);
        let ty = type_of(arena, lhs);

        self.convert(operand, &ty)
    }

    fn expr(&mut self, arena: &AstArena, expr_id: AstId) -> TacId {
        let node = &arena[expr_id];
        let ty = type_of(arena, expr_id);
        let result: TacId;
        match &node.kind {
            AstKind::ConstChar(val) => {
                result = self.integer(&ty, *val as u64);
            }
            AstKind::ConstUnsignedChar(val) => {
                result = self.integer(&ty, *val as u64);
            }
            AstKind::ConstString(encoding, bytes) => {
                result = self.const_string(*encoding, bytes);
            }
            AstKind::ConstInt(val) => {
                result = self.integer(&ty, *val as u64);
            }
            AstKind::ConstLong(val) => {
                result = self.integer(&ty, *val as u64);
            }
            AstKind::ConstUnsignedInt(val) => {
                result = self.integer(&ty, *val as u64);
            }
            AstKind::ConstUnsignedLong(val) => {
                result = self.integer(&ty, *val);
            }
            AstKind::ConstFloat(val) => {
                result = self.alloc(Tac::Operand(Operand::Float(*val)));
            }
            AstKind::ConstDouble(val) => {
                result = self.alloc(Tac::Operand(Operand::Double(*val)));
            }
            AstKind::ConstLongDouble(val) => {
                result = self.alloc(Tac::Operand(Operand::LongDouble(*val)));
            }
            AstKind::Complement { expr: lhs } => {
                result = self.complement(arena, node, *lhs);
            }
            AstKind::Negate { expr: lhs } => {
                result = self.negate(arena, node, *lhs);
            }
            AstKind::Plus { expr: lhs } => {
                result = self.expr_and_convert(arena, *lhs);
            }
            AstKind::Not { expr: lhs } => {
                result = self.not(arena, node, *lhs);
            }
            AstKind::PostIncr { expr: lhs } => {
                result = self.post_incr_or_decr(arena, &node.ty, *lhs, true);
            }
            AstKind::PostDecr { expr: lhs } => {
                result = self.post_incr_or_decr(arena, &node.ty, *lhs, false);
            }
            AstKind::PreIncr { expr: lhs } => {
                result = self.pre_incr_or_decr(arena, &node.ty, *lhs, true);
            }
            AstKind::PreDecr { expr: lhs } => {
                result = self.pre_incr_or_decr(arena, &node.ty, *lhs, false);
            }
            AstKind::Multiply {
                left: lhs,
                right: rhs,
            } => {
                result = self.multiply(arena, node, *lhs, *rhs);
            }
            AstKind::Divide {
                left: lhs,
                right: rhs,
            } => {
                result = self.divide(arena, node, *lhs, *rhs);
            }
            AstKind::Modulo {
                left: lhs,
                right: rhs,
            } => {
                result = self.modulo(arena, node, *lhs, *rhs);
            }
            AstKind::Add {
                left: lhs,
                right: rhs,
            } => {
                result = self.add(arena, node, *lhs, *rhs);
            }
            AstKind::Subtract {
                left: lhs,
                right: rhs,
            } => {
                result = self.subtract(arena, node, *lhs, *rhs);
            }
            AstKind::LeftShift {
                left: lhs,
                right: rhs,
            } => {
                result = self.shift_left(arena, node, *lhs, *rhs);
            }
            AstKind::RightShift {
                left: lhs,
                right: rhs,
            } => {
                result = self.shift_right(arena, node, *lhs, *rhs);
            }
            AstKind::And {
                left: lhs,
                right: rhs,
            } => {
                result = self.and(arena, node, *lhs, *rhs);
            }
            AstKind::Or {
                left: lhs,
                right: rhs,
            } => {
                result = self.or(arena, node, *lhs, *rhs);
            }
            AstKind::Xor {
                left: lhs,
                right: rhs,
            } => {
                result = self.xor(arena, node, *lhs, *rhs);
            }
            AstKind::Equal {
                left: lhs,
                right: rhs,
            } => {
                result = self.equal(arena, node, *lhs, *rhs);
            }
            AstKind::NotEq {
                left: lhs,
                right: rhs,
            } => {
                result = self.not_eq(arena, node, *lhs, *rhs);
            }
            AstKind::Less {
                left: lhs,
                right: rhs,
            } => {
                result = self.less(arena, node, *lhs, *rhs);
            }
            AstKind::LessOrEq {
                left: lhs,
                right: rhs,
            } => {
                result = self.less_or_eq(arena, node, *lhs, *rhs);
            }
            AstKind::Greater {
                left: lhs,
                right: rhs,
            } => {
                result = self.greater(arena, node, *lhs, *rhs);
            }
            AstKind::GreaterOrEq {
                left: lhs,
                right: rhs,
            } => {
                result = self.greater_or_eq(arena, node, *lhs, *rhs);
            }
            AstKind::LogicAnd {
                left: lhs,
                right: rhs,
            } => {
                result = self.logical(arena, &node.ty, *lhs, *rhs, false);
            }
            AstKind::LogicOr {
                left: lhs,
                right: rhs,
            } => {
                result = self.logical(arena, &node.ty, *lhs, *rhs, true);
            }
            AstKind::Assign {
                left: lhs,
                right: rhs,
            } => {
                return self.assign(arena, *lhs, *rhs);
            }
            AstKind::CompoundAssign {
                left: _,
                right: rhs,
            } => {
                return self.compound_assign(arena, *rhs);
            }
            AstKind::Ternary {
                left: lhs,
                middle,
                right: rhs,
            } => {
                result = self.ternary(arena, &node.ty, *lhs, *middle, *rhs);
            }
            AstKind::Identifier { .. } => {
                result = self.identifier(arena, node, expr_id);
            }
            AstKind::CompoundLiteral { .. } => {
                result = self.compound_literal(arena, expr_id);
            }
            AstKind::Comma {
                left: lhs,
                right: rhs,
            } => {
                self.expr_and_convert(arena, *lhs);
                result = self.expr_and_convert(arena, *rhs);
            }
            AstKind::Call { expr: lhs, args } => {
                result = self.call(arena, node, *lhs, args);
            }

            AstKind::Cast {
                type_spec: _,
                expr: lhs,
            } => {
                let val = self.expr_and_convert(arena, *lhs);
                let from_ty = type_of(arena, *lhs);
                result = if is_void_type(&node.ty) {
                    self.tmp_var(node.ty.clone())
                } else {
                    self.cast(&from_ty, &node.ty, val)
                };
            }

            AstKind::Initialiser {
                type_spec: _,
                value: Some(lhs),
            } => {
                result = self.expr_and_convert(arena, *lhs);
            }

            AstKind::VaOp { op, list, src } => {
                let list = self.va_list(arena, *list);
                match op {
                    VaOp::Start => {
                        self.emit_op(Op::VaStart { list });
                    }
                    VaOp::Copy => {
                        let src = self.expr_and_convert(arena, src.unwrap());
                        let list_ty = abi().va_list_type();
                        let (ty, copy) = if is_array_type(&list_ty) {
                            let ty = as_base_type(&list_ty);
                            let copy = self.tmp_var(ty.clone());
                            self.emit_op(Op::Load {
                                ty: ty.clone(),
                                src,
                                dst: copy,
                            });
                            (ty, copy)
                        } else {
                            (list_ty, src)
                        };
                        self.emit_op(Op::Store {
                            ty,
                            src: copy,
                            dst: list,
                        });
                    }
                    VaOp::End => {}
                }
                result = self.tmp_var(ty);
            }

            AstKind::VaArg { list, .. } => {
                let list = self.va_list(arena, *list);
                result = self.tmp_var(ty.clone());
                self.emit_op(Op::VaArg {
                    ty,
                    list,
                    dst: result,
                });
            }

            // Loading or storing a scalar is always atomic. It's done as a
            // volatile access so that it isn't optimised away.
            AstKind::AtomicLoad { pointer } => {
                let src = self.expr_and_convert(arena, *pointer);
                result = self.tmp_var(ty.clone());
                self.emit_op(Op::Load {
                    ty: qualified_type(&ty, VOLATILE),
                    src,
                    dst: result,
                });
            }

            AstKind::AtomicStore { pointer, value } => {
                let dst = self.expr_and_convert(arena, *pointer);
                let src = self.expr_and_convert(arena, *value);
                self.emit_op(Op::Store {
                    ty: qualified_type(&type_of(arena, *value), VOLATILE),
                    src,
                    dst,
                });
                result = self.tmp_var(ty);
            }

            AstKind::Capability {
                function,
                value,
                argument,
            } => {
                let value = self.expr_and_convert(arena, *value);
                let argument =
                    argument.map(|arg| self.expr_and_convert(arena, arg));
                result = self.capability_fn(&ty, *function, value, argument);
            }

            AstKind::SizeOf { size: value, .. }
            | AstKind::AlignOf {
                alignment: value, ..
            } => {
                result = self.integer(&ty, *value as u64);
            }

            AstKind::Deref { expr: lhs } => {
                return self.deref(arena, *lhs);
            }

            AstKind::AddrOf { expr: lhs } => {
                return self.addr_of(arena, &ty, *lhs);
            }

            AstKind::Subscript {
                left: lhs,
                right: rhs,
            } => {
                return self.subscript(arena, *lhs, *rhs);
            }

            AstKind::Member { expr: lhs, name } => {
                return self.member(arena, *lhs, name);
            }

            _ => {
                unreachable!()
            }
        }

        self.alloc(Tac::Operand(Operand::PlainOperand(result)))
    }

    fn function(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        name: &Token,
        sym: Option<SymId>,
        params: &[AstId],
        body: &Option<AstId>,
    ) {
        if sym.is_some_and(|sym| self.scopes().is_inline_definition(sym)) {
            return;
        }

        let Some(body) = body else {
            return;
        };

        let saved_label_map = std::mem::take(&mut self.label_map);
        let body_start = self.tac_code.len();
        let arena_start = self.arena.len();

        let TypeKind::Function {
            param_tys,
            return_ty,
            ..
        } = &node.ty.kind
        else {
            unreachable!()
        };
        let mut tac_params: Vec<TacId> = vec![];

        let is_global = sym.is_some_and(|sym| {
            self.scopes()[sym].storage_class != Some(StorageClass::Static)
        });
        self.debug_function(arena, name, &node.ty, node.scope, is_global);

        for (idx, &param) in params.iter().enumerate() {
            // One without a name still takes up its register or its place
            // on the stack.
            let AstKind::Parameter { name, .. } = &arena[param].kind else {
                tac_params.push(self.tmp_var(param_tys[idx].clone()));
                continue;
            };

            let symtab = self.scopes();
            let sym = resolve(symtab, arena, &param).unwrap();
            let ty = arena[param].ty.clone();
            self.debug_local(arena, sym, name, &ty, true);
            let param = self.variable_operand(sym, ty.clone());
            let param = self.alloc(Tac::Operand(param));

            let passed_ty = promoted_param_type(&ty);
            if has_prototype(&node.ty) || is_unqualified_match(&ty, &passed_ty)
            {
                tac_params.push(param);
                continue;
            }

            // The caller only knew to pass the promoted type.
            let passed = self.tmp_var(passed_ty.clone());
            tac_params.push(passed);
            let src = self.cast(&passed_ty, &ty, passed);
            self.emit_copy(&ty, src, param);
        }

        self.emit_body_start(arena, *body, node.scope);
        if let AstKind::Block { body: b } = &arena[*body].kind {
            for &stmt in b {
                self.stmt_or_decl(arena, stmt);
            }
        }
        if let Some(loc) = arena.stmt_loc(*body) {
            self.emit_line(loc.end - 1, node.scope);
        }

        let ret = if is_void_type(return_ty) || is_struct_type(return_ty) {
            self.alloc(Tac::Op(Op::Return(void_type(), None)))
        } else {
            let zero = self.integer(&int_type(true), 0);
            self.alloc(Tac::Op(Op::Return(int_type(true), Some(zero))))
        };
        self.emit(ret);

        let body_tac: Vec<TacId> = self.tac_code.drain(body_start..).collect();

        self.label_map = saved_label_map;

        let func = self.alloc(Tac::Object(Object::Function {
            name: arena.token_str(name).to_string(),
            global: is_global,
            return_ty: return_ty.clone(),
            alignment: self.stack_alignment(arena_start),
            params: tac_params,
            tac: body_tac,
        }));

        self.emit(func);
    }

    fn block(&mut self, arena: &AstArena, body: &[AstId]) {
        for &stmt in body {
            self.stmt_or_decl(arena, stmt);
        }
    }

    fn if_stmt(
        &mut self,
        arena: &AstArena,
        cond: AstId,
        then: AstId,
        otherwise: &Option<AstId>,
    ) {
        let else_label = if otherwise.is_some() {
            Some(self.label())
        } else {
            None
        };
        let end_label = self.label();
        self.jump_if(arena, cond, false, else_label.unwrap_or(end_label));
        self.stmt_or_decl(arena, then);
        if otherwise.is_some() {
            self.emit_op(Op::Jump(end_label));
            self.emit(else_label.unwrap());
            self.stmt_or_decl(arena, otherwise.unwrap());
        }
        self.emit(end_label);
    }

    fn switch_stmt(
        &mut self,
        arena: &AstArena,
        cond: AstId,
        body: AstId,
        case_ids: &[AstId],
    ) {
        let ty = arena[cond].ty.clone();
        let cond_val = self.expr_and_convert(arena, cond);
        let switch_val = self.tmp_var(ty.clone());
        self.emit_copy(&ty, cond_val, switch_val);

        let break_label = self.break_label(arena[body].scope);
        let mut cases = Vec::new();
        let mut default = break_label;
        for &c in case_ids {
            let label = self.case_label(arena[c].scope, c.0);
            if let AstKind::Case { expr, .. } = &arena[c].kind {
                let value = const_int_value(arena, *expr).unwrap();
                cases.push((value as u64, label));
            } else {
                default = label;
            }
        }

        self.emit_op(Op::Switch {
            ty,
            expr: switch_val,
            cases,
            default,
        });
        self.stmt_or_decl(arena, body);
        self.emit(break_label);
    }

    fn do_while_stmt(
        &mut self,
        arena: &AstArena,
        stmt: AstId,
        cond: AstId,
        body: AstId,
    ) {
        let start_label = self.label();
        self.emit(start_label);
        self.stmt_or_decl(arena, body);
        let continue_label = self.continue_label(arena[body].scope);
        self.emit(continue_label);
        let end = arena.stmt_loc(stmt).map(|loc| loc.end - 1);
        self.emit_cond_line(arena, cond, end, arena[stmt].scope);
        self.jump_if(arena, cond, true, start_label);
        let break_label = self.break_label(arena[body].scope);
        self.emit(break_label);
    }

    fn while_stmt(
        &mut self,
        arena: &AstArena,
        stmt: AstId,
        cond: AstId,
        body: AstId,
    ) {
        let continue_label = self.continue_label(arena[body].scope);
        self.emit(continue_label);
        self.emit_stmt_line(arena, stmt);
        let break_label = self.break_label(arena[body].scope);
        self.jump_if(arena, cond, false, break_label);
        self.stmt_or_decl(arena, body);
        self.emit_op(Op::Jump(continue_label));
        self.emit(break_label);
    }

    fn for_stmt(
        &mut self,
        arena: &AstArena,
        stmt: AstId,
        init: &Option<AstId>,
        cond: &Option<AstId>,
        post: &Option<AstId>,
        body: AstId,
    ) {
        if let Some(init_id) = init {
            self.stmt_or_decl(arena, *init_id);
        }
        let start_label = self.label();
        self.emit(start_label);
        let break_label = self.break_label(arena[body].scope);
        if let Some(cond_id) = cond {
            let start = start_of_stmt(arena, stmt);
            self.emit_cond_line(arena, *cond_id, start, arena[body].scope);
            self.jump_if(arena, *cond_id, false, break_label);
        }
        self.stmt_or_decl(arena, body);
        let continue_label = self.continue_label(arena[body].scope);
        self.emit(continue_label);
        if let Some(post_id) = post {
            self.stmt_or_decl(arena, *post_id);
        }
        self.emit_op(Op::Jump(start_label));
        self.emit(break_label);
    }

    fn return_stmt(
        &mut self,
        arena: &AstArena,
        ty: &TypeRef,
        lhs: Option<AstId>,
    ) {
        let ret_val = lhs.map(|expr| self.expr_and_convert(arena, expr));
        self.emit_op(Op::Return(ty.clone(), ret_val));
    }

    fn goto_stmt(&mut self, arena: &AstArena, lhs: &Token) {
        let label = self.named_label(arena.token_str(lhs));
        self.emit_op(Op::Jump(label));
    }

    fn labelled_stmt(&mut self, arena: &AstArena, name: &Token, stmt: AstId) {
        let label = self.named_label(arena.token_str(name));
        self.emit(label);
        self.stmt_or_decl(arena, stmt);
    }

    fn case_stmt(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        case_id: AstId,
        stmt: AstId,
    ) {
        let label = self.case_label(node.scope, case_id.0);
        self.emit(label);
        self.stmt_or_decl(arena, stmt);
    }

    fn default_stmt(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        case_id: AstId,
        stmt: AstId,
    ) {
        let label = self.case_label(node.scope, case_id.0);
        self.emit(label);
        self.stmt_or_decl(arena, stmt);
    }

    fn break_stmt(&mut self, node: &Ast) {
        let label = self.break_label(node.scope);
        self.emit_op(Op::Jump(label));
    }

    fn continue_stmt(&mut self, node: &Ast) {
        let label = self.continue_label(node.scope);
        self.emit_op(Op::Jump(label));
    }

    fn array_string_init<'a>(
        arena: &'a AstArena,
        init: AstId,
    ) -> Option<&'a [u8]> {
        if let AstKind::Initialiser {
            value: Some(expr), ..
        } = &arena[init].kind
            && let AstKind::ConstString(_, bytes) = &arena[*expr].kind
        {
            Some(bytes)
        } else {
            None
        }
    }

    fn init_elem_layout(
        ty: &TypeRef,
        idx: usize,
    ) -> (TypeRef, usize, Option<BitField>) {
        match &ty.kind {
            TypeKind::Struct(def) => {
                let member = &def.members()[idx];
                (member.ty.clone(), member.offset, member.bits)
            }
            _ => {
                let elem_ty = as_base_type(ty);
                let offset = idx * size_of(&elem_ty);
                (elem_ty, offset, None)
            }
        }
    }

    fn copy_string(
        &mut self,
        bytes: &[u8],
        dst: TacId,
        offset: usize,
        size: usize,
    ) {
        let mut pos = 0;

        while pos < size {
            let ty = match size - pos {
                8.. => long_type(false),
                4..8 => int_type(false),
                _ => unsigned_char_type(),
            };
            let width = size_of(&ty);

            let mut chunk = [0u8; 8];
            for (i, b) in bytes.iter().skip(pos).take(width).enumerate() {
                chunk[i] = *b;
            }

            let src = self.integer(&ty, u64::from_le_bytes(chunk));
            self.emit_op(Op::CopyToOffset {
                ty,
                src,
                dst,
                off: offset + pos,
            });

            pos += width;
        }
    }

    // Anything without an initialiser is zeroed.
    fn initialise(
        &mut self,
        arena: &AstArena,
        init: AstId,
        dst: TacId,
        offset: usize,
    ) {
        let ty = arena[init].ty.clone();
        let size = size_of(&ty);

        if let AstKind::CompoundInitialiser(ci) = &arena[init].kind {
            let mut pos = 0;
            let mut next = 0;
            let has_bit_fields = matches!(&ty.kind, TypeKind::Struct(def)
                if def.members().iter().any(|m| m.bits.is_some()));

            // The first bit-field to be stored keeps the bits around it.
            if has_bit_fields {
                self.copy_string(&[], dst, offset, size);
            }

            for &ElementInitialiser { index, value } in &ci.initialisers {
                let (elem_ty, elem_off, bits) =
                    Self::init_elem_layout(&ty, index);

                if index > next && !has_bit_fields {
                    let gap = elem_off - pos;
                    self.copy_string(&[], dst, offset + pos, gap);
                }
                next = index + 1;

                if let Some(bits) = bits {
                    let src = self.expr_and_convert(arena, value);
                    let object = self.alloc(Tac::Operand(Operand::SubObject {
                        base: dst,
                        off: offset,
                    }));
                    self.store_bits(object, bits, &elem_ty, src);
                } else {
                    self.initialise(arena, value, dst, offset + elem_off);
                    pos = elem_off + size_of(&elem_ty);
                }
            }

            // Padding is left as it is if every member had an initialiser.
            let is_whole = matches!(&ty.kind, TypeKind::Struct(def)
                if ci.initialisers.len() == def.members().len());
            if !is_whole && !has_bit_fields {
                self.copy_string(&[], dst, offset + pos, size - pos);
            }
        } else if let Some(bytes) = Self::array_string_init(arena, init) {
            self.copy_string(bytes, dst, offset, size);
        } else {
            let src = self.expr_and_convert(arena, init);
            self.emit_op(Op::CopyToOffset {
                ty,
                src,
                dst,
                off: offset,
            });
        }
    }

    fn variable(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        name: &Token,
        sym: Option<SymId>,
        init: &Option<AstId>,
    ) {
        if let Some(sym) = sym
            && !has_linkage(self.scopes(), sym)
        {
            self.debug_local(arena, sym, name, &node.ty, false);
        }

        if let Some(sym) = sym
            && let Some(init) = *init
            && !has_static_storage_duration(self.scopes(), sym)
        {
            let var = self.variable_operand(sym, node.ty.clone());
            let var = self.alloc(Tac::Operand(var));
            self.initialise_object(arena, &node.ty, init, var);
        }
    }

    fn initialise_object(
        &mut self,
        arena: &AstArena,
        ty: &TypeRef,
        init: AstId,
        dst: TacId,
    ) {
        if matches!(arena[init].kind, AstKind::CompoundInitialiser(_))
            || Self::array_string_init(arena, init).is_some()
        {
            self.initialise(arena, init, dst, 0);
        } else {
            let src = self.expr_and_convert(arena, init);
            self.emit_copy(ty, src, dst);
        }
    }

    fn compound_literal(&mut self, arena: &AstArena, id: AstId) -> TacId {
        let AstKind::CompoundLiteral {
            init, alignment, ..
        } = arena[id].kind
        else {
            unreachable!()
        };
        let ty = arena[id].ty.clone();

        if is_static_literal(arena, id) {
            self.literals.push(id);
            let name = Self::literal_name(id);
            return self.alloc(Tac::Operand(Operand::Sym(ty, name)));
        }

        let object = Operand::Pseudo {
            name: self.tmp_name(),
            alignment: alignment_of(&ty).max(alignment),
            ty: ty.clone(),
        };
        let object = self.alloc(Tac::Operand(object));
        self.initialise_object(arena, &ty, init, object);
        object
    }

    fn literal_name(id: AstId) -> String {
        format!(".LL{}", id.0)
    }

    // Whether a statement or declaration starts with code of its own. Loops
    // don't, as their conditions come after a label.
    fn has_code(&self, arena: &AstArena, id: AstId) -> bool {
        match &arena[id].kind {
            AstKind::If { .. }
            | AstKind::Switch { .. }
            | AstKind::Return { .. }
            | AstKind::GoTo { .. }
            | AstKind::Break { .. }
            | AstKind::Continue { .. }
            | AstKind::ExprStmt { .. } => true,
            AstKind::Variable {
                sym: Some(sym),
                init: Some(_),
                ..
            } => !has_static_storage_duration(self.scopes(), *sym),
            _ => false,
        }
    }

    // Where the first code of a statement or declaration is, if it has any.
    fn first_code(&self, arena: &AstArena, id: AstId) -> Option<usize> {
        let first = match &arena[id].kind {
            AstKind::Block { body } => {
                return body.iter().find_map(|id| self.first_code(arena, *id));
            }
            AstKind::Label { stmt, .. }
            | AstKind::Case { stmt, .. }
            | AstKind::Default { stmt } => {
                return self.first_code(arena, *stmt);
            }
            AstKind::DoWhile { body, .. } => self.first_code(arena, *body),
            AstKind::For {
                init: Some(init), ..
            } => self.first_code(arena, *init),
            AstKind::While { .. } | AstKind::For { .. } => None,
            _ if self.has_code(arena, id) => None,
            _ => return None,
        };
        first.or_else(|| start_of_stmt(arena, id))
    }

    fn stmt_or_decl(&mut self, arena: &AstArena, ast: AstId) {
        let node = &arena[ast];

        if self.has_code(arena, ast) {
            self.emit_stmt_line(arena, ast);
        }

        match &node.kind {
            AstKind::Function {
                name,
                sym,
                params,
                block,
                ..
            } => {
                if let Some(ident) = name {
                    self.function(arena, node, ident, *sym, params, block)
                }
            }
            AstKind::Block { body } => self.block(arena, body),
            AstKind::If {
                cond,
                then,
                otherwise,
            } => self.if_stmt(arena, *cond, *then, otherwise),
            AstKind::Switch { cond, body, cases } => {
                self.switch_stmt(arena, *cond, *body, cases)
            }
            AstKind::DoWhile { cond, body } => {
                self.do_while_stmt(arena, ast, *cond, *body)
            }
            AstKind::While { cond, body } => {
                self.while_stmt(arena, ast, *cond, *body)
            }
            AstKind::For {
                init,
                cond,
                post,
                body,
            } => self.for_stmt(arena, ast, init, cond, post, *body),
            AstKind::Return { expr, .. } => {
                self.return_stmt(arena, &node.ty, *expr)
            }
            AstKind::GoTo { label } => self.goto_stmt(arena, label),
            AstKind::Label { name, stmt } => {
                self.labelled_stmt(arena, name, *stmt)
            }
            AstKind::Case { stmt, .. } => {
                self.case_stmt(arena, node, ast, *stmt)
            }
            AstKind::Default { stmt, .. } => {
                self.default_stmt(arena, node, ast, *stmt)
            }
            AstKind::Break { .. } => self.break_stmt(node),
            AstKind::Continue { .. } => self.continue_stmt(node),
            AstKind::ExprStmt { expr } => {
                _ = self.expr_and_convert(arena, *expr);
            }
            AstKind::Variable {
                name,
                sym,
                type_spec: _,
                init,
            } => self.variable(arena, node, name, *sym, init),
            AstKind::Typedef { .. } => self.debug_typedef(arena, node),
            AstKind::EmptyStmt | AstKind::Struct { .. } => {}
            _ => {
                unreachable!();
            }
        }
    }

    fn emit(&mut self, ir: TacId) {
        self.tac_code.push(ir);
    }

    // The data for a variable with static storage, if this file defines it.
    fn static_variable(
        &mut self,
        arena: &AstArena,
        sym: SymId,
    ) -> Option<TacId> {
        let symtab = self.scopes();
        let node = &arena[sym_as_node(symtab, sym)?];
        let AstKind::Variable {
            init, name: token, ..
        } = &node.kind
        else {
            return None;
        };

        let name = symtab[sym].name.clone();
        let asked = symtab.alignment(sym);
        let global = symtab[sym].storage_class != Some(StorageClass::Static);
        let section = if symtab[sym].is_thread_local {
            Section::ThreadLocal
        } else {
            Section::Data
        };
        // Those in functions have already been done.
        let is_outside = !symtab.has_parent(symtab[sym].at_scope);

        let (ty, init) = if symtab[sym].definition == Some(Definition::Concrete)
        {
            let init = self.static_init(arena, &node.ty, init.unwrap());
            (node.ty.clone(), init)
        } else {
            let mut ty = declared_type(arena, symtab, sym).unwrap();
            // An array which is never given a length has one element.
            if let TypeKind::Array(0) = ty.kind {
                ty = array_type(&as_base_type(&ty), 1);
            }
            let zero = self.static_zeros(&ty);
            (ty, vec![zero])
        };
        let init = self.alloc(Tac::Object(Object::StaticInitList(init)));

        if is_outside
            && let Some(variable) =
                self.debug_variable(arena, sym, token, &ty, false)
            && let Some(debug) = &mut self.debug
        {
            debug.info.variables.push(variable);
        }

        Some(self.alloc(Tac::Object(Object::Data {
            alignment: alignment_of(&ty).max(asked),
            ty,
            name,
            global,
            section,
            init,
        })))
    }

    // One can refer to others, which are then done as well.
    fn emit_literals(&mut self, arena: &AstArena) -> Vec<TacId> {
        let mut code = vec![];
        let mut done = HashSet::new();

        while let Some(id) = self.literals.pop() {
            if !done.insert(id.0) {
                continue;
            }
            let AstKind::CompoundLiteral {
                init, alignment, ..
            } = arena[id].kind
            else {
                unreachable!()
            };
            let ty = arena[id].ty.clone();
            let init = self.static_init(arena, &ty, init);
            let init = self.alloc(Tac::Object(Object::StaticInitList(init)));
            code.push(self.alloc(Tac::Object(Object::Data {
                alignment: alignment_of(&ty).max(alignment),
                ty,
                name: Self::literal_name(id),
                global: false,
                section: Section::Data,
                init,
            })));
        }

        code
    }

    fn emit_str_consts(&mut self) -> Vec<TacId> {
        let mut str_consts: Vec<_> =
            std::mem::take(&mut self.str_consts).into_iter().collect();
        str_consts.sort_by_key(|(_, idx)| *idx);

        str_consts
            .into_iter()
            .map(|((encoding, bytes), idx)| {
                let ty = string_type(encoding, &bytes);
                let init = self.static_value(&ty, Operand::Str(bytes));
                let list =
                    self.alloc(Tac::Object(Object::StaticInitList(vec![init])));
                self.alloc(Tac::Object(Object::Data {
                    alignment: alignment_of(&ty),
                    ty,
                    name: format!(".LS{idx}"),
                    global: false,
                    section: Section::ReadOnly,
                    init: list,
                }))
            })
            .collect()
    }

    fn symbols(&mut self, arena: &AstArena, scope: ScopeId) -> Vec<TacId> {
        assert!(!self.scopes().has_parent(scope));
        let mut code = vec![];

        for def in self.scopes().defs() {
            if has_static_storage_duration(self.scopes(), def) {
                code.extend(self.static_variable(arena, def));
            }
        }

        code.extend(self.emit_literals(arena));
        code.extend(self.emit_str_consts());

        code
    }

    fn static_value(&mut self, ty: &TypeRef, value: Operand) -> TacId {
        let value = self.alloc(Tac::Operand(value));
        self.alloc(Tac::Object(Object::StaticInit(ty.clone(), value)))
    }

    fn static_integer(&mut self, ty: &TypeRef, value: u64) -> TacId {
        let value = self.integer(ty, value);
        self.alloc(Tac::Object(Object::StaticInit(ty.clone(), value)))
    }

    fn static_zeros(&mut self, ty: &TypeRef) -> TacId {
        self.static_integer(ty, 0)
    }

    fn static_padding(&mut self, size: usize) -> Option<TacId> {
        (size > 0).then(|| self.static_zeros(&array_type(&char_type(), size)))
    }

    fn static_bytes(&mut self, bytes: &[u8]) -> Vec<TacId> {
        let ty = unsigned_char_type();
        bytes
            .iter()
            .map(|byte| self.static_integer(&ty, *byte as u64))
            .collect()
    }

    fn static_integer_value(&self, init: TacId) -> u64 {
        if let Tac::Object(Object::StaticInit(_, value)) = &self.arena[init.0]
            && let Tac::Operand(Operand::Integer { value, .. }) =
                &self.arena[value.0]
        {
            *value
        } else {
            unreachable!()
        }
    }

    fn address_base(
        &mut self,
        arena: &AstArena,
        base: AddressBase,
    ) -> Option<TacId> {
        let id = match base {
            AddressBase::Name(id) | AddressBase::String(id) => id,
            AddressBase::None => return None,
        };
        let loc = self.expr(arena, id);

        match &self.arena[loc.0] {
            Tac::Operand(Operand::PlainOperand(sym)) => Some(*sym),
            _ => Some(loc),
        }
    }

    // The values which an object with static storage starts with, in order and
    // without any gaps.
    fn static_init(
        &mut self,
        arena: &AstArena,
        ty: &TypeRef,
        init: AstId,
    ) -> Vec<TacId> {
        let value = match &arena[init].kind {
            AstKind::CompoundInitialiser(ci) => {
                return self.static_compound_init(arena, ty, ci);
            }
            AstKind::Initialiser {
                value: Some(expr), ..
            } => return self.static_init(arena, ty, *expr),
            AstKind::Cast { .. }
            | AstKind::AddrOf { .. }
            | AstKind::Add { .. }
            | AstKind::Subtract { .. } => {
                let Some(address) = const_address(arena, self.scopes(), init)
                else {
                    let AstKind::Cast { expr, .. } = &arena[init].kind else {
                        unreachable!()
                    };
                    return self.static_init(arena, ty, *expr);
                };

                match self.address_base(arena, address.base) {
                    Some(base) => Operand::SubObject {
                        base,
                        off: address.offset as usize,
                    },
                    None => Operand::Integer {
                        ty: ty.clone(),
                        value: address.offset as u64,
                    },
                }
            }
            AstKind::ConstString(_, bytes) => Operand::Str(bytes.clone()),
            kind => {
                // Pointers don't have constants of their own.
                let kind =
                    convert_const(kind, ty).unwrap_or_else(|| kind.clone());
                let integer = |value: u64| Operand::Integer {
                    ty: ty.clone(),
                    value,
                };
                match kind {
                    AstKind::ConstChar(v) => integer(v as u64),
                    AstKind::ConstUnsignedChar(v) => integer(v as u64),
                    AstKind::ConstInt(v) => integer(v as u64),
                    AstKind::ConstUnsignedInt(v) => integer(v as u64),
                    AstKind::ConstLong(v) => integer(v as u64),
                    AstKind::ConstUnsignedLong(v) => integer(v),
                    AstKind::ConstFloat(v) => Operand::Float(v),
                    AstKind::ConstDouble(v) => Operand::Double(v),
                    AstKind::ConstLongDouble(v) => Operand::LongDouble(v),
                    _ => unreachable!(),
                }
            }
        };

        vec![self.static_value(ty, value)]
    }

    fn static_compound_init(
        &mut self,
        arena: &AstArena,
        ty: &TypeRef,
        init: &CompoundInitialiser,
    ) -> Vec<TacId> {
        let mut values = Vec::new();
        let mut pos = 0;
        // The bytes of the bit-fields since the last other member.
        let mut bytes: Vec<u8> = Vec::new();

        for elem in &init.initialisers {
            let (elem_ty, elem_off, bits) =
                Self::init_elem_layout(ty, elem.index);
            let elem_values = self.static_init(arena, &elem_ty, elem.value);

            if let Some(bits) = bits {
                let value = self.static_integer_value(elem_values[0]);
                set_bits(&mut bytes, pos * 8, bits, value);
            } else {
                pos += bytes.len();
                values.extend(self.static_bytes(&bytes));
                bytes.clear();

                values.extend(self.static_padding(elem_off - pos));
                values.extend(elem_values);
                pos = elem_off + size_of(&elem_ty);
            }
        }

        pos += bytes.len();
        values.extend(self.static_bytes(&bytes));
        values.extend(self.static_padding(size_of(ty) - pos));
        values
    }
}

fn start_of_stmt(arena: &AstArena, stmt: AstId) -> Option<usize> {
    match (arena.stmt_loc(stmt), arena.key_token(stmt)) {
        (Some(loc), _) => Some(loc.start),
        (None, token) => token.map(|token| token.loc.start),
    }
}

// The size of the next aligned part of the bytes which a bit-field is in.
fn bit_field_unit(pos: usize, last: usize, max: usize) -> usize {
    [8, 4, 2, 1]
        .into_iter()
        .find(|size| {
            *size <= max && pos.is_multiple_of(*size) && pos + size <= last
        })
        .unwrap()
}

// Sets a bit-field in some bytes, which start at a number of bits into the
// struct.
fn set_bits(bytes: &mut Vec<u8>, first: usize, bits: BitField, value: u64) {
    let len = (bits.end() - first).div_ceil(8);
    if bytes.len() < len {
        bytes.resize(len, 0);
    }

    for idx in 0..bits.width {
        let pos = bits.start + idx - first;
        bytes[pos / 8] |= ((value >> idx & 1) as u8) << (pos % 8);
    }
}
