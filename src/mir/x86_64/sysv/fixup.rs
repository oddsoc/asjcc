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

use super::mir::Register::*;
use super::mir::*;
use crate::abi::STACK_ALIGNMENT;
use crate::mir::code::Cfi;

// Rewrites instructions which can't be encoded, once it's known which operands
// are in memory. The registers used to do so are never allocated.
struct Fixup<'a> {
    operands: &'a mut Operands,
    code: Vec<Inst>,
    saved: &'a [Register],
    stack: usize,
    // What the frame has to be aligned to, if that's more than the caller makes
    // sure of.
    alignment: Option<usize>,
    moves_stack: bool,
    has_cfi: bool,
    // Whether rbp points at the frame. Without it, the registers are saved first,
    // and then space is made for anything else.
    has_rbp: bool,
}

// Whether anything is found from rbp, such as a variable in memory or an argument
// which was passed on the stack.
fn refers_to_rbp(operands: &Operands) -> bool {
    let is_rbp = |id: &OperandId| operands[*id] == Operand::Reg(Rbp);
    operands.iter().any(|operand| match operand {
        Operand::Mem(base, _) => is_rbp(base),
        Operand::Idx { base, index, .. } => is_rbp(base) || is_rbp(index),
        _ => false,
    })
}

// How much space is made after saving the registers, in a function without rbp.
// The return address and the saved registers have to come to a multiple of 16
// bytes when another function is called, and so does where the variables start.
pub fn space_without_rbp(func: &Function) -> usize {
    let makes_calls = func
        .code
        .iter()
        .any(|inst| matches!(inst, Inst::Op(Op::Call(..))));
    if makes_calls || func.stack > 0 {
        padding_without_rbp(func) + func.stack
    } else {
        0
    }
}

pub fn padding_without_rbp(func: &Function) -> usize {
    if func.saved.len() % 2 == 0 { 8 } else { 0 }
}

// A function can be without rbp, if it's allowed to, when it has nothing on the stack
// other than the registers it saves. That needs debug information to say where
// the frame is at each point, so it's only done without any.
fn needs_rbp(func: &Function, has_cfi: bool, may_omit_rbp: bool) -> bool {
    !may_omit_rbp
        || has_cfi
        || func.alignment > STACK_ALIGNMENT
        || func.moves_stack
        || refers_to_rbp(&func.operands)
}

pub fn fixup(func: &mut Function, has_cfi: bool, may_omit_rbp: bool) {
    let has_rbp =
        !func.frame_from_rsp && needs_rbp(func, has_cfi, may_omit_rbp);
    let stack = if has_rbp {
        func.stack
    } else {
        space_without_rbp(func)
    };
    let mut fixup = Fixup {
        operands: &mut func.operands,
        code: Vec::with_capacity(func.code.len()),
        saved: &func.saved,
        stack,
        alignment: Some(func.alignment).filter(|a| *a > STACK_ALIGNMENT),
        moves_stack: func.moves_stack,
        has_cfi,
        has_rbp,
    };

    fixup.prologue();
    for inst in std::mem::take(&mut func.code) {
        match inst {
            Inst::Op(op) => fixup.op(op),
            _ => fixup.code.push(inst),
        }
    }
    func.code = fixup.code;
}

impl Fixup<'_> {
    fn emit(&mut self, op: Op) {
        self.code.push(Inst::Op(op));
    }

    fn unary(&mut self, op: Unary, operand: OperandId) {
        self.emit(Op::Unary(op, operand));
    }

    fn binary(&mut self, op: Binary, src: OperandId, dst: OperandId) {
        self.emit(Op::Binary(op, src, dst));
    }

    fn cfi(&mut self, cfi: Cfi) {
        if self.has_cfi {
            self.code.push(Inst::Cfi(cfi));
        }
    }

    // Says that a register has been saved at an offset from rbp.
    fn saved_cfi(&mut self, reg: Register, off: i32) {
        let reg = reg.dwarf_number();
        // Without any extra alignment, rbp is always as far from the frame.
        self.cfi(if self.alignment.is_some() {
            Cfi::SavedBy(reg, Rbp.dwarf_number(), off)
        } else {
            Cfi::Saved(reg, off - 16)
        });
    }

    fn load(&mut self, src: OperandId, scratch: Register) -> OperandId {
        let size = self.operands.size(src);
        let reg = self.operands.reg(scratch, size);
        let op = if scratch.is_xmm() {
            Binary::MovFp
        } else {
            Binary::Mov
        };
        self.binary(op, src, reg);
        reg
    }

    fn load_if(
        &mut self,
        is_needed: bool,
        src: OperandId,
        scratch: Register,
    ) -> OperandId {
        if is_needed {
            self.load(src, scratch)
        } else {
            src
        }
    }

    // Loads the parts of an address which were themselves spilled.
    fn address(&mut self, id: OperandId, scratch: Register) -> OperandId {
        let operand = match self.operands[id].clone() {
            Operand::Mem(base, off) if self.operands.is_memory(base) => {
                Operand::Mem(self.load(base, scratch), off)
            }
            Operand::Idx {
                base,
                index,
                scale,
                off,
            } => match (
                self.operands.is_memory(base),
                self.operands.is_memory(index),
            ) {
                (false, false) => return id,
                // These are added together, to only need one register.
                (true, true) => {
                    let sum = self.load(index, scratch);
                    let shift = self.operands.imm(scale.ilog2() as u64, 1);
                    self.binary(Binary::Shl, shift, sum);
                    self.binary(Binary::Add, base, sum);
                    Operand::Mem(sum, off)
                }
                (is_base, is_index) => Operand::Idx {
                    base: self.load_if(is_base, base, scratch),
                    index: self.load_if(is_index, index, scratch),
                    scale,
                    off,
                },
            },
            _ => return id,
        };

        self.operands.add(operand, self.operands.size(id))
    }

    fn is_same_place(&self, a: OperandId, b: OperandId) -> bool {
        match (&self.operands[a], &self.operands[b]) {
            (Operand::Reg(a), Operand::Reg(b)) => a == b,
            (Operand::Mem(a, a_off), Operand::Mem(b, b_off)) => {
                a_off == b_off
                    && matches!(self.operands[*a], Operand::Reg(_))
                    && self.operands[*a] == self.operands[*b]
            }
            _ => false,
        }
    }

    // Copies between two operands of the same size.
    fn copy(&mut self, op: Binary, src: OperandId, dst: OperandId) {
        if self.is_same_place(src, dst) {
            return;
        }

        let src = self.address(src, R11);
        let scratch = if op == Binary::MovFp { Xmm14 } else { R11 };
        let is_needed = self.operands.is_memory(dst)
            && (self.operands.is_memory(src)
                || self.operands.is_large_immediate(src));
        let src = self.load_if(is_needed, src, scratch);
        let dst = self.address(dst, R10);
        self.binary(op, src, dst);
    }

    // For instructions which can only write to a register.
    fn write_reg(&mut self, op: Binary, src: OperandId, dst: OperandId) {
        let src = self.address(src, R11);
        if !self.operands.is_memory(dst) {
            self.binary(op, src, dst);
            return;
        }

        let (scratch, mov) = if matches!(
            op,
            Binary::CvtFpToFp | Binary::CvtIntToFp | Binary::SqrtFp
        ) {
            (Xmm15, Binary::MovFp)
        } else {
            (R11, Binary::Mov)
        };
        let dst_size = self.operands.size(dst);
        let reg = self.operands.reg(scratch, dst_size);
        self.binary(op, src, reg);
        self.copy(mov, reg, dst);
    }

    fn arithmetic(&mut self, op: Binary, src: OperandId, dst: OperandId) {
        let is_needed = self.operands.is_large_immediate(src)
            || (self.operands.is_memory(src) && self.operands.is_memory(dst));
        let src = self.load_if(is_needed, src, R11);
        self.binary(op, src, dst);
    }

    fn fp_arithmetic(&mut self, op: Binary, src: OperandId, dst: OperandId) {
        // This would need a memory operand to be 16 byte aligned.
        let is_needed = matches!(op, Binary::XorFp | Binary::AndFp)
            && self.operands.is_memory(src);
        let src = self.load_if(is_needed, src, Xmm14);
        let reg = self.load_if(self.operands.is_memory(dst), dst, Xmm15);
        self.binary(op, src, reg);
        if op != Binary::CmpFp && reg != dst {
            self.binary(Binary::MovFp, reg, dst);
        }
    }

    fn movzx(&mut self, src: OperandId, dst: OperandId) {
        // Writing the low half of a register clears the rest of it.
        if self.operands.size(src) < 4 {
            self.write_reg(Binary::Movzx, src, dst);
            return;
        }

        let src = self.address(src, R11);
        let reg = match self.operands[dst] {
            Operand::Reg(reg) => reg,
            _ => R11,
        };
        let low = self.operands.reg(reg, 4);
        self.binary(Binary::Mov, src, low);
        let whole = self.operands.reg(reg, self.operands.size(dst));
        self.copy(Binary::Mov, whole, dst);
    }

    fn prologue(&mut self) {
        if !self.has_rbp {
            for saved in self.saved {
                let reg = self.operands.reg(*saved, 8);
                self.unary(Unary::Push, reg);
            }
            if self.stack > 0 {
                self.emit(Op::PushBytes(self.stack));
            }
            return;
        }

        let rbp = self.operands.reg(Rbp, 8);
        let rsp = self.operands.reg(Rsp, 8);

        // The frame starts at a multiple of the alignment, with what rsp was
        // above the saved rbp.
        if let Some(alignment) = self.alignment {
            let old_rsp = self.operands.reg(R10, 8);
            let mask = self.operands.imm(-(alignment as i64) as u64, 8);
            self.binary(Binary::Mov, rsp, old_rsp);
            self.cfi(Cfi::Frame(R10.dwarf_number(), 8));
            self.binary(Binary::And, mask, rsp);
            self.emit(Op::PushBytes(alignment - 16));
            self.unary(Unary::Push, old_rsp);
        }

        self.unary(Unary::Push, rbp);
        if self.alignment.is_none() {
            self.cfi(Cfi::Frame(Rsp.dwarf_number(), 16));
            self.saved_cfi(Rbp, 0);
        }
        self.binary(Binary::Mov, rsp, rbp);
        if self.alignment.is_none() {
            self.cfi(Cfi::Frame(Rbp.dwarf_number(), 16));
        } else {
            self.cfi(Cfi::FrameSaved(Rbp.dwarf_number(), 8, 8));
            self.saved_cfi(Rbp, 0);
        }
        if self.stack > 0 {
            self.emit(Op::PushBytes(self.stack));
        }

        let mut off = -(self.stack as i32);
        for saved in self.saved {
            let reg = self.operands.reg(*saved, 8);
            self.unary(Unary::Push, reg);
            off -= 8;
            self.saved_cfi(*saved, off);
        }
    }

    fn epilogue(&mut self) {
        if !self.has_rbp {
            if self.stack > 0 {
                self.emit(Op::PopBytes(self.stack));
            }
            for saved in self.saved.iter().rev() {
                let reg = self.operands.reg(*saved, 8);
                self.unary(Unary::Pop, reg);
            }
            return;
        }

        let rbp = self.operands.reg(Rbp, 8);
        let rsp = self.operands.reg(Rsp, 8);

        self.cfi(Cfi::Remember);
        if self.moves_stack && !self.saved.is_empty() {
            let off = self.stack + self.saved.len() * 8;
            let saved = self.operands.mem(rbp, -(off as i32), 8);
            self.binary(Binary::Lea, saved, rsp);
        }
        for saved in self.saved.iter().rev() {
            let reg = self.operands.reg(*saved, 8);
            self.unary(Unary::Pop, reg);
            self.cfi(Cfi::Restored(saved.dwarf_number()));
        }

        // What's left is the space made at the start, if there was any.
        if self.stack > 0 || self.moves_stack {
            self.binary(Binary::Mov, rbp, rsp);
        }
        self.unary(Unary::Pop, rbp);
        if self.alignment.is_some() {
            self.cfi(Cfi::FrameSaved(Rsp.dwarf_number(), 0, 8));
        }
        self.cfi(Cfi::Restored(Rbp.dwarf_number()));
        if self.alignment.is_some() {
            self.unary(Unary::Pop, rsp);
        }
        self.cfi(Cfi::Frame(Rsp.dwarf_number(), 8));
    }

    fn op(&mut self, op: Op) {
        match op {
            Op::Unary(op, operand) => {
                let is_imm = self.operands.is_immediate(operand);
                let operand = match op {
                    Unary::Fld | Unary::Fild | Unary::Fstp | Unary::Fistp => {
                        self.address(operand, R10)
                    }
                    Unary::Idiv
                    | Unary::Div
                    | Unary::ImulHigh
                    | Unary::MulHigh => self.load_if(is_imm, operand, R11),
                    Unary::Push => {
                        let is_large =
                            self.operands.is_large_immediate(operand);
                        self.load_if(is_large, operand, R11)
                    }
                    _ => operand,
                };
                self.unary(op, operand);
            }
            Op::Binary(op, src, dst) => match op {
                Binary::Mov | Binary::MovFp => self.copy(op, src, dst),
                Binary::Movzx => self.movzx(src, dst),
                Binary::Movsx
                | Binary::CvtFpToInt
                | Binary::CvtFpToFp
                | Binary::SqrtFp => self.write_reg(op, src, dst),
                Binary::Lea => {
                    let src = self.address(src, R10);
                    self.write_reg(op, src, dst);
                }
                Binary::CvtIntToFp => {
                    let is_imm = self.operands.is_immediate(src);
                    let src = self.load_if(is_imm, src, R10);
                    self.write_reg(op, src, dst);
                }
                Binary::Add
                | Binary::Sub
                | Binary::And
                | Binary::Or
                | Binary::Xor => self.arithmetic(op, src, dst),
                Binary::Cmp | Binary::Test => {
                    let is_imm = self.operands.is_immediate(dst);
                    let dst = self.load_if(is_imm, dst, R10);
                    self.arithmetic(op, src, dst);
                }
                Binary::Imul => {
                    let is_memory = self.operands.is_memory(dst);
                    let reg = self.load_if(is_memory, dst, R10);
                    self.arithmetic(op, src, reg);
                    if is_memory {
                        self.binary(Binary::Mov, reg, dst);
                    }
                }
                Binary::Shl | Binary::Shr | Binary::Sar => {
                    self.binary(op, src, dst)
                }
                Binary::AddFp
                | Binary::SubFp
                | Binary::MulFp
                | Binary::DivFp
                | Binary::XorFp
                | Binary::AndFp
                | Binary::CmpFp => self.fp_arithmetic(op, src, dst),
            },
            Op::Cmov(cond, src, dst) => {
                let is_imm = self.operands.is_immediate(src);
                let src = self.load_if(is_imm, src, R11);
                let reg = self.load_if(self.operands.is_memory(dst), dst, R10);
                self.emit(Op::Cmov(cond, src, reg));
                if reg != dst {
                    self.binary(Binary::Mov, reg, dst);
                }
            }
            Op::Locked(op, src, dst) => {
                let dst = self.address(dst, R10);
                self.emit(Op::Locked(op, src, dst));
            }
            Op::JmpIndirect(target, labels) => {
                let target = self.address(target, R10);
                self.emit(Op::JmpIndirect(target, labels));
            }
            Op::TailCall(..) | Op::Ret(_) => {
                self.epilogue();
                self.emit(op);
                self.cfi(Cfi::Recall);
            }
            _ => self.emit(op),
        }
    }
}
