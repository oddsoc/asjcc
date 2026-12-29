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

use super::mir::*;

// What an instruction does with the flags.
#[derive(PartialEq)]
enum Flags {
    Kept,
    Read,
    Lost,
}

fn flags(op: &Op) -> Flags {
    match op {
        Op::Jcc(..) | Op::Setcc(..) | Op::Cmov(..) => Flags::Read,
        // Shifting by zero keeps them.
        Op::Binary(Binary::Shl | Binary::Shr | Binary::Sar, ..) => Flags::Kept,
        Op::Binary(
            Binary::Add
            | Binary::Sub
            | Binary::Imul
            | Binary::And
            | Binary::Or
            | Binary::Xor
            | Binary::Cmp
            | Binary::Test
            | Binary::CmpFp,
            ..,
        ) => Flags::Lost,
        // Nothing uses the flags from before one of these.
        Op::Call(..) | Op::Ret(_) | Op::Jmp(_) | Op::JmpIndirect(..) => {
            Flags::Lost
        }
        _ => Flags::Kept,
    }
}

// Whether the flags at the start of some code are used by any of it. They never
// are after a label.
fn uses_flags(code: &[Inst]) -> bool {
    for inst in code {
        match inst {
            Inst::Label(_) => return false,
            Inst::Op(op) => match flags(op) {
                Flags::Kept => {}
                Flags::Read => return true,
                Flags::Lost => return false,
            },
            _ => {}
        }
    }
    false
}

fn register(operands: &Operands, id: OperandId) -> Option<Register> {
    match operands[id] {
        Operand::Reg(reg) => Some(reg),
        _ => None,
    }
}

// Extends a value while loading it, if that's done straight afterwards to the
// register it was loaded into.
fn load_and_extend(operands: &Operands, op: &Op, next: &Inst) -> Option<Op> {
    let Op::Binary(Binary::Mov, src, loaded) = op else {
        return None;
    };
    let Inst::Op(Op::Binary(
        extend @ (Binary::Movzx | Binary::Movsx),
        extended,
        dst,
    )) = next
    else {
        return None;
    };

    let reg = register(operands, *loaded)?;
    let is_same = register(operands, *extended) == Some(reg)
        && register(operands, *dst) == Some(reg)
        && operands.size(*extended) == operands.size(*src);
    (is_same && operands.is_memory(*src))
        .then_some(Op::Binary(*extend, *src, *dst))
}

// Finds something shorter which does the same as an instruction.
fn shorten_op(operands: &mut Operands, op: &Op, rest: &[Inst]) -> Option<Op> {
    let Op::Binary(op, src, dst) = op else {
        return None;
    };
    let reg = register(operands, *dst)?;
    let size = operands.size(*dst);

    match (op, &operands[*src]) {
        (Binary::Cmp, Operand::Imm(0)) => {
            Some(Op::Binary(Binary::Test, *dst, *dst))
        }
        // Writing the low half of a register clears the rest of it.
        (Binary::Mov, Operand::Imm(0)) if size >= 4 && !uses_flags(rest) => {
            let low = operands.reg(reg, 4);
            Some(Op::Binary(Binary::Xor, low, low))
        }
        (Binary::Mov, Operand::Imm(value)) if size == 8 => {
            let value = u32::try_from(*value).ok()?;
            let low = operands.reg(reg, 4);
            let src = operands.imm(value as u64, 4);
            Some(Op::Binary(Binary::Mov, src, low))
        }
        (Binary::Movzx, _) if size == 8 => {
            let low = operands.reg(reg, 4);
            Some(Op::Binary(Binary::Movzx, *src, low))
        }
        _ => None,
    }
}

fn shorten_function(func: &mut Function) {
    let code = std::mem::take(&mut func.code);
    let mut rest = &code[..];

    while let [inst, after @ ..] = rest {
        rest = after;
        let Inst::Op(op) = inst else {
            func.code.push(inst.clone());
            continue;
        };

        let extended = rest
            .first()
            .and_then(|next| load_and_extend(&func.operands, op, next));
        if extended.is_some() {
            rest = &rest[1..];
        }
        let op = extended.as_ref().unwrap_or(op);
        let shorter = shorten_op(&mut func.operands, op, rest);
        func.code
            .push(Inst::Op(shorter.unwrap_or_else(|| op.clone())));
    }
}

// Uses shorter instructions which do the same thing, where there are any. It has to
// be known which registers everything is in.
pub fn shorten(objects: &mut [Object]) {
    for object in objects {
        if let Object::Function(func) = object {
            shorten_function(func);
        }
    }
}
