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
use crate::mir::data::{Data, Init, Object};

const OPERAND_COL: usize = 8;

// Writes instructions, one on each line, with their operands lined up.
pub fn write_insts(out: &mut String, text: &str) {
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

pub fn write_function(
    out: &mut String,
    name: &str,
    is_global: bool,
    write_body: impl FnOnce(&mut String),
) {
    let symbol = symbol_name(name);
    writeln!(out, "\t.text").unwrap();
    if is_global {
        writeln!(out, "\t.globl {symbol}").unwrap();
    }
    writeln!(out, "\t.type {symbol}, @function").unwrap();
    writeln!(out, "{symbol}:").unwrap();
    write_body(out);
    writeln!(out, "\t.size {symbol}, .-{symbol}").unwrap();
}

pub fn write_objects<F>(
    out: &mut String,
    objects: &[Object<F>],
    mut write_function: impl FnMut(&mut String, &F),
) {
    for object in objects {
        match object {
            Object::Function(func) => write_function(out, func),
            Object::Data(data) => write_data(out, data),
        }
        out.push('\n');
    }
}

// Adds what goes at the end of every file, and saves it.
pub fn finish(mut out: String, filepath: &str) {
    out.push_str("\t.ident \"asjcc 0.1.0\"\n");
    out.push_str("\t.section .note.GNU-stack,\"\",@progbits\n");
    std::fs::write(filepath, out).unwrap();
}
