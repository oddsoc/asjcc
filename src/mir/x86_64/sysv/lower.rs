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

use super::fixup::fixup;
use super::mir::*;
use super::regalloc::allocate;
use crate::abi::{STACK_ALIGNMENT, abi};
use crate::air::ssa;
use crate::air::tac::{
    self, AirStage, AtomicOp, MemoryOrder, Tac, TacArena, TacId, UnaryOp,
};
use crate::ast::BinaryOp;
use crate::debug::{DebugInfo, Storage};
use crate::mir::addressing::{
    Variables, as_compare_and_jump, pseudo_name, uses_va_start,
};
use crate::mir::data::{Data, Init, Object, Tables};
use crate::mir::switches::{Step, Switch, new_label};
use crate::types::{
    TypeKind, TypeRef, alignment_of, as_base_type, fits_in_register,
    has_variable_size, is_complex_type, is_fp_type, is_function_type,
    is_in_parts, is_long_double_type, is_scalar_type, is_signed, long_type,
    pointer_type, size_of,
};

// What the flags have to be for a comparison to be true.
enum Cond {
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

// Where the register arguments of a variadic function are saved. Each vector
// register is given 16 bytes.
const GP_SAVE_SIZE: usize = 6 * 8;
const REG_SAVE_SIZE: usize = GP_SAVE_SIZE + 8 * 16;

// What va_start needs to know about the function it's used in.
struct VarArgs {
    reg_save_area: OperandId,
    gp_offset: usize,
    fp_offset: usize,
    // Where the extra arguments start in those on the stack.
    stack_offset: usize,
}

const GP_ARG_REGS: [Register; 6] = [
    Register::Rdi,
    Register::Rsi,
    Register::Rdx,
    Register::Rcx,
    Register::R8,
    Register::R9,
];

const FP_ARG_REGS: [Register; 8] = [
    Register::Xmm0,
    Register::Xmm1,
    Register::Xmm2,
    Register::Xmm3,
    Register::Xmm4,
    Register::Xmm5,
    Register::Xmm6,
    Register::Xmm7,
];

#[derive(Debug, PartialEq, Clone, Copy)]
enum Class {
    Integer,
    Sse,
    // Part of a long double. It's returned in an x87 register, but is only ever
    // passed in memory.
    X87,
    // Nothing in it is part of the value.
    Padding,
}

struct ArgLocs {
    // The register, the argument, and which eightbyte of it goes there.
    regs: Vec<(Register, TacId, usize)>,
    stack: Vec<TacId>,
}

// What's kept while generating a function.
#[derive(Default)]
struct FunctionState {
    places: HashMap<String, OperandId>,
    variables: Variables,
    // What the foldable variables point at, once they've been set.
    pointees: HashMap<String, OperandId>,
    var_args: Option<VarArgs>,
    // Where to put a result which is returned in memory.
    return_ptr: Option<OperandId>,
    // Places in memory for passing values to and from the x87 stack, and for
    // part of an eightbyte.
    fpu_slot: Option<OperandId>,
    eightbyte_slot: Option<OperandId>,
    stack_top: i32,
    moves_stack: bool,
    frame_alignment: usize,
    pseudos: Vec<Pseudo>,
    code: Vec<Inst>,
}

struct MirGenerator<'a> {
    tac: &'a TacArena,
    function: FunctionState,
    operands: Operands,
    objects: Vec<Object<Function>>,
    next_label: usize,
    tables: Tables,
    debug: Option<DebugInfo>,
}

impl MirGenerator<'_> {
    fn emit(&mut self, op: Op) {
        self.function.code.push(Inst::Op(op));
    }

    fn emit_label(&mut self, label: usize) {
        self.function.code.push(Inst::Label(label));
    }

    fn emit_unary(&mut self, op: Unary, operand: OperandId) {
        self.emit(Op::Unary(op, operand));
    }

    fn emit_binary(&mut self, op: Binary, src: OperandId, dst: OperandId) {
        self.emit(Op::Binary(op, src, dst));
    }

    fn label(&self, id: TacId) -> usize {
        self.tac.label(id).unwrap()
    }

    fn pseudo(&mut self, size: usize, is_fp: bool) -> OperandId {
        self.function.pseudos.push(Pseudo { size, is_fp });
        let id = self.function.pseudos.len() - 1;
        self.operands.add(Operand::Pseudo(id), size)
    }

    // Refers to the low bytes of an operand.
    fn low_bytes(&mut self, operand: OperandId, size: usize) -> OperandId {
        if self.operands.size(operand) == size {
            return operand;
        }
        match self.operands[operand].clone() {
            Operand::Imm(value) => self.operands.imm(value, size),
            op => self.operands.add(op, size),
        }
    }

    fn mov(&mut self, src: OperandId, dst: OperandId) {
        let size = self.operands.size(dst);
        if self.operands.size(src) < size {
            self.zero_extend(src, dst);
        } else {
            let src = self.low_bytes(src, size);
            self.emit_binary(Binary::Mov, src, dst);
        }
    }

    fn mov_scalar(&mut self, is_fp: bool, src: OperandId, dst: OperandId) {
        if is_fp {
            self.emit_binary(Binary::MovFp, src, dst);
        } else {
            self.mov(src, dst);
        }
    }

    fn zero_extend(&mut self, src: OperandId, dst: OperandId) {
        let size = self.operands.size(dst);
        let src_size = self.operands.size(src);

        if let Operand::Imm(value) = self.operands[src] {
            let value = value & (!0 >> (64 - src_size * 8));
            let imm = self.operands.imm(value, size);
            self.emit_binary(Binary::Mov, imm, dst);
        } else {
            self.emit_binary(Binary::Movzx, src, dst);
        }
    }

    fn sign_extend(&mut self, src: OperandId, dst: OperandId) {
        let size = self.operands.size(dst);

        if let Operand::Imm(value) = self.operands[src] {
            let imm = self.operands.imm(value, size);
            self.emit_binary(Binary::Mov, imm, dst);
        } else {
            self.emit_binary(Binary::Movsx, src, dst);
        }
    }

    // Puts a pointer somewhere it can be dereferenced from.
    fn address_in_reg(&mut self, ptr: OperandId) -> OperandId {
        if let Operand::Pseudo(_) = self.operands[ptr] {
            return ptr;
        }

        let reg = self.pseudo(8, false);
        self.mov(ptr, reg);
        reg
    }

    fn pointee(&mut self, ptr: TacId, size: usize) -> OperandId {
        if let Some(pointee) = pseudo_name(self.tac, ptr)
            .and_then(|name| self.function.pointees.get(name))
        {
            return self.low_bytes(*pointee, size);
        }

        let ptr = self.operand(ptr);
        let base = self.address_in_reg(ptr);
        self.operands.mem(base, 0, size)
    }

    // Points a variable at something in memory.
    fn set_pointee(&mut self, ptr: TacId, pointee: OperandId) {
        if let Some(name) = pseudo_name(self.tac, ptr)
            && self.function.variables.foldable.contains(name)
        {
            self.function.pointees.insert(name.to_string(), pointee);
            return;
        }

        let ptr = self.operand(ptr);
        if let Operand::Mem(base, 0) = self.operands[pointee] {
            self.mov(base, ptr);
        } else {
            self.emit_binary(Binary::Lea, pointee, ptr);
        }
    }

    fn stack_slot(&mut self, size: usize, align: usize) -> OperandId {
        self.function.stack_top -= size as i32;
        self.function.stack_top &= !(align as i32 - 1);
        let rbp = self.operands.reg(Register::Rbp, 8);
        self.operands.mem(rbp, self.function.stack_top, size)
    }

    fn variable(
        &mut self,
        ty: &TypeRef,
        name: &str,
        alignment: usize,
    ) -> OperandId {
        if let Some(var) = self.function.places.get(name) {
            return *var;
        }

        let size = size_of(ty);
        let is_in_reg = fits_in_register(ty)
            && !self.function.variables.aliased.contains(name);
        let var = if is_in_reg {
            self.pseudo(size, is_fp_type(ty))
        } else {
            let stack_align = STACK_ALIGNMENT;
            let align = if size >= stack_align { stack_align } else { 1 };
            self.stack_slot(size, align.max(alignment))
        };

        self.function.places.insert(name.to_string(), var);
        var
    }

    // The linker turns the offset into a constant if it can.
    fn thread_local(&mut self, name: String, size: usize) -> OperandId {
        let [base, index] =
            [Operand::ThreadPointer, Operand::ThreadOffset(name)].map(|op| {
                let value = self.operands.add(op, 8);
                self.address_in_reg(value)
            });

        let variable = Operand::Idx {
            base,
            index,
            scale: 1,
            off: 0,
        };
        self.operands.add(variable, size)
    }

    fn const_operand(&mut self, value: Init) -> OperandId {
        let size = value.size();
        let name = self.tables.add_const(value);
        self.operands.add(Operand::Sym(name, 0), size)
    }

    fn operand(&mut self, id: TacId) -> OperandId {
        let Tac::Operand(operand) = &self.tac[id] else {
            unreachable!()
        };
        match operand {
            tac::Operand::Integer { ty, value } => {
                self.operands.imm(*value, size_of(ty))
            }
            tac::Operand::Pseudo {
                ty,
                name,
                alignment,
            } => self.variable(ty, name, *alignment),
            tac::Operand::ThreadLocal(ty, name) => {
                self.thread_local(name.clone(), size_of(ty))
            }
            tac::Operand::Sym(ty, name) => self
                .operands
                .add(Operand::Sym(name.clone(), 0), size_of(ty)),
            _ => self.const_operand(Init::number(operand).unwrap()),
        }
    }

    fn operand_type(&self, id: TacId) -> TypeRef {
        self.tac.operand_type(id)
    }

    fn is_fp(&self, id: TacId) -> bool {
        is_fp_type(&self.operand_type(id))
    }

    fn is_long_double(&self, id: TacId) -> bool {
        is_long_double_type(&self.operand_type(id))
    }

    fn fpu_slot(&mut self, off: usize, size: usize) -> OperandId {
        let slot = self
            .function
            .fpu_slot
            .unwrap_or_else(|| self.stack_slot(16, 8));
        self.function.fpu_slot = Some(slot);
        self.part_of(slot, off, size)
    }

    fn fpu(&mut self, op: FpuOp) {
        self.emit(Op::Fpu(op));
    }

    fn fp_to_fp(&mut self, src: TacId, dst: TacId) {
        let v0 = self.operand(src);
        let v1 = self.operand(dst);
        if !self.is_long_double(src) && !self.is_long_double(dst) {
            self.emit_binary(Binary::CvtFpToFp, v0, v1);
            return;
        }

        let v0 = self.in_memory(v0, true);
        self.emit_unary(Unary::Fld, v0);

        let dst_size = self.operands.size(v1);
        if self.operands.is_memory(v1) {
            self.emit_unary(Unary::Fstp, v1);
        } else {
            let slot = self.fpu_slot(0, dst_size);
            self.emit_unary(Unary::Fstp, slot);
            self.mov_scalar(true, slot, v1);
        }
    }

    fn in_memory(&mut self, value: OperandId, is_fp: bool) -> OperandId {
        if self.operands.is_memory(value) {
            return value;
        }

        let slot = self.fpu_slot(0, self.operands.size(value));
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
        let truncate = self.operands.imm(0xc00, 2);
        self.emit_binary(Binary::Or, truncate, control);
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
        let size = self.operands.size(src);
        let slot = self.in_memory(src, false);
        self.emit_unary(Unary::Fild, slot);

        // It was read as a signed integer.
        if !signed && size == 8 {
            let end = new_label(&mut self.next_label);
            let zero = self.operands.imm(0, size);
            self.cmp(zero, src);
            self.jcc(CondCode::GreaterOrEq, end);
            let bias = tac::Operand::Float(2f32.powi(64));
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

    fn fp_binary(&mut self, op: BinaryOp, lhs: TacId, rhs: TacId, dst: TacId) {
        let v0 = self.operand(lhs);
        let v1 = self.operand(rhs);
        let v2 = self.operand(dst);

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
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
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
                return self.divide(ty, lhs, rhs, dst, Register::Rax);
            }
            BinaryOp::Modulo => {
                return self.divide(ty, lhs, rhs, dst, Register::Rdx);
            }
            BinaryOp::MultiplyHigh => {
                return self.multiply_high(ty, lhs, rhs, dst);
            }
            _ => unreachable!(),
        };
        let v0 = self.operand(lhs);
        let v1 = self.operand(rhs);
        let v2 = self.operand(dst);
        debug_assert!(v1 != v2 || v0 == v2);
        let size = self.operands.size(v2);
        self.mov(v0, v2);

        let is_shift = matches!(op, Binary::Shl | Binary::Shr | Binary::Sar);
        let v1 = match self.operands[v1] {
            Operand::Imm(count) if is_shift => {
                let count = count & (size.max(4) as u64 * 8 - 1);
                self.operands.imm(count, 1)
            }
            _ if is_shift => {
                let cl = self.operands.reg(Register::Rcx, 1);
                self.mov(v1, cl);
                cl
            }
            _ => self.low_bytes(v1, size),
        };
        self.emit_binary(op, v1, v2);
    }

    fn unary(&mut self, op: UnaryOp, src: TacId, dst: TacId) {
        match op {
            UnaryOp::FpToFp => return self.fp_to_fp(src, dst),
            UnaryOp::IntToFp => return self.int_to_fp(src, dst),
            _ => {}
        }

        let v0 = self.operand(src);
        let v1 = self.operand(dst);
        let size = self.operands.size(v1);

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
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
        result: Register,
    ) {
        let size = size_of(ty);
        let v0 = self.operand(lhs);
        let v1 = self.operand(rhs);
        let v1 = self.low_bytes(v1, size);
        let v2 = self.operand(dst);

        let rax = self.operands.reg(Register::Rax, size);
        self.mov(v0, rax);

        if is_signed(ty) {
            self.emit(Op::Cqo(size));
            self.emit_unary(Unary::Idiv, v1);
        } else {
            let edx = self.operands.reg(Register::Rdx, 4);
            self.emit_binary(Binary::Xor, edx, edx);
            self.emit_unary(Unary::Div, v1);
        }

        let v3 = self.operands.reg(result, size);
        self.mov(v3, v2);
    }

    fn multiply_high(
        &mut self,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    ) {
        let v0 = self.operand(lhs);
        let v1 = self.operand(rhs);
        let v2 = self.operand(dst);
        let rax = self.operands.reg(Register::Rax, 8);
        let rdx = self.operands.reg(Register::Rdx, 8);
        let op = if is_signed(ty) {
            Unary::ImulHigh
        } else {
            Unary::MulHigh
        };

        self.mov(v0, rax);
        self.emit_unary(op, v1);
        self.mov(rdx, v2);
    }

    fn add_ptr(&mut self, lhs: TacId, rhs: TacId, scale: usize, dst: TacId) {
        let object = self.pointee(lhs, 8);
        let index = self.operand(rhs);

        if let Operand::Imm(index) = self.operands[index]
            && let Some(off) = (index as i64).checked_mul(scale as i64)
            && let Some(elem) = self.displaced(object, off, 8)
        {
            self.set_pointee(dst, elem);
            return;
        }

        // Only something with neither an index nor a name can be given one.
        let (base, off) = match self.operands[object] {
            Operand::Mem(base, off) => (base, off),
            _ => {
                let base = self.pseudo(8, false);
                self.emit_binary(Binary::Lea, object, base);
                (base, 0)
            }
        };
        let (index, scale) = if matches!(scale, 1 | 2 | 4 | 8) {
            (self.address_in_reg(index), scale)
        } else {
            let scaled = self.pseudo(8, false);
            self.mov(index, scaled);
            if scale.is_power_of_two() {
                let count = self.operands.imm(scale.ilog2() as u64, 1);
                self.emit_binary(Binary::Shl, count, scaled);
            } else {
                let size = self.operands.imm(scale as u64, 8);
                self.emit_binary(Binary::Imul, size, scaled);
            }
            (scaled, 1)
        };

        let elem = Operand::Idx {
            base,
            index,
            scale,
            off,
        };
        let elem = self.operands.add(elem, 8);
        self.set_pointee(dst, elem);
    }

    fn setcc(&mut self, cond: CondCode, dst: OperandId) {
        let dst = self.low_bytes(dst, 1);
        self.emit(Op::Setcc(cond, dst));
    }

    // Stores whether a condition holds, without changing the flags.
    fn store_code(&mut self, code: CondCode, dst: OperandId) {
        let zero = self.operands.imm(0, self.operands.size(dst));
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

    fn jcc(&mut self, cond: CondCode, label: usize) {
        self.emit(Op::Jcc(cond, label));
    }

    fn jump_when(&mut self, cond: Cond, when: bool, label: TacId) {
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

    fn cmp(&mut self, src: OperandId, dst: OperandId) {
        let size = self.operands.size(dst);
        let src = self.low_bytes(src, size);
        self.emit_binary(Binary::Cmp, src, dst);
    }

    fn cmp_imm(&mut self, value: u64, operand: OperandId) {
        let value = self.operands.imm(value, self.operands.size(operand));
        self.cmp(value, operand);
    }

    // Compares something with zero, returning when it's equal.
    fn is_zero(&mut self, src: TacId) -> Cond {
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

    // Does a comparison, returning when it's true.
    fn comparison(&mut self, op: &tac::Op) -> Cond {
        let (op, ty, lhs, rhs) = match op {
            tac::Op::Unary { src, .. } => return self.is_zero(*src),
            tac::Op::Binary {
                op, ty, lhs, rhs, ..
            } => (op, ty, *lhs, *rhs),
            _ => unreachable!(),
        };
        let v0 = self.operand(lhs);
        let v1 = self.operand(rhs);
        let is_fp = self.is_fp(lhs);
        let is_signed = is_signed(ty) && !is_fp;

        // With a NaN the flags are the same as for less than, so floating point
        // numbers are only ever tested for being greater.
        let (v0, v1, op) = match op {
            BinaryOp::Less if is_fp => (v1, v0, &BinaryOp::Greater),
            BinaryOp::LessOrEq if is_fp => (v1, v0, &BinaryOp::GreaterOrEq),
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

    fn switch(
        &mut self,
        ty: &TypeRef,
        expr: TacId,
        cases: &[(u64, TacId)],
        default: TacId,
    ) {
        let value = self.operand(expr);
        let switch = Switch {
            is_signed: is_signed(ty),
            has_tables: true,
            default: self.label(default),
        };
        let cases = cases
            .iter()
            .map(|(value, label)| (*value, self.label(*label)))
            .collect();

        for step in switch.plan(cases, &mut self.next_label) {
            match step {
                Step::IfEqual(case, label) => {
                    self.cmp_imm(case, value);
                    self.jcc(CondCode::Eq, label);
                }
                Step::IfAtLeast(case, label) => {
                    self.cmp_imm(case, value);
                    let cond = if switch.is_signed {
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
        let size = self.operands.size(value);
        let offset = self.pseudo(size, false);
        self.mov(value, offset);
        if first != 0 {
            let first = self.operands.imm(first, size);
            self.emit_binary(Binary::Sub, first, offset);
        }
        self.cmp_imm(labels.len() as u64 - 1, offset);
        self.jcc(CondCode::Above, next);

        let inits = labels.iter().copied().map(Init::LabelOffset).collect();
        let name = self.tables.add_jumps(inits);
        let table = self.operands.add(Operand::Sym(name, 0), 8);
        let base = self.pseudo(8, false);
        self.emit_binary(Binary::Lea, table, base);
        let index = self.pseudo(8, false);
        self.mov(offset, index);
        let entry = Operand::Idx {
            base,
            index,
            scale: 4,
            off: 0,
        };
        let entry = self.operands.add(entry, 4);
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
        let mut operand = self.operands[object].clone();
        let (Operand::Mem(_, off)
        | Operand::Sym(_, off)
        | Operand::Idx { off, .. }) = &mut operand
        else {
            unreachable!()
        };

        *off = i32::try_from(distance.checked_add(*off as i64)?).ok()?;
        Some(self.operands.add(operand, size))
    }

    // Refers to part of an object in memory.
    fn part_of(
        &mut self,
        object: OperandId,
        off: usize,
        size: usize,
    ) -> OperandId {
        self.displaced(object, off as i64, size).unwrap()
    }

    // Copies exactly this many bytes, as what follows may not be accessible.
    fn copy_bytes(&mut self, src: OperandId, dst: OperandId, size: usize) {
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

    fn copy(&mut self, ty: &TypeRef, src: OperandId, dst: OperandId) {
        if is_scalar_type(ty) && !is_long_double_type(ty) {
            self.mov_scalar(is_fp_type(ty), src, dst);
        } else {
            self.copy_bytes(src, dst, size_of(ty));
        }
    }

    fn int_to_fp(&mut self, src: TacId, dst: TacId) {
        let signed = is_signed(&self.operand_type(src));
        let mut v0 = self.operand(src);
        let v1 = self.operand(dst);

        if !signed && self.operands.size(v0) < 8 {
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

    fn assign_args(&self, args: &[TacId], first_gp_reg: usize) -> ArgLocs {
        let mut locs = ArgLocs {
            regs: Vec::new(),
            stack: Vec::new(),
        };
        let mut gp_regs = GP_ARG_REGS[first_gp_reg..].iter();
        let mut fp_regs = FP_ARG_REGS.iter();

        for &arg in args {
            let ty = self.operand_type(arg);
            let classes = classify_arg(&ty);
            let nr_fp = classes.iter().filter(|c| **c == Class::Sse).count();
            let nr_gp =
                classes.iter().filter(|c| **c == Class::Integer).count();

            // An argument is never split between registers and the stack.
            if classes.is_empty()
                || nr_gp > gp_regs.len()
                || nr_fp > fp_regs.len()
            {
                locs.stack.push(arg);
                continue;
            }

            for (idx, class) in classes.iter().enumerate() {
                let reg = match class {
                    Class::Integer => *gp_regs.next().unwrap(),
                    Class::Sse => *fp_regs.next().unwrap(),
                    Class::X87 | Class::Padding => continue,
                };
                locs.regs.push((reg, arg, idx));
            }
        }

        locs
    }

    // Finds the type of each argument on the stack and where it goes, and the
    // size of all of them.
    fn stack_layout(
        &self,
        args: &[TacId],
    ) -> (Vec<(TacId, TypeRef, usize)>, usize) {
        let mut end: usize = 0;
        let layout = args
            .iter()
            .map(|arg| {
                let ty = self.operand_type(*arg);
                let off = end.next_multiple_of(alignment_of(&ty).max(8));
                end = off + stack_arg_size(&ty);
                (*arg, ty, off)
            })
            .collect();

        (layout, end)
    }

    // The registers for a returned value, with the eightbytes which they hold.
    fn return_regs(classes: &[Class]) -> Vec<(usize, Register)> {
        let mut gp_regs = [Register::Rax, Register::Rdx].into_iter();
        let mut fp_regs = [Register::Xmm0, Register::Xmm1].into_iter();

        classes
            .iter()
            .enumerate()
            .filter_map(|(idx, class)| match class {
                Class::Integer => Some((idx, gp_regs.next().unwrap())),
                Class::Sse => Some((idx, fp_regs.next().unwrap())),
                Class::X87 | Class::Padding => None,
            })
            .collect()
    }

    // Loads an eightbyte of a value into a register. One which only partly
    // belongs to the value goes via the stack, so that the bytes after the
    // value aren't read.
    fn load_eightbyte(
        &mut self,
        ty: &TypeRef,
        value: OperandId,
        idx: usize,
        reg: Register,
    ) {
        let size = (size_of(ty) - idx * 8).min(8);
        let v0 = if is_scalar_type(ty) {
            value
        } else if matches!(size, 1 | 2 | 4 | 8) {
            self.part_of(value, idx * 8, size)
        } else {
            let part = self.part_of(value, idx * 8, size);
            let slot = self.eightbyte_slot();
            self.copy_bytes(part, slot, size);
            slot
        };

        let v1 = self.operands.reg(reg, self.operands.size(v0));
        self.mov_scalar(reg.is_xmm(), v0, v1);
    }

    fn store_eightbyte(
        &mut self,
        ty: &TypeRef,
        reg: Register,
        value: OperandId,
        idx: usize,
    ) {
        let size = (size_of(ty) - idx * 8).min(8);

        if is_scalar_type(ty) {
            let v0 = self.operands.reg(reg, size);
            self.mov_scalar(reg.is_xmm(), v0, value);
            return;
        }

        let part = self.part_of(value, idx * 8, size);

        if matches!(size, 1 | 2 | 4 | 8) {
            let v0 = self.operands.reg(reg, size);
            self.mov_scalar(reg.is_xmm(), v0, part);
        } else {
            let slot = self.eightbyte_slot();
            let v0 = self.operands.reg(reg, 8);
            self.mov_scalar(reg.is_xmm(), v0, slot);
            self.copy_bytes(slot, part, size);
        }
    }

    fn eightbyte_slot(&mut self) -> OperandId {
        let slot = self
            .function
            .eightbyte_slot
            .unwrap_or_else(|| self.stack_slot(8, 8));
        self.function.eightbyte_slot = Some(slot);
        slot
    }

    fn push_arg(&mut self, arg: TacId) {
        let ty = self.operand_type(arg);
        let v0 = self.operand(arg);

        if is_scalar_type(&ty) && !is_fp_type(&ty) {
            // Reading all of an eightbyte is only safe from a register.
            let v0 = if self.operands.is_memory(v0) && size_of(&ty) < 8 {
                let whole = self.pseudo(size_of(&ty), false);
                self.mov(v0, whole);
                whole
            } else {
                v0
            };
            let v0 = self.low_bytes(v0, 8);
            self.emit_unary(Unary::Push, v0);
            return;
        }

        self.emit(Op::PushBytes(stack_arg_size(&ty)));
        let rsp = self.operands.reg(Register::Rsp, 8);
        let v1 = self.operands.mem(rsp, 0, size_of(&ty));
        self.copy(&ty, v0, v1);
    }

    fn call(
        &mut self,
        ty: &TypeRef,
        func: TacId,
        args: &[TacId],
        is_variadic: bool,
        dst: Option<TacId>,
    ) {
        let returns_in_memory = dst.is_some() && is_returned_in_memory(ty);

        let locs = self.assign_args(args, returns_in_memory as usize);

        let (stack, stack_size) = self.stack_layout(&locs.stack);
        let stack_end =
            stack_size.next_multiple_of(self.function.frame_alignment);

        // Either the name of a function, or a register which points to one.
        let is_direct = matches!(&self.tac[func],
            Tac::Operand(tac::Operand::Sym(ty, _)) if is_function_type(ty));
        let mut callee = self.operand(func);
        if !is_direct {
            callee = self.address_in_reg(callee);
        }

        let mut used: Vec<Register> = Vec::new();

        for (reg, arg, idx) in locs.regs {
            let arg_ty = self.operand_type(arg);
            let v0 = self.operand(arg);
            self.load_eightbyte(&arg_ty, v0, idx, reg);
            used.push(reg);
        }

        if returns_in_memory && let Some(dst) = dst {
            let v0 = self.operand(dst);
            let rdi = self.operands.reg(Register::Rdi, 8);
            self.emit_binary(Binary::Lea, v0, rdi);
            used.push(Register::Rdi);
        }

        let mut top = stack_end;
        for (arg, ty, off) in stack.into_iter().rev() {
            let padding = top - off - stack_arg_size(&ty);
            if padding != 0 {
                self.emit(Op::PushBytes(padding));
            }
            self.push_arg(arg);
            top = off;
        }

        // These are also told how many vector registers are used.
        if is_variadic {
            let nr_fp = used.iter().filter(|reg| reg.is_xmm()).count();
            let nr_fp = self.operands.imm(nr_fp as u64, 4);
            let eax = self.operands.reg(Register::Rax, 4);
            self.mov(nr_fp, eax);
            used.push(Register::Rax);
        }

        self.emit(Op::Call(callee, used));

        if stack_end > 0 {
            self.emit(Op::PopBytes(stack_end));
        }

        let nr_x87 = nr_returned_x87(ty);
        if nr_x87 != 0 {
            for idx in 0..nr_x87 {
                // These have to be removed even if they aren't wanted.
                let v0 = match dst {
                    Some(dst) => {
                        let v0 = self.operand(dst);
                        self.part_of(v0, idx * 16, 16)
                    }
                    None => self.fpu_slot(0, 16),
                };
                self.emit_unary(Unary::Fstp, v0);
            }
        } else if let Some(dst) = dst
            && !returns_in_memory
        {
            let v0 = self.operand(dst);
            let regs = Self::return_regs(&classify(ty));
            for (idx, reg) in regs {
                self.store_eightbyte(ty, reg, v0, idx);
            }
        }
    }

    fn return_stmt(&mut self, ty: &TypeRef, value: Option<TacId>) {
        let Some(value) = value else {
            self.emit(Op::Ret(Vec::new()));
            return;
        };

        let v0 = self.operand(value);
        let nr_x87 = nr_returned_x87(ty);
        if nr_x87 != 0 {
            // The first one is at the top of the stack.
            for idx in (0..nr_x87).rev() {
                let part = self.part_of(v0, idx * 16, 16);
                self.emit_unary(Unary::Fld, part);
            }
            self.emit(Op::Ret(Vec::new()));
            return;
        }

        let locs = Self::return_regs(&classify(ty));
        let mut regs: Vec<Register> = locs.iter().map(|loc| loc.1).collect();

        if regs.is_empty() {
            let ptr = self.function.return_ptr.unwrap();
            let v1 = self.operands.mem(ptr, 0, size_of(ty));
            self.copy_bytes(v0, v1, size_of(ty));
            let rax = self.operands.reg(Register::Rax, 8);
            self.mov(ptr, rax);
            regs.push(Register::Rax);
        } else {
            for (idx, reg) in locs {
                self.load_eightbyte(ty, v0, idx, reg);
            }
        }

        self.emit(Op::Ret(regs));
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
        let size = self.operands.size(object);
        let rax = self.operands.reg(Register::Rax, size);
        let Some(value) = value else {
            return Some(object);
        };
        if op == AtomicOp::Store && order != MemoryOrder::SeqCst {
            self.mov(value, object);
            return None;
        }

        if let Some(expected) = expected {
            let rcx = self.operands.reg(Register::Rcx, size);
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

    fn op(&mut self, op: &tac::Op) {
        match op {
            tac::Op::Capability { .. } => {
                unreachable!("the target doesn't have capabilities")
            }
            _ if op.is_comparison() => {
                let cond = self.comparison(op);
                let v0 = self.operand(op.target().unwrap());
                self.store_cond(cond, v0);
            }
            tac::Op::Unary { op, src, dst } => self.unary(*op, *src, *dst),
            tac::Op::Binary {
                op, lhs, rhs, dst, ..
            } if self.is_fp(*dst) => self.fp_binary(*op, *lhs, *rhs, *dst),
            tac::Op::Binary {
                op,
                ty,
                lhs,
                rhs,
                dst,
            } => self.int_binary(*op, ty, *lhs, *rhs, *dst),
            tac::Op::AddPtr {
                lhs,
                rhs,
                scale,
                dst,
            } => self.add_ptr(*lhs, *rhs, *scale, *dst),
            tac::Op::Copy { src, dst } => {
                let ty = self.operand_type(*dst);
                let v0 = self.operand(*src);
                let v1 = self.operand(*dst);
                self.copy(&ty, v0, v1);
            }
            tac::Op::CopyToOffset { ty, src, dst, off } => {
                let v0 = self.operand(*src);
                let v1 = self.operand(*dst);
                let v2 = self.part_of(v1, *off, size_of(ty));
                self.copy(ty, v0, v2);
            }
            tac::Op::CopyFromOffset { ty, src, off, dst } => {
                let v0 = self.operand(*src);
                let v1 = self.part_of(v0, *off, size_of(ty));
                let v2 = self.operand(*dst);
                self.copy(ty, v1, v2);
            }
            tac::Op::Load { ty, src, dst } => {
                let v0 = self.pointee(*src, size_of(ty));
                let v1 = self.operand(*dst);
                self.copy(ty, v0, v1);
            }
            tac::Op::Atomic {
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
            tac::Op::Fence(order) => {
                if *order == MemoryOrder::SeqCst {
                    self.emit(Op::Fence);
                }
            }
            tac::Op::VaStart { list } => self.va_start(*list),
            tac::Op::VaArg { ty, list, dst } => self.va_arg(ty, *list, *dst),
            tac::Op::Store { ty, src, dst } => {
                let v0 = self.operand(*src);
                let v1 = self.pointee(*dst, size_of(ty));
                self.copy(ty, v0, v1);
            }
            tac::Op::GetStack { dst } => {
                let rsp = self.operands.reg(Register::Rsp, 8);
                let v0 = self.operand(*dst);
                self.mov(rsp, v0);
            }
            tac::Op::SetStack { src } => {
                let rsp = self.operands.reg(Register::Rsp, 8);
                let v0 = self.operand(*src);
                self.mov(v0, rsp);
                self.function.moves_stack = true;
            }
            tac::Op::GetAddr { src, dst, .. } => {
                let v0 = self.operand(*src);
                self.set_pointee(*dst, v0);
            }
            tac::Op::Jump(label) => {
                let label = self.label(*label);
                self.emit(Op::Jmp(label));
            }
            tac::Op::JumpIf { expr, when, label } => {
                let cond = self.is_zero(*expr);
                self.jump_when(cond, !when, *label);
            }
            tac::Op::Switch {
                ty,
                expr,
                cases,
                default,
            } => self.switch(ty, *expr, cases, *default),
            tac::Op::Call {
                ty,
                func,
                args,
                nr_named,
                dst,
            } => self.call(ty, *func, args, nr_named.is_some(), *dst),
            tac::Op::Return(ty, value) => self.return_stmt(ty, *value),
            // These were removed before starting.
            tac::Op::Phi { .. } => unreachable!(),
        }
    }

    // Saves the argument registers which aren't used by named parameters.
    fn save_arg_regs(&mut self, nr_gp: usize, nr_fp: usize) -> VarArgs {
        let reg_save_area = self.stack_slot(REG_SAVE_SIZE, 16);
        let gp_offset = nr_gp * 8;
        let fp_offset = GP_SAVE_SIZE + nr_fp * 16;

        for (idx, reg) in GP_ARG_REGS.iter().enumerate().skip(nr_gp) {
            let v0 = self.operands.reg(*reg, 8);
            let v1 = self.part_of(reg_save_area, idx * 8, 8);
            self.mov(v0, v1);
        }

        for (idx, reg) in FP_ARG_REGS.iter().enumerate().skip(nr_fp) {
            let v0 = self.operands.reg(*reg, 8);
            let v1 = self.part_of(reg_save_area, GP_SAVE_SIZE + idx * 16, 8);
            self.mov_scalar(true, v0, v1);
        }

        VarArgs {
            reg_save_area,
            gp_offset,
            fp_offset,
            stack_offset: 0,
        }
    }

    fn va_list_member(&mut self, list: OperandId, name: &str) -> OperandId {
        let ty = as_base_type(&(abi().va_list_type)());
        let TypeKind::Struct(def) = &ty.kind else {
            unreachable!()
        };
        let member = def.member(name).unwrap();
        self.operands
            .mem(list, member.offset as i32, size_of(&member.ty))
    }

    // Finds the arguments which this function was passed on the stack, giving
    // a register and what they start at from it.
    fn incoming_args(&mut self) -> (OperandId, usize) {
        let rbp = self.operands.reg(Register::Rbp, 8);
        if !self.is_frame_aligned() {
            // They're above the return address and the saved rbp.
            return (rbp, 16);
        }

        // What rsp was, which points at the return address.
        let saved = self.operands.mem(rbp, 8, 8);
        let base = self.pseudo(8, false);
        self.mov(saved, base);
        (base, 8)
    }

    fn incoming_arg(
        &mut self,
        (base, start): (OperandId, usize),
        off: usize,
        size: usize,
    ) -> OperandId {
        self.operands.mem(base, (start + off) as i32, size)
    }

    // Whether the frame is aligned to more than the caller makes sure of.
    fn is_frame_aligned(&self) -> bool {
        self.function.frame_alignment > STACK_ALIGNMENT
    }

    fn va_start(&mut self, list: TacId) {
        let list = self.operand(list);
        let list = self.address_in_reg(list);
        let var_args = self.function.var_args.as_ref().unwrap();
        let (gp_offset, fp_offset) = (var_args.gp_offset, var_args.fp_offset);
        let (stack_offset, area) =
            (var_args.stack_offset, var_args.reg_save_area);

        for (member, value) in
            [("gp_offset", gp_offset), ("fp_offset", fp_offset)]
        {
            let v0 = self.operands.imm(value as u64, 4);
            let v1 = self.va_list_member(list, member);
            self.mov(v0, v1);
        }

        let base = self.incoming_args();
        let stack = self.incoming_arg(base, stack_offset, 8);

        for (member, value) in
            [("overflow_arg_area", stack), ("reg_save_area", area)]
        {
            let address = self.pseudo(8, false);
            self.emit_binary(Binary::Lea, value, address);
            let v1 = self.va_list_member(list, member);
            self.mov(address, v1);
        }
    }

    // Copies an argument from where the registers were saved, or from the stack
    // if there weren't enough registers left for all of it.
    fn va_arg(&mut self, ty: &TypeRef, list: TacId, dst: TacId) {
        let list = self.operand(list);
        let list = self.address_in_reg(list);
        let dst = self.operand(dst);
        let classes = classify_arg(ty);
        let on_stack = new_label(&mut self.next_label);
        let end = new_label(&mut self.next_label);

        // Each class, with the member and limit for its registers.
        let kinds = [
            (Class::Integer, "gp_offset", 8, GP_SAVE_SIZE),
            (Class::Sse, "fp_offset", 16, REG_SAVE_SIZE),
        ];

        if !classes.is_empty() {
            let mut offsets = Vec::new();

            for (class, member, step, limit) in kinds {
                let nr = classes.iter().filter(|c| **c == class).count();
                let v0 = self.va_list_member(list, member);
                let offset = self.pseudo(8, false);
                if nr > 0 {
                    self.zero_extend(v0, offset);
                    let last = self.operands.imm((limit - nr * step) as u64, 8);
                    self.cmp(last, offset);
                    self.jcc(CondCode::Above, on_stack);
                }
                offsets.push(offset);
            }

            let area = self.va_list_member(list, "reg_save_area");
            let base = self.pseudo(8, false);
            self.mov(area, base);

            for (idx, class) in classes.iter().enumerate() {
                if !matches!(class, Class::Integer | Class::Sse) {
                    continue;
                }
                let kind = (*class == Class::Sse) as usize;
                let (_, _, step, _) = kinds[kind];
                let address = self.pseudo(8, false);
                self.mov(base, address);
                self.emit_binary(Binary::Add, offsets[kind], address);
                self.copy_arg_part(ty, address, dst, idx);
                let step = self.operands.imm(step as u64, 8);
                self.emit_binary(Binary::Add, step, offsets[kind]);
            }

            for ((class, member, ..), offset) in kinds.into_iter().zip(offsets)
            {
                if classes.contains(&class) {
                    let offset = self.low_bytes(offset, 4);
                    let v1 = self.va_list_member(list, member);
                    self.mov(offset, v1);
                }
            }

            self.emit(Op::Jmp(end));
            self.emit_label(on_stack);
        }

        let stack = self.va_list_member(list, "overflow_arg_area");
        let address = self.pseudo(8, false);
        self.mov(stack, address);

        let align = alignment_of(ty);
        if align > 8 {
            let bias = self.operands.imm(align as u64 - 1, 8);
            self.emit_binary(Binary::Add, bias, address);
            let mask = self.operands.imm(-(align as i64) as u64, 8);
            self.emit_binary(Binary::And, mask, address);
        }

        let v0 = self.operands.mem(address, 0, size_of(ty));
        self.copy(ty, v0, dst);
        let size = self.operands.imm(stack_arg_size(ty) as u64, 8);
        self.emit_binary(Binary::Add, size, address);
        self.mov(address, stack);
        self.emit_label(end);
    }

    // Copies an eightbyte of an argument.
    fn copy_arg_part(
        &mut self,
        ty: &TypeRef,
        address: OperandId,
        dst: OperandId,
        idx: usize,
    ) {
        let size = (size_of(ty) - idx * 8).min(8);
        let v0 = self.operands.mem(address, 0, size);

        if is_scalar_type(ty) {
            self.copy(ty, v0, dst);
        } else {
            let v1 = self.part_of(dst, idx * 8, size);
            self.copy_bytes(v0, v1, size);
        }
    }

    // Gives a place to every variable a debugger could ask about, even if it's
    // never used.
    fn place_variables(&mut self, name: &str) {
        let Some(mut debug) = self.debug.take() else {
            return;
        };

        let mut function = debug.functions.iter_mut().find(|f| f.name == name);
        for (length, offset) in function.iter_mut().flat_map(|f| &mut f.lengths)
        {
            self.function.variables.aliased.insert(length.clone());
            let place = self.variable(&long_type(false), length, 8);
            if let Operand::Mem(_, off) = self.operands[place] {
                *offset = Some(off);
            }
        }
        for variable in function.into_iter().flat_map(|f| &mut f.variables) {
            let Storage::Stack(offset) = &mut variable.storage else {
                continue;
            };
            self.function
                .variables
                .aliased
                .insert(variable.symbol.clone());
            // What's kept for one of these is a pointer to it.
            let ty = if has_variable_size(&variable.ty) {
                pointer_type(&variable.ty)
            } else {
                variable.ty.clone()
            };
            let place =
                self.variable(&ty, &variable.symbol, variable.alignment);
            let Operand::Mem(_, off) = self.operands[place] else {
                unreachable!()
            };
            *offset = Some(off);
        }

        self.debug = Some(debug);
    }

    fn function(
        &mut self,
        name: &str,
        is_global: bool,
        return_ty: &TypeRef,
        alignment: usize,
        params: &[TacId],
        body: &[TacId],
    ) {
        self.function = FunctionState {
            variables: Variables::new(self.tac, params, body),
            frame_alignment: alignment.max(STACK_ALIGNMENT),
            ..FunctionState::default()
        };
        self.place_variables(name);

        let returns_in_memory = is_returned_in_memory(return_ty);

        if returns_in_memory {
            let v0 = self.pseudo(8, false);
            self.function.return_ptr = Some(v0);
            let rdi = self.operands.reg(Register::Rdi, 8);
            self.mov(rdi, v0);
        }

        let locs = self.assign_args(params, returns_in_memory as usize);

        self.function.var_args = uses_va_start(self.tac, body).then(|| {
            let nr_fp = locs.regs.iter().filter(|(r, ..)| r.is_xmm()).count();
            let nr_gp = locs.regs.len() - nr_fp + returns_in_memory as usize;
            self.save_arg_regs(nr_gp, nr_fp)
        });

        for (reg, param, idx) in locs.regs {
            let ty = self.operand_type(param);
            let v0 = self.operand(param);
            self.store_eightbyte(&ty, reg, v0, idx);
        }

        let (stack, stack_size) = self.stack_layout(&locs.stack);
        if !stack.is_empty() {
            let base = self.incoming_args();
            for (param, ty, off) in stack {
                let v0 = self.operand(param);
                let v1 = self.incoming_arg(base, off, size_of(&ty));
                self.copy(&ty, v1, v0);
            }
        }

        if let Some(var_args) = &mut self.function.var_args {
            var_args.stack_offset = stack_size;
        }

        let mut ops = body.iter().copied().peekable();
        while let Some(id) = ops.next() {
            let next = ops.peek().copied();
            let variables = &self.function.variables;
            if let Some((op, when, label)) =
                as_compare_and_jump(self.tac, id, next, variables)
            {
                let cond = self.comparison(op);
                self.jump_when(cond, when, label);
                ops.next();
            } else {
                self.lower_node(id);
            }
        }

        let state = std::mem::take(&mut self.function);
        let mut func = Function {
            name: name.to_owned(),
            is_global,
            stack: -state.stack_top as usize,
            alignment: state.frame_alignment,
            moves_stack: state.moves_stack,
            saved: Vec::new(),
            pseudos: state.pseudos,
            operands: std::mem::take(&mut self.operands),
            code: state.code,
        };
        allocate(&mut func);
        fixup(&mut func, self.debug.is_some());
        self.objects.push(Object::Function(func));
    }

    fn lower_node(&mut self, node: TacId) {
        match &self.tac[node] {
            Tac::Object(tac::Object::Function {
                name,
                global,
                return_ty,
                alignment,
                params,
                tac,
                ..
            }) => {
                self.function(name, *global, return_ty, *alignment, params, tac)
            }
            Tac::Object(data) => {
                self.objects.push(Object::Data(Data::new(self.tac, data)))
            }
            Tac::Meta(tac::Meta::Label(idx)) => self.emit_label(*idx),
            Tac::Meta(tac::Meta::Line(line)) => {
                self.function.code.push(Inst::Line(*line))
            }
            Tac::Op(op) => self.op(op),
            _ => unreachable!(),
        }
    }
}

pub fn lower(mut stage: AirStage) -> Program {
    ssa::remove_phis(&mut stage);
    let mut generator = MirGenerator {
        tac: &stage.tac,
        function: FunctionState::default(),
        operands: Operands::default(),
        objects: Vec::new(),
        next_label: stage.tac.next_label,
        tables: Tables::default(),
        debug: stage.debug,
    };
    for id in &stage.tac.top_level {
        generator.lower_node(*id);
    }

    let mut objects = generator.objects;
    objects.extend(generator.tables.into_objects());
    Program {
        objects,
        debug: generator.debug,
    }
}

// The class of each eightbyte of a value, or nothing if it goes in memory.
fn classify(ty: &TypeRef) -> Vec<Class> {
    let size = size_of(ty);
    if size > 16 {
        return Vec::new();
    }

    let mut classes = vec![Class::Padding; size.div_ceil(8)];
    if !classify_fields(ty, 0, &mut classes) {
        return Vec::new();
    }

    // One of these can't be part of anything else.
    let nr_x87 = classes.iter().filter(|c| **c == Class::X87).count();
    if nr_x87 == 1 { Vec::new() } else { classes }
}

fn classify_arg(ty: &TypeRef) -> Vec<Class> {
    let classes = classify(ty);
    if classes.contains(&Class::X87) {
        Vec::new()
    } else {
        classes
    }
}

// How many long doubles are returned on the stack which they have of their own.
fn nr_returned_x87(ty: &TypeRef) -> usize {
    if is_complex_type(ty) && is_long_double_type(&as_base_type(ty)) {
        2
    } else {
        (size_of(ty) == 16 && classify(ty).contains(&Class::X87)) as usize
    }
}

fn is_returned_in_memory(ty: &TypeRef) -> bool {
    is_in_parts(ty) && classify(ty).is_empty() && nr_returned_x87(ty) == 0
}

// Returns false if any of the fields aren't aligned.
fn classify_fields(ty: &TypeRef, off: usize, classes: &mut [Class]) -> bool {
    match &ty.kind {
        TypeKind::Struct(def) => {
            let bit_fields = def.members().iter().filter_map(|m| m.bits);
            for bits in
                bit_fields.chain(def.unnamed_bit_fields().iter().copied())
            {
                let start = off * 8 + bits.start;
                let end = off * 8 + bits.end();

                // One which fills a whole integer is treated as one, as is any
                // which is in a union.
                let whole = if def.is_union {
                    Some(bits.width.next_power_of_two().max(8))
                } else {
                    Some(bits.width).filter(|width| {
                        !bits.is_packed
                            && matches!(width, 16 | 32 | 64)
                            && bits.start.is_multiple_of(*width)
                    })
                };
                if whole.is_some_and(|width| !start.is_multiple_of(width)) {
                    return false;
                }

                classes[start / 64..end.div_ceil(64)].fill(Class::Integer);
            }

            def.members()
                .iter()
                .filter(|m| m.bits.is_none())
                .all(|member| {
                    classify_fields(&member.ty, off + member.offset, classes)
                })
        }
        TypeKind::Array(len) => {
            let elem_ty = as_base_type(ty);
            (0..*len).all(|idx| {
                let off = off + idx * size_of(&elem_ty);
                classify_fields(&elem_ty, off, classes)
            })
        }
        TypeKind::Complex => {
            let part_ty = as_base_type(ty);
            [0, size_of(&part_ty)]
                .iter()
                .all(|part| classify_fields(&part_ty, off + part, classes))
        }
        _ if !off.is_multiple_of(size_of(ty)) => false,
        TypeKind::Float | TypeKind::Double => {
            if classes[off / 8] == Class::Padding {
                classes[off / 8] = Class::Sse;
            }
            classes[off / 8] != Class::X87
        }
        TypeKind::LongDouble => classes.iter_mut().all(|class| {
            if *class == Class::Padding {
                *class = Class::X87;
            }
            *class != Class::Sse
        }),
        _ => {
            classes[off / 8] = Class::Integer;
            true
        }
    }
}

fn stack_arg_size(ty: &TypeRef) -> usize {
    size_of(ty).next_multiple_of(8)
}
