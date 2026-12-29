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

use super::mir::*;
use crate::flow::Flow;
use crate::mir::regalloc::{self, Location, NodeId, OpInfo, Registers};

const GP_REGS: [Register; 12] = [
    Register::Rax,
    Register::Rcx,
    Register::Rdx,
    Register::Rdi,
    Register::Rsi,
    Register::R8,
    Register::R9,
    Register::Rbx,
    Register::R12,
    Register::R13,
    Register::R14,
    Register::R15,
];

const XMM_REGS: [Register; 14] = [
    Register::Xmm0,
    Register::Xmm1,
    Register::Xmm2,
    Register::Xmm3,
    Register::Xmm4,
    Register::Xmm5,
    Register::Xmm6,
    Register::Xmm7,
    Register::Xmm8,
    Register::Xmm9,
    Register::Xmm10,
    Register::Xmm11,
    Register::Xmm12,
    Register::Xmm13,
];

const NR_REGS: usize = GP_REGS.len() + XMM_REGS.len();

const REGISTERS: Registers = Registers {
    nr_int: GP_REGS.len(),
    nr_fp: XMM_REGS.len(),
    is_callee_saved: |node| node_reg(node).is_some_and(is_callee_saved),
};

fn is_callee_saved(reg: Register) -> bool {
    matches!(
        reg,
        Register::Rbx
            | Register::R12
            | Register::R13
            | Register::R14
            | Register::R15
    )
}

fn node_reg(node: NodeId) -> Option<Register> {
    GP_REGS.iter().chain(&XMM_REGS).nth(node).copied()
}

fn reg_node(reg: Register) -> Option<NodeId> {
    GP_REGS.iter().chain(&XMM_REGS).position(|r| *r == reg)
}

// Finds what each instruction does with registers. A pseudo register's node is
// its place in this list, after those for the registers.
struct Nodes<'a> {
    func: &'a Function,
    pseudos: Vec<usize>,
    nodes: HashMap<usize, NodeId>,
}

impl Nodes<'_> {
    fn node(&mut self, operand: OperandId) -> Option<NodeId> {
        match &self.func.operands[operand] {
            Operand::Reg(reg) => reg_node(*reg),
            Operand::Pseudo(id) => {
                Some(*self.nodes.entry(*id).or_insert_with(|| {
                    self.pseudos.push(*id);
                    NR_REGS + self.pseudos.len() - 1
                }))
            }
            _ => None,
        }
    }

    // The registers used for an address are read even when writing to it.
    fn address(&mut self, operand: OperandId, info: &mut OpInfo) {
        let (base, index) = match self.func.operands[operand] {
            Operand::Mem(base, _) => (base, None),
            Operand::Idx { base, index, .. } => (base, Some(index)),
            _ => return,
        };
        info.reads.extend(self.node(base));
        info.reads.extend(index.and_then(|index| self.node(index)));
    }

    fn read(&mut self, operand: OperandId, info: &mut OpInfo) {
        info.reads.extend(self.node(operand));
        self.address(operand, info);
    }

    fn write(&mut self, operand: OperandId, info: &mut OpInfo) {
        info.writes.extend(self.node(operand));
        self.address(operand, info);
    }

    fn op_info(&mut self, op: &Op) -> OpInfo {
        let mut info = OpInfo::default();
        let regs = |regs: &[Register]| -> Vec<NodeId> {
            regs.iter().filter_map(|reg| reg_node(*reg)).collect()
        };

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
                    info.reads.extend(regs(&[Register::Rax, Register::Rdx]));
                    info.writes.extend(regs(&[Register::Rax, Register::Rdx]));
                }
                Unary::ImulHigh | Unary::MulHigh => {
                    self.read(*operand, &mut info);
                    info.reads.extend(regs(&[Register::Rax]));
                    info.writes.extend(regs(&[Register::Rax, Register::Rdx]));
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
                    info.reads.extend(regs(&[Register::Rax]));
                    info.writes.extend(regs(&[Register::Rax]));
                } else {
                    self.write(*src, &mut info);
                }
            }
            Op::Setcc(_, dst) => {
                // Only one byte is written, the rest is left as it was.
                let is_whole = matches!(self.func.operands[*dst],
                    Operand::Pseudo(id) if self.func.pseudos[id].size == 1);
                if !is_whole {
                    self.read(*dst, &mut info);
                }
                self.write(*dst, &mut info);
            }
            Op::Cqo(_) => {
                info.reads.extend(regs(&[Register::Rax]));
                info.writes.extend(regs(&[Register::Rdx]));
            }
            Op::Call(func, args) => {
                info.reads = regs(args);
                self.read(*func, &mut info);
                info.writes = (0..NR_REGS)
                    .filter(|node| !(REGISTERS.is_callee_saved)(*node))
                    .collect();
            }
            Op::JmpIndirect(target, _) => self.read(*target, &mut info),
            Op::Ret(results) => info.reads = regs(results),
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
    let mut nodes = Nodes {
        func,
        pseudos: Vec::new(),
        nodes: HashMap::new(),
    };
    let mut ops = Vec::with_capacity(func.code.len());
    let mut flow = Vec::with_capacity(func.code.len());

    for inst in &func.code {
        ops.push(match inst {
            Inst::Op(op) => nodes.op_info(op),
            _ => OpInfo::default(),
        });
        flow.push(match inst {
            Inst::Label(label) => Flow::Label(*label),
            Inst::Op(Op::Jmp(label)) => Flow::Jump(vec![*label], false),
            Inst::Op(Op::JmpIndirect(_, labels)) => {
                Flow::Jump(labels.clone(), false)
            }
            Inst::Op(Op::Jcc(_, label)) => Flow::Jump(vec![*label], true),
            Inst::Op(Op::Ret(_)) => Flow::Jump(Vec::new(), false),
            _ => Flow::Next,
        });
    }

    let pseudos = nodes.pseudos;
    let is_fp = pseudos.iter().map(|id| func.pseudos[*id].is_fp).collect();
    let locations = regalloc::allocate(REGISTERS, ops, &flow, is_fp);

    let rbp = func.operands.reg(Register::Rbp, 8);
    let mut slots: HashMap<usize, i32> = HashMap::new();
    let mut places: HashMap<usize, Operand> = HashMap::new();
    for (pseudo, location) in pseudos.into_iter().zip(locations) {
        let place = match location {
            Location::Reg(node) => {
                let reg = node_reg(node).unwrap();
                if is_callee_saved(reg) && !func.saved.contains(&reg) {
                    func.saved.push(reg);
                }
                Operand::Reg(reg)
            }
            Location::Stack(slot) => {
                let off = *slots.entry(slot).or_insert_with(|| {
                    func.stack = func.stack.next_multiple_of(8) + 8;
                    -(func.stack as i32)
                });
                Operand::Mem(rbp, off)
            }
        };
        places.insert(pseudo, place);
    }

    // The saved registers are pushed after making space for the rest.
    let saved_size = func.saved.len() * 8;
    func.stack =
        (func.stack + saved_size).next_multiple_of(func.alignment) - saved_size;

    for operand in func.operands.iter_mut() {
        if let Operand::Pseudo(id) = operand
            && let Some(place) = places.get(id)
        {
            *operand = place.clone();
        }
    }
}
