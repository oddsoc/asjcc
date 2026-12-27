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

use std::fmt::Write;

use crate::air::tac::{CapabilityOp, Section};
use crate::asm::syntax::{escape_ascii, pad_inst};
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

fn name(reg: &Reg) -> &'static str {
    match reg {
        Reg::X(n) => INT_NAMES[*n as usize],
        Reg::F(n) => FP_NAMES[*n as usize],
        Reg::Pseudo(_) => unreachable!(),
    }
}

fn fp_suffix(size: usize) -> &'static str {
    if size == 4 { "s" } else { "d" }
}

fn fmt_symbol(name: &str, off: i64) -> String {
    if off == 0 {
        name.to_string()
    } else {
        format!("{name}{off:+}")
    }
}

fn fmt_address(address: &Address) -> String {
    match &address.base {
        Base::Reg(base) => format!("{}({})", address.off, name(base)),
        Base::Sym(symbol) => fmt_symbol(symbol, address.off),
    }
}

fn alu_name(op: AluOp) -> &'static str {
    match op {
        AluOp::Add => "add",
        AluOp::Sub => "sub",
        AluOp::Mul => "mul",
        AluOp::Div => "div",
        AluOp::DivUnsigned => "divu",
        AluOp::Rem => "rem",
        AluOp::RemUnsigned => "remu",
        AluOp::And => "and",
        AluOp::Or => "or",
        AluOp::Xor => "xor",
        AluOp::ShiftLeft => "sll",
        AluOp::ShiftRight => "srl",
        AluOp::ShiftRightSigned => "sra",
        AluOp::Less => "slt",
        AluOp::LessUnsigned => "sltu",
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
    }
}

// Gives a function a capability for its arguments on the stack.
fn fmt_stack_args(size: usize) -> String {
    let ptr = name(&STACK_ARGS_PTR);
    match size {
        0 => format!("ymv {ptr}, zero"),
        _ if has_bounds_imm(size) => format!("ybndswi {ptr}, sp, {size}"),
        _ => {
            let bounds = format!("ybndsrw {ptr}, sp, {ptr}");
            format!("li {ptr}, {size}\n{}", pad_inst(&bounds))
        }
    }
}

// The instructions which use capabilities. Those which only use one as an
// address are the same as without them.
fn fmt_purecap_op(op: &Op) -> Option<String> {
    let text = match op {
        Op::Move(dst, src) => format!("ymv {}, {}", name(dst), name(src)),
        Op::PtrAdd(dst, base, index) => {
            format!("yadd {}, {}, {}", name(dst), name(base), name(index))
        }
        Op::PtrAddImm(dst, base, off) => {
            format!("yaddi {}, {}, {off}", name(dst), name(base))
        }
        Op::PtrSetAddress(dst, src, address) => {
            format!("yaddrw {}, {}, {}", name(dst), name(src), name(address))
        }
        Op::Capability {
            op,
            dst,
            src,
            argument: Some(argument),
        } => {
            let inst = capability_op_name(*op);
            let (dst, src) = (name(dst), name(src));
            format!("{inst} {dst}, {src}, {}", name(argument))
        }
        Op::Capability { op, dst, src, .. } => {
            let inst = capability_op_name(*op);
            format!("{inst} {}, {}", name(dst), name(src))
        }
        Op::PtrBounds(dst, src, size) if has_bounds_imm(*size) => {
            format!("ybndswi {}, {}, {size}", name(dst), name(src))
        }
        // The size is rounded up if it's too large to be exact.
        Op::PtrBounds(dst, src, size) => {
            let scratch = name(&ADDRESS_SCRATCH);
            let bounds =
                format!("ybndsrw {}, {}, {scratch}", name(dst), name(src));
            format!("li {scratch}, {size}\n{}", pad_inst(&bounds))
        }
        Op::SymAddress(dst, address) => {
            format!("lgy {}, {}", name(dst), fmt_address(address))
        }
        Op::ThreadOffset(dst, symbol) => {
            format!("cla.tls.ie {}, {symbol}", name(dst))
        }
        Op::ThreadPointer(dst, symbol) => {
            let dst = name(dst);
            let high = format!("lui {dst}, %tgot_tprel_hi({symbol})");
            // The assembler doesn't have a way to say what this is for, but
            // the linker has no use for that.
            let add = format!("yadd {dst}, tp, {dst}");
            let load = format!("ly {dst}, %tgot_tprel_lo({symbol})({dst})");
            format!("{high}\n{}\n{}", pad_inst(&add), pad_inst(&load))
        }
        Op::Load {
            dst: dst @ Reg::X(_),
            address,
            size: 16,
            ..
        } => format!("ly {}, {}", name(dst), fmt_address(address)),
        Op::Store {
            src: src @ Reg::X(_),
            address,
            size: 16,
        } => format!("sy {}, {}", name(src), fmt_address(address)),
        // Only one order for the registers isn't reserved.
        Op::Branch {
            cond: cond @ (Cond::Equal | Cond::NotEqual),
            lhs: Reg::X(lhs),
            rhs: Reg::X(rhs),
            label,
        } => {
            let [lhs, rhs] = [lhs.max(rhs), lhs.min(rhs)].map(|n| Reg::X(*n));
            fmt_branch(*cond, &lhs, &rhs, *label)
        }
        _ => return None,
    };
    Some(text)
}

fn fmt_branch(cond: Cond, lhs: &Reg, rhs: &Reg, label: usize) -> String {
    let op = match cond {
        Cond::Equal => "beq",
        Cond::NotEqual => "bne",
        Cond::Less => "blt",
        Cond::GreaterOrEq => "bge",
        Cond::LessUnsigned => "bltu",
        Cond::GreaterOrEqUnsigned => "bgeu",
    };
    format!("{op} {}, {}, .L{label}", name(lhs), name(rhs))
}

// Whether there's an instruction for setting the bounds to this size.
fn has_bounds_imm(size: usize) -> bool {
    match size {
        1..256 | 4096 => true,
        256..512 => size.is_multiple_of(8),
        512..4096 => size.is_multiple_of(16),
        _ => false,
    }
}

fn fmt_op(op: &Op) -> String {
    match op {
        Op::PtrAdd(dst, base, index) => {
            format!("add {}, {}, {}", name(dst), name(base), name(index))
        }
        Op::PtrAddImm(dst, base, off) => {
            format!("addi {}, {}, {off}", name(dst), name(base))
        }
        Op::PtrSetAddress(dst, _, address) => {
            format!("mv {}, {}", name(dst), name(address))
        }
        Op::Capability { .. } => {
            unreachable!("the target doesn't have capabilities")
        }
        Op::ThreadPointer(..) => {
            unreachable!("the target doesn't have a table for each thread")
        }
        Op::PtrBounds(dst, src, _) => {
            format!("mv {}, {}", name(dst), name(src))
        }
        Op::LoadImm(dst, value) => format!("li {}, {value}", name(dst)),
        Op::Move(dst, src) => format!("mv {}, {}", name(dst), name(src)),
        Op::FpMove(dst, src, size) => {
            format!("fmv.{} {}, {}", fp_suffix(*size), name(dst), name(src))
        }
        Op::FpNeg(dst, src, size) => {
            format!("fneg.{} {}, {}", fp_suffix(*size), name(dst), name(src))
        }
        Op::FpFromBits(dst, src, size) => {
            let suffix = if *size == 4 { "w" } else { "d" };
            format!("fmv.{suffix}.x {}, {}", name(dst), name(src))
        }
        Op::FpToBits(dst, src, size) => {
            let suffix = if *size == 4 { "w" } else { "d" };
            format!("fmv.x.{suffix} {}, {}", name(dst), name(src))
        }
        Op::Alu {
            op,
            dst,
            lhs,
            rhs,
            is_word,
        } => {
            let op = alu_name(*op);
            // The letter for being unsigned comes last.
            let op = match (is_word, op.strip_suffix('u')) {
                (false, _) => op.to_string(),
                (true, Some(op)) => format!("{op}uw"),
                (true, None) => format!("{op}w"),
            };
            format!("{op} {}, {}, {}", name(dst), name(lhs), name(rhs))
        }
        Op::AluImm {
            op,
            dst,
            lhs,
            imm,
            is_word,
        } => {
            let op = match op {
                AluOp::LessUnsigned => "sltiu".to_string(),
                op => format!("{}i", alu_name(*op)),
            };
            let suffix = if *is_word { "w" } else { "" };
            format!("{op}{suffix} {}, {}, {imm}", name(dst), name(lhs))
        }
        Op::Fp {
            op,
            dst,
            lhs,
            rhs,
            size,
        } => {
            let op = match op {
                FpOp::Add => "fadd",
                FpOp::Sub => "fsub",
                FpOp::Mul => "fmul",
                FpOp::Div => "fdiv",
            };
            let suffix = fp_suffix(*size);
            format!("{op}.{suffix} {}, {}, {}", name(dst), name(lhs), name(rhs))
        }
        Op::FpCompare {
            op,
            dst,
            lhs,
            rhs,
            size,
        } => {
            let op = match op {
                FpCompare::Equal => "feq",
                FpCompare::Less => "flt",
                FpCompare::LessOrEq => "fle",
            };
            let suffix = fp_suffix(*size);
            format!("{op}.{suffix} {}, {}, {}", name(dst), name(lhs), name(rhs))
        }
        Op::IntToFp {
            dst,
            src,
            size,
            int_size,
            is_signed,
        } => format!(
            "fcvt.{}.{} {}, {}",
            fp_suffix(*size),
            int_suffix(*int_size, *is_signed),
            name(dst),
            name(src)
        ),
        Op::FpToInt {
            dst,
            src,
            size,
            int_size,
            is_signed,
        } => format!(
            "fcvt.{}.{} {}, {}, rtz",
            int_suffix(*int_size, *is_signed),
            fp_suffix(*size),
            name(dst),
            name(src)
        ),
        Op::FpToFp(dst, src, size) => {
            let (to, from) = if *size == 4 { ("s", "d") } else { ("d", "s") };
            format!("fcvt.{to}.{from} {}, {}", name(dst), name(src))
        }
        Op::SymAddress(dst, address) => {
            format!("lla {}, {}", name(dst), fmt_address(address))
        }
        Op::ThreadOffset(dst, symbol) => {
            format!("la.tls.ie {}, {symbol}", name(dst))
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
                _ => "ld",
            };
            let text = format!("{op} {}, {}", name(dst), fmt_address(address));
            // The address of a symbol needs a register to be made in.
            match (dst, &address.base) {
                (Reg::F(_), Base::Sym(_)) => {
                    format!("{text}, {}", name(&ADDRESS_SCRATCH))
                }
                _ => text,
            }
        }
        Op::Store { src, address, size } => {
            let op = match (src, size) {
                (Reg::F(_), 4) => "fsw",
                (Reg::F(_), _) => "fsd",
                (_, 1) => "sb",
                (_, 2) => "sh",
                (_, 4) => "sw",
                _ => "sd",
            };
            let text = format!("{op} {}, {}", name(src), fmt_address(address));
            match &address.base {
                Base::Sym(_) => format!("{text}, {}", name(&ADDRESS_SCRATCH)),
                Base::Reg(_) => text,
            }
        }
        Op::Call(callee, _, stack_args) => {
            let call = match callee {
                Callee::Sym(symbol) => format!("call {symbol}"),
                Callee::Reg(reg) => format!("jalr {}", name(reg)),
            };
            match stack_args {
                None => call,
                Some(size) => {
                    format!("{}\n{}", fmt_stack_args(*size), pad_inst(&call))
                }
            }
        }
        Op::Jump(label) => format!("j .L{label}"),
        Op::JumpReg(reg, _) => format!("jr {}", name(reg)),
        Op::Branch {
            cond,
            lhs,
            rhs,
            label,
        } => fmt_branch(*cond, lhs, rhs, *label),
        Op::Return(_) => "ret".to_string(),
    }
}

// Writes what something starts as, returning its size.
fn write_init(out: &mut String, init: &Init) -> usize {
    match init {
        Init::Integer { size, value } => {
            match size {
                1 => writeln!(out, "\t.byte {}", *value as u8),
                2 => writeln!(out, "\t.half {}", *value as u16),
                4 => writeln!(out, "\t.word {}", *value as u32),
                8 => writeln!(out, "\t.dword {value}"),
                // A pointer which was made from a number can't be used.
                16 if *value != 0 => writeln!(out, "\t.dword {value}, 0"),
                _ => {
                    assert!(*value == 0);
                    writeln!(out, "\t.zero {size}")
                }
            }
            .unwrap();
            *size
        }
        Init::Float(value) => {
            writeln!(out, "\t.word {:#010x}", value.to_bits()).unwrap();
            4
        }
        Init::Double(value) => {
            writeln!(out, "\t.dword {:#018x}", value.to_bits()).unwrap();
            8
        }
        Init::LongDouble(value) => {
            let bits = value.to_quad();
            writeln!(out, "\t.dword {:#018x}", bits as u64).unwrap();
            writeln!(out, "\t.dword {:#018x}", (bits >> 64) as u64).unwrap();
            16
        }
        Init::String { size, value } => {
            writeln!(out, "\t.ascii \"{}\"", escape_ascii(value)).unwrap();
            if *size > value.len() {
                writeln!(out, "\t.zero {}", size - value.len()).unwrap();
            }
            *size
        }
        Init::Sym {
            name,
            off,
            is_capability,
        } => {
            let (directive, size) = if *is_capability {
                ("chericap", 16)
            } else {
                ("dword", 8)
            };
            writeln!(out, "\t.{directive} {}", fmt_symbol(name, *off)).unwrap();
            size
        }
        Init::Label(label) => {
            writeln!(out, "\t.dword .L{label}").unwrap();
            8
        }
    }
}

fn write_data(out: &mut String, data: &Data) {
    // What's left out is zero.
    let nr_set = data
        .inits
        .iter()
        .rposition(|init| !init.is_zero())
        .map_or(0, |idx| idx + 1);
    let has_capability = data.inits.iter().any(|init| init.is_capability());
    let (directive, nr_inits) = match data.section {
        // These aren't set until the program starts.
        Section::ReadOnly if has_capability => {
            (".section .data.rel.ro,\"aw\",@progbits", data.inits.len())
        }
        Section::ReadOnly => (".section .rodata", data.inits.len()),
        Section::ThreadLocal if nr_set == 0 => {
            (".section .tbss,\"awT\",@nobits", 0)
        }
        Section::ThreadLocal => (".section .tdata,\"awT\",@progbits", nr_set),
        Section::Data if nr_set == 0 => (".bss", 0),
        Section::Data => (".data", nr_set),
    };

    writeln!(out, "\t{directive}").unwrap();
    if data.is_global {
        writeln!(out, "\t.globl {}", data.name).unwrap();
    }
    if !data.name.starts_with(".L") {
        writeln!(out, "\t.type {}, @object", data.name).unwrap();
        writeln!(out, "\t.size {}, {}", data.name, data.size).unwrap();
    }
    writeln!(out, "\t.balign {}", data.alignment).unwrap();
    writeln!(out, "{}:", data.name).unwrap();
    let size: usize = data.inits[..nr_inits]
        .iter()
        .map(|init| write_init(out, init))
        .sum();
    if size < data.size {
        writeln!(out, "\t.zero {}", data.size - size).unwrap();
    }
}

fn write_function(out: &mut String, func: &Function, is_purecap: bool) {
    let symbol = &func.name;
    writeln!(out, "\t.text").unwrap();
    if func.is_global {
        writeln!(out, "\t.globl {symbol}").unwrap();
    }
    writeln!(out, "\t.balign 2").unwrap();
    writeln!(out, "\t.type {symbol}, @function").unwrap();
    writeln!(out, "{symbol}:").unwrap();
    for inst in &func.code {
        match inst {
            Inst::Label(label) => writeln!(out, ".L{label}:").unwrap(),
            Inst::Op(op) => {
                let text = is_purecap
                    .then(|| fmt_purecap_op(op))
                    .flatten()
                    .unwrap_or_else(|| fmt_op(op));
                writeln!(out, "{}", pad_inst(&text)).unwrap();
            }
        }
    }
    writeln!(out, "\t.size {symbol}, .-{symbol}").unwrap();
}

impl Code for Program {
    fn emit(&self, filepath: &str) {
        let mut out = String::from("\t.option nopic\n\n");
        for object in &self.objects {
            match object {
                Object::Function(func) => {
                    write_function(&mut out, func, self.is_purecap)
                }
                Object::Data(data) => write_data(&mut out, data),
            }
            out.push('\n');
        }
        out.push_str("\t.ident \"asjcc 0.1.0\"\n");
        out.push_str("\t.section .note.GNU-stack,\"\",@progbits\n");
        std::fs::write(filepath, out).unwrap();
    }
}
