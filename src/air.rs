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

use crate::abi::{STACK_ALIGNMENT, abi};
use crate::ast::*;
use crate::debug::{self, DebugBuilder, DebugInfo, Line, Storage};
use crate::expr::{
    AddressBase, const_address, const_int_value, convert_const,
    is_function_name, is_lvalue, is_static_literal,
};
use crate::long_double::LongDouble;
use crate::preprocessing::Preprocessor;
use crate::symtab::*;
use crate::tokenising::{CapabilityFn, Encoding, Token};
use crate::types::*;

mod atomics;
mod cfg;
mod complex;
pub mod inline;
pub mod optimise;
pub mod rotate;
pub mod ssa;
mod unused;
mod variable_arrays;

use variable_arrays::is_type_spec;
pub use variable_arrays::length_name;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AirId(pub usize);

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
    // This is for a length, and gives a mask for what an address has to be
    // aligned to if the bounds are going to be exact.
    AlignmentMask,
}

// These have the values of the __ATOMIC macros.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryOrder {
    Relaxed = 0,
    Acquire = 2,
    Release = 3,
    AcquireRelease = 4,
    SeqCst = 5,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtomicOp {
    Load,
    Store,
    // The rest give the old value, and always have the strictest order.
    Exchange,
    Add,
    // Only stores the value if the old one is what's expected.
    CompareExchange,
}

// The types are those of the operands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnaryOp {
    FpToInt,
    // Between the floating point types.
    FpToFp,
    IntToFp,
    SignExt,
    ZeroExt,
    Truncate,
    Complement,
    Negate,
    Not,
}

#[derive(Debug, Clone)]
pub enum Op {
    // Uses what a pointer points to, which is an integer or another pointer, in a
    // way that other threads can't see part of.
    Atomic {
        op: AtomicOp,
        ty: TypeRef,
        ptr: AirId,
        value: Option<AirId>,
        expected: Option<AirId>,
        order: MemoryOrder,
        dst: Option<AirId>,
    },
    // Keeps what's before it and what's after it in order.
    Fence(MemoryOrder),
    // Gets or sets where the part of the stack which this function is using ends.
    GetStack {
        dst: AirId,
    },
    SetStack {
        src: AirId,
    },
    Capability {
        op: CapabilityOp,
        src: AirId,
        argument: Option<AirId>,
        dst: AirId,
    },
    Call {
        ty: TypeRef,
        func: AirId,
        args: Vec<AirId>,
        // How many of the arguments aren't variadic, if any of them could be.
        nr_named: Option<usize>,
        dst: Option<AirId>,
    },
    Unary {
        op: UnaryOp,
        src: AirId,
        dst: AirId,
    },
    // The type is that of the left operand, which the result of a comparison
    // doesn't have.
    Binary {
        op: BinaryOp,
        ty: TypeRef,
        lhs: AirId,
        rhs: AirId,
        dst: AirId,
    },
    AddPtr {
        lhs: AirId,
        rhs: AirId,
        scale: usize,
        dst: AirId,
    },
    Copy {
        src: AirId,
        dst: AirId,
    },
    CopyToOffset {
        ty: TypeRef,
        src: AirId,
        dst: AirId,
        off: usize,
    },
    CopyFromOffset {
        ty: TypeRef,
        src: AirId,
        off: usize,
        dst: AirId,
    },
    Jump(AirId),
    // Jumps if an expression is true, or if it isn't.
    JumpIf {
        expr: AirId,
        when: bool,
        label: AirId,
    },
    // Jumps to the label of the case with the same value as the expression.
    Switch {
        ty: TypeRef,
        expr: AirId,
        cases: Vec<(u64, AirId)>,
        default: AirId,
    },
    Return(TypeRef, Option<AirId>),
    GetAddr {
        src: AirId,
        dst: AirId,
    },
    Load {
        ty: TypeRef,
        src: AirId,
        dst: AirId,
    },
    // Points a va_list at the first of the extra arguments.
    VaStart {
        list: AirId,
    },
    // Gets the next argument, and moves the va_list on to the one after it.
    VaArg {
        ty: TypeRef,
        list: AirId,
        dst: AirId,
    },
    Store {
        ty: TypeRef,
        src: AirId,
        dst: AirId,
    },
    // Gets the value for the block which was run before this one, each of which
    // is given by its label. A block which isn't here doesn't have a value.
    // These are only used in SSA form, and come straight after a label.
    Phi {
        srcs: Vec<(AirId, AirId)>,
        dst: AirId,
    },
}

// These work for both shared and mutable references to an instruction.
macro_rules! sources {
    ($op:expr) => {
        match $op {
            Self::Call { func, args, .. } => {
                std::iter::once(func).chain(args).collect()
            }
            Self::Unary { src, .. }
            | Self::Copy { src, .. }
            | Self::CopyToOffset { src, .. }
            | Self::CopyFromOffset { src, .. }
            | Self::Load { src, .. }
            | Self::SetStack { src } => vec![src],
            Self::Store { src, dst, .. } => vec![src, dst],
            Self::VaStart { list } | Self::VaArg { list, .. } => vec![list],
            Self::Binary { lhs, rhs, .. } | Self::AddPtr { lhs, rhs, .. } => {
                vec![lhs, rhs]
            }
            Self::JumpIf { expr, .. } | Self::Switch { expr, .. } => vec![expr],
            Self::Return(_, expr) => expr.into_iter().collect(),
            Self::Phi { srcs, .. } => {
                srcs.into_iter().map(|(_, src)| src).collect()
            }
            Self::Capability { src, argument, .. } => {
                [src].into_iter().chain(argument).collect()
            }
            Self::Atomic {
                ptr,
                value,
                expected,
                ..
            } => [ptr].into_iter().chain(value).chain(expected).collect(),
            Self::Jump(_)
            | Self::GetAddr { .. }
            | Self::GetStack { .. }
            | Self::Fence(_) => Vec::new(),
        }
    };
}

macro_rules! target {
    ($op:expr) => {
        match $op {
            Self::Call { dst, .. } | Self::Atomic { dst, .. } => {
                dst.into_iter().next()
            }
            Self::Unary { dst, .. }
            | Self::Copy { dst, .. }
            | Self::CopyToOffset { dst, .. }
            | Self::CopyFromOffset { dst, .. }
            | Self::GetAddr { dst, .. }
            | Self::GetStack { dst }
            | Self::Capability { dst, .. }
            | Self::Load { dst, .. }
            | Self::VaArg { dst, .. }
            | Self::Binary { dst, .. }
            | Self::AddPtr { dst, .. }
            | Self::Phi { dst, .. } => Some(dst),
            Self::Store { .. }
            | Self::SetStack { .. }
            | Self::Fence(_)
            | Self::VaStart { .. }
            | Self::Jump(_)
            | Self::JumpIf { .. }
            | Self::Switch { .. }
            | Self::Return(..) => None,
        }
    };
}

macro_rules! jump_labels {
    ($op:expr) => {
        match $op {
            Self::Jump(label) | Self::JumpIf { label, .. } => vec![label],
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
    // Whether other threads could have written to memory by the end of this, or be
    // able to see what was written before it.
    pub fn synchronises(&self) -> bool {
        matches!(self, Self::Atomic { .. } | Self::Fence(_))
    }

    pub fn is_comparison(&self) -> bool {
        match self {
            Self::Unary { op, .. } => *op == UnaryOp::Not,
            Self::Binary { op, .. } => op.is_comparison(),
            _ => false,
        }
    }

    // The values which are read. Not what GetAddr points at, as only its
    // address is used.
    pub fn sources(&self) -> Vec<AirId> {
        let sources: Vec<&AirId> = sources!(self);
        sources.into_iter().copied().collect()
    }

    pub fn sources_mut(&mut self) -> Vec<&mut AirId> {
        sources!(self)
    }

    // The object which is written to, unless that's through a pointer.
    pub fn target(&self) -> Option<AirId> {
        target!(self).copied()
    }

    pub fn target_mut(&mut self) -> Option<&mut AirId> {
        target!(self)
    }

    // Everything this uses in any way, including what GetAddr points at.
    pub fn operands(&self) -> Vec<AirId> {
        let mut operands = self.sources();
        operands.extend(self.target());
        if let Self::GetAddr { src, .. } = self {
            operands.push(*src);
        }
        operands
    }

    pub fn update_operands(&mut self, mut update: impl FnMut(&mut AirId)) {
        self.sources_mut().into_iter().for_each(&mut update);
        self.target_mut().into_iter().for_each(&mut update);
        if let Self::GetAddr { src, .. } = self {
            update(src);
        }
    }

    // Everywhere this could jump to.
    pub fn jump_labels(&self) -> Vec<AirId> {
        let labels: Vec<&AirId> = jump_labels!(self);
        labels.into_iter().copied().collect()
    }

    pub fn jump_labels_mut(&mut self) -> Vec<&mut AirId> {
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
    // An address in something with static storage.
    SubObject {
        base: AirId,
        off: usize,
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
pub struct Function {
    pub name: String,
    pub is_global: bool,
    pub inlining: Inlining,
    // Whether another file has to define it as well, so that this can only be
    // inlined.
    pub is_inline_definition: bool,
    pub return_ty: TypeRef,
    // The most which anything it keeps on the stack needs.
    pub alignment: usize,
    pub params: Vec<AirId>,
    pub body: Vec<AirId>,
}

#[derive(Debug, Clone)]
pub enum Object {
    StaticInit(TypeRef, AirId),
    StaticInitList(Vec<AirId>),
    Function(Function),
    Data {
        ty: TypeRef,
        name: String,
        global: bool,
        section: Section,
        alignment: usize,
        init: AirId,
    },
}

impl Air {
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
pub enum Air {
    Op(Op),
    Operand(Operand),
    Object(Object),
    Meta(Meta),
}

impl Air {
    pub fn is_phi(&self) -> bool {
        matches!(self, Air::Op(Op::Phi { .. }))
    }
}

#[derive(Debug, Default)]
pub struct AirArena {
    pub arena: Vec<Air>,
    pub top_level: Vec<AirId>,
    // The first number which isn't used by a label.
    pub next_label: usize,
    // Whether variables have to stay in memory, for a debugger to find.
    pub keep_variables: bool,
}

impl std::ops::Index<AirId> for AirArena {
    type Output = Air;

    fn index(&self, id: AirId) -> &Air {
        &self.arena[id.0]
    }
}

impl std::ops::IndexMut<AirId> for AirArena {
    fn index_mut(&mut self, id: AirId) -> &mut Air {
        &mut self.arena[id.0]
    }
}

impl AirArena {
    pub fn alloc(&mut self, air: Air) -> AirId {
        let id = AirId(self.arena.len());
        self.arena.push(air);
        id
    }

    pub fn new_op(&mut self, op: Op) -> AirId {
        self.alloc(Air::Op(op))
    }

    pub fn new_operand(&mut self, operand: Operand) -> AirId {
        self.alloc(Air::Operand(operand))
    }

    pub fn new_integer(&mut self, ty: TypeRef, value: u64) -> AirId {
        self.new_operand(Operand::Integer { ty, value })
    }

    // A variable which isn't in the program, with a name that says what it's for.
    pub fn new_var(&mut self, ty: &TypeRef, purpose: &str) -> AirId {
        let name = format!(".{purpose}.{}", self.arena.len());
        self.new_operand(Operand::pseudo(unqualified_type(ty), name))
    }

    pub fn operand_type(&self, id: AirId) -> TypeRef {
        self[id].operand_type()
    }

    // Whether a local variable has to stay in memory. The names of those which
    // aren't in the program start with a dot.
    pub fn is_kept(&self, name: &str) -> bool {
        self.keep_variables && !name.starts_with('.')
    }

    pub fn new_label(&mut self) -> AirId {
        self.next_label += 1;
        self.alloc(Air::Meta(Meta::Label(self.next_label - 1)))
    }

    pub fn label(&self, id: AirId) -> Option<usize> {
        match &self[id] {
            Air::Meta(Meta::Label(idx)) => Some(*idx),
            _ => None,
        }
    }

    pub fn op(&self, id: AirId) -> Option<&Op> {
        match &self[id] {
            Air::Op(op) => Some(op),
            _ => None,
        }
    }

    pub fn op_mut(&mut self, id: AirId) -> Option<&mut Op> {
        match &mut self[id] {
            Air::Op(op) => Some(op),
            _ => None,
        }
    }

    // Changes one label to another, for a jump or for where a phi gets its values
    // from.
    pub fn redirect(&mut self, id: AirId, from: Option<usize>, to: AirId) {
        let Some(mut op) = self.op(id).cloned() else {
            return;
        };
        let labels = match &mut op {
            Op::Phi { srcs, .. } => {
                srcs.iter_mut().map(|(label, _)| label).collect()
            }
            op => op.jump_labels_mut(),
        };
        for label in labels {
            if self.label(*label) == from {
                *label = to;
            }
        }
        self[id] = Air::Op(op);
    }

    pub fn ops(&self, body: &[AirId]) -> impl Iterator<Item = &Op> {
        body.iter().filter_map(|id| self.op(*id))
    }

    pub fn function(&self, id: AirId) -> Option<&Function> {
        match &self[id] {
            Air::Object(Object::Function(function)) => Some(function),
            _ => None,
        }
    }

    pub fn function_mut(&mut self, id: AirId) -> Option<&mut Function> {
        match &mut self[id] {
            Air::Object(Object::Function(function)) => Some(function),
            _ => None,
        }
    }

    // Changes the body of each function, given its parameters.
    pub fn update_functions(
        &mut self,
        mut update: impl FnMut(&mut Self, &[AirId], &mut Vec<AirId>),
    ) {
        for id in self.top_level.clone() {
            let Some(function) = self.function_mut(id) else {
                continue;
            };
            let params = function.params.clone();
            let mut body = std::mem::take(&mut function.body);

            update(self, &params, &mut body);

            if let Some(function) = self.function_mut(id) {
                function.body = body;
            }
        }
    }
}

#[derive(Debug)]
pub struct AirStage {
    pub air: AirArena,
    pub debug: Option<DebugInfo>,
}

#[derive(Debug, Clone, Copy)]
enum Base {
    Object(AirId),
    // At an offset into an object.
    Part(AirId, usize),
    // What a pointer points at.
    Pointer(AirId),
}

// Where the value of an expression is, which can be a bit-field of a struct.
#[derive(Debug, Clone, Copy)]
struct Place {
    base: Base,
    bits: Option<BitField>,
}

impl From<Base> for Place {
    fn from(base: Base) -> Self {
        Self { base, bits: None }
    }
}

struct AirGenerator<'a> {
    ast: &'a AstArena<'a>,
    symtab: &'a SymTab,
    air: AirArena,
    tmp_idx: usize,
    label_map: HashMap<String, usize>,
    // The lengths which were worked out where a typedef was declared.
    typedef_lengths: HashSet<AstId>,
    // The name of a function is separate from a string which is the same.
    str_consts: HashMap<(Encoding, Vec<u8>, bool), usize>,
    // The compound literals with static storage which have been used.
    literals: Vec<AstId>,
    debug: Option<DebugBuilder<'a>>,
    // What's been made from an integer which can't hold a pointer.
    untagged: HashSet<AirId>,
    // What the complex numbers which have been worked out were made from.
    complex_parts: HashMap<AirId, [AirId; 2]>,
    keep_inline_definitions: bool,
}

// Also collects what a debugger needs if it's given the preprocessor, which
// knows where the code came from. The functions which can only be inlined are
// left out unless they're asked for.
pub fn generate(
    stage: &AstStage<'_>,
    preprocessor: Option<&Preprocessor>,
    keep_inline_definitions: bool,
) -> AirStage {
    let mut generator = AirGenerator {
        ast: &stage.arena,
        symtab: &stage.symtab,
        air: AirArena {
            keep_variables: preprocessor.is_some(),
            ..AirArena::default()
        },
        tmp_idx: 0,
        label_map: HashMap::new(),
        typedef_lengths: HashSet::new(),
        str_consts: HashMap::new(),
        literals: Vec::new(),
        debug: preprocessor.map(DebugBuilder::new),
        untagged: HashSet::new(),
        complex_parts: HashMap::new(),
        keep_inline_definitions,
    };
    for &id in &stage.root {
        generator.stmt_or_decl(id);
    }
    generator.symbols();

    let debug = generator.debug.map(|builder| {
        let symtab = &stage.symtab;
        let mut info = builder.info;
        info.scope_parents = symtab.scope_parents();
        info.enums = symtab
            .enums
            .iter()
            .filter(|(scope, _)| !symtab.has_parent(*scope))
            .map(|(_, ty)| ty.clone())
            .collect();
        info
    });
    AirStage {
        air: generator.air,
        debug,
    }
}

impl<'a> AirGenerator<'a> {
    // Records that what follows is from this offset into the source.
    fn emit_line(&mut self, offset: usize, scope: ScopeId) {
        if let Some(place) = self.debug.as_mut().and_then(|d| d.place(offset)) {
            let line = self.alloc(Air::Meta(Meta::Line(Line {
                place,
                scope,
                is_body_start: false,
            })));
            self.emit(line);
        }
    }

    fn emit_stmt_line(&mut self, stmt: AstId) {
        if let Some(offset) = self.start_of_stmt(stmt) {
            self.emit_line(offset, self.ast[stmt].scope);
        }
    }

    // The condition of a loop is run again after the body, so has a line of its
    // own. Without a name to go by, it's taken to be where the loop is.
    fn emit_cond_line(
        &mut self,
        cond: AstId,
        offset: Option<usize>,
        scope: ScopeId,
    ) {
        let offset = self.ast.key_token(cond).map(|t| t.loc.start).or(offset);
        if let Some(offset) = offset {
            self.emit_line(offset, scope);
        }
    }

    // The debugger stops here for a breakpoint on the function.
    fn emit_body_start(&mut self, body: AstId, scope: ScopeId) {
        let AstKind::Block { body: stmts } = &self.ast[body].kind else {
            unreachable!()
        };
        let offset = stmts
            .iter()
            .find_map(|stmt| self.first_code(*stmt))
            .or_else(|| Some(self.ast.stmt_loc(body)?.end - 1));
        let start = self.air.top_level.len();
        if let Some(offset) = offset {
            self.emit_line(offset, scope);
        }
        for id in &self.air.top_level[start..] {
            if let Air::Meta(Meta::Line(line)) = &mut self.air.arena[id.0] {
                line.is_body_start = true;
            }
        }
    }

    fn debug_variable(
        &mut self,
        sym: SymId,
        name: &Token,
        ty: &TypeRef,
        is_param: bool,
    ) {
        let symtab = self.symtab;
        let symbol = &symtab[sym];
        let is_static = has_static_storage_duration(symtab, sym);
        let Some(debug) = &mut self.debug else {
            return;
        };

        let variable = debug::Variable {
            name: self.ast.token_str(name).to_string(),
            symbol: symbol.name.clone(),
            ty: ty.clone(),
            alignment: alignment_of(ty).max(symtab.alignment(sym)),
            scope: symbol.at_scope,
            place: debug.place(name.loc.start),
            storage: if !is_static {
                Storage::Stack(None)
            } else if symbol.is_thread_local {
                Storage::ThreadLocal
            } else {
                Storage::Static
            },
            is_param,
            is_global: has_linkage(symtab, sym)
                && symbol.storage_class != Some(StorageClass::Static),
        };

        // Those in functions belong to the one which is being generated.
        match debug.info.functions.last_mut() {
            Some(function) if symtab.has_parent(symbol.at_scope) => {
                function.variables.push(variable);
            }
            _ => debug.info.variables.push(variable),
        }
    }

    fn debug_function(&mut self, name: &Token, node: &Ast, is_global: bool) {
        if let Some(debug) = &mut self.debug {
            let place = debug.place(name.loc.start);
            debug.info.functions.push(debug::Function {
                name: self.ast.token_str(name).to_string(),
                ty: node.ty.clone(),
                scope: node.scope,
                place,
                is_global,
                variables: Vec::new(),
                lengths: Vec::new(),
            });
        }
    }

    // Records where the length of an array is going to be.
    fn debug_length(&mut self, dimension: AstId) {
        if let Some(debug) = &mut self.debug
            && let Some(function) = debug.info.functions.last_mut()
        {
            function.lengths.push((length_name(dimension), None));
        }
    }

    fn debug_typedef(&mut self, name: &Token, node: &Ast) {
        if let Some(debug) = &mut self.debug {
            let place = debug.place(name.loc.start);
            debug.info.typedefs.push(debug::Typedef {
                name: self.ast.token_str(name).to_string(),
                ty: node.ty.clone(),
                place,
            });
        }
    }

    fn alloc(&mut self, air: Air) -> AirId {
        self.air.alloc(air)
    }

    fn emit_op(&mut self, op: Op) {
        let id = self.air.new_op(op);
        self.emit(id);
    }

    fn emit_copy(&mut self, src: AirId, dst: AirId) {
        self.emit_op(Op::Copy { src, dst });
    }

    fn emit_unary(&mut self, op: UnaryOp, src: AirId, dst: AirId) {
        self.emit_op(Op::Unary { op, src, dst });
    }

    // Does something which has a result of this type.
    fn unary(&mut self, op: UnaryOp, ty: &TypeRef, src: AirId) -> AirId {
        let dst = self.tmp_var(ty.clone());
        self.emit_unary(op, src, dst);
        dst
    }

    // Does something with a left operand of this type.
    fn binary(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: AirId,
        rhs: AirId,
    ) -> AirId {
        if [lhs, rhs]
            .iter()
            .any(|id| is_complex_type(&self.operand_type(*id)))
        {
            return self.complex_op(op, lhs, rhs);
        }

        if op.is_comparison() {
            let dst = self.tmp_var(int_type(true));
            self.emit_binary(op, ty, lhs, rhs, dst);
            return dst;
        }

        let dst = self.tmp_var(ty.clone());
        if is_pointer_type(ty) {
            self.pointer_op(op, ty, lhs, rhs, dst);
        } else if is_intcap_type(ty) {
            self.intcap_op(op, ty, lhs, rhs, dst);
        } else {
            self.emit_binary(op, ty, lhs, rhs, dst);
        }
        dst
    }

    fn emit_binary(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: AirId,
        rhs: AirId,
        dst: AirId,
    ) {
        let ty = ty.clone();
        self.emit_op(Op::Binary {
            op,
            ty,
            lhs,
            rhs,
            dst,
        });
    }

    fn jump_when(&mut self, expr: AirId, when: bool, label: AirId) {
        self.emit_op(Op::JumpIf { expr, when, label });
    }

    fn start_of_stmt(&self, stmt: AstId) -> Option<usize> {
        let loc = self.ast.stmt_loc(stmt);
        let loc = loc.or_else(|| Some(self.ast.key_token(stmt)?.loc));
        loc.map(|loc| loc.start)
    }

    fn type_of(&self, id: AstId) -> TypeRef {
        self.ast[id].ty.clone()
    }

    fn operand(&mut self, operand: Operand) -> AirId {
        self.air.new_operand(operand)
    }

    fn operand_type(&self, id: AirId) -> TypeRef {
        self.air.operand_type(id)
    }

    fn add_ptr(&mut self, lhs: AirId, rhs: AirId, scale: usize, dst: AirId) {
        self.emit_op(Op::AddPtr {
            lhs,
            rhs,
            scale,
            dst,
        });
    }

    // A constant of a floating point type.
    fn const_fp(&mut self, ty: &TypeRef, value: f64) -> AirId {
        self.operand(if is_float_type(ty) {
            Operand::Float(value as f32)
        } else if is_long_double_type(ty) {
            Operand::LongDouble(LongDouble::from_f64(value))
        } else {
            Operand::Double(value)
        })
    }

    fn const_string(
        &mut self,
        encoding: Encoding,
        bytes: &[u8],
        is_function_name: bool,
    ) -> AirId {
        let key = (encoding, bytes.to_vec(), is_function_name);
        let next = self.air.next_label;
        let idx = *self.str_consts.entry(key).or_insert(next);
        self.air.next_label = next.max(idx + 1);

        let name = format!(".LS{idx}");
        self.operand(Operand::Sym(string_type(encoding, bytes), name))
    }

    fn named_label(&mut self, name: &str) -> AirId {
        let next = self.air.next_label;
        let idx = *self.label_map.entry(name.to_string()).or_insert(next);
        self.air.next_label = next.max(idx + 1);
        self.alloc(Air::Meta(Meta::Label(idx)))
    }

    fn continue_label(&mut self, scope: ScopeId) -> AirId {
        let scope = self.symtab.upto(scope, &[ScopeKind::Loop]).unwrap();
        self.named_label(&format!(".continue.{}", scope.0))
    }

    fn break_label(&mut self, scope: ScopeId) -> AirId {
        let kinds = [ScopeKind::Loop, ScopeKind::Switch];
        let scope = self.symtab.upto(scope, &kinds).unwrap();
        self.named_label(&format!(".break.{}", scope.0))
    }

    fn case_label(&mut self, case: AstId) -> AirId {
        let scope = self.ast[case].scope;
        let scope = self.symtab.upto(scope, &[ScopeKind::Switch]).unwrap();
        self.named_label(&format!(".case.{}.{}", case.0, scope.0))
    }

    // The most which is needed by the variables used since this point, and the
    // arguments passed.
    fn stack_alignment(&self, start: usize) -> usize {
        let of_operand = |id: &AirId| match &self.air[*id] {
            Air::Operand(Operand::Sym(ty, _) | Operand::ThreadLocal(ty, _)) => {
                alignment_of(ty)
            }
            _ => 1,
        };

        self.air.arena[start..]
            .iter()
            .map(|node| match node {
                Air::Operand(Operand::Pseudo { alignment, .. }) => *alignment,
                Air::Op(Op::Call { args, .. }) => {
                    args.iter().map(of_operand).max().unwrap_or(1)
                }
                _ => 1,
            })
            .max()
            .unwrap_or(1)
    }

    fn tmp_var(&mut self, ty: TypeRef) -> AirId {
        self.tmp_object(unqualified_type(&ty))
    }

    fn tmp_object(&mut self, ty: TypeRef) -> AirId {
        let name = self.tmp_name();
        self.operand(Operand::pseudo(ty, name))
    }

    fn tmp_name(&mut self) -> String {
        let name = format!(".tmp.{}", self.tmp_idx);
        self.tmp_idx += 1;
        name
    }

    fn variable_operand(&self, sym: SymId, ty: TypeRef) -> Operand {
        let symtab = self.symtab;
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

    // Stores a value, and returns where the value can be used from.
    fn store_to(&mut self, place: Place, ty: &TypeRef, src: AirId) -> Place {
        if let Some(bits) = place.bits {
            let stored = self.store_bits(place.base, bits, ty, src);
            return Base::Object(stored).into();
        }
        if is_atomic(ty) {
            let ptr = self.address(place.base, ty);
            self.atomic_store(ptr, ty, src, MemoryOrder::SeqCst);
            return Base::Object(src).into();
        }

        let ty = ty.clone();
        let is_volatile = is_volatile(&ty);
        self.emit_op(match place.base {
            Base::Object(dst) => Op::Copy { src, dst },
            Base::Part(dst, off) => Op::CopyToOffset { ty, src, dst, off },
            Base::Pointer(dst) => Op::Store { ty, src, dst },
        });

        // Using the result mustn't read the object again.
        match place.base {
            Base::Object(_) if !is_volatile => place,
            _ => Base::Object(src).into(),
        }
    }

    fn integer(&mut self, ty: &TypeRef, value: u64) -> AirId {
        self.air.new_integer(ty.clone(), value)
    }

    // Moves the bits of a value to the left, or to the right if it's negative.
    fn move_bits(&mut self, ty: &TypeRef, val: AirId, count: isize) -> AirId {
        let op = if count < 0 {
            BinaryOp::RightShift
        } else {
            BinaryOp::LeftShift
        };
        self.shift_by(op, ty, val, count.unsigned_abs())
    }

    fn shift_by(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        val: AirId,
        count: usize,
    ) -> AirId {
        if count == 0 {
            return val;
        }
        let count = self.integer(&int_type(true), count as u64);
        self.binary(op, ty, val, count)
    }

    fn mask(&mut self, ty: &TypeRef, val: AirId, mask: u64) -> AirId {
        let mask = self.integer(ty, mask);
        self.binary(BinaryOp::And, ty, val, mask)
    }

    // Gets some of the bits of an unsigned value, as the value of a bit-field.
    fn extract_bits(
        &mut self,
        val: AirId,
        val_ty: &TypeRef,
        bits: BitField,
        ty: &TypeRef,
    ) -> AirId {
        let nr_bits = size_of(val_ty) * 8;
        let high = self.move_bits(val_ty, val, (nr_bits - bits.end()) as isize);

        // This copies the sign into the bits above it, if there is one.
        let shift_ty = if is_signed(ty) && nr_bits == 64 {
            long_type(true)
        } else if is_signed(ty) {
            int_type(true)
        } else {
            val_ty.clone()
        };
        let high = self.cast(val_ty, &shift_ty, high);
        let low = self.shift_by(
            BinaryOp::RightShift,
            &shift_ty,
            high,
            nr_bits - bits.width,
        );

        self.cast(&shift_ty, &unqualified_type(ty), low)
    }

    fn load_bits(
        &mut self,
        object: Base,
        bits: BitField,
        ty: &TypeRef,
    ) -> AirId {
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

        let unit = self.base_at(object, off);
        let load_ty = qualified_type(&unit_ty, qualifiers_of(ty));
        let val = self.convert(unit.into(), &load_ty);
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
        object: Base,
        bits: BitField,
        ty: &TypeRef,
    ) -> AirId {
        let val_ty = unsigned_type(size_of(ty).max(4));
        let last = bits.end().div_ceil(8);
        let mut pos = bits.start / 8;
        let mut val = self.integer(&val_ty, 0);

        while pos < last {
            let size = bit_field_unit(pos, last, size_of(&val_ty));
            let unit_ty = unsigned_type(size);
            let load_ty = qualified_type(&unit_ty, qualifiers_of(ty));

            let unit = self.base_at(object, pos);
            let part = self.convert(unit.into(), &load_ty);
            let part = self.cast(&unit_ty, &val_ty, part);
            let left = (pos * 8) as isize - bits.start as isize;
            let part = self.move_bits(&val_ty, part, left);

            val = self.binary(BinaryOp::Or, &val_ty, val, part);
            pos += size;
        }

        self.extract_bits(val, &val_ty, BitField { start: 0, ..bits }, ty)
    }

    // Only the bytes which the bit-field is in are written to, as the others
    // can belong to members which something else is using.
    fn store_bits(
        &mut self,
        object: Base,
        bits: BitField,
        ty: &TypeRef,
        src: AirId,
    ) -> AirId {
        let val_ty = unsigned_type(size_of(ty).max(4));
        let val = self.cast(&unqualified_type(ty), &val_ty, src);
        let last = bits.end().div_ceil(8);
        let mut pos = bits.start / 8;

        while pos < last {
            let size = bit_field_unit(pos, last, size_of(&val_ty));
            let unit_ty = unsigned_type(size);
            let store_ty = qualified_type(&unit_ty, qualifiers_of(ty));
            let unit = self.base_at(object, pos);

            // The part of the bit-field which is in this unit.
            let unit_start = pos * 8;
            let start = bits.start.max(unit_start) - unit_start;
            let end = bits.end().min(unit_start + size * 8) - unit_start;

            let left = bits.start as isize - unit_start as isize;
            let mut part = self.move_bits(&val_ty, val, left);

            if end - start < size * 8 {
                let mask = ((1u64 << (end - start)) - 1) << start;
                let old = self.convert(unit.into(), &store_ty);
                let old = self.cast(&unit_ty, &val_ty, old);
                let old = self.mask(&val_ty, old, !mask);
                let new = self.mask(&val_ty, part, mask);
                part = self.binary(BinaryOp::Or, &val_ty, old, new);
            }

            let part = self.cast(&val_ty, &unit_ty, part);
            self.store_to(unit.into(), &store_ty, part);
            pos += size;
        }

        let bits = BitField { start: 0, ..bits };
        self.extract_bits(val, &val_ty, bits, ty)
    }

    fn add_offset(&mut self, ptr: AirId, off: usize) -> AirId {
        if off == 0 {
            return ptr;
        }

        let addr = self.tmp_var(pointer_type(&char_type()));
        let index = self.integer(&long_type(true), off as u64);
        self.add_ptr(ptr, index, 1, addr);
        addr
    }

    // Adds or subtracts one.
    fn step(&mut self, op: BinaryOp, ty: &TypeRef, val: AirId) -> AirId {
        if is_bool_type(ty) {
            let int_ty = int_type(true);
            let val = self.cast(ty, &int_ty, val);
            let val = self.step(op, &int_ty, val);
            return self.cast(&int_ty, ty, val);
        }

        if is_pointer_type(ty) || is_intcap_type(ty) {
            let step: i64 = if op == BinaryOp::Add { 1 } else { -1 };
            let rhs = self.integer(&long_type(true), step as u64);
            let (rhs, scale) = if is_pointer_type(ty) {
                self.scaled(rhs, ty)
            } else {
                (rhs, 1)
            };
            let dst = self.tmp_var(ty.clone());
            self.add_ptr(val, rhs, scale, dst);
            return dst;
        }

        let one = if is_fp_type(ty) {
            self.const_fp(ty, 1.0)
        } else {
            self.integer(ty, 1)
        };
        self.binary(op, ty, val, one)
    }

    fn pre_step(&mut self, op: BinaryOp, ty: &TypeRef, lhs: AstId) -> AirId {
        let loc = self.expr(lhs);
        let loc_ty = self.type_of(lhs);
        if is_atomic(&loc_ty) {
            let ptr = self.address(loc.base, &loc_ty);
            return self.atomic_step(op, ty, ptr).1;
        }
        let val = self.convert(loc, &loc_ty);

        let new_val = self.step(op, ty, val);
        let stored = self.store_to(loc, &loc_ty, new_val);

        // The new value might not have fitted in a bit-field.
        if loc.bits.is_some() {
            return self.convert(stored, &unqualified_type(&loc_ty));
        }

        new_val
    }

    fn post_step(&mut self, op: BinaryOp, ty: &TypeRef, lhs: AstId) -> AirId {
        let loc = self.expr(lhs);
        let loc_ty = self.type_of(lhs);
        if is_atomic(&loc_ty) {
            let ptr = self.address(loc.base, &loc_ty);
            return self.atomic_step(op, ty, ptr).0;
        }
        let val = self.convert(loc, &loc_ty);

        let old_val = self.tmp_var(ty.clone());
        self.emit_copy(val, old_val);

        let new_val = self.step(op, ty, val);
        self.store_to(loc, &loc_ty, new_val);

        old_val
    }

    // Jumps to a label if a condition is true, or if it's false. Otherwise
    // carries on with what comes next.
    fn jump_if(&mut self, cond: AstId, when: bool, label: AirId) {
        match &self.ast[cond].kind {
            AstKind::Not { expr } => self.jump_if(*expr, !when, label),
            AstKind::LogicAnd { left, right } => {
                self.jump_if_either(*left, *right, false, when, label)
            }
            AstKind::LogicOr { left, right } => {
                self.jump_if_either(*left, *right, true, when, label)
            }
            _ => {
                let expr = self.condition(cond);
                self.jump_when(expr, when, label);
            }
        }
    }

    // Something which is zero if an expression is false.
    fn condition(&mut self, cond: AstId) -> AirId {
        let val = self.expr_and_convert(cond);
        let ty = self.type_of(cond);
        if is_complex_type(&ty) {
            self.cast_to_bool(&ty, val)
        } else {
            val
        }
    }

    // As above for two conditions, where one being the deciding value settles
    // it. The second is only evaluated if the first didn't.
    fn jump_if_either(
        &mut self,
        lhs: AstId,
        rhs: AstId,
        deciding: bool,
        when: bool,
        label: AirId,
    ) {
        if deciding == when {
            self.jump_if(lhs, when, label);
            self.jump_if(rhs, when, label);
        } else {
            let end_label = self.air.new_label();
            self.jump_if(lhs, deciding, end_label);
            self.jump_if(rhs, when, label);
            self.emit(end_label);
        }
    }

    fn logical(
        &mut self,
        ty: &TypeRef,
        lhs: AstId,
        rhs: AstId,
        deciding: bool,
    ) -> AirId {
        let decided_label = self.air.new_label();
        let end_label = self.air.new_label();
        let result = self.tmp_var(ty.clone());
        self.jump_if(lhs, deciding, decided_label);
        self.jump_if(rhs, deciding, decided_label);
        self.copy_bool(ty, !deciding, result);
        self.emit_op(Op::Jump(end_label));
        self.emit(decided_label);
        self.copy_bool(ty, deciding, result);
        self.emit(end_label);
        result
    }

    fn copy_bool(&mut self, ty: &TypeRef, value: bool, dst: AirId) {
        let src = self.integer(ty, value as u64);
        self.emit_copy(src, dst);
    }

    fn assign(&mut self, lhs: AstId, rhs: AstId) -> Place {
        let loc = self.expr(lhs);
        let rhs_val = self.expr_and_convert(rhs);

        self.store_to(loc, &self.type_of(lhs), rhs_val)
    }

    fn compound_assign(&mut self, rhs: AstId) -> Place {
        let inner = match &self.ast[rhs].kind {
            AstKind::Cast { expr, .. } => *expr,
            _ => rhs,
        };
        let AstKind::Binary { op, left, right } = self.ast[inner].kind else {
            unreachable!()
        };
        let object = match &self.ast[left].kind {
            AstKind::Cast { expr, .. } => *expr,
            _ => left,
        };

        let loc = self.expr(object);
        let loc_ty = self.type_of(object);
        if is_atomic(&loc_ty) {
            let ptr = self.address(loc.base, &loc_ty);
            let ty = unqualified_type(&loc_ty);
            let lhs_ty = self.type_of(left);
            let rhs_ty = self.type_of(right);
            let op_ty = self.type_of(inner);
            let rhs_val = self.expr_and_convert(right);
            let tys = [&lhs_ty, &rhs_ty, &op_ty];
            let new = self.atomic_assign(op, ptr, &ty, tys, rhs_val);
            return Base::Object(new).into();
        }
        let val = self.convert(loc, &loc_ty);
        let val = self.cast(&loc_ty, &self.type_of(left), val);
        let rhs_val = self.expr_and_convert(right);

        let result = self.binary(op, &self.ast[inner].ty, val, rhs_val);
        let result = self.cast(&self.ast[inner].ty, &self.ast[rhs].ty, result);
        self.store_to(loc, &loc_ty, result)
    }

    fn ternary(
        &mut self,
        ty: &TypeRef,
        lhs: AstId,
        middle: AstId,
        rhs: AstId,
    ) -> AirId {
        let else_label = self.air.new_label();
        self.jump_if(lhs, false, else_label);
        let then_val = self.expr_and_convert(middle);
        let result = self.tmp_var(ty.clone());
        if !is_void_type(ty) {
            self.emit_copy(then_val, result);
        }
        let end_label = self.air.new_label();
        self.emit_op(Op::Jump(end_label));
        self.emit(else_label);
        let else_val = self.expr_and_convert(rhs);
        if !is_void_type(ty) {
            self.emit_copy(else_val, result);
        }
        self.emit(end_label);
        result
    }

    fn capability_op(
        &mut self,
        ty: &TypeRef,
        op: CapabilityOp,
        src: AirId,
        argument: Option<AirId>,
    ) -> AirId {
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
        value: AirId,
        argument: Option<AirId>,
    ) -> AirId {
        let value_ty = self.operand_type(value);
        let long_ty = &long_type(false);

        let (op, argument) = match function {
            CapabilityFn::GetAddress => {
                return self.cast(&value_ty, ty, value);
            }
            CapabilityFn::GetOffset => {
                let address = self.cast(&value_ty, ty, value);
                let op = CapabilityOp::GetBase;
                let base = self.capability_op(ty, op, value, None);
                return self.binary(BinaryOp::Subtract, ty, address, base);
            }
            CapabilityFn::IsSealed => {
                let op = CapabilityOp::GetType;
                let sealed_ty = self.capability_op(long_ty, op, value, None);
                return self.cast(long_ty, ty, sealed_ty);
            }
            CapabilityFn::SetOffset => {
                let op = CapabilityOp::GetBase;
                let base = self.capability_op(long_ty, op, value, None);
                let offset = argument.unwrap();
                let address = self.binary(BinaryOp::Add, long_ty, base, offset);
                (CapabilityOp::SetAddress, Some(address))
            }
            CapabilityFn::KeepPermissions => {
                let kept = argument.unwrap();
                let cleared = self.unary(UnaryOp::Complement, long_ty, kept);
                (CapabilityOp::ClearPermissions, Some(cleared))
            }
            CapabilityFn::ClearTag => {
                let op = CapabilityOp::GetMetadata;
                let metadata = self.capability_op(long_ty, op, value, None);
                (CapabilityOp::SetMetadata, Some(metadata))
            }
            CapabilityFn::GetTag => (CapabilityOp::GetTag, None),
            CapabilityFn::GetBase => (CapabilityOp::GetBase, None),
            CapabilityFn::GetLength => (CapabilityOp::GetLength, None),
            CapabilityFn::GetPermissions => {
                (CapabilityOp::GetPermissions, None)
            }
            CapabilityFn::GetType => (CapabilityOp::GetType, None),
            CapabilityFn::SetAddress => (CapabilityOp::SetAddress, argument),
            CapabilityFn::SetBounds => (CapabilityOp::SetBounds, argument),
            CapabilityFn::SetExactBounds => {
                (CapabilityOp::SetExactBounds, argument)
            }
            CapabilityFn::IsSame => (CapabilityOp::IsSame, argument),
        };
        self.capability_op(ty, op, value, argument)
    }

    // The address which something that can hold a pointer has.
    fn address_part(&mut self, ty: &TypeRef, val: AirId) -> AirId {
        if is_intcap_type(&self.operand_type(val)) {
            self.unary(UnaryOp::Truncate, ty, val)
        } else {
            val
        }
    }

    // Does something with addresses. The result can be used in the same way as
    // the left operand, unless only the right one can have come from a pointer.
    fn intcap_op(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: AirId,
        rhs: AirId,
        dst: AirId,
    ) {
        let is_untagged = |id: &AirId| {
            self.untagged.contains(id)
                || matches!(
                    self.air[*id],
                    Air::Operand(Operand::Integer { .. })
                )
        };
        let rhs_ty = self.operand_type(rhs);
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
        let result = self.binary(op, &long_ty, lhs_address, rhs_address);
        self.move_intcap(source, address, result, dst);
    }

    // Changes the address of something which can hold a pointer.
    fn move_intcap(&mut self, src: AirId, from: AirId, to: AirId, dst: AirId) {
        let distance =
            self.binary(BinaryOp::Subtract, &long_type(true), to, from);
        self.add_ptr(src, distance, 1, dst);
    }

    fn pointer_op(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: AirId,
        rhs: AirId,
        dst: AirId,
    ) {
        let (mut rhs, scale) = self.scaled(rhs, ty);
        if op == BinaryOp::Add {
            return self.add_ptr(lhs, rhs, scale, dst);
        }

        let long_ty = long_type(false);
        if scale != 1 {
            let scale = self.integer(&long_ty, scale as u64);
            rhs = self.binary(BinaryOp::Multiply, &long_ty, rhs, scale);
        }
        let rhs = self.unary(UnaryOp::Negate, &long_ty, rhs);
        self.add_ptr(lhs, rhs, 1, dst);
    }

    fn unary_expr(&mut self, op: UnaryOp, ty: &TypeRef, lhs: AstId) -> AirId {
        let src = self.expr_and_convert(lhs);
        if !is_intcap_type(ty) {
            return self.unary(op, ty, src);
        }

        let dst = self.tmp_var(ty.clone());
        let long_ty = long_type(is_signed(ty));
        let address = self.address_part(&long_ty, src);
        let result = self.unary(op, &long_ty, address);
        self.move_intcap(src, address, result, dst);
        dst
    }

    fn binary_expr(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: AstId,
        rhs: AstId,
    ) -> AirId {
        let lhs_ty = self.type_of(lhs);
        let lhs_val = self.expr_and_convert(lhs);
        let rhs_val = self.expr_and_convert(rhs);

        if op.is_comparison() {
            self.binary(op, &lhs_ty, lhs_val, rhs_val)
        } else if is_pointer_type(&self.type_of(rhs)) {
            // How many elements apart two pointers are.
            let size = self.size_value(ty, &as_base_type(&lhs_ty));
            let distance = self.binary(op, ty, lhs_val, rhs_val);
            self.binary(BinaryOp::Divide, ty, distance, size)
        } else {
            self.binary(op, ty, lhs_val, rhs_val)
        }
    }

    fn identifier(&mut self, id: AstId) -> AirId {
        let sym = resolve(self.symtab, self.ast, &id).unwrap();
        let sym_node = &self.ast[sym_as_node(self.symtab, sym).unwrap()];

        let operand = match &sym_node.kind {
            AstKind::Function { name, .. } => Operand::Sym(
                sym_node.ty.clone(),
                self.ast.token_str(name.as_ref().unwrap()).to_string(),
            ),
            _ => self.variable_operand(sym, self.type_of(id)),
        };
        self.operand(operand)
    }

    fn call(&mut self, ty: TypeRef, lhs: AstId, args: &[AstId]) -> AirId {
        let arg_vals =
            args.iter().map(|&arg| self.expr_and_convert(arg)).collect();
        let func_ty = self.type_of(lhs);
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

        let result = self.tmp_var(ty.clone());
        let func = if is_direct {
            match self.expr(lhs).base {
                Base::Object(func) | Base::Pointer(func) => func,
                Base::Part(..) => unreachable!(),
            }
        } else {
            self.expr_and_convert(lhs)
        };

        self.emit_op(Op::Call {
            func,
            args: arg_vals,
            nr_named,
            dst: (!is_void_type(&ty)).then_some(result),
            ty,
        });
        result
    }

    // Calls one of the functions which come with a compiler.
    fn call_function(
        &mut self,
        name: &str,
        param_tys: Vec<TypeRef>,
        args: Vec<AirId>,
        return_ty: TypeRef,
    ) -> AirId {
        let func_ty = function_type(param_tys, return_ty.clone());
        let func = self.operand(Operand::Sym(func_ty, name.to_string()));
        let result = self.tmp_var(return_ty.clone());
        self.emit_op(Op::Call {
            dst: (!is_void_type(&return_ty)).then_some(result),
            ty: return_ty,
            func,
            args,
            nr_named: None,
        });
        result
    }

    fn cast_fp_to_ulong(
        &mut self,
        from_ty: &TypeRef,
        ty: &TypeRef,
        lhs: AirId,
        dst: AirId,
    ) {
        let out_of_range = self.air.new_label();
        let end = self.air.new_label();
        let limit = self.const_fp(from_ty, (i64::MAX as u64 + 1) as f64);

        let too_large = self.binary(BinaryOp::GreaterOrEq, from_ty, lhs, limit);
        self.jump_when(too_large, true, out_of_range);
        self.emit_unary(UnaryOp::FpToInt, lhs, dst);
        self.emit_op(Op::Jump(end));

        self.emit(out_of_range);
        let reduced = self.binary(BinaryOp::Subtract, from_ty, lhs, limit);
        let converted = self.unary(UnaryOp::FpToInt, ty, reduced);
        let bias = self.integer(ty, 1 << 63);
        let biased = self.binary(BinaryOp::Add, ty, converted, bias);
        self.emit_copy(biased, dst);
        self.emit(end);
    }

    fn cast_ulong_to_fp(&mut self, ty: &TypeRef, lhs: AirId, dst: AirId) {
        let long_ty = long_type(false);
        let out_of_range = self.air.new_label();
        let end = self.air.new_label();

        let zero = self.integer(&long_ty, 0);
        let is_neg = self.binary(BinaryOp::Less, &long_type(true), lhs, zero);
        self.jump_when(is_neg, true, out_of_range);
        self.emit_unary(UnaryOp::IntToFp, lhs, dst);
        self.emit_op(Op::Jump(end));

        // Halves it, keeping the lowest bit so that it's rounded correctly.
        self.emit(out_of_range);
        let saved = self.tmp_var(long_ty.clone());
        self.emit_copy(lhs, saved);
        let shifted = self.tmp_var(long_ty.clone());
        self.emit_copy(saved, shifted);
        let one = self.integer(&long_ty, 1);
        let high = self.binary(BinaryOp::RightShift, &long_ty, shifted, one);
        let low = self.mask(&long_ty, saved, 1);
        let fixed = self.binary(BinaryOp::Or, &long_ty, high, low);

        let as_fp = self.unary(UnaryOp::IntToFp, ty, fixed);
        let doubled = self.binary(BinaryOp::Add, ty, as_fp, as_fp);
        self.emit_copy(doubled, dst);
        self.emit(end);
    }

    // Anything other than zero is true, so none of the value can be ignored.
    fn cast_to_bool(&mut self, from_ty: &TypeRef, src: AirId) -> AirId {
        let zero = if is_fp_type(&real_type(from_ty)) {
            self.const_fp(&real_type(from_ty), 0.0)
        } else {
            self.integer(&unqualified_type(from_ty), 0)
        };

        let is_true = self.binary(BinaryOp::NotEq, from_ty, src, zero);
        self.unary(UnaryOp::Truncate, &bool_type(), is_true)
    }

    fn cast(
        &mut self,
        from_ty: &TypeRef,
        to_ty: &TypeRef,
        src: AirId,
    ) -> AirId {
        if is_unqualified_match(from_ty, to_ty) {
            return src;
        }

        if is_bool_type(to_ty) {
            return self.cast_to_bool(from_ty, src);
        }

        if is_complex_type(from_ty) || is_complex_type(to_ty) {
            return self.cast_complex(from_ty, to_ty, src);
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
            self.emit_unary(UnaryOp::ZeroExt, address, dst);
            self.untagged.insert(dst);
            return dst;
        }

        let dst = self.tmp_object(to_ty.clone());
        let (from_size, to_size) = (size_of(from_ty), size_of(to_ty));

        let op = match (is_fp_type(from_ty), is_fp_type(to_ty)) {
            (true, true) => UnaryOp::FpToFp,
            (true, false) if is_signed(to_ty) => UnaryOp::FpToInt,
            (true, false) if to_size == 8 => {
                self.cast_fp_to_ulong(from_ty, to_ty, src, dst);
                return dst;
            }
            (true, false) => {
                let long_ty = long_type(true);
                let wide = self.unary(UnaryOp::FpToInt, &long_ty, src);
                self.emit_unary(UnaryOp::Truncate, wide, dst);
                return dst;
            }
            // A long double can hold any integer.
            (false, true)
                if is_signed(from_ty) || is_long_double_type(to_ty) =>
            {
                UnaryOp::IntToFp
            }
            (false, true) if from_size == 8 => {
                self.cast_ulong_to_fp(to_ty, src, dst);
                return dst;
            }
            (false, true) => {
                let extended = self.unary(UnaryOp::ZeroExt, from_ty, src);
                self.emit_unary(UnaryOp::IntToFp, extended, dst);
                return dst;
            }
            (false, false) if to_size == from_size => {
                self.emit_copy(src, dst);
                return dst;
            }
            (false, false) if to_size < from_size => UnaryOp::Truncate,
            (false, false) if is_signed(from_ty) => UnaryOp::SignExt,
            (false, false) => UnaryOp::ZeroExt,
        };
        self.emit_unary(op, src, dst);
        dst
    }

    fn negate(&mut self, ty: &TypeRef, lhs: AstId) -> AirId {
        if !is_fp_type(&real_type(ty)) {
            return self.unary_expr(UnaryOp::Negate, ty, lhs);
        }
        let src = self.expr_and_convert(lhs);
        if is_complex_type(ty) {
            self.negate_complex(src)
        } else {
            self.negate_value(ty, src)
        }
    }

    fn negate_value(&mut self, ty: &TypeRef, src: AirId) -> AirId {
        if is_long_double_type(ty) {
            return self.unary(UnaryOp::Negate, ty, src);
        }
        let sign = self.const_fp(ty, -0.0);
        self.binary(BinaryOp::Xor, ty, src, sign)
    }

    fn addr_of(&mut self, ptr_ty: &TypeRef, object: AstId) -> AirId {
        let base = self.expr(object).base;
        self.pointer_to(ptr_ty, base)
    }

    // The address of something, given its type.
    fn address(&mut self, base: Base, ty: &TypeRef) -> AirId {
        self.pointer_to(&pointer_type(ty), base)
    }

    fn pointer_to(&mut self, ptr_ty: &TypeRef, base: Base) -> AirId {
        let (src, off) = match base {
            Base::Object(object) => (object, 0),
            Base::Part(object, off) => (object, off),
            Base::Pointer(ptr) => return ptr,
        };

        let dst = self.tmp_var(ptr_ty.clone());
        self.emit_op(Op::GetAddr { src, dst });
        self.add_offset(dst, off)
    }

    // A pointer to a va_list, which is what it is already if it's an array.
    fn va_list(&mut self, list: AstId) -> AirId {
        let list_ty = (abi().va_list_type)();
        if is_array_type(&list_ty) {
            self.expr_and_convert(list)
        } else {
            self.addr_of(&pointer_type(&list_ty), list)
        }
    }

    // Gets the value which is in a place.
    fn convert(&mut self, place: Place, ty: &TypeRef) -> AirId {
        if let Some(bits) = place.bits {
            return self.load_bits(place.base, bits, ty);
        }
        if is_atomic(ty) && !is_void_type(ty) {
            let ptr = self.address(place.base, ty);
            return self.atomic_load(ptr, ty, MemoryOrder::SeqCst);
        }
        if let Base::Object(value) = place.base
            && !is_volatile(ty)
        {
            return value;
        }

        let ty = ty.clone();
        let dst = self.tmp_var(ty.clone());
        self.emit_op(match place.base {
            // The object is read once, even if the value isn't used.
            Base::Object(src) => Op::Copy { src, dst },
            // There's nothing to load through a pointer to void.
            Base::Pointer(_) if is_void_type(&ty) => return dst,
            Base::Pointer(src) => Op::Load { ty, src, dst },
            Base::Part(src, off) => Op::CopyFromOffset { ty, src, off, dst },
        });
        dst
    }

    fn member(&mut self, object: AstId, name: &Token) -> Place {
        let object_ty = self.type_of(object);
        let TypeKind::Struct(def) = &object_ty.kind else {
            unreachable!()
        };
        let member = def.member(self.ast.token_str(name)).unwrap();
        let base = self.expr(object).base;

        match member.bits {
            Some(_) => Place {
                base,
                bits: member.bits,
            },
            None => self.base_at(base, member.offset).into(),
        }
    }

    // What's at an offset from something.
    fn base_at(&mut self, base: Base, offset: usize) -> Base {
        match base {
            Base::Object(object) => Base::Part(object, offset),
            Base::Part(object, off) => Base::Part(object, off + offset),
            Base::Pointer(ptr) => Base::Pointer(self.add_offset(ptr, offset)),
        }
    }

    fn subscript(&mut self, lhs: AstId, rhs: AstId) -> AirId {
        let ptr_ty = self.type_of(lhs);
        let ptr = self.expr_and_convert(lhs);
        let index = self.expr_and_convert(rhs);
        let (index, size) = self.scaled(index, &ptr_ty);

        let addr = self.tmp_var(ptr_ty);
        self.add_ptr(ptr, index, size, addr);
        addr
    }

    fn expr_and_convert(&mut self, lhs: AstId) -> AirId {
        let operand = self.expr(lhs);
        let mut ty = self.type_of(lhs);
        // An initialiser has the type of the object, but isn't one.
        if is_atomic(&ty) && !is_lvalue(self.ast, lhs) {
            ty = unqualified_type(&ty);
        }

        self.convert(operand, &ty)
    }

    fn expr(&mut self, id: AstId) -> Place {
        let node = &self.ast[id];
        let ty = node.ty.clone();

        if let Some(constant) = const_operand(&node.kind, &ty) {
            return Base::Object(self.operand(constant)).into();
        }

        let result = match &node.kind {
            AstKind::ConstString(encoding, bytes) => self.const_string(
                *encoding,
                bytes,
                is_function_name(self.ast, id),
            ),
            AstKind::Complement { expr } => {
                self.unary_expr(UnaryOp::Complement, &ty, *expr)
            }
            AstKind::Negate { expr } => self.negate(&ty, *expr),
            AstKind::Not { expr } => {
                let is_true = self.condition(*expr);
                self.unary(UnaryOp::Not, &ty, is_true)
            }
            AstKind::ConstComplex(parts) => self.complex_constant(&ty, parts),
            AstKind::Complex { real, imaginary } => {
                let real = self.expr_and_convert(*real);
                let imaginary = self.expr_and_convert(*imaginary);
                self.complex([real, imaginary])
            }
            AstKind::Plus { expr }
            | AstKind::Initialiser {
                value: Some(expr), ..
            } => self.expr_and_convert(*expr),
            AstKind::PreStep { op, expr } => self.pre_step(*op, &ty, *expr),
            AstKind::PostStep { op, expr } => self.post_step(*op, &ty, *expr),
            AstKind::Binary { op, left, right } => {
                self.binary_expr(*op, &ty, *left, *right)
            }
            AstKind::LogicAnd { left, right } => {
                self.logical(&ty, *left, *right, false)
            }
            AstKind::LogicOr { left, right } => {
                self.logical(&ty, *left, *right, true)
            }
            AstKind::Ternary {
                left,
                middle,
                right,
            } => self.ternary(&ty, *left, *middle, *right),
            AstKind::Identifier { .. } if has_variable_size(&ty) => {
                let sym = resolve(self.symtab, self.ast, &id).unwrap();
                return Base::Pointer(self.array_pointer(sym, &ty)).into();
            }
            AstKind::Identifier { .. } => self.identifier(id),
            AstKind::CompoundLiteral { .. } => self.compound_literal(id),
            AstKind::Comma { left, right } => {
                self.expr_and_convert(*left);
                self.expr_and_convert(*right)
            }
            AstKind::Call { expr, args } => self.call(ty, *expr, args),
            AstKind::Cast { expr, type_spec } => {
                if let Some(type_spec) = type_spec {
                    self.lengths(*type_spec);
                }
                let val = self.expr_and_convert(*expr);
                if is_void_type(&ty) {
                    self.tmp_var(ty)
                } else {
                    self.cast(&self.type_of(*expr), &ty, val)
                }
            }
            AstKind::VaOp { op, list, src } => {
                let list = self.va_list(*list);
                match op {
                    VaOp::Start => self.emit_op(Op::VaStart { list }),
                    VaOp::Copy => self.va_copy(src.unwrap(), list),
                    VaOp::End => {}
                }
                self.tmp_var(ty)
            }
            AstKind::VaArg { list, type_spec } => {
                self.lengths(*type_spec);
                let list = self.va_list(*list);
                let dst = self.tmp_var(ty.clone());
                self.emit_op(Op::VaArg { ty, list, dst });
                dst
            }
            AstKind::Atomic { function, args } => {
                self.atomic_builtin(&ty, *function, args)
            }
            AstKind::Capability {
                function,
                value,
                argument,
            } => {
                let value = self.expr_and_convert(*value);
                let argument = argument.map(|arg| self.expr_and_convert(arg));
                self.capability_fn(&ty, *function, value, argument)
            }
            AstKind::SizeOf {
                operand,
                size: None,
            } => {
                // Only an operand like this one is evaluated.
                self.lengths(*operand);
                if !is_type_spec(&self.ast[*operand].kind) {
                    self.expr(*operand);
                }
                self.size_value(&ty, &self.type_of(*operand))
            }
            AstKind::SizeOf {
                size: Some(value), ..
            }
            | AstKind::AlignOf {
                alignment: value, ..
            } => self.integer(&ty, *value as u64),
            AstKind::Assign { left, right } => {
                return self.assign(*left, *right);
            }
            AstKind::CompoundAssign { right, .. } => {
                return self.compound_assign(*right);
            }
            AstKind::Deref { expr } => {
                return Base::Pointer(self.expr_and_convert(*expr)).into();
            }
            AstKind::Subscript { left, right } => {
                return Base::Pointer(self.subscript(*left, *right)).into();
            }
            AstKind::AddrOf { expr } => self.addr_of(&ty, *expr),
            AstKind::Member { expr, name } => {
                return self.member(*expr, name);
            }
            _ => unreachable!(),
        };

        Base::Object(result).into()
    }

    fn va_copy(&mut self, src: AstId, dst: AirId) {
        let mut src = self.expr_and_convert(src);
        let mut ty = (abi().va_list_type)();
        if is_array_type(&ty) {
            ty = as_base_type(&ty);
            let copy = self.tmp_var(ty.clone());
            let (ty, dst) = (ty.clone(), copy);
            self.emit_op(Op::Load { ty, src, dst });
            src = copy;
        }
        self.emit_op(Op::Store { ty, src, dst });
    }

    fn function(
        &mut self,
        node: &Ast,
        name: &Token,
        sym: SymId,
        params: &[AstId],
        body: AstId,
    ) {
        let is_inline_definition = self.symtab.is_inline_definition(sym);
        if is_inline_definition && !self.keep_inline_definitions {
            return;
        }

        let saved_label_map = std::mem::take(&mut self.label_map);
        let body_start = self.air.top_level.len();
        let arena_start = self.air.arena.len();

        let TypeKind::Function {
            param_tys,
            return_ty,
            ..
        } = &node.ty.kind
        else {
            unreachable!()
        };
        let mut air_params: Vec<AirId> = vec![];

        let is_global =
            self.symtab[sym].storage_class != Some(StorageClass::Static);
        self.debug_function(name, node, is_global);

        for (idx, &param) in params.iter().enumerate() {
            // One without a name still takes up its register or its place
            // on the stack.
            let AstKind::Parameter { name, .. } = &self.ast[param].kind else {
                air_params.push(self.tmp_var(param_tys[idx].clone()));
                continue;
            };

            let sym = resolve(self.symtab, self.ast, &param).unwrap();
            let ty = self.type_of(param);
            self.debug_variable(sym, name, &ty, true);
            let param = self.variable_operand(sym, ty.clone());
            let param = self.operand(param);

            let passed_ty = promoted_param_type(&ty);
            if has_prototype(&node.ty) || is_unqualified_match(&ty, &passed_ty)
            {
                air_params.push(param);
                continue;
            }

            // The caller only knew to pass the promoted type.
            let passed = self.tmp_var(passed_ty.clone());
            air_params.push(passed);
            let src = self.cast(&passed_ty, &ty, passed);
            self.emit_copy(src, param);
        }

        for &param in params {
            if let AstKind::Parameter { type_spec, .. } = self.ast[param].kind {
                self.lengths(type_spec);
            }
        }

        self.emit_body_start(body, node.scope);
        self.stmt_or_decl(body);
        if let Some(loc) = self.ast.stmt_loc(body) {
            self.emit_line(loc.end - 1, node.scope);
        }

        let ret = if is_void_type(return_ty) || is_in_parts(return_ty) {
            Op::Return(void_type(), None)
        } else {
            let zero = self.integer(&int_type(true), 0);
            Op::Return(int_type(true), Some(zero))
        };
        self.emit_op(ret);

        let body = self.air.top_level.drain(body_start..).collect();
        self.label_map = saved_label_map;

        let func = self.alloc(Air::Object(Object::Function(Function {
            name: self.ast.token_str(name).to_string(),
            is_global,
            inlining: self.symtab.inlining(sym),
            is_inline_definition,
            return_ty: return_ty.clone(),
            alignment: self.stack_alignment(arena_start),
            params: air_params,
            body,
        })));
        self.emit(func);
    }

    fn if_stmt(&mut self, cond: AstId, then: AstId, otherwise: Option<AstId>) {
        let else_label = otherwise.map(|_| self.air.new_label());
        let end_label = self.air.new_label();
        self.jump_if(cond, false, else_label.unwrap_or(end_label));
        self.stmt_or_decl(then);
        if let (Some(otherwise), Some(else_label)) = (otherwise, else_label) {
            self.emit_op(Op::Jump(end_label));
            self.emit(else_label);
            self.stmt_or_decl(otherwise);
        }
        self.emit(end_label);
    }

    fn switch_stmt(&mut self, cond: AstId, body: AstId, case_ids: &[AstId]) {
        let ty = self.ast[cond].ty.clone();
        let cond_val = self.expr_and_convert(cond);
        let switch_val = self.tmp_var(ty.clone());
        self.emit_copy(cond_val, switch_val);

        let break_label = self.break_label(self.ast[body].scope);
        let mut cases = Vec::new();
        let mut default = break_label;
        for &c in case_ids {
            let label = self.case_label(c);
            if let AstKind::Case { expr, .. } = &self.ast[c].kind {
                let value = const_int_value(self.ast, *expr).unwrap();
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
        self.stmt_or_decl(body);
        self.emit(break_label);
    }

    fn do_while_stmt(&mut self, stmt: AstId, cond: AstId, body: AstId) {
        let start_label = self.air.new_label();
        self.emit(start_label);
        self.stmt_or_decl(body);
        let continue_label = self.continue_label(self.ast[body].scope);
        self.emit(continue_label);
        let end = self.ast.stmt_loc(stmt).map(|loc| loc.end - 1);
        self.emit_cond_line(cond, end, self.ast[stmt].scope);
        self.jump_if(cond, true, start_label);
        let break_label = self.break_label(self.ast[body].scope);
        self.emit(break_label);
    }

    fn while_stmt(&mut self, stmt: AstId, cond: AstId, body: AstId) {
        let continue_label = self.continue_label(self.ast[body].scope);
        self.emit(continue_label);
        self.emit_stmt_line(stmt);
        let break_label = self.break_label(self.ast[body].scope);
        self.jump_if(cond, false, break_label);
        self.stmt_or_decl(body);
        self.emit_op(Op::Jump(continue_label));
        self.emit(break_label);
    }

    fn for_stmt(
        &mut self,
        stmt: AstId,
        init: &Option<AstId>,
        cond: &Option<AstId>,
        post: &Option<AstId>,
        body: AstId,
    ) {
        if let Some(init_id) = init {
            self.stmt_or_decl(*init_id);
        }
        let start_label = self.air.new_label();
        self.emit(start_label);
        let break_label = self.break_label(self.ast[body].scope);
        if let Some(cond_id) = cond {
            let start = self.start_of_stmt(stmt);
            self.emit_cond_line(*cond_id, start, self.ast[body].scope);
            self.jump_if(*cond_id, false, break_label);
        }
        self.stmt_or_decl(body);
        let continue_label = self.continue_label(self.ast[body].scope);
        self.emit(continue_label);
        if let Some(post_id) = post {
            self.stmt_or_decl(*post_id);
        }
        self.emit_op(Op::Jump(start_label));
        self.emit(break_label);
        self.leave_arrays(stmt);
    }

    fn array_string_init(&self, init: AstId) -> Option<&'a [u8]> {
        if let AstKind::Initialiser {
            value: Some(expr), ..
        } = &self.ast[init].kind
            && let AstKind::ConstString(_, bytes) = &self.ast[*expr].kind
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
        dst: AirId,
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

    // Anything without an initialiser is zeroed, unless it's part of an expression.
    fn initialise(&mut self, init: AstId, dst: AirId, offset: usize) {
        let ty = self.ast[init].ty.clone();
        let size = size_of(&ty);

        if let AstKind::CompoundInitialiser(ci) = &self.ast[init].kind {
            let mut pos = 0;
            let mut next = 0;
            let is_zeroed = ci.rest == Rest::Zero;
            if let Rest::Value(value) = ci.rest {
                self.initialise(value, dst, offset);
            }
            let has_bit_fields = matches!(&ty.kind, TypeKind::Struct(def)
                if def.members().iter().any(|m| m.bits.is_some()));

            // The first bit-field to be stored keeps the bits around it.
            if has_bit_fields && is_zeroed {
                self.copy_string(&[], dst, offset, size);
            }

            for &ElementInitialiser { index, value } in &ci.initialisers {
                let (elem_ty, elem_off, bits) =
                    Self::init_elem_layout(&ty, index);

                if index > next && !has_bit_fields && is_zeroed {
                    let gap = elem_off - pos;
                    self.copy_string(&[], dst, offset + pos, gap);
                }
                next = index + 1;

                if let Some(bits) = bits {
                    let src = self.expr_and_convert(value);
                    let object = Base::Part(dst, offset);
                    self.store_bits(object, bits, &elem_ty, src);
                } else {
                    self.initialise(value, dst, offset + elem_off);
                    pos = elem_off + size_of(&elem_ty);
                }
            }

            // Padding is left as it is if every member had an initialiser.
            let is_whole = matches!(&ty.kind, TypeKind::Struct(def)
                if ci.initialisers.len() == def.members().len());
            if !is_whole && !has_bit_fields && is_zeroed {
                self.copy_string(&[], dst, offset + pos, size - pos);
            }
        } else if let Some(bytes) = self.array_string_init(init) {
            self.copy_string(bytes, dst, offset, size);
        } else {
            let src = self.expr_and_convert(init);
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
        node: &Ast,
        id: AstId,
        name: &Token,
        sym: SymId,
        init: Option<AstId>,
    ) {
        if let AstKind::Variable { type_spec, .. } = node.kind {
            self.lengths(type_spec);
        }
        if has_variable_size(&node.ty) {
            self.variable_array(id, sym, &node.ty);
        }

        if !has_linkage(self.symtab, sym) {
            self.debug_variable(sym, name, &node.ty, false);
        }

        if let Some(init) = init
            && !has_static_storage_duration(self.symtab, sym)
        {
            let var = self.variable_operand(sym, node.ty.clone());
            let var = self.operand(var);
            self.initialise_object(init, var);
        }
    }

    fn initialise_object(&mut self, init: AstId, dst: AirId) {
        if matches!(self.ast[init].kind, AstKind::CompoundInitialiser(_))
            || self.array_string_init(init).is_some()
        {
            self.initialise(init, dst, 0);
        } else {
            let src = self.expr_and_convert(init);
            self.emit_copy(src, dst);
        }
    }

    fn compound_literal(&mut self, id: AstId) -> AirId {
        let AstKind::CompoundLiteral {
            init,
            alignment,
            type_spec,
        } = self.ast[id].kind
        else {
            unreachable!()
        };
        let ty = self.ast[id].ty.clone();

        if is_static_literal(self.ast, id) {
            self.literals.push(id);
            let name = Self::literal_name(id);
            return self.operand(Operand::Sym(ty, name));
        }

        let object = Operand::Pseudo {
            name: self.tmp_name(),
            alignment: alignment_of(&ty).max(alignment),
            ty: ty.clone(),
        };
        self.lengths(type_spec);
        let object = self.operand(object);
        self.initialise_object(init, object);
        object
    }

    fn literal_name(id: AstId) -> String {
        format!(".LL{}", id.0)
    }

    // Whether a statement or declaration starts with code of its own. Loops
    // don't, as their conditions come after a label.
    fn has_code(&self, id: AstId) -> bool {
        match &self.ast[id].kind {
            AstKind::If { .. }
            | AstKind::Switch { .. }
            | AstKind::Return { .. }
            | AstKind::GoTo { .. }
            | AstKind::Break
            | AstKind::Continue
            | AstKind::ExprStmt { .. } => true,
            AstKind::Variable {
                sym: Some(sym),
                init: Some(_),
                ..
            } => !has_static_storage_duration(self.symtab, *sym),
            AstKind::Variable { type_spec, .. }
            | AstKind::Typedef { type_spec, .. } => {
                self.ast.variable_type(*type_spec).is_some()
            }
            _ => false,
        }
    }

    // Where the first code of a statement or declaration is, if it has any.
    fn first_code(&self, id: AstId) -> Option<usize> {
        let first = match &self.ast[id].kind {
            AstKind::Block { body } => {
                return body.iter().find_map(|id| self.first_code(*id));
            }
            AstKind::Label { stmt, .. }
            | AstKind::Case { stmt, .. }
            | AstKind::Default { stmt } => {
                return self.first_code(*stmt);
            }
            AstKind::DoWhile { body, .. } => self.first_code(*body),
            AstKind::For {
                init: Some(init), ..
            } => self.first_code(*init),
            AstKind::While { .. } | AstKind::For { .. } => None,
            _ if self.has_code(id) => None,
            _ => return None,
        };
        first.or_else(|| self.start_of_stmt(id))
    }

    fn stmt_or_decl(&mut self, ast: AstId) {
        let node = &self.ast[ast];

        if self.has_code(ast) {
            self.emit_stmt_line(ast);
        }

        match &node.kind {
            AstKind::Function {
                name: Some(name),
                sym: Some(sym),
                params,
                block: Some(body),
                ..
            } => self.function(node, name, *sym, params, *body),
            AstKind::Block { body } => {
                for stmt in body {
                    self.stmt_or_decl(*stmt);
                }
                self.leave_arrays(ast);
            }
            AstKind::If {
                cond,
                then,
                otherwise,
            } => self.if_stmt(*cond, *then, *otherwise),
            AstKind::Switch { cond, body, cases } => {
                self.switch_stmt(*cond, *body, cases)
            }
            AstKind::DoWhile { cond, body } => {
                self.do_while_stmt(ast, *cond, *body)
            }
            AstKind::While { cond, body } => self.while_stmt(ast, *cond, *body),
            AstKind::For {
                init,
                cond,
                post,
                body,
            } => self.for_stmt(ast, init, cond, post, *body),
            AstKind::Return { expr } => {
                let value = expr.map(|e| self.expr_and_convert(e));
                self.emit_op(Op::Return(node.ty.clone(), value));
            }
            AstKind::GoTo { label } => {
                let label = self.named_label(self.ast.token_str(label));
                self.leave_arrays(ast);
                self.emit_op(Op::Jump(label));
            }
            AstKind::Label { name, stmt } => {
                let label = self.named_label(self.ast.token_str(name));
                self.emit(label);
                self.stmt_or_decl(*stmt);
            }
            AstKind::Case { stmt, .. } | AstKind::Default { stmt } => {
                let label = self.case_label(ast);
                self.emit(label);
                self.stmt_or_decl(*stmt);
            }
            AstKind::Break => {
                let label = self.break_label(node.scope);
                self.leave_arrays(ast);
                self.emit_op(Op::Jump(label));
            }
            AstKind::Continue => {
                let label = self.continue_label(node.scope);
                self.leave_arrays(ast);
                self.emit_op(Op::Jump(label));
            }
            AstKind::ExprStmt { expr } => {
                _ = self.expr_and_convert(*expr);
            }
            AstKind::Variable {
                name,
                sym: Some(sym),
                init,
                ..
            } => self.variable(node, ast, name, *sym, *init),
            AstKind::Typedef {
                name,
                previous: None,
                ..
            } if !self.symtab.has_parent(node.scope) => {
                self.debug_typedef(name, node);
            }
            AstKind::Typedef { type_spec, .. } => self.typedef(*type_spec),
            _ => {}
        }
    }

    fn emit(&mut self, ir: AirId) {
        self.air.top_level.push(ir);
    }

    // Emits the data for something with static storage, given the values which
    // it starts with.
    fn data(
        &mut self,
        name: String,
        ty: TypeRef,
        alignment: usize,
        global: bool,
        section: Section,
        init: Vec<AirId>,
    ) {
        let init = self.alloc(Air::Object(Object::StaticInitList(init)));
        let data = self.alloc(Air::Object(Object::Data {
            alignment: alignment_of(&ty).max(alignment),
            ty,
            name,
            global,
            section,
            init,
        }));
        self.emit(data);
    }

    // Emits a variable with static storage, if this file defines it.
    fn static_variable(&mut self, sym: SymId) {
        let symtab = self.symtab;
        let Some(node) = sym_as_node(symtab, sym) else {
            return;
        };
        let node = &self.ast[node];
        let AstKind::Variable {
            init, name: token, ..
        } = &node.kind
        else {
            return;
        };

        let symbol = &symtab[sym];
        let (ty, init) = if symbol.definition == Some(Definition::Concrete) {
            let init = self.static_init(&node.ty, init.unwrap());
            (node.ty.clone(), init)
        } else {
            let mut ty = declared_type(self.ast, symtab, sym).unwrap();
            // An array which is never given a length has one element.
            if let TypeKind::Array(0) = ty.kind {
                ty = array_type(&as_base_type(&ty), 1);
            }
            let zero = self.static_zeros(&ty);
            (ty, vec![zero])
        };

        // Those in functions have already been done.
        if !symtab.has_parent(symbol.at_scope) {
            self.debug_variable(sym, token, &ty, false);
        }

        let section = if symbol.is_thread_local {
            Section::ThreadLocal
        } else {
            Section::Data
        };
        let global = symbol.storage_class != Some(StorageClass::Static);
        let alignment = symtab.alignment(sym);
        self.data(symbol.name.clone(), ty, alignment, global, section, init);
    }

    // Emits everything with static storage which has been used.
    fn symbols(&mut self) {
        for sym in self.symtab.defs() {
            if has_static_storage_duration(self.symtab, sym) {
                self.static_variable(sym);
            }
        }

        // One literal can refer to others, which are then done as well.
        let mut done = HashSet::new();
        while let Some(id) = self.literals.pop() {
            if !done.insert(id.0) {
                continue;
            }
            let AstKind::CompoundLiteral {
                init, alignment, ..
            } = self.ast[id].kind
            else {
                unreachable!()
            };
            let ty = self.type_of(id);
            let init = self.static_init(&ty, init);
            let name = Self::literal_name(id);
            self.data(name, ty, alignment, false, Section::Data, init);
        }

        let mut str_consts: Vec<_> =
            std::mem::take(&mut self.str_consts).into_iter().collect();
        str_consts.sort_by_key(|(_, idx)| *idx);
        for ((encoding, bytes, _), idx) in str_consts {
            let ty = string_type(encoding, &bytes);
            let init = vec![self.static_value(&ty, Operand::Str(bytes))];
            let name = format!(".LS{idx}");
            self.data(name, ty, 1, false, Section::ReadOnly, init);
        }
    }

    fn static_value(&mut self, ty: &TypeRef, value: Operand) -> AirId {
        let value = self.operand(value);
        self.alloc(Air::Object(Object::StaticInit(ty.clone(), value)))
    }

    fn static_integer(&mut self, ty: &TypeRef, value: u64) -> AirId {
        let value = self.integer(ty, value);
        self.alloc(Air::Object(Object::StaticInit(ty.clone(), value)))
    }

    fn static_zeros(&mut self, ty: &TypeRef) -> AirId {
        self.static_integer(ty, 0)
    }

    fn static_padding(&mut self, size: usize) -> Option<AirId> {
        (size > 0).then(|| self.static_zeros(&array_type(&char_type(), size)))
    }

    fn static_bytes(&mut self, bytes: &[u8]) -> Vec<AirId> {
        let ty = unsigned_char_type();
        bytes
            .iter()
            .map(|byte| self.static_integer(&ty, *byte as u64))
            .collect()
    }

    fn static_integer_value(&self, init: AirId) -> u64 {
        if let Air::Object(Object::StaticInit(_, value)) = &self.air[init]
            && let Air::Operand(Operand::Integer { value, .. }) =
                &self.air[*value]
        {
            *value
        } else {
            unreachable!()
        }
    }

    fn address_base(&mut self, base: AddressBase) -> Option<AirId> {
        let id = match base {
            AddressBase::Name(id) | AddressBase::String(id) => id,
            AddressBase::None => return None,
        };
        match self.expr(id).base {
            Base::Object(symbol) => Some(symbol),
            _ => unreachable!(),
        }
    }

    // The values which an object with static storage starts with, in order and
    // without any gaps.
    fn static_init(&mut self, ty: &TypeRef, init: AstId) -> Vec<AirId> {
        let value = match &self.ast[init].kind {
            AstKind::CompoundInitialiser(ci) => {
                return self.static_compound_init(ty, ci);
            }
            AstKind::Initialiser {
                value: Some(expr), ..
            } => return self.static_init(ty, *expr),
            AstKind::Cast { .. }
            | AstKind::AddrOf { .. }
            | AstKind::Binary { .. } => {
                let Some(address) = const_address(self.ast, self.symtab, init)
                else {
                    let AstKind::Cast { expr, .. } = &self.ast[init].kind
                    else {
                        unreachable!()
                    };
                    return self.static_init(ty, *expr);
                };

                match self.address_base(address.base) {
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
                if let AstKind::ConstComplex(parts) = kind {
                    let ty = real_type(ty);
                    return parts
                        .map(|part| {
                            let part = complex::part_constant(&ty, part);
                            self.static_value(&ty, part)
                        })
                        .to_vec();
                }
                const_operand(&kind, ty).unwrap()
            }
        };

        vec![self.static_value(ty, value)]
    }

    fn static_compound_init(
        &mut self,
        ty: &TypeRef,
        init: &CompoundInitialiser,
    ) -> Vec<AirId> {
        let mut values = Vec::new();
        let mut pos = 0;
        // The bytes of the bit-fields since the last other member.
        let mut bytes: Vec<u8> = Vec::new();

        for elem in &init.initialisers {
            let (elem_ty, elem_off, bits) =
                Self::init_elem_layout(ty, elem.index);
            let elem_values = self.static_init(&elem_ty, elem.value);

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

fn const_operand(kind: &AstKind, ty: &TypeRef) -> Option<Operand> {
    let value = match *kind {
        AstKind::ConstChar(value) => value as u64,
        AstKind::ConstUnsignedChar(value) => value as u64,
        AstKind::ConstInt(value) => value as u64,
        AstKind::ConstUnsignedInt(value) => value as u64,
        AstKind::ConstLong(value) => value as u64,
        AstKind::ConstUnsignedLong(value) => value,
        AstKind::ConstFloat(value) => return Some(Operand::Float(value)),
        AstKind::ConstDouble(value) => return Some(Operand::Double(value)),
        AstKind::ConstLongDouble(value) => {
            return Some(Operand::LongDouble(value));
        }
        _ => return None,
    };
    Some(Operand::Integer {
        ty: ty.clone(),
        value,
    })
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
