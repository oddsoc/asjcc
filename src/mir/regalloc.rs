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

// Chooses which registers values are kept in, whatever the registers are.

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use crate::bitset::BitSet;
use crate::flow::{self, Block, Flow};

// How many times more often what's in a loop is taken to be used, and the limit when
// one is inside another.
const LOOP_WEIGHT: usize = 8;
const MAX_WEIGHT: usize = 1 << 15;

// How much something which can be made again has to be used to be kept over a call.
const MIN_SAVED_COST: usize = 5;

// Something which can hold a value: the registers come first, followed by the
// pseudo registers of the function.
pub type NodeId = usize;

// The registers which can be chosen, in the order that they're chosen in. Those which
// would have to be saved are last.
pub struct Registers<R: 'static> {
    pub int: &'static [R],
    pub fp: &'static [R],
    pub is_callee_saved: fn(R) -> bool,
}

impl<R: Copy + PartialEq> Registers<R> {
    fn len(&self) -> usize {
        self.int.len() + self.fp.len()
    }

    // The nodes of one kind of register.
    fn range(&self, is_fp: bool) -> Range<NodeId> {
        if is_fp {
            self.int.len()..self.len()
        } else {
            0..self.int.len()
        }
    }

    fn reg(&self, node: NodeId) -> Option<R> {
        self.int.iter().chain(self.fp).nth(node).copied()
    }

    fn is_callee_saved(&self, node: NodeId) -> bool {
        self.reg(node).is_some_and(self.is_callee_saved)
    }

    // Registers which are only used for one thing don't have a node.
    pub fn node(&self, reg: R) -> Option<NodeId> {
        self.int.iter().chain(self.fp).position(|r| *r == reg)
    }

    pub fn nodes(&self, regs: &[R]) -> Vec<NodeId> {
        regs.iter().filter_map(|reg| self.node(*reg)).collect()
    }

    pub fn pseudo_node(&self, id: usize) -> NodeId {
        self.len() + id
    }

    // What a call could leave with another value.
    pub fn lost_by_call(&self) -> Vec<NodeId> {
        (0..self.len())
            .filter(|node| !self.is_callee_saved(*node))
            .collect()
    }
}

// A value which has yet to be given a register or a place on the stack.
#[derive(Debug, Clone, Copy)]
pub struct Pseudo {
    pub size: usize,
    pub is_fp: bool,
}

// What an instruction does with registers.
#[derive(Default)]
pub struct OpInfo {
    pub reads: Vec<NodeId>,
    pub writes: Vec<NodeId>,
    // The source and destination, if all it does is copy one to the other.
    pub copy: Option<(NodeId, NodeId)>,
}

#[derive(Clone, Copy)]
pub enum Location<R> {
    Reg(R),
    // The number of its slot on the stack, starting with those which are used the most.
    // Others can have the same one if they're never needed at the same time.
    Stack(usize),
    // Nowhere, as it's made again each time it's needed.
    Remade,
}

// Where each pseudo register is kept, and how many slots that takes.
pub struct Allocation<R> {
    pub locations: Vec<Location<R>>,
    pub nr_slots: usize,
}

struct Function<'a, R: 'static> {
    regs: &'a Registers<R>,
    ops: Vec<OpInfo>,
    blocks: Vec<Block>,
    // These have something for each node.
    is_fp: Vec<bool>,
    // Whether it can be made again.
    is_remakeable: Vec<bool>,
    // The node which it has been merged with, or itself.
    merged: Vec<NodeId>,
}

// Finds where to keep each pseudo register of a function, given what each
// instruction does.
pub fn allocate<R: Copy + PartialEq>(
    regs: &Registers<R>,
    code: impl Iterator<Item = (OpInfo, Flow)>,
    pseudos: &[Pseudo],
    is_remakeable: impl Fn(usize) -> bool,
) -> Allocation<R> {
    let (ops, flow): (Vec<OpInfo>, Vec<Flow>) = code.unzip();
    let nr_nodes = regs.len() + pseudos.len();
    let mut func = Function {
        regs,
        ops,
        blocks: flow::find_blocks(&flow),
        is_fp: (0..regs.len())
            .map(|node| regs.range(true).contains(&node))
            .chain(pseudos.iter().map(|pseudo| pseudo.is_fp))
            .collect(),
        is_remakeable: (0..nr_nodes)
            .map(|node| {
                node.checked_sub(regs.len()).is_some_and(&is_remakeable)
            })
            .collect(),
        merged: (0..nr_nodes).collect(),
    };

    let chosen = func.choose_registers();
    let slots = func.choose_slots(&chosen);

    let locations = (regs.len()..nr_nodes)
        .map(|node| {
            let node = func.find(node);
            match chosen.get(&node) {
                Some(reg) => Location::Reg(regs.reg(*reg).unwrap()),
                None if func.is_remakeable[node] => Location::Remade,
                None => Location::Stack(slots[&node]),
            }
        })
        .collect();
    Allocation {
        locations,
        nr_slots: slots.values().max().map_or(0, |slot| slot + 1),
    }
}

impl<R: Copy + PartialEq> Function<'_, R> {
    // Finds which registers to use for as many of the nodes as possible.
    fn choose_registers(&mut self) -> HashMap<NodeId, NodeId> {
        let regs = self.regs;
        let is_fp = self.is_fp.clone();
        let is_same_kind = |a: NodeId, b: NodeId| is_fp[a] == is_fp[b];
        let is_safe = |graph: &Graph, keep: NodeId, merge: NodeId| {
            let nr_colours = regs.range(is_fp[keep]).len();
            graph.briggs_test(keep, merge, nr_colours)
                || (keep < regs.len()
                    && graph.george_test(keep, merge, nr_colours))
        };
        let mut graph = self.interference(is_same_kind);
        while self.coalesce(&mut graph, is_safe) {
            graph = self.interference(is_same_kind);
        }

        let costs = self.spill_costs();
        let copies = self.copies();
        let mut chosen: HashMap<NodeId, NodeId> = HashMap::new();
        for kind in [false, true] {
            let nodes: Vec<NodeId> = (regs.len()..self.merged.len())
                .filter(|n| self.find(*n) == *n && is_fp[*n] == kind)
                .collect();
            chosen.extend(graph.colour(
                regs.range(kind),
                &nodes,
                &costs,
                &copies,
            ));
        }

        // What can be made again isn't worth saving a register for unless it's used
        // often, since that has to be stored and loaded.
        let is_cheap = |node: NodeId| {
            self.is_remakeable[node] && costs[node] < MIN_SAVED_COST
        };
        let saved: BTreeSet<NodeId> = chosen
            .iter()
            .filter(|(node, _)| **node >= regs.len() && !is_cheap(**node))
            .map(|(_, reg)| *reg)
            .collect();
        chosen.retain(|node, reg| {
            !is_cheap(*node)
                || !regs.is_callee_saved(*reg)
                || saved.contains(reg)
        });
        chosen
    }

    // Finds which slots on the stack to use for the nodes which didn't get a register,
    // in the same way, but starting with those which are used the most.
    fn choose_slots(
        &mut self,
        chosen: &HashMap<NodeId, NodeId>,
    ) -> HashMap<NodeId, usize> {
        let is_on_stack: Vec<bool> = (0..self.merged.len())
            .map(|node| !chosen.contains_key(&self.find(node)))
            .collect();
        let are_on_stack =
            |a: NodeId, b: NodeId| is_on_stack[a] && is_on_stack[b];
        // There can be as many slots as it takes, so any copy can be merged.
        let mut graph = self.interference(are_on_stack);
        self.coalesce(&mut graph, |_, a, b| are_on_stack(a, b));

        let costs = self.spill_costs();
        let copies = self.copies();
        let mut nodes: Vec<NodeId> = (0..self.merged.len())
            .filter(|node| self.find(*node) == *node)
            .filter(|node| is_on_stack[*node] && !self.is_remakeable[*node])
            .collect();
        nodes.sort_by_key(|node| Reverse(costs[*node]));

        let mut slots: HashMap<NodeId, usize> = HashMap::new();
        for node in nodes {
            let slot = graph.first_free(node, 0.., &copies[node], &slots);
            slots.insert(node, slot.unwrap());
        }
        slots
    }

    fn find(&self, mut node: NodeId) -> NodeId {
        while self.merged[node] != node {
            node = self.merged[node];
        }
        node
    }

    fn update_live(&self, op: &OpInfo, live: &mut BitSet) {
        for node in &op.writes {
            live.remove(self.find(*node));
        }
        for node in &op.reads {
            live.insert(self.find(*node));
        }
    }

    // Finds what's live at the end of each block.
    fn find_live(&self) -> Vec<BitSet> {
        let none = vec![BitSet::empty(self.merged.len()); self.blocks.len()];
        let live = flow::find_live(&self.blocks, none, |idx, live| {
            for op in self.ops[self.blocks[idx].ops.clone()].iter().rev() {
                self.update_live(op, live);
            }
        });

        live.ends
    }

    // Finds which nodes are needed at the same time as each other, out of the pairs
    // which it matters for.
    fn interference(&self, matters: impl Fn(NodeId, NodeId) -> bool) -> Graph {
        let mut edges: Vec<Vec<NodeId>> = vec![Vec::new(); self.merged.len()];
        let mut add_edge = |a: NodeId, b: NodeId| {
            if a != b && matters(a, b) {
                edges[a].push(b);
                edges[b].push(a);
            }
        };

        for a in 0..self.regs.len() {
            for b in 0..a {
                add_edge(a, b);
            }
        }

        for (block, mut live) in self.blocks.iter().zip(self.find_live()) {
            for op in self.ops[block.ops.clone()].iter().rev() {
                // Being a copy of each other isn't a reason to be apart.
                let src = op.copy.map(|(src, _)| self.find(src));

                for dst in &op.writes {
                    let dst = self.find(*dst);
                    for node in live.iter() {
                        if Some(node) != src {
                            add_edge(node, dst);
                        }
                    }
                }

                self.update_live(op, &mut live);
            }
        }

        Graph {
            edges: edges.into_iter().map(BTreeSet::from_iter).collect(),
        }
    }

    // Merges as many copies as are safe to, returning whether there were any.
    fn coalesce(
        &mut self,
        graph: &mut Graph,
        is_safe: impl Fn(&Graph, NodeId, NodeId) -> bool,
    ) -> bool {
        let mut changed = false;

        for idx in 0..self.ops.len() {
            let Some((src, dst)) = self.ops[idx].copy else {
                continue;
            };
            let (src, dst) = (self.find(src), self.find(dst));

            if src == dst || graph.edges[src].contains(&dst) {
                continue;
            }

            let keep_src = src < self.regs.len()
                || (dst >= self.regs.len()
                    && graph.edges[src].len() > graph.edges[dst].len());
            let (keep, merge) = if keep_src { (src, dst) } else { (dst, src) };

            if is_safe(graph, keep, merge) {
                self.merged[merge] = keep;
                self.is_remakeable[keep] = false;
                graph.merge(keep, merge);
                changed = true;
            }
        }

        // What's now a copy from something to itself does nothing.
        for idx in 0..self.ops.len() {
            if let Some((src, dst)) = self.ops[idx].copy
                && self.find(src) == self.find(dst)
            {
                self.ops[idx] = OpInfo::default();
            }
        }

        changed
    }

    // What each node is copied to or from.
    fn copies(&self) -> Vec<Vec<NodeId>> {
        let mut copies = vec![Vec::new(); self.merged.len()];
        for (src, dst) in self.ops.iter().filter_map(|op| op.copy) {
            let (src, dst) = (self.find(src), self.find(dst));
            copies[src].push(dst);
            copies[dst].push(src);
        }
        copies
    }

    // How often each node is likely to be used, if every loop goes round a few
    // times.
    fn spill_costs(&self) -> Vec<usize> {
        let mut costs = vec![0; self.merged.len()];
        let mut weights = vec![1; self.ops.len()];
        for each in flow::find_loops(&self.blocks) {
            for idx in each.blocks.iter() {
                for weight in &mut weights[self.blocks[idx].ops.clone()] {
                    *weight = MAX_WEIGHT.min(*weight * LOOP_WEIGHT);
                }
            }
        }

        for (op, weight) in self.ops.iter().zip(weights) {
            let nodes: BTreeSet<NodeId> = op
                .reads
                .iter()
                .chain(&op.writes)
                .map(|node| self.find(*node))
                .collect();
            for node in nodes {
                costs[node] += weight;
            }
        }

        costs
    }
}

struct Graph {
    edges: Vec<BTreeSet<NodeId>>,
}

impl Graph {
    fn add_edge(&mut self, a: NodeId, b: NodeId) {
        self.edges[a].insert(b);
        self.edges[b].insert(a);
    }

    fn merge(&mut self, keep: NodeId, merge: NodeId) {
        for node in std::mem::take(&mut self.edges[merge]) {
            self.edges[node].remove(&merge);
            self.add_edge(node, keep);
        }
    }

    // The merged node can be coloured if it won't have too many neighbours
    // which are themselves hard to colour.
    fn briggs_test(&self, a: NodeId, b: NodeId, nr_colours: usize) -> bool {
        // There can be thousands of neighbours, so stop at the last that counts.
        self.edges[a]
            .union(&self.edges[b])
            .filter(|node| {
                let edges = &self.edges[**node];
                edges.len() > nr_colours
                    || (edges.len() == nr_colours
                        && !(edges.contains(&a) && edges.contains(&b)))
            })
            .nth(nr_colours - 1)
            .is_none()
    }

    // Nothing gets harder to colour if the register already interferes with
    // everything that matters.
    fn george_test(
        &self,
        reg: NodeId,
        node: NodeId,
        nr_colours: usize,
    ) -> bool {
        self.edges[node].iter().all(|neighbour| {
            self.edges[*neighbour].len() < nr_colours
                || self.edges[*neighbour].contains(&reg)
        })
    }

    // Picks a register for as many nodes as possible.
    fn colour(
        &self,
        regs: Range<NodeId>,
        nodes: &[NodeId],
        costs: &[usize],
        copies: &[Vec<NodeId>],
    ) -> HashMap<NodeId, NodeId> {
        let mut degrees: HashMap<NodeId, usize> = nodes
            .iter()
            .map(|node| (*node, self.edges[*node].len()))
            .collect();
        let mut remaining: BTreeSet<NodeId> = nodes.iter().copied().collect();
        let mut easy: Vec<NodeId> = nodes
            .iter()
            .copied()
            .filter(|node| degrees[node] < regs.len())
            .collect();
        let mut order = Vec::with_capacity(nodes.len());

        while !remaining.is_empty() {
            // When there's nothing which is sure to get a register, set aside
            // what would be the cheapest to spill. It may still get one.
            let node = easy.pop().unwrap_or_else(|| {
                remaining
                    .iter()
                    .copied()
                    .min_by(|a, b| {
                        let a_cost = costs[*a] as f64 / degrees[a] as f64;
                        let b_cost = costs[*b] as f64 / degrees[b] as f64;
                        a_cost.total_cmp(&b_cost)
                    })
                    .unwrap()
            });

            remaining.remove(&node);
            order.push(node);

            for neighbour in &self.edges[node] {
                let Some(degree) = degrees.get_mut(neighbour) else {
                    continue;
                };
                *degree -= 1;
                if *degree + 1 == regs.len() && remaining.contains(neighbour) {
                    easy.push(*neighbour);
                }
            }
        }

        let mut chosen: HashMap<NodeId, NodeId> =
            regs.clone().map(|reg| (reg, reg)).collect();

        for node in order.into_iter().rev() {
            let reg =
                self.first_free(node, regs.clone(), &copies[node], &chosen);
            if let Some(reg) = reg {
                chosen.insert(node, reg);
            }
        }

        chosen
    }

    // Finds the first place which has nothing in it that's needed at the same time as
    // a node. The places of what it's copied to or from are tried before any others,
    // since the copies then do nothing.
    fn first_free(
        &self,
        node: NodeId,
        places: impl Iterator<Item = usize>,
        copies: &[NodeId],
        chosen: &HashMap<NodeId, usize>,
    ) -> Option<usize> {
        let used: Vec<usize> = self.edges[node]
            .iter()
            .filter_map(|neighbour| chosen.get(neighbour).copied())
            .collect();
        copies
            .iter()
            .filter_map(|other| chosen.get(other).copied())
            .chain(places)
            .find(|place| !used.contains(place))
    }
}
