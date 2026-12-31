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

// Avoids making the same address or constant more than once. An address is loaded
// from a table if pointers are capabilities, and one of a variable needs bounds, so
// they're worth keeping. Any which don't get a register are made again when they're
// used, so this doesn't fill the stack with them.

use std::collections::HashMap;

use super::mir::*;
use super::regalloc::flow_of;
use crate::flow::{Block, dominates, find_blocks, find_loops};
use crate::flow::{immediate_dominators, reverse_postorder};

struct Sharer {
    code: Vec<Vec<Inst>>,
    blocks: Vec<Block>,
    // How many instructions write to each pseudo register.
    nr_writes: Vec<usize>,
}

// What an instruction makes if it always makes the same thing, which is from
// nothing else or another of these. It never matters if one is run when it wouldn't
// have been.
fn fixed_result(op: &Op) -> Option<usize> {
    match op {
        // It's as quick to load one of the others again.
        Op::LoadImm(Reg::Pseudo(dst), value) if !fits_imm(*value) => Some(*dst),
        Op::SymAddress(Reg::Pseudo(dst), _)
        | Op::FpConst(Reg::Pseudo(dst), ..)
        | Op::PtrAddImm(Reg::Pseudo(dst), FP | Reg::Pseudo(_), _)
        | Op::PtrBounds(Reg::Pseudo(dst), FP | Reg::Pseudo(_), _) => Some(*dst),
        _ => None,
    }
}

// The pseudo register that an instruction reads, if it's one of those above.
fn source(op: &Op) -> Option<usize> {
    match op {
        Op::PtrAddImm(_, Reg::Pseudo(src), _)
        | Op::PtrBounds(_, Reg::Pseudo(src), _) => Some(*src),
        _ => None,
    }
}

impl Sharer {
    // The result of an instruction which can be shared or moved, given which values
    // are always the same.
    fn result(&self, inst: &Inst, is_fixed: &[bool]) -> Option<usize> {
        let Inst::Op(op) = inst else {
            return None;
        };
        fixed_result(op).filter(|dst| {
            self.nr_writes[*dst] == 1
                && source(op).is_none_or(|src| is_fixed[src])
        })
    }

    // Moves what's always the same from inside loops to before them.
    fn move_from_loops(&mut self) {
        for each in find_loops(&self.blocks) {
            let Some(before) = each.before else {
                continue;
            };
            // Whether each value is set outside of the loop.
            let mut is_fixed: Vec<bool> =
                self.nr_writes.iter().map(|n| *n == 1).collect();
            for idx in each.blocks.iter() {
                for inst in &mut self.code[idx] {
                    if let Inst::Op(op) = inst {
                        op.visit_regs(|reg, access| {
                            if let (Reg::Pseudo(id), Access::Write) =
                                (reg, access)
                            {
                                is_fixed[*id] = false;
                            }
                        });
                    }
                }
            }

            let mut moved = Vec::new();
            for idx in each.always_run.iter() {
                let mut kept = Vec::new();
                for inst in std::mem::take(&mut self.code[idx]) {
                    if let Some(dst) = self.result(&inst, &is_fixed) {
                        is_fixed[dst] = true;
                        moved.push(inst);
                    } else {
                        kept.push(inst);
                    }
                }
                self.code[idx] = kept;
            }
            let end = &mut self.code[before];
            let has_jump = matches!(
                end.last(),
                Some(Inst::Op(
                    Op::Jump(_) | Op::JumpReg(..) | Op::Branch { .. }
                ))
            );
            let pos = end.len() - has_jump as usize;
            end.splice(pos..pos, moved);
        }
    }

    // Uses what's already been made, if that's always done first.
    fn share(&mut self) {
        let idoms = immediate_dominators(&self.blocks);
        let mut made: HashMap<Op, Vec<(usize, usize)>> = HashMap::new();
        let mut is_fixed = vec![false; self.nr_writes.len()];
        let mut same_as: Vec<usize> = (0..self.nr_writes.len()).collect();

        for idx in reverse_postorder(&self.blocks) {
            // Indices which have been multiplied by the size of something. These can
            // change, so are only shared until they do.
            let mut scaled: HashMap<(Reg, i64), usize> = HashMap::new();

            for inst in std::mem::take(&mut self.code[idx]) {
                let mut inst = inst;
                if let Inst::Op(op) = &mut inst {
                    op.visit_regs(|reg, access| {
                        if let Reg::Pseudo(id) = reg {
                            *id = same_as[*id];
                        }
                        if access == Access::Write {
                            scaled.retain(|(src, _), _| src != reg);
                        }
                    });
                    if let Op::Alu {
                        op: AluOp::ShiftLeft,
                        dst: Reg::Pseudo(dst),
                        lhs: src @ Reg::Pseudo(_),
                        rhs: Source::Imm(count),
                        is_word: false,
                    } = *op
                        && self.nr_writes[dst] == 1
                    {
                        // This has to be a copy, as the last one could still be
                        // needed when the other is next set.
                        if let Some(other) = scaled.get(&(src, count)) {
                            *op =
                                Op::Move(Reg::Pseudo(dst), Reg::Pseudo(*other));
                        } else {
                            scaled.insert((src, count), dst);
                        }
                    }
                }
                if let Some(dst) = self.result(&inst, &is_fixed)
                    && let Inst::Op(op) = &inst
                {
                    let mut key = op.clone();
                    key.visit_regs(|reg, access| {
                        if access == Access::Write {
                            *reg = ZERO;
                        }
                    });
                    is_fixed[dst] = true;
                    let others = made.entry(key).or_default();
                    let other = others
                        .iter()
                        .find(|(other, _)| dominates(&idoms, *other, idx));
                    if let Some((_, other)) = other {
                        same_as[dst] = *other;
                        continue;
                    }
                    others.push((idx, dst));
                }
                self.code[idx].push(inst);
            }
        }

        // Something which starts without a value can be used in a loop before the
        // instruction which sets it.
        for inst in self.code.iter_mut().flatten() {
            if let Inst::Op(op) = inst {
                op.visit_regs(|reg, _| {
                    if let Reg::Pseudo(id) = reg {
                        *id = same_as[*id];
                    }
                });
            }
        }
    }
}

pub fn share_addresses(func: &mut Function) {
    let flow: Vec<_> = func.code.iter().map(flow_of).collect();
    let blocks = find_blocks(&flow);
    if blocks.is_empty() {
        return;
    }

    let mut nr_writes = vec![0; func.pseudos.len()];
    for inst in &mut func.code {
        if let Inst::Op(op) = inst {
            op.visit_regs(|reg, access| {
                if let (Reg::Pseudo(id), Access::Write) = (reg, access) {
                    nr_writes[*id] += 1;
                }
            });
        }
    }
    let mut old_code = std::mem::take(&mut func.code).into_iter();
    let mut sharer = Sharer {
        code: blocks
            .iter()
            .map(|block| old_code.by_ref().take(block.ops.len()).collect())
            .collect(),
        blocks,
        nr_writes,
    };
    sharer.move_from_loops();
    sharer.share();
    func.code = sharer.code.concat();
}
