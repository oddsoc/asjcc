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

use crate::air::CapabilityOp;
pub use crate::mir::regalloc::Pseudo;
use crate::mir::{code, data};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Reg {
    X(u8),
    F(u8),
    // One which has yet to be chosen, or a place on the stack.
    Pseudo(usize),
}

impl Reg {
    // What DWARF numbers it as, which is the same if it holds a capability.
    pub fn dwarf_number(self) -> u8 {
        match self {
            Self::X(n) => n,
            Self::F(n) => 32 + n,
            Self::Pseudo(_) => unreachable!(),
        }
    }
}

pub const ZERO: Reg = Reg::X(0);
pub const RA: Reg = Reg::X(1);
pub const SP: Reg = Reg::X(2);
pub const TP: Reg = Reg::X(4);
// Variables are at an offset from this.
pub const FP: Reg = Reg::X(8);
pub const A0: Reg = Reg::X(10);
pub const A1: Reg = Reg::X(11);
pub const FA0: Reg = Reg::F(10);

// How many registers of each kind hold arguments, the first of which are a0 and
// fa0.
pub const NR_ARG_REGS: usize = 8;

// These are never allocated. The first two hold values which are kept on the
// stack, while they're being used, and the last is for making addresses.
pub const INT_SCRATCH: [Reg; 2] = [Reg::X(29), Reg::X(30)];
pub const FP_SCRATCH: [Reg; 2] = [Reg::F(30), Reg::F(31)];
pub const ADDRESS_SCRATCH: Reg = Reg::X(31);

// What points at a function's arguments on the stack when it's called, if the
// target needs that. It's kept in the other one until the frame is ready.
pub const STACK_ARGS_PTR: Reg = Reg::X(31);
pub const ARGS_PTR: Reg = Reg::X(5);

// What a tail call jumps to, which has to be kept until after undoing the frame.
pub const TAIL_CALLEE: Reg = Reg::X(6);

// What an atomic instruction uses. The old value ends up in the first of these, and
// the rest are overwritten.
pub const ATOMIC_PTR: Reg = A0;
pub const ATOMIC_VALUE: Reg = A1;
pub const ATOMIC_EXPECTED: Reg = Reg::X(12);
pub const ATOMIC_REGS: [Reg; 8] = [
    Reg::X(10),
    Reg::X(11),
    Reg::X(12),
    Reg::X(13),
    Reg::X(14),
    Reg::X(15),
    Reg::X(16),
    Reg::X(17),
];

pub fn int_arg(idx: usize) -> Reg {
    Reg::X(10 + idx as u8)
}

pub fn fp_arg(idx: usize) -> Reg {
    Reg::F(10 + idx as u8)
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Base {
    Reg(Reg),
    Sym(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Address {
    pub base: Base,
    pub off: i64,
}

impl Address {
    pub fn new(base: Reg, off: i64) -> Self {
        Self {
            base: Base::Reg(base),
            off,
        }
    }

    pub fn symbol(name: String) -> Self {
        Self {
            base: Base::Sym(name),
            off: 0,
        }
    }

    pub fn plus(&self, off: usize) -> Self {
        Self {
            base: self.base.clone(),
            off: self.off + off as i64,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AluOp {
    Add,
    Sub,
    Mul,
    // The upper half of the product.
    MulHigh,
    MulHighUnsigned,
    Div,
    DivUnsigned,
    Rem,
    RemUnsigned,
    And,
    Or,
    Xor,
    ShiftLeft,
    ShiftRight,
    ShiftRightSigned,
    Less,
    LessUnsigned,
}

// What an instruction gets its second operand from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    Reg(Reg),
    Imm(i64),
}

impl From<Reg> for Source {
    fn from(reg: Reg) -> Self {
        Self::Reg(reg)
    }
}

impl From<i64> for Source {
    fn from(value: i64) -> Self {
        Self::Imm(value)
    }
}

// The comparisons put their result in an integer register.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FpOp {
    Add,
    Sub,
    Mul,
    Div,
    Equal,
    Less,
    LessOrEq,
}

// When to branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cond {
    Equal,
    NotEqual,
    Less,
    GreaterOrEq,
    LessUnsigned,
    GreaterOrEqUnsigned,
}

impl Cond {
    pub fn negated(self) -> Self {
        match self {
            Self::Equal => Self::NotEqual,
            Self::NotEqual => Self::Equal,
            Self::Less => Self::GreaterOrEq,
            Self::GreaterOrEq => Self::Less,
            Self::LessUnsigned => Self::GreaterOrEqUnsigned,
            Self::GreaterOrEqUnsigned => Self::LessUnsigned,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Callee {
    Sym(String),
    Reg(Reg),
}

// These all give the old value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AtomicOp {
    Exchange,
    Add,
    // Only stores the value if the old one is what's expected.
    CompareExchange,
}

// What's kept in order by a fence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fence {
    // Everything before it with everything after it.
    Full,
    // Loads before it with everything after it.
    Acquire,
    // Everything before it with stores after it.
    Release,
}

// The destination always comes first. The sizes are in bytes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Op {
    LoadImm(Reg, i64),
    Move(Reg, Reg),
    FpMove(Reg, Reg, usize),
    // A floating point number, from its bits as an integer.
    FpConst(Reg, i64, usize),
    // These move bits between the two kinds of register.
    FpFromBits(Reg, Reg, usize),
    FpToBits(Reg, Reg, usize),
    // Those on words only use the low 32 bits, and sign extend the result.
    Alu {
        op: AluOp,
        dst: Reg,
        lhs: Reg,
        rhs: Source,
        is_word: bool,
    },
    Fp {
        op: FpOp,
        dst: Reg,
        lhs: Reg,
        rhs: Reg,
        size: usize,
    },
    FpNeg(Reg, Reg, usize),
    FpAbs(Reg, Reg, usize),
    FpSqrt(Reg, Reg, usize),
    IntToFp {
        dst: Reg,
        src: Reg,
        size: usize,
        int_size: usize,
        is_signed: bool,
    },
    FpToInt {
        dst: Reg,
        src: Reg,
        size: usize,
        int_size: usize,
        is_signed: bool,
    },
    // The size is that of the destination, and the source has the other one.
    FpToFp(Reg, Reg, usize),
    SymAddress(Reg, Address),
    // A capability for the code which is running.
    CodePointer(Reg),
    // Pointers are capabilities if the target has them, which only these can
    // move: by a register, or by a constant.
    PtrAdd(Reg, Reg, Reg),
    PtrAddImm(Reg, Reg, i64),
    // Gives a capability the address in the last register.
    PtrSetAddress(Reg, Reg, Reg),
    Capability {
        op: CapabilityOp,
        dst: Reg,
        src: Reg,
        argument: Option<Reg>,
    },
    // Only allows a capability to be used for this many bytes from its address.
    PtrBounds(Reg, Reg, usize),
    // How far a thread's variable is from the thread pointer.
    ThreadOffset(Reg, String),
    // Loads the pointer to a thread's variable from its table of them.
    ThreadPointer(Reg, String),
    // The same, when where that is in the table isn't known until the program is
    // loaded.
    LibraryThreadPointer(Reg, String),
    Load {
        dst: Reg,
        address: Address,
        size: usize,
        is_signed: bool,
    },
    Store {
        src: Reg,
        address: Address,
        size: usize,
    },
    // Uses the registers above, with the size of what's in memory. The rest of the
    // ones for arguments are used while doing so.
    Atomic(AtomicOp, usize),
    Fence(Fence),
    // The registers are the ones which hold arguments. If the target gives
    // functions a capability for those on the stack, this also has their size.
    Call(Callee, Vec<Reg>, Option<usize>),
    // Jumps to a function after undoing the frame.
    TailCall(Callee, Vec<Reg>),
    Jump(usize),
    // Goes to an address which is one of these labels.
    JumpReg(Reg, Vec<usize>),
    Branch {
        cond: Cond,
        lhs: Reg,
        rhs: Reg,
        label: usize,
    },
    // The registers which hold the result. This becomes the end of the function
    // once it's known what that has to do.
    Return(Vec<Reg>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
}

impl Op {
    // Visits every register which is named by an instruction, with those which
    // are read first. Calls and returns also use some which aren't.
    pub fn visit_regs(&mut self, mut visit: impl FnMut(&mut Reg, Access)) {
        use Access::*;

        match self {
            Self::LoadImm(dst, _)
            | Self::FpConst(dst, ..)
            | Self::SymAddress(dst, _)
            | Self::CodePointer(dst)
            | Self::ThreadOffset(dst, _)
            | Self::ThreadPointer(dst, _)
            | Self::LibraryThreadPointer(dst, _) => visit(dst, Write),
            Self::Move(dst, src)
            | Self::FpMove(dst, src, _)
            | Self::FpFromBits(dst, src, _)
            | Self::FpToBits(dst, src, _)
            | Self::FpNeg(dst, src, _)
            | Self::FpAbs(dst, src, _)
            | Self::FpSqrt(dst, src, _)
            | Self::FpToFp(dst, src, _)
            | Self::IntToFp { dst, src, .. }
            | Self::FpToInt { dst, src, .. }
            | Self::PtrAddImm(dst, src, _)
            | Self::PtrBounds(dst, src, _)
            | Self::Alu {
                dst,
                lhs: src,
                rhs: Source::Imm(_),
                ..
            } => {
                visit(src, Read);
                visit(dst, Write);
            }
            Self::Capability {
                dst, src, argument, ..
            } => {
                visit(src, Read);
                if let Some(argument) = argument {
                    visit(argument, Read);
                }
                visit(dst, Write);
            }
            Self::PtrAdd(dst, lhs, rhs)
            | Self::PtrSetAddress(dst, lhs, rhs)
            | Self::Alu {
                dst,
                lhs,
                rhs: Source::Reg(rhs),
                ..
            }
            | Self::Fp { dst, lhs, rhs, .. } => {
                visit(lhs, Read);
                visit(rhs, Read);
                visit(dst, Write);
            }
            Self::Load { dst, address, .. } => {
                if let Base::Reg(base) = &mut address.base {
                    visit(base, Read);
                }
                visit(dst, Write);
            }
            Self::Store { src, address, .. } => {
                visit(src, Read);
                if let Base::Reg(base) = &mut address.base {
                    visit(base, Read);
                }
            }
            Self::Call(Callee::Reg(target), ..)
            | Self::TailCall(Callee::Reg(target), _)
            | Self::JumpReg(target, _) => visit(target, Read),
            Self::Branch { lhs, rhs, .. } => {
                visit(lhs, Read);
                visit(rhs, Read);
            }
            Self::Call(Callee::Sym(_), ..)
            | Self::TailCall(Callee::Sym(_), _)
            | Self::Atomic(..)
            | Self::Fence(..)
            | Self::Jump(_)
            | Self::Return(_) => {}
        }
    }
}

pub type Inst = code::Inst<Op>;

#[derive(Debug, Default)]
pub struct Function {
    pub name: String,
    pub is_global: bool,
    pub code: Vec<Inst>,
    pub pseudos: Vec<Pseudo>,
    // How much is used below the frame pointer, and how much is needed at the
    // bottom of the stack for arguments.
    pub stack: usize,
    pub outgoing: usize,
    // How much is kept between the frame pointer and the stack arguments, which
    // is where a variadic function saves its other arguments.
    pub reserved: usize,
    // Whether it uses the capability for its arguments on the stack.
    pub has_args_ptr: bool,
    pub alignment: usize,
    // The registers to put back at the end, and where they're kept.
    pub saved: Vec<(Reg, i64)>,
    // Labels after calls to setjmp and others like it, which any call after them could
    // go back to.
    pub returned_to: Vec<usize>,
}

pub type Object = data::Object<Function>;

pub type Program = data::Program<Function>;

// Whether an instruction has room for an immediate.
pub fn fits_imm(value: i64) -> bool {
    (-2048..2048).contains(&value)
}
