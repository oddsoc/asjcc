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
use crate::air::tac::AtomicOp;
use crate::flow::Flow;
use crate::mir::regalloc::{self, Location, NodeId, OpInfo, Registers};

// The order is the one which they're chosen in. Those which would have to be
// saved are last.
const INT_REGS: [u8; 23] = [
    10, 11, 12, 13, 14, 15, 16, 17, 5, 6, 7, 28, 9, 18, 19, 20, 21, 22, 23, 24,
    25, 26, 27,
];
const FP_REGS: [u8; 30] = [
    10, 11, 12, 13, 14, 15, 16, 17, 0, 1, 2, 3, 4, 5, 6, 7, 28, 29, 8, 9, 18,
    19, 20, 21, 22, 23, 24, 25, 26, 27,
];
const NR_REGS: usize = INT_REGS.len() + FP_REGS.len();

const REGISTERS: Registers = Registers {
    nr_int: INT_REGS.len(),
    nr_fp: FP_REGS.len(),
    is_callee_saved: |node| {
        node < NR_REGS
            && matches!(node_reg(node), Reg::X(n) | Reg::F(n)
                if n == 8 || n == 9 || (18..28).contains(&n))
    },
};

fn node_reg(node: NodeId) -> Reg {
    match FP_REGS.get(node.wrapping_sub(INT_REGS.len())) {
        Some(n) => Reg::F(*n),
        None => Reg::X(INT_REGS[node]),
    }
}

// Registers which are only used for one thing don't have a node.
fn reg_node(reg: Reg) -> Option<NodeId> {
    match reg {
        Reg::X(n) => INT_REGS.iter().position(|r| *r == n),
        Reg::F(n) => FP_REGS
            .iter()
            .position(|r| *r == n)
            .map(|idx| idx + INT_REGS.len()),
        Reg::Pseudo(id) => Some(NR_REGS + id),
    }
}

fn op_info(op: &Op) -> OpInfo {
    let mut info = OpInfo::default();
    op.clone().visit_regs(|reg, access| {
        let regs = match access {
            Access::Read => &mut info.reads,
            Access::Write => &mut info.writes,
        };
        regs.extend(reg_node(*reg));
    });

    match op {
        Op::Move(dst, src) | Op::FpMove(dst, src, _) => {
            info.copy = reg_node(*src).zip(reg_node(*dst));
        }
        Op::Call(_, args, _) => {
            info.reads.extend(args.iter().filter_map(|r| reg_node(*r)));
            info.writes = (0..NR_REGS)
                .filter(|node| !(REGISTERS.is_callee_saved)(*node))
                .collect();
        }
        Op::Atomic(op, _) => {
            let mut regs = vec![ATOMIC_PTR, ATOMIC_VALUE];
            if *op == AtomicOp::CompareExchange {
                regs.push(ATOMIC_EXPECTED);
            }
            info.reads = regs.into_iter().filter_map(reg_node).collect();
            info.writes = (0..NR_ATOMIC_REGS)
                .filter_map(|i| reg_node(int_arg(i)))
                .collect();
        }
        Op::Return(results) => {
            info.reads
                .extend(results.iter().filter_map(|r| reg_node(*r)));
        }
        _ => {}
    }

    info
}

// Where a value is once registers have been chosen.
#[derive(Clone, Copy)]
pub enum Place {
    Reg(Reg),
    // At an offset from the frame pointer.
    Stack(i64),
}

// Chooses where to keep each pseudo register, making room on the stack for any
// which need it and for the registers which have to be saved.
pub fn allocate(func: &mut Function) -> Vec<Place> {
    let mut ops = Vec::with_capacity(func.code.len());
    let mut flow = Vec::with_capacity(func.code.len());

    for inst in &func.code {
        let (info, next) = match inst {
            Inst::Label(label) => (OpInfo::default(), Flow::Label(*label)),
            Inst::Op(op) => {
                let next = match op {
                    Op::Jump(label) => Flow::Jump(vec![*label], false),
                    Op::JumpReg(_, labels) => Flow::Jump(labels.clone(), false),
                    Op::Branch { label, .. } => Flow::Jump(vec![*label], true),
                    Op::Return(_) => Flow::Jump(Vec::new(), false),
                    _ => Flow::Next,
                };
                (op_info(op), next)
            }
        };
        ops.push(info);
        flow.push(next);
    }

    let is_fp = func.pseudos.iter().map(|pseudo| pseudo.is_fp).collect();
    let locations = regalloc::allocate(REGISTERS, ops, &flow, is_fp);

    let mut stack = func.stack.next_multiple_of(func.word);
    let mut slots: Vec<Option<i64>> = vec![None; func.pseudos.len()];
    let word = func.word;
    let mut new_slot = || {
        stack += word;
        -(stack as i64)
    };

    let places = locations
        .into_iter()
        .map(|location| match location {
            Location::Reg(node) => {
                let reg = node_reg(node);
                if (REGISTERS.is_callee_saved)(node)
                    && !func.saved.iter().any(|(saved, _)| *saved == reg)
                {
                    func.saved.push((reg, new_slot()));
                }
                Place::Reg(reg)
            }
            Location::Stack(slot) => {
                Place::Stack(*slots[slot].get_or_insert_with(&mut new_slot))
            }
        })
        .collect();

    func.stack = stack;
    places
}
