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
use crate::types::TypeRef;
use std::sync::OnceLock;

// These are the same for every target.
pub const INT_SIZE: usize = 4;
pub const LONG_SIZE: usize = 8;
pub const STACK_ALIGNMENT: usize = 16;

pub struct Abi {
    pub pointer_size: usize,
    pub is_char_signed: bool,
    pub long_double_format: Format,
    pub va_list_type: fn() -> TypeRef,
    // Whether functions are given a capability for the arguments on the stack,
    // instead of finding them from the stack pointer.
    pub has_bounded_args: bool,
    // Whether each thread has a table of pointers to its own variables.
    pub has_thread_table: bool,
}

impl Abi {
    // Whether pointers are more than an address.
    pub fn has_capabilities(&self) -> bool {
        self.pointer_size > LONG_SIZE
    }
}

static ABI: OnceLock<&'static Abi> = OnceLock::new();

pub fn set_abi(abi: &'static Abi) {
    ABI.set(abi).ok();
}

pub fn abi() -> &'static Abi {
    ABI.get()
        .expect("ABI not initialized; call abi::set_abi() first")
}
