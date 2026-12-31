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

use super::frame::moves_rsp;
use super::mir::Register::*;
use super::mir::*;
use crate::abi::STACK_ALIGNMENT;
use crate::flow::Flow;
use crate::mir::regalloc::{self, Location, NodeId, OpInfo, Registers};

const FP_REGISTERS: &[Register] = &[
    Xmm0, Xmm1, Xmm2, Xmm3, Xmm4, Xmm5, Xmm6, Xmm7, Xmm8, Xmm9, Xmm10, Xmm11,
    Xmm12, Xmm13,
];

const REGISTERS: Registers<Register> = Registers {
    int: &[Rax, Rcx, Rdx, Rdi, Rsi, R8, R9, Rbx, R12, R13, R14, R15],
    fp: FP_REGISTERS,
    is_callee_saved: |reg| matches!(reg, Rbx | R12 | R13 | R14 | R15),
};

// For when the frame is found from rsp.
const REGISTERS_AND_RBP: Registers<Register> = Registers {
    int: &[
        Rax, Rcx, Rdx, Rdi, Rsi, R8, R9, Rbx, R12, R13, R14, R15, Rbp,
    ],
    fp: FP_REGISTERS,
    is_callee_saved: |reg| matches!(reg, Rbx | R12 | R13 | R14 | R15 | Rbp),
};

// Whether everything that's pushed is popped before the next label or jump, and
// nothing else moves rsp, so that how far rsp is from the frame is always known.
fn pushes_are_popped(func: &Function) -> bool {
    let mut pushed = 0;
    for inst in &func.code {
        let Inst::Op(op) = inst else {
            if pushed != 0 {
                return false;
            }
            continue;
        };
        let Some(moved) = moves_rsp(&func.operands, op) else {
            return false;
        };
        pushed += moved;
        let is_jump = matches!(
            op,
            Op::Jmp(_)
                | Op::Jcc(..)
                | Op::JmpIndirect(..)
                | Op::TailCall(..)
                | Op::Ret(_)
        );
        if is_jump && pushed != 0 {
            return false;
        }
    }
    true
}

// Whether rbp is ever named other than as the frame, which would then mean that
// something's found from rbp which isn't on the stack.
fn names_rbp(operands: &Operands) -> bool {
    operands
        .ids()
        .any(|id| operands[id] == Operand::Reg(Rbp) && !operands.is_frame(id))
}

impl Function {
    pub fn registers(&self) -> &'static Registers<Register> {
        if self.frame_from_rsp {
            &REGISTERS_AND_RBP
        } else {
            &REGISTERS
        }
    }

    fn node(&self, operand: OperandId) -> Option<NodeId> {
        let regs = self.registers();
        // The frame will be found from rsp, so this isn't a use of rbp.
        if self.frame_from_rsp && self.operands.is_frame(operand) {
            return None;
        }
        match self.operands[operand] {
            Operand::Reg(reg) => regs.node(reg),
            Operand::Pseudo(id) => Some(regs.pseudo_node(id)),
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

    pub fn op_info(&self, op: &Op) -> OpInfo {
        let regs = self.registers();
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
                        | Binary::SqrtFp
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
                    info.reads.extend(regs.nodes(&[Rax, Rdx]));
                    info.writes.extend(regs.nodes(&[Rax, Rdx]));
                }
                Unary::ImulHigh | Unary::MulHigh => {
                    self.read(*operand, &mut info);
                    info.reads.extend(regs.nodes(&[Rax]));
                    info.writes.extend(regs.nodes(&[Rax, Rdx]));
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
                    info.reads.extend(regs.nodes(&[Rax]));
                    info.writes.extend(regs.nodes(&[Rax]));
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
                info.reads.extend(regs.nodes(&[Rax]));
                info.writes.extend(regs.nodes(&[Rdx]));
            }
            Op::Call(func, args) => {
                info.reads = regs.nodes(args);
                self.read(*func, &mut info);
                info.writes = regs.lost_by_call();
            }
            Op::JmpIndirect(target, _) => self.read(*target, &mut info),
            Op::TailCall(func, args) => {
                info.reads = regs.nodes(args);
                self.read(*func, &mut info);
            }
            Op::Ret(results) => info.reads = regs.nodes(results),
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
// which need it, and finds the registers which have to be saved. With may_free_rbp,
// rbp is one of those chosen from, if the frame can be found from rsp instead.
pub fn allocate(func: &mut Function, may_free_rbp: bool) {
    func.frame_from_rsp = may_free_rbp
        && !func.moves_stack
        && func.alignment <= STACK_ALIGNMENT
        && pushes_are_popped(func);
    assert!(
        !func.frame_from_rsp || !names_rbp(&func.operands),
        "rbp is used other than as the frame"
    );
    let regs = func.registers();

    let code = func.code.iter().map(|inst| match inst {
        Inst::Label(label) => (OpInfo::default(), Flow::Label(*label)),
        Inst::Op(op) => {
            let next = match op {
                Op::Jmp(label) => Flow::Jump(vec![*label], false),
                Op::JmpIndirect(_, labels) => Flow::Jump(labels.clone(), false),
                Op::Jcc(_, label) => Flow::Jump(vec![*label], true),
                Op::TailCall(..) | Op::Ret(_) => Flow::Jump(Vec::new(), false),
                Op::Call(..) if !func.returned_to.is_empty() => {
                    Flow::Jump(func.returned_to.clone(), true)
                }
                _ => Flow::Next,
            };
            (func.op_info(op), next)
        }
        _ => (OpInfo::default(), Flow::Next),
    });
    let allocation = regalloc::allocate(regs, code, &func.pseudos, |_| false);

    let rbp = func.operands.frame();
    // The first slot is the lowest, which is the closest to rsp.
    func.stack = func.stack.next_multiple_of(8) + allocation.nr_slots * 8;
    let places: Vec<Operand> = allocation
        .locations
        .into_iter()
        .map(|location| match location {
            Location::Reg(reg) => {
                if (regs.is_callee_saved)(reg) && !func.saved.contains(&reg) {
                    func.saved.push(reg);
                }
                Operand::Reg(reg)
            }
            Location::Stack(slot) => {
                let off = (slot * 8) as i32 - func.stack as i32;
                func.spill_slots.insert(off);
                Operand::Mem(rbp, off)
            }
            Location::Remade => unreachable!("nothing can be made again"),
        })
        .collect();

    // The saved registers are pushed after making space for the rest, unless the
    // frame is found from rsp, when they come first.
    let saved_size = func.saved.len() * 8;
    func.stack = if func.frame_from_rsp {
        func.stack.next_multiple_of(func.alignment)
    } else {
        (func.stack + saved_size).next_multiple_of(func.alignment) - saved_size
    };

    for operand in func.operands.iter_mut() {
        if let Operand::Pseudo(id) = operand {
            *operand = places[*id].clone();
        }
    }
}
