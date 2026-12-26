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
use std::rc::Rc;

use crate::abi::abi;
use crate::air::AirGenerator;
use crate::ast::*;
use crate::expr::{
    AddressBase, const_address, const_int_value, const_unsigned_int_value,
    convert_const, is_const_unsigned_int_expr, is_static_literal,
};
use crate::long_double::LongDouble;
use crate::symtab::*;
use crate::tokenising::Token;
use crate::types::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TacId(pub usize);

#[derive(Debug, Clone)]
pub enum Op {
    Call {
        ty: TypeRef,
        func: TacId,
        args: Vec<TacId>,
        is_variadic: bool,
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

impl Op {
    // The values which are read. Not what GetAddr points at, as only its
    // address is used.
    pub fn sources_mut(&mut self) -> Vec<&mut TacId> {
        match self {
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
            Self::Return(_, expr) => expr.iter_mut().collect(),
            Self::Phi { srcs, .. } => {
                srcs.iter_mut().map(|(_, src)| src).collect()
            }
            Self::Jump(_) | Self::GetAddr { .. } => Vec::new(),
        }
    }

    // The object which is written to, unless that's through a pointer.
    pub fn target(&self) -> Option<TacId> {
        match self {
            Self::Call { dst, .. } => *dst,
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
            | Self::Phi { dst, .. } => Some(*dst),
            Self::Store { .. }
            | Self::VaStart { .. }
            | Self::Jump(_)
            | Self::JumpOnZero { .. }
            | Self::JumpOnNotZero { .. }
            | Self::Switch { .. }
            | Self::Return(..) => None,
        }
    }

    pub fn target_mut(&mut self) -> Option<&mut TacId> {
        match self {
            Self::Call { dst, .. } => dst.as_mut(),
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
    }

    // Everywhere this could jump to.
    pub fn jump_labels(&self) -> Vec<TacId> {
        match self {
            Self::Jump(label)
            | Self::JumpOnZero { label, .. }
            | Self::JumpOnNotZero { label, .. } => vec![*label],
            Self::Switch { cases, default, .. } => cases
                .iter()
                .map(|(_, label)| *label)
                .chain([*default])
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn jump_labels_mut(&mut self) -> Vec<&mut TacId> {
        match self {
            Self::Jump(label)
            | Self::JumpOnZero { label, .. }
            | Self::JumpOnNotZero { label, .. } => vec![label],
            Self::Switch { cases, default, .. } => cases
                .iter_mut()
                .map(|(_, label)| label)
                .chain([default])
                .collect(),
            _ => Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Operand {
    Integer { ty: TypeRef, value: u64 },
    Float(f32),
    Double(f64),
    LongDouble(LongDouble),
    Str(Vec<u8>),
    Pseudo(TypeRef, String),
    PlainOperand(TacId),
    DereferencedPtr(TacId),
    SubObject { base: TacId, off: usize },
    // A bit-field of the struct or union which another operand refers to.
    BitField { object: TacId, bits: BitField },
    Sym(TypeRef, String),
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

#[derive(Debug, Clone)]
pub enum Meta {
    Label(usize),
}

#[derive(Debug, Clone)]
pub enum Tac {
    Op(Op),
    Operand(Operand),
    Object(Object),
    Meta(Meta),
}

#[derive(Debug)]
pub struct TacArena {
    pub arena: Vec<Tac>,
    pub top_level: Vec<TacId>,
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

// The variables which were asked to be aligned to more than their types need.
pub type Alignments = HashMap<String, usize>;

#[derive(Debug)]
pub struct AirStage {
    pub tac: TacArena,
    pub alignments: Alignments,
    // The names of the variables which each thread has its own of.
    pub thread_locals: HashSet<String>,
}

pub struct TacGenerator {
    label_idx: usize,
    tmp_idx: usize,
    label_map: HashMap<String, usize>,
    str_consts: HashMap<Vec<u8>, usize>,
    // The compound literals with static storage which have been used.
    literals: Vec<AstId>,
    pub arena: Vec<Tac>,
    tac_code: Vec<TacId>,
    symtab: Option<Rc<SymTab>>,
    alignments: Alignments,
}

impl AirGenerator for TacGenerator {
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
            alignments: Alignments::new(),
        }
    }

    fn lower(&mut self, stage: AstStage) -> Self::Air {
        self.alignments = stage.symtab.alignments();
        let thread_locals = stage.symtab.thread_locals();
        self.symtab = Some(Rc::new(stage.symtab));
        let mut scope: Option<ScopeId> = None;
        self.tac_code.clear();
        for &node_id in &stage.root {
            scope = Some(stage.arena[node_id].scope);
            self.stmt_or_decl(&stage.arena, node_id);
        }
        if let Some(s) = scope {
            let symtab = self.symtab.clone().unwrap();
            let top_scope = symtab.upto_top(s);
            let tac_vec = self.symbols(&stage.arena, &symtab, top_scope);
            self.tac_code.extend(tac_vec);
        }
        AirStage {
            tac: TacArena {
                arena: std::mem::take(&mut self.arena),
                top_level: std::mem::take(&mut self.tac_code),
            },
            alignments: std::mem::take(&mut self.alignments),
            thread_locals,
        }
    }
}

impl TacGenerator {
    fn alloc(&mut self, tac: Tac) -> TacId {
        let id = TacId(self.arena.len());
        self.arena.push(tac);
        id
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

    fn const_string(&mut self, bytes: &[u8]) -> TacId {
        let idx = if let Some(idx) = self.str_consts.get(bytes) {
            *idx
        } else {
            let idx = self.incr_label_idx();
            self.str_consts.insert(bytes.to_vec(), idx);
            idx
        };

        self.alloc(Tac::Operand(Operand::Sym(
            array_type(&char_type(), bytes.len() + 1),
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

    fn align(&mut self, name: &str, alignment: u32) {
        if alignment > 0 {
            self.alignments.insert(name.to_string(), alignment as usize);
        }
    }

    fn alignment(&self, ty: &TypeRef, name: &str) -> usize {
        let asked = self.alignments.get(name).copied().unwrap_or(1);
        alignment_of(ty).max(asked)
    }

    // The most which is needed by the variables used since this point, and the
    // arguments passed.
    fn stack_alignment(&self, start: usize) -> usize {
        let of_operand = |id: &TacId| match &self.arena[id.0] {
            Tac::Operand(Operand::Sym(ty, _)) => alignment_of(ty),
            _ => 1,
        };

        self.arena[start..]
            .iter()
            .map(|node| match node {
                Tac::Operand(Operand::Pseudo(ty, name)) => {
                    self.alignment(ty, name)
                }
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
        self.alloc(Tac::Operand(Operand::Pseudo(ty, name)))
    }

    fn tmp_name(&mut self) -> String {
        let name = format!(".tmp.{}", self.tmp_idx);
        self.tmp_idx += 1;
        name
    }

    fn pseudo_name(symtab: &SymTab, sym: SymId) -> String {
        symtab[sym].name.clone()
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
                let copy = self.alloc(Tac::Op(Op::Copy { ty, src, dst: *obj }));
                self.emit(copy);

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

        let store = self.alloc(Tac::Op(op));
        self.emit(store);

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
        let high = self.cast(val_ty, &shift_ty, &high);
        let low = self.shift_right_by(&shift_ty, high, nr_bits - bits.width);

        self.cast(&shift_ty, &unqualified_type(ty), &low)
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
        let val = self.cast(&unit_ty, &val_ty, &val);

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
            let part = self.cast(&unit_ty, &val_ty, &part);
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
        let val = self.cast(&unqualified_type(ty), &val_ty, &src);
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
                let old = self.cast(&unit_ty, &val_ty, &old);
                let old = self.mask(&val_ty, old, !mask);
                let new = self.mask(&val_ty, part, mask);
                part = self.tmp_var(val_ty.clone());
                self.emit_or(&val_ty, old, new, part);
            }

            let part = self.cast(&val_ty, &unit_ty, &part);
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
        let index = self.alloc(Tac::Operand(Operand::Integer {
            ty: long_type(true),
            value: off as u64,
        }));
        let op = self.alloc(Tac::Op(Op::AddPtr {
            lhs: ptr,
            rhs: index,
            scale: 1,
            dst: addr,
        }));
        self.emit(op);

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
            let val = self.cast(ty, &int_ty, &val);
            let val = self.emit_incr_or_decr(&int_ty, val, incr);
            return self.cast(&int_ty, ty, &val);
        }

        let ty = ty.clone();
        let dst = self.tmp_var(ty.clone());

        let op = if is_pointer_type(&ty) {
            let step: i64 = if incr { 1 } else { -1 };
            let rhs = self.alloc(Tac::Operand(Operand::Integer {
                ty: long_type(true),
                value: step as u64,
            }));
            Op::AddPtr {
                lhs: val,
                rhs,
                scale: size_of(&as_base_type(&ty)),
                dst,
            }
        } else {
            let one = if is_fp_type(&ty) {
                self.const_fp(&ty, 1.0)
            } else {
                self.alloc(Tac::Operand(Operand::Integer {
                    ty: ty.clone(),
                    value: 1,
                }))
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

        let op = self.alloc(Tac::Op(op));
        self.emit(op);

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
        let copy = self.alloc(Tac::Op(Op::Copy {
            ty: ty.clone(),
            src: val,
            dst: old_val,
        }));
        self.emit(copy);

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
                let jump = self.alloc(Tac::Op(if when {
                    Op::JumpOnNotZero { expr, label }
                } else {
                    Op::JumpOnZero { expr, label }
                }));
                self.emit(jump);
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
        let jump_end = self.alloc(Tac::Op(Op::Jump(end_label)));
        self.emit(jump_end);
        self.emit(decided_label);
        self.copy_bool(ty, deciding, result);
        self.emit(end_label);
        result
    }

    fn copy_bool(&mut self, ty: &TypeRef, value: bool, dst: TacId) {
        let src = self.alloc(Tac::Operand(Operand::Integer {
            ty: ty.clone(),
            value: value as u64,
        }));
        let copy = self.alloc(Tac::Op(Op::Copy {
            ty: ty.clone(),
            src,
            dst,
        }));
        self.emit(copy);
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
                let val = self.cast(&inner_ty, &loc_val_ty, &val);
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
            self.cast(&op_ty, &result_ty, &result)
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
            let copy_then = self.alloc(Tac::Op(Op::Copy {
                ty: ty.clone(),
                src: then_val,
                dst: result,
            }));
            self.emit(copy_then);
        }
        let end_label = self.label();
        let jump_end = self.alloc(Tac::Op(Op::Jump(end_label)));
        self.emit(jump_end);
        self.emit(else_label);
        let else_val = self.expr_and_convert(arena, rhs);
        if !is_void_type(ty) {
            let copy_else = self.alloc(Tac::Op(Op::Copy {
                ty: ty.clone(),
                src: else_val,
                dst: result,
            }));
            self.emit(copy_else);
        }
        self.emit(end_label);
        result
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
            let op = self.alloc(Tac::Op(Op::AddPtr {
                lhs,
                rhs,
                scale: elem_size,
                dst,
            }));
            self.emit(op);
        } else {
            let op = self.alloc(Tac::Op(Op::Add {
                ty: ty.clone(),
                lhs,
                rhs,
                dst,
            }));
            self.emit(op);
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
                let scale = self.alloc(Tac::Operand(Operand::Integer {
                    ty: long_type(false),
                    value: elem_size as u64,
                }));
                let scaled = self.tmp_var(long_type(false));
                let op = self.alloc(Tac::Op(Op::Mul {
                    ty: long_type(false),
                    lhs: rhs,
                    rhs: scale,
                    dst: scaled,
                }));
                self.emit(op);
                scaled
            };
            let neg = self.tmp_var(long_type(false));
            let op = self.alloc(Tac::Op(Op::Neg {
                ty: long_type(false),
                src: byte_offset,
                dst: neg,
            }));
            self.emit(op);
            let op = self.alloc(Tac::Op(Op::AddPtr {
                lhs,
                rhs: neg,
                scale: 1,
                dst,
            }));
            self.emit(op);
        } else {
            let op = self.alloc(Tac::Op(Op::Sub {
                ty: ty.clone(),
                lhs,
                rhs,
                dst,
            }));
            self.emit(op);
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
        let op = self.alloc(Tac::Op(Op::Mul {
            ty: ty.clone(),
            lhs,
            rhs,
            dst,
        }));
        self.emit(op);
        dst
    }

    fn emit_div(
        &mut self,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    ) -> TacId {
        let op = self.alloc(Tac::Op(Op::Div {
            ty: ty.clone(),
            lhs,
            rhs,
            dst,
        }));
        self.emit(op);
        dst
    }

    fn emit_mod(
        &mut self,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    ) -> TacId {
        let op = self.alloc(Tac::Op(Op::Mod {
            ty: ty.clone(),
            lhs,
            rhs,
            dst,
        }));
        self.emit(op);
        dst
    }

    fn emit_shl(&mut self, lhs: TacId, rhs: TacId, dst: TacId) -> TacId {
        let op = self.alloc(Tac::Op(Op::LeftShift { lhs, rhs, dst }));
        self.emit(op);
        dst
    }

    fn emit_shr(
        &mut self,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    ) -> TacId {
        let op = self.alloc(Tac::Op(Op::RightShift {
            ty: ty.clone(),
            lhs,
            rhs,
            dst,
        }));
        self.emit(op);
        dst
    }

    fn emit_and(
        &mut self,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    ) -> TacId {
        let op = self.alloc(Tac::Op(Op::And {
            ty: ty.clone(),
            lhs,
            rhs,
            dst,
        }));
        self.emit(op);
        dst
    }

    fn emit_or(
        &mut self,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    ) -> TacId {
        let op = self.alloc(Tac::Op(Op::Or {
            ty: ty.clone(),
            lhs,
            rhs,
            dst,
        }));
        self.emit(op);
        dst
    }

    fn emit_xor(
        &mut self,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    ) -> TacId {
        let op = self.alloc(Tac::Op(Op::Xor {
            ty: ty.clone(),
            lhs,
            rhs,
            dst,
        }));
        self.emit(op);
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

        let elem_size = self.alloc(Tac::Operand(Operand::Integer {
            ty: long_type(true),
            value: size_of(&base_ty) as u64,
        }));

        let long_ty = long_type(true);
        let diff = self.tmp_var(long_ty.clone());

        let sub = self.alloc(Tac::Op(Op::Sub {
            ty: long_ty.clone(),
            lhs: lhs_val,
            rhs: rhs_val,
            dst: diff,
        }));
        self.emit(sub);

        let div = self.alloc(Tac::Op(Op::Div {
            ty: long_ty.clone(),
            lhs: diff,
            rhs: elem_size,
            dst,
        }));
        self.emit(div);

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

        let cmp = self.alloc(Tac::Op(Op::Equal {
            ty: cmp_ty,
            lhs: lhs_val,
            rhs: rhs_val,
            dst,
        }));
        self.emit(cmp);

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

        let cmp = self.alloc(Tac::Op(Op::NotEq {
            ty: cmp_ty,
            lhs: lhs_val,
            rhs: rhs_val,
            dst,
        }));
        self.emit(cmp);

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

        let cmp = self.alloc(Tac::Op(Op::Less {
            ty: cmp_ty,
            lhs: lhs_val,
            rhs: rhs_val,
            dst,
        }));
        self.emit(cmp);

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
        let cmp = self.alloc(Tac::Op(Op::LessOrEq {
            ty: cmp_ty,
            lhs: lhs_val,
            rhs: rhs_val,
            dst,
        }));
        self.emit(cmp);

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

        let cmp = self.alloc(Tac::Op(Op::Greater {
            ty: cmp_ty,
            lhs: lhs_val,
            rhs: rhs_val,
            dst,
        }));
        self.emit(cmp);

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
        let cmp = self.alloc(Tac::Op(Op::GreaterOrEq {
            ty: cmp_ty,
            lhs: lhs_val,
            rhs: rhs_val,
            dst,
        }));
        self.emit(cmp);

        dst
    }

    fn identifier(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        expr_id: AstId,
        name: &Token,
    ) -> TacId {
        let symtab = self.scopes();
        let sym = resolve(symtab, arena, &expr_id).unwrap();
        let name_str = arena.token_str(name);
        let sym_node = sym_as_node(symtab, sym).unwrap();
        let sym_type = arena[sym_node].ty.clone();

        match &arena[sym_node].kind {
            AstKind::Function { name, .. } => {
                self.alloc(Tac::Operand(Operand::Sym(
                    sym_type,
                    arena.token_str(name.as_ref().unwrap()).to_string(),
                )))
            }
            _ => {
                if has_static_storage_duration(symtab, sym) {
                    if has_linkage(symtab, sym) {
                        self.alloc(Tac::Operand(Operand::Sym(
                            node.ty.clone(),
                            name_str.to_string(),
                        )))
                    } else {
                        let at_scope = symtab[sym].at_scope.0;
                        let mangled_name = format!("{}.{}", name_str, at_scope);
                        self.alloc(Tac::Operand(Operand::Sym(
                            sym_type,
                            mangled_name,
                        )))
                    }
                } else {
                    self.alloc(Tac::Operand(Operand::Pseudo(
                        node.ty.clone(),
                        Self::pseudo_name(symtab, sym),
                    )))
                }
            }
        }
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
        let is_variadic =
            is_variadic_type(&func_ty) || !has_prototype(&func_ty);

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

        let call = self.alloc(Tac::Op(Op::Call {
            ty: node.ty.clone(),
            func,
            args: arg_vals,
            is_variadic,
            dst: (!is_void_type(&node.ty)).then_some(result),
        }));
        self.emit(call);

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
        let compare = self.alloc(Tac::Op(Op::GreaterOrEq {
            ty: from_ty.clone(),
            lhs,
            rhs: upper_bound,
            dst: too_large,
        }));
        self.emit(compare);

        let jump_out = self.alloc(Tac::Op(Op::JumpOnNotZero {
            expr: too_large,
            label: out_of_range,
        }));
        self.emit(jump_out);

        let convert = self.alloc(Tac::Op(Op::FpToUlong {
            ty: ty.clone(),
            src: lhs,
            dst,
        }));
        self.emit(convert);
        let jump_end = self.alloc(Tac::Op(Op::Jump(end)));
        self.emit(jump_end);

        self.emit(out_of_range);
        let reduced = self.tmp_var(from_ty.clone());
        let sub = self.alloc(Tac::Op(Op::Sub {
            ty: from_ty.clone(),
            lhs,
            rhs: upper_bound,
            dst: reduced,
        }));
        self.emit(sub);
        let converted = self.tmp_var(ty.clone());
        let convert_reduced = self.alloc(Tac::Op(Op::FpToUlong {
            ty: ty.clone(),
            src: reduced,
            dst: converted,
        }));
        self.emit(convert_reduced);
        let biased = self.tmp_var(ty.clone());
        let bias = self.alloc(Tac::Operand(Operand::Integer {
            ty: ty.clone(),
            value: 9223372036854775808,
        }));
        let add = self.alloc(Tac::Op(Op::Add {
            ty: ty.clone(),
            lhs: converted,
            rhs: bias,
            dst: biased,
        }));
        self.emit(add);
        let copy = self.alloc(Tac::Op(Op::Copy {
            ty: ty.clone(),
            src: biased,
            dst,
        }));
        self.emit(copy);
        self.emit(end);
    }

    fn cast_ulong_to_fp(&mut self, ty: &TypeRef, lhs: TacId, dst: TacId) {
        let out_of_range = self.label();
        let end = self.label();

        let zero = self.alloc(Tac::Operand(Operand::Integer {
            ty: long_type(false),
            value: 0,
        }));
        let is_neg = self.tmp_var(int_type(true));
        let less = self.alloc(Tac::Op(Op::Less {
            ty: long_type(true),
            lhs,
            rhs: zero,
            dst: is_neg,
        }));
        self.emit(less);

        let jump_out = self.alloc(Tac::Op(Op::JumpOnNotZero {
            expr: is_neg,
            label: out_of_range,
        }));
        self.emit(jump_out);

        let convert = self.alloc(Tac::Op(Op::IntToFp { src: lhs, dst }));
        self.emit(convert);
        let jump_end = self.alloc(Tac::Op(Op::Jump(end)));
        self.emit(jump_end);

        self.emit(out_of_range);

        let saved = self.tmp_var(long_type(false));

        let save = self.alloc(Tac::Op(Op::Copy {
            ty: long_type(false),
            src: lhs,
            dst: saved,
        }));
        self.emit(save);

        let shifted_src = self.tmp_var(long_type(false));
        let copy_shift = self.alloc(Tac::Op(Op::Copy {
            ty: long_type(false),
            src: saved,
            dst: shifted_src,
        }));
        self.emit(copy_shift);
        let high = self.tmp_var(long_type(false));
        let shift_amount = self.alloc(Tac::Operand(Operand::Integer {
            ty: long_type(false),
            value: 1,
        }));
        let shift = self.alloc(Tac::Op(Op::RightShift {
            ty: long_type(false),
            lhs: shifted_src,
            rhs: shift_amount,
            dst: high,
        }));
        self.emit(shift);

        let low = self.tmp_var(long_type(false));
        let low_mask = self.alloc(Tac::Operand(Operand::Integer {
            ty: long_type(false),
            value: 1,
        }));
        let and = self.alloc(Tac::Op(Op::And {
            ty: long_type(false),
            lhs: saved,
            rhs: low_mask,
            dst: low,
        }));
        self.emit(and);

        let fixed = self.tmp_var(long_type(false));
        let or = self.alloc(Tac::Op(Op::Or {
            ty: long_type(false),
            lhs: high,
            rhs: low,
            dst: fixed,
        }));
        self.emit(or);

        let as_fp = self.tmp_var(ty.clone());
        let to_fp = self.alloc(Tac::Op(Op::IntToFp {
            src: fixed,
            dst: as_fp,
        }));
        self.emit(to_fp);

        let doubled = self.tmp_var(ty.clone());
        let double = self.alloc(Tac::Op(Op::Add {
            ty: ty.clone(),
            lhs: as_fp,
            rhs: as_fp,
            dst: doubled,
        }));
        self.emit(double);

        let copy = self.alloc(Tac::Op(Op::Copy {
            ty: ty.clone(),
            src: doubled,
            dst,
        }));
        self.emit(copy);

        self.emit(end);
    }

    fn cast_fp_to_uint(&mut self, ty: &TypeRef, lhs: TacId, dst: TacId) {
        let truncated = self.tmp_var(long_type(true));
        let convert = self.alloc(Tac::Op(Op::FpToInt {
            ty: long_type(true),
            src: lhs,
            dst: truncated,
        }));
        self.emit(convert);
        let truncate = self.alloc(Tac::Op(Op::Truncate {
            ty: ty.clone(),
            src: truncated,
            dst,
        }));
        self.emit(truncate);
    }

    // Anything other than zero is true, so none of the value can be ignored.
    fn cast_to_bool(&mut self, from_ty: &TypeRef, src: TacId) -> TacId {
        let zero = if is_fp_type(from_ty) {
            self.const_fp(from_ty, 0.0)
        } else {
            self.integer(&unqualified_type(from_ty), 0)
        };

        let is_true = self.tmp_var(int_type(true));
        let cmp = self.alloc(Tac::Op(Op::NotEq {
            ty: from_ty.clone(),
            lhs: src,
            rhs: zero,
            dst: is_true,
        }));
        self.emit(cmp);

        let dst = self.tmp_var(bool_type());
        let truncate = self.alloc(Tac::Op(Op::Truncate {
            ty: bool_type(),
            src: is_true,
            dst,
        }));
        self.emit(truncate);
        dst
    }

    fn cast(
        &mut self,
        from_ty: &TypeRef,
        to_ty: &TypeRef,
        lhs: &TacId,
    ) -> TacId {
        let src = *lhs;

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
            let as_int = self.cast(from_ty, &int_ty, lhs);
            return self.cast(&int_ty, to_ty, &as_int);
        }

        let name = format!(".tmp.{}", self.tmp_idx);
        self.tmp_idx += 1;
        let dst =
            self.alloc(Tac::Operand(Operand::Pseudo(to_ty.clone(), name)));

        let src_is_fp = is_fp_type(from_ty);
        let dst_is_fp = is_fp_type(to_ty);
        let src_is_int = is_int_type(from_ty);
        let dst_is_int = is_int_type(to_ty);

        if src_is_fp && dst_is_int {
            if is_signed(to_ty) {
                let op = self.alloc(Tac::Op(Op::FpToInt {
                    ty: to_ty.clone(),
                    src,
                    dst,
                }));
                self.emit(op);
            } else {
                if size_of(to_ty) == 8 {
                    self.cast_fp_to_ulong(from_ty, to_ty, src, dst);
                } else {
                    self.cast_fp_to_uint(to_ty, src, dst);
                }
            }
        } else if src_is_fp && dst_is_fp {
            let op = self.alloc(Tac::Op(Op::FpToFp { src, dst }));
            self.emit(op);
        } else if src_is_int && dst_is_fp {
            // A long double can hold any integer.
            if is_signed(from_ty) || is_long_double_type(to_ty) {
                let op = self.alloc(Tac::Op(Op::IntToFp { src, dst }));
                self.emit(op);
            } else {
                if size_of(from_ty) == 8 {
                    self.cast_ulong_to_fp(to_ty, src, dst);
                } else {
                    let ext = self.tmp_var(from_ty.clone());
                    let ext_op = self.alloc(Tac::Op(Op::ZeroExt {
                        ty: from_ty.clone(),
                        src,
                        dst: ext,
                    }));
                    self.emit(ext_op);
                    let to_fp =
                        self.alloc(Tac::Op(Op::IntToFp { src: ext, dst }));
                    self.emit(to_fp);
                }
            }
        } else if size_of(to_ty) == size_of(from_ty) {
            let op = self.alloc(Tac::Op(Op::Copy {
                ty: to_ty.clone(),
                src,
                dst,
            }));
            self.emit(op);
        } else if size_of(to_ty) < size_of(from_ty) {
            let op = self.alloc(Tac::Op(Op::Truncate {
                ty: to_ty.clone(),
                src,
                dst,
            }));
            self.emit(op);
        } else if is_signed(from_ty) {
            let op = self.alloc(Tac::Op(Op::SignExt {
                ty: to_ty.clone(),
                src,
                dst,
            }));
            self.emit(op);
        } else {
            let op = self.alloc(Tac::Op(Op::ZeroExt {
                ty: to_ty.clone(),
                src,
                dst,
            }));
            self.emit(op);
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

        let op = self.alloc(Tac::Op(Op::Inv { src, dst }));
        self.emit(op);

        dst
    }

    fn negate(&mut self, arena: &AstArena, node: &Ast, lhs: AstId) -> TacId {
        if is_fp_type(&node.ty) && !is_long_double_type(&node.ty) {
            let (src, dst) = self.unop(arena, &node.ty, lhs);
            let minus_zero = self.const_fp(&node.ty, -0.0);
            let op = self.alloc(Tac::Op(Op::Xor {
                ty: node.ty.clone(),
                lhs: src,
                rhs: minus_zero,
                dst,
            }));
            self.emit(op);

            dst
        } else {
            let (src, dst) = self.unop(arena, &node.ty, lhs);

            let op = self.alloc(Tac::Op(Op::Neg {
                ty: node.ty.clone(),
                src,
                dst,
            }));
            self.emit(op);

            dst
        }
    }

    fn not(&mut self, arena: &AstArena, node: &Ast, lhs: AstId) -> TacId {
        let (src, dst) = self.unop(arena, &node.ty, lhs);

        let op = self.alloc(Tac::Op(Op::Not {
            ty: node.ty.clone(),
            src,
            dst,
        }));
        self.emit(op);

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
        let op = self.alloc(Tac::Op(Op::GetAddr {
            ty: ptr_ty.clone(),
            src: obj,
            dst: addr,
        }));
        self.emit(op);

        let addr = self.add_offset(addr, off);
        self.alloc(Tac::Operand(Operand::PlainOperand(addr)))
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
            let copy = self.alloc(Tac::Op(Op::Copy {
                ty: ty.clone(),
                src: value,
                dst,
            }));
            self.emit(copy);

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
            let load = self.alloc(Tac::Op(Op::Load {
                ty: ty.clone(),
                src: ptr,
                dst,
            }));
            self.emit(load);

            return dst;
        }

        if let Tac::Operand(Operand::SubObject { base, off }) =
            &self.arena[operand.0]
        {
            let (src, off) = (*base, *off);
            let dst = self.tmp_var(ty.clone());
            let copy = self.alloc(Tac::Op(Op::CopyFromOffset {
                ty: ty.clone(),
                src,
                off,
                dst,
            }));
            self.emit(copy);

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
        let op = self.alloc(Tac::Op(Op::AddPtr {
            lhs: ptr,
            rhs: index,
            scale: elem_size,
            dst: addr,
        }));
        self.emit(op);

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
                result = self.alloc(Tac::Operand(Operand::Integer {
                    ty: type_of(arena, expr_id),
                    value: *val as u64,
                }));
            }
            AstKind::ConstUnsignedChar(val) => {
                result = self.alloc(Tac::Operand(Operand::Integer {
                    ty: type_of(arena, expr_id),
                    value: *val as u64,
                }));
            }
            AstKind::ConstString(bytes) => {
                result = self.const_string(bytes);
            }
            AstKind::ConstInt(val) => {
                result = self.alloc(Tac::Operand(Operand::Integer {
                    ty: type_of(arena, expr_id),
                    value: *val as u64,
                }));
            }
            AstKind::ConstLong(val) => {
                result = self.alloc(Tac::Operand(Operand::Integer {
                    ty: type_of(arena, expr_id),
                    value: *val as u64,
                }));
            }
            AstKind::ConstUnsignedInt(val) => {
                result = self.alloc(Tac::Operand(Operand::Integer {
                    ty: type_of(arena, expr_id),
                    value: *val as u64,
                }));
            }
            AstKind::ConstUnsignedLong(val) => {
                result = self.alloc(Tac::Operand(Operand::Integer {
                    ty: type_of(arena, expr_id),
                    value: *val,
                }));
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
            AstKind::Identifier { name, .. } => {
                result = self.identifier(arena, node, expr_id, name);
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
                    self.cast(&from_ty, &node.ty, &val)
                };
            }

            AstKind::Initialiser {
                type_spec: _,
                value: Some(lhs),
            } => {
                result = self.expr_and_convert(arena, *lhs);
            }

            AstKind::VaOp { op, list, src } => {
                let list = self.expr_and_convert(arena, *list);
                match op {
                    VaOp::Start => {
                        let op = self.alloc(Tac::Op(Op::VaStart { list }));
                        self.emit(op);
                    }
                    VaOp::Copy => {
                        let src = self.expr_and_convert(arena, src.unwrap());
                        let ty = as_base_type(&abi().va_list_type());
                        let copy = self.tmp_var(ty.clone());
                        let load = self.alloc(Tac::Op(Op::Load {
                            ty: ty.clone(),
                            src,
                            dst: copy,
                        }));
                        self.emit(load);
                        let store = self.alloc(Tac::Op(Op::Store {
                            ty,
                            src: copy,
                            dst: list,
                        }));
                        self.emit(store);
                    }
                    VaOp::End => {}
                }
                result = self.tmp_var(ty);
            }

            AstKind::VaArg { list, .. } => {
                let list = self.expr_and_convert(arena, *list);
                result = self.tmp_var(ty.clone());
                let op = self.alloc(Tac::Op(Op::VaArg {
                    ty,
                    list,
                    dst: result,
                }));
                self.emit(op);
            }

            // Loading or storing a scalar is always atomic. It's done as a
            // volatile access so that it isn't optimised away.
            AstKind::AtomicLoad { pointer } => {
                let src = self.expr_and_convert(arena, *pointer);
                result = self.tmp_var(ty.clone());
                let load = self.alloc(Tac::Op(Op::Load {
                    ty: qualified_type(&ty, VOLATILE),
                    src,
                    dst: result,
                }));
                self.emit(load);
            }

            AstKind::AtomicStore { pointer, value } => {
                let dst = self.expr_and_convert(arena, *pointer);
                let src = self.expr_and_convert(arena, *value);
                let store = self.alloc(Tac::Op(Op::Store {
                    ty: qualified_type(&type_of(arena, *value), VOLATILE),
                    src,
                    dst,
                }));
                self.emit(store);
                result = self.tmp_var(ty);
            }

            AstKind::SizeOf { size: value, .. }
            | AstKind::AlignOf {
                alignment: value, ..
            } => {
                result = self.alloc(Tac::Operand(Operand::Integer {
                    ty,
                    value: *value as u64,
                }));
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

        for (idx, &param) in params.iter().enumerate() {
            // One without a name still takes up its register or its place
            // on the stack.
            if !matches!(arena[param].kind, AstKind::Parameter { .. }) {
                tac_params.push(self.tmp_var(param_tys[idx].clone()));
                continue;
            }

            let symtab = self.scopes();
            let sym = resolve(symtab, arena, &param).unwrap();
            let ty = arena[param].ty.clone();
            let param = self.alloc(Tac::Operand(Operand::Pseudo(
                ty.clone(),
                Self::pseudo_name(symtab, sym),
            )));

            let passed_ty = promoted_param_type(&ty);
            if has_prototype(&node.ty) || is_unqualified_match(&ty, &passed_ty)
            {
                tac_params.push(param);
                continue;
            }

            // The caller only knew to pass the promoted type.
            let passed = self.tmp_var(passed_ty.clone());
            tac_params.push(passed);
            let src = self.cast(&passed_ty, &ty, &passed);
            let copy = self.alloc(Tac::Op(Op::Copy {
                ty,
                src,
                dst: param,
            }));
            self.emit(copy);
        }

        if let AstKind::Block { body: b } = &arena[*body].kind {
            for &stmt in b {
                self.stmt_or_decl(arena, stmt);
            }
        }

        let ret = if is_void_type(return_ty) || is_struct_type(return_ty) {
            self.alloc(Tac::Op(Op::Return(void_type(), None)))
        } else {
            let zero = self.alloc(Tac::Operand(Operand::Integer {
                ty: int_type(true),
                value: 0,
            }));
            self.alloc(Tac::Op(Op::Return(int_type(true), Some(zero))))
        };
        self.emit(ret);

        let body_tac: Vec<TacId> = self.tac_code.drain(body_start..).collect();

        self.label_map = saved_label_map;

        let global = if let Some(s) = sym {
            let symtab = self.scopes();
            !matches!(symtab[s].storage_class, Some(StorageClass::Static),)
        } else {
            unreachable!()
        };

        let func = self.alloc(Tac::Object(Object::Function {
            name: arena.token_str(name).to_string(),
            global,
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
            let jump_end = self.alloc(Tac::Op(Op::Jump(end_label)));
            self.emit(jump_end);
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
        let copy_cond = self.alloc(Tac::Op(Op::Copy {
            ty: ty.clone(),
            src: cond_val,
            dst: switch_val,
        }));
        self.emit(copy_cond);

        let break_label = self.break_label(arena[body].scope);
        let mut cases = Vec::new();
        let mut default = break_label;
        for &c in case_ids {
            let label = self.case_label(arena[c].scope, c.0);
            if let AstKind::Case { expr, .. } = &arena[c].kind {
                let value = if is_const_unsigned_int_expr(arena, *expr) {
                    const_unsigned_int_value(arena, *expr)
                } else {
                    const_int_value(arena, *expr) as u64
                };
                cases.push((value, label));
            } else {
                default = label;
            }
        }

        let switch = self.alloc(Tac::Op(Op::Switch {
            ty,
            expr: switch_val,
            cases,
            default,
        }));
        self.emit(switch);
        self.stmt_or_decl(arena, body);
        self.emit(break_label);
    }

    fn do_while_stmt(&mut self, arena: &AstArena, cond: AstId, body: AstId) {
        let start_label = self.label();
        self.emit(start_label);
        self.stmt_or_decl(arena, body);
        let continue_label = self.continue_label(arena[body].scope);
        self.emit(continue_label);
        self.jump_if(arena, cond, true, start_label);
        let break_label = self.break_label(arena[body].scope);
        self.emit(break_label);
    }

    fn while_stmt(&mut self, arena: &AstArena, cond: AstId, body: AstId) {
        let continue_label = self.continue_label(arena[body].scope);
        self.emit(continue_label);
        let break_label = self.break_label(arena[body].scope);
        self.jump_if(arena, cond, false, break_label);
        self.stmt_or_decl(arena, body);
        let jump_back = self.alloc(Tac::Op(Op::Jump(continue_label)));
        self.emit(jump_back);
        self.emit(break_label);
    }

    fn for_stmt(
        &mut self,
        arena: &AstArena,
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
            self.jump_if(arena, *cond_id, false, break_label);
        }
        self.stmt_or_decl(arena, body);
        let continue_label = self.continue_label(arena[body].scope);
        self.emit(continue_label);
        if let Some(post_id) = post {
            self.stmt_or_decl(arena, *post_id);
        }
        let jump_back = self.alloc(Tac::Op(Op::Jump(start_label)));
        self.emit(jump_back);
        self.emit(break_label);
    }

    fn return_stmt(
        &mut self,
        arena: &AstArena,
        ty: &TypeRef,
        lhs: Option<AstId>,
    ) {
        let ret_val = lhs.map(|expr| self.expr_and_convert(arena, expr));
        let ret = self.alloc(Tac::Op(Op::Return(ty.clone(), ret_val)));
        self.emit(ret);
    }

    fn goto_stmt(&mut self, arena: &AstArena, lhs: &Token) {
        let label = self.named_label(arena.token_str(lhs));
        let jump = self.alloc(Tac::Op(Op::Jump(label)));
        self.emit(jump);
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
        let jump = self.alloc(Tac::Op(Op::Jump(label)));
        self.emit(jump);
    }

    fn continue_stmt(&mut self, node: &Ast) {
        let label = self.continue_label(node.scope);
        let jump = self.alloc(Tac::Op(Op::Jump(label)));
        self.emit(jump);
    }

    fn array_string_init<'a>(
        arena: &'a AstArena,
        init: AstId,
    ) -> Option<&'a [u8]> {
        if let AstKind::Initialiser {
            value: Some(expr), ..
        } = &arena[init].kind
            && let AstKind::ConstString(bytes) = &arena[*expr].kind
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

            let src = self.alloc(Tac::Operand(Operand::Integer {
                ty: ty.clone(),
                value: u64::from_le_bytes(chunk),
            }));
            let copy = self.alloc(Tac::Op(Op::CopyToOffset {
                ty,
                src,
                dst,
                off: offset + pos,
            }));
            self.emit(copy);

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
            let copy = self.alloc(Tac::Op(Op::CopyToOffset {
                ty,
                src,
                dst,
                off: offset,
            }));
            self.emit(copy);
        }
    }

    fn variable(
        &mut self,
        arena: &AstArena,
        node: &Ast,
        sym: Option<SymId>,
        init: &Option<AstId>,
    ) {
        if let Some(sym) = sym
            && let Some(init) = *init
            && !has_static_storage_duration(self.scopes(), sym)
        {
            let name = Self::pseudo_name(self.scopes(), sym);
            let var = self
                .alloc(Tac::Operand(Operand::Pseudo(node.ty.clone(), name)));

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
            let copy = self.alloc(Tac::Op(Op::Copy {
                ty: ty.clone(),
                src,
                dst,
            }));
            self.emit(copy);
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
            self.align(&name, alignment);
            return self.alloc(Tac::Operand(Operand::Sym(ty, name)));
        }

        let name = self.tmp_name();
        self.align(&name, alignment);
        let object =
            self.alloc(Tac::Operand(Operand::Pseudo(ty.clone(), name)));
        self.initialise_object(arena, &ty, init, object);
        object
    }

    fn literal_name(id: AstId) -> String {
        format!(".LL{}", id.0)
    }

    fn stmt_or_decl(&mut self, arena: &AstArena, ast: AstId) {
        let node = &arena[ast];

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
                self.do_while_stmt(arena, *cond, *body)
            }
            AstKind::While { cond, body } => {
                self.while_stmt(arena, *cond, *body)
            }
            AstKind::For {
                init,
                cond,
                post,
                body,
            } => self.for_stmt(arena, init, cond, post, *body),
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
                name: _,
                sym,
                type_spec: _,
                init,
            } => self.variable(arena, node, *sym, init),
            AstKind::Parameter {
                name: _,
                sym,
                type_spec: _,
            } => self.variable(arena, node, *sym, &None),
            AstKind::EmptyStmt
            | AstKind::Struct { .. }
            | AstKind::Typedef { .. } => {}
            _ => {
                unreachable!();
            }
        }
    }

    fn emit(&mut self, ir: TacId) {
        self.tac_code.push(ir);
    }

    fn symbol(
        &mut self,
        arena: &AstArena,
        symtab: &SymTab,
        sym: SymId,
        name: &str,
    ) -> Option<TacId> {
        let s = &symtab[sym];
        let kind = s.kind;
        let storage_class = s.storage_class;
        let section = if s.is_thread_local {
            Section::ThreadLocal
        } else {
            Section::Data
        };

        if let SymKind::Variable = &kind {
            if s.definition == Some(Definition::Concrete) {
                if let Some(node) = sym_as_node(symtab, sym) {
                    let ty = arena[node].ty.clone();
                    if let AstKind::Variable { init, .. } = &arena[node].kind {
                        let init_value =
                            self.static_init(arena, &ty, init.unwrap());
                        let global = !matches!(
                            storage_class,
                            Some(StorageClass::Static)
                        );

                        return Some(self.alloc(Tac::Object(Object::Data {
                            alignment: self.alignment(&ty, name),
                            ty,
                            name: name.to_string(),
                            global,
                            section,
                            init: init_value,
                        })));
                    }
                }
            } else if let Some(node) = sym_as_node(symtab, sym) {
                let mut ty = declared_type(arena, symtab, sym).unwrap();

                // An array which is never given a length has one element.
                if let TypeKind::Array(0) = ty.kind {
                    ty = array_type(&as_base_type(&ty), 1);
                }

                if let AstKind::Variable { .. } = &arena[node].kind {
                    let global =
                        !matches!(storage_class, Some(StorageClass::Static));

                    let zero = self.alloc(Tac::Operand(Operand::Integer {
                        ty: ty.clone(),
                        value: 0,
                    }));
                    let scalar_init = self.alloc(Tac::Object(
                        Object::StaticInit(ty.clone(), zero),
                    ));

                    let init_list: Vec<TacId> = vec![scalar_init];

                    let list = self
                        .alloc(Tac::Object(Object::StaticInitList(init_list)));
                    let data = self.alloc(Tac::Object(Object::Data {
                        alignment: self.alignment(&ty, name),
                        ty,
                        name: name.to_string(),
                        global,
                        section,
                        init: list,
                    }));

                    return Some(data);
                }
            }
        }

        None
    }

    // One can refer to others, which are then done as well.
    fn emit_literals(&mut self, arena: &AstArena) -> Vec<TacId> {
        let mut code = vec![];
        let mut done = HashSet::new();

        while let Some(id) = self.literals.pop() {
            if !done.insert(id.0) {
                continue;
            }
            let AstKind::CompoundLiteral { init, .. } = arena[id].kind else {
                unreachable!()
            };
            let name = Self::literal_name(id);
            let ty = arena[id].ty.clone();
            let value = self.static_init(arena, &ty, init);
            code.push(self.alloc(Tac::Object(Object::Data {
                alignment: self.alignment(&ty, &name),
                ty,
                name,
                global: false,
                section: Section::Data,
                init: value,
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
            .map(|(bytes, idx)| {
                let ty = array_type(&char_type(), bytes.len() + 1);
                let value = self.alloc(Tac::Operand(Operand::Str(bytes)));
                let init = self
                    .alloc(Tac::Object(Object::StaticInit(ty.clone(), value)));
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

    fn symbols(
        &mut self,
        arena: &AstArena,
        symtab: &SymTab,
        scope: ScopeId,
    ) -> Vec<TacId> {
        assert!(!symtab.has_parent(scope));
        let mut code = vec![];

        let defs = symtab.defs();
        for &def in &defs {
            if has_static_storage_duration(symtab, def) {
                let name = symtab[def].name.clone();
                if let Some(tac) = self.symbol(arena, symtab, def, &name) {
                    code.push(tac);
                }
            }
        }

        code.extend(self.emit_literals(arena));
        code.extend(self.emit_str_consts());

        code
    }

    fn static_bytes(&mut self, bytes: &[u8]) -> Vec<TacId> {
        let ty = unsigned_char_type();
        bytes
            .iter()
            .map(|byte| {
                let value = self.integer(&ty, *byte as u64);
                self.alloc(Tac::Object(Object::StaticInit(ty.clone(), value)))
            })
            .collect()
    }

    fn static_integer(&self, init: TacId) -> u64 {
        if let Tac::Object(Object::StaticInit(_, value)) = &self.arena[init.0]
            && let Tac::Operand(Operand::Integer { value, .. }) =
                &self.arena[value.0]
        {
            *value
        } else {
            unreachable!()
        }
    }

    fn static_zeros(&mut self, size: usize) -> Option<TacId> {
        if size == 0 {
            return None;
        }

        let ty = array_type(&char_type(), size);
        let zero = self.alloc(Tac::Operand(Operand::Integer {
            ty: ty.clone(),
            value: 0,
        }));

        Some(self.alloc(Tac::Object(Object::StaticInit(ty, zero))))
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

    fn static_init(
        &mut self,
        arena: &AstArena,
        ty: &TypeRef,
        init: AstId,
    ) -> TacId {
        let mut init_list: Vec<TacId> = Vec::new();
        let operand;
        let integer = |value: u64| Operand::Integer {
            ty: ty.clone(),
            value,
        };

        match &arena[init].kind {
            AstKind::CompoundInitialiser(ci) => {
                let mut list: Vec<TacId> = Vec::new();
                let mut pos = 0;
                // The bytes of the bit-fields since the last other member.
                let mut bytes: Vec<u8> = Vec::new();

                for elem in &ci.initialisers {
                    let (elem_ty, elem_off, bits) =
                        Self::init_elem_layout(ty, elem.index);
                    let elem_init =
                        self.static_init(arena, &elem_ty, elem.value);
                    let Tac::Object(Object::StaticInitList(items)) =
                        self.arena[elem_init.0].clone()
                    else {
                        unreachable!()
                    };

                    if let Some(bits) = bits {
                        let value = self.static_integer(items[0]);
                        set_bits(&mut bytes, pos * 8, bits, value);
                    } else {
                        pos += bytes.len();
                        list.extend(self.static_bytes(&bytes));
                        bytes.clear();

                        list.extend(self.static_zeros(elem_off - pos));
                        list.extend(items);
                        pos = elem_off + size_of(&elem_ty);
                    }
                }

                pos += bytes.len();
                list.extend(self.static_bytes(&bytes));
                list.extend(self.static_zeros(size_of(ty) - pos));

                return self.alloc(Tac::Object(Object::StaticInitList(list)));
            }
            AstKind::Initialiser {
                type_spec: _,
                value: Some(expr),
            } => {
                return self.static_init(arena, ty, *expr);
            }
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

                if let Some(base) = self.address_base(arena, address.base) {
                    let operand =
                        self.alloc(Tac::Operand(Operand::SubObject {
                            base,
                            off: address.offset as usize,
                        }));
                    init_list.push(self.alloc(Tac::Object(
                        Object::StaticInit(ty.clone(), operand),
                    )));
                    return self
                        .alloc(Tac::Object(Object::StaticInitList(init_list)));
                }

                operand = integer(address.offset as u64);
            }
            AstKind::ConstString(bytes) => {
                let string =
                    self.alloc(Tac::Operand(Operand::Str(bytes.clone())));
                init_list.push(self.alloc(Tac::Object(Object::StaticInit(
                    ty.clone(),
                    string,
                ))));
                return self
                    .alloc(Tac::Object(Object::StaticInitList(init_list)));
            }
            kind => {
                // Pointers don't have constants of their own.
                let kind =
                    convert_const(kind, ty).unwrap_or_else(|| kind.clone());
                operand = match kind {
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
                };
            }
        }

        let value_operand = self.alloc(Tac::Operand(operand));
        let scalar_init = self
            .alloc(Tac::Object(Object::StaticInit(ty.clone(), value_operand)));

        init_list.push(scalar_init);

        self.alloc(Tac::Object(Object::StaticInitList(init_list)))
    }
}

// The size of the next aligned part of the bytes which a bit-field is in.
fn bit_field_unit(pos: usize, last: usize, max: usize) -> usize {
    [8, 4, 2, 1]
        .into_iter()
        .find(|size| *size <= max && pos % size == 0 && pos + size <= last)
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
