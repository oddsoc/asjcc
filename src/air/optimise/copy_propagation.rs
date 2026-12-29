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

use std::collections::{HashMap, HashSet};

use super::split_structs::can_split;
use super::{VarId, Vars, is_interchangeable, is_volatile_access};
use crate::air::cfg;
use crate::air::*;
use crate::bitset::BitSet;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Value {
    Var(VarId),
    Const(u64),
}

// The different copies made by a function. The same copy can be made in more
// than one place.
struct Copies {
    ids: HashMap<(VarId, Value), usize>,
    srcs: Vec<AirId>,
    by_dst: Vec<Vec<usize>>,
    // Those which stop being true when a variable is changed.
    by_var: Vec<Vec<usize>>,
    // Those which can be changed through a pointer or by a call.
    aliased: BitSet,
}

pub(super) fn value_of(
    air: &AirArena,
    vars: &Vars,
    id: AirId,
) -> Option<Value> {
    match &air[id] {
        Air::Operand(Operand::Integer { value, .. }) => {
            Some(Value::Const(*value))
        }
        Air::Operand(Operand::Float(value)) => {
            Some(Value::Const(value.to_bits() as u64))
        }
        Air::Operand(Operand::Double(value)) => {
            Some(Value::Const(value.to_bits()))
        }
        _ => vars.get(id).map(Value::Var),
    }
}

fn copy_of(
    air: &AirArena,
    vars: &Vars,
    op: &Op,
) -> Option<(VarId, Value, AirId)> {
    let Op::Copy { src, dst, .. } = op else {
        return None;
    };

    if is_volatile_access(air, op) {
        return None;
    }

    if !is_interchangeable(&air.operand_type(*src), &air.operand_type(*dst)) {
        return None;
    }

    Some((vars.get(*dst)?, value_of(air, vars, *src)?, *src))
}

impl Copies {
    fn new(air: &AirArena, body: &[AirId], vars: &Vars) -> Self {
        let mut ids: HashMap<(VarId, Value), usize> = HashMap::new();
        let mut srcs = Vec::new();
        let mut by_dst = vec![Vec::new(); vars.len()];
        let mut by_var = vec![Vec::new(); vars.len()];
        let mut aliased = Vec::new();

        for op in air.ops(body) {
            let Some((dst, value, src)) = copy_of(air, vars, op) else {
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
        air: &AirArena,
        vars: &Vars,
        op: &Op,
        reaching: &mut BitSet,
    ) {
        let copy = copy_of(air, vars, op);

        if let Some((dst, value, _)) = copy
            && self.is_redundant(reaching, dst, value)
        {
            return;
        }

        if op.writes_memory() {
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

    fn replacement(&self, reaching: &BitSet, var: VarId) -> Option<AirId> {
        self.by_dst[var]
            .iter()
            .find(|copy| reaching.contains(**copy))
            .map(|copy| self.srcs[*copy])
    }
}

// Finds which copies always hold at the start of each block.
fn find_reaching(
    air: &AirArena,
    body: &[AirId],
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
            for op in air.ops(&body[block.ops.clone()]) {
                copies.update(air, vars, op, &mut reaching);
            }

            if reaching != ends[idx] {
                ends[idx] = reaching;
                changed = true;
            }
        }
    }

    starts
}

// What a value is known to be the same as.
#[derive(Clone, Copy, PartialEq)]
enum Same {
    Unknown,
    As(AirId),
    Nothing,
}

// Finds what each value is the same as, for those which are set by copies and
// phis. Phis can depend on what comes after them in a loop, so to begin with
// anything which hasn't been seen is taken to be whatever's needed.
fn find_same(air: &AirArena, body: &[AirId], vars: &Vars) -> Vec<Same> {
    let mut same = vec![Same::Nothing; vars.len()];
    let mut to_check: Vec<(VarId, Vec<AirId>, AirId)> = Vec::new();

    for (idx, block) in cfg::build(air, body).into_iter().enumerate() {
        // The first block can also be reached by calling the function.
        let nr_preds = block.preds.len() + (idx == 0) as usize;

        for op in air.ops(&body[block.ops.clone()]) {
            let (srcs, dst) = match op {
                Op::Copy { src, dst, .. } => (vec![*src], *dst),
                // One of the blocks before this might not have a value for it.
                Op::Phi { srcs, dst } if srcs.len() == nr_preds => {
                    (srcs.iter().map(|(_, src)| *src).collect(), *dst)
                }
                _ => continue,
            };
            if let Some(var) = vars.value(dst) {
                same[var] = Same::Unknown;
                to_check.push((var, srcs, dst));
            }
        }
    }

    let mut changed = true;
    while changed {
        changed = false;

        for (var, srcs, dst) in &to_check {
            if same[*var] == Same::Nothing {
                continue;
            }

            let mut found = Same::Unknown;
            for src in srcs {
                let src = match vars.get(*src).map(|var| same[var]) {
                    Some(Same::Unknown) => continue,
                    Some(Same::As(src)) => src,
                    Some(Same::Nothing) | None => *src,
                };
                let value = value_of(air, vars, src);
                let is_value = match value {
                    Some(Value::Var(src)) => vars.values.contains(src),
                    Some(Value::Const(_)) => true,
                    None => false,
                };
                if value == Some(Value::Var(*var)) {
                    continue;
                }

                found = match found {
                    Same::Unknown if is_value => Same::As(src),
                    Same::As(other) if value_of(air, vars, other) == value => {
                        found
                    }
                    _ => Same::Nothing,
                };
                if found == Same::Nothing {
                    break;
                }
            }

            if let Same::As(src) = found
                && !is_interchangeable(
                    &air.operand_type(src),
                    &air.operand_type(*dst),
                )
            {
                found = Same::Nothing;
            }

            // It can only be wrong about a phi once, so that this always ends.
            let is_same = match (same[*var], found) {
                (Same::As(old), Same::As(new)) => {
                    value_of(air, vars, old) == value_of(air, vars, new)
                }
                (old, new) => old == new,
            };
            if !is_same {
                if same[*var] != Same::Unknown && srcs.len() > 1 {
                    found = Same::Nothing;
                }
                same[*var] = found;
                changed = true;
            }
        }
    }

    same
}

// Copies of constants and of other values are true wherever they can be used, so
// they're replaced everywhere at once.
fn replace_values(
    air: &mut AirArena,
    body: &mut Vec<AirId>,
    vars: &Vars,
) -> bool {
    let new_srcs: Vec<Option<AirId>> = find_same(air, body, vars)
        .into_iter()
        .map(|same| match same {
            Same::As(src) => Some(src),
            _ => None,
        })
        .collect();
    let latest = |mut id: AirId| {
        while let Some(src) = vars.get(id).and_then(|var| new_srcs[var]) {
            id = src;
        }
        id
    };

    // What sets each value which can be replaced.
    let mut replaced: HashMap<AirId, VarId> = HashMap::new();
    let mut copies = BitSet::empty(vars.len());
    for id in body.iter() {
        if let Some(op) = air.op(*id)
            && let Some(var) = op.target().and_then(|dst| vars.get(dst))
            && new_srcs[var].is_some()
        {
            replaced.insert(*id, var);
            if let Op::Copy { .. } = op {
                copies.insert(var);
            }
        }
    }

    if replaced.is_empty() {
        return false;
    }

    // What a phi gets has to be the last thing its variable was set to, so
    // that they can share a register. That keeps the copies which set it.
    let mut kept = HashSet::new();
    let mut changed = false;
    for id in body.iter().filter(|id| !replaced.contains_key(id)) {
        let Some(op) = air.op_mut(*id) else {
            continue;
        };
        let is_phi = matches!(op, Op::Phi { .. });
        for src in op.sources_mut() {
            let mut new_src = *src;
            while let Some(var) = vars.get(new_src)
                && let Some(next) = new_srcs[var]
            {
                if is_phi && copies.contains(var) {
                    kept.insert(var);
                    break;
                }
                new_src = next;
            }
            changed |= new_src != *src;
            *src = new_src;
        }
    }

    let len = body.len();
    body.retain(|id| replaced.get(id).is_none_or(|var| kept.contains(var)));
    for (id, var) in replaced {
        if kept.contains(&var)
            && let Some(Op::Copy { src, .. }) = air.op_mut(id)
        {
            let new_src = latest(*src);
            changed |= new_src != *src;
            *src = new_src;
        }
    }

    changed || body.len() != len
}

// Finds the values which are always an address in the same variable, along with how
// far into it they are.
fn find_addresses(
    air: &AirArena,
    body: &[AirId],
    vars: &Vars,
) -> HashMap<VarId, (AirId, usize)> {
    let mut addresses: HashMap<VarId, (AirId, usize)> = HashMap::new();
    for op in air.ops(body) {
        let Some(dst) = op.target().and_then(|dst| vars.value(dst)) else {
            continue;
        };
        match op {
            Op::GetAddr { src, .. } => {
                addresses.insert(dst, (*src, 0));
            }
            Op::AddPtr {
                lhs, rhs, scale, ..
            } => {
                if let Some(&(var, start)) =
                    vars.value(*lhs).and_then(|ptr| addresses.get(&ptr))
                    && let Air::Operand(Operand::Integer { ty, value }) =
                        &air[*rhs]
                    && size_of(ty) == size_of(&long_type(true))
                    && let Some(off) = (*value as i64)
                        .checked_mul(*scale as i64)
                        .and_then(|off| start.checked_add_signed(off as isize))
                {
                    addresses.insert(dst, (var, off));
                }
            }
            _ => {}
        }
    }
    addresses
}

// Loading what's at the address of a variable is only a copy from it, and storing
// there is a copy to it. The same goes for part of a variable, if that means it can
// be split.
fn replace_pointers(air: &mut AirArena, body: &[AirId], vars: &Vars) -> bool {
    let addresses = find_addresses(air, body, vars);

    // The variable which a pointer points at, with an offset if this type doesn't
    // use all of it.
    let pointed_at = |air: &AirArena, ptr: AirId, ty: &TypeRef| {
        let (var, off) = *addresses.get(&vars.value(ptr)?)?;
        let var_ty = air.operand_type(var);
        if off == 0
            && !is_array_type(&var_ty)
            && is_interchangeable(ty, &var_ty)
        {
            return Some((var, None));
        }

        let is_local = matches!(air[var], Air::Operand(Operand::Pseudo { .. }));
        let is_inside = off
            .checked_add(size_of(ty))
            .is_some_and(|end| end <= size_of(&var_ty));
        (is_local && is_inside && can_split(&var_ty))
            .then_some((var, Some(off)))
    };

    let mut changed = false;
    for id in body {
        let new_op = match air.op(*id) {
            Some(op) if is_volatile_access(air, op) => None,
            Some(Op::Load { ty, src, dst }) => {
                let (ty, dst) = (ty.clone(), *dst);
                pointed_at(air, *src, &ty).map(|(src, off)| match off {
                    Some(off) => Op::CopyFromOffset { ty, src, off, dst },
                    None => Op::Copy { src, dst },
                })
            }
            Some(Op::Store { ty, src, dst }) => {
                let (ty, src) = (ty.clone(), *src);
                pointed_at(air, *dst, &ty).map(|(dst, off)| match off {
                    Some(off) => Op::CopyToOffset { ty, src, dst, off },
                    None => Op::Copy { src, dst },
                })
            }
            _ => None,
        };
        if let Some(op) = new_op {
            air[*id] = Air::Op(op);
            changed = true;
        }
    }
    changed
}

pub fn run(air: &mut AirArena, body: &mut Vec<AirId>, vars: &Vars) -> bool {
    let mut changed = replace_values(air, body, vars);
    changed |= replace_pointers(air, body, vars);
    replace_in_memory(air, body, vars) || changed
}

// What's in memory can change, so copies to and from there are only true until
// it does.
fn replace_in_memory(
    air: &mut AirArena,
    body: &mut Vec<AirId>,
    vars: &Vars,
) -> bool {
    let copies = Copies::new(air, body, vars);
    if copies.srcs.is_empty() {
        return false;
    }

    let blocks = cfg::build(air, body);
    let starts = find_reaching(air, body, vars, &copies, &blocks);

    let mut new_body = Vec::with_capacity(body.len());
    let mut changed = false;

    for (block, mut reaching) in blocks.iter().zip(starts) {
        for id in &body[block.ops.clone()] {
            let Some(op) = air.op(*id) else {
                new_body.push(*id);
                continue;
            };

            if let Some((dst, value, _)) = copy_of(air, vars, op)
                && copies.is_redundant(&reaching, dst, value)
            {
                changed = true;
                continue;
            }
            new_body.push(*id);

            // A phi reads its values before getting here, and never from memory.
            let srcs = match op {
                Op::Phi { .. } => Vec::new(),
                _ => op.sources(),
            };
            let new_srcs: Vec<Option<AirId>> = srcs
                .into_iter()
                .map(|src| copies.replacement(&reaching, vars.get(src)?))
                .collect();

            copies.update(air, vars, op, &mut reaching);

            if new_srcs.iter().any(|src| src.is_some())
                && let Some(op) = air.op_mut(*id)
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
