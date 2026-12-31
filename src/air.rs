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
use crate::debug::{DebugInfo, Line};
use crate::long_double::LongDouble;
use crate::symtab::*;
use crate::types::*;

pub mod block_order;
pub mod cfg;
mod generate;
pub mod inline;
pub mod maths;
pub mod optimise;
pub mod rotate;
pub mod ssa;
pub mod tail_calls;
mod unused;

pub use generate::{generate, length_name};

// What the names of string literals start with.
const STRING_PREFIX: &str = ".LS";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AirId(pub usize);

// What can be done to a capability by an instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
    // Clears the sign of a floating point number.
    Absolute,
    // This is a NaN for anything below zero.
    SquareRoot,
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
    // Calls something which returns to where this function was called from. All of
    // the arguments are in registers.
    TailCall {
        func: AirId,
        args: Vec<AirId>,
        nr_named: Option<usize>,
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
    // Compares two operands, as Binary does, and gives one of two values. Neither of
    // them is a floating point number.
    Select {
        op: BinaryOp,
        ty: TypeRef,
        lhs: AirId,
        rhs: AirId,
        on_true: AirId,
        on_false: AirId,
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
            Self::Call { func, args, .. }
            | Self::TailCall { func, args, .. } => {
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
            Self::Select {
                lhs,
                rhs,
                on_true,
                on_false,
                ..
            } => vec![lhs, rhs, on_true, on_false],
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
            | Self::Select { dst, .. }
            | Self::AddPtr { dst, .. }
            | Self::Phi { dst, .. } => Some(dst),
            Self::Store { .. }
            | Self::SetStack { .. }
            | Self::Fence(_)
            | Self::VaStart { .. }
            | Self::Jump(_)
            | Self::JumpIf { .. }
            | Self::Switch { .. }
            | Self::TailCall { .. }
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

    // Whether this could write to memory without saying which variable is there.
    pub fn writes_memory(&self) -> bool {
        matches!(
            self,
            Self::Call { .. }
                | Self::TailCall { .. }
                | Self::Store { .. }
                | Self::VaStart { .. }
                | Self::VaArg { .. }
        ) || self.synchronises()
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

// Something with static storage, and the values which it starts with.
#[derive(Debug, Clone)]
pub struct Data {
    pub ty: TypeRef,
    pub name: String,
    pub is_global: bool,
    pub section: Section,
    pub alignment: usize,
    pub inits: Vec<(TypeRef, AirId)>,
}

#[derive(Debug, Clone)]
pub enum Object {
    Function(Function),
    Data(Data),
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

    // Another variable with the same type as something.
    pub fn new_var_like(&mut self, id: AirId, purpose: &str) -> AirId {
        self.new_var(&self.operand_type(id), purpose)
    }

    // An instruction which moves a pointer by a number of bytes.
    pub fn new_offset(&mut self, ptr: AirId, off: i64, dst: AirId) -> AirId {
        let rhs = self.new_integer(long_type(true), off as u64);
        self.new_op(Op::AddPtr {
            lhs: ptr,
            rhs,
            scale: 1,
            dst,
        })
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
