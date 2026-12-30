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

use super::calls::VarArgs;
use super::fixup::fixup;
use super::frame::find_frame_from_rsp;
use super::mir::Register::*;
use super::mir::*;
use super::regalloc::allocate;
use super::reloads::reuse_reloads;
use crate::abi::STACK_ALIGNMENT;
use crate::air::optimise::Optimisations;
use crate::air::ssa;
use crate::air::{
    self, Air, AirArena, AirId, AirStage, AtomicOp, MemoryOrder, UnaryOp,
};
use crate::ast::BinaryOp;
use crate::debug::{DebugInfo, Line, Storage};
use crate::mir::addressing::{Variables, pseudo_name, uses_va_start};
use crate::mir::data::{Init, Tables};
use crate::mir::lower::Lower;
use crate::mir::switches::{self, Step, new_label};
use crate::target::Output;
use crate::types::{
    TypeRef, fits_in_register, has_variable_size, is_fp_type, is_function_type,
    is_long_double_type, is_scalar_type, is_signed, long_type, pointer_type,
    size_of,
};

// What the flags have to be for a comparison to be true.
pub enum Cond {
    Code(CondCode),
    // Floating point equality also depends on whether either is a NaN.
    FpEqual,
    FpNotEqual,
}

impl Cond {
    fn negated(self) -> Self {
        match self {
            Self::Code(code) => Self::Code(code.negated()),
            Self::FpEqual => Self::FpNotEqual,
            Self::FpNotEqual => Self::FpEqual,
        }
    }
}

// What's kept while generating a function.
#[derive(Default)]
pub struct FunctionState {
    places: HashMap<String, OperandId>,
    variables: Variables,
    // What the foldable variables point at, once they've been set.
    pointees: HashMap<String, OperandId>,
    pub var_args: Option<VarArgs>,
    // Where to put a result which is returned in memory.
    pub return_ptr: Option<OperandId>,
    // Places in memory for passing values to and from the x87 stack, and for
    // part of an eightbyte.
    fpu_slot: Option<OperandId>,
    pub eightbyte_slot: Option<OperandId>,
}

pub struct MirGenerator<'a> {
    pub air: &'a AirArena,
    // The function being made.
    pub func: Function,
    pub state: FunctionState,
    pub next_label: usize,
    tables: Tables,
    debug: Option<DebugInfo>,
    options: &'a Optimisations,
    output: Output,
    // What's defined in this file, and can't be replaced from outside of it.
    own_symbols: HashSet<&'a str>,
}

impl MirGenerator<'_> {
    pub fn emit(&mut self, op: Op) {
        self.func.code.push(Inst::Op(op));
    }

    pub fn size(&self, operand: OperandId) -> usize {
        self.func.operands.size(operand)
    }

    pub fn imm(&mut self, value: u64, size: usize) -> OperandId {
        self.func.operands.imm(value, size)
    }

    pub fn reg(&mut self, reg: Register, size: usize) -> OperandId {
        self.func.operands.reg(reg, size)
    }

    pub fn mem(&mut self, base: OperandId, off: i32, size: usize) -> OperandId {
        self.func.operands.mem(base, off, size)
    }

    pub fn emit_unary(&mut self, op: Unary, operand: OperandId) {
        self.emit(Op::Unary(op, operand));
    }

    pub fn emit_binary(&mut self, op: Binary, src: OperandId, dst: OperandId) {
        self.emit(Op::Binary(op, src, dst));
    }

    pub fn emit_binary_imm(&mut self, op: Binary, value: u64, dst: OperandId) {
        let value = self.imm(value, self.size(dst));
        self.emit_binary(op, value, dst);
    }

    // Puts the address of something in a register.
    pub fn address_of(&mut self, object: OperandId) -> OperandId {
        let address = self.pseudo(8, false);
        self.emit_binary(Binary::Lea, object, address);
        address
    }

    pub fn pseudo(&mut self, size: usize, is_fp: bool) -> OperandId {
        self.func.pseudos.push(Pseudo { size, is_fp });
        let id = self.func.pseudos.len() - 1;
        self.func.operands.add(Operand::Pseudo(id), size)
    }

    // Refers to the low bytes of an operand.
    pub fn low_bytes(&mut self, operand: OperandId, size: usize) -> OperandId {
        if self.size(operand) == size {
            return operand;
        }
        match self.func.operands[operand].clone() {
            Operand::Imm(value) => self.imm(value, size),
            op => self.func.operands.add(op, size),
        }
    }

    pub fn mov(&mut self, src: OperandId, dst: OperandId) {
        let size = self.size(dst);
        if self.size(src) < size {
            self.zero_extend(src, dst);
        } else {
            let src = self.low_bytes(src, size);
            self.emit_binary(Binary::Mov, src, dst);
        }
    }

    pub fn mov_scalar(&mut self, is_fp: bool, src: OperandId, dst: OperandId) {
        if is_fp {
            self.emit_binary(Binary::MovFp, src, dst);
        } else {
            self.mov(src, dst);
        }
    }

    pub fn zero_extend(&mut self, src: OperandId, dst: OperandId) {
        let size = self.size(dst);
        let src_size = self.size(src);

        if let Operand::Imm(value) = self.func.operands[src] {
            let value = value & (!0 >> (64 - src_size * 8));
            let imm = self.imm(value, size);
            self.emit_binary(Binary::Mov, imm, dst);
        } else {
            self.emit_binary(Binary::Movzx, src, dst);
        }
    }

    fn sign_extend(&mut self, src: OperandId, dst: OperandId) {
        let size = self.size(dst);

        if let Operand::Imm(value) = self.func.operands[src] {
            let imm = self.imm(value, size);
            self.emit_binary(Binary::Mov, imm, dst);
        } else {
            self.emit_binary(Binary::Movsx, src, dst);
        }
    }

    // Puts a pointer somewhere it can be dereferenced from.
    pub fn address_in_reg(&mut self, ptr: OperandId) -> OperandId {
        if let Operand::Pseudo(_) = self.func.operands[ptr] {
            return ptr;
        }

        let reg = self.pseudo(8, false);
        self.mov(ptr, reg);
        reg
    }

    fn pointee(&mut self, ptr: AirId, size: usize) -> OperandId {
        if let Some(pointee) = pseudo_name(self.air, ptr)
            .and_then(|name| self.state.pointees.get(name))
        {
            return self.low_bytes(*pointee, size);
        }

        let ptr = self.operand(ptr);
        let base = self.address_in_reg(ptr);
        self.mem(base, 0, size)
    }

    // Points a variable at something in memory.
    fn set_pointee(&mut self, ptr: AirId, pointee: OperandId) {
        if let Some(name) = pseudo_name(self.air, ptr)
            && self.state.variables.foldable.contains(name)
        {
            self.state.pointees.insert(name.to_string(), pointee);
            return;
        }

        let ptr = self.operand(ptr);
        // The frame isn't always in rbp, so its address is found with lea.
        if let Operand::Mem(base, 0) = self.func.operands[pointee]
            && !self.func.operands.is_frame(base)
        {
            self.mov(base, ptr);
        } else {
            self.emit_binary(Binary::Lea, pointee, ptr);
        }
    }

    pub fn stack_slot(&mut self, size: usize, align: usize) -> OperandId {
        self.func.stack = (self.func.stack + size).next_multiple_of(align);
        let rbp = self.func.operands.frame();
        let off = -(self.func.stack as i32);
        self.mem(rbp, off, size)
    }

    fn variable(
        &mut self,
        ty: &TypeRef,
        name: &str,
        alignment: usize,
    ) -> OperandId {
        if let Some(var) = self.state.places.get(name) {
            return *var;
        }

        let size = size_of(ty);
        let is_in_reg = fits_in_register(ty)
            && !self.state.variables.aliased.contains(name);
        let var = if is_in_reg {
            self.pseudo(size, is_fp_type(ty))
        } else {
            let stack_align = STACK_ALIGNMENT;
            let align = if size >= stack_align { stack_align } else { 1 };
            self.stack_slot(size, align.max(alignment))
        };

        self.state.places.insert(name.to_string(), var);
        var
    }

    // The linker turns the offset into a constant if it can.
    fn thread_local(&mut self, name: String, size: usize) -> OperandId {
        let [base, index] =
            [Operand::ThreadPointer, Operand::ThreadOffset(name)].map(|op| {
                let value = self.func.operands.add(op, 8);
                self.address_in_reg(value)
            });

        let variable = Operand::Idx {
            base,
            index,
            scale: 1,
            off: 0,
        };
        self.func.operands.add(variable, size)
    }

    // Refers to a function or variable. If it's outside of the program, or could be
    // replaced by one which is, the dynamic linker has to say where it is.
    fn symbol(&mut self, ty: &TypeRef, name: &str) -> OperandId {
        // A program is given its own copy of a library's variable, but a function
        // has to have the same address everywhere.
        let is_direct = self.own_symbols.contains(name)
            || (self.output == Output::Program && !is_function_type(ty));
        let size = size_of(ty);
        if is_direct {
            return self.direct_symbol(name, size);
        }
        let address = Operand::SymAddress(name.to_string());
        let address = self.func.operands.add(address, 8);
        let base = self.address_in_reg(address);
        self.mem(base, 0, size)
    }

    // The linker can deal with calls by itself, so they always use this.
    pub fn direct_symbol(&mut self, name: &str, size: usize) -> OperandId {
        self.func
            .operands
            .add(Operand::Sym(name.to_string(), 0), size)
    }

    fn const_operand(&mut self, value: Init) -> OperandId {
        let size = value.size();
        let name = self.tables.add_const(value);
        self.func.operands.add(Operand::Sym(name, 0), size)
    }

    pub fn operand(&mut self, id: AirId) -> OperandId {
        let Air::Operand(operand) = &self.air[id] else {
            unreachable!()
        };
        match operand {
            air::Operand::Integer { ty, value } => {
                self.imm(*value, size_of(ty))
            }
            air::Operand::Pseudo {
                ty,
                name,
                alignment,
            } => self.variable(ty, name, *alignment),
            air::Operand::ThreadLocal(ty, name) => {
                self.thread_local(name.clone(), size_of(ty))
            }
            air::Operand::Sym(ty, name) => self.symbol(ty, name),
            _ => self.const_operand(Init::number(operand).unwrap()),
        }
    }

    fn operands<const N: usize>(&mut self, ids: [AirId; N]) -> [OperandId; N] {
        ids.map(|id| self.operand(id))
    }

    pub fn fpu_slot(&mut self, off: usize, size: usize) -> OperandId {
        if self.state.fpu_slot.is_none() {
            self.state.fpu_slot = Some(self.stack_slot(16, 8));
        }
        self.part_of(self.state.fpu_slot.unwrap(), off, size)
    }

    fn fpu(&mut self, op: FpuOp) {
        self.emit(Op::Fpu(op));
    }

    fn fp_to_fp(&mut self, src: AirId, dst: AirId) {
        let [v0, v1] = self.operands([src, dst]);
        if !self.is_long_double(src) && !self.is_long_double(dst) {
            self.emit_binary(Binary::CvtFpToFp, v0, v1);
            return;
        }

        let v0 = self.in_memory(v0, true);
        self.emit_unary(Unary::Fld, v0);

        let dst_size = self.size(v1);
        if self.func.operands.is_memory(v1) {
            self.emit_unary(Unary::Fstp, v1);
        } else {
            let slot = self.fpu_slot(0, dst_size);
            self.emit_unary(Unary::Fstp, slot);
            self.mov_scalar(true, slot, v1);
        }
    }

    fn in_memory(&mut self, value: OperandId, is_fp: bool) -> OperandId {
        if self.func.operands.is_memory(value) {
            return value;
        }

        let slot = self.fpu_slot(0, self.size(value));
        self.mov_scalar(is_fp, value, slot);
        slot
    }

    // Values are rounded to the nearest integer when storing them, unless the
    // control word says otherwise.
    fn long_double_to_int(
        &mut self,
        src: OperandId,
        dst: OperandId,
        size: usize,
    ) {
        let slot = self.fpu_slot(0, size);
        let old_control = self.fpu_slot(8, 2);
        let new_control = self.fpu_slot(10, 2);
        let control = self.pseudo(2, false);

        self.emit_unary(Unary::Fnstcw, old_control);
        self.mov(old_control, control);
        self.emit_binary_imm(Binary::Or, 0xc00, control);
        self.mov(control, new_control);

        self.emit_unary(Unary::Fld, src);
        self.emit_unary(Unary::Fldcw, new_control);
        self.emit_unary(Unary::Fistp, slot);
        self.emit_unary(Unary::Fldcw, old_control);
        self.mov(slot, dst);
    }

    fn int_to_long_double(
        &mut self,
        src: OperandId,
        dst: OperandId,
        signed: bool,
    ) {
        let size = self.size(src);
        let slot = self.in_memory(src, false);
        self.emit_unary(Unary::Fild, slot);

        // It was read as a signed integer.
        if !signed && size == 8 {
            let end = new_label(&mut self.next_label);
            self.cmp_imm(0, src);
            self.jcc(CondCode::GreaterOrEq, end);
            let bias = air::Operand::Float(2f32.powi(64));
            let bias = self.const_operand(Init::number(&bias).unwrap());
            self.emit_unary(Unary::Fld, bias);
            self.fpu(FpuOp::Add);
            self.emit_label(end);
        }

        self.emit_unary(Unary::Fstp, dst);
    }

    // Sets the flags by comparing the left operand with the right one.
    fn cmp_fp(&mut self, ty: &TypeRef, lhs: OperandId, rhs: OperandId) {
        if is_long_double_type(ty) {
            self.emit_unary(Unary::Fld, rhs);
            self.emit_unary(Unary::Fld, lhs);
            self.fpu(FpuOp::Cmp);
        } else {
            self.emit_binary(Binary::CmpFp, rhs, lhs);
        }
    }

    fn fp_binary(&mut self, op: BinaryOp, lhs: AirId, rhs: AirId, dst: AirId) {
        let [v0, v1, v2] = self.operands([lhs, rhs, dst]);

        if self.is_long_double(dst) {
            self.emit_unary(Unary::Fld, v0);
            self.emit_unary(Unary::Fld, v1);
            self.fpu(match op {
                BinaryOp::Add => FpuOp::Add,
                BinaryOp::Subtract => FpuOp::Sub,
                BinaryOp::Multiply => FpuOp::Mul,
                BinaryOp::Divide => FpuOp::Div,
                _ => unreachable!(),
            });
            self.emit_unary(Unary::Fstp, v2);
            return;
        }

        debug_assert!(v1 != v2 || v0 == v2);
        self.emit_binary(Binary::MovFp, v0, v2);
        let op = match op {
            BinaryOp::Add => Binary::AddFp,
            BinaryOp::Subtract => Binary::SubFp,
            BinaryOp::Multiply => Binary::MulFp,
            BinaryOp::Divide => Binary::DivFp,
            BinaryOp::Xor => Binary::XorFp,
            _ => unreachable!(),
        };
        self.emit_binary(op, v1, v2);
    }

    fn int_binary(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: AirId,
        rhs: AirId,
        dst: AirId,
    ) {
        let op = match op {
            BinaryOp::Add => Binary::Add,
            BinaryOp::Subtract => Binary::Sub,
            // The low half of a product doesn't depend on the signs.
            BinaryOp::Multiply => Binary::Imul,
            BinaryOp::And => Binary::And,
            BinaryOp::Or => Binary::Or,
            BinaryOp::Xor => Binary::Xor,
            BinaryOp::LeftShift => Binary::Shl,
            BinaryOp::RightShift if is_signed(ty) => Binary::Sar,
            BinaryOp::RightShift => Binary::Shr,
            BinaryOp::Divide => {
                return self.divide(ty, lhs, rhs, dst, Rax);
            }
            BinaryOp::Modulo => {
                return self.divide(ty, lhs, rhs, dst, Rdx);
            }
            BinaryOp::MultiplyHigh => {
                return self.multiply_high(ty, lhs, rhs, dst);
            }
            _ => unreachable!(),
        };
        let [v0, v1, v2] = self.operands([lhs, rhs, dst]);
        debug_assert!(v1 != v2 || v0 == v2);
        let size = self.size(v2);
        self.mov(v0, v2);

        let is_shift = matches!(op, Binary::Shl | Binary::Shr | Binary::Sar);
        let v1 = match self.func.operands[v1] {
            Operand::Imm(count) if is_shift => {
                let count = count & (size.max(4) as u64 * 8 - 1);
                self.imm(count, 1)
            }
            _ if is_shift => {
                let cl = self.reg(Rcx, 1);
                self.mov(v1, cl);
                cl
            }
            _ => self.low_bytes(v1, size),
        };
        self.emit_binary(op, v1, v2);
    }

    fn unary(&mut self, op: UnaryOp, src: AirId, dst: AirId) {
        match op {
            UnaryOp::FpToFp => return self.fp_to_fp(src, dst),
            UnaryOp::IntToFp => return self.int_to_fp(src, dst),
            _ => {}
        }

        let [v0, v1] = self.operands([src, dst]);
        let size = self.size(v1);

        match op {
            UnaryOp::Complement => {
                self.mov(v0, v1);
                self.emit_unary(Unary::Not, v1);
            }
            UnaryOp::Negate if self.is_long_double(dst) => {
                self.emit_unary(Unary::Fld, v0);
                self.fpu(FpuOp::Neg);
                self.emit_unary(Unary::Fstp, v1);
            }
            UnaryOp::Negate => {
                self.mov(v0, v1);
                self.emit_unary(Unary::Neg, v1);
            }
            UnaryOp::Truncate | UnaryOp::ZeroExt => self.mov(v0, v1),
            UnaryOp::SignExt => self.sign_extend(v0, v1),
            UnaryOp::FpToInt if self.is_long_double(src) => {
                self.long_double_to_int(v0, v1, size)
            }
            UnaryOp::FpToInt => self.emit_binary(Binary::CvtFpToInt, v0, v1),
            _ => unreachable!(),
        }
    }

    fn divide(
        &mut self,
        ty: &TypeRef,
        lhs: AirId,
        rhs: AirId,
        dst: AirId,
        result: Register,
    ) {
        let size = size_of(ty);
        let [v0, v1] = self.operands([lhs, rhs]);
        let v1 = self.low_bytes(v1, size);
        let v2 = self.operand(dst);

        let rax = self.reg(Rax, size);
        self.mov(v0, rax);

        if is_signed(ty) {
            self.emit(Op::Cqo(size));
            self.emit_unary(Unary::Idiv, v1);
        } else {
            let edx = self.reg(Rdx, 4);
            self.emit_binary(Binary::Xor, edx, edx);
            self.emit_unary(Unary::Div, v1);
        }

        let v3 = self.reg(result, size);
        self.mov(v3, v2);
    }

    fn multiply_high(
        &mut self,
        ty: &TypeRef,
        lhs: AirId,
        rhs: AirId,
        dst: AirId,
    ) {
        let [v0, v1, v2] = self.operands([lhs, rhs, dst]);
        let rax = self.reg(Rax, 8);
        let rdx = self.reg(Rdx, 8);
        let op = if is_signed(ty) {
            Unary::ImulHigh
        } else {
            Unary::MulHigh
        };

        self.mov(v0, rax);
        self.emit_unary(op, v1);
        self.mov(rdx, v2);
    }

    fn add_ptr(&mut self, lhs: AirId, rhs: AirId, scale: usize, dst: AirId) {
        let object = self.pointee(lhs, 8);
        let index = self.operand(rhs);

        if let Operand::Imm(index) = self.func.operands[index]
            && let Some(off) = (index as i64).checked_mul(scale as i64)
            && let Some(elem) = self.displaced(object, off, 8)
        {
            self.set_pointee(dst, elem);
            return;
        }

        // Only something with neither an index nor a name can be given one.
        let (base, off) = match self.func.operands[object] {
            Operand::Mem(base, off) => (base, off),
            _ => (self.address_of(object), 0),
        };
        let (index, scale) = if matches!(scale, 1 | 2 | 4 | 8) {
            (self.address_in_reg(index), scale)
        } else {
            let scaled = self.pseudo(8, false);
            self.mov(index, scaled);
            if scale.is_power_of_two() {
                let count = self.imm(scale.ilog2() as u64, 1);
                self.emit_binary(Binary::Shl, count, scaled);
            } else {
                self.emit_binary_imm(Binary::Imul, scale as u64, scaled);
            }
            (scaled, 1)
        };

        let elem = Operand::Idx {
            base,
            index,
            scale,
            off,
        };
        let elem = self.func.operands.add(elem, 8);
        self.set_pointee(dst, elem);
    }

    fn setcc(&mut self, cond: CondCode, dst: OperandId) {
        let dst = self.low_bytes(dst, 1);
        self.emit(Op::Setcc(cond, dst));
    }

    // Stores whether a condition holds, without changing the flags.
    fn store_code(&mut self, code: CondCode, dst: OperandId) {
        let zero = self.imm(0, self.size(dst));
        self.mov(zero, dst);
        self.setcc(code, dst);
    }

    fn store_cond(&mut self, cond: Cond, dst: OperandId) {
        match cond {
            Cond::Code(code) => self.store_code(code, dst),
            Cond::FpEqual => self.store_fp_cond(
                CondCode::Eq,
                CondCode::NoParity,
                Binary::And,
                dst,
            ),
            Cond::FpNotEqual => self.store_fp_cond(
                CondCode::NotEq,
                CondCode::Parity,
                Binary::Or,
                dst,
            ),
        }
    }

    // The parity flag says whether either of what was compared is a NaN.
    fn store_fp_cond(
        &mut self,
        code: CondCode,
        parity_code: CondCode,
        combine: Binary,
        dst: OperandId,
    ) {
        let parity = self.pseudo(1, false);
        let low = self.low_bytes(dst, 1);
        self.store_code(code, dst);
        self.setcc(parity_code, parity);
        self.emit_binary(combine, parity, low);
    }

    pub fn jcc(&mut self, cond: CondCode, label: usize) {
        self.emit(Op::Jcc(cond, label));
    }

    fn cmp(&mut self, src: OperandId, dst: OperandId) {
        let size = self.size(dst);
        let src = self.low_bytes(src, size);
        self.emit_binary(Binary::Cmp, src, dst);
    }

    pub fn cmp_imm(&mut self, value: u64, operand: OperandId) {
        let value = self.imm(value, self.size(operand));
        self.cmp(value, operand);
    }

    fn switch(
        &mut self,
        ty: &TypeRef,
        expr: AirId,
        cases: &[(u64, AirId)],
        default: AirId,
    ) {
        let value = self.operand(expr);
        let steps = switches::plan(
            self.air,
            ty,
            cases,
            default,
            true,
            &mut self.next_label,
        );

        for step in steps {
            match step {
                Step::IfEqual(case, label) => {
                    self.cmp_imm(case, value);
                    self.jcc(CondCode::Eq, label);
                }
                Step::IfAtLeast(case, label) => {
                    self.cmp_imm(case, value);
                    let cond = if is_signed(ty) {
                        CondCode::GreaterOrEq
                    } else {
                        CondCode::AboveOrEq
                    };
                    self.jcc(cond, label);
                }
                Step::Table(first, labels, next) => {
                    self.jump_table(value, first, labels, next)
                }
                Step::Jump(label) => self.emit(Op::Jmp(label)),
                Step::Label(label) => self.emit_label(label),
            }
        }
    }

    // Jumps to the next label if the value is outside of the table.
    fn jump_table(
        &mut self,
        value: OperandId,
        first: u64,
        mut labels: Vec<usize>,
        next: usize,
    ) {
        // Those below the first will be too big once it's been subtracted.
        let size = self.size(value);
        let offset = self.pseudo(size, false);
        self.mov(value, offset);
        if first != 0 {
            self.emit_binary_imm(Binary::Sub, first, offset);
        }
        self.cmp_imm(labels.len() as u64 - 1, offset);
        self.jcc(CondCode::Above, next);

        let inits = labels.iter().copied().map(Init::LabelOffset).collect();
        let name = self.tables.add_jumps(inits);
        let table = self.func.operands.add(Operand::Sym(name, 0), 8);
        let base = self.address_of(table);
        let index = self.pseudo(8, false);
        self.mov(offset, index);
        let entry = Operand::Idx {
            base,
            index,
            scale: 4,
            off: 0,
        };
        let entry = self.func.operands.add(entry, 4);
        let target = self.pseudo(8, false);
        self.sign_extend(entry, target);
        self.emit_binary(Binary::Add, base, target);

        labels.sort();
        labels.dedup();
        self.emit(Op::JmpIndirect(target, labels));
    }

    // Refers to what's some distance from an object in memory, unless that's
    // too far for an instruction.
    fn displaced(
        &mut self,
        object: OperandId,
        distance: i64,
        size: usize,
    ) -> Option<OperandId> {
        let mut operand = self.func.operands[object].clone();
        let (Operand::Mem(_, off)
        | Operand::Sym(_, off)
        | Operand::Idx { off, .. }) = &mut operand
        else {
            unreachable!()
        };

        *off = i32::try_from(distance.checked_add(*off as i64)?).ok()?;
        Some(self.func.operands.add(operand, size))
    }

    // Refers to part of an object in memory.
    pub fn part_of(
        &mut self,
        object: OperandId,
        off: usize,
        size: usize,
    ) -> OperandId {
        self.displaced(object, off as i64, size).unwrap()
    }

    // Copies exactly this many bytes, as what follows may not be accessible.
    pub fn copy_bytes(&mut self, src: OperandId, dst: OperandId, size: usize) {
        let mut pos = 0;

        while pos < size {
            let width = match size - pos {
                8.. => 8,
                4..8 => 4,
                _ => 1,
            };
            let v0 = self.part_of(src, pos, width);
            let v1 = self.part_of(dst, pos, width);
            self.mov(v0, v1);
            pos += width;
        }
    }

    pub fn copy(&mut self, ty: &TypeRef, src: OperandId, dst: OperandId) {
        if is_scalar_type(ty) && !is_long_double_type(ty) {
            self.mov_scalar(is_fp_type(ty), src, dst);
        } else {
            self.copy_bytes(src, dst, size_of(ty));
        }
    }

    fn int_to_fp(&mut self, src: AirId, dst: AirId) {
        let signed = is_signed(&self.operand_type(src));
        let mut v0 = self.operand(src);
        let v1 = self.operand(dst);

        if !signed && self.size(v0) < 8 {
            let wide = self.pseudo(8, false);
            self.zero_extend(v0, wide);
            v0 = wide;
        }

        if self.is_long_double(dst) {
            self.int_to_long_double(v0, v1, signed);
        } else {
            self.emit_binary(Binary::CvtIntToFp, v0, v1);
        }
    }

    // Returns where the old value of something in memory is.
    fn atomic(
        &mut self,
        op: AtomicOp,
        order: MemoryOrder,
        object: OperandId,
        value: Option<OperandId>,
        expected: Option<OperandId>,
    ) -> Option<OperandId> {
        let size = self.size(object);
        let rax = self.reg(Rax, size);
        let Some(value) = value else {
            return Some(object);
        };
        if op == AtomicOp::Store && order != MemoryOrder::SeqCst {
            self.mov(value, object);
            return None;
        }

        if let Some(expected) = expected {
            let rcx = self.reg(Rcx, size);
            self.mov(expected, rax);
            self.mov(value, rcx);
            self.emit(Op::Locked(Locked::CompareExchange, rcx, object));
            return Some(rax);
        }

        self.mov(value, rax);
        let op = if op == AtomicOp::Add {
            Locked::Add
        } else {
            Locked::Exchange
        };
        self.emit(Op::Locked(op, rax, object));
        Some(rax)
    }

    // Gives a place to every variable a debugger could ask about, even if it's
    // never used.
    fn place_variables(&mut self) {
        let Some(mut debug) = self.debug.take() else {
            return;
        };

        let mut function = debug
            .functions
            .iter_mut()
            .find(|f| f.name == self.func.name);
        for (length, offset) in function.iter_mut().flat_map(|f| &mut f.lengths)
        {
            self.state.variables.aliased.insert(length.clone());
            let place = self.variable(&long_type(false), length, 8);
            if let Operand::Mem(_, off) = self.func.operands[place] {
                *offset = Some(off);
            }
        }
        for variable in function.into_iter().flat_map(|f| &mut f.variables) {
            let Storage::Stack(offset) = &mut variable.storage else {
                continue;
            };
            self.state.variables.aliased.insert(variable.symbol.clone());
            // What's kept for one of these is a pointer to it.
            let ty = if has_variable_size(&variable.ty) {
                pointer_type(&variable.ty)
            } else {
                variable.ty.clone()
            };
            let place =
                self.variable(&ty, &variable.symbol, variable.alignment);
            let Operand::Mem(_, off) = self.func.operands[place] else {
                unreachable!()
            };
            *offset = Some(off);
        }

        self.debug = Some(debug);
    }
}

impl<'a> Lower<'a> for MirGenerator<'a> {
    type Function = Function;
    type Test = Cond;

    fn air(&self) -> &'a AirArena {
        self.air
    }

    fn tables(&mut self) -> &mut Tables {
        &mut self.tables
    }

    fn variables(&self) -> &Variables {
        &self.state.variables
    }

    fn emit_label(&mut self, label: usize) {
        self.func.code.push(Inst::Label(label));
    }

    fn emit_line(&mut self, line: Line) {
        self.func.code.push(Inst::Line(line));
    }

    fn is_zero(&mut self, src: AirId) -> Cond {
        let ty = self.operand_type(src);
        let operand = self.operand(src);

        if is_long_double_type(&ty) {
            self.emit_unary(Unary::Fld, operand);
            self.fpu(FpuOp::Zero);
            self.fpu(FpuOp::Cmp);
        } else if is_fp_type(&ty) {
            let size = size_of(&ty);
            let zero = self.pseudo(size, true);
            self.emit_binary(Binary::XorFp, zero, zero);
            self.emit_binary(Binary::CmpFp, operand, zero);
        } else {
            self.cmp_imm(0, operand);
            return Cond::Code(CondCode::Eq);
        }

        Cond::FpEqual
    }

    fn compare(
        &mut self,
        op: BinaryOp,
        ty: &TypeRef,
        lhs: AirId,
        rhs: AirId,
    ) -> Cond {
        let [v0, v1] = self.operands([lhs, rhs]);
        let is_fp = self.is_fp(lhs);
        let is_signed = is_signed(ty) && !is_fp;

        // With a NaN the flags are the same as for less than, so floating point
        // numbers are only ever tested for being greater.
        let (v0, v1, op) = match op {
            BinaryOp::Less if is_fp => (v1, v0, BinaryOp::Greater),
            BinaryOp::LessOrEq if is_fp => (v1, v0, BinaryOp::GreaterOrEq),
            _ => (v0, v1, op),
        };
        if is_fp {
            self.cmp_fp(&self.operand_type(lhs), v0, v1);
        } else {
            self.cmp(v1, v0);
        }

        Cond::Code(match op {
            BinaryOp::Equal if is_fp => return Cond::FpEqual,
            BinaryOp::NotEq if is_fp => return Cond::FpNotEqual,
            BinaryOp::Equal => CondCode::Eq,
            BinaryOp::NotEq => CondCode::NotEq,
            BinaryOp::Less if is_signed => CondCode::Less,
            BinaryOp::Less => CondCode::Below,
            BinaryOp::LessOrEq if is_signed => CondCode::LessOrEq,
            BinaryOp::LessOrEq => CondCode::BelowOrEq,
            BinaryOp::Greater if is_signed => CondCode::Greater,
            BinaryOp::Greater => CondCode::Above,
            BinaryOp::GreaterOrEq if is_signed => CondCode::GreaterOrEq,
            BinaryOp::GreaterOrEq => CondCode::AboveOrEq,
            _ => unreachable!(),
        })
    }

    fn jump_when(&mut self, cond: Cond, when: bool, label: AirId) {
        let label = self.label(label);
        match if when { cond } else { cond.negated() } {
            Cond::Code(code) => self.jcc(code, label),
            Cond::FpEqual => {
                let is_nan = new_label(&mut self.next_label);
                self.jcc(CondCode::Parity, is_nan);
                self.jcc(CondCode::Eq, label);
                self.emit_label(is_nan);
            }
            Cond::FpNotEqual => {
                self.jcc(CondCode::NotEq, label);
                self.jcc(CondCode::Parity, label);
            }
        }
    }

    fn op(&mut self, op: &air::Op) {
        match op {
            air::Op::Capability { .. } => {
                unreachable!("the target doesn't have capabilities")
            }
            _ if op.is_comparison() => {
                let cond = self.comparison(op);
                let v0 = self.operand(op.target().unwrap());
                self.store_cond(cond, v0);
            }
            air::Op::Unary { op, src, dst } => self.unary(*op, *src, *dst),
            air::Op::Binary {
                op, lhs, rhs, dst, ..
            } if self.is_fp(*dst) => self.fp_binary(*op, *lhs, *rhs, *dst),
            air::Op::Binary {
                op,
                ty,
                lhs,
                rhs,
                dst,
            } => self.int_binary(*op, ty, *lhs, *rhs, *dst),
            air::Op::AddPtr {
                lhs,
                rhs,
                scale,
                dst,
            } => self.add_ptr(*lhs, *rhs, *scale, *dst),
            air::Op::Copy { src, dst } => {
                let ty = self.operand_type(*dst);
                let [v0, v1] = self.operands([*src, *dst]);
                self.copy(&ty, v0, v1);
            }
            air::Op::CopyToOffset { ty, src, dst, off } => {
                let [v0, v1] = self.operands([*src, *dst]);
                let v2 = self.part_of(v1, *off, size_of(ty));
                self.copy(ty, v0, v2);
            }
            air::Op::CopyFromOffset { ty, src, off, dst } => {
                let v0 = self.operand(*src);
                let v1 = self.part_of(v0, *off, size_of(ty));
                let v2 = self.operand(*dst);
                self.copy(ty, v1, v2);
            }
            air::Op::Load { ty, src, dst } => {
                let v0 = self.pointee(*src, size_of(ty));
                let v1 = self.operand(*dst);
                self.copy(ty, v0, v1);
            }
            air::Op::Atomic {
                op,
                ty,
                ptr,
                value,
                expected,
                order,
                dst,
            } => {
                let size = size_of(ty);
                let v0 = self.pointee(*ptr, size);
                let v1 = value.map(|id| self.operand(id));
                let v2 = expected.map(|id| self.operand(id));
                let result = self.atomic(*op, *order, v0, v1, v2);
                if let (Some(result), Some(dst)) = (result, dst) {
                    let v3 = self.operand(*dst);
                    self.mov(result, v3);
                }
            }
            // Memory is already kept in every order but the strictest one.
            air::Op::Fence(order) => {
                if *order == MemoryOrder::SeqCst {
                    self.emit(Op::Fence);
                }
            }
            air::Op::VaStart { list } => self.va_start(*list),
            air::Op::VaArg { ty, list, dst } => self.va_arg(ty, *list, *dst),
            air::Op::Store { ty, src, dst } => {
                let v0 = self.operand(*src);
                let v1 = self.pointee(*dst, size_of(ty));
                self.copy(ty, v0, v1);
            }
            air::Op::GetStack { dst } => {
                let rsp = self.reg(Rsp, 8);
                let v0 = self.operand(*dst);
                self.mov(rsp, v0);
            }
            air::Op::SetStack { src } => {
                let rsp = self.reg(Rsp, 8);
                let v0 = self.operand(*src);
                self.mov(v0, rsp);
                self.func.moves_stack = true;
            }
            air::Op::GetAddr { src, dst, .. } => {
                let v0 = self.operand(*src);
                self.set_pointee(*dst, v0);
            }
            air::Op::Jump(label) => {
                let label = self.label(*label);
                self.emit(Op::Jmp(label));
            }
            air::Op::JumpIf { expr, when, label } => {
                let cond = self.is_zero(*expr);
                self.jump_when(cond, !when, *label);
            }
            air::Op::Switch {
                ty,
                expr,
                cases,
                default,
            } => self.switch(ty, *expr, cases, *default),
            air::Op::Call {
                ty,
                func,
                args,
                nr_named,
                dst,
            } => self.call(ty, *func, args, nr_named.is_some(), *dst),
            air::Op::Return(ty, value) => self.return_stmt(ty, *value),
            // These were removed before starting.
            air::Op::Select {
                op,
                ty,
                lhs,
                rhs,
                on_true,
                on_false,
                dst,
            } => {
                let Cond::Code(code) = self.compare(*op, ty, *lhs, *rhs) else {
                    unreachable!()
                };
                // Moves don't change the flags. The result could be in the same
                // place as either value, so isn't set until the end.
                let [v0, v1, v2] = self.operands([*on_true, *on_false, *dst]);
                let result = self.pseudo(self.size(v2), false);
                self.mov(v1, result);
                self.emit(Op::Cmov(code, v0, result));
                self.mov(result, v2);
            }
            air::Op::Phi { .. } => unreachable!(),
        }
    }

    fn function(&mut self, function: &air::Function) -> Function {
        let air::Function { params, body, .. } = function;
        self.state = FunctionState {
            variables: Variables::new(self.air, params, body),
            ..FunctionState::default()
        };
        self.func = Function {
            name: function.name.clone(),
            is_global: function.is_global,
            alignment: function.alignment.max(STACK_ALIGNMENT),
            ..Function::default()
        };
        self.place_variables();

        let is_variadic = uses_va_start(self.air, body);
        self.receive_params(&function.return_ty, params, is_variadic);
        self.body(body);

        let mut func = std::mem::take(&mut self.func);
        let has_cfi = self.debug.is_some();
        let may_free_rbp = self.options.free_frame_pointer && !has_cfi;
        allocate(&mut func, may_free_rbp);
        fixup(&mut func, has_cfi, self.options.omit_frame_pointer);
        if self.options.reuse_reloads {
            reuse_reloads(&mut func);
        }
        // This comes after reusing reloads, which follows the stack from rbp.
        if func.frame_from_rsp {
            find_frame_from_rsp(&mut func);
        }
        func
    }
}

fn own_symbols(air: &AirArena, output: Output) -> HashSet<&str> {
    air.top_level
        .iter()
        .filter_map(|id| match &air[*id] {
            Air::Object(air::Object::Function(function)) => {
                Some((&function.name, function.is_global))
            }
            Air::Object(air::Object::Data(data)) => {
                Some((&data.name, data.is_global))
            }
            _ => None,
        })
        .filter(|(_, is_global)| !(*is_global && output.is_replaceable()))
        .map(|(name, _)| name.as_str())
        .collect()
}

pub fn lower(
    mut stage: AirStage,
    options: &Optimisations,
    output: Output,
) -> Program {
    ssa::remove_phis(&mut stage);
    let mut generator = MirGenerator {
        air: &stage.air,
        func: Function::default(),
        state: FunctionState::default(),
        next_label: stage.air.next_label,
        tables: Tables::default(),
        debug: stage.debug,
        options,
        output,
        own_symbols: own_symbols(&stage.air, output),
    };
    Program {
        objects: generator.objects(),
        debug: generator.debug,
    }
}
