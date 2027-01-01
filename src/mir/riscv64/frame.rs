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
// Turns the code of a function into what's assembled, once it's known where
// everything is kept.
//
// The frame pointer is just below the arguments on the stack, and any registers
// which were saved next to them. It's rounded down if the frame needs to be
// aligned to more than the stack is.
//
// There's no need for it if the size of the frame is known and small. Everything is
// then found from the stack pointer, and the return address is only saved if there's
// a call. A debugger is always told about one with the frame pointer.

use super::mir::*;
use super::regalloc::{Place, allocate};
use crate::abi::{STACK_ALIGNMENT, abi};
use crate::mir::code::Cfi;

struct Rewriter {
    places: Vec<Place>,
    pseudos: Vec<Pseudo>,
    code: Vec<Inst>,
    word: usize,
    has_cfi: bool,
    // How far the frame pointer would be above the stack pointer, if it isn't kept.
    freed: Option<i64>,
}

pub fn finish(func: &mut Function, has_cfi: bool, may_free_fp: bool) {
    let places = allocate(func);
    let size = func.stack + func.outgoing;
    let is_freed = may_free_fp
        && func.alignment <= STACK_ALIGNMENT
        && fits_imm((size + func.reserved + STACK_ALIGNMENT) as i64)
        && func.code.iter().all(only_offsets_fp);
    let has_call = has_call(func);
    let old_code = std::mem::take(&mut func.code);
    let mut rewriter = Rewriter {
        places,
        pseudos: std::mem::take(&mut func.pseudos),
        code: Vec::with_capacity(old_code.len()),
        word: abi().pointer_size,
        has_cfi,
        freed: is_freed.then(|| size.next_multiple_of(STACK_ALIGNMENT) as i64),
    };

    let mut body = Vec::with_capacity(old_code.len());
    for inst in old_code {
        match inst {
            Inst::Op(op) => {
                rewriter.op(op);
                body.append(&mut rewriter.code);
            }
            _ => body.push(inst),
        }
    }

    if func.has_args_ptr {
        rewriter.push(Op::Move(ARGS_PTR, STACK_ARGS_PTR));
    }
    // The variables are found from the frame pointer, even if they aren't used.
    let needs_frame = has_cfi || needs_frame(func, &body);
    if needs_frame && is_freed {
        rewriter.small_prologue(func, has_call);
    } else if needs_frame {
        rewriter.prologue(func);
    }
    for inst in body {
        match inst {
            Inst::Op(op @ (Op::TailCall(..) | Op::Return(_))) => {
                if needs_frame && is_freed {
                    rewriter.small_epilogue(func, has_call);
                } else if needs_frame {
                    rewriter.epilogue(func);
                }
                rewriter.code.push(Inst::Op(op));
                rewriter.cfi(Cfi::Recall);
            }
            Inst::Label(label) => {
                // There's no need to jump to what's next.
                if rewriter.code.last() == Some(&Inst::Op(Op::Jump(label))) {
                    rewriter.code.pop();
                }
                rewriter.code.push(Inst::Label(label));
            }
            op => rewriter.code.push(op),
        }
    }
    func.code = rewriter.code;
}

// Whether an instruction doesn't use the frame pointer, or only to find something at
// an offset from it.
fn only_offsets_fp(inst: &Inst) -> bool {
    let Inst::Op(op) = inst else {
        return true;
    };
    let mut nr_uses = 0;
    op.clone()
        .visit_regs(|reg, _| nr_uses += (*reg == FP) as usize);
    let nr_offset = match op {
        Op::Load { address, .. } | Op::Store { address, .. } => {
            (address.base == Base::Reg(FP)) as usize
        }
        Op::PtrAddImm(_, base, _) => (*base == FP) as usize,
        _ => 0,
    };
    nr_uses == nr_offset
}

fn has_call(func: &Function) -> bool {
    func.code
        .iter()
        .any(|inst| matches!(inst, Inst::Op(Op::Call(..))))
}

fn needs_frame(func: &Function, body: &[Inst]) -> bool {
    !func.saved.is_empty()
        || body.iter().any(|inst| {
            let Inst::Op(op) = inst else {
                return false;
            };
            let mut uses_stack = matches!(op, Op::Call(..));
            op.clone().visit_regs(|reg, _| {
                uses_stack |= *reg == FP || *reg == SP;
            });
            uses_stack
        })
}

impl Rewriter {
    // Adds an instruction, using others to make any offset which it doesn't have
    // room for.
    fn push(&mut self, mut op: Op) {
        if let Some(distance) = self.freed {
            match &mut op {
                Op::Load { address, .. } | Op::Store { address, .. }
                    if address.base == Base::Reg(FP) =>
                {
                    *address = Address::new(SP, address.off + distance);
                }
                Op::PtrAddImm(_, base, off) if *base == FP => {
                    *base = SP;
                    *off += distance;
                }
                _ => {}
            }
        }
        match &mut op {
            Op::Move(dst, src) | Op::FpMove(dst, src, _) if dst == src => {
                return;
            }
            Op::Load { address, .. } | Op::Store { address, .. } => {
                if let Base::Reg(base) = address.base
                    && !fits_imm(address.off)
                {
                    self.add(ADDRESS_SCRATCH, base, address.off);
                    *address = Address::new(ADDRESS_SCRATCH, 0);
                }
            }
            Op::PtrAddImm(dst, base, off) if !fits_imm(*off) => {
                self.add(*dst, *base, *off);
                return;
            }
            _ => {}
        }
        self.code.push(Inst::Op(op));
    }

    fn cfi(&mut self, cfi: Cfi) {
        if self.has_cfi {
            self.code.push(Inst::Cfi(cfi));
        }
    }

    // Says that a register has been saved at an offset from the frame pointer.
    fn saved_cfi(&mut self, func: &Function, reg: Reg, off: i64) {
        let reg = reg.dwarf_number();
        // Without any extra alignment, that's always as far from the frame.
        self.cfi(if func.alignment > STACK_ALIGNMENT {
            Cfi::SavedBy(reg, FP.dwarf_number(), off as i32)
        } else {
            Cfi::Saved(reg, off as i32 - func.reserved as i32)
        });
    }

    // Moves a pointer.
    fn add(&mut self, dst: Reg, base: Reg, off: i64) {
        let sum = if fits_imm(off) {
            Op::PtrAddImm(dst, base, off)
        } else {
            let index = ADDRESS_SCRATCH;
            self.code.push(Inst::Op(Op::LoadImm(index, off)));
            Op::PtrAdd(dst, base, index)
        };
        self.code.push(Inst::Op(sum));
    }

    fn load(&mut self, dst: Reg, off: i64, size: usize) {
        self.push(Op::Load {
            dst,
            address: Address::new(FP, off),
            size,
            is_signed: true,
        });
    }

    fn store(&mut self, src: Reg, off: i64, size: usize) {
        let address = Address::new(FP, off);
        self.push(Op::Store { src, address, size });
    }

    // Where a pseudo register is on the stack, if it is, and its size.
    fn slot(&self, reg: Reg) -> Option<(i64, usize)> {
        match reg {
            Reg::Pseudo(id) => match self.places[id] {
                Place::Stack(off) => Some((off, self.pseudos[id].size)),
                Place::Reg(_) | Place::Remade(_) => None,
            },
            _ => None,
        }
    }

    fn chosen(&self, reg: Reg) -> Reg {
        match reg {
            Reg::Pseudo(id) => match self.places[id] {
                Place::Reg(reg) => reg,
                Place::Stack(_) | Place::Remade(_) => unreachable!(),
            },
            _ => reg,
        }
    }

    // Makes something again which isn't kept anywhere, in another register.
    fn remake(&mut self, dst: Reg, id: usize) {
        let Place::Remade(mut op) = self.places[id].clone() else {
            unreachable!()
        };
        op.visit_regs(|reg, access| {
            if access == Access::Write {
                *reg = dst;
            }
        });
        self.push(op);
    }

    fn is_remade(&self, reg: Reg) -> Option<usize> {
        match reg {
            Reg::Pseudo(id) => {
                matches!(self.places[id], Place::Remade(_)).then_some(id)
            }
            _ => None,
        }
    }

    fn op(&mut self, mut op: Op) {
        let mut is_unneeded = false;
        op.visit_regs(|reg, access| {
            is_unneeded |=
                access == Access::Write && self.is_remade(*reg).is_some();
        });
        if is_unneeded {
            return;
        }
        if let Op::Move(dst, src) | Op::FpMove(dst, src, _) = op
            && self.slot(dst).is_none()
            && let Some(id) = self.is_remade(src)
        {
            self.remake(self.chosen(dst), id);
            return;
        }

        // One of these which uses the stack is just a load or a store.
        if let Op::Move(dst, src) | Op::FpMove(dst, src, _) = op
            && self.is_remade(src).is_none()
        {
            match (self.slot(dst), self.slot(src)) {
                (Some(dst), Some(src)) if dst.0 == src.0 => return,
                (None, Some((off, size))) => {
                    self.load(self.chosen(dst), off, size);
                    return;
                }
                (Some((off, size)), None) => {
                    self.store(self.chosen(src), off, size);
                    return;
                }
                _ => {}
            }
        }

        let mut loads = Vec::new();
        let mut result = None;
        let mut nr_read = 0;
        op.visit_regs(|reg, access| {
            let Reg::Pseudo(id) = *reg else {
                return;
            };
            let Pseudo { size, is_fp } = self.pseudos[id];
            let scratch = if is_fp { FP_SCRATCH } else { INT_SCRATCH };
            let new = match (&self.places[id], access) {
                (Place::Reg(new), _) => *new,
                (Place::Stack(_) | Place::Remade(_), Access::Read) => {
                    nr_read += 1;
                    loads.push((scratch[nr_read - 1], id));
                    scratch[nr_read - 1]
                }
                (Place::Remade(_), Access::Write) => unreachable!(),
                (Place::Stack(off), Access::Write) => {
                    let off = *off;
                    result = Some((scratch[0], off, size));
                    scratch[0]
                }
            };
            *reg = new;
        });

        for (reg, id) in loads {
            match self.slot(Reg::Pseudo(id)) {
                Some((off, size)) => self.load(reg, off, size),
                None => self.remake(reg, id),
            }
        }
        self.push(op);
        if let Some((reg, off, size)) = result {
            self.store(reg, off, size);
        }
    }

    fn saved_size(&self, reg: Reg) -> usize {
        if matches!(reg, Reg::F(_)) {
            8
        } else {
            self.word
        }
    }

    fn small_prologue(&mut self, func: &Function, has_call: bool) {
        let distance = self.freed.unwrap();
        self.add(SP, SP, -(distance + func.reserved as i64));
        if has_call {
            self.store(RA, -(self.word as i64), self.word);
        }
        for (reg, off) in &func.saved {
            self.store(*reg, *off, self.saved_size(*reg));
        }
    }

    fn small_epilogue(&mut self, func: &Function, has_call: bool) {
        for (reg, off) in &func.saved {
            self.load(*reg, *off, self.saved_size(*reg));
        }
        if has_call {
            self.load(RA, -(self.word as i64), self.word);
        }
        let distance = self.freed.unwrap();
        self.add(SP, SP, distance + func.reserved as i64);
    }

    fn prologue(&mut self, func: &Function) {
        let is_aligned = func.alignment > STACK_ALIGNMENT;
        let size =
            (func.stack + func.outgoing).next_multiple_of(func.alignment);
        let reserved = func.reserved as i64;
        let word = self.word as i64;

        if is_aligned {
            // The old values are kept in registers until there's somewhere to
            // put them.
            let [old_fp, old_sp] = INT_SCRATCH;
            self.push(Op::Move(old_fp, FP));
            self.cfi(Cfi::Copied(FP.dwarf_number(), old_fp.dwarf_number()));
            self.add(old_sp, SP, -reserved);
            self.cfi(Cfi::Frame(old_sp.dwarf_number(), reserved as i32));
            let mask = Op::LoadImm(ADDRESS_SCRATCH, -(func.alignment as i64));
            self.push(mask);
            self.push(Op::Alu {
                op: AluOp::And,
                dst: ADDRESS_SCRATCH,
                lhs: old_sp,
                rhs: Source::Reg(ADDRESS_SCRATCH),
                is_word: false,
            });
            self.push(Op::PtrSetAddress(FP, old_sp, ADDRESS_SCRATCH));
            self.add(SP, FP, -(size as i64));
            self.store(RA, -word, self.word);
            self.store(old_fp, -word * 2, self.word);
            self.store(old_sp, -word * 3, self.word);
            self.cfi(Cfi::FrameSaved(
                FP.dwarf_number(),
                -word as i32 * 3,
                reserved as u8,
            ));
            self.saved_cfi(func, RA, -word);
            self.saved_cfi(func, FP, -word * 2);
        } else {
            // This is done in two parts if the offsets would be too large.
            let total = size as i64 + reserved;
            let first = if fits_imm(-total) {
                total
            } else {
                reserved + word * 2
            };
            let base = first - reserved;
            self.add(SP, SP, -first);
            self.cfi(Cfi::Frame(SP.dwarf_number(), first as i32));
            for (reg, off) in [(RA, base - word), (FP, base - word * 2)] {
                self.push(Op::Store {
                    src: reg,
                    address: Address::new(SP, off),
                    size: self.word,
                });
                self.saved_cfi(func, reg, off - base);
            }
            self.add(FP, SP, base);
            self.cfi(Cfi::Frame(FP.dwarf_number(), reserved as i32));
            if first != total {
                self.add(SP, SP, first - total);
            }
        }

        for (reg, off) in &func.saved {
            self.store(*reg, *off, self.saved_size(*reg));
            self.saved_cfi(func, *reg, *off);
        }
    }

    // Nothing below the stack pointer can be relied on, so it's moved last.
    fn epilogue(&mut self, func: &Function) {
        self.cfi(Cfi::Remember);
        for (reg, off) in &func.saved {
            self.load(*reg, *off, self.saved_size(*reg));
            self.cfi(Cfi::Restored(reg.dwarf_number()));
        }

        let reserved = func.reserved as i64;
        let word = self.word as i64;
        let [old_fp, old_sp] = INT_SCRATCH;
        self.load(RA, -word, self.word);
        self.cfi(Cfi::Restored(RA.dwarf_number()));
        self.load(old_fp, -word * 2, self.word);
        if func.alignment > STACK_ALIGNMENT {
            self.load(old_sp, -word * 3, self.word);
            self.add(SP, old_sp, reserved);
        } else {
            self.add(SP, FP, reserved);
        }
        self.cfi(Cfi::Frame(SP.dwarf_number(), 0));
        self.push(Op::Move(FP, old_fp));
        self.cfi(Cfi::Restored(FP.dwarf_number()));
    }
}
