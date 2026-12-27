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

use super::calls::has_pointer;
use super::mir::*;
use super::{STACK_ALIGNMENT, frame};
use crate::air::ssa;
use crate::air::tac::{self, AirStage, Section, Tac, TacArena, TacId};
use crate::mir::MirGenerator as AbstractMirGenerator;
use crate::mir::abi::abi;
use crate::mir::addressing::{
    aliased_variables, count_uses, find_foldable, pseudo_name,
};
use crate::mir::switches::{MAX_CASES_IN_TURN, group_cases};
use crate::types::{
    TypeKind, TypeRef, alignment_of, as_base_type, char_type, fits_in_register,
    int_type, is_array_type, is_char_type, is_float_type, is_fp_type,
    is_long_double_type, is_scalar_type, is_signed, long_type, pointer_type,
    size_of,
};

// Copies which would need more instructions than this call memcpy.
const MAX_COPIES: usize = 16;

// The return address and the caller's frame pointer are kept at the top of the
// frame, followed by what the stack pointer was when it's aligned. This is how
// many words that needs.
const FRAME_START: usize = 2;
const ALIGNED_FRAME_START: usize = 3;

// Where a variable is.
#[derive(Clone)]
pub enum Place {
    Reg(Reg),
    Memory(Address),
}

// How two registers have to compare for something to be true.
type Test = (Cond, Reg, Reg);

// The value of a case, and its label.
type Case = (u64, usize);

// What's kept while generating a function.
#[derive(Default)]
pub struct FunctionState {
    variables: HashMap<String, Place>,
    // The variables which have to stay in memory, as they're used by address.
    aliased: HashSet<String>,
    // How many times each variable is read.
    nr_uses: HashMap<String, usize>,
    // The variables which are only used as addresses by instructions which can
    // include them, and once they've been set, what they point at.
    foldable: HashSet<String>,
    // Pointers to variables which can't be used to go outside them.
    contained: HashSet<String>,
    pointees: HashMap<String, Address>,
    // Where the first of the extra arguments of a variadic function is, from the
    // start of those on the stack.
    pub extra_args: i64,
    // Where to put a result which is returned in memory.
    pub return_ptr: Option<Reg>,
    // The capability for the arguments on the stack, if it's needed.
    pub args_ptr: Option<Reg>,
    pub reserved: usize,
    pub outgoing: usize,
    pub stack: usize,
    pub alignment: usize,
    pub code: Vec<Inst>,
    pseudos: Vec<Pseudo>,
}

pub struct MirGenerator {
    // Whether pointers are capabilities.
    pub is_purecap: bool,
    // The size of a pointer, and so how much of an integer register is used.
    pub word: usize,
    pub tac: TacArena,
    pub function: FunctionState,
    objects: Vec<Object>,
    next_label: usize,
    // Each floating point constant, and its size.
    fp_consts: Vec<(Init, usize)>,
    jump_tables: Vec<Data>,
}

// Registers always hold all of a value, extended to 64 bits. That's from 32 bits
// with the sign, even for an unsigned int, and what's smaller is extended to 32
// bits first.
fn extend(value: u64, ty: &TypeRef) -> i64 {
    let shift = 64 - size_of(ty).min(8) as u32 * 8;
    if size_of(ty) >= 4 || is_signed(ty) {
        ((value << shift) as i64) >> shift
    } else {
        ((value << shift) >> shift) as i64
    }
}

impl MirGenerator {
    pub fn emit(&mut self, op: Op) {
        self.function.code.push(Inst::Op(op));
    }

    fn emit_label(&mut self, label: usize) {
        self.function.code.push(Inst::Label(label));
    }

    fn new_label(&mut self) -> usize {
        self.next_label += 1;
        self.next_label - 1
    }

    fn label(&self, id: TacId) -> usize {
        match &self.tac[id] {
            Tac::Meta(tac::Meta::Label(idx)) => *idx,
            _ => unreachable!(),
        }
    }

    fn pseudo(&mut self, size: usize, is_fp: bool) -> Reg {
        self.function.pseudos.push(Pseudo { size, is_fp });
        Reg::Pseudo(self.function.pseudos.len() - 1)
    }

    pub fn int_pseudo(&mut self) -> Reg {
        self.pseudo(self.word, false)
    }

    fn pseudo_for(&mut self, ty: &TypeRef) -> Reg {
        if is_fp_type(ty) {
            self.pseudo(size_of(ty), true)
        } else {
            self.int_pseudo()
        }
    }

    pub fn operand_type(&self, id: TacId) -> TypeRef {
        self.tac.operand_type(id)
    }

    fn is_fp(&self, id: TacId) -> bool {
        is_fp_type(&self.operand_type(id))
    }

    fn is_long_double(&self, id: TacId) -> bool {
        is_long_double_type(&self.operand_type(id))
    }

    pub fn load_imm(&mut self, value: i64) -> Reg {
        if value == 0 {
            return ZERO;
        }
        let reg = self.int_pseudo();
        self.emit(Op::LoadImm(reg, value));
        reg
    }

    pub fn alu(&mut self, op: AluOp, dst: Reg, lhs: Reg, rhs: Reg) {
        let is_word = false;
        self.emit(Op::Alu {
            op,
            dst,
            lhs,
            rhs,
            is_word,
        });
    }

    pub fn alu_imm(&mut self, op: AluOp, dst: Reg, lhs: Reg, imm: i64) {
        self.emit(Op::AluImm {
            op,
            dst,
            lhs,
            imm,
            is_word: false,
        });
    }

    pub fn ptr_add(&mut self, dst: Reg, base: Reg, index: Reg) {
        self.emit(Op::PtrAdd(dst, base, index));
    }

    pub fn ptr_add_imm(&mut self, dst: Reg, base: Reg, off: i64) {
        self.emit(Op::PtrAddImm(dst, base, off));
    }

    // Only the linker knows how big something is, which it uses to limit what a
    // capability for it can access. It doesn't know about local labels.
    fn symbol_name(&self, name: &str) -> String {
        match name.strip_prefix(".L") {
            Some(name) if self.is_purecap => format!("__asjcc_{name}"),
            _ => name.to_string(),
        }
    }

    // Where a symbol is. The address of one is loaded when it's a capability.
    fn symbol(&mut self, name: &str) -> Address {
        let address = Address::symbol(self.symbol_name(name));
        if !self.is_purecap {
            return address;
        }
        let reg = self.int_pseudo();
        self.emit(Op::SymAddress(reg, address));
        Address::new(reg, 0)
    }

    // Puts an address in a register.
    pub fn address_in(&mut self, dst: Reg, address: Address) {
        match address.base {
            Base::Reg(base) if address.off == 0 => {
                self.emit(Op::Move(dst, base))
            }
            Base::Reg(base) => self.ptr_add_imm(dst, base, address.off),
            Base::Sym(_) => self.emit(Op::SymAddress(dst, address)),
        }
    }

    fn address_reg(&mut self, address: Address) -> Reg {
        if let Address {
            base: Base::Reg(base),
            off: 0,
        } = address
        {
            return base;
        }
        let reg = self.int_pseudo();
        self.address_in(reg, address);
        reg
    }

    // The same address, but one which is cheap to use more than once.
    fn reusable(&mut self, address: Address) -> Address {
        match address.base {
            Base::Reg(_) => address,
            Base::Sym(_) => Address::new(self.address_reg(address), 0),
        }
    }

    pub fn stack_slot(&mut self, size: usize, alignment: usize) -> Address {
        let stack = &mut self.function.stack;
        *stack = (*stack + size).next_multiple_of(alignment);
        Address::new(FP, -(*stack as i64))
    }

    // Arrays and structs are given whole words, so that they can be copied by
    // the word.
    pub fn object_slot(&mut self, ty: &TypeRef, alignment: usize) -> Address {
        if is_scalar_type(ty) {
            return self.stack_slot(size_of(ty), alignment);
        }

        let mut size = size_of(ty).next_multiple_of(self.word);
        let mut alignment = alignment;
        if self.is_purecap {
            let bounds = bounds_alignment(size);
            size = size.next_multiple_of(bounds);
            alignment = alignment.max(bounds);
        }
        let preferred = if size >= 16 { 16 } else { 8 };
        self.stack_slot(size, alignment.max(preferred))
    }

    fn fp_const(&mut self, value: Init, size: usize) -> Address {
        let idx = self
            .fp_consts
            .iter()
            .position(|(c, _)| c.is_same_const(&value))
            .unwrap_or_else(|| {
                self.fp_consts.push((value, size));
                self.fp_consts.len() - 1
            });
        self.symbol(&format!(".LC{idx}"))
    }

    pub fn place(&mut self, id: TacId) -> Place {
        match self.tac[id].clone() {
            Tac::Operand(tac::Operand::Pseudo {
                ty,
                name,
                alignment,
            }) => {
                if let Some(place) = self.function.variables.get(&name) {
                    return place.clone();
                }
                let is_in_reg = fits_in_register(&ty)
                    && !self.function.aliased.contains(&name);
                let place = if is_in_reg {
                    Place::Reg(self.pseudo_for(&ty))
                } else {
                    Place::Memory(self.object_slot(&ty, alignment))
                };
                self.function.variables.insert(name, place.clone());
                place
            }
            Tac::Operand(tac::Operand::ThreadLocal(_, name))
                if abi().has_thread_table() =>
            {
                // This can already only be used for the variable.
                let ptr = self.int_pseudo();
                self.emit(Op::ThreadPointer(ptr, name));
                Place::Memory(Address::new(ptr, 0))
            }
            Tac::Operand(tac::Operand::ThreadLocal(ty, name)) => {
                let offset = self.int_pseudo();
                self.emit(Op::ThreadOffset(offset, name));
                let address = self.int_pseudo();
                self.ptr_add(address, TP, offset);
                let address = Address::new(address, 0);
                Place::Memory(self.bounded(address, size_of(&ty)))
            }
            Tac::Operand(tac::Operand::Sym(_, name)) => {
                Place::Memory(self.symbol(&name))
            }
            Tac::Operand(tac::Operand::LongDouble(value)) => {
                Place::Memory(self.fp_const(Init::LongDouble(value), 16))
            }
            _ => unreachable!(),
        }
    }

    // Where something is which can't be in a register.
    pub fn address_of(&mut self, id: TacId) -> Address {
        match self.place(id) {
            Place::Memory(address) => address,
            Place::Reg(_) => unreachable!(),
        }
    }

    pub fn load(&mut self, dst: Reg, address: Address, ty: &TypeRef) {
        self.emit(Op::Load {
            dst,
            address,
            size: size_of(ty),
            is_signed: is_signed(ty) || size_of(ty) >= 4,
        });
    }

    pub fn load_word(&mut self, dst: Reg, address: Address) {
        self.emit(Op::Load {
            dst,
            address,
            size: 8,
            is_signed: true,
        });
    }

    pub fn store(&mut self, src: Reg, address: Address, size: usize) {
        self.emit(Op::Store { src, address, size });
    }

    // Gets a scalar other than a long double, extended the way that its own type
    // is.
    pub fn value(&mut self, id: TacId) -> Reg {
        let ty = self.operand_type(id);
        match self.tac[id].clone() {
            Tac::Operand(tac::Operand::Integer { ty, value }) => {
                self.load_imm(extend(value, &ty))
            }
            Tac::Operand(tac::Operand::Float(value)) => {
                self.fp_value(Init::Float(value), 4)
            }
            Tac::Operand(tac::Operand::Double(value)) => {
                self.fp_value(Init::Double(value), 8)
            }
            _ => match self.place(id) {
                Place::Reg(reg) => reg,
                Place::Memory(address) => {
                    let reg = self.pseudo_for(&ty);
                    self.load(reg, address, &ty);
                    reg
                }
            },
        }
    }

    fn fp_value(&mut self, value: Init, size: usize) -> Reg {
        let reg = self.pseudo(size, true);
        if value.is_zero() {
            self.emit(Op::FpFromBits(reg, ZERO, size));
        } else {
            let address = self.fp_const(value, size);
            self.emit(Op::Load {
                dst: reg,
                address,
                size,
                is_signed: true,
            });
        }
        reg
    }

    // The value of a constant, extended the way that a type is.
    fn const_value(&self, id: TacId, ty: &TypeRef) -> Option<i64> {
        match &self.tac[id] {
            Tac::Operand(tac::Operand::Integer { value, .. }) => {
                Some(extend(*value, ty))
            }
            _ => None,
        }
    }

    // Gets a value as if it had another type. What an instruction works on isn't
    // always what its operands are.
    pub fn value_as(&mut self, id: TacId, ty: &TypeRef) -> Reg {
        if is_fp_type(ty) {
            return self.value(id);
        }
        if let Some(value) = self.const_value(id, ty) {
            return self.load_imm(value);
        }

        let from_ty = self.operand_type(id);
        let src = self.value(id);
        if is_extended_as(&from_ty, ty) {
            return src;
        }
        let dst = self.int_pseudo();
        self.convert_int(dst, src, &from_ty, ty);
        dst
    }

    // Extends the low bits of a register the way that a type is.
    fn normalise(&mut self, dst: Reg, src: Reg, ty: &TypeRef) {
        let size = size_of(ty);
        if size == 8 && self.is_purecap {
            // This only leaves the address of a capability.
            self.alu_imm(AluOp::Add, dst, src, 0);
        } else if size >= 8 {
            self.emit(Op::Move(dst, src));
        } else if size == 4 {
            self.emit(Op::AluImm {
                op: AluOp::Add,
                dst,
                lhs: src,
                imm: 0,
                is_word: true,
            });
        } else if size == 1 && !is_signed(ty) {
            self.alu_imm(AluOp::And, dst, src, 0xff);
        } else {
            let op = if is_signed(ty) {
                AluOp::ShiftRightSigned
            } else {
                AluOp::ShiftRight
            };
            let count = 64 - size as i64 * 8;
            self.alu_imm(AluOp::ShiftLeft, dst, src, count);
            self.alu_imm(op, dst, dst, count);
        }
    }

    fn convert_int(
        &mut self,
        dst: Reg,
        src: Reg,
        from: &TypeRef,
        to: &TypeRef,
    ) {
        let is_zero_extension =
            size_of(from) == 4 && size_of(to) >= 8 && !is_signed(from);
        if is_zero_extension {
            self.alu_imm(AluOp::ShiftLeft, dst, src, 32);
            self.alu_imm(AluOp::ShiftRight, dst, dst, 32);
        } else if is_extended_as(from, to) {
            self.emit(Op::Move(dst, src));
        } else {
            self.normalise(dst, src, to);
        }
    }

    // A register to put the new value of something in.
    fn target(&mut self, id: TacId) -> Reg {
        match self.place(id) {
            Place::Reg(reg) => reg,
            Place::Memory(_) => {
                let ty = self.operand_type(id);
                self.pseudo_for(&ty)
            }
        }
    }

    // This has to be done once a target has its value.
    fn set(&mut self, id: TacId, value: Reg) {
        match self.place(id) {
            Place::Reg(reg) if reg == value => {}
            Place::Reg(reg) => {
                let ty = self.operand_type(id);
                self.move_scalar(reg, value, &ty);
            }
            Place::Memory(address) => {
                let size = size_of(&self.operand_type(id));
                self.store(value, address, size);
            }
        }
    }

    pub fn move_scalar(&mut self, dst: Reg, src: Reg, ty: &TypeRef) {
        self.emit(if is_fp_type(ty) {
            Op::FpMove(dst, src, size_of(ty))
        } else {
            Op::Move(dst, src)
        });
    }

    // Loads a scalar from memory, or copies anything else.
    pub fn copy_from(&mut self, dst: TacId, address: Address) {
        let ty = self.operand_type(dst);
        if is_in_memory(&ty) {
            let to = self.address_of(dst);
            self.copy_bytes(to, address, &ty);
        } else {
            let reg = self.target(dst);
            self.load(reg, address, &ty);
            self.set(dst, reg);
        }
    }

    pub fn copy_to(&mut self, ty: &TypeRef, address: Address, src: TacId) {
        if is_in_memory(ty) {
            let from = self.address_of(src);
            self.copy_bytes(address, from, ty);
        } else {
            let value = self.value_as(src, ty);
            self.store(value, address, size_of(ty));
        }
    }

    // Copies exactly this many bytes, as what follows may not be accessible.
    pub fn copy_bytes(&mut self, dst: Address, src: Address, ty: &TypeRef) {
        let size = size_of(ty);
        // Something in a packed struct might not be aligned, which only matters
        // to capabilities.
        let word = if can_hold_pointer(ty) { self.word } else { 8 };
        let width = alignment_of(ty).min(word);
        if size.div_ceil(width) > MAX_COPIES {
            self.address_in(int_arg(0), dst);
            self.address_in(int_arg(1), src);
            self.emit(Op::LoadImm(int_arg(2), size as i64));
            self.call_library("memcpy", (0..3).map(int_arg).collect());
            return;
        }

        let (src, dst) = if size > width {
            (self.reusable(src), self.reusable(dst))
        } else {
            (src, dst)
        };
        let mut pos = 0;
        while pos < size {
            let mut width = width;
            while width > size - pos {
                width /= 2;
            }
            let reg = self.int_pseudo();
            self.emit(Op::Load {
                dst: reg,
                address: src.plus(pos),
                size: width,
                is_signed: true,
            });
            self.store(reg, dst.plus(pos), width);
            pos += width;
        }
    }

    pub fn call_library(&mut self, name: &str, args: Vec<Reg>) {
        self.emit(Op::Call(Callee::Sym(name.to_string()), args, None));
    }

    // Quad precision is done by functions, which take and return each half of a
    // number in an integer register.
    fn long_double_args(&mut self, args: &[TacId]) -> Vec<Reg> {
        let mut regs = Vec::new();
        for arg in args {
            let address = self.address_of(*arg);
            let address = self.reusable(address);
            for off in [0, 8] {
                let reg = int_arg(regs.len());
                self.load_word(reg, address.plus(off));
                regs.push(reg);
            }
        }
        regs
    }

    fn set_long_double(&mut self, dst: TacId) {
        let address = self.address_of(dst);
        let address = self.reusable(address);
        self.store(A0, address.clone(), 8);
        self.store(A1, address.plus(8), 8);
    }

    fn long_double_binary(
        &mut self,
        name: &str,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
    ) {
        let args = self.long_double_args(&[lhs, rhs]);
        self.call_library(name, args);
        self.set_long_double(dst);
    }

    fn negate_long_double(&mut self, src: TacId, dst: TacId) {
        let (from, to) = (self.address_of(src), self.address_of(dst));
        let (from, to) = (self.reusable(from), self.reusable(to));
        let [low, high, sign] = [(); 3].map(|_| self.int_pseudo());
        self.load_word(low, from.clone());
        self.load_word(high, from.plus(8));
        self.emit(Op::LoadImm(sign, i64::MIN));
        self.alu(AluOp::Xor, high, high, sign);
        self.store(low, to.clone(), 8);
        self.store(high, to.plus(8), 8);
    }

    fn fp_to_fp(&mut self, src: TacId, dst: TacId) {
        let (from, to) = (self.operand_type(src), self.operand_type(dst));

        if is_long_double_type(&to) {
            let name = if is_float_type(&from) {
                "__extendsftf2"
            } else {
                "__extenddftf2"
            };
            let value = self.value(src);
            self.move_scalar(FA0, value, &from);
            self.call_library(name, vec![FA0]);
            self.set_long_double(dst);
        } else if is_long_double_type(&from) {
            let name = if is_float_type(&to) {
                "__trunctfsf2"
            } else {
                "__trunctfdf2"
            };
            let args = self.long_double_args(&[src]);
            self.call_library(name, args);
            self.set(dst, FA0);
        } else {
            let value = self.value(src);
            let target = self.target(dst);
            self.emit(Op::FpToFp(target, value, size_of(&to)));
            self.set(dst, target);
        }
    }

    fn int_to_fp(&mut self, src: TacId, dst: TacId) {
        let (from, to) = (self.operand_type(src), self.operand_type(dst));
        // Anything smaller than an int is the same as one.
        let int_size = size_of(&from).max(4);
        let is_signed = is_signed(&from) || size_of(&from) < 4;
        let value = self.value(src);

        if is_long_double_type(&to) {
            let name = match (int_size, is_signed) {
                (4, true) => "__floatsitf",
                (4, false) => "__floatunsitf",
                (_, true) => "__floatditf",
                (_, false) => "__floatunditf",
            };
            self.emit(Op::Move(A0, value));
            self.call_library(name, vec![A0]);
            self.set_long_double(dst);
            return;
        }

        let target = self.target(dst);
        self.emit(Op::IntToFp {
            dst: target,
            src: value,
            size: size_of(&to),
            int_size,
            is_signed,
        });
        self.set(dst, target);
    }

    fn fp_to_int(&mut self, ty: &TypeRef, src: TacId, dst: TacId) {
        let from = self.operand_type(src);
        let int_size = size_of(ty).max(4);
        let is_signed = is_signed(ty);

        if is_long_double_type(&from) {
            let name = match (int_size, is_signed) {
                (4, true) => "__fixtfsi",
                (4, false) => "__fixunstfsi",
                (_, true) => "__fixtfdi",
                (_, false) => "__fixunstfdi",
            };
            let args = self.long_double_args(&[src]);
            self.call_library(name, args);
            let target = self.target(dst);
            self.normalise(target, A0, ty);
            self.set(dst, target);
            return;
        }

        let value = self.value(src);
        let target = self.target(dst);
        self.emit(Op::FpToInt {
            dst: target,
            src: value,
            size: size_of(&from),
            int_size,
            is_signed,
        });
        self.set(dst, target);
    }

    // What a pointer points at.
    fn pointee(&mut self, ptr: TacId) -> Address {
        if let Some(address) = pseudo_name(&self.tac, ptr)
            .and_then(|name| self.function.pointees.get(name))
        {
            return address.clone();
        }
        Address::new(self.value_as(ptr, &pointer_type(&char_type())), 0)
    }

    // Limits a pointer to something of this size.
    pub fn bounded(&mut self, address: Address, size: usize) -> Address {
        if !self.is_purecap || size == 0 {
            return address;
        }
        let size = size.next_multiple_of(bounds_alignment(size));
        let base = self.address_reg(address);
        let reg = self.int_pseudo();
        self.emit(Op::PtrBounds(reg, base, size));
        Address::new(reg, 0)
    }

    fn get_addr(&mut self, src: TacId, dst: TacId) {
        let mut address = self.address_of(src);
        let is_contained = pseudo_name(&self.tac, dst)
            .is_some_and(|name| self.function.contained.contains(name));
        // Anything else already has bounds.
        if pseudo_name(&self.tac, src).is_some() && !is_contained {
            let size = size_of(&self.operand_type(src));
            address = self.bounded(address, size);
        }
        self.set_pointee(dst, address);
    }

    // Points a variable at something in memory.
    fn set_pointee(&mut self, ptr: TacId, address: Address) {
        if let Some(name) = pseudo_name(&self.tac, ptr)
            && self.function.foldable.contains(name)
        {
            self.function.pointees.insert(name.to_string(), address);
            return;
        }

        let target = self.target(ptr);
        self.address_in(target, address);
        self.set(ptr, target);
    }

    // Whether an offset can be added when an address is used, instead of now.
    fn can_defer(&self, off: i64) -> bool {
        !self.is_purecap || fits_imm(off)
    }

    fn add_ptr(&mut self, lhs: TacId, rhs: TacId, scale: usize, dst: TacId) {
        let long_ty = long_type(true);
        let object = self.pointee(lhs);

        if let Some(index) = self.const_value(rhs, &long_ty) {
            let distance = index.wrapping_mul(scale as i64);
            let off = object.off.wrapping_add(distance);
            // The linker has to be able to add this to a symbol's address.
            if (-(1 << 20)..1 << 20).contains(&off) && self.can_defer(off) {
                let address = Address { off, ..object };
                self.set_pointee(dst, address);
                return;
            }
        }

        let object = self.reusable(object);
        let Base::Reg(base) = object.base else {
            unreachable!()
        };
        let mut index = self.value_as(rhs, &long_ty);
        if scale != 1 {
            let scaled = self.int_pseudo();
            if scale.is_power_of_two() {
                let count = scale.trailing_zeros() as i64;
                self.alu_imm(AluOp::ShiftLeft, scaled, index, count);
            } else {
                let scale = self.load_imm(scale as i64);
                self.alu(AluOp::Mul, scaled, index, scale);
            }
            index = scaled;
        }
        let address = self.int_pseudo();
        self.ptr_add(address, base, index);
        self.set_pointee(dst, Address::new(address, object.off));
    }

    // The result of an operation on something smaller than an int could have too
    // many bits.
    fn set_result(&mut self, dst: TacId, value: Reg, ty: &TypeRef) {
        if size_of(ty) < 4 {
            self.normalise(value, value, ty);
        }
        self.set(dst, value);
    }

    fn int_binary(&mut self, op: AluOp, lhs: TacId, rhs: TacId, dst: TacId) {
        let ty = self.operand_type(dst);
        let v0 = self.value_as(lhs, &ty);
        let is_word = size_of(&ty) < 8
            && !matches!(op, AluOp::And | AluOp::Or | AluOp::Xor);

        let immediate = self.const_value(rhs, &ty).and_then(|value| match op {
            AluOp::Sub => Some((AluOp::Add, value.wrapping_neg())),
            AluOp::Mul if value > 0 && value & (value - 1) == 0 => {
                Some((AluOp::ShiftLeft, value.trailing_zeros() as i64))
            }
            AluOp::Add | AluOp::And | AluOp::Or | AluOp::Xor => {
                Some((op, value))
            }
            _ => None,
        });

        if let Some((op, imm)) = immediate
            && fits_imm(imm)
        {
            let target = self.target(dst);
            self.emit(Op::AluImm {
                op,
                dst: target,
                lhs: v0,
                imm,
                is_word,
            });
            self.set_result(dst, target, &ty);
            return;
        }

        let v1 = self.value_as(rhs, &ty);
        let target = self.target(dst);
        self.emit(Op::Alu {
            op,
            dst: target,
            lhs: v0,
            rhs: v1,
            is_word,
        });
        self.set_result(dst, target, &ty);
    }

    fn shift(&mut self, op: AluOp, lhs: TacId, rhs: TacId, dst: TacId) {
        let ty = self.operand_type(dst);
        let is_word = size_of(&ty) < 8;
        let v0 = self.value_as(lhs, &ty);

        if let Some(count) = self.const_value(rhs, &long_type(true)) {
            let target = self.target(dst);
            self.emit(Op::AluImm {
                op,
                dst: target,
                lhs: v0,
                imm: count & if is_word { 31 } else { 63 },
                is_word,
            });
            self.set_result(dst, target, &ty);
            return;
        }

        let v1 = self.value(rhs);
        let target = self.target(dst);
        self.emit(Op::Alu {
            op,
            dst: target,
            lhs: v0,
            rhs: v1,
            is_word,
        });
        self.set_result(dst, target, &ty);
    }

    fn arithmetic(
        &mut self,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
        op: AluOp,
        fp_op: FpOp,
    ) {
        if self.is_long_double(dst) {
            let name = match fp_op {
                FpOp::Add => "__addtf3",
                FpOp::Sub => "__subtf3",
                FpOp::Mul => "__multf3",
                FpOp::Div => "__divtf3",
            };
            self.long_double_binary(name, lhs, rhs, dst);
        } else if self.is_fp(dst) {
            let size = size_of(&self.operand_type(dst));
            let (v0, v1) = (self.value(lhs), self.value(rhs));
            let target = self.target(dst);
            self.emit(Op::Fp {
                op: fp_op,
                dst: target,
                lhs: v0,
                rhs: v1,
                size,
            });
            self.set(dst, target);
        } else {
            self.int_binary(op, lhs, rhs, dst);
        }
    }

    // The only use for this with floating point is to change the sign.
    fn negate_fp(&mut self, src: TacId, dst: TacId) {
        let size = size_of(&self.operand_type(dst));
        let value = self.value(src);
        let target = self.target(dst);
        self.emit(Op::FpNeg(target, value, size));
        self.set(dst, target);
    }

    fn fp_test(
        &mut self,
        op: FpCompare,
        v0: Reg,
        v1: Reg,
        ty: &TypeRef,
    ) -> Test {
        let result = self.int_pseudo();
        self.emit(Op::FpCompare {
            op,
            dst: result,
            lhs: v0,
            rhs: v1,
            size: size_of(ty),
        });
        (Cond::NotEqual, result, ZERO)
    }

    // The result of these compares with zero as the numbers do with each other,
    // and says that it isn't true if either is a NaN.
    fn long_double_test(&mut self, name: &str, lhs: TacId, rhs: TacId) -> Reg {
        let args = self.long_double_args(&[lhs, rhs]);
        self.call_library(name, args);
        let result = self.int_pseudo();
        self.normalise(result, A0, &int_type(true));
        result
    }

    fn is_zero(&mut self, src: TacId) -> Test {
        let ty = self.operand_type(src);

        if is_long_double_type(&ty) {
            let mut args = self.long_double_args(&[src]);
            for idx in [2, 3] {
                self.emit(Op::LoadImm(int_arg(idx), 0));
                args.push(int_arg(idx));
            }
            self.call_library("__eqtf2", args);
            let result = self.int_pseudo();
            self.emit(Op::Move(result, A0));
            (Cond::Equal, result, ZERO)
        } else if is_fp_type(&ty) {
            let value = self.value(src);
            let zero = self.pseudo(size_of(&ty), true);
            self.emit(Op::FpFromBits(zero, ZERO, size_of(&ty)));
            self.fp_test(FpCompare::Equal, value, zero, &ty)
        } else {
            (Cond::Equal, self.value(src), ZERO)
        }
    }

    fn is_equal(&mut self, lhs: TacId, rhs: TacId) -> Test {
        let ty = self.operand_type(lhs);
        if is_long_double_type(&ty) {
            let result = self.long_double_test("__eqtf2", lhs, rhs);
            return (Cond::Equal, result, ZERO);
        }

        let v0 = self.value(lhs);
        let v1 = self.value_as(rhs, &ty);
        if is_fp_type(&ty) {
            self.fp_test(FpCompare::Equal, v0, v1, &ty)
        } else {
            (Cond::Equal, v0, v1)
        }
    }

    // Whether the left operand is less than the right one, or could be the same.
    fn is_less(
        &mut self,
        ty: &TypeRef,
        lhs: TacId,
        rhs: TacId,
        or_equal: bool,
    ) -> Test {
        let operand_ty = self.operand_type(lhs);
        if is_long_double_type(&operand_ty) {
            return if or_equal {
                let result = self.long_double_test("__letf2", lhs, rhs);
                (Cond::GreaterOrEq, ZERO, result)
            } else {
                let result = self.long_double_test("__lttf2", lhs, rhs);
                (Cond::Less, result, ZERO)
            };
        }

        if is_fp_type(&operand_ty) {
            let (v0, v1) = (self.value(lhs), self.value(rhs));
            let op = if or_equal {
                FpCompare::LessOrEq
            } else {
                FpCompare::Less
            };
            return self.fp_test(op, v0, v1, &operand_ty);
        }

        // Constants can have a different sign to the operation.
        let v0 = self.value_as(lhs, ty);
        let v1 = self.value_as(rhs, ty);
        match (is_signed(ty), or_equal) {
            (true, false) => (Cond::Less, v0, v1),
            (true, true) => (Cond::GreaterOrEq, v1, v0),
            (false, false) => (Cond::LessUnsigned, v0, v1),
            (false, true) => (Cond::GreaterOrEqUnsigned, v1, v0),
        }
    }

    // Does a comparison, returning when it's true.
    fn comparison(&mut self, op: &tac::Op) -> Test {
        match op {
            tac::Op::Not { src, .. } => self.is_zero(*src),
            tac::Op::Equal { lhs, rhs, .. } => self.is_equal(*lhs, *rhs),
            tac::Op::NotEq { lhs, rhs, .. } => {
                let (cond, v0, v1) = self.is_equal(*lhs, *rhs);
                (cond.negated(), v0, v1)
            }
            tac::Op::Less { ty, lhs, rhs, .. } => {
                self.is_less(ty, *lhs, *rhs, false)
            }
            tac::Op::LessOrEq { ty, lhs, rhs, .. } => {
                self.is_less(ty, *lhs, *rhs, true)
            }
            tac::Op::Greater { ty, lhs, rhs, .. } => {
                self.is_less(ty, *rhs, *lhs, false)
            }
            tac::Op::GreaterOrEq { ty, lhs, rhs, .. } => {
                self.is_less(ty, *rhs, *lhs, true)
            }
            _ => unreachable!(),
        }
    }

    fn store_test(&mut self, (cond, lhs, rhs): Test, dst: TacId) {
        let target = self.target(dst);

        let (op, is_negated) = match cond {
            Cond::Equal | Cond::NotEqual => {
                let difference = if rhs == ZERO {
                    lhs
                } else {
                    let difference = self.int_pseudo();
                    self.alu(AluOp::Xor, difference, lhs, rhs);
                    difference
                };
                if cond == Cond::Equal {
                    self.alu_imm(AluOp::LessUnsigned, target, difference, 1);
                } else {
                    self.alu(AluOp::LessUnsigned, target, ZERO, difference);
                }
                self.set(dst, target);
                return;
            }
            Cond::Less => (AluOp::Less, false),
            Cond::GreaterOrEq => (AluOp::Less, true),
            Cond::LessUnsigned => (AluOp::LessUnsigned, false),
            Cond::GreaterOrEqUnsigned => (AluOp::LessUnsigned, true),
        };
        self.alu(op, target, lhs, rhs);
        if is_negated {
            self.alu_imm(AluOp::Xor, target, target, 1);
        }
        self.set(dst, target);
    }

    fn branch(&mut self, (cond, lhs, rhs): Test, label: usize) {
        self.emit(Op::Branch {
            cond,
            lhs,
            rhs,
            label,
        });
    }

    fn jump_if_zero(&mut self, expr: TacId, label: TacId, is_zero: bool) {
        let (cond, v0, v1) = self.is_zero(expr);
        let cond = if is_zero { cond } else { cond.negated() };
        self.branch((cond, v0, v1), self.label(label));
    }

    // A comparison only needs its result to be stored if it's used by anything
    // other than a jump which comes straight after.
    fn compare_and_jump(&mut self, id: TacId, next: Option<TacId>) -> bool {
        let (Tac::Op(op), Some(Tac::Op(jump))) =
            (&self.tac[id], next.map(|next| &self.tac[next]))
        else {
            return false;
        };
        let (expr, label, when) = match jump {
            tac::Op::JumpOnZero { expr, label } => (*expr, *label, false),
            tac::Op::JumpOnNotZero { expr, label } => (*expr, *label, true),
            _ => return false,
        };
        let is_only_use = op.is_comparison()
            && op.target().is_some_and(|dst| {
                pseudo_name(&self.tac, dst).is_some_and(|name| {
                    pseudo_name(&self.tac, expr) == Some(name)
                        && self.function.nr_uses.get(name) == Some(&1)
                })
            });
        if !is_only_use {
            return false;
        }

        let op = op.clone();
        let (cond, v0, v1) = self.comparison(&op);
        let cond = if when { cond } else { cond.negated() };
        self.branch((cond, v0, v1), self.label(label));
        true
    }

    fn switch(
        &mut self,
        ty: &TypeRef,
        expr: TacId,
        cases: &[(u64, TacId)],
        default: TacId,
    ) {
        let value = self.value_as(expr, ty);
        let default = self.label(default);
        let mut cases: Vec<Case> = cases
            .iter()
            .map(|(value, label)| (*value, self.label(*label)))
            .collect();

        if is_signed(ty) {
            cases.sort_by_key(|(value, _)| *value as i64);
        } else {
            cases.sort_by_key(|(value, _)| *value);
        }

        // An address in a table would have to be a capability, so the cases are
        // always compared.
        let groups = if self.is_purecap {
            cases.chunks(1).collect()
        } else {
            group_cases(&cases)
        };
        self.switch_groups(ty, value, &groups, default);
    }

    fn switch_groups(
        &mut self,
        ty: &TypeRef,
        value: Reg,
        groups: &[&[Case]],
        default: usize,
    ) {
        if groups.len() > MAX_CASES_IN_TURN {
            let (low, high) = groups.split_at(groups.len() / 2);
            let label = self.new_label();
            let middle = self.load_imm(extend(high[0][0].0, ty));
            let cond = if is_signed(ty) {
                Cond::GreaterOrEq
            } else {
                Cond::GreaterOrEqUnsigned
            };
            self.branch((cond, value, middle), label);
            self.switch_groups(ty, value, low, default);
            self.emit_label(label);
            self.switch_groups(ty, value, high, default);
            return;
        }

        for group in groups {
            if let [(case, label)] = group {
                let case = self.load_imm(extend(*case, ty));
                self.branch((Cond::Equal, value, case), *label);
            } else {
                let next = self.new_label();
                self.jump_table(ty, value, group, default, next);
                self.emit_label(next);
            }
        }
        self.emit(Op::Jump(default));
    }

    // Jumps to the next label if the value is outside of the table.
    fn jump_table(
        &mut self,
        ty: &TypeRef,
        value: Reg,
        cases: &[Case],
        default: usize,
        next: usize,
    ) {
        let first = cases[0].0;
        let last = cases[cases.len() - 1].0.wrapping_sub(first);

        // Those below the first will be too big once it's been subtracted.
        let first_value = self.load_imm(extend(first, ty));
        let offset = self.int_pseudo();
        self.emit(Op::Alu {
            op: AluOp::Sub,
            dst: offset,
            lhs: value,
            rhs: first_value,
            is_word: size_of(ty) < 8,
        });
        let last_value = self.load_imm(last as i64);
        self.branch((Cond::LessUnsigned, last_value, offset), next);

        let mut labels = vec![default; last as usize + 1];
        for (case, label) in cases {
            labels[case.wrapping_sub(first) as usize] = *label;
        }
        let name = format!(".LJ{}", self.jump_tables.len());
        self.jump_tables.push(Data {
            name: name.clone(),
            is_global: false,
            section: Section::ReadOnly,
            inits: labels.iter().map(|label| Init::Label(*label)).collect(),
            alignment: 8,
            size: labels.len() * 8,
        });

        let table = self.address_reg(Address::symbol(name));
        let [scaled, entry, target] = [(); 3].map(|_| self.int_pseudo());
        self.alu_imm(AluOp::ShiftLeft, scaled, offset, 3);
        self.ptr_add(entry, table, scaled);
        self.load_word(target, Address::new(entry, 0));

        labels.sort();
        labels.dedup();
        self.emit(Op::JumpReg(target, labels));
    }

    fn op(&mut self, op: &tac::Op) {
        match op {
            tac::Op::Inv { src, dst } => {
                let ty = self.operand_type(*dst);
                let value = self.value_as(*src, &ty);
                let target = self.target(*dst);
                self.alu_imm(AluOp::Xor, target, value, -1);
                self.set_result(*dst, target, &ty);
            }
            tac::Op::Neg { src, dst, .. } if self.is_long_double(*dst) => {
                self.negate_long_double(*src, *dst)
            }
            tac::Op::Neg { src, dst, .. } if self.is_fp(*dst) => {
                self.negate_fp(*src, *dst)
            }
            tac::Op::Neg { src, dst, .. } => {
                let ty = self.operand_type(*dst);
                let value = self.value_as(*src, &ty);
                let target = self.target(*dst);
                self.emit(Op::Alu {
                    op: AluOp::Sub,
                    dst: target,
                    lhs: ZERO,
                    rhs: value,
                    is_word: size_of(&ty) < 8,
                });
                self.set_result(*dst, target, &ty);
            }
            tac::Op::Add { lhs, rhs, dst, .. } => {
                self.arithmetic(*lhs, *rhs, *dst, AluOp::Add, FpOp::Add)
            }
            tac::Op::Sub { lhs, rhs, dst, .. } => {
                self.arithmetic(*lhs, *rhs, *dst, AluOp::Sub, FpOp::Sub)
            }
            tac::Op::Mul { lhs, rhs, dst, .. } => {
                self.arithmetic(*lhs, *rhs, *dst, AluOp::Mul, FpOp::Mul)
            }
            tac::Op::Div { ty, lhs, rhs, dst } => {
                let op = if is_signed(ty) {
                    AluOp::Div
                } else {
                    AluOp::DivUnsigned
                };
                self.arithmetic(*lhs, *rhs, *dst, op, FpOp::Div)
            }
            tac::Op::Mod { ty, lhs, rhs, dst } => {
                let op = if is_signed(ty) {
                    AluOp::Rem
                } else {
                    AluOp::RemUnsigned
                };
                self.int_binary(op, *lhs, *rhs, *dst)
            }
            tac::Op::Xor { lhs, dst, .. } if self.is_fp(*dst) => {
                self.negate_fp(*lhs, *dst)
            }
            tac::Op::Xor { lhs, rhs, dst, .. } => {
                self.int_binary(AluOp::Xor, *lhs, *rhs, *dst)
            }
            tac::Op::And { lhs, rhs, dst, .. } => {
                self.int_binary(AluOp::And, *lhs, *rhs, *dst)
            }
            tac::Op::Or { lhs, rhs, dst, .. } => {
                self.int_binary(AluOp::Or, *lhs, *rhs, *dst)
            }
            tac::Op::LeftShift { lhs, rhs, dst } => {
                self.shift(AluOp::ShiftLeft, *lhs, *rhs, *dst)
            }
            tac::Op::RightShift { ty, lhs, rhs, dst } => {
                let op = if is_signed(ty) {
                    AluOp::ShiftRightSigned
                } else {
                    AluOp::ShiftRight
                };
                self.shift(op, *lhs, *rhs, *dst)
            }
            tac::Op::AddPtr {
                lhs,
                rhs,
                scale,
                dst,
            } => self.add_ptr(*lhs, *rhs, *scale, *dst),
            tac::Op::Capability {
                op,
                src,
                argument,
                dst,
            } => {
                let src = self.value(*src);
                let argument = argument.map(|id| self.value(id));
                let result = self.int_pseudo();
                self.emit(Op::Capability {
                    op: *op,
                    dst: result,
                    src,
                    argument,
                });
                self.set(*dst, result);
            }
            tac::Op::Not { dst, .. }
            | tac::Op::Equal { dst, .. }
            | tac::Op::NotEq { dst, .. }
            | tac::Op::Less { dst, .. }
            | tac::Op::LessOrEq { dst, .. }
            | tac::Op::Greater { dst, .. }
            | tac::Op::GreaterOrEq { dst, .. } => {
                let test = self.comparison(op);
                self.store_test(test, *dst);
            }
            // The type of the operation isn't always that of the operands.
            tac::Op::Copy { src, dst, .. } => {
                let ty = self.operand_type(*dst);
                if is_in_memory(&ty) {
                    let to = self.address_of(*dst);
                    self.copy_to(&ty, to, *src);
                } else {
                    let value = self.value_as(*src, &ty);
                    self.set(*dst, value);
                }
            }
            tac::Op::CopyToOffset { ty, src, dst, off } => {
                let address = self.address_of(*dst).plus(*off);
                self.copy_to(ty, address, *src);
            }
            tac::Op::CopyFromOffset { src, off, dst, .. } => {
                let address = self.address_of(*src).plus(*off);
                self.copy_from(*dst, address);
            }
            tac::Op::Load { src, dst, .. } => {
                let address = self.pointee(*src);
                self.copy_from(*dst, address);
            }
            tac::Op::Store { ty, src, dst } => {
                let address = self.pointee(*dst);
                self.copy_to(ty, address, *src);
            }
            tac::Op::GetAddr { src, dst, .. } => self.get_addr(*src, *dst),
            tac::Op::VaStart { list } => self.va_start(*list),
            tac::Op::VaArg { ty, list, dst } => self.va_arg(ty, *list, *dst),
            tac::Op::Truncate { src, dst, .. }
            | tac::Op::ZeroExt { src, dst, .. }
            | tac::Op::SignExt { src, dst, .. } => {
                let from = self.operand_type(*src);
                let to = self.operand_type(*dst);
                let value = self.value(*src);
                let target = self.target(*dst);
                self.convert_int(target, value, &from, &to);
                self.set(*dst, target);
            }
            tac::Op::FpToInt { ty, src, dst }
            | tac::Op::FpToUlong { ty, src, dst } => {
                self.fp_to_int(ty, *src, *dst)
            }
            tac::Op::FpToFp { src, dst } => self.fp_to_fp(*src, *dst),
            tac::Op::IntToFp { src, dst } => self.int_to_fp(*src, *dst),
            tac::Op::Jump(label) => self.emit(Op::Jump(self.label(*label))),
            tac::Op::JumpOnZero { expr, label } => {
                self.jump_if_zero(*expr, *label, true)
            }
            tac::Op::JumpOnNotZero { expr, label } => {
                self.jump_if_zero(*expr, *label, false)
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
            } => self.call(ty, *func, args, *nr_named, *dst),
            tac::Op::Return(ty, value) => self.return_stmt(ty, *value),
            // These were removed before starting.
            tac::Op::Phi { .. } => unreachable!(),
        }
    }

    fn function(
        &mut self,
        name: String,
        is_global: bool,
        return_ty: &TypeRef,
        alignment: usize,
        params: &[TacId],
        body: &[TacId],
    ) {
        let aliased = aliased_variables(&self.tac, params, body);
        let nr_uses = count_uses(&self.tac, body);
        let foldable = find_foldable(&self.tac, body, &nr_uses, &aliased);
        let (contained, alignment) = if self.is_purecap {
            let contained = find_contained(&self.tac, body, &foldable);
            let bounds = bounds_alignment(largest_object(&self.tac, body));
            (contained, alignment.max(bounds))
        } else {
            (HashSet::new(), alignment)
        };
        let is_aligned = alignment > STACK_ALIGNMENT;
        self.function = FunctionState {
            aliased,
            nr_uses,
            foldable,
            contained,
            alignment: alignment.max(STACK_ALIGNMENT),
            stack: if is_aligned {
                (ALIGNED_FRAME_START * self.word).next_multiple_of(32)
            } else {
                FRAME_START * self.word
            },
            ..FunctionState::default()
        };

        let is_variadic = body.iter().any(|id| {
            matches!(self.tac[*id], Tac::Op(tac::Op::VaStart { .. }))
        });
        self.receive_params(return_ty, params, is_variadic);

        let mut ops = body.iter().copied().peekable();
        while let Some(id) = ops.next() {
            if self.compare_and_jump(id, ops.peek().copied()) {
                ops.next();
            } else {
                self.lower_node(id);
            }
        }

        let state = std::mem::take(&mut self.function);
        let mut func = Function {
            name,
            is_global,
            code: state.code,
            pseudos: state.pseudos,
            stack: state.stack,
            outgoing: state.outgoing,
            reserved: state.reserved,
            has_args_ptr: state.args_ptr.is_some(),
            alignment: state.alignment,
            word: self.word,
            saved: Vec::new(),
        };
        frame::finish(&mut func);
        self.objects.push(Object::Function(func));
    }

    fn static_init(&self, init: TacId) -> Init {
        let Tac::Object(tac::Object::StaticInit(ty, value)) = &self.tac[init]
        else {
            unreachable!()
        };
        let Tac::Operand(value) = &self.tac[*value] else {
            unreachable!()
        };

        match value {
            tac::Operand::Integer { ty, value } => Init::Integer {
                size: size_of(ty),
                value: *value,
            },
            tac::Operand::Float(value) => Init::Float(*value),
            tac::Operand::Double(value) => Init::Double(*value),
            tac::Operand::LongDouble(value) => Init::LongDouble(*value),
            tac::Operand::Str(value) => Init::String {
                size: size_of(ty),
                value: value.clone(),
            },
            tac::Operand::SubObject { base, off } => {
                let Tac::Operand(tac::Operand::Sym(_, name)) = &self.tac[*base]
                else {
                    unreachable!()
                };
                Init::Sym {
                    name: self.symbol_name(name),
                    off: *off as i64,
                    is_capability: self.is_purecap && has_pointer(ty),
                }
            }
            _ => unreachable!(),
        }
    }

    fn lower_node(&mut self, node: TacId) {
        match self.tac[node].clone() {
            Tac::Object(tac::Object::Function {
                name,
                global,
                return_ty,
                alignment,
                params,
                tac,
            }) => self
                .function(name, global, &return_ty, alignment, &params, &tac),
            Tac::Object(tac::Object::Data {
                ty,
                name,
                global,
                section,
                alignment,
                init,
            }) => {
                let Tac::Object(tac::Object::StaticInitList(inits)) =
                    &self.tac[init]
                else {
                    unreachable!()
                };
                let inits =
                    inits.iter().map(|init| self.static_init(*init)).collect();
                let is_large = is_array_type(&ty) && size_of(&ty) >= 16;
                let mut size = size_of(&ty);
                let mut alignment = alignment;
                if self.is_purecap {
                    let bounds = bounds_alignment(size);
                    size = size.next_multiple_of(bounds);
                    alignment = alignment.max(bounds);
                }
                self.objects.push(Object::Data(Data {
                    name: self.symbol_name(&name),
                    is_global: global,
                    section,
                    inits,
                    alignment: if is_large {
                        alignment.max(16)
                    } else {
                        alignment
                    },
                    size,
                }));
            }
            Tac::Meta(tac::Meta::Label(idx)) => self.emit_label(idx),
            Tac::Meta(tac::Meta::Line(_)) => {}
            Tac::Op(op) => self.op(&op),
            _ => unreachable!(),
        }
    }
}

// Whether a copy of something could need to keep a pointer which is in it. That
// includes any bytes, which could have been used for anything.
fn can_hold_pointer(ty: &TypeRef) -> bool {
    match &ty.kind {
        TypeKind::Array(_) => {
            let elem_ty = as_base_type(ty);
            is_char_type(&elem_ty) || can_hold_pointer(&elem_ty)
        }
        TypeKind::Struct(def) => {
            def.members().iter().any(|m| can_hold_pointer(&m.ty))
        }
        _ => has_pointer(ty),
    }
}

// What the size and address of something has to be a multiple of for the bounds
// of a capability to be exact.
fn bounds_alignment(size: usize) -> usize {
    if size < 4096 {
        return 1;
    }
    let mut alignment = 8;
    while size.div_ceil(alignment) > 1023 {
        alignment *= 2;
    }
    alignment
}

// This includes the variables which are only used through a pointer, and what a
// call returns even if that isn't used.
fn largest_object(tac: &TacArena, body: &[TacId]) -> usize {
    let size_of_objects = |op: &tac::Op| {
        let pointee = match op {
            tac::Op::GetAddr { src, .. } => Some(*src),
            _ => None,
        };
        let result = match op {
            tac::Op::Call { ty, .. } => size_of(ty),
            _ => 0,
        };
        op.sources()
            .into_iter()
            .chain(op.target())
            .chain(pointee)
            .filter(|id| pseudo_name(tac, *id).is_some())
            .map(|id| size_of(&tac.operand_type(id)))
            .fold(result, usize::max)
    };
    body.iter()
        .filter_map(|id| match &tac[*id] {
            Tac::Op(op) => Some(size_of_objects(op)),
            _ => None,
        })
        .max()
        .unwrap_or(0)
}

// Finds the pointers to variables which are only ever used at a known offset
// that's inside the variable, which are fine without bounds.
fn find_contained(
    tac: &TacArena,
    body: &[TacId],
    foldable: &HashSet<String>,
) -> HashSet<String> {
    struct Pointer<'a> {
        origin: &'a str,
        size: usize,
        off: i64,
    }
    let mut pointers: HashMap<&str, Pointer> = HashMap::new();
    let mut origins = HashSet::new();
    let mut escaped = HashSet::new();

    let foldable_name =
        |id| pseudo_name(tac, id).filter(|name| foldable.contains(*name));

    for id in body {
        let Tac::Op(op) = &tac[*id] else {
            continue;
        };
        let (ptr, size) = match op {
            tac::Op::GetAddr { src, dst, .. } => {
                if let Some(origin) = foldable_name(*dst) {
                    let size = size_of(&tac.operand_type(*src));
                    let off = 0;
                    pointers.insert(origin, Pointer { origin, size, off });
                    origins.insert(origin);
                }
                continue;
            }
            tac::Op::AddPtr {
                lhs,
                rhs,
                scale,
                dst,
            } => {
                let Some(ptr) =
                    pseudo_name(tac, *lhs).and_then(|p| pointers.get(p))
                else {
                    continue;
                };
                let Pointer { origin, size, off } = *ptr;
                match (&tac[*rhs], foldable_name(*dst)) {
                    (
                        Tac::Operand(tac::Operand::Integer { ty, value }),
                        Some(name),
                    ) => {
                        let distance =
                            extend(*value, ty).wrapping_mul(*scale as i64);
                        let off = off.wrapping_add(distance);
                        pointers.insert(name, Pointer { origin, size, off });
                    }
                    _ => {
                        escaped.insert(origin);
                    }
                }
                continue;
            }
            tac::Op::Load { src, dst, .. } => {
                (*src, size_of(&tac.operand_type(*dst)))
            }
            tac::Op::Store { ty, dst, .. } => (*dst, size_of(ty)),
            _ => continue,
        };

        if let Some(ptr) = pseudo_name(tac, ptr).and_then(|p| pointers.get(p))
            && (ptr.off < 0 || ptr.off as usize + size > ptr.size)
        {
            escaped.insert(ptr.origin);
        }
    }

    origins
        .difference(&escaped)
        .map(|s| s.to_string())
        .collect()
}

// Whether a register which holds a value of one type is the same as it would be
// after converting it to another.
fn is_extended_as(from: &TypeRef, to: &TypeRef) -> bool {
    let (from_size, to_size) = (size_of(from), size_of(to));
    match from_size.cmp(&to_size) {
        std::cmp::Ordering::Less if from_size == 4 => is_signed(from),
        std::cmp::Ordering::Less => {
            !is_signed(from) || is_signed(to) || to_size >= 4
        }
        std::cmp::Ordering::Equal => {
            from_size >= 4 || is_signed(from) == is_signed(to)
        }
        std::cmp::Ordering::Greater => false,
    }
}

// Whether values of a type are always kept in memory.
pub fn is_in_memory(ty: &TypeRef) -> bool {
    !is_scalar_type(ty) || is_long_double_type(ty)
}

impl AbstractMirGenerator for MirGenerator {
    type Mir = Program;

    fn new() -> Self {
        let word = abi().pointer_size();
        Self {
            is_purecap: word == 16,
            word,
            tac: TacArena {
                arena: vec![],
                top_level: vec![],
                keep_variables: false,
            },
            function: FunctionState::default(),
            objects: Vec::new(),
            next_label: 0,
            fp_consts: Vec::new(),
            jump_tables: Vec::new(),
        }
    }

    fn lower(&mut self, mut stage: AirStage) -> Self::Mir {
        ssa::remove_phis(&mut stage);
        self.tac = stage.tac;
        self.next_label = self.tac.next_label();
        for id in std::mem::take(&mut self.tac.top_level) {
            self.lower_node(id);
        }

        let consts = std::mem::take(&mut self.fp_consts);
        for (idx, (init, size)) in consts.into_iter().enumerate() {
            let data = Data {
                name: self.symbol_name(&format!(".LC{idx}")),
                is_global: false,
                section: Section::ReadOnly,
                inits: vec![init],
                alignment: size,
                size,
            };
            self.objects.push(Object::Data(data));
        }
        let tables = std::mem::take(&mut self.jump_tables);
        self.objects.extend(tables.into_iter().map(Object::Data));

        Program {
            is_purecap: self.is_purecap,
            objects: std::mem::take(&mut self.objects),
        }
    }
}
