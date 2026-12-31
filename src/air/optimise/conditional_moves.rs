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

// Replaces a branch which only chooses between values with an instruction that does,
// so there's nothing for the processor to guess wrong. Both sides are worked out
// every time, so they have to be short, and safe to do when they aren't needed.

use std::collections::HashSet;

use super::{VarId, Vars, is_volatile_access};
use crate::air::cfg::{self, BlockEditor};
use crate::air::*;
use crate::ast::BinaryOp;

// The most instructions which can be done before it's known if they're needed.
const MAX_SIZE: usize = 2;
// The most values which one branch can choose.
const MAX_VALUES: usize = 2;

// What a branch tests.
struct Test {
    op: BinaryOp,
    ty: TypeRef,
    lhs: AirId,
    rhs: AirId,
}

// One way of getting from a branch to where both sides meet.
struct Side {
    // The last block on the way, which can be the one with the branch.
    from: usize,
    ops: Vec<AirId>,
}

struct Chooser<'a> {
    code: BlockEditor<'a>,
    vars: &'a Vars,
    // Each phi's variable, along with the variables which it gets values from.
    phi_srcs: HashSet<(VarId, VarId)>,
}

impl Chooser<'_> {
    // Whether something is the same wherever it's used.
    fn is_fixed(&self, id: AirId) -> bool {
        match &self.code.air[id] {
            Air::Operand(Operand::Integer { .. }) => true,
            _ => self.vars.value(id).is_some(),
        }
    }

    // Whether an instruction is quick, and does nothing other than set a value.
    fn is_cheap(&self, op: &Op) -> bool {
        let is_simple = match op {
            Op::Unary { op, .. } => matches!(
                op,
                UnaryOp::SignExt
                    | UnaryOp::ZeroExt
                    | UnaryOp::Truncate
                    | UnaryOp::Complement
                    | UnaryOp::Negate
            ),
            Op::Binary { op, .. } => matches!(
                op,
                BinaryOp::Add
                    | BinaryOp::Subtract
                    | BinaryOp::And
                    | BinaryOp::Or
                    | BinaryOp::Xor
            ),
            Op::AddPtr { scale, .. } => matches!(scale, 1 | 2 | 4 | 8),
            Op::Copy { .. } => true,
            _ => false,
        };
        let is_register = |id: AirId| {
            self.vars.value(id).is_some()
                && !is_fp_type(&self.code.air.operand_type(id))
        };

        is_simple
            && !is_volatile_access(self.code.air, op)
            && op.target().is_some_and(is_register)
            && op.sources().into_iter().all(|src| self.is_fixed(src))
    }

    // Where a block goes next, and what it does before then, if it's only used by
    // one branch and is short enough.
    fn as_side(&self, branch: usize, idx: usize) -> Option<(Side, usize)> {
        let block = &self.code.blocks[idx];
        let ([pred], [next]) = (&block.preds[..], &block.succs[..]) else {
            return None;
        };
        if *pred != branch || idx == branch {
            return None;
        }

        let mut ops = Vec::new();
        for id in &self.code.contents[idx] {
            match &self.code.air[*id] {
                Air::Meta(Meta::Label(_)) | Air::Op(Op::Jump(_)) => {}
                Air::Op(op) if self.is_cheap(op) => ops.push(*id),
                _ => return None,
            }
        }
        Some((Side { from: idx, ops }, *next))
    }

    // What a jump depends on. If that isn't a comparison in the same block, then
    // it's whether its operand is zero.
    fn test(&mut self, branch: usize, expr: AirId) -> Option<Test> {
        let var = self.vars.value(expr)?;
        let sets_expr = |op: &&Op| {
            op.target().and_then(|dst| self.vars.value(dst)) == Some(var)
        };
        let set_by = self.code.ops(branch).find(sets_expr).cloned();

        let (op, ty, lhs, rhs) = match set_by {
            Some(Op::Binary {
                op, ty, lhs, rhs, ..
            }) if op.is_comparison() => (op, ty, lhs, Some(rhs)),
            Some(Op::Unary {
                op: UnaryOp::Not,
                src,
                ..
            }) => {
                let ty = self.code.air.operand_type(src);
                (BinaryOp::Equal, ty, src, None)
            }
            _ => {
                let ty = self.code.air.operand_type(expr);
                (BinaryOp::NotEq, ty, expr, None)
            }
        };
        // Whether these are equal takes more than one flag.
        let is_fp = is_fp_type(&ty);
        if is_long_double_type(&ty) || (is_fp && op.is_equality()) {
            return None;
        }

        let rhs = match rhs {
            Some(rhs) => rhs,
            None => self.code.air.new_integer(ty.clone(), 0),
        };
        let is_usable = |id: AirId| {
            let is_constant = matches!(
                self.code.air[id],
                Air::Operand(Operand::Float(_) | Operand::Double(_))
            );
            is_constant || self.is_fixed(id)
        };
        (is_usable(lhs) && is_usable(rhs)).then_some(Test { op, ty, lhs, rhs })
    }

    // The phis where both sides meet, and what each gets from either side.
    fn values(
        &self,
        meet: usize,
        sides: &[Side; 2],
    ) -> Option<Vec<(AirId, [AirId; 2])>> {
        let labels = [&sides[0], &sides[1]].map(|s| self.code.label(s.from));
        let mut values = Vec::new();

        for id in &self.code.contents[meet] {
            let Air::Op(Op::Phi { srcs, dst }) = &self.code.air[*id] else {
                continue;
            };
            let [Some(on_true), Some(on_false)] = labels.map(|from| {
                srcs.iter()
                    .find(|(label, _)| self.code.air.label(*label) == from)
                    .map(|(_, src)| *src)
            }) else {
                return None;
            };
            let ty = self.code.air.operand_type(*dst);
            let is_possible = !is_fp_type(&ty)
                && matches!(size_of(&ty), 4 | 8)
                && self.is_fixed(on_true)
                && self.is_fixed(on_false);
            if !is_possible {
                return None;
            }
            values.push((*id, [on_true, on_false]));
        }

        (!values.is_empty() && values.len() <= MAX_VALUES).then_some(values)
    }

    // Whether a value is compared with what it was the last time round a loop, as when
    // looking for the largest of something. That doesn't change often, so it's easy
    // for the processor to guess, and otherwise each time has to wait for the last.
    fn is_running_limit(
        &self,
        test: &Test,
        values: &[(AirId, [AirId; 2])],
    ) -> bool {
        let phis = values.iter().filter_map(|(phi, _)| {
            let op = self.code.air.op(*phi)?;
            self.vars.value(op.target()?)
        });
        let compared: Vec<VarId> = [test.lhs, test.rhs]
            .into_iter()
            .filter_map(|id| self.vars.value(id))
            .collect();

        phis.into_iter().any(|phi| {
            compared
                .iter()
                .any(|var| self.phi_srcs.contains(&(*var, phi)))
        })
    }

    // Whether something is an integer constant, or is set to one by any of these.
    fn is_integer(&self, id: AirId, wanted: u64, ops: &[AirId]) -> bool {
        let copied = self.vars.value(id).and_then(|var| {
            ops.iter().find_map(|op| match self.code.air.op(*op) {
                Some(Op::Copy { src, dst })
                    if self.vars.value(*dst) == Some(var) =>
                {
                    Some(*src)
                }
                _ => None,
            })
        });
        let id = copied.unwrap_or(id);
        matches!(&self.code.air[id],
            Air::Operand(Operand::Integer { value, .. }) if *value == wanted)
    }

    // Replaces the branch at the end of a block, if it can be.
    fn replace(&mut self, branch: usize) -> Option<()> {
        let jump = *self.code.contents[branch].last()?;
        let Some(Op::JumpIf { expr, when, label }) = self.code.air.op(jump)
        else {
            return None;
        };
        let (expr, when, label) = (*expr, *when, self.code.air.label(*label));
        let [a, b] = self.code.blocks[branch].succs[..] else {
            return None;
        };
        let (target, next) = if self.code.label(a) == label {
            (a, b)
        } else {
            (b, a)
        };
        let (on_true, on_false) =
            if when { (target, next) } else { (next, target) };

        let direct = || Side {
            from: branch,
            ops: Vec::new(),
        };
        let (sides, meet) = match (
            self.as_side(branch, on_true),
            self.as_side(branch, on_false),
        ) {
            (Some((x, to)), Some((y, other))) if to == other => ([x, y], to),
            (Some((side, to)), _) if to == on_false => ([side, direct()], to),
            (_, Some((side, to))) if to == on_true => ([direct(), side], to),
            _ => return None,
        };
        let ops = [&sides[0].ops[..], &sides[1].ops[..]].concat();
        let is_copy = |id: &&AirId| {
            matches!(self.code.air.op(**id), Some(Op::Copy { .. }))
        };
        if meet == branch
            || ops.iter().filter(|id| !is_copy(id)).count() > MAX_SIZE
        {
            return None;
        }

        let values = self.values(meet, &sides)?;
        let test = self.test(branch, expr)?;
        if self.is_running_limit(&test, &values) {
            return None;
        }
        let Test { op, ty, lhs, rhs } = test;

        let from = self.code.label_block(branch);
        let to = self.code.label_block(meet);
        self.code.contents[branch].pop();
        self.code.contents[branch].extend(&ops);

        let old_labels = sides.map(|side| self.code.label(side.from));
        for (phi, [on_true, on_false]) in values {
            let Some(Op::Phi { mut srcs, dst }) =
                self.code.air.op(phi).cloned()
            else {
                unreachable!()
            };
            let ty = ty.clone();
            let value = self.code.air.new_var_like(dst, "tmp");
            // A comparison is already one or zero.
            let is_test = self.is_integer(on_true, 1, &ops)
                && self.is_integer(on_false, 0, &ops)
                && size_of(&self.code.air.operand_type(dst)) == 4;
            let choice = if is_test {
                Op::Binary {
                    op,
                    ty,
                    lhs,
                    rhs,
                    dst: value,
                }
            } else {
                Op::Select {
                    op,
                    ty,
                    lhs,
                    rhs,
                    on_true,
                    on_false,
                    dst: value,
                }
            };
            let choice = self.code.air.new_op(choice);
            self.code.contents[branch].push(choice);

            srcs.retain(|(label, _)| {
                !old_labels.contains(&self.code.air.label(*label))
            });
            srcs.push((from, value));
            self.code.air[phi] = Air::Op(Op::Phi { srcs, dst });
        }
        let jump = self.code.air.new_op(Op::Jump(to));
        self.code.contents[branch].push(jump);
        Some(())
    }
}

pub fn run(air: &mut AirArena, body: &mut Vec<AirId>, vars: &Vars) -> bool {
    let code = BlockEditor::new(air, body);
    let mut phi_srcs = HashSet::new();
    for op in code.air.ops(body) {
        if let Op::Phi { srcs, dst } = op
            && let Some(dst) = vars.value(*dst)
        {
            let srcs = srcs.iter().filter_map(|(_, src)| vars.value(*src));
            phi_srcs.extend(srcs.map(|src| (dst, src)));
        }
    }

    let mut chooser = Chooser {
        code,
        vars,
        phi_srcs,
    };
    let nr_blocks = chooser.code.blocks.len();
    let nr_replaced = (0..nr_blocks)
        .filter(|idx| chooser.replace(*idx).is_some())
        .count();
    if nr_replaced == 0 {
        return false;
    }

    *body = chooser.code.finish();
    cfg::remove_unreachable_blocks(air, body);
    true
}
