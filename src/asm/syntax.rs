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
use std::fmt::Write;

use crate::air::Section;
use crate::asm::dwarf::{Dwarf, FunctionCode, Machine, fmt_cfi};
use crate::debug::Line;
use crate::mir::code::Inst;
use crate::mir::data::{Data, Init, Object, Program};

const OPERAND_COL: usize = 8;

// Writes instructions, one on each line, with their operands lined up.
fn write_insts(out: &mut String, text: &str) {
    for line in text.lines() {
        match line.split_once(' ') {
            Some((name, operands)) => {
                let pad = OPERAND_COL.saturating_sub(name.len()).max(1);
                writeln!(out, "\t{name}{:pad$}{operands}", "").unwrap();
            }
            None => writeln!(out, "\t{line}").unwrap(),
        }
    }
}

// Some assemblers need quotes around a symbol which isn't ASCII.
pub fn symbol_name(name: &str) -> Cow<'_, str> {
    if name.is_ascii() {
        name.into()
    } else {
        format!("\"{name}\"").into()
    }
}

pub fn fmt_symbol(name: &str, off: i64) -> String {
    let name = symbol_name(name);
    if off == 0 {
        name.to_string()
    } else {
        format!("{name}{off:+}")
    }
}

pub fn fp_suffix(size: usize) -> &'static str {
    if size == 4 { "s" } else { "d" }
}

pub fn escape_ascii(bytes: &[u8]) -> String {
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

fn write_init(out: &mut String, init: &Init, table: &str) {
    match init {
        Init::Number { size, bits } => match size {
            1 => writeln!(out, "\t.byte {}", *bits as u8),
            2 => writeln!(out, "\t.short {}", *bits as u16),
            4 => writeln!(out, "\t.long {}", *bits as u32),
            8 => writeln!(out, "\t.quad {bits}"),
            16 if *bits != 0 => {
                writeln!(out, "\t.quad {}, {}", *bits as u64, bits >> 64)
            }
            _ => {
                assert!(*bits == 0);
                writeln!(out, "\t.zero {size}")
            }
        },
        Init::String { size, value } => {
            writeln!(out, "\t.ascii \"{}\"", escape_ascii(value)).unwrap();
            if *size > value.len() {
                writeln!(out, "\t.zero {}", size - value.len()).unwrap();
            }
            Ok(())
        }
        Init::Sym { name, off, size } => {
            let directive = if *size == 16 { "chericap" } else { "quad" };
            writeln!(out, "\t.{directive} {}", fmt_symbol(name, *off))
        }
        Init::Label(label) => writeln!(out, "\t.quad .L{label}"),
        Init::LabelOffset(label) => {
            writeln!(out, "\t.long .L{label} - {table}")
        }
    }
    .unwrap();
}

fn write_data(out: &mut String, data: &Data) {
    let Data {
        name, inits, size, ..
    } = data;
    // What's left out is zero.
    let nr_set = inits
        .iter()
        .rposition(|init| !init.is_zero())
        .map_or(0, |idx| idx + 1);
    let has_capability = inits
        .iter()
        .any(|init| matches!(init, Init::Sym { size: 16, .. }));
    let (section, nr_inits) = match data.section {
        // These aren't set until the program starts.
        Section::ReadOnly if has_capability => {
            (".section .data.rel.ro,\"aw\",@progbits", inits.len())
        }
        Section::ReadOnly => (".section .rodata", inits.len()),
        Section::ThreadLocal if nr_set == 0 => {
            (".section .tbss,\"awT\",@nobits", 0)
        }
        Section::ThreadLocal => (".section .tdata,\"awT\",@progbits", nr_set),
        Section::Data if nr_set == 0 => (".bss", 0),
        Section::Data => (".data", nr_set),
    };

    writeln!(out, "\t{section}").unwrap();
    let symbol = symbol_name(name);
    if data.is_global {
        writeln!(out, "\t.globl {symbol}").unwrap();
    }
    if !name.starts_with(".L") {
        writeln!(out, "\t.type {symbol}, @object").unwrap();
        writeln!(out, "\t.size {symbol}, {size}").unwrap();
    }
    writeln!(out, "\t.balign {}", data.alignment).unwrap();
    writeln!(out, "{symbol}:").unwrap();
    let mut written = 0;
    for init in &inits[..nr_inits] {
        write_init(out, init, name);
        written += init.size();
    }
    if written < *size {
        writeln!(out, "\t.zero {}", size - written).unwrap();
    }
}

// Writes the body of a function. If there's debug information, it says which
// lines that came from.
fn write_code<O>(
    out: &mut String,
    code: &[Inst<O>],
    mut debug: Option<&mut FunctionCode>,
    fmt_op: impl Fn(&O) -> String,
) {
    let mut write_line = |out: &mut String, line: &Line| {
        if let Some(debug) = &mut debug {
            out.push_str(&debug.line(line));
        }
    };
    // This is left until there's an instruction, so that each address is only
    // given one line.
    let mut next: Option<Line> = None;

    for inst in code {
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
                write_insts(out, &fmt_op(op));
            }
            Inst::Cfi(cfi) => writeln!(out, "\t{}", fmt_cfi(cfi)).unwrap(),
        }
    }
}

pub fn write_function<O>(
    out: &mut String,
    name: &str,
    is_global: bool,
    code: &[Inst<O>],
    dwarf: Option<&mut Dwarf>,
    fmt_op: impl Fn(&O) -> String,
) {
    let symbol = symbol_name(name);
    writeln!(out, "\t.text").unwrap();
    if is_global {
        writeln!(out, "\t.globl {symbol}").unwrap();
    }
    writeln!(out, "\t.type {symbol}, @function").unwrap();
    writeln!(out, "{symbol}:").unwrap();
    match dwarf.and_then(|dwarf| dwarf.function(name)) {
        Some(debug) => {
            out.push_str("\t.cfi_startproc\n");
            out.push_str(&debug.start());
            write_code(out, code, Some(debug), fmt_op);
            out.push_str(&debug.end());
            out.push_str("\t.cfi_endproc\n");
        }
        None => write_code(out, code, None, fmt_op),
    }
    writeln!(out, "\t.size {symbol}, .-{symbol}").unwrap();
}

// Writes everything in a program, and what a debugger needs if that was asked for.
pub fn write_program<F>(
    out: &mut String,
    program: &Program<F>,
    machine: &Machine,
    write_function: impl Fn(&mut String, &F, Option<&mut Dwarf>),
) {
    let mut dwarf =
        program.debug.as_ref().map(|info| Dwarf::new(info, machine));
    if let Some(dwarf) = &dwarf {
        out.push_str(&dwarf.start());
    }

    for object in &program.objects {
        match object {
            Object::Function(func) => write_function(out, func, dwarf.as_mut()),
            Object::Data(data) => write_data(out, data),
        }
        out.push('\n');
    }

    if let Some(dwarf) = dwarf {
        out.push_str(&dwarf.finish());
    }
}

// Adds what goes at the end of every file, and saves it.
pub fn finish(mut out: String, filepath: &str) {
    out.push_str("\t.ident \"asjcc 0.1.0\"\n");
    out.push_str("\t.section .note.GNU-stack,\"\",@progbits\n");
    std::fs::write(filepath, out).unwrap();
}
