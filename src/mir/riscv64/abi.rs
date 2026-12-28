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

use crate::abi::Abi;
use crate::long_double::Format;
use crate::types::{pointer_type, void_type};

pub static LP64D: Abi = Abi {
    pointer_size: 8,
    is_char_signed: false,
    long_double_format: Format::Quad,
    // This points at the next argument.
    va_list_type: || pointer_type(&void_type()),
    has_bounded_args: false,
    has_thread_table: false,
};
// Every pointer is a capability.
pub static L64PC128D: Abi = Abi {
    pointer_size: 16,
    ..LP64D
};
// The same, other than for arguments on the stack and thread-local variables.
pub static CHERIBSD: Abi = Abi {
    has_bounded_args: true,
    has_thread_table: true,
    ..L64PC128D
};
