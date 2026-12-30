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

use std::collections::HashSet;
use std::fmt::{Display, Formatter, Result};

use crate::debug::{DebugInfo, Line};
use crate::mir::data;
pub use crate::mir::regalloc::Pseudo;

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum CondCode {
    Eq,
    NotEq,
    Less,
    LessOrEq,
    Greater,
    GreaterOrEq,
    Above,
    AboveOrEq,
    Below,
    BelowOrEq,
    Parity,
    NoParity,
}

impl CondCode {
    pub fn negated(self) -> Self {
        match self {
            Self::Eq => Self::NotEq,
            Self::NotEq => Self::Eq,
            Self::Less => Self::GreaterOrEq,
            Self::LessOrEq => Self::Greater,
            Self::Greater => Self::LessOrEq,
            Self::GreaterOrEq => Self::Less,
            Self::Above => Self::BelowOrEq,
            Self::AboveOrEq => Self::Below,
            Self::Below => Self::AboveOrEq,
            Self::BelowOrEq => Self::Above,
            Self::Parity => Self::NoParity,
            Self::NoParity => Self::Parity,
        }
    }
}

impl Display for CondCode {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        f.write_str(match self {
            Self::Eq => "e",
            Self::NotEq => "ne",
            Self::Less => "l",
            Self::LessOrEq => "le",
            Self::Greater => "g",
            Self::GreaterOrEq => "ge",
            Self::Above => "a",
            Self::AboveOrEq => "ae",
            Self::Below => "b",
            Self::BelowOrEq => "be",
            Self::Parity => "p",
            Self::NoParity => "np",
        })
    }
}

#[rustfmt::skip]
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Register {
    Rax, Rbx, Rcx, Rdx, Rsi, Rdi, Rsp, Rbp,
    R8, R9, R10, R11, R12, R13, R14, R15,
    Xmm0, Xmm1, Xmm2, Xmm3, Xmm4, Xmm5, Xmm6, Xmm7,
    Xmm8, Xmm9, Xmm10, Xmm11, Xmm12, Xmm13, Xmm14, Xmm15,
}

impl Register {
    pub fn is_xmm(self) -> bool {
        self as usize >= Self::Xmm0 as usize
    }

    // The name of its low bytes, or of all of a vector register.
    pub fn name(self, size: usize) -> String {
        const OLD_NAMES: [&str; 8] =
            ["ax", "bx", "cx", "dx", "si", "di", "sp", "bp"];
        let idx = self as usize;
        match (idx, size) {
            (16.., _) => format!("xmm{}", idx - 16),
            (8.., 1) => format!("r{idx}b"),
            (8.., 2) => format!("r{idx}w"),
            (8.., 4) => format!("r{idx}d"),
            (8.., _) => format!("r{idx}"),
            (0..4, 1) => format!("{}l", &OLD_NAMES[idx][..1]),
            (_, 1) => format!("{}l", OLD_NAMES[idx]),
            (_, 2) => OLD_NAMES[idx].to_string(),
            (_, 4) => format!("e{}", OLD_NAMES[idx]),
            _ => format!("r{}", OLD_NAMES[idx]),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperandId(usize);

#[derive(Debug, PartialEq, Clone)]
pub enum Operand {
    Imm(u64),
    Pseudo(usize),
    Mem(OperandId, i32),
    Idx {
        base: OperandId,
        index: OperandId,
        scale: usize,
        off: i32,
    },
    Reg(Register),
    Sym(String, i32),
    // Where the dynamic linker puts the address of a symbol.
    SymAddress(String),
    // Where the variables of the current thread are, and how far one is from
    // there.
    ThreadPointer,
    ThreadOffset(String),
}

// The operands of a function, with their sizes, and the one which everything on the
// stack is found from. That's rbp, but rbp can also be given a value instead, if
// the frame is found from rsp.
#[derive(Debug, Default)]
pub struct Operands(Vec<(Operand, usize)>, Option<OperandId>);

impl std::ops::Index<OperandId> for Operands {
    type Output = Operand;

    fn index(&self, id: OperandId) -> &Operand {
        &self.0[id.0].0
    }
}

impl Operands {
    pub fn add(&mut self, operand: Operand, size: usize) -> OperandId {
        self.0.push((operand, size));
        OperandId(self.0.len() - 1)
    }

    pub fn reg(&mut self, reg: Register, size: usize) -> OperandId {
        self.add(Operand::Reg(reg), size)
    }

    pub fn frame(&mut self) -> OperandId {
        if let Some(frame) = self.1 {
            return frame;
        }
        let frame = self.reg(Register::Rbp, 8);
        self.1 = Some(frame);
        frame
    }

    pub fn is_frame(&self, id: OperandId) -> bool {
        Some(id) == self.1
    }

    // Whether something is on the stack, found from the frame.
    pub fn is_in_frame(&self, id: OperandId) -> bool {
        match self[id] {
            Operand::Mem(base, _) | Operand::Idx { base, .. } => {
                self.is_frame(base)
            }
            _ => false,
        }
    }

    pub fn mem(&mut self, base: OperandId, off: i32, size: usize) -> OperandId {
        self.add(Operand::Mem(base, off), size)
    }

    // Immediates are always sign extended from their size.
    pub fn imm(&mut self, value: u64, size: usize) -> OperandId {
        let shift = 64 - size * 8;
        let value = (((value << shift) as i64) >> shift) as u64;
        self.add(Operand::Imm(value), size)
    }

    pub fn ids(&self) -> impl Iterator<Item = OperandId> + use<> {
        (0..self.0.len()).map(OperandId)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Operand> {
        self.0.iter().map(|(operand, _)| operand)
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Operand> {
        self.0.iter_mut().map(|(operand, _)| operand)
    }

    pub fn size(&self, id: OperandId) -> usize {
        self.0[id.0].1
    }

    pub fn is_memory(&self, id: OperandId) -> bool {
        !matches!(
            self[id],
            Operand::Imm(_) | Operand::Pseudo(_) | Operand::Reg(_)
        )
    }

    pub fn is_immediate(&self, id: OperandId) -> bool {
        matches!(self[id], Operand::Imm(_))
    }

    // Only a move to a register can have a 64 bit immediate.
    pub fn is_large_immediate(&self, id: OperandId) -> bool {
        matches!(self[id], Operand::Imm(value)
            if i32::try_from(value as i64).is_err())
    }
}

// Operations on the values at the top of the x87 stack. Those with two operands
// remove both, and the first was the first to be loaded.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum FpuOp {
    Add,
    Sub,
    Mul,
    Div,
    Neg,
    // Loads zero.
    Zero,
    // The second to be loaded is the one compared with the other.
    Cmp,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Unary {
    Not,
    Neg,
    Idiv,
    Div,
    // These multiply by rax, and put the upper half of the product in rdx.
    ImulHigh,
    MulHigh,
    Push,
    Pop,
    // These move values between memory and the x87 stack, which isn't used for
    // anything else. The integer ones convert them too.
    Fld,
    Fild,
    Fstp,
    Fistp,
    // The x87 control word.
    Fldcw,
    Fnstcw,
}

// The second operand is the destination, and is also read if it's arithmetic.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Binary {
    Lea,
    Mov,
    Movsx,
    Movzx,
    CvtFpToInt,
    CvtIntToFp,
    CvtFpToFp,
    Add,
    Sub,
    Imul,
    And,
    Or,
    Xor,
    Shl,
    Shr,
    Sar,
    Cmp,
    // Compares what both have in common with zero.
    Test,
    MovFp,
    AddFp,
    SubFp,
    MulFp,
    DivFp,
    XorFp,
    CmpFp,
}

// These use memory in one step. The first two swap in the old value of it, and the
// last compares it with what's in rax, which is given the old value.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Locked {
    Exchange,
    Add,
    CompareExchange,
}

#[derive(Debug, PartialEq, Clone)]
pub enum Op {
    Unary(Unary, OperandId),
    Binary(Binary, OperandId, OperandId),
    // The first operand is a register, and the second is in memory.
    Locked(Locked, OperandId, OperandId),
    Fence,
    Setcc(CondCode, OperandId),
    // Copies the first operand to the second if the condition holds.
    Cmov(CondCode, OperandId, OperandId),
    Cqo(usize),
    Fpu(FpuOp),
    // The function, and the registers which hold its arguments.
    Call(OperandId, Vec<Register>),
    // The registers which hold the result.
    Ret(Vec<Register>),
    PushBytes(usize),
    PopBytes(usize),
    Jmp(usize),
    Jcc(CondCode, usize),
    // Where the address to jump to is kept, and the labels it could be of.
    JmpIndirect(OperandId, Vec<usize>),
}

// How a debugger finds the caller of a function, and what its registers were.
// The frame of a function is said to be just above its return address.
#[derive(Debug, PartialEq, Clone)]
pub enum Cfi {
    // The frame is at an offset from a register.
    Frame(Register, i32),
    // What rsp was at the start is kept at an offset from a register.
    FrameSaved(Register, i32),
    // A register was saved at an offset from the frame, or from rbp.
    Saved(Register, i32),
    SavedByRbp(Register, i32),
    Restored(Register),
    // The end of a function can be in the middle of its code, so what's known is
    // put back afterwards.
    Remember,
    Recall,
}

#[derive(Debug, PartialEq, Clone)]
pub enum Inst {
    Op(Op),
    Label(usize),
    Line(Line),
    Cfi(Cfi),
}

#[derive(Debug, Default)]
pub struct Function {
    pub name: String,
    pub is_global: bool,
    pub stack: usize,
    // Anything over the ABI's needs setting up at the start.
    pub alignment: usize,
    // Whether rsp is moved by more than calls.
    pub moves_stack: bool,
    // Whether rbp holds a value like any other register, and what's on the stack is
    // found from rsp.
    pub frame_from_rsp: bool,
    pub saved: Vec<Register>,
    // Where the values which didn't get a register are, from rbp. Nothing else
    // can change them, as their addresses are never taken.
    pub spill_slots: HashSet<i32>,
    pub pseudos: Vec<Pseudo>,
    pub operands: Operands,
    pub code: Vec<Inst>,
}

pub type Object = data::Object<Function>;

#[derive(Debug)]
pub struct Program {
    pub objects: Vec<Object>,
    pub debug: Option<DebugInfo>,
}
