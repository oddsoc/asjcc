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

use super::abi::SysvAbi;
use super::mir::*;
use crate::errors::Error;
use crate::mir::abi::Abi;
use crate::walk::Pass;
use crate::walk::mir::MirVisitor;

// Rewrites instructions which can't be encoded, once it's known which operands
// are in memory. The registers used to do so are never allocated.
pub struct Fixup {
    body: Vec<MirId>,
    saved: Vec<Register>,
    stack: usize,
    // What the frame has to be aligned to, if that's more than the caller makes
    // sure of.
    alignment: Option<usize>,
    has_cfi: bool,
}

impl Fixup {
    pub fn run(stage: &mut MirStage) {
        let mut fixup = Self {
            body: Vec::new(),
            saved: Vec::new(),
            stack: 0,
            alignment: None,
            has_cfi: stage.debug.is_some(),
        };
        fixup.walk_roots(stage).expect("fixup pass is infallible");
    }

    fn emit(&mut self, stage: &mut MirStage, op: Op) {
        let id = alloc_mir(&mut stage.mir.arena, Mir::Op(op));
        self.body.push(id);
    }

    fn cfi(&mut self, stage: &mut MirStage, cfi: Cfi) {
        if self.has_cfi {
            let id = alloc_mir(&mut stage.mir.arena, Mir::Meta(Meta::Cfi(cfi)));
            self.body.push(id);
        }
    }

    // Says that a register has been saved at an offset from rbp.
    fn saved_cfi(&mut self, stage: &mut MirStage, reg: Register, off: i32) {
        // Without any extra alignment, rbp is always as far from the frame.
        let cfi = if self.alignment.is_some() {
            Cfi::SavedByRbp(reg, off)
        } else {
            Cfi::Saved(reg, off - 16)
        };
        self.cfi(stage, cfi);
    }

    fn reg(stage: &mut MirStage, reg: Register, size: usize) -> MirId {
        alloc_mir(&mut stage.mir.arena, Mir::Operand(Operand::Reg(reg), size))
    }

    fn load(
        &mut self,
        stage: &mut MirStage,
        src: MirId,
        scratch: Register,
    ) -> MirId {
        let size = operand_size(&stage.mir.arena, src);
        let reg = Self::reg(stage, scratch, size);
        if scratch.is_xmm() {
            self.emit(stage, Op::MovFp(src, reg, size));
        } else {
            self.emit(stage, Op::Mov(src, reg, size));
        }
        reg
    }

    // Loads the parts of an address which were themselves spilled.
    fn address(
        &mut self,
        stage: &mut MirStage,
        operand: MirId,
        scratch: Register,
    ) -> MirId {
        let Mir::Operand(op, size) = stage.mir[operand].clone() else {
            unreachable!()
        };

        let op = match op {
            Operand::Mem(base, off) if is_memory(&stage.mir[base]) => {
                Operand::Mem(self.load(stage, base, scratch), off)
            }
            Operand::Idx {
                base,
                index,
                scale,
                off,
            } => match (
                is_memory(&stage.mir[base]),
                is_memory(&stage.mir[index]),
            ) {
                (false, false) => return operand,
                (true, false) => Operand::Idx {
                    base: self.load(stage, base, scratch),
                    index,
                    scale,
                    off,
                },
                (false, true) => Operand::Idx {
                    base,
                    index: self.load(stage, index, scratch),
                    scale,
                    off,
                },
                // These are added together, to only need one register.
                (true, true) => {
                    let sum = self.load(stage, index, scratch);
                    let shift = alloc_mir(
                        &mut stage.mir.arena,
                        Mir::Operand(Operand::Imm(scale.ilog2() as u64), 1),
                    );
                    self.emit(stage, Op::Shl(shift, sum, 8));
                    self.emit(stage, Op::Add(base, sum, 8));
                    Operand::Mem(sum, off)
                }
            },
            _ => return operand,
        };

        alloc_mir(&mut stage.mir.arena, Mir::Operand(op, size))
    }

    // Copies between two operands of the same size.
    fn copy(
        &mut self,
        stage: &mut MirStage,
        src: MirId,
        dst: MirId,
        size: usize,
        is_fp: bool,
    ) {
        if is_same_place(stage, src, dst) {
            return;
        }

        let mut src = self.address(stage, src, Register::R11);
        if is_memory(&stage.mir[dst])
            && (is_memory(&stage.mir[src])
                || is_large_immediate(&stage.mir[src]))
        {
            let scratch = if is_fp {
                Register::Xmm14
            } else {
                Register::R11
            };
            src = self.load(stage, src, scratch);
        }
        let dst = self.address(stage, dst, Register::R10);

        if is_fp {
            self.emit(stage, Op::MovFp(src, dst, size));
        } else {
            self.emit(stage, Op::Mov(src, dst, size));
        }
    }

    // For instructions which can only write to a register.
    fn write_reg(
        &mut self,
        stage: &mut MirStage,
        dst: MirId,
        is_fp: bool,
        op: impl Fn(MirId) -> Op,
    ) {
        if !is_memory(&stage.mir[dst]) {
            self.emit(stage, op(dst));
            return;
        }

        let scratch = if is_fp {
            Register::Xmm15
        } else {
            Register::R11
        };
        let size = operand_size(&stage.mir.arena, dst);
        let reg = Self::reg(stage, scratch, size);
        self.emit(stage, op(reg));
        self.copy(stage, reg, dst, size, is_fp);
    }

    fn binary(
        &mut self,
        stage: &mut MirStage,
        src: MirId,
        dst: MirId,
        size: usize,
        op: fn(MirId, MirId, usize) -> Op,
    ) {
        let src = if is_large_immediate(&stage.mir[src])
            || (is_memory(&stage.mir[src]) && is_memory(&stage.mir[dst]))
        {
            self.load(stage, src, Register::R11)
        } else {
            src
        };

        self.emit(stage, op(src, dst, size));
    }

    fn cmp(
        &mut self,
        stage: &mut MirStage,
        src: MirId,
        dst: MirId,
        size: usize,
    ) {
        let dst = if is_immediate(&stage.mir[dst]) {
            self.load(stage, dst, Register::R10)
        } else {
            dst
        };

        self.binary(stage, src, dst, size, Op::Cmp);
    }

    fn imul(
        &mut self,
        stage: &mut MirStage,
        src: MirId,
        dst: MirId,
        size: usize,
    ) {
        if !is_memory(&stage.mir[dst]) {
            self.binary(stage, src, dst, size, Op::Imul);
            return;
        }

        let reg = self.load(stage, dst, Register::R10);
        self.binary(stage, src, reg, size, Op::Imul);
        self.emit(stage, Op::Mov(reg, dst, size));
    }

    fn fp_binary(
        &mut self,
        stage: &mut MirStage,
        src: MirId,
        dst: MirId,
        size: usize,
        op: fn(MirId, MirId, usize) -> Op,
        writes: bool,
    ) {
        let reg = if is_memory(&stage.mir[dst]) {
            self.load(stage, dst, Register::Xmm15)
        } else {
            dst
        };

        self.emit(stage, op(src, reg, size));

        if writes && reg != dst {
            self.emit(stage, Op::MovFp(reg, dst, size));
        }
    }

    fn xor_fp(
        &mut self,
        stage: &mut MirStage,
        src: MirId,
        dst: MirId,
        size: usize,
    ) {
        // This would need a memory operand to be 16 byte aligned.
        let src = if is_memory(&stage.mir[src]) {
            self.load(stage, src, Register::Xmm14)
        } else {
            src
        };

        self.fp_binary(stage, src, dst, size, Op::XorFp, true);
    }

    fn movzx(
        &mut self,
        stage: &mut MirStage,
        src: MirId,
        dst: MirId,
        size: usize,
    ) {
        // Writing the low half of a register clears the rest of it.
        if operand_size(&stage.mir.arena, src) < 4 {
            self.write_reg(stage, dst, false, |dst| Op::Movzx(src, dst, size));
            return;
        }

        let reg = match &stage.mir[dst] {
            Mir::Operand(Operand::Reg(reg), _) => *reg,
            _ => Register::R11,
        };
        let low = Self::reg(stage, reg, 4);
        self.emit(stage, Op::Mov(src, low, 4));
        let whole = Self::reg(stage, reg, size);
        self.copy(stage, whole, dst, size, false);
    }

    fn div(
        &mut self,
        stage: &mut MirStage,
        src: MirId,
        size: usize,
        op: fn(MirId, usize) -> Op,
    ) {
        let src = if is_immediate(&stage.mir[src]) {
            self.load(stage, src, Register::R11)
        } else {
            src
        };

        self.emit(stage, op(src, size));
    }

    fn fpu_move(
        &mut self,
        stage: &mut MirStage,
        operand: MirId,
        size: usize,
        op: fn(MirId, usize) -> Op,
    ) {
        let operand = self.address(stage, operand, Register::R10);
        self.emit(stage, op(operand, size));
    }

    fn prologue(&mut self, stage: &mut MirStage) {
        let rbp = Self::reg(stage, Register::Rbp, 8);
        let rsp = Self::reg(stage, Register::Rsp, 8);

        // The frame starts at a multiple of the alignment, with what rsp was
        // above the saved rbp.
        if let Some(alignment) = self.alignment {
            let old_rsp = Self::reg(stage, Register::R10, 8);
            let mask = alloc_mir(
                &mut stage.mir.arena,
                Mir::Operand(Operand::Imm(-(alignment as i64) as u64), 8),
            );
            self.emit(stage, Op::Mov(rsp, old_rsp, 8));
            self.cfi(stage, Cfi::Frame(Register::R10, 8));
            self.emit(stage, Op::And(mask, rsp, 8));
            self.emit(stage, Op::PushBytes(alignment - 16));
            self.emit(stage, Op::Push(old_rsp, 8));
        }

        self.emit(stage, Op::Push(rbp, 8));
        if self.alignment.is_none() {
            self.cfi(stage, Cfi::Frame(Register::Rsp, 16));
            self.saved_cfi(stage, Register::Rbp, 0);
        }
        self.emit(stage, Op::Mov(rsp, rbp, 8));
        if self.alignment.is_none() {
            self.cfi(stage, Cfi::Frame(Register::Rbp, 16));
        } else {
            self.cfi(stage, Cfi::FrameSaved(Register::Rbp, 8));
            self.saved_cfi(stage, Register::Rbp, 0);
        }
        if self.stack > 0 {
            self.emit(stage, Op::PushBytes(self.stack));
        }

        let mut off = -(self.stack as i32);
        for saved in self.saved.clone() {
            let reg = Self::reg(stage, saved, 8);
            self.emit(stage, Op::Push(reg, 8));
            off -= 8;
            self.saved_cfi(stage, saved, off);
        }
    }

    fn epilogue(&mut self, stage: &mut MirStage) {
        let rbp = Self::reg(stage, Register::Rbp, 8);
        let rsp = Self::reg(stage, Register::Rsp, 8);

        self.cfi(stage, Cfi::Remember);
        for saved in self.saved.clone().into_iter().rev() {
            let reg = Self::reg(stage, saved, 8);
            self.emit(stage, Op::Pop(reg, 8));
            self.cfi(stage, Cfi::Restored(saved));
        }

        // What's left is the space made at the start, if there was any.
        if self.stack > 0 {
            self.emit(stage, Op::Mov(rbp, rsp, 8));
        }
        self.emit(stage, Op::Pop(rbp, 8));
        if self.alignment.is_some() {
            self.cfi(stage, Cfi::FrameSaved(Register::Rsp, 0));
            self.cfi(stage, Cfi::Restored(Register::Rbp));
            self.emit(stage, Op::Pop(rsp, 8));
        } else {
            self.cfi(stage, Cfi::Restored(Register::Rbp));
        }
        self.cfi(stage, Cfi::Frame(Register::Rsp, 8));
    }

    fn op(&mut self, stage: &mut MirStage, id: MirId) {
        let Mir::Op(op) = stage.mir[id].clone() else {
            unreachable!()
        };

        match op {
            Op::Mov(src, dst, size) => self.copy(stage, src, dst, size, false),
            Op::MovFp(src, dst, size) => self.copy(stage, src, dst, size, true),
            Op::Movsx(src, dst, size) => {
                self.write_reg(stage, dst, false, |dst| {
                    Op::Movsx(src, dst, size)
                })
            }
            Op::Movzx(src, dst, size) => self.movzx(stage, src, dst, size),
            Op::Lea(src, dst, size) => {
                let src = self.address(stage, src, Register::R10);
                self.write_reg(stage, dst, false, |dst| {
                    Op::Lea(src, dst, size)
                });
            }
            Op::CvtFpToInt(src, dst, size) => {
                self.write_reg(stage, dst, false, |dst| {
                    Op::CvtFpToInt(src, dst, size)
                })
            }
            Op::CvtFpToFp(src, dst) => {
                self.write_reg(stage, dst, true, |dst| Op::CvtFpToFp(src, dst))
            }
            Op::CvtIntToFp(src, dst, size) => {
                let src = if is_immediate(&stage.mir[src]) {
                    self.load(stage, src, Register::R10)
                } else {
                    src
                };
                self.write_reg(stage, dst, true, |dst| {
                    Op::CvtIntToFp(src, dst, size)
                });
            }
            Op::Add(src, dst, size) => {
                self.binary(stage, src, dst, size, Op::Add)
            }
            Op::Sub(src, dst, size) => {
                self.binary(stage, src, dst, size, Op::Sub)
            }
            Op::And(src, dst, size) => {
                self.binary(stage, src, dst, size, Op::And)
            }
            Op::Or(src, dst, size) => {
                self.binary(stage, src, dst, size, Op::Or)
            }
            Op::Xor(src, dst, size) => {
                self.binary(stage, src, dst, size, Op::Xor)
            }
            Op::Imul(src, dst, size) => self.imul(stage, src, dst, size),
            Op::Cmp(src, dst, size) => self.cmp(stage, src, dst, size),
            Op::Idiv(src, size) => self.div(stage, src, size, Op::Idiv),
            Op::Div(src, size) => self.div(stage, src, size, Op::Div),
            Op::AddFp(src, dst, size) => {
                self.fp_binary(stage, src, dst, size, Op::AddFp, true)
            }
            Op::SubFp(src, dst, size) => {
                self.fp_binary(stage, src, dst, size, Op::SubFp, true)
            }
            Op::MulFp(src, dst, size) => {
                self.fp_binary(stage, src, dst, size, Op::MulFp, true)
            }
            Op::DivFp(src, dst, size) => {
                self.fp_binary(stage, src, dst, size, Op::DivFp, true)
            }
            Op::CmpFp(src, dst, size) => {
                self.fp_binary(stage, src, dst, size, Op::CmpFp, false)
            }
            Op::XorFp(src, dst, size) => self.xor_fp(stage, src, dst, size),
            Op::Push(src, size) => {
                let src = if is_large_immediate(&stage.mir[src]) {
                    self.load(stage, src, Register::R11)
                } else {
                    src
                };
                self.emit(stage, Op::Push(src, size));
            }
            Op::Ret(..) => {
                self.epilogue(stage);
                self.body.push(id);
                self.cfi(stage, Cfi::Recall);
            }
            Op::JmpIndirect(target, labels) => {
                let target = self.address(stage, target, Register::R10);
                self.emit(stage, Op::JmpIndirect(target, labels));
            }
            Op::Fld(src, size) => self.fpu_move(stage, src, size, Op::Fld),
            Op::Fild(src, size) => self.fpu_move(stage, src, size, Op::Fild),
            Op::Fstp(dst, size) => self.fpu_move(stage, dst, size, Op::Fstp),
            Op::Fistp(dst, size) => self.fpu_move(stage, dst, size, Op::Fistp),
            Op::Not(..)
            | Op::Neg(..)
            | Op::Shl(..)
            | Op::Shr(..)
            | Op::Sar(..)
            | Op::Pop(..)
            | Op::Call(..)
            | Op::PushBytes(_)
            | Op::PopBytes(_)
            | Op::Jmp(_)
            | Op::Jcc { .. }
            | Op::Setcc { .. }
            | Op::Cqo(_)
            | Op::Fldcw(_)
            | Op::Fnstcw(_)
            | Op::Fpu(_) => self.body.push(id),
        }
    }
}

impl MirVisitor for Fixup {
    fn enter(&mut self, stage: &mut MirStage, id: MirId) -> Result<(), Error> {
        if let Mir::Object(Object::Function {
            saved,
            stack,
            alignment,
            ..
        }) = &stage.mir[id]
        {
            self.saved = saved.clone();
            self.stack = *stack;
            self.alignment = Some(*alignment)
                .filter(|alignment| *alignment > SysvAbi.stack_alignment());
            self.prologue(stage);
        }
        Ok(())
    }

    fn visit(&mut self, stage: &mut MirStage, id: MirId) -> Result<(), Error> {
        match &mut stage.mir.arena[id.0] {
            Mir::Object(Object::Function { mir, .. }) => {
                *mir = std::mem::take(&mut self.body);
            }
            Mir::Op(_) => self.op(stage, id),
            Mir::Meta(_) => self.body.push(id),
            Mir::Operand(..) | Mir::Object(..) => {}
        }
        Ok(())
    }
}

fn is_same_place(stage: &MirStage, a: MirId, b: MirId) -> bool {
    let (Mir::Operand(a, _), Mir::Operand(b, _)) =
        (&stage.mir[a], &stage.mir[b])
    else {
        return false;
    };

    match (a, b) {
        (Operand::Reg(a), Operand::Reg(b)) => a == b,
        (Operand::Mem(a, a_off), Operand::Mem(b, b_off)) => {
            a_off == b_off
                && matches!(
                    (&stage.mir[*a], &stage.mir[*b]),
                    (
                        Mir::Operand(Operand::Reg(a), _),
                        Mir::Operand(Operand::Reg(b), _),
                    ) if a == b
                )
        }
        _ => false,
    }
}

fn is_immediate(mir: &Mir) -> bool {
    matches!(mir, Mir::Operand(Operand::Imm(_), _))
}

// Only a move to a register can have a 64 bit immediate.
fn is_large_immediate(mir: &Mir) -> bool {
    matches!(mir, Mir::Operand(Operand::Imm(value), _)
        if i32::try_from(*value as i64).is_err())
}
