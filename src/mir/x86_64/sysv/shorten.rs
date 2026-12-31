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
        Op::Call(..)
        | Op::TailCall(..)
        | Op::Ret(_)
        | Op::Jmp(_)
        | Op::JmpIndirect(..) => Flags::Lost,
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

// Whether the flags at the start of some code are only used to find out if something
// is zero.
fn only_tests_zero(code: &[Inst]) -> bool {
    for inst in code {
        let op = match inst {
            Inst::Label(_) => return true,
            Inst::Op(op) => op,
            _ => continue,
        };
        match (op, flags(op)) {
            (Op::Jcc(cond, _) | Op::Setcc(cond, _) | Op::Cmov(cond, ..), _) => {
                if !matches!(cond, CondCode::Eq | CondCode::NotEq) {
                    return false;
                }
            }
            (_, Flags::Lost) => return true,
            _ => {}
        }
    }
    true
}

// Whether an instruction only compares a register with zero, when what was just done
// to the register has already set the flags for that.
fn is_already_tested(func: &Function, op: &Op, rest: &[Inst]) -> bool {
    let operands = &func.operands;
    let tested = match op {
        Op::Binary(Binary::Cmp, src, dst)
            if operands[*src] == Operand::Imm(0) =>
        {
            *dst
        }
        Op::Binary(Binary::Test, src, dst)
            if operands[*src] == operands[*dst] =>
        {
            *dst
        }
        _ => return false,
    };
    let last = func.code.iter().rev().find_map(|inst| match inst {
        Inst::Label(_) => Some(None),
        Inst::Op(op) => Some(Some(op)),
        _ => None,
    });
    let Some(Some(Op::Binary(last, src, dst))) = last else {
        return false;
    };

    let is_same = register(operands, tested).is_some()
        && register(operands, tested) == register(operands, *dst)
        && operands.size(tested) == operands.size(*dst);
    is_same
        && match last {
            Binary::And | Binary::Or | Binary::Xor => true,
            // These say if there was a carry or an overflow as well.
            Binary::Add | Binary::Sub => only_tests_zero(rest),
            // Shifting by zero leaves the flags alone.
            Binary::Shl | Binary::Shr | Binary::Sar => {
                let bits = operands.size(*dst).max(4) as u64 * 8;
                matches!(operands[*src], Operand::Imm(count)
                    if count & (bits - 1) != 0)
                    && only_tests_zero(rest)
            }
            _ => false,
        }
}

fn zero(operands: &mut Operands, reg: Register) -> Op {
    let low = operands.reg(reg, 4);
    Op::Binary(Binary::Xor, low, low)
}

// Whether an operand is a register, or is found using one.
fn mentions(operands: &Operands, id: OperandId, reg: Register) -> bool {
    match operands[id] {
        Operand::Reg(other) => other == reg,
        Operand::Mem(base, _) => mentions(operands, base, reg),
        Operand::Idx { base, index, .. } => {
            mentions(operands, base, reg) || mentions(operands, index, reg)
        }
        _ => false,
    }
}

// The operands of an instruction which only uses those, and doesn't change the
// flags or only reads them.
fn plain_operands(op: &Op) -> Option<Vec<OperandId>> {
    match op {
        Op::Binary(
            Binary::Mov
            | Binary::MovFp
            | Binary::Movzx
            | Binary::Movsx
            | Binary::Lea,
            src,
            dst,
        )
        | Op::Cmov(_, src, dst) => Some(vec![*src, *dst]),
        Op::Setcc(_, dst) => Some(vec![*dst]),
        _ => None,
    }
}

// The operands of an instruction which sets the flags, and only uses those.
fn flag_setter_operands(op: &Op) -> Option<[OperandId; 2]> {
    match op {
        Op::Binary(
            Binary::Cmp
            | Binary::Test
            | Binary::CmpFp
            | Binary::Add
            | Binary::Sub
            | Binary::And
            | Binary::Or
            | Binary::Xor,
            src,
            dst,
        ) => Some([*src, *dst]),
        _ => None,
    }
}

// Where a register can be set to zero with xor, when that's needed after the flags
// have been set by something which they're still needed from. That's just before
// it, if it doesn't use the register, and nothing in between does either.
fn place_for_zero(
    operands: &Operands,
    done: &[Inst],
    reg: Register,
) -> Option<usize> {
    let uses =
        |ids: &[OperandId]| ids.iter().any(|id| mentions(operands, *id, reg));

    for (pos, inst) in done.iter().enumerate().rev() {
        let Inst::Op(op) = inst else {
            match inst {
                Inst::Label(_) => return None,
                _ => continue,
            }
        };
        if let Some(ids) = flag_setter_operands(op) {
            return (!uses(&ids)).then_some(pos);
        }
        if uses(&plain_operands(op)?) {
            return None;
        }
    }
    None
}

fn register(operands: &Operands, id: OperandId) -> Option<Register> {
    match operands[id] {
        Operand::Reg(reg) => Some(reg),
        _ => None,
    }
}

// Extends small values while loading them, if that's done straight afterwards. This
// is before registers are chosen, so that the two values don't need one each.
pub fn extend_loads(func: &mut Function) {
    let regs = func.registers();
    let mut nr_reads = vec![0; func.pseudos.len()];
    let first = regs.pseudo_node(0);
    for inst in &func.code {
        if let Inst::Op(op) = inst {
            for node in func.op_info(op).reads {
                if node >= first {
                    nr_reads[node - first] += 1;
                }
            }
        }
    }

    let code = std::mem::take(&mut func.code);
    let mut rest = &code[..];
    while let [inst, after @ ..] = rest {
        rest = after;
        let Some((load, dst, loaded)) = after
            .first()
            .and_then(|next| extending_load(&func.operands, inst, next))
        else {
            func.code.push(inst.clone());
            continue;
        };

        rest = &after[1..];
        func.code.push(Inst::Op(load));
        // The value from before it was extended could be needed as well.
        if let Operand::Pseudo(id) = func.operands[loaded]
            && nr_reads[id] > 1
        {
            let place = func.operands[dst].clone();
            let low = func.operands.add(place, func.operands.size(loaded));
            func.code
                .push(Inst::Op(Op::Binary(Binary::Mov, low, loaded)));
        }
    }
}

// A load which does the same as another and an extension after it, with what it sets
// and what the other one set.
fn extending_load(
    operands: &Operands,
    load: &Inst,
    next: &Inst,
) -> Option<(Op, OperandId, OperandId)> {
    let Inst::Op(Op::Binary(Binary::Mov, src, loaded)) = load else {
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

    let is_same = operands[*extended] == operands[*loaded]
        && operands.size(*extended) == operands.size(*src);
    let are_pseudos = [loaded, dst]
        .iter()
        .all(|id| matches!(operands[**id], Operand::Pseudo(_)));
    (is_same && are_pseudos && operands.is_memory(*src)).then_some((
        Op::Binary(*extend, *src, *dst),
        *dst,
        *loaded,
    ))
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
        // Writing the low half of a register clears the rest of it. Nothing needs
        // the rest of a register which holds a value of one or two bytes.
        (Binary::Mov, Operand::Imm(0)) if !uses_flags(rest) => {
            Some(zero(operands, reg))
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

// Clears a register before the flags are set, rather than with a move after, which
// is needed to keep the flags. If that can't be done for a register which setcc then
// writes to, setcc goes first and is extended. Returns whether it did either.
fn zero_early(func: &mut Function, op: &Op, rest: &mut &[Inst]) -> bool {
    let Op::Binary(Binary::Mov, src, dst) = op else {
        return false;
    };
    let Some(reg) = register(&func.operands, *dst) else {
        return false;
    };
    if func.operands[*src] != Operand::Imm(0) || !uses_flags(rest) {
        return false;
    }

    if let Some(pos) = place_for_zero(&func.operands, &func.code, reg) {
        let xor = zero(&mut func.operands, reg);
        func.code.insert(pos, Inst::Op(xor));
        return true;
    }

    let [Inst::Op(Op::Setcc(cond, low)), after @ ..] = *rest else {
        return false;
    };
    if register(&func.operands, *low) != Some(reg)
        || func.operands.size(*dst) < 4
    {
        return false;
    }
    let whole = func.operands.reg(reg, 4);
    func.code.push(Inst::Op(Op::Setcc(*cond, *low)));
    func.code
        .push(Inst::Op(Op::Binary(Binary::Movzx, *low, whole)));
    *rest = after;
    true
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
        if is_already_tested(func, op, rest) || zero_early(func, op, &mut rest)
        {
            continue;
        }
        let shorter = shorten_op(&mut func.operands, op, rest);
        func.code
            .push(Inst::Op(shorter.unwrap_or_else(|| op.clone())));
    }
}

// A load of one or two bytes into a register leaves the rest of it as it was, so it
// has to wait for whatever last wrote the register. Zero extending to 32 bits writes
// all of it instead. Nothing needs the rest of a register holding a small value.
fn load_whole_register(operands: &mut Operands, op: &Op) -> Option<Op> {
    let Op::Binary(Binary::Mov, src, dst) = op else {
        return None;
    };
    let reg = register(operands, *dst)?;
    if operands.size(*dst) > 2 || !operands.is_memory(*src) {
        return None;
    }
    let whole = operands.reg(reg, 4);
    Some(Op::Binary(Binary::Movzx, *src, whole))
}

// Loads small values into whole registers. It has to be known which registers
// everything is in.
pub fn load_whole_registers(objects: &mut [Object]) {
    for object in objects {
        let Object::Function(func) = object else {
            continue;
        };
        for idx in 0..func.code.len() {
            let Inst::Op(op) = &func.code[idx] else {
                continue;
            };
            if let Some(load) = load_whole_register(&mut func.operands, op) {
                func.code[idx] = Inst::Op(load);
            }
        }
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
