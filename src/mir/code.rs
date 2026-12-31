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

// What's in the code of a function, whichever instructions a target has.

use crate::debug::Line;

#[derive(Debug, PartialEq, Clone)]
pub enum Inst<O> {
    Op(O),
    Label(usize),
    Line(Line),
    Cfi(Cfi),
}

// How a debugger finds the caller of a function, and what its registers were.
// The frame of a function is said to start at what the stack pointer was before it
// was called. Registers have the numbers which DWARF gives them.
#[derive(Debug, PartialEq, Clone)]
pub enum Cfi {
    // The frame is at an offset from a register.
    Frame(u8, i32),
    // An address is kept at the first offset from a register, and the frame is at
    // the second one from that address.
    FrameSaved(u8, i32, u8),
    // A register was saved at an offset from the frame, or from the register which
    // comes second.
    Saved(u8, i32),
    SavedBy(u8, u8, i32),
    // The first register was copied to the second.
    Copied(u8, u8),
    Restored(u8),
    // The end of a function can be in the middle of its code, so what's known is
    // put back afterwards.
    Remember,
    Recall,
}
