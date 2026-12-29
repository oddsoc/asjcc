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
use std::path::Path;

use super::dwarf::{Dwarf, FunctionCode, fmt_cfi};
use crate::asm::syntax::{fmt_symbol, symbol_name, write_data, write_insts};
use crate::debug::Line;
use crate::mir::data::Object;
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

fn fp_suffix(size: usize) -> &'static str {
    if size == 4 { "s" } else { "d" }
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
        Operand::ThreadPointer => "%fs:0".to_string(),
        Operand::ThreadOffset(name) => {
            format!("{}@gottpoff(%rip)", symbol_name(name))
        }
        Operand::Pseudo(_) => unreachable!(),
    }
}

fn unary_name(op: Unary, size: usize) -> String {
    let (name, suffix) = match op {
        Unary::Not => ("not", int_suffix(size)),
        Unary::Neg => ("neg", int_suffix(size)),
        Unary::Idiv => ("idiv", int_suffix(size)),
        Unary::Div => ("div", int_suffix(size)),
        Unary::ImulHigh => ("imul", int_suffix(size)),
        Unary::MulHigh => ("mul", int_suffix(size)),
        Unary::Push => ("push", int_suffix(size)),
        Unary::Pop => ("pop", int_suffix(size)),
        Unary::Fld if size == 16 => ("fld", "t"),
        Unary::Fld => ("fld", if size == 4 { "s" } else { "l" }),
        Unary::Fstp if size == 16 => ("fstp", "t"),
        Unary::Fstp => ("fstp", if size == 4 { "s" } else { "l" }),
        Unary::Fild => ("fild", if size == 4 { "l" } else { "ll" }),
        Unary::Fistp => ("fistp", if size == 4 { "l" } else { "ll" }),
        Unary::Fldcw => ("fldcw", ""),
        Unary::Fnstcw => ("fnstcw", ""),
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
        Op::Ret(_) => "ret".to_string(),
        Op::PushBytes(size) => format!("subq ${size}, %rsp"),
        Op::PopBytes(size) => format!("addq ${size}, %rsp"),
        Op::Jmp(label) => format!("jmp .L{label}"),
        Op::Jcc(cond, label) => format!("j{cond} .L{label}"),
        Op::JmpIndirect(target, _) => format!("jmp *{}", fmt(target)),
    }
}

// Writes the body of a function. If there's debug information, it says which
// lines that came from.
fn write_code(
    out: &mut String,
    func: &Function,
    mut debug: Option<&mut FunctionCode>,
) {
    let mut write_line = |out: &mut String, line: &Line| {
        if let Some(debug) = &mut debug {
            out.push_str(&debug.line(line));
        }
    };
    // This is left until there's an instruction, so that each address is only
    // given one line.
    let mut next: Option<Line> = None;

    for inst in &func.code {
        match inst {
            Inst::Line(line) => {
                let is_body_start = line.is_body_start
                    || next.is_some_and(|line| line.is_body_start);
                next = Some(Line {
                    is_body_start,
                    ..*line
                });
            }
            Inst::Label(label) => {
                // Stopping at the start of the function shouldn't also stop each
                // time round a loop which it begins with.
                if let Some(line) = &mut next
                    && line.is_body_start
                {
                    write_line(out, line);
                    out.push_str("\tnop\n");
                    line.is_body_start = false;
                }
                writeln!(out, ".L{label}:").unwrap();
            }
            Inst::Op(op) => {
                if let Some(line) = next.take() {
                    write_line(out, &line);
                }
                write_insts(out, &fmt_op(&func.operands, op));
            }
            Inst::Cfi(cfi) => writeln!(out, "\t{}", fmt_cfi(cfi)).unwrap(),
        }
    }
}

fn write_function(
    out: &mut String,
    func: &Function,
    dwarf: Option<&mut Dwarf>,
) {
    let name = &func.name;
    let symbol = symbol_name(name);
    writeln!(out, "\t.text").unwrap();
    if func.is_global {
        writeln!(out, "\t.globl {symbol}").unwrap();
    }
    writeln!(out, "\t.type {symbol}, @function").unwrap();
    writeln!(out, "{symbol}:").unwrap();
    if let Some(debug) = dwarf.and_then(|dwarf| dwarf.function(name)) {
        writeln!(out, "\t.cfi_startproc").unwrap();
        out.push_str(&debug.start());
        write_code(out, func, Some(debug));
        out.push_str(&debug.end());
        writeln!(out, "\t.cfi_endproc").unwrap();
    } else {
        write_code(out, func, None);
    }
    writeln!(out, "\t.size {symbol}, .-{symbol}").unwrap();
}

impl Code for Program {
    fn emit(&self, filepath: &str) {
        let filename = Path::new(filepath).file_stem().unwrap();
        let mut out =
            format!("\t.file \"{}.c\"\n\t.text\n\n", filename.display());
        let mut dwarf = self.debug.as_ref().map(Dwarf::new);
        if let Some(dwarf) = &dwarf {
            out.push_str(&dwarf.start());
        }

        for object in &self.objects {
            match object {
                Object::Function(func) => {
                    write_function(&mut out, func, dwarf.as_mut())
                }
                Object::Data(data) => write_data(&mut out, data),
            }
            out.push('\n');
        }

        if let Some(dwarf) = dwarf {
            out.push_str(&dwarf.finish());
        }
        out.push_str("\t.ident\t\"asjcc 0.1.0\"\n");
        out.push_str("\t.section .note.GNU-stack,\"\",@progbits\n");
        std::fs::write(filepath, out).unwrap();
    }
}
