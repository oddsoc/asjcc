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

use super::{
    VarId, Vars, is_interchangeable, is_volatile_access, operand_type, sources,
};
use crate::air::cfg;
use crate::air::tac::*;
use crate::bitset::BitSet;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Value {
    Var(VarId),
    Const(u64),
}

// The different copies made by a function. The same copy can be made in more
// than one place.
struct Copies {
    ids: HashMap<(VarId, Value), usize>,
    srcs: Vec<TacId>,
    by_dst: Vec<Vec<usize>>,
    // Those which stop being true when a variable is changed.
    by_var: Vec<Vec<usize>>,
    // Those which can be changed through a pointer or by a call.
    aliased: BitSet,
}

fn value_of(tac: &TacArena, vars: &Vars, id: TacId) -> Option<Value> {
    match &tac[id] {
        Tac::Operand(Operand::Integer { value, .. }) => {
            Some(Value::Const(*value))
        }
        Tac::Operand(Operand::Float(value)) => {
            Some(Value::Const(value.to_bits() as u64))
        }
        Tac::Operand(Operand::Double(value)) => {
            Some(Value::Const(value.to_bits()))
        }
        _ => vars.get(id).map(Value::Var),
    }
}

fn copy_of(
    tac: &TacArena,
    vars: &Vars,
    op: &Op,
) -> Option<(VarId, Value, TacId)> {
    let Op::Copy { src, dst, .. } = op else {
        return None;
    };

    if is_volatile_access(tac, op) {
        return None;
    }

    if !is_interchangeable(&operand_type(tac, *src), &operand_type(tac, *dst)) {
        return None;
    }

    Some((vars.get(*dst)?, value_of(tac, vars, *src)?, *src))
}

impl Copies {
    fn new(tac: &TacArena, body: &[TacId], vars: &Vars) -> Self {
        let mut ids: HashMap<(VarId, Value), usize> = HashMap::new();
        let mut srcs = Vec::new();
        let mut by_dst = vec![Vec::new(); vars.len()];
        let mut by_var = vec![Vec::new(); vars.len()];
        let mut aliased = Vec::new();

        for id in body {
            let Tac::Op(op) = &tac[*id] else {
                continue;
            };
            let Some((dst, value, src)) = copy_of(tac, vars, op) else {
                continue;
            };
            if ids.contains_key(&(dst, value)) {
                continue;
            }

            let copy = srcs.len();
            ids.insert((dst, value), copy);
            srcs.push(src);
            by_dst[dst].push(copy);
            by_var[dst].push(copy);
            let mut is_aliased = vars.aliased[dst];
            if let Value::Var(var) = value {
                by_var[var].push(copy);
                is_aliased |= vars.aliased[var];
            }
            aliased.push(is_aliased);
        }

        Self {
            ids,
            srcs,
            by_dst,
            by_var,
            aliased: BitSet::from_flags(&aliased),
        }
    }

    fn holds(&self, reaching: &BitSet, dst: VarId, value: Value) -> bool {
        self.ids
            .get(&(dst, value))
            .is_some_and(|copy| reaching.contains(*copy))
    }

    // Whether two things are already known to be equal.
    fn is_redundant(
        &self,
        reaching: &BitSet,
        dst: VarId,
        value: Value,
    ) -> bool {
        value == Value::Var(dst)
            || self.holds(reaching, dst, value)
            || matches!(value, Value::Var(src)
                if self.holds(reaching, src, Value::Var(dst)))
    }

    fn update(
        &self,
        tac: &TacArena,
        vars: &Vars,
        op: &Op,
        reaching: &mut BitSet,
    ) {
        let copy = copy_of(tac, vars, op);

        if let Some((dst, value, _)) = copy
            && self.is_redundant(reaching, dst, value)
        {
            return;
        }

        if matches!(
            op,
            Op::Call { .. }
                | Op::Store { .. }
                | Op::VaStart { .. }
                | Op::VaArg { .. }
        ) {
            reaching.subtract(&self.aliased);
        }

        if let Some(dst) = op.target().and_then(|id| vars.get(id)) {
            for copy in &self.by_var[dst] {
                reaching.remove(*copy);
            }
        }

        if let Some((dst, value, _)) = copy {
            reaching.insert(self.ids[&(dst, value)]);
        }
    }

    fn replacement(&self, reaching: &BitSet, var: VarId) -> Option<TacId> {
        self.by_dst[var]
            .iter()
            .find(|copy| reaching.contains(**copy))
            .map(|copy| self.srcs[*copy])
    }
}

// Finds which copies always hold at the start of each block.
fn find_reaching(
    tac: &TacArena,
    body: &[TacId],
    vars: &Vars,
    copies: &Copies,
    blocks: &[cfg::Block],
) -> Vec<BitSet> {
    let nr_copies = copies.srcs.len();
    let mut starts = vec![BitSet::empty(nr_copies); blocks.len()];
    let mut ends = vec![BitSet::full(nr_copies); blocks.len()];
    let mut changed = true;

    while changed {
        changed = false;

        for (idx, block) in blocks.iter().enumerate() {
            // Nothing holds where the function starts, even if it's possible
            // to jump back there.
            if idx != 0 && !block.preds.is_empty() {
                let mut start = BitSet::full(nr_copies);
                for pred in &block.preds {
                    start.intersect(&ends[*pred]);
                }
                starts[idx] = start;
            }

            let mut reaching = starts[idx].clone();
            for id in &body[block.ops.clone()] {
                if let Tac::Op(op) = &tac[*id] {
                    copies.update(tac, vars, op, &mut reaching);
                }
            }

            if reaching != ends[idx] {
                ends[idx] = reaching;
                changed = true;
            }
        }
    }

    starts
}

pub fn run(tac: &mut TacArena, body: &mut Vec<TacId>, vars: &Vars) -> bool {
    let copies = Copies::new(tac, body, vars);
    if copies.srcs.is_empty() {
        return false;
    }

    let blocks = cfg::build(tac, body);
    let starts = find_reaching(tac, body, vars, &copies, &blocks);

    let mut new_body = Vec::with_capacity(body.len());
    let mut changed = false;

    for (block, mut reaching) in blocks.iter().zip(starts) {
        for id in &body[block.ops.clone()] {
            let Tac::Op(op) = &tac[*id] else {
                new_body.push(*id);
                continue;
            };

            if let Some((dst, value, _)) = copy_of(tac, vars, op)
                && copies.is_redundant(&reaching, dst, value)
            {
                changed = true;
                continue;
            }
            new_body.push(*id);

            let new_srcs: Vec<Option<TacId>> = sources(op)
                .into_iter()
                .map(|src| copies.replacement(&reaching, vars.get(src)?))
                .collect();

            copies.update(tac, vars, op, &mut reaching);

            if new_srcs.iter().any(|src| src.is_some())
                && let Tac::Op(op) = &mut tac.arena[id.0]
            {
                for (src, new_src) in op.sources_mut().into_iter().zip(new_srcs)
                {
                    *src = new_src.unwrap_or(*src);
                }
                changed = true;
            }
        }
    }

    *body = new_body;
    changed
}
