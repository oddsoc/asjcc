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
// How arguments and results are passed, which is the same for a result as it is
// for a first argument.

use super::lower::{MirGenerator, Place, is_in_memory};
use super::mir::*;
use crate::abi::abi;
use crate::air::cfg::returns_twice;
use crate::air::{self, Air, AirId};
use crate::mir::lower::Lower;
use crate::mir::switches::new_label;
use crate::types::{
    BitField, TypeKind, TypeRef, alignment_of, as_base_type, has_pointer,
    is_fp_type, is_function_type, is_in_parts, is_scalar_type, is_signed,
    size_of,
};

#[derive(Debug, Clone, Copy)]
enum Location {
    Reg(Reg),
    // An offset into the arguments on the stack.
    Stack(usize),
}

// Part of a value, and where it goes.
#[derive(Debug, Clone, Copy)]
struct Piece {
    off: usize,
    size: usize,
    is_signed: bool,
    location: Location,
}

impl Piece {
    // Results are only ever in registers, as are the arguments of a tail call.
    fn reg(&self) -> Reg {
        match self.location {
            Location::Reg(reg) => reg,
            Location::Stack(_) => unreachable!(),
        }
    }
}

#[derive(Debug)]
enum Passing {
    Pieces(Vec<Piece>),
    // What's passed is a pointer to a copy of it.
    Reference(Location),
}

// Gives out the registers and then the stack.
#[derive(Default)]
struct Assigner {
    is_purecap: bool,
    has_bounded_args: bool,
    nr_int: usize,
    nr_fp: usize,
    stack: usize,
}

struct Field {
    off: usize,
    size: usize,
    is_fp: bool,
    is_signed: bool,
}

// A bit-field counts as an integer, even without a name. What's loaded for it is
// only the bytes which it's in, as the rest of its unit could be something else.
fn bit_field(bits: &BitField, off: usize) -> Field {
    let start = bits.start / 8;
    Field {
        off: off + start,
        size: (bits.end().div_ceil(8) - start).next_power_of_two(),
        is_fp: false,
        is_signed: true,
    }
}

// Finds the scalars in a type, returning false if it can't be passed as them.
// Only up to two can be, so it stops when there are any more.
fn flatten(ty: &TypeRef, off: usize, fields: &mut Vec<Field>) -> bool {
    match &ty.kind {
        TypeKind::Struct(def) => {
            if def.is_union {
                return false;
            }
            for bits in def.unnamed_bit_fields() {
                fields.push(bit_field(bits, off));
            }
            def.members().iter().all(|member| {
                if let Some(bits) = &member.bits {
                    fields.push(bit_field(bits, off));
                    return true;
                }
                flatten(&member.ty, off + member.offset, fields)
            })
        }
        TypeKind::Array(len) => {
            let elem_ty = as_base_type(ty);
            (0..*len).all(|idx| {
                let off = off + idx * size_of(&elem_ty);
                size_of(&elem_ty) == 0 || flatten(&elem_ty, off, fields)
            })
        }
        TypeKind::Complex => {
            let part_ty = as_base_type(ty);
            [0, size_of(&part_ty)]
                .iter()
                .all(|part| flatten(&part_ty, off + part, fields))
        }
        // Pointers don't count as integers here.
        TypeKind::LongDouble | TypeKind::Pointer | TypeKind::IntCap => false,
        _ => {
            fields.push(Field {
                off,
                size: size_of(ty),
                is_fp: is_fp_type(ty),
                is_signed: is_signed(ty) || size_of(ty) >= 4,
            });
            fields.len() <= 2
        }
    }
}

impl Assigner {
    fn next_word(&mut self) -> Location {
        self.next_reg(true).unwrap_or_else(|| self.next_on_stack(8))
    }

    fn next_pointer(&mut self, is_named: bool) -> Location {
        let size = if self.is_purecap { 16 } else { 8 };
        self.next_reg(is_named)
            .unwrap_or_else(|| self.next_on_stack(size))
    }

    // With capabilities, arguments which aren't named are always on the stack.
    fn next_reg(&mut self, is_named: bool) -> Option<Location> {
        if self.nr_int == NR_ARG_REGS || (self.is_purecap && !is_named) {
            return None;
        }
        self.nr_int += 1;
        Some(Location::Reg(int_arg(self.nr_int - 1)))
    }

    fn next_on_stack(&mut self, size: usize) -> Location {
        let off = self.stack.next_multiple_of(size);
        self.stack = off + size;
        Location::Stack(off)
    }

    // One or two floating point numbers, or one along with an integer, each get
    // a register of their own if there are enough left.
    fn assign_fields(&mut self, ty: &TypeRef) -> Option<Vec<Piece>> {
        let mut fields = Vec::new();
        if size_of(ty) > 16 || !flatten(ty, 0, &mut fields) || fields.len() > 2
        {
            return None;
        }

        // A bit-field can have a few bytes too many, which the next one replaces.
        fields.sort_by_key(|field| field.off);
        let nr_fp = fields.iter().filter(|field| field.is_fp).count();
        let nr_int = fields.len() - nr_fp;
        if nr_fp == 0
            || self.nr_fp + nr_fp > NR_ARG_REGS
            || self.nr_int + nr_int > NR_ARG_REGS
        {
            return None;
        }

        let pieces = fields.iter().map(|field| {
            let reg = if field.is_fp {
                self.nr_fp += 1;
                fp_arg(self.nr_fp - 1)
            } else {
                self.nr_int += 1;
                int_arg(self.nr_int - 1)
            };
            Piece {
                off: field.off,
                size: field.size,
                is_signed: field.is_signed,
                location: Location::Reg(reg),
            }
        });
        Some(pieces.collect())
    }

    fn assign(&mut self, ty: &TypeRef, is_named: bool) -> Passing {
        if is_named && let Some(pieces) = self.assign_fields(ty) {
            return Passing::Pieces(pieces);
        }

        // Each of these has a whole number of capability-sized slots.
        if !is_named && self.has_bounded_args {
            self.stack = self.stack.next_multiple_of(16);
        }

        let size = size_of(ty);
        if size > 16 {
            return Passing::Reference(self.next_pointer(is_named));
        }
        if self.is_purecap && has_pointer(ty) {
            return Passing::Pieces(vec![Piece {
                off: 0,
                size: 16,
                is_signed: true,
                location: self.next_pointer(is_named),
            }]);
        }

        let is_aligned = alignment_of(ty) >= 16;
        let has_regs = !self.is_purecap || is_named;
        if is_aligned && !is_named && self.nr_int < NR_ARG_REGS {
            self.nr_int = self.nr_int.next_multiple_of(2);
        }
        if is_aligned && (self.nr_int == NR_ARG_REGS || !has_regs) {
            self.stack = self.stack.next_multiple_of(16);
        }

        let pieces = (0..size.div_ceil(8)).map(|idx| Piece {
            off: idx * 8,
            size: if is_scalar_type(ty) { size.min(8) } else { 8 },
            is_signed: is_signed(ty) || size >= 4,
            location: if has_regs {
                self.next_word()
            } else {
                self.next_on_stack(8)
            },
        });
        Passing::Pieces(pieces.collect())
    }
}

fn is_returned_in_memory(ty: &TypeRef) -> bool {
    is_in_parts(ty) && size_of(ty) > 16
}

impl MirGenerator<'_> {
    fn assigner(&self) -> Assigner {
        Assigner {
            is_purecap: self.is_purecap,
            has_bounded_args: abi().has_bounded_args,
            ..Assigner::default()
        }
    }

    fn load_ptr(&mut self, dst: Reg, address: Address) {
        self.load_bytes(dst, address, self.word);
    }

    fn store_ptr(&mut self, src: Reg, address: Address) {
        self.store(src, address, self.word);
    }

    // Where something is in memory, making sure that all of its last word can
    // be read. That's already so for variables on the stack.
    fn whole_words(&mut self, id: AirId, ty: &TypeRef) -> Address {
        let address = self.address_of(id);
        let is_local =
            matches!(&self.air[id], Air::Operand(air::Operand::Pseudo { .. }));
        if is_local || (size_of(ty).is_multiple_of(8) && alignment_of(ty) >= 8)
        {
            return address;
        }

        let slot = self.object_slot(ty, 8);
        self.copy_bytes(slot.clone(), address, ty);
        slot
    }

    fn load_piece(&mut self, piece: &Piece, address: &Address, dst: Reg) {
        self.emit(Op::Load {
            dst,
            address: address.plus(piece.off),
            size: piece.size,
            is_signed: piece.is_signed,
        });
    }

    // Puts a scalar in the register for it, which could be an integer one even
    // if it isn't an integer.
    fn pass_scalar(&mut self, dst: Reg, value: Reg, ty: &TypeRef) {
        match dst {
            Reg::X(_) if is_fp_type(ty) => {
                self.emit(Op::FpToBits(dst, value, size_of(ty)))
            }
            _ => self.move_scalar(dst, value, ty),
        }
    }

    // Points at an argument on the stack, from inside the function which it was
    // passed to.
    fn incoming(&mut self, off: usize) -> Address {
        if let Some(ptr) = self.state.args_ptr {
            return Address::new(ptr, off as i64);
        }
        let base = self.incoming_base();
        Address::new(base, (self.func.reserved + off) as i64)
    }

    // What the frame pointer would be if the frame wasn't aligned.
    fn incoming_base(&mut self) -> Reg {
        if self.func.alignment <= 16 {
            return FP;
        }
        let base = self.int_pseudo();
        self.load_ptr(base, Address::new(FP, -(self.word as i64) * 3));
        base
    }

    pub fn receive_params(
        &mut self,
        return_ty: &TypeRef,
        params: &[AirId],
        is_variadic: bool,
    ) {
        let mut assigner = self.assigner();
        let start = self.func.code.len();

        if is_returned_in_memory(return_ty) {
            assigner.next_word();
            let ptr = self.int_pseudo();
            self.emit(Op::Move(ptr, A0));
            self.state.return_ptr = Some(ptr);
        }

        let passing: Vec<(AirId, TypeRef, Passing)> = params
            .iter()
            .map(|param| {
                let ty = self.operand_type(*param);
                let passing = assigner.assign(&ty, true);
                (*param, ty, passing)
            })
            .collect();

        // This register could be used for something else after the first
        // instruction.
        if assigner.has_bounded_args && (is_variadic || assigner.stack != 0) {
            let ptr = self.int_pseudo();
            let op = Inst::Op(Op::Move(ptr, ARGS_PTR));
            self.func.code.insert(start, op);
            self.state.args_ptr = Some(ptr);
        }

        if is_variadic {
            // The registers are saved just below the stack arguments, so that
            // they're all in order.
            let nr_saved = if self.is_purecap {
                0
            } else {
                NR_ARG_REGS - assigner.nr_int
            };
            self.func.reserved = (nr_saved * 8).next_multiple_of(16);
            self.state.extra_args = if nr_saved == 0 {
                let slot = if assigner.has_bounded_args { 16 } else { 8 };
                assigner.stack.next_multiple_of(slot) as i64
            } else {
                -(nr_saved as i64 * 8)
            };
            if nr_saved != 0 {
                let base = self.incoming_base();
                let reserved = self.func.reserved as i64;
                for idx in assigner.nr_int..NR_ARG_REGS {
                    let off = reserved - (NR_ARG_REGS - idx) as i64 * 8;
                    self.store(int_arg(idx), Address::new(base, off), 8);
                }
            }
        }

        // Empty the registers first, as copying could need a call.
        let mut references = Vec::new();
        let mut on_stack = Vec::new();
        for (param, ty, passing) in passing {
            match passing {
                Passing::Reference(Location::Reg(reg)) => {
                    let ptr = self.int_pseudo();
                    self.emit(Op::Move(ptr, reg));
                    references.push((param, ptr));
                }
                Passing::Reference(Location::Stack(off)) => {
                    let ptr = self.int_pseudo();
                    let address = self.incoming(off);
                    self.load_ptr(ptr, address);
                    references.push((param, ptr));
                }
                Passing::Pieces(pieces) => {
                    for piece in pieces {
                        match piece.location {
                            Location::Reg(reg) => {
                                self.receive(param, &ty, &piece, reg)
                            }
                            Location::Stack(off) => {
                                on_stack.push((param, ty.clone(), piece, off))
                            }
                        }
                    }
                }
            }
        }

        for (param, ty, piece, off) in on_stack {
            let from = self.incoming(off);
            if is_in_memory(&ty) {
                let reg = self.int_pseudo();
                self.load_piece(
                    &piece,
                    &Address {
                        off: from.off - piece.off as i64,
                        ..from
                    },
                    reg,
                );
                let to = self.address_of(param).plus(piece.off);
                self.store(reg, to, piece.size);
            } else {
                self.copy_from(param, from);
            }
        }
        for (param, ptr) in references {
            self.copy_from(param, Address::new(ptr, 0));
        }
    }

    // Puts part of a value which was passed in a register where it belongs.
    // There's always room for whole words.
    fn receive(&mut self, dst: AirId, ty: &TypeRef, piece: &Piece, reg: Reg) {
        if is_in_memory(ty) {
            let address = self.address_of(dst).plus(piece.off);
            self.store(reg, address, piece.size);
            return;
        }

        match self.place(dst) {
            Place::Reg(dst) if is_fp_type(ty) && matches!(reg, Reg::X(_)) => {
                self.emit(Op::FpFromBits(dst, reg, size_of(ty)))
            }
            Place::Reg(dst) => self.move_scalar(dst, reg, ty),
            Place::Memory(address) => self.store(reg, address, size_of(ty)),
        }
    }

    pub fn call(
        &mut self,
        ty: &TypeRef,
        func: AirId,
        args: &[AirId],
        nr_named: Option<usize>,
        dst: Option<AirId>,
    ) {
        let mut assigner = self.assigner();
        // The caller always has to give somewhere to put the result.
        let result = is_returned_in_memory(ty).then(|| {
            assigner.next_word();
            match dst {
                Some(dst) => self.address_of(dst),
                None => self.object_slot(ty, alignment_of(ty)),
            }
        });

        // Anything which could need a call of its own has to be done before
        // using the registers.
        let mut pieces = Vec::new();
        let mut references = Vec::new();
        for (idx, arg) in args.iter().enumerate() {
            let ty = self.operand_type(*arg);
            let is_named = nr_named.is_none_or(|nr| idx < nr);

            match assigner.assign(&ty, is_named) {
                Passing::Reference(location) => {
                    let copy = self.object_slot(&ty, alignment_of(&ty));
                    self.copy_to(&ty, copy.clone(), *arg);
                    let copy = self.bounded(copy, size_of(&ty));
                    references.push((location, copy));
                }
                Passing::Pieces(parts) if is_in_memory(&ty) => {
                    let address = self.whole_words(*arg, &ty);
                    let ty_pieces = parts.into_iter().map(|part| {
                        (part, None, Some(address.clone()), ty.clone())
                    });
                    pieces.extend(ty_pieces);
                }
                Passing::Pieces(parts) => {
                    let value = self.value(*arg);
                    let ty_pieces = parts
                        .into_iter()
                        .map(|part| (part, Some(value), None, ty.clone()));
                    pieces.extend(ty_pieces);
                }
            }
        }

        let callee = self.callee(func);

        self.func.outgoing =
            self.func.outgoing.max(assigner.stack.next_multiple_of(16));

        // The stack ones come first, to have the others in use for less time.
        let is_on_stack =
            |location: &Location| matches!(location, Location::Stack(_));
        pieces.sort_by_key(|(piece, ..)| !is_on_stack(&piece.location));

        let mut used = Vec::new();
        for (piece, value, address, ty) in pieces {
            match (piece.location, value) {
                (Location::Reg(reg), Some(value)) => {
                    self.pass_scalar(reg, value, &ty);
                    used.push(reg);
                }
                (Location::Reg(reg), None) => {
                    self.load_piece(&piece, address.as_ref().unwrap(), reg);
                    used.push(reg);
                }
                (Location::Stack(off), Some(value)) => {
                    let size = if is_fp_type(&ty) {
                        size_of(&ty)
                    } else {
                        piece.size.max(8)
                    };
                    self.store(value, Address::new(SP, off as i64), size);
                }
                (Location::Stack(off), None) => {
                    let reg = self.int_pseudo();
                    self.load_piece(&piece, address.as_ref().unwrap(), reg);
                    self.store(reg, Address::new(SP, off as i64), piece.size);
                }
            }
        }
        for (location, copy) in references {
            match location {
                Location::Reg(reg) => {
                    self.address_in(reg, copy);
                    used.push(reg);
                }
                Location::Stack(off) => {
                    let reg = self.int_pseudo();
                    self.address_in(reg, copy);
                    self.store_ptr(reg, Address::new(SP, off as i64));
                }
            }
        }
        if let Some(result) = &result {
            let result = self.bounded(result.clone(), size_of(ty));
            self.address_in(A0, result);
            used.push(A0);
        }

        // Without a prototype it might turn out to be variadic, which needs this
        // even if there's nothing on the stack.
        let stack_args = (assigner.has_bounded_args
            && (assigner.stack != 0 || nr_named.is_some()))
        .then(|| assigner.stack.next_multiple_of(16));
        self.emit(Op::Call(callee, used, stack_args));
        if returns_twice(self.air, func) {
            let label = new_label(&mut self.next_label);
            self.emit_label(label);
            self.func.returned_to.push(label);
        }

        if result.is_none()
            && let Some(dst) = dst
            && let Passing::Pieces(pieces) = self.assigner().assign(ty, true)
        {
            for piece in pieces {
                self.receive(dst, ty, &piece, piece.reg());
            }
        }
    }

    // Either the name of a function, or a register which points to one.
    fn callee(&mut self, func: AirId) -> Callee {
        match &self.air[func] {
            Air::Operand(air::Operand::Sym(ty, name))
                if is_function_type(ty) =>
            {
                Callee::Sym(name.clone())
            }
            _ => Callee::Reg(self.value(func)),
        }
    }

    // The arguments are all scalars, and there are enough registers for them.
    pub fn tail_call(
        &mut self,
        func: AirId,
        args: &[AirId],
        nr_named: Option<usize>,
    ) {
        let mut callee = self.callee(func);
        let mut assigner = self.assigner();
        let mut moves = Vec::new();
        for (idx, arg) in args.iter().enumerate() {
            let ty = self.operand_type(*arg);
            let is_named = nr_named.is_none_or(|nr| idx < nr);
            let Passing::Pieces(pieces) = assigner.assign(&ty, is_named) else {
                unreachable!()
            };
            let value = self.value(*arg);
            moves.extend(
                pieces.iter().map(|piece| (piece.reg(), value, ty.clone())),
            );
        }
        let mut used = Vec::new();
        for (reg, value, ty) in moves {
            self.pass_scalar(reg, value, &ty);
            used.push(reg);
        }
        if let Callee::Reg(reg) = callee {
            self.emit(Op::Move(TAIL_CALLEE, reg));
            callee = Callee::Reg(TAIL_CALLEE);
        }
        self.emit(Op::TailCall(callee, used));
    }

    pub fn return_stmt(&mut self, ty: &TypeRef, value: Option<AirId>) {
        let Some(value) = value else {
            self.emit(Op::Return(Vec::new()));
            return;
        };

        if is_returned_in_memory(ty) {
            let ptr = self.state.return_ptr.unwrap();
            self.copy_to(ty, Address::new(ptr, 0), value);
            self.emit(Op::Return(Vec::new()));
            return;
        }

        let Passing::Pieces(pieces) = self.assigner().assign(ty, true) else {
            unreachable!()
        };
        let mut used = Vec::new();
        if is_in_memory(ty) {
            let address = self.whole_words(value, ty);
            for piece in pieces {
                self.load_piece(&piece, &address, piece.reg());
                used.push(piece.reg());
            }
        } else {
            let reg = if is_fp_type(ty) { FA0 } else { A0 };
            let value = self.value_as(value, ty);
            self.pass_scalar(reg, value, ty);
            used.push(reg);
        }
        self.emit(Op::Return(used));
    }

    pub fn va_start(&mut self, list: AirId) {
        let list = self.value(list);
        let mut address = self.incoming(0);
        address.off += self.state.extra_args;
        let first = self.int_pseudo();
        self.address_in(first, address);
        self.store_ptr(first, Address::new(list, 0));
    }

    // The arguments are all in order, whether they were in registers or not.
    pub fn va_arg(&mut self, ty: &TypeRef, list: AirId, dst: AirId) {
        let list = Address::new(self.value(list), 0);
        let mut next = self.int_pseudo();
        self.load_ptr(next, list.clone());

        let size = size_of(ty);
        let is_reference = size > 16;
        let slot = if abi().has_bounded_args { 16 } else { 8 };
        let taken = if is_reference {
            self.word
        } else {
            size.next_multiple_of(slot)
        };
        // What points at a large argument is only aligned as a pointer.
        let alignment = if is_reference {
            self.word
        } else {
            alignment_of(ty)
        };
        if alignment > slot {
            let [biased, aligned] = [(); 2].map(|_| self.int_pseudo());
            self.ptr_add_imm(biased, next, 15);
            self.alu(AluOp::And, aligned, biased, -16);
            next = if self.is_purecap {
                let ptr = self.int_pseudo();
                self.emit(Op::PtrSetAddress(ptr, biased, aligned));
                ptr
            } else {
                aligned
            };
        }
        let after = self.int_pseudo();
        self.ptr_add_imm(after, next, taken as i64);
        self.store_ptr(after, list);

        if is_reference {
            let ptr = self.int_pseudo();
            self.load_ptr(ptr, Address::new(next, 0));
            next = ptr;
        }
        self.copy_from(dst, Address::new(next, 0));
    }
}
