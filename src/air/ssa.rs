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

// Static single assignment form, where every value is only set in one place.
// A variable which is set more than once is split into a value for each, and
// where different ones could reach the same block a phi picks between them.
//
// Only the variables which can be kept in registers are split. Anything which
// has to be in memory is read and written as it was before.

mod phis;

use std::collections::HashSet;

use crate::air::cfg::{self, Block};
use crate::air::optimise::{VarId, Vars, sources};
use crate::air::tac::*;
use crate::bitset::BitSet;
use crate::types::fits_in_register;

pub use phis::remove_phis;

// Which variables are values, rather than being in memory. Before SSA form is
// built, these are the ones which can be split.
pub(super) fn find_values(
    tac: &TacArena,
    body: &[TacId],
    vars: &Vars,
) -> BitSet {
    let mut is_value: Vec<bool> =
        vars.aliased.iter().map(|aliased| !aliased).collect();

    for (id, var) in &vars.ids {
        if let Tac::Operand(Operand::Pseudo(ty, _)) = &tac[*id]
            && !fits_in_register(ty)
        {
            is_value[*var] = false;
        }
    }

    // Setting part of something isn't the same as setting all of it.
    for id in body {
        if let Tac::Op(
            Op::CopyToOffset { dst: object, .. }
            | Op::CopyFromOffset { src: object, .. },
        ) = &tac[*id]
            && let Some(var) = vars.get(*object)
        {
            is_value[var] = false;
        }
    }

    BitSet::from_flags(&is_value)
}

// The values variables which are live at each end of each block. A phi
// reads its values at the end of the blocks which they come from.
struct Liveness {
    values: BitSet,
    starts: Vec<BitSet>,
    ends: Vec<BitSet>,
}

impl Liveness {
    fn new(
        tac: &TacArena,
        body: &[TacId],
        vars: &Vars,
        blocks: &[Block],
        values: BitSet,
    ) -> Self {
        let none = vec![BitSet::empty(vars.len()); blocks.len()];
        let labels = cfg::label_blocks(tac, body, blocks);
        let get = |id| vars.get(id).filter(|var| values.contains(*var));

        let mut reads = none.clone();
        let mut writes = none.clone();
        let mut ends = none;

        for (idx, block) in blocks.iter().enumerate() {
            for id in &body[block.ops.clone()] {
                let Tac::Op(op) = &tac[*id] else {
                    continue;
                };
                if let Op::Phi { srcs, .. } = op {
                    for (label, src) in srcs {
                        let pred =
                            labels[&cfg::label_idx(tac, *label).unwrap()];
                        if let Some(var) = get(*src) {
                            ends[pred].insert(var);
                        }
                    }
                } else {
                    for var in sources(op).into_iter().filter_map(get) {
                        if !writes[idx].contains(var) {
                            reads[idx].insert(var);
                        }
                    }
                }
                if let Some(var) = op.target().and_then(get) {
                    writes[idx].insert(var);
                }
            }
        }

        let mut starts = reads.clone();
        let mut changed = true;

        while changed {
            changed = false;

            for (idx, block) in blocks.iter().enumerate().rev() {
                for succ in &block.succs {
                    ends[idx].union(&starts[*succ]);
                }

                let mut live = ends[idx].clone();
                live.subtract(&writes[idx]);
                live.union(&reads[idx]);

                if live != starts[idx] {
                    starts[idx] = live;
                    changed = true;
                }
            }
        }

        Self {
            values,
            starts,
            ends,
        }
    }
}

struct Phi {
    var: VarId,
    dst: TacId,
    srcs: Vec<(TacId, TacId)>,
}

struct Builder<'a> {
    tac: &'a mut TacArena,
    vars: Vars,
    blocks: Vec<Block>,
    // Those which need to be split, as they're set more than once or might not
    // have been set at all.
    to_split: Vec<bool>,
    // The phis at the start of each block.
    phis: Vec<Vec<Phi>>,
    // A label for each of the blocks which a phi gets a value from.
    labels: Vec<Option<TacId>>,
    // The values of each variable which reach the current block, with the
    // latest last, and how many there have been.
    values: Vec<Vec<TacId>>,
    nr_values: Vec<usize>,
}

enum Visit {
    Block(usize),
    // Once everything it dominates is done, what a block set goes away.
    Leave(Vec<VarId>),
}

impl Builder<'_> {
    fn alloc_phi(&mut self, var: VarId) -> Phi {
        Phi {
            var,
            dst: self.tac.alloc(Tac::Operand(Operand::Pseudo(
                self.vars.types[var].clone(),
                self.vars.names[var].clone(),
            ))),
            srcs: Vec::new(),
        }
    }

    // Phis go wherever different values of a variable could meet, if it's still
    // going to be used.
    fn place_phis(
        &mut self,
        params: &[TacId],
        body: &[TacId],
        live: &Liveness,
    ) {
        let idoms = cfg::immediate_dominators(&self.blocks);
        let frontiers = cfg::dominance_frontiers(&self.blocks, &idoms);

        let mut set_in: Vec<Vec<usize>> = vec![Vec::new(); self.vars.len()];
        for var in params.iter().filter_map(|id| self.vars.get(*id)) {
            set_in[var].push(0);
        }
        for (idx, block) in self.blocks.iter().enumerate() {
            for id in &body[block.ops.clone()] {
                if let Tac::Op(op) = &self.tac[*id]
                    && let Some(var) =
                        op.target().and_then(|id| self.vars.get(id))
                {
                    set_in[var].push(idx);
                }
            }
        }

        for (var, mut pending) in set_in.into_iter().enumerate() {
            if !self.to_split[var] {
                continue;
            }
            let mut placed = HashSet::new();
            while let Some(idx) = pending.pop() {
                for meet in &frontiers[idx] {
                    if live.starts[*meet].contains(var) && placed.insert(*meet)
                    {
                        let phi = self.alloc_phi(var);
                        self.phis[*meet].push(phi);
                        pending.push(*meet);
                    }
                }
            }
        }
    }

    fn label_sources(&mut self, body: &[TacId], next_label: &mut usize) {
        for idx in 0..self.blocks.len() {
            if self.phis[idx].is_empty() {
                continue;
            }
            for pred in self.blocks[idx].preds.clone() {
                if self.labels[pred].is_some() {
                    continue;
                }
                let first = body[self.blocks[pred].ops.start];
                let label = if cfg::label_idx(self.tac, first).is_some() {
                    first
                } else {
                    *next_label += 1;
                    self.tac.alloc(Tac::Meta(Meta::Label(*next_label - 1)))
                };
                self.labels[pred] = Some(label);
            }
        }
    }

    fn split_var(&self, id: TacId) -> Option<VarId> {
        self.vars.get(id).filter(|var| self.to_split[*var])
    }

    // An operand with the same type as another, but the name of a value.
    fn rename(&mut self, id: TacId, name: String) -> TacId {
        let Tac::Operand(Operand::Pseudo(ty, _)) = &self.tac[id] else {
            unreachable!()
        };
        let ty = ty.clone();
        self.tac.alloc(Tac::Operand(Operand::Pseudo(ty, name)))
    }

    fn new_value(&mut self, var: VarId, dst: TacId) -> TacId {
        self.nr_values[var] += 1;
        let name = format!("{}#{}", self.vars.names[var], self.nr_values[var]);
        let value = self.rename(dst, name);
        self.values[var].push(value);
        value
    }

    // Uses the latest value of a variable. It's left alone if there isn't one.
    fn latest_value(&mut self, id: TacId) -> TacId {
        let Some(value) = self
            .split_var(id)
            .and_then(|var| self.values[var].last().copied())
        else {
            return id;
        };
        let Tac::Operand(Operand::Pseudo(_, name)) = &self.tac[value] else {
            unreachable!()
        };
        let name = name.clone();
        self.rename(id, name)
    }

    fn rename_block(&mut self, body: &[TacId], idx: usize) -> Vec<VarId> {
        let mut set = Vec::new();

        for pos in 0..self.phis[idx].len() {
            let Phi { var, dst, .. } = self.phis[idx][pos];
            self.phis[idx][pos].dst = self.new_value(var, dst);
            set.push(var);
        }

        for id in &body[self.blocks[idx].ops.clone()] {
            let Tac::Op(op) = &self.tac[*id] else {
                continue;
            };
            let is_split = |id| self.split_var(id).is_some();
            if !sources(op).into_iter().chain(op.target()).any(is_split) {
                continue;
            }

            let mut op = op.clone();
            for src in op.sources_mut() {
                *src = self.latest_value(*src);
            }
            if let Some(dst) = op.target_mut()
                && let Some(var) = self.split_var(*dst)
            {
                *dst = self.new_value(var, *dst);
                set.push(var);
            }
            self.tac.arena[id.0] = Tac::Op(op);
        }

        let mut succs = self.blocks[idx].succs.clone();
        succs.sort();
        succs.dedup();
        for succ in succs {
            for phi in &mut self.phis[succ] {
                if let Some(value) = self.values[phi.var].last() {
                    phi.srcs.push((self.labels[idx].unwrap(), *value));
                }
            }
        }

        set
    }

    // Goes down the dominator tree, so that a value is always found before
    // anything which uses it.
    fn rename_values(&mut self, body: &[TacId]) {
        let idoms = cfg::immediate_dominators(&self.blocks);
        let mut dominated = vec![Vec::new(); self.blocks.len()];
        for (idx, idom) in idoms.iter().enumerate().skip(1) {
            dominated[*idom].push(idx);
        }

        let mut pending = vec![Visit::Block(0)];
        while let Some(visit) = pending.pop() {
            match visit {
                Visit::Block(idx) => {
                    let set = self.rename_block(body, idx);
                    pending.push(Visit::Leave(set));
                    pending.extend(
                        dominated[idx].iter().map(|b| Visit::Block(*b)),
                    );
                }
                Visit::Leave(set) => {
                    for var in set {
                        self.values[var].pop();
                    }
                }
            }
        }
    }

    fn finish(self, body: &[TacId]) -> Vec<TacId> {
        let mut new_body = Vec::with_capacity(body.len());

        for ((block, label), phis) in
            self.blocks.iter().zip(self.labels).zip(self.phis)
        {
            let mut ops = &body[block.ops.clone()];
            if cfg::label_idx(self.tac, ops[0]).is_some() {
                new_body.push(ops[0]);
                ops = &ops[1..];
            } else {
                new_body.extend(label);
            }
            for Phi { srcs, dst, .. } in phis {
                new_body.push(self.tac.alloc(Tac::Op(Op::Phi { srcs, dst })));
            }
            new_body.extend(ops);
        }

        new_body
    }
}

pub(super) fn build_function(
    tac: &mut TacArena,
    params: &[TacId],
    body: &mut Vec<TacId>,
    next_label: &mut usize,
) {
    cfg::remove_unreachable_blocks(tac, body);
    let mut blocks = cfg::build(tac, body);

    // Nothing can jump to where the parameters are set.
    if !blocks[0].preds.is_empty() {
        body.insert(0, tac.alloc(Tac::Meta(Meta::Label(*next_label))));
        *next_label += 1;
        blocks = cfg::build(tac, body);
    }

    let vars = Vars::new(tac, params, body);
    let values = find_values(tac, body, &vars);
    let live = Liveness::new(tac, body, &vars, &blocks, values);

    let mut nr_sets = vec![0; vars.len()];
    let mut is_param = vec![false; vars.len()];
    for var in params.iter().filter_map(|id| vars.get(*id)) {
        nr_sets[var] += 1;
        is_param[var] = true;
    }
    for id in body.iter() {
        if let Tac::Op(op) = &tac[*id]
            && let Some(var) = op.target().and_then(|id| vars.get(id))
        {
            nr_sets[var] += 1;
        }
    }

    let to_split: Vec<bool> = (0..vars.len())
        .map(|var| {
            let is_maybe_unset = live.starts[0].contains(var) && !is_param[var];
            live.values.contains(var)
                && (nr_sets[var] > 1 || (nr_sets[var] == 1 && is_maybe_unset))
        })
        .collect();
    if !to_split.contains(&true) {
        return;
    }

    let mut values = vec![Vec::new(); vars.len()];
    for param in params {
        if let Some(var) = vars.get(*param) {
            values[var].push(*param);
        }
    }

    let mut builder = Builder {
        nr_values: vec![0; vars.len()],
        values,
        phis: blocks.iter().map(|_| Vec::new()).collect(),
        labels: vec![None; blocks.len()],
        tac,
        vars,
        blocks,
        to_split,
    };
    builder.place_phis(params, body, &live);
    builder.label_sources(body, next_label);
    builder.rename_values(body);
    *body = builder.finish(body);
}

// Whether every value is set once at most, and before anything can use it.
pub(super) fn is_valid(
    tac: &TacArena,
    params: &[TacId],
    body: &[TacId],
) -> bool {
    if !cfg::are_phis_valid(tac, body) {
        return false;
    }

    let vars = Vars::new(tac, params, body);
    let values = find_values(tac, body, &vars);
    let blocks = cfg::build(tac, body);
    let live = Liveness::new(tac, body, &vars, &blocks, values);
    let mut is_set = vec![false; vars.len()];

    for var in params.iter().filter_map(|id| vars.get(*id)) {
        is_set[var] = true;
    }
    body.iter().all(|id| {
        let Tac::Op(op) = &tac[*id] else {
            return true;
        };
        let Some(var) = op
            .target()
            .and_then(|id| vars.get(id))
            .filter(|var| live.values.contains(*var))
        else {
            return true;
        };
        !std::mem::replace(&mut is_set[var], true)
            && !live.starts[0].contains(var)
    })
}

// Splits variables which are set more than once. It can be used again when more
// of them no longer have to be in memory.
pub fn build(stage: &mut AirStage) {
    let mut next_label = stage.tac.next_label();

    stage.tac.update_functions(|tac, params, body| {
        build_function(tac, params, body, &mut next_label)
    });
}
