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

use crate::air::tac::{Op, Operand, Tac, TacArena, TacId};

// An address which has been worked out, but is still to be used.
struct Address<'a> {
    // Changing any of these would change the address.
    vars: Vec<&'a str>,
    uses_left: usize,
}

// What the variables of a function are used for.
#[derive(Default)]
pub struct Variables {
    // Those which have to stay in memory, as they're used by address.
    pub aliased: HashSet<String>,
    // How many times each is read.
    nr_uses: HashMap<String, usize>,
    // Those which are only used as addresses by instructions which can include
    // them.
    pub foldable: HashSet<String>,
}

impl Variables {
    pub fn new(tac: &TacArena, params: &[TacId], body: &[TacId]) -> Self {
        let aliased = aliased_variables(tac, params, body);
        let nr_uses = count_uses(tac, body);
        let foldable = find_foldable(tac, body, &nr_uses, &aliased);
        Self {
            aliased,
            nr_uses,
            foldable,
        }
    }
}

pub fn uses_va_start(tac: &TacArena, body: &[TacId]) -> bool {
    body.iter()
        .any(|id| matches!(tac[*id], Tac::Op(Op::VaStart { .. })))
}

pub fn pseudo_name(tac: &TacArena, id: TacId) -> Option<&str> {
    match &tac[id] {
        Tac::Operand(Operand::Pseudo { name, .. }) => Some(name),
        _ => None,
    }
}

// A comparison followed by a jump, if nothing else uses its result. It only has
// to be stored otherwise. Also gives whether to jump if it's true, and where to.
pub fn as_compare_and_jump<'a>(
    tac: &'a TacArena,
    id: TacId,
    next: Option<TacId>,
    variables: &Variables,
) -> Option<(&'a Op, bool, TacId)> {
    let (Tac::Op(op), Tac::Op(Op::JumpIf { expr, when, label })) =
        (&tac[id], &tac[next?])
    else {
        return None;
    };
    let result = pseudo_name(tac, op.target()?)?;

    (op.is_comparison()
        && pseudo_name(tac, *expr) == Some(result)
        && variables.nr_uses.get(result) == Some(&1))
    .then(|| (op, *when, *label))
}

// The pointer which an instruction reads or writes through, or adds to.
fn address_used(op: &Op) -> Option<TacId> {
    match op {
        Op::Load { src, .. } => Some(*src),
        Op::Store { dst, .. } => Some(*dst),
        Op::AddPtr { lhs, .. } => Some(*lhs),
        _ => None,
    }
}

// Finds the addresses which can be part of the instructions which use them,
// rather than being put in a register first. All of those have to come before
// the end of the block, and before what the address is made from is changed.
fn find_foldable(
    tac: &TacArena,
    body: &[TacId],
    nr_uses: &HashMap<String, usize>,
    aliased: &HashSet<String>,
) -> HashSet<String> {
    let mut foldable = HashSet::new();
    let mut addresses: HashMap<&str, Address> = HashMap::new();
    let mut nr_address_uses: HashMap<&str, usize> = HashMap::new();

    let ops = || {
        body.iter().map(|id| match &tac[*id] {
            Tac::Op(op) => Some(op),
            _ => None,
        })
    };

    for op in ops().flatten() {
        if let Some(name) = address_used(op).and_then(|p| pseudo_name(tac, p)) {
            *nr_address_uses.entry(name).or_insert(0) += 1;
        }
    }

    for op in ops() {
        let Some(op) = op else {
            // This is a label, so could be reached from somewhere else.
            addresses.clear();
            continue;
        };

        let mut vars = Vec::new();
        if let Op::AddPtr { lhs, rhs, .. } = op {
            vars.extend(pseudo_name(tac, *lhs));
            vars.extend(pseudo_name(tac, *rhs));
        }

        if let Some(name) = address_used(op).and_then(|p| pseudo_name(tac, p))
            && let Some(address) = addresses.get_mut(name)
        {
            vars.extend(&address.vars);
            address.uses_left -= 1;
            if address.uses_left == 0 {
                addresses.remove(name);
                foldable.insert(name.to_string());
            }
        }

        let Some(dst) = op.target().and_then(|dst| pseudo_name(tac, dst))
        else {
            if !op.jump_labels().is_empty() {
                addresses.clear();
            }
            continue;
        };

        addresses.retain(|name, address| {
            *name != dst && !address.vars.contains(&dst)
        });

        if matches!(op, Op::AddPtr { .. } | Op::GetAddr { .. })
            && !aliased.contains(dst)
            && !vars.contains(&dst)
            && let Some(uses) = nr_address_uses.get(dst)
            && nr_uses.get(dst) == Some(uses)
        {
            let uses_left = *uses;
            addresses.insert(dst, Address { vars, uses_left });
        }
    }

    foldable
}

// How many times each variable is read.
fn count_uses(tac: &TacArena, body: &[TacId]) -> HashMap<String, usize> {
    let mut nr_uses = HashMap::new();
    for id in body {
        let Tac::Op(op) = &tac[*id] else {
            continue;
        };
        for src in op.sources() {
            if let Some(name) = pseudo_name(tac, src) {
                *nr_uses.entry(name.to_string()).or_insert(0) += 1;
            }
        }
    }
    nr_uses
}

// The variables which have to stay in memory, as they're used by address.
fn aliased_variables(
    tac: &TacArena,
    params: &[TacId],
    body: &[TacId],
) -> HashSet<String> {
    let mut aliased: HashSet<String> = body
        .iter()
        .filter_map(|id| match &tac[*id] {
            Tac::Op(Op::GetAddr { src, .. }) => Some(*src),
            _ => None,
        })
        .filter_map(|src| pseudo_name(tac, src))
        .map(str::to_string)
        .collect();

    if tac.keep_variables {
        let set = body.iter().filter_map(|id| match &tac[*id] {
            Tac::Op(op) => Some(op),
            _ => None,
        });
        aliased.extend(
            set.flat_map(|op| op.sources().into_iter().chain(op.target()))
                .chain(params.iter().copied())
                .filter_map(|id| pseudo_name(tac, id))
                .filter(|name| tac.is_kept(name))
                .map(str::to_string),
        );
    }

    aliased
}
