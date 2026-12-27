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

use crate::air::tac::{CapabilityOp, Section};
use crate::long_double::LongDouble;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Reg {
    X(u8),
    F(u8),
    // One which has yet to be chosen, or a place on the stack.
    Pseudo(usize),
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

pub fn int_arg(idx: usize) -> Reg {
    Reg::X(10 + idx as u8)
}

pub fn fp_arg(idx: usize) -> Reg {
    Reg::F(10 + idx as u8)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Base {
    Reg(Reg),
    Sym(String),
}

#[derive(Debug, Clone, PartialEq)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AluOp {
    Add,
    Sub,
    Mul,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FpOp {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FpCompare {
    Equal,
    Less,
    LessOrEq,
}

// When to branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

#[derive(Debug, Clone, PartialEq)]
pub enum Callee {
    Sym(String),
    Reg(Reg),
}

// The destination always comes first. The sizes are in bytes.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    LoadImm(Reg, i64),
    Move(Reg, Reg),
    FpMove(Reg, Reg, usize),
    // These move bits between the two kinds of register.
    FpFromBits(Reg, Reg, usize),
    FpToBits(Reg, Reg, usize),
    // Those on words only use the low 32 bits, and sign extend the result.
    Alu {
        op: AluOp,
        dst: Reg,
        lhs: Reg,
        rhs: Reg,
        is_word: bool,
    },
    AluImm {
        op: AluOp,
        dst: Reg,
        lhs: Reg,
        imm: i64,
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
    // The destination is an integer register.
    FpCompare {
        op: FpCompare,
        dst: Reg,
        lhs: Reg,
        rhs: Reg,
        size: usize,
    },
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
    // The registers are the ones which hold arguments. If the target gives
    // functions a capability for those on the stack, this also has their size.
    Call(Callee, Vec<Reg>, Option<usize>),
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
            | Self::SymAddress(dst, _)
            | Self::ThreadOffset(dst, _)
            | Self::ThreadPointer(dst, _) => visit(dst, Write),
            Self::Move(dst, src)
            | Self::FpMove(dst, src, _)
            | Self::FpFromBits(dst, src, _)
            | Self::FpToBits(dst, src, _)
            | Self::FpNeg(dst, src, _)
            | Self::FpToFp(dst, src, _)
            | Self::IntToFp { dst, src, .. }
            | Self::FpToInt { dst, src, .. }
            | Self::PtrAddImm(dst, src, _)
            | Self::PtrBounds(dst, src, _)
            | Self::AluImm { dst, lhs: src, .. } => {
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
            | Self::Alu { dst, lhs, rhs, .. }
            | Self::Fp { dst, lhs, rhs, .. }
            | Self::FpCompare { dst, lhs, rhs, .. } => {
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
            Self::Call(Callee::Reg(target), ..) | Self::JumpReg(target, _) => {
                visit(target, Read)
            }
            Self::Branch { lhs, rhs, .. } => {
                visit(lhs, Read);
                visit(rhs, Read);
            }
            Self::Call(Callee::Sym(_), ..)
            | Self::Jump(_)
            | Self::Return(_) => {}
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Inst {
    Op(Op),
    Label(usize),
}

#[derive(Debug, Clone, Copy)]
pub struct Pseudo {
    pub size: usize,
    pub is_fp: bool,
}

#[derive(Debug)]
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
    // How much of the stack a saved integer register needs.
    pub word: usize,
    // The registers to put back at the end, and where they're kept.
    pub saved: Vec<(Reg, i64)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Init {
    Integer {
        size: usize,
        value: u64,
    },
    Float(f32),
    Double(f64),
    LongDouble(LongDouble),
    String {
        size: usize,
        value: Vec<u8>,
    },
    // The address of a symbol, or a capability for it. That depends on the type
    // of what's being initialised, not on what the symbol is.
    Sym {
        name: String,
        off: i64,
        is_capability: bool,
    },
    Label(usize),
}

impl Init {
    pub fn is_zero(&self) -> bool {
        match self {
            Self::Integer { value, .. } => *value == 0,
            Self::Float(value) => value.to_bits() == 0,
            Self::Double(value) => value.to_bits() == 0,
            Self::LongDouble(value) => value.is_all_zeros(),
            Self::String { value, .. } => value.iter().all(|b| *b == 0),
            Self::Sym { .. } | Self::Label(_) => false,
        }
    }

    pub fn is_capability(&self) -> bool {
        matches!(
            self,
            Self::Sym {
                is_capability: true,
                ..
            }
        )
    }

    // Unlike comparing them, this tells zeros with different signs apart.
    pub fn is_same_const(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Float(a), Self::Float(b)) => a.to_bits() == b.to_bits(),
            (Self::Double(a), Self::Double(b)) => a.to_bits() == b.to_bits(),
            (Self::LongDouble(a), Self::LongDouble(b)) => a == b,
            _ => false,
        }
    }
}

#[derive(Debug)]
pub struct Data {
    pub name: String,
    pub is_global: bool,
    pub section: Section,
    pub inits: Vec<Init>,
    pub alignment: usize,
    pub size: usize,
}

#[derive(Debug)]
pub enum Object {
    Function(Function),
    Data(Data),
}

#[derive(Debug)]
pub struct Program {
    pub is_purecap: bool,
    pub objects: Vec<Object>,
}

// Whether an instruction has room for an immediate.
pub fn fits_imm(value: i64) -> bool {
    (-2048..2048).contains(&value)
}
