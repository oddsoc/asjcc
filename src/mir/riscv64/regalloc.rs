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

use super::mir::Reg::*;
use super::mir::*;
use crate::air::AtomicOp;
use crate::flow::Flow;
use crate::mir::regalloc::{self, Location, NodeId, OpInfo, Registers};

const REGISTERS: Registers<Reg> = Registers {
    int: &[
        X(10),
        X(11),
        X(12),
        X(13),
        X(14),
        X(15),
        X(16),
        X(17),
        X(5),
        X(6),
        X(7),
        X(28),
        X(9),
        X(18),
        X(19),
        X(20),
        X(21),
        X(22),
        X(23),
        X(24),
        X(25),
        X(26),
        X(27),
    ],
    fp: &[
        F(10),
        F(11),
        F(12),
        F(13),
        F(14),
        F(15),
        F(16),
        F(17),
        F(0),
        F(1),
        F(2),
        F(3),
        F(4),
        F(5),
        F(6),
        F(7),
        F(28),
        F(29),
        F(8),
        F(9),
        F(18),
        F(19),
        F(20),
        F(21),
        F(22),
        F(23),
        F(24),
        F(25),
        F(26),
        F(27),
    ],
    is_callee_saved: |reg| matches!(reg, X(8 | 9 | 18..28) | F(8 | 9 | 18..28)),
};

fn node(reg: Reg) -> Option<NodeId> {
    match reg {
        Pseudo(id) => Some(REGISTERS.pseudo_node(id)),
        reg => REGISTERS.node(reg),
    }
}

fn op_info(op: &Op) -> OpInfo {
    let mut info = OpInfo::default();
    op.clone().visit_regs(|reg, access| {
        let regs = match access {
            Access::Read => &mut info.reads,
            Access::Write => &mut info.writes,
        };
        regs.extend(node(*reg));
    });

    match op {
        Op::Move(dst, src) | Op::FpMove(dst, src, _) => {
            info.copy = node(*src).zip(node(*dst));
        }
        Op::Call(_, args, _) => {
            info.reads.extend(REGISTERS.nodes(args));
            info.writes = REGISTERS.lost_by_call();
        }
        Op::Atomic(op, _) => {
            let mut regs = vec![ATOMIC_PTR, ATOMIC_VALUE];
            if *op == AtomicOp::CompareExchange {
                regs.push(ATOMIC_EXPECTED);
            }
            info.reads = REGISTERS.nodes(&regs);
            info.writes = REGISTERS.nodes(&ATOMIC_REGS);
        }
        Op::TailCall(_, args) => {
            info.reads.extend(REGISTERS.nodes(args));
        }
        Op::Return(results) => {
            info.reads = REGISTERS.nodes(results);
        }
        _ => {}
    }

    info
}

pub fn flow_of(inst: &Inst) -> Flow {
    match inst {
        Inst::Label(label) => Flow::Label(*label),
        Inst::Line(_) | Inst::Cfi(_) => Flow::Next,
        Inst::Op(op) => match op {
            Op::Jump(label) => Flow::Jump(vec![*label], false),
            Op::JumpReg(_, labels) => Flow::Jump(labels.clone(), false),
            Op::Branch { label, .. } => Flow::Jump(vec![*label], true),
            Op::TailCall(..) | Op::Return(_) => Flow::Jump(Vec::new(), false),
            _ => Flow::Next,
        },
    }
}

// Where a value is once registers have been chosen.
#[derive(Clone)]
pub enum Place {
    Reg(Reg),
    // At an offset from the frame pointer.
    Stack(i64),
    // Nowhere. This makes it again each time it's needed, once it has somewhere to
    // put it.
    Remade(Op),
}

// Finds the instructions which can be done again wherever what they make is needed.
fn find_remakeable(func: &Function) -> HashMap<usize, Op> {
    let mut nr_writes = vec![0; func.pseudos.len()];
    let mut remakeable = HashMap::new();
    for inst in &func.code {
        let Inst::Op(op) = inst else {
            continue;
        };
        op.clone().visit_regs(|reg, access| {
            if let (Reg::Pseudo(id), Access::Write) = (reg, access) {
                nr_writes[*id] += 1;
            }
        });
        if let Op::LoadImm(Reg::Pseudo(dst), _)
        | Op::FpConst(Reg::Pseudo(dst), ..)
        | Op::SymAddress(Reg::Pseudo(dst), _)
        | Op::PtrAddImm(Reg::Pseudo(dst), FP, _) = op
        {
            remakeable.insert(*dst, op.clone());
        }
    }
    remakeable.retain(|id, _| nr_writes[*id] == 1);
    remakeable
}

// Chooses where to keep each pseudo register, making room on the stack for any
// which need it and for the registers which have to be saved.
pub fn allocate(func: &mut Function) -> Vec<Place> {
    let mut remakeable = find_remakeable(func);
    let code = func.code.iter().map(|inst| match inst {
        Inst::Op(op @ Op::Call(..)) if !func.returned_to.is_empty() => {
            (op_info(op), Flow::Jump(func.returned_to.clone(), true))
        }
        Inst::Op(op) => (op_info(op), flow_of(inst)),
        _ => (OpInfo::default(), flow_of(inst)),
    });
    let locations = regalloc::allocate(&REGISTERS, code, &func.pseudos, |id| {
        remakeable.contains_key(&id)
    });

    let mut nr_sharing: HashMap<usize, usize> = HashMap::new();
    for location in &locations {
        if let Location::Stack(slot) = location {
            *nr_sharing.entry(*slot).or_default() += 1;
        }
    }

    let mut stack = func.stack.next_multiple_of(func.word);
    let mut slots: Vec<Option<i64>> = vec![None; func.pseudos.len()];
    let word = func.word;
    let mut new_slot = || {
        stack += word;
        -(stack as i64)
    };

    let places = locations
        .into_iter()
        .enumerate()
        .map(|(id, location)| match location {
            Location::Reg(reg) => {
                if (REGISTERS.is_callee_saved)(reg)
                    && !func.saved.iter().any(|(saved, _)| *saved == reg)
                {
                    func.saved.push((reg, new_slot()));
                }
                Place::Reg(reg)
            }
            Location::Stack(slot) => {
                // It might also be a copy of something else.
                if nr_sharing[&slot] == 1
                    && let Some(op) = remakeable.remove(&id)
                {
                    return Place::Remade(op);
                }
                Place::Stack(*slots[slot].get_or_insert_with(&mut new_slot))
            }
        })
        .collect();

    func.stack = stack;
    places
}
