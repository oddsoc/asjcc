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

use std::path::Path;

use crate::asm::dwarf::Machine;
use crate::asm::syntax::{
    finish, fmt_symbol, fp_suffix, symbol_name, write_function, write_program,
};
use crate::mir::x86_64::sysv::mir::*;
use crate::target::Code;

fn int_suffix(size: usize) -> &'static str {
    match size {
        1 => "b",
        2 => "w",
        4 => "l",
        8 => "q",
        _ => unreachable!(),
    }
}

fn fmt_operand(operands: &Operands, id: OperandId) -> String {
    let fmt = |id: &OperandId| fmt_operand(operands, *id);
    match &operands[id] {
        Operand::Imm(value) => format!("${}", *value as i64),
        Operand::Reg(reg) => format!("%{}", reg.name(operands.size(id))),
        Operand::Mem(base, off) => format!("{off}({})", fmt(base)),
        Operand::Idx {
            base,
            index,
            scale,
            off,
        } => format!("{off}({}, {}, {scale})", fmt(base), fmt(index)),
        Operand::Sym(name, off) => {
            format!("{}(%rip)", fmt_symbol(name, *off as i64))
        }
        Operand::SymAddress(name) => {
            format!("{}@GOTPCREL(%rip)", symbol_name(name))
        }
        Operand::ThreadPointer => "%fs:0".to_string(),
        Operand::ThreadOffset(name) => {
            format!("{}@gottpoff(%rip)", symbol_name(name))
        }
        Operand::Pseudo(_) => unreachable!(),
    }
}

fn unary_name(op: Unary, size: usize) -> String {
    let name = match op {
        Unary::Not => "not",
        Unary::Neg => "neg",
        Unary::Idiv => "idiv",
        Unary::Div => "div",
        Unary::ImulHigh => "imul",
        Unary::MulHigh => "mul",
        Unary::Push => "push",
        Unary::Pop => "pop",
        Unary::Fld => "fld",
        Unary::Fstp => "fstp",
        Unary::Fild => "fild",
        Unary::Fistp => "fistp",
        Unary::Fldcw => "fldcw",
        Unary::Fnstcw => "fnstcw",
    };
    let suffix = match (op, size) {
        (Unary::Fldcw | Unary::Fnstcw, _) => "",
        (Unary::Fld | Unary::Fstp, 4) => "s",
        (Unary::Fld | Unary::Fstp, 8) => "l",
        (Unary::Fld | Unary::Fstp, _) => "t",
        (Unary::Fild | Unary::Fistp, 4) => "l",
        (Unary::Fild | Unary::Fistp, _) => "ll",
        _ => int_suffix(size),
    };
    format!("{name}{suffix}")
}

fn binary_name(op: Binary, src: usize, dst: usize) -> String {
    // An integer being converted is the only one which isn't written.
    let int_size = if op == Binary::CvtIntToFp { src } else { dst };
    let (int, fp) = (int_suffix(int_size), fp_suffix(dst));
    match op {
        Binary::Lea => format!("lea{int}"),
        Binary::Mov => format!("mov{int}"),
        Binary::Movsx => format!("movs{}{int}", int_suffix(src)),
        Binary::Movzx => format!("movz{}{int}", int_suffix(src)),
        Binary::CvtFpToInt => format!("cvtts{}2si{int}", fp_suffix(src)),
        Binary::CvtIntToFp => format!("cvtsi2s{}{int}", fp_suffix(dst)),
        Binary::CvtFpToFp => {
            format!("cvts{}2s{}", fp_suffix(src), fp_suffix(dst))
        }
        Binary::Add => format!("add{int}"),
        Binary::Sub => format!("sub{int}"),
        Binary::Imul => format!("imul{int}"),
        Binary::And => format!("and{int}"),
        Binary::Or => format!("or{int}"),
        Binary::Xor => format!("xor{int}"),
        Binary::Shl => format!("shl{int}"),
        Binary::Shr => format!("shr{int}"),
        Binary::Sar => format!("sar{int}"),
        Binary::Cmp => format!("cmp{int}"),
        Binary::Test => format!("test{int}"),
        Binary::MovFp => format!("movs{fp}"),
        Binary::AddFp => format!("adds{fp}"),
        Binary::SubFp => format!("subs{fp}"),
        Binary::MulFp => format!("muls{fp}"),
        Binary::DivFp => format!("divs{fp}"),
        Binary::XorFp => format!("xorp{fp}"),
        Binary::SqrtFp => format!("sqrts{fp}"),
        Binary::AndFp => format!("andp{fp}"),
        Binary::CmpFp => format!("ucomis{fp}"),
    }
}

fn fmt_op(operands: &Operands, op: &Op) -> String {
    let fmt = |id: &OperandId| fmt_operand(operands, *id);
    match op {
        Op::Unary(op, operand) => {
            let name = unary_name(*op, operands.size(*operand));
            format!("{name} {}", fmt(operand))
        }
        Op::Binary(op, src, dst) => {
            let (src_size, dst_size) =
                (operands.size(*src), operands.size(*dst));
            let name = binary_name(*op, src_size, dst_size);
            format!("{name} {}, {}", fmt(src), fmt(dst))
        }
        Op::Locked(op, src, dst) => {
            let name = match op {
                // This one is always locked.
                Locked::Exchange => "xchg",
                Locked::Add => "lock xadd",
                Locked::CompareExchange => "lock cmpxchg",
            };
            let suffix = int_suffix(operands.size(*src));
            format!("{name}{suffix} {}, {}", fmt(src), fmt(dst))
        }
        Op::Fence => "mfence".to_string(),
        Op::Setcc(cond, dst) => format!("set{cond} {}", fmt(dst)),
        Op::Cmov(cond, src, dst) => {
            format!("cmov{cond} {}, {}", fmt(src), fmt(dst))
        }
        Op::Cqo(8) => "cqo".to_string(),
        Op::Cqo(_) => "cdq".to_string(),
        // The names of the reversed forms are swapped in this syntax.
        Op::Fpu(op) => match op {
            FpuOp::Add => "faddp",
            FpuOp::Sub => "fsubrp %st, %st(1)",
            FpuOp::Mul => "fmulp",
            FpuOp::Div => "fdivrp %st, %st(1)",
            FpuOp::Neg => "fchs",
            FpuOp::Zero => "fldz",
            FpuOp::Cmp => "fucomip %st(1), %st\nfstp %st(0)",
        }
        .to_string(),
        Op::Call(func, _) => match &operands[*func] {
            Operand::Sym(name, _) => format!("call {}", symbol_name(name)),
            _ => format!("call *{}", fmt(func)),
        },
        Op::TailCall(func, _) => match &operands[*func] {
            // Unlike a call, the assembler would do this itself if it could see the
            // function, and then nothing could replace it in a shared library.
            Operand::Sym(name, _) => format!("jmp {}@PLT", symbol_name(name)),
            _ => format!("jmp *{}", fmt(func)),
        },
        Op::Ret(_) => "ret".to_string(),
        Op::PushBytes(size) => format!("subq ${size}, %rsp"),
        Op::PopBytes(size) => format!("addq ${size}, %rsp"),
        Op::Jmp(label) => format!("jmp .L{label}"),
        Op::Jcc(cond, label) => format!("j{cond} .L{label}"),
        Op::JmpIndirect(target, _) => format!("jmp *{}", fmt(target)),
    }
}

const MACHINE: Machine = Machine {
    // This is rbp.
    frame_pointer: 6,
    thread_offset: |symbol| format!("\t.long {symbol}@dtpoff, 0\n"),
};

impl Code for Program {
    fn emit(&self, filepath: &str) {
        let filename = Path::new(filepath).file_stem().unwrap();
        let mut out =
            format!("\t.file \"{}.c\"\n\t.text\n\n", filename.display());
        write_program(&mut out, self, &MACHINE, |out, func, dwarf| {
            let Function {
                name,
                is_global,
                code,
                operands,
                ..
            } = func;
            write_function(out, name, *is_global, code, dwarf, |op| {
                fmt_op(operands, op)
            });
        });
        finish(out, filepath);
    }
}
