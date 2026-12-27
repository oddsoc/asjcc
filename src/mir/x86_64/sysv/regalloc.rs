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
use super::walk::MirVisitor;
use crate::errors::Error;
use crate::flow::Flow;
use crate::mir::regalloc::{self, NodeId, OpInfo, Registers};
use crate::walk::Pass;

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

struct Function<'a> {
    stage: &'a MirStage,
    ops: Vec<OpInfo>,
    // Indexed by node, after those for the registers.
    pseudos: Vec<usize>,
    nodes: HashMap<usize, NodeId>,
}

impl<'a> Function<'a> {
    fn new(stage: &'a MirStage, body: &[MirId]) -> Self {
        let mut func = Self {
            stage,
            ops: Vec::new(),
            pseudos: Vec::new(),
            nodes: HashMap::new(),
        };

        for id in body {
            let info = match &stage.mir[*id] {
                Mir::Op(op) => func.op_info(op),
                _ => OpInfo::default(),
            };
            func.ops.push(info);
        }

        func
    }

    fn node(&mut self, operand: MirId) -> Option<NodeId> {
        match &self.stage.mir[operand] {
            Mir::Operand(Operand::Reg(reg), _) => reg_node(*reg),
            Mir::Operand(Operand::Pseudo(id), _) => {
                Some(*self.nodes.entry(*id).or_insert_with(|| {
                    self.pseudos.push(*id);
                    NR_REGS + self.pseudos.len() - 1
                }))
            }
            _ => None,
        }
    }

    // The registers used for an address are read even when writing to it.
    fn address(&mut self, operand: MirId, info: &mut OpInfo) {
        let (base, index) = match &self.stage.mir[operand] {
            Mir::Operand(Operand::Mem(base, _), _) => (*base, None),
            Mir::Operand(Operand::Idx { base, index, .. }, _) => {
                (*base, Some(*index))
            }
            _ => return,
        };
        info.reads.extend(self.node(base));
        info.reads.extend(index.and_then(|index| self.node(index)));
    }

    fn read(&mut self, operand: MirId, info: &mut OpInfo) {
        info.reads.extend(self.node(operand));
        self.address(operand, info);
    }

    fn write(&mut self, operand: MirId, info: &mut OpInfo) {
        info.writes.extend(self.node(operand));
        self.address(operand, info);
    }

    fn op_info(&mut self, op: &Op) -> OpInfo {
        let mut info = OpInfo::default();
        let regs = |regs: &[Register]| -> Vec<NodeId> {
            regs.iter().filter_map(|reg| reg_node(*reg)).collect()
        };

        match op {
            Op::Mov(src, dst, _) | Op::MovFp(src, dst, _) => {
                self.read(*src, &mut info);
                self.write(*dst, &mut info);
                info.copy = self.node(*src).zip(self.node(*dst));
            }
            Op::Lea(src, dst, _)
            | Op::Movsx(src, dst, _)
            | Op::Movzx(src, dst, _)
            | Op::CvtFpToInt(src, dst, _)
            | Op::CvtFpToFp(src, dst)
            | Op::CvtIntToFp(src, dst, _) => {
                self.read(*src, &mut info);
                self.write(*dst, &mut info);
            }
            // The result is zero whatever it was before.
            Op::Xor(src, dst, _) | Op::XorFp(src, dst, _) if src == dst => {
                self.write(*dst, &mut info);
            }
            Op::Add(src, dst, _)
            | Op::Sub(src, dst, _)
            | Op::Imul(src, dst, _)
            | Op::And(src, dst, _)
            | Op::Or(src, dst, _)
            | Op::Xor(src, dst, _)
            | Op::Shl(src, dst, _)
            | Op::Shr(src, dst, _)
            | Op::Sar(src, dst, _)
            | Op::XorFp(src, dst, _)
            | Op::AddFp(src, dst, _)
            | Op::SubFp(src, dst, _)
            | Op::MulFp(src, dst, _)
            | Op::DivFp(src, dst, _) => {
                self.read(*src, &mut info);
                self.read(*dst, &mut info);
                self.write(*dst, &mut info);
            }
            Op::Cmp(src, dst, _) | Op::CmpFp(src, dst, _) => {
                self.read(*src, &mut info);
                self.read(*dst, &mut info);
            }
            Op::Not(dst, _) | Op::Neg(dst, _) => {
                self.read(*dst, &mut info);
                self.write(*dst, &mut info);
            }
            Op::Setcc { dst, .. } => {
                // Only one byte is written, the rest is left as it was.
                let is_whole = matches!(&self.stage.mir[*dst],
                    Mir::Operand(Operand::Pseudo(id), _)
                        if self.stage.pseudos[*id].size == 1);
                if !is_whole {
                    self.read(*dst, &mut info);
                }
                self.write(*dst, &mut info);
            }
            Op::Idiv(src, _) | Op::Div(src, _) => {
                self.read(*src, &mut info);
                info.reads.extend(regs(&[Register::Rax, Register::Rdx]));
                info.writes.extend(regs(&[Register::Rax, Register::Rdx]));
            }
            Op::Cqo(_) => {
                info.reads.extend(regs(&[Register::Rax]));
                info.writes.extend(regs(&[Register::Rdx]));
            }
            Op::Push(src, _)
            | Op::Fld(src, _)
            | Op::Fild(src, _)
            | Op::Fldcw(src) => self.read(*src, &mut info),
            Op::Pop(dst, _)
            | Op::Fstp(dst, _)
            | Op::Fistp(dst, _)
            | Op::Fnstcw(dst) => self.write(*dst, &mut info),
            Op::Call(func, args) => {
                info.reads = regs(args);
                self.read(*func, &mut info);
                info.writes = (0..NR_REGS)
                    .filter(|n| {
                        node_reg(*n).is_some_and(|r| !is_callee_saved(r))
                    })
                    .collect();
            }
            Op::JmpIndirect(target, _) => self.read(*target, &mut info),
            Op::Ret(results) => info.reads = regs(results),
            Op::PushBytes(_)
            | Op::PopBytes(_)
            | Op::Jmp(_)
            | Op::Jcc { .. }
            | Op::Fpu(_) => {}
        }

        info
    }

    fn flow(&self, body: &[MirId]) -> Vec<Flow<MirId>> {
        body.iter()
            .map(|id| match &self.stage.mir[*id] {
                Mir::Meta(Meta::Label(_)) => Flow::Label(*id),
                Mir::Op(Op::Jmp(label)) => Flow::Jump(vec![*label], false),
                Mir::Op(Op::JmpIndirect(_, labels)) => {
                    Flow::Jump(labels.clone(), false)
                }
                Mir::Op(Op::Jcc { label, .. }) => {
                    Flow::Jump(vec![*label], true)
                }
                Mir::Op(Op::Ret(..)) => Flow::Jump(Vec::new(), false),
                _ => Flow::Next,
            })
            .collect()
    }
}

#[derive(Clone, Copy)]
enum Location {
    Reg(Register),
    Stack(i32),
}

pub struct RegisterAllocator {
    // Where each pseudo register ended up.
    locations: HashMap<usize, Location>,
}

impl RegisterAllocator {
    pub fn run(stage: &mut MirStage) {
        let mut allocator = Self {
            locations: HashMap::new(),
        };
        allocator
            .walk_roots(stage)
            .expect("register allocator is infallible");
        allocator.replace_pseudos(stage);
    }

    // Returns the registers to save, and how much stack is needed in total.
    fn allocate(
        &mut self,
        stage: &MirStage,
        body: &[MirId],
        mut stack: usize,
        alignment: usize,
    ) -> (Vec<Register>, usize) {
        let func = Function::new(stage, body);
        let flow = func.flow(body);
        let is_fp = func
            .pseudos
            .iter()
            .map(|id| stage.pseudos[*id].is_fp)
            .collect();
        let places = regalloc::allocate(REGISTERS, func.ops, &flow, is_fp);

        let mut saved: Vec<Register> = Vec::new();
        let mut slots: HashMap<usize, i32> = HashMap::new();

        for (pseudo, place) in func.pseudos.iter().zip(places) {
            let location = match place {
                regalloc::Location::Reg(node) => {
                    let reg = node_reg(node).unwrap();
                    if is_callee_saved(reg) && !saved.contains(&reg) {
                        saved.push(reg);
                    }
                    Location::Reg(reg)
                }
                regalloc::Location::Stack(slot) => {
                    Location::Stack(*slots.entry(slot).or_insert_with(|| {
                        stack = stack.next_multiple_of(8) + 8;
                        -(stack as i32)
                    }))
                }
            };
            self.locations.insert(*pseudo, location);
        }

        // The saved registers are pushed after making space for the rest.
        let saved_size = saved.len() * 8;
        let stack =
            (stack + saved_size).next_multiple_of(alignment) - saved_size;

        (saved, stack)
    }

    fn replace_pseudos(&self, stage: &mut MirStage) {
        let arena = &mut stage.mir.arena;
        let rbp =
            alloc_mir(arena, Mir::Operand(Operand::Reg(Register::Rbp), 8));

        for node in arena {
            if let Mir::Operand(operand, _) = node
                && let Operand::Pseudo(id) = operand
                && let Some(location) = self.locations.get(id)
            {
                *operand = match location {
                    Location::Reg(reg) => Operand::Reg(*reg),
                    Location::Stack(off) => Operand::Mem(rbp, *off),
                };
            }
        }
    }
}

impl MirVisitor for RegisterAllocator {
    fn visit_function(
        &mut self,
        stage: &mut MirStage,
        id: MirId,
    ) -> Result<(), Error> {
        let Mir::Object(Object::Function {
            mir,
            stack,
            alignment,
            ..
        }) = &stage.mir[id]
        else {
            unreachable!()
        };

        let (new_saved, new_stack) =
            self.allocate(stage, mir, *stack, *alignment);

        if let Mir::Object(Object::Function { saved, stack, .. }) =
            &mut stage.mir.arena[id.0]
        {
            *saved = new_saved;
            *stack = new_stack;
        }
        Ok(())
    }
}
