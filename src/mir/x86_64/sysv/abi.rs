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
use crate::types::{
    TypeRef, array_type, int_type, pointer_type, struct_type_with, void_type,
};

// Where the next argument of a variadic function is. The first two members are
// offsets into where its register arguments were saved.
fn new_va_list_type() -> TypeRef {
    let ptr = pointer_type(&void_type());
    let members = vec![
        ("gp_offset".to_string(), int_type(false)),
        ("fp_offset".to_string(), int_type(false)),
        ("overflow_arg_area".to_string(), ptr.clone()),
        ("reg_save_area".to_string(), ptr),
    ];

    array_type(&struct_type_with("__va_list_tag", members), 1)
}

thread_local! {
    // A struct is only equal to itself, so there can only be one of these.
    static VA_LIST: TypeRef = new_va_list_type();
}

pub static SYSV: Abi = Abi {
    pointer_size: 8,
    is_char_signed: true,
    long_double_format: Format::Extended,
    va_list_type: || VA_LIST.with(|ty| ty.clone()),
    has_bounded_args: false,
    has_thread_table: false,
};
