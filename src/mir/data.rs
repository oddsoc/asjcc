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

// What a program keeps in memory, which every target has in common.

use crate::abi::abi;
use crate::air::tac::{self, Section, Tac, TacArena, TacId};
use crate::long_double::Format;
use crate::types::{has_pointer, is_array_type, size_of};

#[derive(Debug, Clone, PartialEq)]
pub enum Init {
    // Any kind of number, as the bits it's made of.
    Number { size: usize, bits: u128 },
    String { size: usize, value: Vec<u8> },
    // The address of a symbol, or a capability for it. That depends on the type
    // of what's being initialised, not on what the symbol is.
    Sym { name: String, off: i64, size: usize },
    Label(usize),
    // How far a label is from the start of the table which it's in.
    LabelOffset(usize),
}

impl Init {
    pub fn number(value: &tac::Operand) -> Option<Self> {
        let (size, bits) = match value {
            tac::Operand::Integer { ty, value } => {
                (size_of(ty), *value as u128)
            }
            tac::Operand::Float(value) => (4, value.to_bits() as u128),
            tac::Operand::Double(value) => (8, value.to_bits() as u128),
            tac::Operand::LongDouble(value) => {
                let bits = match abi().long_double_format {
                    Format::Extended => {
                        let (sign_exponent, mantissa) = value.to_extended();
                        (sign_exponent as u128) << 64 | mantissa as u128
                    }
                    Format::Quad => value.to_quad(),
                };
                (16, bits)
            }
            _ => return None,
        };
        Some(Self::Number { size, bits })
    }

    fn new(tac: &TacArena, id: TacId) -> Self {
        let Tac::Object(tac::Object::StaticInit(ty, value)) = &tac[id] else {
            unreachable!()
        };
        let Tac::Operand(value) = &tac[*value] else {
            unreachable!()
        };

        match value {
            tac::Operand::Str(value) => Self::String {
                size: size_of(ty),
                value: value.clone(),
            },
            tac::Operand::SubObject { base, off } => {
                let Tac::Operand(tac::Operand::Sym(_, name)) = &tac[*base]
                else {
                    unreachable!()
                };
                Self::Sym {
                    name: symbol_name(name),
                    off: *off as i64,
                    size: if has_pointer(ty) {
                        abi().pointer_size
                    } else {
                        8
                    },
                }
            }
            _ => Self::number(value).unwrap(),
        }
    }

    pub fn size(&self) -> usize {
        match self {
            Self::Number { size, .. }
            | Self::String { size, .. }
            | Self::Sym { size, .. } => *size,
            Self::Label(_) => 8,
            Self::LabelOffset(_) => 4,
        }
    }

    pub fn is_zero(&self) -> bool {
        match self {
            Self::Number { bits, .. } => *bits == 0,
            Self::String { value, .. } => value.iter().all(|b| *b == 0),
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

impl Data {
    pub fn new(tac: &TacArena, data: &tac::Object) -> Self {
        let tac::Object::Data {
            ty,
            name,
            global,
            section,
            alignment,
            init,
        } = data
        else {
            unreachable!()
        };
        let Tac::Object(tac::Object::StaticInitList(inits)) = &tac[*init]
        else {
            unreachable!()
        };

        let size = size_of(ty);
        let bounds = bounds_alignment(size);
        let preferred = if is_array_type(ty) && size >= 16 {
            16
        } else {
            1
        };
        Self {
            name: symbol_name(name),
            is_global: *global,
            section: *section,
            inits: inits.iter().map(|init| Init::new(tac, *init)).collect(),
            alignment: (*alignment).max(bounds).max(preferred),
            size: size.next_multiple_of(bounds),
        }
    }

    // Something which only the compiler knows about, made of parts which are
    // all the same size.
    pub fn table(name: &str, inits: Vec<Init>) -> Self {
        let alignment = inits[0].size();
        Self {
            name: symbol_name(name),
            is_global: false,
            section: Section::ReadOnly,
            size: alignment * inits.len(),
            inits,
            alignment,
        }
    }
}

#[derive(Debug)]
pub enum Object<F> {
    Function(F),
    Data(Data),
}

// The constants which have to be loaded from memory, and the jump tables.
#[derive(Default)]
pub struct Tables {
    consts: Vec<Init>,
    jumps: Vec<Vec<Init>>,
}

impl Tables {
    // Returns the name of a constant, which is only kept once.
    pub fn add_const(&mut self, value: Init) -> String {
        let idx = self.consts.iter().position(|c| *c == value);
        let idx = idx.unwrap_or_else(|| {
            self.consts.push(value);
            self.consts.len() - 1
        });
        format!(".LC{idx}")
    }

    pub fn add_jumps(&mut self, labels: Vec<Init>) -> String {
        self.jumps.push(labels);
        format!(".LJ{}", self.jumps.len() - 1)
    }

    pub fn into_objects<F>(self) -> impl Iterator<Item = Object<F>> {
        let consts = self.consts.into_iter().enumerate();
        let jumps = self.jumps.into_iter().enumerate();
        consts
            .map(|(idx, init)| Data::table(&format!(".LC{idx}"), vec![init]))
            .chain(
                jumps.map(|(idx, inits)| {
                    Data::table(&format!(".LJ{idx}"), inits)
                }),
            )
            .map(Object::Data)
    }
}

pub fn is_purecap() -> bool {
    abi().pointer_size == 16
}

// Only the linker knows how big something is, which it uses to limit what a
// capability for it can access. It doesn't know about local labels.
pub fn symbol_name(name: &str) -> String {
    match name.strip_prefix(".L") {
        Some(name) if is_purecap() => format!("__asjcc_{name}"),
        _ => name.to_string(),
    }
}

// What the size and address of something has to be a multiple of for the bounds
// of a capability to be exact.
pub fn bounds_alignment(size: usize) -> usize {
    if size < 4096 || !is_purecap() {
        return 1;
    }
    let mut alignment = 8;
    while size.div_ceil(alignment) > 1023 {
        alignment *= 2;
    }
    alignment
}
