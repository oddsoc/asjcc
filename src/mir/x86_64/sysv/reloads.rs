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

// A value which didn't get a register is loaded into one of the registers kept for
// fixup each time it's used. Within a block, the register often still has it from
// the last time, so loading it again is left out. Following that from one block to
// the next was tried, and made SQLite less than 0.3% faster.

use super::mir::Register::*;
use super::mir::*;

// What's in a register: a value from the stack at an offset from rbp, and its size.
type Slot = (i32, usize);

const KEPT: [Register; 4] = [R10, R11, Xmm14, Xmm15];

// What each of the kept registers has, if it's known.
type Holds = [Option<Slot>; KEPT.len()];

fn kept(reg: Register) -> Option<usize> {
    KEPT.iter().position(|kept| *kept == reg)
}

// The spilled value which an instruction loads into one of the registers kept for
// fixup, if that's what it does.
fn reload(func: &Function, op: &Op) -> Option<(usize, Slot)> {
    let Op::Binary(Binary::Mov | Binary::MovFp, src, dst) = op else {
        return None;
    };
    let Operand::Reg(reg) = func.operands[*dst] else {
        return None;
    };
    let Operand::Mem(_, off) = func.operands[*src] else {
        return None;
    };
    let is_spilled =
        func.operands.is_in_frame(*src) && func.spill_slots.contains(&off);
    let idx = kept(reg).filter(|_| is_spilled)?;
    Some((idx, (off, func.operands.size(*src))))
}

// What an instruction could write to, other than what calls change.
fn written(op: &Op) -> Vec<OperandId> {
    match op {
        Op::Binary(Binary::Cmp | Binary::Test | Binary::CmpFp, ..) => vec![],
        Op::Binary(_, _, dst) | Op::Cmov(_, _, dst) | Op::Setcc(_, dst) => {
            vec![*dst]
        }
        Op::Unary(Unary::Push | Unary::Fld | Unary::Fild | Unary::Fldcw, _) => {
            vec![]
        }
        Op::Unary(_, operand) => vec![*operand],
        Op::Locked(_, src, dst) => vec![*src, *dst],
        Op::Fence
        | Op::Cqo(_)
        | Op::Fpu(_)
        | Op::PushBytes(_)
        | Op::PopBytes(_)
        | Op::Jcc(..)
        | Op::Call(..)
        | Op::TailCall(..)
        | Op::Ret(_)
        | Op::Jmp(_)
        | Op::JmpIndirect(..) => vec![],
    }
}

// Forgets what's in the registers which an instruction changes, or which have what
// it changes.
fn forget(func: &Function, op: &Op, holds: &mut Holds) {
    if matches!(
        op,
        Op::Call(..)
            | Op::TailCall(..)
            | Op::Ret(_)
            | Op::Jmp(_)
            | Op::JmpIndirect(..)
    ) {
        *holds = Holds::default();
        return;
    }

    for id in written(op) {
        match func.operands[id] {
            Operand::Reg(reg) => {
                if let Some(idx) = kept(reg) {
                    holds[idx] = None;
                }
            }
            Operand::Mem(_, off) if func.operands.is_in_frame(id) => {
                let end = off + func.operands.size(id) as i32;
                for held in holds.iter_mut() {
                    if held.is_some_and(|(start, size)| {
                        start < end && off < start + size as i32
                    }) {
                        *held = None;
                    }
                }
            }
            _ => {}
        }
    }
}

pub fn reuse_reloads(func: &mut Function) {
    let mut holds = Holds::default();
    let code = std::mem::take(&mut func.code);

    for inst in code {
        match &inst {
            // What's in them depends on where it came from.
            Inst::Label(_) => holds = Holds::default(),
            Inst::Op(op) => {
                if let Some((idx, slot)) = reload(func, op) {
                    if holds[idx] == Some(slot) {
                        continue;
                    }
                    holds[idx] = Some(slot);
                } else {
                    forget(func, op, &mut holds);
                }
            }
            _ => {}
        }
        func.code.push(inst);
    }
}
