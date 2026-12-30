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

use std::collections::HashMap;

use super::mir::Register::*;
use super::mir::*;
use crate::flow::Flow;
use crate::mir::regalloc::{self, Location, NodeId, OpInfo, Registers};

const REGISTERS: Registers<Register> = Registers {
    int: &[Rax, Rcx, Rdx, Rdi, Rsi, R8, R9, Rbx, R12, R13, R14, R15],
    fp: &[
        Xmm0, Xmm1, Xmm2, Xmm3, Xmm4, Xmm5, Xmm6, Xmm7, Xmm8, Xmm9, Xmm10,
        Xmm11, Xmm12, Xmm13,
    ],
    is_callee_saved: |reg| matches!(reg, Rbx | R12 | R13 | R14 | R15),
};

impl Function {
    fn node(&self, operand: OperandId) -> Option<NodeId> {
        match self.operands[operand] {
            Operand::Reg(reg) => REGISTERS.node(reg),
            Operand::Pseudo(id) => Some(REGISTERS.pseudo_node(id)),
            _ => None,
        }
    }

    // The registers used for an address are read even when writing to it.
    fn address(&self, operand: OperandId, info: &mut OpInfo) {
        let (base, index) = match self.operands[operand] {
            Operand::Mem(base, _) => (base, None),
            Operand::Idx { base, index, .. } => (base, Some(index)),
            _ => return,
        };
        info.reads.extend(self.node(base));
        info.reads.extend(index.and_then(|index| self.node(index)));
    }

    fn read(&self, operand: OperandId, info: &mut OpInfo) {
        info.reads.extend(self.node(operand));
        self.address(operand, info);
    }

    fn write(&self, operand: OperandId, info: &mut OpInfo) {
        info.writes.extend(self.node(operand));
        self.address(operand, info);
    }

    fn op_info(&self, op: &Op) -> OpInfo {
        let mut info = OpInfo::default();
        match op {
            // The result is zero whatever it was before.
            Op::Binary(Binary::Xor | Binary::XorFp, src, dst) if src == dst => {
                self.write(*dst, &mut info);
            }
            Op::Binary(op, src, dst) => {
                self.read(*src, &mut info);
                let is_move = matches!(
                    op,
                    Binary::Mov
                        | Binary::MovFp
                        | Binary::Lea
                        | Binary::Movsx
                        | Binary::Movzx
                        | Binary::CvtFpToInt
                        | Binary::CvtFpToFp
                        | Binary::CvtIntToFp
                );
                if !is_move {
                    self.read(*dst, &mut info);
                }
                if !matches!(op, Binary::Cmp | Binary::Test | Binary::CmpFp) {
                    self.write(*dst, &mut info);
                }
                if matches!(op, Binary::Mov | Binary::MovFp) {
                    info.copy = self.node(*src).zip(self.node(*dst));
                }
            }
            Op::Unary(op, operand) => match op {
                Unary::Not | Unary::Neg => {
                    self.read(*operand, &mut info);
                    self.write(*operand, &mut info);
                }
                Unary::Idiv | Unary::Div => {
                    self.read(*operand, &mut info);
                    info.reads.extend(REGISTERS.nodes(&[Rax, Rdx]));
                    info.writes.extend(REGISTERS.nodes(&[Rax, Rdx]));
                }
                Unary::ImulHigh | Unary::MulHigh => {
                    self.read(*operand, &mut info);
                    info.reads.extend(REGISTERS.nodes(&[Rax]));
                    info.writes.extend(REGISTERS.nodes(&[Rax, Rdx]));
                }
                Unary::Push | Unary::Fld | Unary::Fild | Unary::Fldcw => {
                    self.read(*operand, &mut info)
                }
                Unary::Pop | Unary::Fstp | Unary::Fistp | Unary::Fnstcw => {
                    self.write(*operand, &mut info)
                }
            },
            Op::Locked(op, src, dst) => {
                self.read(*src, &mut info);
                self.read(*dst, &mut info);
                if *op == Locked::CompareExchange {
                    info.reads.extend(REGISTERS.nodes(&[Rax]));
                    info.writes.extend(REGISTERS.nodes(&[Rax]));
                } else {
                    self.write(*src, &mut info);
                }
            }
            Op::Setcc(_, dst) => {
                // Only one byte is written, the rest is left as it was.
                let is_whole = matches!(self.operands[*dst],
                    Operand::Pseudo(id) if self.pseudos[id].size == 1);
                if !is_whole {
                    self.read(*dst, &mut info);
                }
                self.write(*dst, &mut info);
            }
            Op::Cmov(_, src, dst) => {
                self.read(*src, &mut info);
                self.read(*dst, &mut info);
                self.write(*dst, &mut info);
            }
            Op::Cqo(_) => {
                info.reads.extend(REGISTERS.nodes(&[Rax]));
                info.writes.extend(REGISTERS.nodes(&[Rdx]));
            }
            Op::Call(func, args) => {
                info.reads = REGISTERS.nodes(args);
                self.read(*func, &mut info);
                info.writes = REGISTERS.lost_by_call();
            }
            Op::JmpIndirect(target, _) => self.read(*target, &mut info),
            Op::Ret(results) => info.reads = REGISTERS.nodes(results),
            Op::PushBytes(_)
            | Op::PopBytes(_)
            | Op::Fence
            | Op::Jmp(_)
            | Op::Jcc(..)
            | Op::Fpu(_) => {}
        }

        info
    }
}

// Chooses where to keep each pseudo register, making room on the stack for any
// which need it, and finds the registers which have to be saved.
pub fn allocate(func: &mut Function) {
    let code = func.code.iter().map(|inst| match inst {
        Inst::Label(label) => (OpInfo::default(), Flow::Label(*label)),
        Inst::Op(op) => {
            let next = match op {
                Op::Jmp(label) => Flow::Jump(vec![*label], false),
                Op::JmpIndirect(_, labels) => Flow::Jump(labels.clone(), false),
                Op::Jcc(_, label) => Flow::Jump(vec![*label], true),
                Op::Ret(_) => Flow::Jump(Vec::new(), false),
                _ => Flow::Next,
            };
            (func.op_info(op), next)
        }
        _ => (OpInfo::default(), Flow::Next),
    });
    let locations = regalloc::allocate(&REGISTERS, code, &func.pseudos);

    let rbp = func.operands.reg(Rbp, 8);
    let mut slots: HashMap<usize, i32> = HashMap::new();
    let places: Vec<Operand> = locations
        .into_iter()
        .map(|location| match location {
            Location::Reg(reg) => {
                if (REGISTERS.is_callee_saved)(reg)
                    && !func.saved.contains(&reg)
                {
                    func.saved.push(reg);
                }
                Operand::Reg(reg)
            }
            Location::Stack(slot) => {
                let off = *slots.entry(slot).or_insert_with(|| {
                    func.stack = func.stack.next_multiple_of(8) + 8;
                    -(func.stack as i32)
                });
                func.spill_slots.insert(off);
                Operand::Mem(rbp, off)
            }
        })
        .collect();

    // The saved registers are pushed after making space for the rest.
    let saved_size = func.saved.len() * 8;
    func.stack =
        (func.stack + saved_size).next_multiple_of(func.alignment) - saved_size;

    for operand in func.operands.iter_mut() {
        if let Operand::Pseudo(id) = operand {
            *operand = places[*id].clone();
        }
    }
}
