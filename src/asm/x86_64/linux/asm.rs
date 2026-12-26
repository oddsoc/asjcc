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

use std::fmt::Display;
use std::fmt::Write as FmtWrite;
use std::io::Write;
use std::path::Path;

use crate::air::tac::Section;
use crate::asm::syntax::pad_inst;
use crate::mir::abi::Abi;
use crate::mir::x86_64::sysv::abi::SysvAbi;
use crate::mir::x86_64::sysv::mir::{
    FpuOp, Meta, Mir, MirArena, MirId, MirStage, Object, Op, Operand,
};

fn fmt_inst(
    f: &mut std::fmt::Formatter<'_>,
    args: std::fmt::Arguments<'_>,
) -> std::fmt::Result {
    let mut s = String::new();
    s.write_fmt(args)?;
    write!(f, "{}", pad_inst(&s))
}

struct SizeSuffix(usize);

impl Display for SizeSuffix {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            1 => write!(f, "b"),
            2 => write!(f, "w"),
            4 => write!(f, "l"),
            8 => write!(f, "q"),
            _ => unreachable!(),
        }
    }
}

// The name of a floating point type in a conversion instruction.
struct FpSuffix(usize);

impl Display for FpSuffix {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            4 => write!(f, "ss"),
            8 => write!(f, "sd"),
            _ => unreachable!(),
        }
    }
}

fn operand_size(arena: &MirArena, id: MirId) -> usize {
    match &arena[id] {
        Mir::Operand(_, size) => *size,
        _ => unreachable!(),
    }
}

fn is_init_zero(arena: &MirArena, init: MirId) -> bool {
    match &arena[init] {
        Mir::Object(Object::InitInteger { value, .. }) => *value == 0,
        Mir::Object(Object::InitFloat(v)) => v.to_bits() == 0,
        Mir::Object(Object::InitDouble(v)) => v.to_bits() == 0,
        Mir::Object(Object::InitLongDouble(v)) => {
            v.sign_exponent == 0 && v.mantissa == 0
        }
        Mir::Object(Object::InitString { value, .. }) => {
            value.iter().all(|b| *b == 0)
        }
        _ => false,
    }
}

struct AsmMir<'a> {
    arena: &'a MirArena,
    id: MirId,
}

impl<'a> Display for AsmMir<'a> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let arena = self.arena;
        match &arena[self.id] {
            Mir::Operand(Operand::Imm(val), _) => {
                write!(f, "${}", *val as i64)
            }
            Mir::Operand(Operand::Mem(reg, off), _) => {
                write!(f, "{}({})", off, AsmMir { arena, id: *reg })
            }
            Mir::Operand(Operand::ThreadPointer, _) => write!(f, "%fs:0"),
            Mir::Operand(Operand::ThreadOffset(name), _) => {
                write!(f, "{}@gottpoff(%rip)", name)
            }
            Mir::Operand(Operand::Sym(name, 0), _) => {
                write!(f, "{}(%rip)", name)
            }
            Mir::Operand(Operand::Sym(name, off), _) => {
                write!(f, "{}+{}(%rip)", name, off)
            }
            Mir::Operand(
                Operand::Idx {
                    base,
                    index,
                    scale,
                    off,
                },
                _,
            ) => {
                let base_str = AsmMir { arena, id: *base }.to_string();
                if let Mir::Operand(Operand::Imm(0), _) = &arena[*index] {
                    write!(f, "{}({})", off, base_str)
                } else {
                    let index_str = AsmMir { arena, id: *index }.to_string();
                    write!(f, "{}({}, {}, {})", off, base_str, index_str, scale)
                }
            }
            Mir::Operand(Operand::Reg(reg), size) => {
                write!(f, "{}", reg.name(*size))
            }
            Mir::Meta(Meta::Label(idx)) => write!(f, ".L{}", idx),
            Mir::Op(op) => Self::fmt_op(f, arena, op),
            Mir::Object(Object::Data {
                name,
                global,
                section,
                inits,
                alignment,
                total_size,
            }) => {
                if *global {
                    writeln!(f, "\t.globl {}", name)?;
                }

                let is_thread_local = *section == Section::ThreadLocal;
                if *section == Section::ReadOnly {
                    writeln!(f, "\t.section .rodata")?;
                    writeln!(f, "\t.balign {}", alignment)?;
                    writeln!(f, "{}:", name)?;

                    let mut emitted_bytes = 0usize;
                    for init in inits {
                        emitted_bytes += fmt_init_value(f, arena, *init);
                    }

                    let trailing_zeros = total_size - emitted_bytes;
                    if trailing_zeros > 0 {
                        writeln!(f, "\t.zero {}", trailing_zeros)?;
                    }
                } else if inits.iter().all(|init| is_init_zero(arena, *init)) {
                    if is_thread_local {
                        writeln!(f, "\t.section .tbss,\"awT\",@nobits")?;
                    } else {
                        writeln!(f, "\t.bss")?;
                    }
                    writeln!(f, "\t.balign {}", alignment)?;
                    writeln!(f, "{}:", name)?;
                    writeln!(f, "\t.zero {}", total_size)?;
                } else {
                    if is_thread_local {
                        writeln!(f, "\t.section .tdata,\"awT\",@progbits")?;
                    } else {
                        writeln!(f, "\t.data")?;
                    }
                    writeln!(f, "\t.balign {}", alignment)?;
                    writeln!(f, "{}:", name)?;

                    let last_nonzero = inits
                        .iter()
                        .rposition(|init| !is_init_zero(arena, *init));
                    let emit_up_to = last_nonzero.map(|i| i + 1).unwrap_or(0);
                    let mut emitted_bytes = 0usize;

                    for init in &inits[..emit_up_to] {
                        emitted_bytes += fmt_init_value(f, arena, *init);
                    }

                    let trailing_zeros = total_size - emitted_bytes;
                    if trailing_zeros > 0 {
                        writeln!(f, "\t.zero {}", trailing_zeros)?;
                    }
                }

                Ok(())
            }
            _ => unreachable!(),
        }
    }
}

impl<'a> AsmMir<'a> {
    fn fmt_op(
        f: &mut std::fmt::Formatter<'_>,
        arena: &'a MirArena,
        op: &Op,
    ) -> std::fmt::Result {
        match op {
            // Data movement
            Op::Lea(src, dst, size) => {
                fmt_binary_size(f, arena, "lea", *size, *src, *dst)
            }
            Op::Mov(src, dst, size) => {
                fmt_binary_size(f, arena, "mov", *size, *src, *dst)
            }
            Op::MovFp(src, dst, size) => {
                fmt_binary_fp(f, arena, "movs", *size, *src, *dst)
            }
            Op::Movsx(src, dst, size) => {
                fmt_extend(f, arena, "movs", *src, *dst, *size)
            }
            Op::Movzx(src, dst, size) => {
                fmt_extend(f, arena, "movz", *src, *dst, *size)
            }

            // Unary integer ops
            Op::Neg(dst, size) => fmt_unary_size(f, arena, "neg", *size, *dst),
            Op::Not(dst, size) => fmt_unary_size(f, arena, "not", *size, *dst),

            // Multiplication / division
            Op::Imul(src, dst, size) => {
                fmt_binary_size(f, arena, "imul", *size, *src, *dst)
            }
            Op::MulFp(src, dst, size) => {
                fmt_binary_fp(f, arena, "muls", *size, *src, *dst)
            }
            Op::Idiv(src, size) => {
                fmt_unary_size(f, arena, "idiv", *size, *src)
            }
            Op::Div(src, size) => fmt_unary_size(f, arena, "div", *size, *src),
            Op::DivFp(src, dst, size) => {
                fmt_binary_fp(f, arena, "divs", *size, *src, *dst)
            }

            // Arithmetic
            Op::Add(src, dst, size) => {
                fmt_binary_size(f, arena, "add", *size, *src, *dst)
            }
            Op::AddFp(src, dst, size) => {
                fmt_binary_fp(f, arena, "adds", *size, *src, *dst)
            }
            Op::Sub(src, dst, size) => {
                fmt_binary_size(f, arena, "sub", *size, *src, *dst)
            }
            Op::SubFp(src, dst, size) => {
                fmt_binary_fp(f, arena, "subs", *size, *src, *dst)
            }

            // Bitwise / shifts
            Op::Shl(src, dst, size) => {
                fmt_binary_size(f, arena, "shl", *size, *src, *dst)
            }
            Op::Sar(src, dst, size) => {
                fmt_binary_size(f, arena, "sar", *size, *src, *dst)
            }
            Op::Shr(src, dst, size) => {
                fmt_binary_size(f, arena, "shr", *size, *src, *dst)
            }
            Op::And(src, dst, size) => {
                fmt_binary_size(f, arena, "and", *size, *src, *dst)
            }
            Op::Or(src, dst, size) => {
                fmt_binary_size(f, arena, "or", *size, *src, *dst)
            }
            Op::Xor(src, dst, size) => {
                fmt_binary_size(f, arena, "xor", *size, *src, *dst)
            }
            Op::XorFp(src, dst, size) => {
                fmt_binary_fp(f, arena, "xorp", *size, *src, *dst)
            }

            // Conversion
            Op::CvtFpToInt(src, dst, size) => {
                let from = FpSuffix(operand_size(arena, *src));
                let mnemonic = format!("cvtt{from}2si");
                fmt_binary_size(f, arena, &mnemonic, *size, *src, *dst)
            }
            Op::CvtIntToFp(src, dst, size) => {
                let to = FpSuffix(operand_size(arena, *dst));
                let mnemonic = format!("cvtsi2{to}");
                fmt_binary_size(f, arena, &mnemonic, *size, *src, *dst)
            }
            Op::CvtFpToFp(src, dst) => {
                let from = FpSuffix(operand_size(arena, *src));
                let to = FpSuffix(operand_size(arena, *dst));
                let mnemonic = format!("cvt{from}2{to}");
                fmt_binary(f, arena, &mnemonic, *src, *dst)
            }
            Op::Cqo(size) => {
                if *size == 8 {
                    fmt_inst(f, format_args!("\tcqo"))
                } else {
                    fmt_inst(f, format_args!("\tcdq"))
                }
            }

            // Comparison
            Op::Cmp(src, dst, size) => {
                fmt_binary_size(f, arena, "cmp", *size, *src, *dst)
            }
            Op::CmpFp(src, dst, size) => {
                fmt_binary_fp(f, arena, "ucomis", *size, *src, *dst)
            }

            // Control flow
            Op::Jmp(label) => fmt_inst(
                f,
                format_args!("\tjmp\t{}", AsmMir { arena, id: *label }),
            ),
            Op::JmpIndirect(target, _) => fmt_inst(
                f,
                format_args!("\tjmp\t*{}", AsmMir { arena, id: *target }),
            ),
            Op::Jcc { cond, label } => fmt_inst(
                f,
                format_args!("\tj{} \t{}", cond, AsmMir { arena, id: *label }),
            ),
            Op::Setcc { cond, dst } => fmt_inst(
                f,
                format_args!("\tset{}\t{}", cond, AsmMir { arena, id: *dst }),
            ),
            Op::Call(func, _) => {
                fmt_inst(f, format_args!("\tcall\t"))?;
                match &arena[*func] {
                    Mir::Operand(Operand::Sym(name, _), _) => {
                        write!(f, "{}", name)
                    }
                    _ => write!(f, "*{}", AsmMir { arena, id: *func }),
                }
            }

            // x87
            Op::Fld(src, size) => {
                let suffix = fpu_suffix(*size);
                fmt_unary(f, arena, &format!("fld{suffix}"), *src)
            }
            Op::Fstp(dst, size) => {
                let suffix = fpu_suffix(*size);
                fmt_unary(f, arena, &format!("fstp{suffix}"), *dst)
            }
            Op::Fild(src, size) => {
                let suffix = if *size == 8 { "ll" } else { "l" };
                fmt_unary(f, arena, &format!("fild{suffix}"), *src)
            }
            Op::Fistp(dst, size) => {
                let suffix = if *size == 8 { "ll" } else { "l" };
                fmt_unary(f, arena, &format!("fistp{suffix}"), *dst)
            }
            Op::Fldcw(src) => fmt_unary(f, arena, "fldcw", *src),
            Op::Fnstcw(dst) => fmt_unary(f, arena, "fnstcw", *dst),
            Op::Fpu(op) => {
                // The names of the reversed forms are swapped in this syntax.
                let inst = match op {
                    FpuOp::Add => "\tfaddp",
                    FpuOp::Sub => "\tfsubrp\t%st, %st(1)",
                    FpuOp::Mul => "\tfmulp",
                    FpuOp::Div => "\tfdivrp\t%st, %st(1)",
                    FpuOp::Neg => "\tfchs",
                    FpuOp::Zero => "\tfldz",
                    FpuOp::Cmp => "\tfucomip\t%st(1), %st",
                };
                fmt_inst(f, format_args!("{inst}"))?;
                if *op == FpuOp::Cmp {
                    f.write_char('\n')?;
                    fmt_inst(f, format_args!("\tfstp\t%st(0)"))?;
                }
                Ok(())
            }

            // Stack
            Op::Push(val, size) => {
                fmt_unary_size(f, arena, "push", *size, *val)
            }
            Op::Pop(dst, size) => fmt_unary_size(f, arena, "pop", *size, *dst),
            Op::PushBytes(n) => {
                fmt_inst(f, format_args!("\tsubq\t${}, %rsp", n))
            }
            Op::PopBytes(n) => {
                fmt_inst(f, format_args!("\taddq\t${}, %rsp", n))
            }

            // Return
            Op::Ret(_, is_aligned) => {
                fmt_inst(f, format_args!("\tmovq\t%rbp, %rsp"))?;
                f.write_char('\n')?;
                fmt_inst(f, format_args!("\tpopq\t%rbp"))?;
                f.write_char('\n')?;
                if *is_aligned {
                    fmt_inst(f, format_args!("\tpopq\t%rsp"))?;
                    f.write_char('\n')?;
                }
                fmt_inst(f, format_args!("\tret"))
            }
        }
    }
}

fn fmt_binary_size(
    f: &mut std::fmt::Formatter<'_>,
    arena: &MirArena,
    mnemonic: &str,
    size: usize,
    src: MirId,
    dst: MirId,
) -> std::fmt::Result {
    fmt_inst(
        f,
        format_args!(
            "\t{}{}\t{}, {}",
            mnemonic,
            SizeSuffix(size),
            AsmMir { arena, id: src },
            AsmMir { arena, id: dst }
        ),
    )
}

fn fmt_binary_fp(
    f: &mut std::fmt::Formatter<'_>,
    arena: &MirArena,
    mnemonic: &str,
    size: usize,
    src: MirId,
    dst: MirId,
) -> std::fmt::Result {
    let precision = if size == 4 { "s" } else { "d" };
    fmt_binary(f, arena, &format!("{mnemonic}{precision}"), src, dst)
}

fn fmt_binary(
    f: &mut std::fmt::Formatter<'_>,
    arena: &MirArena,
    mnemonic: &str,
    src: MirId,
    dst: MirId,
) -> std::fmt::Result {
    fmt_inst(
        f,
        format_args!(
            "\t{}\t{}, {}",
            mnemonic,
            AsmMir { arena, id: src },
            AsmMir { arena, id: dst }
        ),
    )
}

fn fpu_suffix(size: usize) -> &'static str {
    match size {
        4 => "s",
        8 => "l",
        16 => "t",
        _ => unreachable!(),
    }
}

fn fmt_unary(
    f: &mut std::fmt::Formatter<'_>,
    arena: &MirArena,
    mnemonic: &str,
    op: MirId,
) -> std::fmt::Result {
    fmt_inst(
        f,
        format_args!("\t{}\t{}", mnemonic, AsmMir { arena, id: op }),
    )
}

fn fmt_unary_size(
    f: &mut std::fmt::Formatter<'_>,
    arena: &MirArena,
    mnemonic: &str,
    size: usize,
    op: MirId,
) -> std::fmt::Result {
    fmt_inst(
        f,
        format_args!(
            "\t{}{}\t{}",
            mnemonic,
            SizeSuffix(size),
            AsmMir { arena, id: op }
        ),
    )
}

fn fmt_extend(
    f: &mut std::fmt::Formatter<'_>,
    arena: &MirArena,
    mnemonic: &str,
    src: MirId,
    dst: MirId,
    dst_size: usize,
) -> std::fmt::Result {
    let src_size = operand_size(arena, src);
    let src_suffix = match src_size {
        1 => "b",
        2 => "w",
        4 => "l",
        _ => unreachable!(),
    };
    fmt_inst(
        f,
        format_args!(
            "\t{}{}{}\t{}, {}",
            mnemonic,
            src_suffix,
            SizeSuffix(dst_size),
            AsmMir { arena, id: src },
            AsmMir { arena, id: dst }
        ),
    )
}

fn escape_ascii(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        match b {
            b'"' | b'\\' => {
                out.push('\\');
                out.push(b as char);
            }
            0x20..=0x7E => out.push(b as char),
            _ => write!(out, "\\{:03o}", b).unwrap(),
        }
    }
    out
}

fn fmt_init_value(
    f: &mut std::fmt::Formatter<'_>,
    arena: &MirArena,
    init: MirId,
) -> usize {
    match &arena[init] {
        Mir::Object(Object::InitFloat(value)) => {
            writeln!(f, "\t.long 0x{:08x}", value.to_bits()).unwrap();
            4
        }
        Mir::Object(Object::InitDouble(value)) => {
            writeln!(f, "\t.quad 0x{:016x}", value.to_bits()).unwrap();
            8
        }
        Mir::Object(Object::InitLongDouble(value)) => {
            writeln!(f, "\t.quad 0x{:016x}", value.mantissa).unwrap();
            writeln!(f, "\t.value 0x{:04x}", value.sign_exponent).unwrap();
            writeln!(f, "\t.zero 6").unwrap();
            16
        }
        Mir::Object(Object::InitInteger { size, value }) => {
            match size {
                1 => {
                    writeln!(f, "\t.byte {}", *value as u8).unwrap();
                }
                2 => {
                    writeln!(f, "\t.value {}", *value as u16).unwrap();
                }
                4 => {
                    writeln!(f, "\t.long {}", *value as u32).unwrap();
                }
                8 => {
                    writeln!(f, "\t.quad {}", *value).unwrap();
                }
                _ => {
                    assert!(*value == 0);
                    writeln!(f, "\t.zero {}", size).unwrap();
                }
            }
            *size
        }
        Mir::Object(Object::InitString { size, value }) => {
            writeln!(f, "\t.ascii \"{}\"", escape_ascii(value)).unwrap();
            if *size > value.len() {
                writeln!(f, "\t.zero {}", size - value.len()).unwrap();
            }
            *size
        }
        Mir::Object(Object::InitLabel(label)) => {
            writeln!(f, "\t.quad {}", AsmMir { arena, id: *label }).unwrap();
            8
        }
        Mir::Object(Object::InitSym(name, off)) => {
            if *off == 0 {
                writeln!(f, "\t.quad {}", name).unwrap();
            } else {
                writeln!(f, "\t.quad {}{:+}", name, off).unwrap();
            }
            8
        }
        _ => unreachable!(),
    }
}

fn emit_op(file: &mut std::fs::File, arena: &MirArena, instr: MirId) {
    match &arena[instr] {
        Mir::Meta(Meta::Label(idx)) => {
            writeln!(file, ".L{}:", idx).unwrap();
        }
        Mir::Op(_) | Mir::Operand(..) => {
            writeln!(file, "{}", AsmMir { arena, id: instr }).unwrap();
        }
        Mir::Object(Object::Data { .. }) => {
            writeln!(file, "{}", AsmMir { arena, id: instr }).unwrap();
            writeln!(file).unwrap();
        }
        _ => {
            println!("Cannot emit {:?}", instr);
            unreachable!();
        }
    }
}

pub fn emit(filepath: &str, stage: &MirStage) {
    let mut file = std::fs::File::create(filepath).unwrap();
    let path = Path::new(filepath);
    let filename = path.file_stem().unwrap().to_str().unwrap();

    writeln!(file, "\t.file \"{}.c\"", filename).unwrap();
    writeln!(file, "\t.text\n").unwrap();

    for instr in &stage.mir.top_level {
        match &stage.mir[*instr] {
            Mir::Object(Object::Function {
                name,
                global,
                stack,
                alignment,
                mir,
                ..
            }) => {
                writeln!(file, "\t.text").unwrap();
                if *global {
                    writeln!(file, "\t.globl {}", name).unwrap();
                }
                writeln!(file, "\t.type {}, @function", name).unwrap();
                writeln!(file, "{}:", name).unwrap();

                // The frame starts at a multiple of the alignment, with what
                // rsp was above the saved rbp.
                if *alignment > SysvAbi.stack_alignment() {
                    for inst in [
                        "\tmovq\t%rsp, %r10",
                        &format!("\tandq\t$-{}, %rsp", alignment),
                        &format!("\tsubq\t${}, %rsp", alignment - 16),
                        "\tpushq\t%r10",
                    ] {
                        writeln!(file, "{}", pad_inst(inst)).unwrap();
                    }
                }
                writeln!(file, "{}", pad_inst("\tpushq\t%rbp")).unwrap();
                writeln!(file, "{}", pad_inst("\tmovq\t%rsp, %rbp")).unwrap();
                writeln!(
                    file,
                    "{}",
                    pad_inst(&format!("\tsubq\t${}, %rsp", stack))
                )
                .unwrap();

                for instr in mir {
                    emit_op(&mut file, &stage.mir, *instr);
                }

                writeln!(file).unwrap();
            }
            _ => {
                emit_op(&mut file, &stage.mir, *instr);
            }
        }
    }

    writeln!(file, "\t.ident\t\"asjcc 0.1.0\"").unwrap();
    writeln!(file, "\t.section .note.GNU-stack,\"\",@progbits").unwrap();
}
