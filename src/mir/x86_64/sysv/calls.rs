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

// Passes arguments and returns values, as the System V ABI has it.

use super::lower::MirGenerator;
use super::mir::Register::*;
use super::mir::*;
use crate::abi::{STACK_ALIGNMENT, abi};
use crate::air::cfg::returns_twice;
use crate::air::{self, Air, AirId};
use crate::mir::lower::Lower;
use crate::mir::switches::new_label;
use crate::types::{
    TypeKind, TypeRef, alignment_of, as_base_type, is_complex_type, is_fp_type,
    is_function_type, is_in_parts, is_long_double_type, is_scalar_type,
    size_of,
};

// Where the register arguments of a variadic function are saved. Each vector
// register is given 16 bytes.
const GP_SAVE_SIZE: usize = 6 * 8;
const REG_SAVE_SIZE: usize = GP_SAVE_SIZE + 8 * 16;

// What va_start needs to know about the function it's used in.
#[derive(Clone, Copy)]
pub struct VarArgs {
    reg_save_area: OperandId,
    gp_offset: usize,
    fp_offset: usize,
    // Where the extra arguments start in those on the stack.
    stack_offset: usize,
}

const GP_ARG_REGS: [Register; 6] = [Rdi, Rsi, Rdx, Rcx, R8, R9];
const FP_ARG_REGS: [Register; 8] =
    [Xmm0, Xmm1, Xmm2, Xmm3, Xmm4, Xmm5, Xmm6, Xmm7];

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
    regs: Vec<(Register, AirId, usize)>,
    stack: Vec<AirId>,
}

impl MirGenerator<'_> {
    // Moves the arguments to where the parameters are kept.
    pub fn receive_params(
        &mut self,
        return_ty: &TypeRef,
        params: &[AirId],
        is_variadic: bool,
    ) {
        let returns_in_memory = is_returned_in_memory(return_ty);

        if returns_in_memory {
            let v0 = self.pseudo(8, false);
            self.state.return_ptr = Some(v0);
            let rdi = self.reg(Rdi, 8);
            self.mov(rdi, v0);
        }

        let locs = self.assign_args(params, returns_in_memory as usize);

        let (stack, stack_size) = self.stack_layout(&locs.stack);

        self.state.var_args = is_variadic.then(|| {
            let nr_fp = locs.regs.iter().filter(|(r, ..)| r.is_xmm()).count();
            let nr_gp = locs.regs.len() - nr_fp + returns_in_memory as usize;
            self.save_arg_regs(nr_gp, nr_fp, stack_size)
        });

        for (reg, param, idx) in locs.regs {
            let ty = self.operand_type(param);
            let v0 = self.operand(param);
            self.store_eightbyte(&ty, reg, v0, idx);
        }

        if !stack.is_empty() {
            let base = self.incoming_args();
            for (param, ty, off) in stack {
                let v0 = self.operand(param);
                let v1 = self.incoming_arg(base, off, size_of(&ty));
                self.copy(&ty, v1, v0);
            }
        }
    }

    fn assign_args(&self, args: &[AirId], first_gp_reg: usize) -> ArgLocs {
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
        args: &[AirId],
    ) -> (Vec<(AirId, TypeRef, usize)>, usize) {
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
        let mut gp_regs = [Rax, Rdx].into_iter();
        let mut fp_regs = [Xmm0, Xmm1].into_iter();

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

    // Refers to an eightbyte of a value, or as much of one as is part of it.
    fn eightbyte_of(
        &mut self,
        ty: &TypeRef,
        value: OperandId,
        idx: usize,
    ) -> OperandId {
        if is_scalar_type(ty) {
            value
        } else {
            self.part_of(value, idx * 8, (size_of(ty) - idx * 8).min(8))
        }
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
        let mut part = self.eightbyte_of(ty, value, idx);
        let size = self.size(part);
        if !size.is_power_of_two() {
            let slot = self.eightbyte_slot();
            self.copy_bytes(part, slot, size);
            part = slot;
        }

        let reg_part = self.reg(reg, self.size(part));
        self.mov_scalar(reg.is_xmm(), part, reg_part);
    }

    fn store_eightbyte(
        &mut self,
        ty: &TypeRef,
        reg: Register,
        value: OperandId,
        idx: usize,
    ) {
        let part = self.eightbyte_of(ty, value, idx);
        let size = self.size(part);
        if size.is_power_of_two() {
            let v0 = self.reg(reg, size);
            self.mov_scalar(reg.is_xmm(), v0, part);
        } else {
            let slot = self.eightbyte_slot();
            let v0 = self.reg(reg, 8);
            self.mov_scalar(reg.is_xmm(), v0, slot);
            self.copy_bytes(slot, part, size);
        }
    }

    fn eightbyte_slot(&mut self) -> OperandId {
        if self.state.eightbyte_slot.is_none() {
            self.state.eightbyte_slot = Some(self.stack_slot(8, 8));
        }
        self.state.eightbyte_slot.unwrap()
    }

    fn push_arg(&mut self, arg: AirId) {
        let ty = self.operand_type(arg);
        let v0 = self.operand(arg);

        if is_scalar_type(&ty) && !is_fp_type(&ty) {
            // Reading all of an eightbyte is only safe from a register.
            let v0 = if self.func.operands.is_memory(v0) && size_of(&ty) < 8 {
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
        let rsp = self.reg(Rsp, 8);
        let v1 = self.mem(rsp, 0, size_of(&ty));
        self.copy(&ty, v0, v1);
    }

    // Either the name of a function, or a register which points to one.
    fn callee(&mut self, func: AirId) -> OperandId {
        match &self.air[func] {
            Air::Operand(air::Operand::Sym(ty, name))
                if is_function_type(ty) =>
            {
                self.direct_symbol(name, 8)
            }
            _ => {
                let callee = self.operand(func);
                self.address_in_reg(callee)
            }
        }
    }

    fn pass_in_regs(
        &mut self,
        args: Vec<(Register, AirId, usize)>,
    ) -> Vec<Register> {
        let mut used = Vec::new();
        for (reg, arg, idx) in args {
            let ty = self.operand_type(arg);
            let v0 = self.operand(arg);
            self.load_eightbyte(&ty, v0, idx, reg);
            used.push(reg);
        }
        used
    }

    // Variadic functions are also told how many vector registers are used.
    fn pass_nr_vectors(&mut self, used: &mut Vec<Register>) {
        let nr_fp = used.iter().filter(|reg| reg.is_xmm()).count();
        let nr_fp = self.imm(nr_fp as u64, 4);
        let eax = self.reg(Rax, 4);
        self.mov(nr_fp, eax);
        used.push(Rax);
    }

    pub fn tail_call(
        &mut self,
        func: AirId,
        args: &[AirId],
        is_variadic: bool,
    ) {
        let locs = self.assign_args(args, 0);
        assert!(locs.stack.is_empty(), "the stack is used by a tail call");
        let mut callee = self.callee(func);
        let mut used = self.pass_in_regs(locs.regs);
        if is_variadic {
            self.pass_nr_vectors(&mut used);
        }
        // Any other register could be changed by undoing the frame.
        if !matches!(self.func.operands[callee], Operand::Sym(..)) {
            let r11 = self.reg(R11, 8);
            self.mov(callee, r11);
            callee = r11;
        }
        self.emit(Op::TailCall(callee, used));
    }

    pub fn call(
        &mut self,
        ty: &TypeRef,
        func: AirId,
        args: &[AirId],
        is_variadic: bool,
        dst: Option<AirId>,
    ) {
        let returns_in_memory = dst.is_some() && is_returned_in_memory(ty);

        let locs = self.assign_args(args, returns_in_memory as usize);

        let (stack, stack_size) = self.stack_layout(&locs.stack);
        let stack_end = stack_size.next_multiple_of(self.func.alignment);

        let callee = self.callee(func);
        let mut used = self.pass_in_regs(locs.regs);

        if returns_in_memory && let Some(dst) = dst {
            let v0 = self.operand(dst);
            let rdi = self.reg(Rdi, 8);
            self.emit_binary(Binary::Lea, v0, rdi);
            used.push(Rdi);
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

        if is_variadic {
            self.pass_nr_vectors(&mut used);
        }

        self.emit(Op::Call(callee, used));

        if stack_end > 0 {
            self.emit(Op::PopBytes(stack_end));
        }
        if returns_twice(self.air, func) {
            let label = new_label(&mut self.next_label);
            self.emit_label(label);
            self.func.returned_to.push(label);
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

    pub fn return_stmt(&mut self, ty: &TypeRef, value: Option<AirId>) {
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
            let ptr = self.state.return_ptr.unwrap();
            let v1 = self.mem(ptr, 0, size_of(ty));
            self.copy_bytes(v0, v1, size_of(ty));
            let rax = self.reg(Rax, 8);
            self.mov(ptr, rax);
            regs.push(Rax);
        } else {
            for (idx, reg) in locs {
                self.load_eightbyte(ty, v0, idx, reg);
            }
        }

        self.emit(Op::Ret(regs));
    }

    // Saves the argument registers which aren't used by named parameters.
    fn save_arg_regs(
        &mut self,
        nr_gp: usize,
        nr_fp: usize,
        stack_offset: usize,
    ) -> VarArgs {
        let reg_save_area = self.stack_slot(REG_SAVE_SIZE, 16);

        for (idx, reg) in GP_ARG_REGS.iter().enumerate().skip(nr_gp) {
            let v0 = self.reg(*reg, 8);
            let v1 = self.part_of(reg_save_area, idx * 8, 8);
            self.mov(v0, v1);
        }

        for (idx, reg) in FP_ARG_REGS.iter().enumerate().skip(nr_fp) {
            let v0 = self.reg(*reg, 8);
            let v1 = self.part_of(reg_save_area, GP_SAVE_SIZE + idx * 16, 8);
            self.mov_scalar(true, v0, v1);
        }

        VarArgs {
            reg_save_area,
            gp_offset: nr_gp * 8,
            fp_offset: GP_SAVE_SIZE + nr_fp * 16,
            stack_offset,
        }
    }

    fn va_list_member(&mut self, list: OperandId, name: &str) -> OperandId {
        let ty = as_base_type(&(abi().va_list_type)());
        let TypeKind::Struct(def) = &ty.kind else {
            unreachable!()
        };
        let member = def.member(name).unwrap();
        self.mem(list, member.offset as i32, size_of(&member.ty))
    }

    // Finds the arguments which this function was passed on the stack, giving
    // a register and what they start at from it.
    fn incoming_args(&mut self) -> (OperandId, usize) {
        let rbp = self.func.operands.frame();
        if !self.is_frame_aligned() {
            // They're above the return address and the saved rbp.
            return (rbp, 16);
        }

        // What rsp was, which points at the return address.
        let saved = self.mem(rbp, 8, 8);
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
        self.mem(base, (start + off) as i32, size)
    }

    // Whether the frame is aligned to more than the caller makes sure of.
    fn is_frame_aligned(&self) -> bool {
        self.func.alignment > STACK_ALIGNMENT
    }

    pub fn va_start(&mut self, list: AirId) {
        let list = self.operand(list);
        let list = self.address_in_reg(list);
        let var_args = self.state.var_args.unwrap();

        for (member, value) in [
            ("gp_offset", var_args.gp_offset),
            ("fp_offset", var_args.fp_offset),
        ] {
            let v0 = self.imm(value as u64, 4);
            let v1 = self.va_list_member(list, member);
            self.mov(v0, v1);
        }

        let base = self.incoming_args();
        let stack = self.incoming_arg(base, var_args.stack_offset, 8);

        for (member, value) in [
            ("overflow_arg_area", stack),
            ("reg_save_area", var_args.reg_save_area),
        ] {
            let address = self.address_of(value);
            let v1 = self.va_list_member(list, member);
            self.mov(address, v1);
        }
    }

    // Copies an argument from where the registers were saved, or from the stack
    // if there weren't enough registers left for all of it.
    pub fn va_arg(&mut self, ty: &TypeRef, list: AirId, dst: AirId) {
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
                    self.cmp_imm((limit - nr * step) as u64, offset);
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
                let part = self.eightbyte_of(ty, dst, idx);
                let size = self.size(part);
                let saved = self.mem(address, 0, size);
                if is_scalar_type(ty) {
                    self.copy(ty, saved, part);
                } else {
                    self.copy_bytes(saved, part, size);
                }
                self.emit_binary_imm(Binary::Add, step as u64, offsets[kind]);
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
            let align = align as u64;
            self.emit_binary_imm(Binary::Add, align - 1, address);
            self.emit_binary_imm(Binary::And, align.wrapping_neg(), address);
        }

        let v0 = self.mem(address, 0, size_of(ty));
        self.copy(ty, v0, dst);
        let size = stack_arg_size(ty) as u64;
        self.emit_binary_imm(Binary::Add, size, address);
        self.mov(address, stack);
        self.emit_label(end);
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
