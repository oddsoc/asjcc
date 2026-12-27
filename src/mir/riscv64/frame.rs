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
// Turns the code of a function into what's assembled, once it's known where
// everything is kept.
//
// The frame pointer is just below the arguments on the stack, and any registers
// which were saved next to them. It's rounded down if the frame needs to be
// aligned to more than the stack is.

use super::mir::*;
use super::regalloc::{Place, allocate};

struct Rewriter {
    places: Vec<Place>,
    pseudos: Vec<Pseudo>,
    code: Vec<Inst>,
    word: usize,
}

pub fn finish(func: &mut Function) {
    let places = allocate(func);
    let old_code = std::mem::take(&mut func.code);
    let mut rewriter = Rewriter {
        places,
        pseudos: std::mem::take(&mut func.pseudos),
        code: Vec::with_capacity(old_code.len()),
        word: func.word,
    };

    let mut body = Vec::with_capacity(old_code.len());
    for inst in old_code {
        match inst {
            Inst::Op(op) => {
                rewriter.op(op);
                body.append(&mut rewriter.code);
            }
            label => body.push(label),
        }
    }

    if func.has_args_ptr {
        rewriter.push(Op::Move(ARGS_PTR, STACK_ARGS_PTR));
    }
    let needs_frame = needs_frame(func, &body);
    if needs_frame {
        rewriter.prologue(func);
    }
    for inst in body {
        match inst {
            Inst::Op(Op::Return(regs)) => {
                if needs_frame {
                    rewriter.epilogue(func);
                }
                rewriter.code.push(Inst::Op(Op::Return(regs)));
            }
            Inst::Label(label) => {
                // There's no need to jump to what's next.
                if rewriter.code.last() == Some(&Inst::Op(Op::Jump(label))) {
                    rewriter.code.pop();
                }
                rewriter.code.push(Inst::Label(label));
            }
            op => rewriter.code.push(op),
        }
    }
    func.code = rewriter.code;
}

fn needs_frame(func: &Function, body: &[Inst]) -> bool {
    !func.saved.is_empty()
        || body.iter().any(|inst| {
            let Inst::Op(op) = inst else {
                return false;
            };
            let mut uses_stack = matches!(op, Op::Call(..));
            op.clone().visit_regs(|reg, _| {
                uses_stack |= *reg == FP || *reg == SP;
            });
            uses_stack
        })
}

impl Rewriter {
    // Adds an instruction, using others to make any offset which it doesn't have
    // room for.
    fn push(&mut self, mut op: Op) {
        match &mut op {
            Op::Move(dst, src) | Op::FpMove(dst, src, _) if dst == src => {
                return;
            }
            Op::Load { address, .. } | Op::Store { address, .. } => {
                if let Base::Reg(base) = address.base
                    && !fits_imm(address.off)
                {
                    self.add(ADDRESS_SCRATCH, base, address.off);
                    *address = Address::new(ADDRESS_SCRATCH, 0);
                }
            }
            Op::AluImm {
                op: AluOp::Add,
                dst,
                lhs,
                imm,
                is_word: false,
            } if !fits_imm(*imm) => {
                let rhs = ADDRESS_SCRATCH;
                self.code.push(Inst::Op(Op::LoadImm(rhs, *imm)));
                self.code.push(Inst::Op(Op::Alu {
                    op: AluOp::Add,
                    dst: *dst,
                    lhs: *lhs,
                    rhs,
                    is_word: false,
                }));
                return;
            }
            Op::PtrAddImm(dst, base, off) if !fits_imm(*off) => {
                self.add(*dst, *base, *off);
                return;
            }
            _ => {}
        }
        self.code.push(Inst::Op(op));
    }

    // Moves a pointer.
    fn add(&mut self, dst: Reg, base: Reg, off: i64) {
        let sum = if fits_imm(off) {
            Op::PtrAddImm(dst, base, off)
        } else {
            let index = ADDRESS_SCRATCH;
            self.code.push(Inst::Op(Op::LoadImm(index, off)));
            Op::PtrAdd(dst, base, index)
        };
        self.code.push(Inst::Op(sum));
    }

    fn load(&mut self, dst: Reg, off: i64, size: usize) {
        self.push(Op::Load {
            dst,
            address: Address::new(FP, off),
            size,
            is_signed: true,
        });
    }

    fn store(&mut self, src: Reg, off: i64, size: usize) {
        let address = Address::new(FP, off);
        self.push(Op::Store { src, address, size });
    }

    // Where a pseudo register is on the stack, if it is, and its size.
    fn slot(&self, reg: Reg) -> Option<(i64, usize)> {
        match reg {
            Reg::Pseudo(id) => match self.places[id] {
                Place::Stack(off) => Some((off, self.pseudos[id].size)),
                Place::Reg(_) => None,
            },
            _ => None,
        }
    }

    fn chosen(&self, reg: Reg) -> Reg {
        match reg {
            Reg::Pseudo(id) => match self.places[id] {
                Place::Reg(reg) => reg,
                Place::Stack(_) => unreachable!(),
            },
            _ => reg,
        }
    }

    fn op(&mut self, mut op: Op) {
        // One of these which uses the stack is just a load or a store.
        if let Op::Move(dst, src) | Op::FpMove(dst, src, _) = op {
            match (self.slot(dst), self.slot(src)) {
                (Some(dst), Some(src)) if dst.0 == src.0 => return,
                (None, Some((off, size))) => {
                    self.load(self.chosen(dst), off, size);
                    return;
                }
                (Some((off, size)), None) => {
                    self.store(self.chosen(src), off, size);
                    return;
                }
                _ => {}
            }
        }

        let mut loads = Vec::new();
        let mut result = None;
        let mut nr_read = 0;
        op.visit_regs(|reg, access| {
            let Reg::Pseudo(id) = *reg else {
                return;
            };
            let Pseudo { size, is_fp } = self.pseudos[id];
            let scratch = if is_fp { FP_SCRATCH } else { INT_SCRATCH };
            let new = match (self.places[id], access) {
                (Place::Reg(new), _) => new,
                (Place::Stack(off), Access::Read) => {
                    nr_read += 1;
                    loads.push((scratch[nr_read - 1], off, size));
                    scratch[nr_read - 1]
                }
                (Place::Stack(off), Access::Write) => {
                    result = Some((scratch[0], off, size));
                    scratch[0]
                }
            };
            *reg = new;
        });

        for (reg, off, size) in loads {
            self.load(reg, off, size);
        }
        self.push(op);
        if let Some((reg, off, size)) = result {
            self.store(reg, off, size);
        }
    }

    fn saved_size(&self, reg: Reg) -> usize {
        if matches!(reg, Reg::F(_)) {
            8
        } else {
            self.word
        }
    }

    fn prologue(&mut self, func: &Function) {
        let is_aligned = func.alignment > 16;
        let size =
            (func.stack + func.outgoing).next_multiple_of(func.alignment);
        let reserved = func.reserved as i64;
        let word = self.word as i64;

        if is_aligned {
            // The old values are kept in registers until there's somewhere to
            // put them.
            let [old_fp, old_sp] = INT_SCRATCH;
            self.push(Op::Move(old_fp, FP));
            self.add(old_sp, SP, -reserved);
            let mask = Op::LoadImm(ADDRESS_SCRATCH, -(func.alignment as i64));
            self.push(mask);
            self.push(Op::Alu {
                op: AluOp::And,
                dst: ADDRESS_SCRATCH,
                lhs: old_sp,
                rhs: ADDRESS_SCRATCH,
                is_word: false,
            });
            self.push(Op::PtrSetAddress(FP, old_sp, ADDRESS_SCRATCH));
            self.add(SP, FP, -(size as i64));
            self.store(RA, -word, self.word);
            self.store(old_fp, -word * 2, self.word);
            self.store(old_sp, -word * 3, self.word);
        } else {
            // This is done in two parts if the offsets would be too large.
            let total = size as i64 + reserved;
            let first = if fits_imm(-total) {
                total
            } else {
                reserved + word * 2
            };
            let base = first - reserved;
            self.add(SP, SP, -first);
            for (reg, off) in [(RA, base - word), (FP, base - word * 2)] {
                self.push(Op::Store {
                    src: reg,
                    address: Address::new(SP, off),
                    size: self.word,
                });
            }
            self.add(FP, SP, base);
            if first != total {
                self.add(SP, SP, first - total);
            }
        }

        for (reg, off) in &func.saved {
            self.store(*reg, *off, self.saved_size(*reg));
        }
    }

    // Nothing below the stack pointer can be relied on, so it's moved last.
    fn epilogue(&mut self, func: &Function) {
        for (reg, off) in &func.saved {
            self.load(*reg, *off, self.saved_size(*reg));
        }

        let reserved = func.reserved as i64;
        let word = self.word as i64;
        self.load(RA, -word, self.word);
        if func.alignment > 16 {
            let [old_fp, old_sp] = INT_SCRATCH;
            self.load(old_fp, -word * 2, self.word);
            self.load(old_sp, -word * 3, self.word);
            self.add(SP, old_sp, reserved);
            self.push(Op::Move(FP, old_fp));
        } else {
            let [old_fp, _] = INT_SCRATCH;
            self.load(old_fp, -word * 2, self.word);
            self.add(SP, FP, reserved);
            self.push(Op::Move(FP, old_fp));
        }
    }
}
