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

use super::abi::SysvAbi;
use super::addressing::{find_foldable, pseudo_name};
use super::fixup::Fixup;
use super::regalloc::RegisterAllocator;
use crate::air::ssa;
use crate::air::tac::{self, AirStage, Section, Tac, TacArena, TacId};
use crate::debug::{DebugInfo, Line, Storage};
use crate::mir::MirGenerator as AbstractMirGenerator;
use crate::mir::abi::Abi;

use crate::long_double::LongDouble;
use crate::types::{
    TypeKind, TypeRef, alignment_of, as_base_type, fits_in_register,
    is_array_type, is_fp_type, is_function_type, is_long_double_type,
    is_scalar_type, is_signed, is_struct_type, size_of,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MirId(pub usize);

#[derive(Debug, PartialEq, Clone)]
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
    fn negated(self) -> Self {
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

impl std::fmt::Display for CondCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Eq => write!(f, "e"),
            Self::NotEq => write!(f, "ne"),
            Self::Less => write!(f, "l"),
            Self::LessOrEq => write!(f, "le"),
            Self::Greater => write!(f, "g"),
            Self::GreaterOrEq => write!(f, "ge"),
            Self::Above => write!(f, "a"),
            Self::AboveOrEq => write!(f, "ae"),
            Self::Below => write!(f, "b"),
            Self::BelowOrEq => write!(f, "be"),
            Self::Parity => write!(f, "p"),
            Self::NoParity => write!(f, "np"),
        }
    }
}

#[derive(Debug, PartialEq, Clone, Copy)]
#[allow(unused)]
pub enum Register {
    Rax,
    Rbx,
    Rcx,
    Rdx,
    Rsi,
    Rdi,
    Rsp,
    Rbp,
    R8,
    R9,
    R10,
    R11,
    R12,
    R13,
    R14,
    R15,
    Xmm0,
    Xmm1,
    Xmm2,
    Xmm3,
    Xmm4,
    Xmm5,
    Xmm6,
    Xmm7,
    Xmm8,
    Xmm9,
    Xmm10,
    Xmm11,
    Xmm12,
    Xmm13,
    Xmm14,
    Xmm15,
}

impl std::fmt::Display for Register {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rax => write!(f, "rax"),
            Self::Rbx => write!(f, "rbx"),
            Self::Rcx => write!(f, "rcx"),
            Self::Rdx => write!(f, "rdx"),
            Self::Rsi => write!(f, "rsi"),
            Self::Rdi => write!(f, "rdi"),
            Self::Rsp => write!(f, "rsp"),
            Self::Rbp => write!(f, "rbp"),
            Self::R8 => write!(f, "r8"),
            Self::R9 => write!(f, "r9"),
            Self::R10 => write!(f, "r10"),
            Self::R11 => write!(f, "r11"),
            Self::R12 => write!(f, "r12"),
            Self::R13 => write!(f, "r13"),
            Self::R14 => write!(f, "r14"),
            Self::R15 => write!(f, "r15"),
            Self::Xmm0 => write!(f, "xmm0"),
            Self::Xmm1 => write!(f, "xmm1"),
            Self::Xmm2 => write!(f, "xmm2"),
            Self::Xmm3 => write!(f, "xmm3"),
            Self::Xmm4 => write!(f, "xmm4"),
            Self::Xmm5 => write!(f, "xmm5"),
            Self::Xmm6 => write!(f, "xmm6"),
            Self::Xmm7 => write!(f, "xmm7"),
            Self::Xmm8 => write!(f, "xmm8"),
            Self::Xmm9 => write!(f, "xmm9"),
            Self::Xmm10 => write!(f, "xmm10"),
            Self::Xmm11 => write!(f, "xmm11"),
            Self::Xmm12 => write!(f, "xmm12"),
            Self::Xmm13 => write!(f, "xmm13"),
            Self::Xmm14 => write!(f, "xmm14"),
            Self::Xmm15 => write!(f, "xmm15"),
        }
    }
}

impl Register {
    pub fn is_xmm(self) -> bool {
        self as usize >= Self::Xmm0 as usize
    }

    pub fn name(self, size: usize) -> &'static str {
        match (self, size) {
            (Self::Rax, 1) => "%al",
            (Self::Rax, 2) => "%ax",
            (Self::Rax, 4) => "%eax",
            (Self::Rax, 8) => "%rax",
            (Self::Rbx, 1) => "%bl",
            (Self::Rbx, 2) => "%bx",
            (Self::Rbx, 4) => "%ebx",
            (Self::Rbx, 8) => "%rbx",
            (Self::Rcx, 1) => "%cl",
            (Self::Rcx, 2) => "%cx",
            (Self::Rcx, 4) => "%ecx",
            (Self::Rcx, 8) => "%rcx",
            (Self::Rdx, 1) => "%dl",
            (Self::Rdx, 2) => "%dx",
            (Self::Rdx, 4) => "%edx",
            (Self::Rdx, 8) => "%rdx",
            (Self::Rsi, 1) => "%sil",
            (Self::Rsi, 2) => "%si",
            (Self::Rsi, 4) => "%esi",
            (Self::Rsi, 8) => "%rsi",
            (Self::Rdi, 1) => "%dil",
            (Self::Rdi, 2) => "%di",
            (Self::Rdi, 4) => "%edi",
            (Self::Rdi, 8) => "%rdi",
            (Self::Rsp, 1) => "%spl",
            (Self::Rsp, 2) => "%sp",
            (Self::Rsp, 4) => "%esp",
            (Self::Rsp, 8) => "%rsp",
            (Self::Rbp, 1) => "%bpl",
            (Self::Rbp, 2) => "%bp",
            (Self::Rbp, 4) => "%ebp",
            (Self::Rbp, 8) => "%rbp",
            (Self::R8, 1) => "%r8b",
            (Self::R8, 2) => "%r8w",
            (Self::R8, 4) => "%r8d",
            (Self::R8, 8) => "%r8",
            (Self::R9, 1) => "%r9b",
            (Self::R9, 2) => "%r9w",
            (Self::R9, 4) => "%r9d",
            (Self::R9, 8) => "%r9",
            (Self::R10, 1) => "%r10b",
            (Self::R10, 2) => "%r10w",
            (Self::R10, 4) => "%r10d",
            (Self::R10, 8) => "%r10",
            (Self::R11, 1) => "%r11b",
            (Self::R11, 2) => "%r11w",
            (Self::R11, 4) => "%r11d",
            (Self::R11, 8) => "%r11",
            (Self::R12, 1) => "%r12b",
            (Self::R12, 2) => "%r12w",
            (Self::R12, 4) => "%r12d",
            (Self::R12, 8) => "%r12",
            (Self::R13, 1) => "%r13b",
            (Self::R13, 2) => "%r13w",
            (Self::R13, 4) => "%r13d",
            (Self::R13, 8) => "%r13",
            (Self::R14, 1) => "%r14b",
            (Self::R14, 2) => "%r14w",
            (Self::R14, 4) => "%r14d",
            (Self::R14, 8) => "%r14",
            (Self::R15, 1) => "%r15b",
            (Self::R15, 2) => "%r15w",
            (Self::R15, 4) => "%r15d",
            (Self::R15, 8) => "%r15",
            (Self::Xmm0, _) => "%xmm0",
            (Self::Xmm1, _) => "%xmm1",
            (Self::Xmm2, _) => "%xmm2",
            (Self::Xmm3, _) => "%xmm3",
            (Self::Xmm4, _) => "%xmm4",
            (Self::Xmm5, _) => "%xmm5",
            (Self::Xmm6, _) => "%xmm6",
            (Self::Xmm7, _) => "%xmm7",
            (Self::Xmm8, _) => "%xmm8",
            (Self::Xmm9, _) => "%xmm9",
            (Self::Xmm10, _) => "%xmm10",
            (Self::Xmm11, _) => "%xmm11",
            (Self::Xmm12, _) => "%xmm12",
            (Self::Xmm13, _) => "%xmm13",
            (Self::Xmm14, _) => "%xmm14",
            (Self::Xmm15, _) => "%xmm15",
            _ => unreachable!(),
        }
    }
}

#[derive(Debug, PartialEq, Clone)]
pub enum Operand {
    Imm(u64),
    Pseudo(usize),
    Mem(MirId, i32),
    Idx {
        base: MirId,
        index: MirId,
        scale: usize,
        off: i32,
    },
    Reg(Register),
    Sym(String, i32),
    // Where the variables of the current thread are, and how far one is from
    // there.
    ThreadPointer,
    ThreadOffset(String),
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

#[derive(Debug, PartialEq, Clone)]
pub enum Op {
    // The registers which hold the result.
    Ret(Vec<Register>),
    Lea(MirId, MirId, usize),
    Mov(MirId, MirId, usize),
    MovFp(MirId, MirId, usize),
    Movsx(MirId, MirId, usize),
    Movzx(MirId, MirId, usize),
    CvtFpToInt(MirId, MirId, usize),
    CvtIntToFp(MirId, MirId, usize),
    CvtFpToFp(MirId, MirId),
    Not(MirId, usize),
    Neg(MirId, usize),
    Imul(MirId, MirId, usize),
    Idiv(MirId, usize),
    Div(MirId, usize),
    Add(MirId, MirId, usize),
    Sub(MirId, MirId, usize),
    Shl(MirId, MirId, usize),
    Shr(MirId, MirId, usize),
    Sar(MirId, MirId, usize),
    And(MirId, MirId, usize),
    Or(MirId, MirId, usize),
    Xor(MirId, MirId, usize),
    XorFp(MirId, MirId, usize),
    Cmp(MirId, MirId, usize),
    CmpFp(MirId, MirId, usize),
    Push(MirId, usize),
    Pop(MirId, usize),
    // The function, and the registers which hold its arguments.
    Call(MirId, Vec<Register>),
    PushBytes(usize),
    PopBytes(usize),
    Jmp(MirId),
    // Where the address to jump to is kept, and the labels it could be of.
    JmpIndirect(MirId, Vec<MirId>),
    Jcc { cond: CondCode, label: MirId },
    Setcc { cond: CondCode, dst: MirId },
    Cqo(usize),
    AddFp(MirId, MirId, usize),
    SubFp(MirId, MirId, usize),
    MulFp(MirId, MirId, usize),
    DivFp(MirId, MirId, usize),
    // These move values between memory and the x87 stack, which isn't used for
    // anything else. The integer ones convert them too.
    Fld(MirId, usize),
    Fild(MirId, usize),
    Fstp(MirId, usize),
    Fistp(MirId, usize),
    // The x87 control word.
    Fldcw(MirId),
    Fnstcw(MirId),
    Fpu(FpuOp),
}

#[derive(Debug, PartialEq, Clone)]
pub enum Object {
    Function {
        name: String,
        global: bool,
        stack: usize,
        // Anything over the ABI's needs setting up at the start.
        alignment: usize,
        saved: Vec<Register>,
        mir: Vec<MirId>,
    },
    Data {
        name: String,
        global: bool,
        section: Section,
        inits: Vec<MirId>,
        alignment: usize,
        total_size: usize,
    },
    InitInteger {
        size: usize,
        value: u64,
    },
    InitFloat(f32),
    InitDouble(f64),
    InitLongDouble(LongDouble),
    InitString {
        size: usize,
        value: Vec<u8>,
    },
    InitSym(String, i64),
    InitLabel(MirId),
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
pub enum Meta {
    Label(usize),
    Line(Line),
    Cfi(Cfi),
}

#[derive(Debug, PartialEq, Clone)]
pub enum Mir {
    Op(Op),
    Operand(Operand, usize),
    Object(Object),
    Meta(Meta),
}

// Where the register arguments of a variadic function are saved. Each vector
// register is given 16 bytes.
const GP_SAVE_SIZE: usize = 6 * 8;
const REG_SAVE_SIZE: usize = GP_SAVE_SIZE + 8 * 16;

// What va_start needs to know about the function it's used in.
struct VarArgs {
    reg_save_area: MirId,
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

// The value of a case, and where it is.
type Case = (u64, MirId);

// A jump table needs this many cases to be worthwhile, and no more than this
// many entries for each of them.
const MIN_TABLE_CASES: usize = 5;
const MAX_ENTRIES_PER_CASE: u64 = 4;

// Any more than this are searched rather than being tried in turn.
const MAX_CASES_IN_TURN: usize = 4;

#[derive(Debug)]
pub struct MirArena {
    pub arena: Vec<Mir>,
    pub top_level: Vec<MirId>,
}

impl std::ops::Index<MirId> for MirArena {
    type Output = Mir;

    fn index(&self, id: MirId) -> &Mir {
        &self.arena[id.0]
    }
}

#[derive(Debug)]
pub struct MirStage {
    pub mir: MirArena,
    pub pseudos: Vec<Pseudo>,
    pub debug: Option<DebugInfo>,
}

// A value which has yet to be given a register or a place on the stack.
#[derive(Debug, Clone)]
pub struct Pseudo {
    pub size: usize,
    pub is_fp: bool,
}

// What's kept while generating a function.
#[derive(Default)]
struct FunctionState {
    variables: HashMap<String, MirId>,
    labels: HashMap<usize, MirId>,
    // The variables which have to stay in memory, as they're used by address.
    aliased: HashSet<String>,
    // How many times each variable is read.
    nr_uses: HashMap<String, usize>,
    // The variables which are only used as addresses by instructions which can
    // include them, and once they've been set, what they point at.
    foldable: HashSet<String>,
    pointees: HashMap<String, MirId>,
    var_args: Option<VarArgs>,
    // Where to put a result which is returned in memory.
    return_ptr: Option<MirId>,
    // Places in memory for passing values to and from the x87 stack, and for
    // part of an eightbyte.
    fpu_slot: Option<MirId>,
    eightbyte_slot: Option<MirId>,
    stack_top: i32,
    frame_alignment: usize,
}

pub struct MirGenerator {
    arena: Vec<Mir>,
    mir_ids: Vec<MirId>,
    next_label: usize,
    function: FunctionState,
    pseudos: Vec<Pseudo>,
    // The initialiser of each floating point constant, and its size.
    fp_consts: Vec<(Object, usize)>,
    jump_tables: Vec<MirId>,
    tac_arena: TacArena,
    abi: SysvAbi,
    debug: Option<DebugInfo>,
}

impl MirGenerator {
    fn label(&mut self, idx: usize) -> MirId {
        let len = self.arena.len();
        *self.function.labels.entry(idx).or_insert_with(|| {
            let id = MirId(len);
            self.arena.push(Mir::Meta(Meta::Label(idx)));
            id
        })
    }

    fn new_label(&mut self) -> MirId {
        let idx = self.next_label;
        self.next_label += 1;
        self.label(idx)
    }

    fn alloc(&mut self, mir: Mir) -> MirId {
        alloc_mir(&mut self.arena, mir)
    }

    fn emit(&mut self, mir: MirId) {
        self.mir_ids.push(mir);
    }

    fn emit_op(&mut self, op: Op) {
        let id = self.alloc(Mir::Op(op));
        self.emit(id);
    }

    fn operand_size(&self, operand: MirId) -> usize {
        operand_size(&self.arena, operand)
    }

    fn reg(&mut self, reg: Register, size: usize) -> MirId {
        self.alloc(Mir::Operand(Operand::Reg(reg), size))
    }

    fn pseudo(&mut self, size: usize, is_fp: bool) -> MirId {
        let id = self.pseudos.len();
        self.pseudos.push(Pseudo { size, is_fp });
        self.alloc(Mir::Operand(Operand::Pseudo(id), size))
    }

    fn mem(&mut self, base: MirId, off: i32, size: usize) -> MirId {
        self.alloc(Mir::Operand(Operand::Mem(base, off), size))
    }

    // Immediates are always sign extended from their size.
    fn imm(&mut self, value: u64, size: usize) -> MirId {
        let shift = 64 - size * 8;
        let value = (((value << shift) as i64) >> shift) as u64;
        self.alloc(Mir::Operand(Operand::Imm(value), size))
    }

    // Refers to the low bytes of an operand.
    fn low_bytes(&mut self, operand: MirId, size: usize) -> MirId {
        match &self.arena[operand.0] {
            Mir::Operand(_, old_size) if *old_size == size => operand,
            Mir::Operand(Operand::Imm(value), _) => {
                let value = *value;
                self.imm(value, size)
            }
            Mir::Operand(op, _) => {
                let op = op.clone();
                self.alloc(Mir::Operand(op, size))
            }
            _ => unreachable!(),
        }
    }

    fn mov(&mut self, src: MirId, dst: MirId) {
        let size = self.operand_size(dst);
        if self.operand_size(src) < size {
            self.zero_extend(src, dst);
        } else {
            let src = self.low_bytes(src, size);
            self.emit_op(Op::Mov(src, dst, size));
        }
    }

    fn mov_scalar(&mut self, is_fp: bool, src: MirId, dst: MirId) {
        if is_fp {
            self.emit_op(Op::MovFp(src, dst, self.operand_size(dst)));
        } else {
            self.mov(src, dst);
        }
    }

    fn zero_extend(&mut self, src: MirId, dst: MirId) {
        let size = self.operand_size(dst);
        let src_size = self.operand_size(src);

        if let Mir::Operand(Operand::Imm(value), _) = &self.arena[src.0] {
            let value = value & (!0 >> (64 - src_size * 8));
            let imm = self.imm(value, size);
            self.emit_op(Op::Mov(imm, dst, size));
        } else {
            self.emit_op(Op::Movzx(src, dst, size));
        }
    }

    fn sign_extend(&mut self, src: MirId, dst: MirId) {
        let size = self.operand_size(dst);

        if let Mir::Operand(Operand::Imm(value), _) = &self.arena[src.0] {
            let value = *value;
            let imm = self.imm(value, size);
            self.emit_op(Op::Mov(imm, dst, size));
        } else {
            self.emit_op(Op::Movsx(src, dst, size));
        }
    }

    // Puts a pointer somewhere it can be dereferenced from.
    fn address_in_reg(&mut self, ptr: MirId) -> MirId {
        if let Mir::Operand(Operand::Pseudo(_), _) = &self.arena[ptr.0] {
            return ptr;
        }

        let reg = self.pseudo(8, false);
        self.mov(ptr, reg);
        reg
    }

    fn pointee(&mut self, ptr: TacId, size: usize) -> MirId {
        if let Some(pointee) = pseudo_name(&self.tac_arena, ptr)
            .and_then(|name| self.function.pointees.get(name))
        {
            return self.low_bytes(*pointee, size);
        }

        let ptr = self.operand(ptr);
        let base = self.address_in_reg(ptr);
        self.mem(base, 0, size)
    }

    // Points a variable at something in memory.
    fn set_pointee(&mut self, ptr: TacId, pointee: MirId) {
        if let Some(name) = pseudo_name(&self.tac_arena, ptr)
            && self.function.foldable.contains(name)
        {
            self.function.pointees.insert(name.to_string(), pointee);
            return;
        }

        let ptr = self.operand(ptr);
        if let Mir::Operand(Operand::Mem(base, 0), _) = &self.arena[pointee.0] {
            self.mov(*base, ptr);
        } else {
            self.emit_op(Op::Lea(pointee, ptr, 8));
        }
    }

    fn stack_slot(&mut self, size: usize, align: usize) -> MirId {
        self.function.stack_top -= size as i32;
        self.function.stack_top &= !(align as i32 - 1);
        let rbp = self.reg(Register::Rbp, 8);
        self.mem(rbp, self.function.stack_top, size)
    }

    fn variable(
        &mut self,
        ty: &TypeRef,
        name: &str,
        alignment: usize,
    ) -> MirId {
        if let Some(var) = self.function.variables.get(name) {
            return *var;
        }

        let size = size_of(ty);
        let is_in_reg =
            fits_in_register(ty) && !self.function.aliased.contains(name);
        let var = if is_in_reg {
            self.pseudo(size, is_fp_type(ty))
        } else {
            let stack_align = self.abi.stack_alignment();
            let align = if size >= stack_align { stack_align } else { 1 };
            self.stack_slot(size, align.max(alignment))
        };

        self.function.variables.insert(name.to_string(), var);
        var
    }

    fn fp_const(&mut self, value: Object, size: usize) -> MirId {
        let idx = self
            .fp_consts
            .iter()
            .position(|(c, _)| is_same_const(c, &value))
            .unwrap_or_else(|| {
                self.fp_consts.push((value, size));
                self.fp_consts.len() - 1
            });

        self.alloc(Mir::Operand(Operand::Sym(format!(".LC{idx}"), 0), size))
    }

    fn emit_fp_consts(&mut self) {
        for (idx, (init, size)) in
            std::mem::take(&mut self.fp_consts).into_iter().enumerate()
        {
            let init = self.alloc(Mir::Object(init));
            let data = self.alloc(Mir::Object(Object::Data {
                name: format!(".LC{idx}"),
                global: false,
                section: Section::ReadOnly,
                inits: vec![init],
                alignment: size,
                total_size: size,
            }));
            self.emit(data);
        }
    }

    // The linker turns the offset into a constant if it can.
    fn thread_local(&mut self, name: String, size: usize) -> MirId {
        let [base, index] =
            [Operand::ThreadPointer, Operand::ThreadOffset(name)].map(|op| {
                let value = self.alloc(Mir::Operand(op, 8));
                self.address_in_reg(value)
            });

        let variable = Operand::Idx {
            base,
            index,
            scale: 1,
            off: 0,
        };
        self.alloc(Mir::Operand(variable, size))
    }

    fn operand(&mut self, id: TacId) -> MirId {
        match self.tac_arena[id].clone() {
            Tac::Operand(tac::Operand::Integer { ty, value }) => {
                self.imm(value, size_of(&ty))
            }
            Tac::Operand(tac::Operand::Float(value)) => {
                self.fp_const(Object::InitFloat(value), 4)
            }
            Tac::Operand(tac::Operand::Double(value)) => {
                self.fp_const(Object::InitDouble(value), 8)
            }
            Tac::Operand(tac::Operand::LongDouble(value)) => {
                self.fp_const(Object::InitLongDouble(value), 16)
            }
            Tac::Operand(tac::Operand::Pseudo {
                ty,
                name,
                alignment,
            }) => self.variable(&ty, &name, alignment),
            Tac::Operand(tac::Operand::ThreadLocal(ty, name)) => {
                self.thread_local(name, size_of(&ty))
            }
            Tac::Operand(tac::Operand::Sym(ty, name)) => {
                self.alloc(Mir::Operand(Operand::Sym(name, 0), size_of(&ty)))
            }
            Tac::Meta(tac::Meta::Label(idx)) => self.label(idx),
            _ => unreachable!(),
        }
    }

    fn operand_type(&self, id: TacId) -> TypeRef {
        self.tac_arena.operand_type(id)
    }

    fn is_fp(&self, id: TacId) -> bool {
        is_fp_type(&self.operand_type(id))
    }

    fn is_long_double(&self, id: TacId) -> bool {
        is_long_double_type(&self.operand_type(id))
    }

    fn fpu_slot(&mut self, off: usize, size: usize) -> MirId {
        let slot = self
            .function
            .fpu_slot
            .unwrap_or_else(|| self.stack_slot(16, 8));
        self.function.fpu_slot = Some(slot);
        self.part_of(slot, off, size)
    }

    fn fpu(&mut self, op: FpuOp) {
        self.emit_op(Op::Fpu(op));
    }

    fn fpu_binary(&mut self, lhs: TacId, rhs: TacId, dst: TacId, op: FpuOp) {
        let v0 = self.operand(lhs);
        let v1 = self.operand(rhs);
        let v2 = self.operand(dst);
        self.emit_op(Op::Fld(v0, 16));
        self.emit_op(Op::Fld(v1, 16));
        self.fpu(op);
        self.emit_op(Op::Fstp(v2, 16));
    }

    fn fpu_negate(&mut self, src: TacId, dst: TacId) {
        let v0 = self.operand(src);
        let v1 = self.operand(dst);
        self.emit_op(Op::Fld(v0, 16));
        self.fpu(FpuOp::Neg);
        self.emit_op(Op::Fstp(v1, 16));
    }

    fn fp_to_fp(&mut self, src: TacId, dst: TacId) {
        let v0 = self.operand(src);
        let v1 = self.operand(dst);
        if !self.is_long_double(src) && !self.is_long_double(dst) {
            self.emit_op(Op::CvtFpToFp(v0, v1));
            return;
        }

        let src_size = self.operand_size(v0);
        let v0 = self.in_memory(v0, true);
        self.emit_op(Op::Fld(v0, src_size));

        let dst_size = self.operand_size(v1);
        if is_memory(&self.arena[v1.0]) {
            self.emit_op(Op::Fstp(v1, dst_size));
        } else {
            let slot = self.fpu_slot(0, dst_size);
            self.emit_op(Op::Fstp(slot, dst_size));
            self.mov_scalar(true, slot, v1);
        }
    }

    fn in_memory(&mut self, value: MirId, is_fp: bool) -> MirId {
        if is_memory(&self.arena[value.0]) {
            return value;
        }

        let slot = self.fpu_slot(0, self.operand_size(value));
        self.mov_scalar(is_fp, value, slot);
        slot
    }

    // Values are rounded to the nearest integer when storing them, unless the
    // control word says otherwise.
    fn long_double_to_int(&mut self, src: MirId, dst: MirId, size: usize) {
        let slot = self.fpu_slot(0, size);
        let old_control = self.fpu_slot(8, 2);
        let new_control = self.fpu_slot(10, 2);
        let control = self.pseudo(2, false);

        self.emit_op(Op::Fnstcw(old_control));
        self.mov(old_control, control);
        let truncate = self.imm(0xc00, 2);
        self.emit_op(Op::Or(truncate, control, 2));
        self.mov(control, new_control);

        self.emit_op(Op::Fld(src, 16));
        self.emit_op(Op::Fldcw(new_control));
        self.emit_op(Op::Fistp(slot, size));
        self.emit_op(Op::Fldcw(old_control));
        self.mov(slot, dst);
    }

    fn int_to_long_double(&mut self, src: MirId, dst: MirId, signed: bool) {
        let size = self.operand_size(src);
        let slot = self.in_memory(src, false);
        self.emit_op(Op::Fild(slot, size));

        // It was read as a signed integer.
        if !signed && size == 8 {
            let end = self.new_label();
            let zero = self.imm(0, size);
            self.cmp(zero, src);
            self.jcc(CondCode::GreaterOrEq, end);
            let bias = Object::InitFloat(2f32.powi(64));
            let bias = self.fp_const(bias, 4);
            self.emit_op(Op::Fld(bias, 4));
            self.fpu(FpuOp::Add);
            self.emit(end);
        }

        self.emit_op(Op::Fstp(dst, 16));
    }

    // Sets the flags by comparing the left operand with the right one.
    fn cmp_fp(&mut self, ty: &TypeRef, lhs: MirId, rhs: MirId) {
        if is_long_double_type(ty) {
            self.emit_op(Op::Fld(rhs, 16));
            self.emit_op(Op::Fld(lhs, 16));
            self.fpu(FpuOp::Cmp);
        } else {
            self.emit_op(Op::CmpFp(rhs, lhs, size_of(ty)));
        }
    }

    fn unary(&mut self, src: TacId, dst: TacId, op: fn(MirId, usize) -> Op) {
        let v0 = self.operand(src);
        let v1 = self.operand(dst);
        self.mov(v0, v1);
        self.emit_op(op(v1, self.operand_size(v1)));
    }

    fn binary(
        &mut self,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
        op: fn(MirId, MirId, usize) -> Op,
    ) {
        let v0 = self.operand(lhs);
        let v1 = self.operand(rhs);
        let v2 = self.operand(dst);
        debug_assert!(v1 != v2 || v0 == v2);
        let size = self.operand_size(v2);

        self.mov(v0, v2);
        let v1 = self.low_bytes(v1, size);
        self.emit_op(op(v1, v2, size));
    }

    fn fp_binary(
        &mut self,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
        op: fn(MirId, MirId, usize) -> Op,
    ) {
        let v0 = self.operand(lhs);
        let v1 = self.operand(rhs);
        let v2 = self.operand(dst);
        debug_assert!(v1 != v2 || v0 == v2);

        let size = self.operand_size(v2);
        self.emit_op(Op::MovFp(v0, v2, size));
        self.emit_op(op(v1, v2, size));
    }

    fn arithmetic(
        &mut self,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
        op: fn(MirId, MirId, usize) -> Op,
        fp_op: fn(MirId, MirId, usize) -> Op,
        fpu_op: FpuOp,
    ) {
        if self.is_long_double(dst) {
            self.fpu_binary(lhs, rhs, dst, fpu_op);
        } else if self.is_fp(dst) {
            self.fp_binary(lhs, rhs, dst, fp_op);
        } else {
            self.binary(lhs, rhs, dst, op);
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
        let v2 = self.operand(dst);

        let rax = self.reg(Register::Rax, size);
        self.mov(v0, rax);

        if is_signed(ty) {
            self.emit_op(Op::Cqo(size));
            self.emit_op(Op::Idiv(v1, size));
        } else {
            let edx = self.reg(Register::Rdx, 4);
            self.emit_op(Op::Xor(edx, edx, 4));
            self.emit_op(Op::Div(v1, size));
        }

        let v3 = self.reg(result, size);
        self.mov(v3, v2);
    }

    fn shift(
        &mut self,
        lhs: TacId,
        rhs: TacId,
        dst: TacId,
        op: fn(MirId, MirId, usize) -> Op,
    ) {
        let v0 = self.operand(lhs);
        let v1 = self.operand(rhs);
        let v2 = self.operand(dst);
        debug_assert!(v1 != v2 || v0 == v2);
        let size = self.operand_size(v2);

        self.mov(v0, v2);

        let count =
            if let Mir::Operand(Operand::Imm(count), _) = &self.arena[v1.0] {
                let count = count & (size.max(4) as u64 * 8 - 1);
                self.imm(count, 1)
            } else {
                let cl = self.reg(Register::Rcx, 1);
                self.mov(v1, cl);
                cl
            };

        self.emit_op(op(count, v2, size));
    }

    fn add_ptr(&mut self, lhs: TacId, rhs: TacId, scale: usize, dst: TacId) {
        let object = self.pointee(lhs, 8);
        let index = self.operand(rhs);

        if let Mir::Operand(Operand::Imm(index), _) = &self.arena[index.0]
            && let Some(off) = (*index as i64).checked_mul(scale as i64)
            && let Some(elem) = self.displaced(object, off, 8)
        {
            self.set_pointee(dst, elem);
            return;
        }

        // Only something with neither an index nor a name can be given one.
        let (base, off) = match &self.arena[object.0] {
            Mir::Operand(Operand::Mem(base, off), _) => (*base, *off),
            _ => {
                let base = self.pseudo(8, false);
                self.emit_op(Op::Lea(object, base, 8));
                (base, 0)
            }
        };
        let (index, scale) = if matches!(scale, 1 | 2 | 4 | 8) {
            (self.address_in_reg(index), scale)
        } else {
            let scaled = self.pseudo(8, false);
            self.mov(index, scaled);
            let size = self.imm(scale as u64, 8);
            self.emit_op(Op::Imul(size, scaled, 8));
            (scaled, 1)
        };

        let elem = self.alloc(Mir::Operand(
            Operand::Idx {
                base,
                index,
                scale,
                off,
            },
            8,
        ));
        self.set_pointee(dst, elem);
    }

    fn setcc(&mut self, cond: CondCode, dst: MirId) {
        let dst = self.low_bytes(dst, 1);
        self.emit_op(Op::Setcc { cond, dst });
    }

    // Stores whether a condition holds, without changing the flags.
    fn store_code(&mut self, code: CondCode, dst: MirId) {
        let zero = self.imm(0, self.operand_size(dst));
        self.mov(zero, dst);
        self.setcc(code, dst);
    }

    fn store_cond(&mut self, cond: Cond, dst: MirId) {
        match cond {
            Cond::Code(code) => self.store_code(code, dst),
            Cond::FpEqual => self.store_fp_cond(
                CondCode::Eq,
                CondCode::NoParity,
                Op::And,
                dst,
            ),
            Cond::FpNotEqual => self.store_fp_cond(
                CondCode::NotEq,
                CondCode::Parity,
                Op::Or,
                dst,
            ),
        }
    }

    // The parity flag says whether either of what was compared is a NaN.
    fn store_fp_cond(
        &mut self,
        code: CondCode,
        parity_code: CondCode,
        combine: fn(MirId, MirId, usize) -> Op,
        dst: MirId,
    ) {
        let parity = self.pseudo(1, false);
        let low = self.low_bytes(dst, 1);
        self.store_code(code, dst);
        self.setcc(parity_code, parity);
        self.emit_op(combine(parity, low, 1));
    }

    fn jcc(&mut self, cond: CondCode, label: MirId) {
        self.emit_op(Op::Jcc { cond, label });
    }

    fn jump_on_cond(&mut self, cond: Cond, label: MirId) {
        match cond {
            Cond::Code(code) => self.jcc(code, label),
            Cond::FpEqual => {
                let is_nan = self.new_label();
                self.jcc(CondCode::Parity, is_nan);
                self.jcc(CondCode::Eq, label);
                self.emit(is_nan);
            }
            Cond::FpNotEqual => {
                self.jcc(CondCode::NotEq, label);
                self.jcc(CondCode::Parity, label);
            }
        }
    }

    fn cmp(&mut self, src: MirId, dst: MirId) {
        let size = self.operand_size(dst);
        let src = self.low_bytes(src, size);
        self.emit_op(Op::Cmp(src, dst, size));
    }

    fn cmp_imm(&mut self, value: u64, operand: MirId) {
        let value = self.imm(value, self.operand_size(operand));
        self.cmp(value, operand);
    }

    // Compares something with zero, returning when it's equal.
    fn is_zero(&mut self, src: TacId) -> Cond {
        let ty = self.operand_type(src);
        let operand = self.operand(src);

        if is_long_double_type(&ty) {
            self.emit_op(Op::Fld(operand, 16));
            self.fpu(FpuOp::Zero);
            self.fpu(FpuOp::Cmp);
        } else if is_fp_type(&ty) {
            let size = size_of(&ty);
            let zero = self.pseudo(size, true);
            self.emit_op(Op::XorFp(zero, zero, size));
            self.emit_op(Op::CmpFp(operand, zero, size));
        } else {
            self.cmp_imm(0, operand);
            return Cond::Code(CondCode::Eq);
        }

        Cond::FpEqual
    }

    fn is_equal(&mut self, lhs: TacId, rhs: TacId) -> Cond {
        let v0 = self.operand(lhs);
        let v1 = self.operand(rhs);

        if self.is_fp(lhs) {
            self.cmp_fp(&self.operand_type(lhs), v0, v1);
            Cond::FpEqual
        } else {
            self.cmp(v1, v0);
            Cond::Code(CondCode::Eq)
        }
    }

    fn compare(
        &mut self,
        ty: &TypeRef,
        code: CondCode,
        lhs: TacId,
        rhs: TacId,
    ) -> Cond {
        let v0 = self.operand(lhs);
        let v1 = self.operand(rhs);

        // With a NaN the flags are the same as for less than, so these are
        // only ever tested for being greater.
        Cond::Code(if self.is_fp(lhs) {
            let (v0, v1, code) = match code {
                CondCode::Less => (v1, v0, CondCode::Above),
                CondCode::LessOrEq => (v1, v0, CondCode::AboveOrEq),
                CondCode::Greater => (v0, v1, CondCode::Above),
                CondCode::GreaterOrEq => (v0, v1, CondCode::AboveOrEq),
                _ => unreachable!(),
            };
            self.cmp_fp(&self.operand_type(lhs), v0, v1);
            code
        } else {
            self.cmp(v1, v0);
            match code {
                _ if is_signed(ty) => code,
                CondCode::Less => CondCode::Below,
                CondCode::LessOrEq => CondCode::BelowOrEq,
                CondCode::Greater => CondCode::Above,
                CondCode::GreaterOrEq => CondCode::AboveOrEq,
                _ => unreachable!(),
            }
        })
    }

    // Does a comparison, returning when it's true.
    fn comparison(&mut self, op: &tac::Op) -> Cond {
        match op {
            tac::Op::Not { src, .. } => self.is_zero(*src),
            tac::Op::Equal { lhs, rhs, .. } => self.is_equal(*lhs, *rhs),
            tac::Op::NotEq { lhs, rhs, .. } => {
                self.is_equal(*lhs, *rhs).negated()
            }
            tac::Op::Less { ty, lhs, rhs, .. } => {
                self.compare(ty, CondCode::Less, *lhs, *rhs)
            }
            tac::Op::LessOrEq { ty, lhs, rhs, .. } => {
                self.compare(ty, CondCode::LessOrEq, *lhs, *rhs)
            }
            tac::Op::Greater { ty, lhs, rhs, .. } => {
                self.compare(ty, CondCode::Greater, *lhs, *rhs)
            }
            tac::Op::GreaterOrEq { ty, lhs, rhs, .. } => {
                self.compare(ty, CondCode::GreaterOrEq, *lhs, *rhs)
            }
            _ => unreachable!(),
        }
    }

    fn switch(
        &mut self,
        ty: &TypeRef,
        expr: TacId,
        cases: &[(u64, TacId)],
        default: TacId,
    ) {
        let value = self.operand(expr);
        let default = self.operand(default);
        let mut cases: Vec<Case> = cases
            .iter()
            .map(|(value, label)| (*value, self.operand(*label)))
            .collect();

        if is_signed(ty) {
            cases.sort_by_key(|(value, _)| *value as i64);
        } else {
            cases.sort_by_key(|(value, _)| *value);
        }

        let groups = group_cases(&cases);
        self.switch_groups(value, is_signed(ty), &groups, default);
    }

    fn switch_groups(
        &mut self,
        value: MirId,
        signed: bool,
        groups: &[&[Case]],
        default: MirId,
    ) {
        if groups.len() > MAX_CASES_IN_TURN {
            let (low, high) = groups.split_at(groups.len() / 2);
            let label = self.new_label();
            self.cmp_imm(high[0][0].0, value);
            self.jcc(
                if signed {
                    CondCode::GreaterOrEq
                } else {
                    CondCode::AboveOrEq
                },
                label,
            );
            self.switch_groups(value, signed, low, default);
            self.emit(label);
            self.switch_groups(value, signed, high, default);
            return;
        }

        for group in groups {
            if let [(case, label)] = group {
                self.cmp_imm(*case, value);
                self.jcc(CondCode::Eq, *label);
            } else {
                let next = self.new_label();
                self.jump_table(value, group, default, next);
                self.emit(next);
            }
        }
        self.emit_op(Op::Jmp(default));
    }

    // Jumps to the next label if the value is outside of the table.
    fn jump_table(
        &mut self,
        value: MirId,
        cases: &[Case],
        default: MirId,
        next: MirId,
    ) {
        let first = cases[0].0;
        let last = cases[cases.len() - 1].0.wrapping_sub(first);

        // Those below the first will be too big once it's been subtracted.
        let size = self.operand_size(value);
        let offset = self.pseudo(size, false);
        self.mov(value, offset);
        if first != 0 {
            let first = self.imm(first, size);
            self.emit_op(Op::Sub(first, offset, size));
        }
        self.cmp_imm(last, offset);
        self.jcc(CondCode::Above, next);

        let mut labels = vec![default; last as usize + 1];
        for (case, label) in cases {
            labels[case.wrapping_sub(first) as usize] = *label;
        }
        let inits: Vec<MirId> = labels
            .iter()
            .map(|label| self.alloc(Mir::Object(Object::InitLabel(*label))))
            .collect();

        let name = format!(".LJ{}", self.jump_tables.len());
        let table = self.alloc(Mir::Object(Object::Data {
            name: name.clone(),
            global: false,
            section: Section::ReadOnly,
            total_size: inits.len() * 8,
            inits,
            alignment: 8,
        }));
        self.jump_tables.push(table);

        let table = self.alloc(Mir::Operand(Operand::Sym(name, 0), 8));
        let base = self.pseudo(8, false);
        self.emit_op(Op::Lea(table, base, 8));
        let index = self.pseudo(8, false);
        self.mov(offset, index);
        let target = Operand::Idx {
            base,
            index,
            scale: 8,
            off: 0,
        };
        let target = self.alloc(Mir::Operand(target, 8));

        labels.sort_by_key(|label| label.0);
        labels.dedup();
        self.emit_op(Op::JmpIndirect(target, labels));
    }

    // A comparison only needs its result to be stored if it's used by anything
    // other than a jump which comes straight after.
    fn compare_and_jump(&mut self, id: TacId, next: Option<TacId>) -> bool {
        let (Tac::Op(op), Some(Tac::Op(jump))) =
            (&self.tac_arena[id], next.map(|next| &self.tac_arena[next]))
        else {
            return false;
        };
        let (expr, label, when) = match jump {
            tac::Op::JumpOnZero { expr, label } => (*expr, *label, false),
            tac::Op::JumpOnNotZero { expr, label } => (*expr, *label, true),
            _ => return false,
        };
        let is_only_use = is_comparison(op)
            && op.target().is_some_and(|dst| {
                pseudo_name(&self.tac_arena, dst).is_some_and(|name| {
                    pseudo_name(&self.tac_arena, expr) == Some(name)
                        && self.function.nr_uses.get(name) == Some(&1)
                })
            });
        if !is_only_use {
            return false;
        }

        let op = op.clone();
        let cond = self.comparison(&op);
        let label = self.operand(label);
        self.jump_on_cond(if when { cond } else { cond.negated() }, label);
        true
    }

    // Refers to what's some distance from an object in memory, unless that's
    // too far for an instruction.
    fn displaced(
        &mut self,
        object: MirId,
        distance: i64,
        size: usize,
    ) -> Option<MirId> {
        let Mir::Operand(mut operand, _) = self.arena[object.0].clone() else {
            unreachable!()
        };
        let (Operand::Mem(_, off)
        | Operand::Sym(_, off)
        | Operand::Idx { off, .. }) = &mut operand
        else {
            unreachable!()
        };

        *off = i32::try_from(distance.checked_add(*off as i64)?).ok()?;
        Some(self.alloc(Mir::Operand(operand, size)))
    }

    // Refers to part of an object in memory.
    fn part_of(&mut self, object: MirId, off: usize, size: usize) -> MirId {
        self.displaced(object, off as i64, size).unwrap()
    }

    // Copies exactly this many bytes, as what follows may not be accessible.
    fn copy_bytes(&mut self, src: MirId, dst: MirId, size: usize) {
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

    fn copy(&mut self, ty: &TypeRef, src: MirId, dst: MirId) {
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

        if !signed && self.operand_size(v0) < 8 {
            let wide = self.pseudo(8, false);
            self.zero_extend(v0, wide);
            v0 = wide;
        }

        if self.is_long_double(dst) {
            self.int_to_long_double(v0, v1, signed);
        } else {
            self.emit_op(Op::CvtIntToFp(v0, v1, self.operand_size(v0)));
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
        value: MirId,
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

        let v1 = self.reg(reg, self.operand_size(v0));
        self.mov_scalar(reg.is_xmm(), v0, v1);
    }

    fn store_eightbyte(
        &mut self,
        ty: &TypeRef,
        reg: Register,
        value: MirId,
        idx: usize,
    ) {
        let size = (size_of(ty) - idx * 8).min(8);

        if is_scalar_type(ty) {
            let v0 = self.reg(reg, size);
            self.mov_scalar(reg.is_xmm(), v0, value);
            return;
        }

        let part = self.part_of(value, idx * 8, size);

        if matches!(size, 1 | 2 | 4 | 8) {
            let v0 = self.reg(reg, size);
            self.mov_scalar(reg.is_xmm(), v0, part);
        } else {
            let slot = self.eightbyte_slot();
            let v0 = self.reg(reg, 8);
            self.mov_scalar(reg.is_xmm(), v0, slot);
            self.copy_bytes(slot, part, size);
        }
    }

    fn eightbyte_slot(&mut self) -> MirId {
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
            let v0 = if is_memory(&self.arena[v0.0]) && size_of(&ty) < 8 {
                let whole = self.pseudo(size_of(&ty), false);
                self.mov(v0, whole);
                whole
            } else {
                v0
            };
            let v0 = self.low_bytes(v0, 8);
            self.emit_op(Op::Push(v0, 8));
            return;
        }

        self.emit_op(Op::PushBytes(stack_arg_size(&ty)));
        let rsp = self.reg(Register::Rsp, 8);
        let v1 = self.mem(rsp, 0, size_of(&ty));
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
        let returns_in_memory =
            dst.is_some() && is_struct_type(ty) && classify(ty).is_empty();

        let locs = self.assign_args(args, returns_in_memory as usize);

        let (stack, stack_size) = self.stack_layout(&locs.stack);
        let stack_end =
            stack_size.next_multiple_of(self.function.frame_alignment);

        // Either the name of a function, or a register which points to one.
        let is_direct = matches!(&self.tac_arena[func],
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
            let rdi = self.reg(Register::Rdi, 8);
            self.emit_op(Op::Lea(v0, rdi, 8));
            used.push(Register::Rdi);
        }

        let mut top = stack_end;
        for (arg, ty, off) in stack.into_iter().rev() {
            let padding = top - off - stack_arg_size(&ty);
            if padding != 0 {
                self.emit_op(Op::PushBytes(padding));
            }
            self.push_arg(arg);
            top = off;
        }

        // These are also told how many vector registers are used.
        if is_variadic {
            let nr_fp = used.iter().filter(|reg| reg.is_xmm()).count();
            let nr_fp = self.imm(nr_fp as u64, 4);
            let eax = self.reg(Register::Rax, 4);
            self.mov(nr_fp, eax);
            used.push(Register::Rax);
        }

        self.emit_op(Op::Call(callee, used));

        if stack_end > 0 {
            self.emit_op(Op::PopBytes(stack_end));
        }

        if returns_long_double(ty) {
            // This has to be removed even if it isn't wanted.
            let v0 = match dst {
                Some(dst) => self.operand(dst),
                None => self.fpu_slot(0, 16),
            };
            self.emit_op(Op::Fstp(v0, 16));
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
            self.emit_op(Op::Ret(Vec::new()));
            return;
        };

        let v0 = self.operand(value);
        if returns_long_double(ty) {
            self.emit_op(Op::Fld(v0, 16));
            self.emit_op(Op::Ret(Vec::new()));
            return;
        }

        let locs = Self::return_regs(&classify(ty));
        let mut regs: Vec<Register> = locs.iter().map(|loc| loc.1).collect();

        if regs.is_empty() {
            let ptr = self.function.return_ptr.unwrap();
            let v1 = self.mem(ptr, 0, size_of(ty));
            self.copy_bytes(v0, v1, size_of(ty));
            let rax = self.reg(Register::Rax, 8);
            self.mov(ptr, rax);
            regs.push(Register::Rax);
        } else {
            for (idx, reg) in locs {
                self.load_eightbyte(ty, v0, idx, reg);
            }
        }

        self.emit_op(Op::Ret(regs));
    }

    fn op(&mut self, op: &tac::Op) {
        match op {
            tac::Op::Inv { src, dst } => self.unary(*src, *dst, Op::Not),
            tac::Op::Neg { src, dst, .. } if self.is_long_double(*dst) => {
                self.fpu_negate(*src, *dst)
            }
            tac::Op::Neg { src, dst, .. } => self.unary(*src, *dst, Op::Neg),
            tac::Op::Add { lhs, rhs, dst, .. } => self.arithmetic(
                *lhs,
                *rhs,
                *dst,
                Op::Add,
                Op::AddFp,
                FpuOp::Add,
            ),
            tac::Op::Sub { lhs, rhs, dst, .. } => self.arithmetic(
                *lhs,
                *rhs,
                *dst,
                Op::Sub,
                Op::SubFp,
                FpuOp::Sub,
            ),
            // The low half of a product doesn't depend on the signs.
            tac::Op::Mul { lhs, rhs, dst, .. } => self.arithmetic(
                *lhs,
                *rhs,
                *dst,
                Op::Imul,
                Op::MulFp,
                FpuOp::Mul,
            ),
            tac::Op::Xor { lhs, rhs, dst, .. } if self.is_fp(*dst) => {
                self.fp_binary(*lhs, *rhs, *dst, Op::XorFp)
            }
            tac::Op::Xor { lhs, rhs, dst, .. } => {
                self.binary(*lhs, *rhs, *dst, Op::Xor)
            }
            tac::Op::And { lhs, rhs, dst, .. } => {
                self.binary(*lhs, *rhs, *dst, Op::And)
            }
            tac::Op::Or { lhs, rhs, dst, .. } => {
                self.binary(*lhs, *rhs, *dst, Op::Or)
            }
            tac::Op::Div { lhs, rhs, dst, .. } if self.is_long_double(*dst) => {
                self.fpu_binary(*lhs, *rhs, *dst, FpuOp::Div)
            }
            tac::Op::Div { lhs, rhs, dst, .. } if self.is_fp(*dst) => {
                self.fp_binary(*lhs, *rhs, *dst, Op::DivFp)
            }
            tac::Op::Div { ty, lhs, rhs, dst } => {
                self.divide(ty, *lhs, *rhs, *dst, Register::Rax)
            }
            tac::Op::Mod { ty, lhs, rhs, dst } => {
                self.divide(ty, *lhs, *rhs, *dst, Register::Rdx)
            }
            tac::Op::LeftShift { lhs, rhs, dst } => {
                self.shift(*lhs, *rhs, *dst, Op::Shl)
            }
            tac::Op::RightShift { ty, lhs, rhs, dst } => {
                let shift = if is_signed(ty) { Op::Sar } else { Op::Shr };
                self.shift(*lhs, *rhs, *dst, shift)
            }
            tac::Op::AddPtr {
                lhs,
                rhs,
                scale,
                dst,
            } => self.add_ptr(*lhs, *rhs, *scale, *dst),
            tac::Op::Not { dst, .. }
            | tac::Op::Equal { dst, .. }
            | tac::Op::NotEq { dst, .. }
            | tac::Op::Less { dst, .. }
            | tac::Op::LessOrEq { dst, .. }
            | tac::Op::Greater { dst, .. }
            | tac::Op::GreaterOrEq { dst, .. } => {
                let cond = self.comparison(op);
                let v0 = self.operand(*dst);
                self.store_cond(cond, v0);
            }
            // The type of the operation isn't always that of the operands.
            tac::Op::Copy { src, dst, .. } => {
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
            tac::Op::VaStart { list } => self.va_start(*list),
            tac::Op::VaArg { ty, list, dst } => self.va_arg(ty, *list, *dst),
            tac::Op::Store { ty, src, dst } => {
                let v0 = self.operand(*src);
                let v1 = self.pointee(*dst, size_of(ty));
                self.copy(ty, v0, v1);
            }
            tac::Op::GetAddr { src, dst, .. } => {
                let v0 = self.operand(*src);
                self.set_pointee(*dst, v0);
            }
            tac::Op::Truncate { src, dst, .. }
            | tac::Op::ZeroExt { src, dst, .. } => {
                let v0 = self.operand(*src);
                let v1 = self.operand(*dst);
                self.mov(v0, v1);
            }
            tac::Op::SignExt { src, dst, .. } => {
                let v0 = self.operand(*src);
                let v1 = self.operand(*dst);
                self.sign_extend(v0, v1);
            }
            tac::Op::FpToInt { ty, src, dst }
            | tac::Op::FpToUlong { ty, src, dst } => {
                let v0 = self.operand(*src);
                let v1 = self.operand(*dst);
                if self.is_long_double(*src) {
                    self.long_double_to_int(v0, v1, size_of(ty));
                } else {
                    self.emit_op(Op::CvtFpToInt(v0, v1, size_of(ty)));
                }
            }
            tac::Op::FpToFp { src, dst } => self.fp_to_fp(*src, *dst),
            tac::Op::IntToFp { src, dst } => self.int_to_fp(*src, *dst),
            tac::Op::Jump(label) => {
                let label = self.operand(*label);
                self.emit_op(Op::Jmp(label));
            }
            tac::Op::JumpOnZero { expr, label } => {
                let cond = self.is_zero(*expr);
                let label = self.operand(*label);
                self.jump_on_cond(cond, label);
            }
            tac::Op::JumpOnNotZero { expr, label } => {
                let cond = self.is_zero(*expr).negated();
                let label = self.operand(*label);
                self.jump_on_cond(cond, label);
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
                is_variadic,
                dst,
            } => self.call(ty, *func, args, *is_variadic, *dst),
            tac::Op::Return(ty, value) => self.return_stmt(ty, *value),
            // These were removed before starting.
            tac::Op::Phi { .. } => unreachable!(),
        }
    }

    fn uses_va_start(&self, body: &[TacId]) -> bool {
        body.iter().any(|id| {
            matches!(self.tac_arena[*id], Tac::Op(tac::Op::VaStart { .. }))
        })
    }

    // Saves the argument registers which aren't used by named parameters.
    fn save_arg_regs(&mut self, nr_gp: usize, nr_fp: usize) -> VarArgs {
        let reg_save_area = self.stack_slot(REG_SAVE_SIZE, 16);
        let gp_offset = nr_gp * 8;
        let fp_offset = GP_SAVE_SIZE + nr_fp * 16;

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
            gp_offset,
            fp_offset,
            stack_offset: 0,
        }
    }

    fn va_list_member(&mut self, list: MirId, name: &str) -> MirId {
        let ty = as_base_type(&self.abi.va_list_type());
        let TypeKind::Struct(def) = &ty.kind else {
            unreachable!()
        };
        let member = def.member(name).unwrap();
        self.mem(list, member.offset as i32, size_of(&member.ty))
    }

    // Finds the arguments which this function was passed on the stack, giving
    // a register and what they start at from it.
    fn incoming_args(&mut self) -> (MirId, usize) {
        let rbp = self.reg(Register::Rbp, 8);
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
        (base, start): (MirId, usize),
        off: usize,
        size: usize,
    ) -> MirId {
        self.mem(base, (start + off) as i32, size)
    }

    // Whether the frame is aligned to more than the caller makes sure of.
    fn is_frame_aligned(&self) -> bool {
        self.function.frame_alignment > self.abi.stack_alignment()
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
            let v0 = self.imm(value as u64, 4);
            let v1 = self.va_list_member(list, member);
            self.mov(v0, v1);
        }

        let base = self.incoming_args();
        let stack = self.incoming_arg(base, stack_offset, 8);

        for (member, value) in
            [("overflow_arg_area", stack), ("reg_save_area", area)]
        {
            let address = self.pseudo(8, false);
            self.emit_op(Op::Lea(value, address, 8));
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
        let on_stack = self.new_label();
        let end = self.new_label();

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
                    let last = self.imm((limit - nr * step) as u64, 8);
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
                self.emit_op(Op::Add(offsets[kind], address, 8));
                self.copy_arg_part(ty, address, dst, idx);
                let step = self.imm(step as u64, 8);
                self.emit_op(Op::Add(step, offsets[kind], 8));
            }

            for ((class, member, ..), offset) in kinds.into_iter().zip(offsets)
            {
                if classes.contains(&class) {
                    let offset = self.low_bytes(offset, 4);
                    let v1 = self.va_list_member(list, member);
                    self.mov(offset, v1);
                }
            }

            self.emit_op(Op::Jmp(end));
            self.emit(on_stack);
        }

        let stack = self.va_list_member(list, "overflow_arg_area");
        let address = self.pseudo(8, false);
        self.mov(stack, address);

        let align = alignment_of(ty);
        if align > 8 {
            let bias = self.imm(align as u64 - 1, 8);
            self.emit_op(Op::Add(bias, address, 8));
            let mask = self.imm(-(align as i64) as u64, 8);
            self.emit_op(Op::And(mask, address, 8));
        }

        let v0 = self.mem(address, 0, size_of(ty));
        self.copy(ty, v0, dst);
        let size = self.imm(stack_arg_size(ty) as u64, 8);
        self.emit_op(Op::Add(size, address, 8));
        self.mov(address, stack);
        self.emit(end);
    }

    // Copies an eightbyte of an argument.
    fn copy_arg_part(
        &mut self,
        ty: &TypeRef,
        address: MirId,
        dst: MirId,
        idx: usize,
    ) {
        let size = (size_of(ty) - idx * 8).min(8);
        let v0 = self.mem(address, 0, size);

        if is_scalar_type(ty) {
            self.copy(ty, v0, dst);
        } else {
            let v1 = self.part_of(dst, idx * 8, size);
            self.copy_bytes(v0, v1, size);
        }
    }

    fn count_uses(&self, body: &[TacId]) -> HashMap<String, usize> {
        let mut nr_uses = HashMap::new();
        for id in body {
            let Tac::Op(op) = &self.tac_arena[*id] else {
                continue;
            };
            for src in op.sources() {
                if let Some(name) = pseudo_name(&self.tac_arena, src) {
                    *nr_uses.entry(name.to_string()).or_insert(0) += 1;
                }
            }
        }
        nr_uses
    }

    fn aliased_variables(
        &self,
        params: &[TacId],
        body: &[TacId],
    ) -> HashSet<String> {
        let tac = &self.tac_arena;
        let mut aliased: HashSet<String> = body
            .iter()
            .filter_map(|id| match &tac[*id] {
                Tac::Op(tac::Op::GetAddr { src, .. }) => Some(*src),
                _ => None,
            })
            .filter_map(|src| pseudo_name(tac, src))
            .map(str::to_string)
            .collect();

        if tac.keep_variables {
            let set = body.iter().filter_map(|id| match &tac[*id] {
                Tac::Op(op) => Some(op),
                _ => None,
            });
            aliased.extend(
                set.flat_map(|op| op.sources().into_iter().chain(op.target()))
                    .chain(params.iter().copied())
                    .filter_map(|id| pseudo_name(tac, id))
                    .filter(|name| tac.is_kept(name))
                    .map(str::to_string),
            );
        }

        aliased
    }

    // Gives a place to every variable a debugger could ask about, even if it's
    // never used.
    fn place_variables(&mut self, name: &str) {
        let Some(mut debug) = self.debug.take() else {
            return;
        };

        let function = debug.functions.iter_mut().find(|f| f.name == name);
        for variable in function.into_iter().flat_map(|f| &mut f.variables) {
            let Storage::Stack(offset) = &mut variable.storage else {
                continue;
            };
            self.function.aliased.insert(variable.symbol.clone());
            let place = self.variable(
                &variable.ty,
                &variable.symbol,
                variable.alignment,
            );
            let Mir::Operand(Operand::Mem(_, off), _) = &self.arena[place.0]
            else {
                unreachable!()
            };
            *offset = Some(*off);
        }

        self.debug = Some(debug);
    }

    fn function(
        &mut self,
        name: &str,
        global: bool,
        return_ty: &TypeRef,
        alignment: usize,
        params: &[TacId],
        body: &[TacId],
    ) {
        let aliased = self.aliased_variables(params, body);
        let nr_uses = self.count_uses(body);
        let foldable = find_foldable(&self.tac_arena, body, &nr_uses, &aliased);
        self.function = FunctionState {
            aliased,
            nr_uses,
            foldable,
            frame_alignment: alignment.max(self.abi.stack_alignment()),
            ..FunctionState::default()
        };
        self.place_variables(name);
        let saved_mir_len = self.mir_ids.len();

        let returns_in_memory =
            is_struct_type(return_ty) && classify(return_ty).is_empty();

        if returns_in_memory {
            let v0 = self.pseudo(8, false);
            self.function.return_ptr = Some(v0);
            let rdi = self.reg(Register::Rdi, 8);
            self.mov(rdi, v0);
        }

        let locs = self.assign_args(params, returns_in_memory as usize);

        self.function.var_args = self.uses_va_start(body).then(|| {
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
            if self.compare_and_jump(id, ops.peek().copied()) {
                ops.next();
            } else {
                self.lower_node(id);
            }
        }

        let body_mir: Vec<MirId> =
            self.mir_ids.drain(saved_mir_len..).collect();

        let func = self.alloc(Mir::Object(Object::Function {
            name: name.to_owned(),
            global,
            stack: -self.function.stack_top as usize,
            alignment: self.function.frame_alignment,
            saved: Vec::new(),
            mir: body_mir,
        }));
        self.emit(func);
    }

    fn static_init(&mut self, init: TacId) -> MirId {
        let Tac::Object(tac::Object::StaticInit(ty, value)) =
            &self.tac_arena[init]
        else {
            unreachable!()
        };
        let Tac::Operand(value) = &self.tac_arena[*value] else {
            unreachable!()
        };

        let init = match value {
            tac::Operand::Integer { ty, value } => Object::InitInteger {
                size: size_of(ty),
                value: *value,
            },
            tac::Operand::Float(value) => Object::InitFloat(*value),
            tac::Operand::Double(value) => Object::InitDouble(*value),
            tac::Operand::LongDouble(value) => Object::InitLongDouble(*value),
            tac::Operand::Str(value) => Object::InitString {
                size: size_of(ty),
                value: value.clone(),
            },
            tac::Operand::SubObject { base, off } => {
                let Tac::Operand(tac::Operand::Sym(_, name)) =
                    &self.tac_arena[*base]
                else {
                    unreachable!()
                };
                Object::InitSym(name.clone(), *off as i64)
            }
            _ => unreachable!(),
        };
        self.alloc(Mir::Object(init))
    }

    fn data(
        &mut self,
        name: &str,
        global: bool,
        section: Section,
        alignment: usize,
        init: TacId,
        ty: &TypeRef,
    ) {
        let Tac::Object(tac::Object::StaticInitList(inits)) =
            self.tac_arena[init].clone()
        else {
            unreachable!()
        };

        let stack_align = self.abi.stack_alignment();
        let alignment = if is_array_type(ty) && size_of(ty) >= stack_align {
            alignment.max(stack_align)
        } else {
            alignment
        };

        let inits = inits.iter().map(|init| self.static_init(*init)).collect();
        let data = self.alloc(Mir::Object(Object::Data {
            name: name.to_owned(),
            global,
            section,
            inits,
            alignment,
            total_size: size_of(ty),
        }));
        self.emit(data);
    }

    fn lower_node(&mut self, node: TacId) {
        match self.tac_arena[node].clone() {
            Tac::Object(tac::Object::Function {
                name,
                global,
                return_ty,
                alignment,
                params,
                tac,
            }) => self
                .function(&name, global, &return_ty, alignment, &params, &tac),
            Tac::Object(tac::Object::Data {
                ty,
                name,
                global,
                section,
                alignment,
                init,
            }) => self.data(&name, global, section, alignment, init, &ty),
            Tac::Meta(tac::Meta::Label(idx)) => {
                let label = self.label(idx);
                self.emit(label);
            }
            Tac::Meta(tac::Meta::Line(line)) => {
                let line = self.alloc(Mir::Meta(Meta::Line(line)));
                self.emit(line);
            }
            Tac::Op(op) => self.op(&op),
            _ => unreachable!(),
        }
    }
}

impl AbstractMirGenerator for MirGenerator {
    type Mir = MirStage;

    fn new() -> Self {
        Self {
            arena: vec![],
            mir_ids: vec![],
            next_label: 0,
            function: FunctionState::default(),
            pseudos: Vec::new(),
            fp_consts: Vec::new(),
            jump_tables: Vec::new(),
            tac_arena: TacArena {
                arena: vec![],
                top_level: vec![],
                keep_variables: false,
            },
            abi: SysvAbi,
            debug: None,
        }
    }

    fn lower(&mut self, mut stage: AirStage) -> Self::Mir {
        ssa::remove_phis(&mut stage);
        let mut tac = stage.tac;
        let top_level = std::mem::take(&mut tac.top_level);
        self.next_label = tac.next_label();
        self.tac_arena = tac;
        self.debug = stage.debug;
        for &tac_id in &top_level {
            self.lower_node(tac_id);
        }
        self.emit_fp_consts();
        self.mir_ids.append(&mut self.jump_tables);

        let mut stage = MirStage {
            mir: MirArena {
                arena: std::mem::take(&mut self.arena),
                top_level: std::mem::take(&mut self.mir_ids),
            },
            pseudos: std::mem::take(&mut self.pseudos),
            debug: self.debug.take(),
        };
        RegisterAllocator::run(&mut stage);
        Fixup::run(&mut stage);

        stage
    }
}

fn is_comparison(op: &tac::Op) -> bool {
    matches!(
        op,
        tac::Op::Not { .. }
            | tac::Op::Equal { .. }
            | tac::Op::NotEq { .. }
            | tac::Op::Less { .. }
            | tac::Op::LessOrEq { .. }
            | tac::Op::Greater { .. }
            | tac::Op::GreaterOrEq { .. }
    )
}

// Splits sorted cases into those which get a jump table, and single ones.
fn group_cases(cases: &[Case]) -> Vec<&[Case]> {
    let mut groups = Vec::new();
    let mut rest = cases;

    while let Some((first, _)) = rest.first() {
        let len = rest
            .iter()
            .zip(1..)
            .take_while(|((value, _), count)| {
                value.wrapping_sub(*first) < count * MAX_ENTRIES_PER_CASE
            })
            .count();
        let (group, others) = rest.split_at(len);

        if len >= MIN_TABLE_CASES {
            groups.push(group);
        } else {
            groups.extend(group.chunks(1));
        }
        rest = others;
    }

    groups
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

fn returns_long_double(ty: &TypeRef) -> bool {
    size_of(ty) == 16 && classify(ty).contains(&Class::X87)
}

// Unlike comparing them, this tells zeros with different signs apart.
fn is_same_const(a: &Object, b: &Object) -> bool {
    match (a, b) {
        (Object::InitFloat(a), Object::InitFloat(b)) => {
            a.to_bits() == b.to_bits()
        }
        (Object::InitDouble(a), Object::InitDouble(b)) => {
            a.to_bits() == b.to_bits()
        }
        (Object::InitLongDouble(a), Object::InitLongDouble(b)) => a == b,
        _ => false,
    }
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

pub fn alloc_mir(arena: &mut Vec<Mir>, mir: Mir) -> MirId {
    let id = MirId(arena.len());
    arena.push(mir);
    id
}

pub fn operand_size(arena: &[Mir], operand: MirId) -> usize {
    match &arena[operand.0] {
        Mir::Operand(_, size) => *size,
        _ => unreachable!(),
    }
}

pub fn is_memory(mir: &Mir) -> bool {
    matches!(
        mir,
        Mir::Operand(
            Operand::Mem(..)
                | Operand::Sym(..)
                | Operand::Idx { .. }
                | Operand::ThreadPointer
                | Operand::ThreadOffset(_),
            _
        )
    )
}
