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

use crate::long_double::Format;
use crate::mir::abi::Abi;
use crate::types::{TypeRef, pointer_type, void_type};

pub const STACK_ALIGNMENT: usize = 16;

pub struct RiscvAbi {
    pointer_size: usize,
    has_bounded_args: bool,
    has_thread_table: bool,
}

pub static LP64D: RiscvAbi = RiscvAbi {
    pointer_size: 8,
    has_bounded_args: false,
    has_thread_table: false,
};
// Every pointer is a capability.
pub static L64PC128D: RiscvAbi = RiscvAbi {
    pointer_size: 16,
    has_bounded_args: false,
    has_thread_table: false,
};
// The same, other than for arguments on the stack and thread-local variables.
pub static CHERIBSD: RiscvAbi = RiscvAbi {
    pointer_size: 16,
    has_bounded_args: true,
    has_thread_table: true,
};

impl Abi for RiscvAbi {
    fn pointer_size(&self) -> usize {
        self.pointer_size
    }
    fn has_bounded_args(&self) -> bool {
        self.has_bounded_args
    }
    fn has_thread_table(&self) -> bool {
        self.has_thread_table
    }
    fn pointer_alignment(&self) -> usize {
        self.pointer_size
    }
    fn char_size(&self) -> usize {
        1
    }
    fn char_alignment(&self) -> usize {
        1
    }
    fn is_char_signed(&self) -> bool {
        false
    }
    fn short_size(&self) -> usize {
        2
    }
    fn short_alignment(&self) -> usize {
        2
    }
    fn int_size(&self) -> usize {
        4
    }
    fn int_alignment(&self) -> usize {
        4
    }
    fn long_size(&self) -> usize {
        8
    }
    fn long_alignment(&self) -> usize {
        8
    }
    fn long_long_size(&self) -> usize {
        8
    }
    fn long_long_alignment(&self) -> usize {
        8
    }
    fn float_size(&self) -> usize {
        4
    }
    fn float_alignment(&self) -> usize {
        4
    }
    fn double_size(&self) -> usize {
        8
    }
    fn double_alignment(&self) -> usize {
        8
    }
    fn long_double_size(&self) -> usize {
        16
    }
    fn long_double_alignment(&self) -> usize {
        16
    }
    fn long_double_format(&self) -> Format {
        Format::Quad
    }
    fn void_size(&self) -> usize {
        1
    }
    fn void_alignment(&self) -> usize {
        1
    }
    fn function_size(&self) -> usize {
        1
    }
    fn function_alignment(&self) -> usize {
        8
    }
    fn stack_alignment(&self) -> usize {
        STACK_ALIGNMENT
    }

    // This points at the next argument.
    fn va_list_type(&self) -> TypeRef {
        pointer_type(&void_type())
    }
}
