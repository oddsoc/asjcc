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

// Finds what's on the stack from rsp rather than rbp, so that rbp can hold a value.
//
// Everything is placed as if from rbp until now, which would point at the saved rbp
// just below the return address. Variables are below it, and arguments passed on the
// stack are above the return address. The frame from rsp is instead:
//
//     arguments
//     return address
//     saved registers
//     padding, so that the variables start at a multiple of 16
//     variables
//     what's pushed for a call
//
// so how far each thing is from rsp depends on how much has been pushed, which is
// followed through the code. That's always the same at a label.

use super::fixup::{padding_without_rbp, space_without_rbp};
use super::mir::Register::*;
use super::mir::*;

// How much an instruction moves rsp down by, or None if it writes to rsp in some
// other way, which can't be followed.
pub fn moves_rsp(operands: &Operands, op: &Op) -> Option<i32> {
    match op {
        Op::Unary(Unary::Push, _) => Some(8),
        Op::Unary(Unary::Pop, _) => Some(-8),
        Op::PushBytes(size) => Some(*size as i32),
        Op::PopBytes(size) => Some(-(*size as i32)),
        Op::Binary(op, _, dst)
            if !matches!(op, Binary::Cmp | Binary::Test | Binary::CmpFp)
                && matches!(operands[*dst], Operand::Reg(Rsp)) =>
        {
            None
        }
        _ => Some(0),
    }
}

// The same place, found from rsp, given how far rsp is below the return address.
fn from_rsp(
    func: &mut Function,
    rsp: OperandId,
    id: OperandId,
    pushed: i32,
) -> OperandId {
    // Only what's in the frame is found from it. It isn't a value itself.
    assert!(!func.operands.is_frame(id), "the frame is used as a value");
    if !func.operands.is_in_frame(id) {
        return id;
    }
    // How far below the return address the variables end.
    let above = (func.saved.len() * 8 + padding_without_rbp(func)) as i32;
    let moved = |off: i32| {
        // From rbp, the arguments would have been after the saved rbp and the
        // return address, but there's no saved rbp now.
        if off >= 16 {
            pushed + off - 8
        } else {
            pushed + off - above
        }
    };
    let operand = match func.operands[id] {
        Operand::Mem(_, off) => Operand::Mem(rsp, moved(off)),
        Operand::Idx {
            index, scale, off, ..
        } => Operand::Idx {
            base: rsp,
            index,
            scale,
            off: moved(off),
        },
        _ => unreachable!(),
    };
    let size = func.operands.size(id);
    func.operands.add(operand, size)
}

pub fn find_frame_from_rsp(func: &mut Function) {
    let rsp = func.operands.reg(Rsp, 8);
    // How far below the return address rsp is, which is this much once the start of
    // the function is done, and then changes with what's pushed for calls.
    let body = (func.saved.len() * 8 + space_without_rbp(func)) as i32;
    let mut pushed = 0;

    for idx in 0..func.code.len() {
        let mut op = match &func.code[idx] {
            Inst::Label(_) => {
                pushed = body;
                continue;
            }
            Inst::Op(op) => op.clone(),
            _ => continue,
        };

        // A pop works out where it's writing to after moving rsp.
        let at = if matches!(op, Op::Unary(Unary::Pop, _)) {
            pushed - 8
        } else {
            pushed
        };
        let mut moved = |id: &mut OperandId| *id = from_rsp(func, rsp, *id, at);
        match &mut op {
            Op::Unary(_, a) | Op::Setcc(_, a) => moved(a),
            Op::Binary(_, a, b) | Op::Locked(_, a, b) | Op::Cmov(_, a, b) => {
                moved(a);
                moved(b);
            }
            Op::Call(a, _) | Op::JmpIndirect(a, _) => moved(a),
            _ => {}
        }

        pushed += moves_rsp(&func.operands, &op).expect("rsp can be followed");
        // What's after a return is reached by a jump from the body.
        if matches!(op, Op::Ret(_) | Op::TailCall(..)) {
            pushed = body;
        }
        func.code[idx] = Inst::Op(op);
    }
}
