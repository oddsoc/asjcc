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

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt::{Display, Formatter, Result, Write};

use crate::air::CapabilityOp;
use crate::asm::dwarf::Machine;
use crate::asm::syntax::{
    finish, fmt_symbol, fp_suffix, symbol_name, write_function, write_program,
};
use crate::mir::data::{Object, is_purecap};
use crate::mir::riscv64::mir::*;
use crate::target::Code;

const INT_NAMES: [&str; 32] = [
    "zero", "ra", "sp", "gp", "tp", "t0", "t1", "t2", "s0", "s1", "a0", "a1",
    "a2", "a3", "a4", "a5", "a6", "a7", "s2", "s3", "s4", "s5", "s6", "s7",
    "s8", "s9", "s10", "s11", "t3", "t4", "t5", "t6",
];

const FP_NAMES: [&str; 32] = [
    "ft0", "ft1", "ft2", "ft3", "ft4", "ft5", "ft6", "ft7", "fs0", "fs1",
    "fa0", "fa1", "fa2", "fa3", "fa4", "fa5", "fa6", "fa7", "fs2", "fs3",
    "fs4", "fs5", "fs6", "fs7", "fs8", "fs9", "fs10", "fs11", "ft8", "ft9",
    "ft10", "ft11",
];

impl Display for Reg {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        f.write_str(match self {
            Self::X(n) => INT_NAMES[*n as usize],
            Self::F(n) => FP_NAMES[*n as usize],
            Self::Pseudo(_) => unreachable!(),
        })
    }
}

impl Display for Source {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        match self {
            Self::Reg(reg) => reg.fmt(f),
            Self::Imm(value) => value.fmt(f),
        }
    }
}

impl Display for Address {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        match &self.base {
            Base::Reg(base) => write!(f, "{}({base})", self.off),
            Base::Sym(name) => f.write_str(&fmt_symbol(name, self.off)),
        }
    }
}

fn int_suffix(size: usize, is_signed: bool) -> &'static str {
    match (size, is_signed) {
        (4, true) => "w",
        (4, false) => "wu",
        (_, true) => "l",
        (_, false) => "lu",
    }
}

fn alu_name(op: AluOp, rhs: Source, is_word: bool) -> String {
    let (name, unsigned) = match op {
        AluOp::Add => ("add", ""),
        AluOp::Sub => ("sub", ""),
        AluOp::Mul => ("mul", ""),
        AluOp::MulHigh => ("mulh", ""),
        AluOp::MulHighUnsigned => ("mulh", "u"),
        AluOp::Div => ("div", ""),
        AluOp::DivUnsigned => ("div", "u"),
        AluOp::Rem => ("rem", ""),
        AluOp::RemUnsigned => ("rem", "u"),
        AluOp::And => ("and", ""),
        AluOp::Or => ("or", ""),
        AluOp::Xor => ("xor", ""),
        AluOp::ShiftLeft => ("sll", ""),
        AluOp::ShiftRight => ("srl", ""),
        AluOp::ShiftRightSigned => ("sra", ""),
        AluOp::Less => ("slt", ""),
        AluOp::LessUnsigned => ("slt", "u"),
    };
    let imm = if matches!(rhs, Source::Imm(_)) {
        "i"
    } else {
        ""
    };
    let word = if is_word { "w" } else { "" };
    format!("{name}{imm}{unsigned}{word}")
}

fn fp_name(op: FpOp) -> &'static str {
    match op {
        FpOp::Add => "fadd",
        FpOp::Sub => "fsub",
        FpOp::Mul => "fmul",
        FpOp::Div => "fdiv",
        FpOp::Equal => "feq",
        FpOp::Less => "flt",
        FpOp::LessOrEq => "fle",
    }
}

fn capability_op_name(op: CapabilityOp) -> &'static str {
    match op {
        CapabilityOp::GetTag => "ytagr",
        CapabilityOp::GetBase => "ybaser",
        CapabilityOp::GetLength => "ylenr",
        CapabilityOp::GetPermissions => "ypermr",
        CapabilityOp::GetType => "ytyper",
        CapabilityOp::GetMetadata => "yhir",
        CapabilityOp::SetAddress => "yaddrw",
        CapabilityOp::SetBounds => "ybndsrw",
        CapabilityOp::SetExactBounds => "ybndsw",
        CapabilityOp::ClearPermissions => "ypermc",
        CapabilityOp::SetMetadata => "yhiw",
        CapabilityOp::IsSame => "yeq",
        CapabilityOp::AlignmentMask => "yamask",
    }
}

fn cond_name(cond: Cond) -> &'static str {
    match cond {
        Cond::Equal => "beq",
        Cond::NotEqual => "bne",
        Cond::Less => "blt",
        Cond::GreaterOrEq => "bge",
        Cond::LessUnsigned => "bltu",
        Cond::GreaterOrEqUnsigned => "bgeu",
    }
}

// Limits a capability to a size, which is rounded up if it's too large to be
// exact. There's an instruction for some of them.
fn fmt_bounds(dst: Reg, src: Reg, size: usize, scratch: Reg) -> String {
    let has_imm = match size {
        1..256 | 4096 => true,
        256..512 => size.is_multiple_of(8),
        512..4096 => size.is_multiple_of(16),
        _ => false,
    };
    if has_imm {
        format!("ybndswi {dst}, {src}, {size}")
    } else {
        format!("li {scratch}, {size}\nybndsrw {dst}, {src}, {scratch}")
    }
}

// Loading or storing a floating point register, or storing anything, needs
// another register to make the address of a symbol in.
fn fmt_access(op: &str, reg: Reg, address: &Address) -> String {
    match address.base {
        Base::Sym(_) if op.starts_with(['f', 's']) => {
            format!("{op} {reg}, {address}, {ADDRESS_SCRATCH}")
        }
        _ => format!("{op} {reg}, {address}"),
    }
}

// Only the targets with capabilities have atomic instructions for anything smaller
// than a word.
fn fmt_atomic(op: AtomicOp, size: usize) -> String {
    let is_purecap = is_purecap();
    if size < 4 && !is_purecap {
        return fmt_small_atomic(op, size);
    }

    let suffix = match size {
        1 => "b",
        2 => "h",
        4 => "w",
        8 => "d",
        _ => "y",
    };
    match op {
        AtomicOp::Exchange if size >= 4 => {
            return format!("amoswap.{suffix}.aqrl a0, a1, (a0)");
        }
        AtomicOp::Add if size >= 4 => {
            return format!("amoadd.{suffix}.aqrl a0, a1, (a0)");
        }
        _ => {}
    }

    // Storing fails if something else has used the memory since it was loaded.
    let mut code = format!("1:\nlr.{suffix}.aqrl a3, (a0)\n");
    let new = match op {
        AtomicOp::Add => {
            code.push_str("add a4, a3, a1\n");
            "a4"
        }
        AtomicOp::CompareExchange if size == 16 => {
            code.push_str("yeq a4, a3, a2\nbeqz a4, 2f\n");
            "a1"
        }
        AtomicOp::CompareExchange => {
            code.push_str("bne a3, a2, 2f\n");
            "a1"
        }
        AtomicOp::Exchange => "a1",
    };
    let mv = if size == 16 { "ymv" } else { "mv" };
    code.push_str(&format!(
        "sc.{suffix}.aqrl a4, {new}, (a0)\nbnez a4, 1b\n2:\n{mv} a0, a3"
    ));
    code
}

// Changes some of the bits of the word which something is in.
fn fmt_small_atomic(op: AtomicOp, size: usize) -> String {
    let mask = if size == 1 { 0xff } else { 0xffff };
    let mut code = format!(
        "andi a3, a0, -4\nslli a4, a0, 3\nli a5, {mask}\n\
         sllw a5, a5, a4\nsllw a1, a1, a4\n"
    );
    if op == AtomicOp::CompareExchange {
        code.push_str("sllw a2, a2, a4\nand a2, a2, a5\n");
    }
    code.push_str("1:\nlr.w.aqrl a6, (a3)\n");
    if op == AtomicOp::CompareExchange {
        code.push_str("and a7, a6, a5\nbne a7, a2, 2f\n");
    }
    code.push_str(match op {
        AtomicOp::Add => "add a7, a6, a1\nxor a7, a7, a6\n",
        AtomicOp::Exchange | AtomicOp::CompareExchange => "xor a7, a1, a6\n",
    });
    code.push_str(
        "and a7, a7, a5\nxor a7, a7, a6\nsc.w.aqrl a7, a7, (a3)\n\
         bnez a7, 1b\n2:\nsrlw a0, a6, a4",
    );
    code
}

// Most instructions for a capability have the name of the one for an integer
// after a letter.
fn fmt_op(op: &Op) -> String {
    let is_purecap = is_purecap();
    let y = if is_purecap { "y" } else { "" };
    match op {
        Op::LoadImm(dst, value) => format!("li {dst}, {value}"),
        Op::Move(dst, src) => format!("{y}mv {dst}, {src}"),
        // Adding zero to a capability is how it's moved, and can't be written as
        // an addition.
        Op::PtrAdd(dst, base, ZERO) => format!("{y}mv {dst}, {base}"),
        Op::PtrAdd(dst, base, index) => {
            format!("{y}add {dst}, {base}, {index}")
        }
        Op::PtrAddImm(dst, base, off) => {
            format!("{y}addi {dst}, {base}, {off}")
        }
        Op::PtrSetAddress(dst, src, address) if is_purecap => {
            format!("yaddrw {dst}, {src}, {address}")
        }
        Op::PtrSetAddress(dst, _, address) => format!("mv {dst}, {address}"),
        Op::PtrBounds(dst, src, size) => {
            fmt_bounds(*dst, *src, *size, ADDRESS_SCRATCH)
        }
        Op::Capability {
            op,
            dst,
            src,
            argument,
        } => {
            let argument = argument.map_or(String::new(), |r| format!(", {r}"));
            format!("{} {dst}, {src}{argument}", capability_op_name(*op))
        }
        Op::SymAddress(dst, address) => {
            let name = if is_purecap { "lgy" } else { "lla" };
            format!("{name} {dst}, {address}")
        }
        Op::CodePointer(dst) => format!("auipc {dst}, 0"),
        Op::ThreadOffset(dst, symbol) => {
            let c = if is_purecap { "c" } else { "" };
            format!("{c}la.tls.ie {dst}, {}", symbol_name(symbol))
        }
        // The assembler doesn't have a way to say what the second of these is
        // for, but the linker has no use for that.
        Op::ThreadPointer(dst, symbol) => format!(
            "lui {dst}, %tgot_tprel_hi({symbol})\n\
             yadd {dst}, tp, {dst}\n\
             ly {dst}, %tgot_tprel_lo({symbol})({dst})",
            symbol = symbol_name(symbol)
        ),
        Op::LibraryThreadPointer(dst, symbol) => format!(
            "1:\nauipc {dst}, %tls_ie_pcrel_hi({})\n\
             ld {dst}, %pcrel_lo(1b)({dst})\n\
             yadd {dst}, tp, {dst}\n\
             ly {dst}, 0({dst})",
            symbol_name(symbol)
        ),
        Op::FpMove(dst, src, size) => {
            format!("fmv.{} {dst}, {src}", fp_suffix(*size))
        }
        Op::FpNeg(dst, src, size) => {
            format!("fneg.{} {dst}, {src}", fp_suffix(*size))
        }
        Op::FpAbs(dst, src, size) => {
            format!("fabs.{} {dst}, {src}", fp_suffix(*size))
        }
        Op::FpSqrt(dst, src, size) => {
            format!("fsqrt.{} {dst}, {src}", fp_suffix(*size))
        }
        Op::FpConst(dst, bits, size) => {
            let suffix = if *size == 4 { "w" } else { "d" };
            let scratch = ADDRESS_SCRATCH;
            format!("li {scratch}, {bits}\nfmv.{suffix}.x {dst}, {scratch}")
        }
        Op::FpFromBits(dst, src, size) => {
            let suffix = if *size == 4 { "w" } else { "d" };
            format!("fmv.{suffix}.x {dst}, {src}")
        }
        Op::FpToBits(dst, src, size) => {
            let suffix = if *size == 4 { "w" } else { "d" };
            format!("fmv.x.{suffix} {dst}, {src}")
        }
        Op::Alu {
            op,
            dst,
            lhs,
            rhs,
            is_word,
        } => {
            format!("{} {dst}, {lhs}, {rhs}", alu_name(*op, *rhs, *is_word))
        }
        Op::Fp {
            op,
            dst,
            lhs,
            rhs,
            size,
        } => {
            let suffix = fp_suffix(*size);
            format!("{}.{suffix} {dst}, {lhs}, {rhs}", fp_name(*op))
        }
        Op::IntToFp {
            dst,
            src,
            size,
            int_size,
            is_signed,
        } => format!(
            "fcvt.{}.{} {dst}, {src}",
            fp_suffix(*size),
            int_suffix(*int_size, *is_signed),
        ),
        Op::FpToInt {
            dst,
            src,
            size,
            int_size,
            is_signed,
        } => format!(
            "fcvt.{}.{} {dst}, {src}, rtz",
            int_suffix(*int_size, *is_signed),
            fp_suffix(*size),
        ),
        Op::FpToFp(dst, src, size) => {
            let (to, from) = if *size == 4 { ("s", "d") } else { ("d", "s") };
            format!("fcvt.{to}.{from} {dst}, {src}")
        }
        Op::Load {
            dst,
            address,
            size,
            is_signed,
        } => {
            let op = match (dst, size, is_signed) {
                (Reg::F(_), 4, _) => "flw",
                (Reg::F(_), ..) => "fld",
                (_, 1, true) => "lb",
                (_, 1, false) => "lbu",
                (_, 2, true) => "lh",
                (_, 2, false) => "lhu",
                (_, 4, _) => "lw",
                (_, 16, _) => "ly",
                _ => "ld",
            };
            fmt_access(op, *dst, address)
        }
        Op::Store { src, address, size } => {
            let op = match (src, size) {
                (Reg::F(_), 4) => "fsw",
                (Reg::F(_), _) => "fsd",
                (_, 1) => "sb",
                (_, 2) => "sh",
                (_, 4) => "sw",
                (_, 16) => "sy",
                _ => "sd",
            };
            fmt_access(op, *src, address)
        }
        Op::Call(callee, _, stack_args) => {
            let call = match callee {
                Callee::Sym(symbol) => format!("call {}", callee_name(symbol)),
                Callee::Reg(reg) => format!("jalr {reg}"),
            };
            let ptr = STACK_ARGS_PTR;
            match stack_args {
                None => call,
                Some(0) => format!("ymv {ptr}, zero\n{call}"),
                Some(size) => {
                    format!("{}\n{call}", fmt_bounds(ptr, SP, *size, ptr))
                }
            }
        }
        Op::TailCall(Callee::Sym(symbol), _) => {
            format!("tail {}", callee_name(symbol))
        }
        Op::TailCall(Callee::Reg(reg), _) => format!("jr {reg}"),
        Op::Atomic(op, size) => fmt_atomic(*op, *size),
        Op::Fence(Fence::Full) => "fence rw, rw".to_string(),
        Op::Fence(Fence::Acquire) => "fence r, rw".to_string(),
        Op::Fence(Fence::Release) => "fence rw, w".to_string(),
        Op::Jump(label) => format!("j .L{label}"),
        Op::JumpReg(reg, _) => format!("jr {reg}"),
        Op::Branch {
            cond,
            lhs,
            rhs,
            label,
        } => {
            // Only one order isn't reserved when comparing capabilities.
            let is_ordered = is_purecap
                && matches!(cond, Cond::Equal | Cond::NotEqual)
                && matches!((lhs, rhs), (Reg::X(l), Reg::X(r)) if l < r);
            let (lhs, rhs) = if is_ordered { (rhs, lhs) } else { (lhs, rhs) };
            format!("{} {lhs}, {rhs}, .L{label}", cond_name(*cond))
        }
        Op::Return(_) => "ret".to_string(),
    }
}

// LLVM's assembler can't call a symbol which has quotes, so one which needs them
// is called by another name.
fn callee_name(symbol: &str) -> Cow<'_, str> {
    if symbol.is_ascii() {
        return symbol.into();
    }
    let mut name = ".Lcall".to_string();
    for byte in symbol.bytes() {
        name.push_str(&format!("{byte:02x}"));
    }
    name.into()
}

fn write_callee_names(out: &mut String, objects: &[Object<Function>]) {
    let callees: BTreeSet<&str> = objects
        .iter()
        .filter_map(|object| match object {
            Object::Function(func) => Some(&func.code),
            Object::Data(_) => None,
        })
        .flatten()
        .filter_map(|inst| match inst {
            Inst::Op(
                Op::Call(Callee::Sym(symbol), ..)
                | Op::TailCall(Callee::Sym(symbol), _),
            ) => Some(symbol.as_ref()),
            _ => None,
        })
        .filter(|symbol: &&str| !symbol.is_ascii())
        .collect();

    for symbol in callees {
        let name = callee_name(symbol);
        writeln!(out, "\t.set {name}, {}", symbol_name(symbol)).unwrap();
    }
}

const MACHINE: Machine = Machine {
    // This is s0.
    frame_pointer: 8,
    thread_offset: |symbol| {
        // LLVM's linker takes this to mean the offset, and doesn't have a
        // relocation for it. GNU's has one, which subtracts 0x800.
        if is_purecap() {
            format!("\t.quad {symbol}\n")
        } else {
            format!("\t.dtpreldword {symbol}+0x800\n")
        }
    },
};

impl Code for Program {
    fn emit(&self, filepath: &str) {
        let mut out = String::from("\t.option nopic\n\n");
        write_callee_names(&mut out, &self.objects);
        write_program(&mut out, self, &MACHINE, |out, func, dwarf| {
            let Function {
                name,
                is_global,
                code,
                ..
            } = func;
            write_function(out, name, *is_global, code, dwarf, fmt_op);
        });
        finish(out, filepath);
    }
}
