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

use std::collections::{BTreeSet, HashMap};

use super::mir::*;
use crate::bitset::BitSet;
use crate::errors::Error;
use crate::walk::Pass;
use crate::walk::mir::MirVisitor;

const GP_REGS: [Register; 12] = [
    Register::Rax,
    Register::Rcx,
    Register::Rdx,
    Register::Rdi,
    Register::Rsi,
    Register::R8,
    Register::R9,
    Register::Rbx,
    Register::R12,
    Register::R13,
    Register::R14,
    Register::R15,
];

const XMM_REGS: [Register; 14] = [
    Register::Xmm0,
    Register::Xmm1,
    Register::Xmm2,
    Register::Xmm3,
    Register::Xmm4,
    Register::Xmm5,
    Register::Xmm6,
    Register::Xmm7,
    Register::Xmm8,
    Register::Xmm9,
    Register::Xmm10,
    Register::Xmm11,
    Register::Xmm12,
    Register::Xmm13,
];

const NR_REGS: usize = GP_REGS.len() + XMM_REGS.len();

fn is_callee_saved(reg: Register) -> bool {
    matches!(
        reg,
        Register::Rbx
            | Register::R12
            | Register::R13
            | Register::R14
            | Register::R15
    )
}

// Something which can hold a value: the registers come first, followed by the
// pseudo registers of the function.
type NodeId = usize;

fn node_reg(node: NodeId) -> Option<Register> {
    GP_REGS.iter().chain(&XMM_REGS).nth(node).copied()
}

fn reg_node(reg: Register) -> Option<NodeId> {
    GP_REGS.iter().chain(&XMM_REGS).position(|r| *r == reg)
}

#[derive(Default)]
struct OpInfo {
    reads: Vec<NodeId>,
    writes: Vec<NodeId>,
    copy: Option<(NodeId, NodeId)>,
}

struct Block {
    ops: std::ops::Range<usize>,
    succs: Vec<usize>,
}

struct Function<'a> {
    stage: &'a MirStage,
    ops: Vec<OpInfo>,
    blocks: Vec<Block>,
    // Indexed by node, after those for the registers.
    pseudos: Vec<usize>,
    nodes: HashMap<usize, NodeId>,
    // The node which each has been merged with, or itself.
    merged: Vec<NodeId>,
}

impl<'a> Function<'a> {
    fn new(stage: &'a MirStage, body: &[MirId]) -> Self {
        let mut func = Self {
            stage,
            ops: Vec::new(),
            blocks: Vec::new(),
            pseudos: Vec::new(),
            nodes: HashMap::new(),
            merged: Vec::new(),
        };

        for id in body {
            let info = match &stage.mir[*id] {
                Mir::Op(op) => func.op_info(op),
                _ => OpInfo::default(),
            };
            func.ops.push(info);
        }

        func.merged = (0..NR_REGS + func.pseudos.len()).collect();
        func.find_blocks(body);
        func
    }

    fn node(&mut self, operand: MirId) -> Option<NodeId> {
        match &self.stage.mir[operand] {
            Mir::Operand(Operand::Reg(reg), _) => reg_node(*reg),
            Mir::Operand(Operand::Pseudo(id), _) => {
                Some(*self.nodes.entry(*id).or_insert_with(|| {
                    self.pseudos.push(*id);
                    NR_REGS + self.pseudos.len() - 1
                }))
            }
            _ => None,
        }
    }

    fn is_fp(&self, node: NodeId) -> bool {
        match self.pseudos.get(node.wrapping_sub(NR_REGS)) {
            Some(id) => self.stage.pseudos[*id].is_fp,
            None => node >= GP_REGS.len(),
        }
    }

    // The registers used for an address are read even when writing to it.
    fn address(&mut self, operand: MirId, info: &mut OpInfo) {
        let (base, index) = match &self.stage.mir[operand] {
            Mir::Operand(Operand::Mem(base, _), _) => (*base, None),
            Mir::Operand(Operand::Idx { base, index, .. }, _) => {
                (*base, Some(*index))
            }
            _ => return,
        };
        info.reads.extend(self.node(base));
        info.reads.extend(index.and_then(|index| self.node(index)));
    }

    fn read(&mut self, operand: MirId, info: &mut OpInfo) {
        info.reads.extend(self.node(operand));
        self.address(operand, info);
    }

    fn write(&mut self, operand: MirId, info: &mut OpInfo) {
        info.writes.extend(self.node(operand));
        self.address(operand, info);
    }

    fn op_info(&mut self, op: &Op) -> OpInfo {
        let mut info = OpInfo::default();
        let regs = |regs: &[Register]| -> Vec<NodeId> {
            regs.iter().filter_map(|reg| reg_node(*reg)).collect()
        };

        match op {
            Op::Mov(src, dst, _) | Op::MovFp(src, dst, _) => {
                self.read(*src, &mut info);
                self.write(*dst, &mut info);
                info.copy = self.node(*src).zip(self.node(*dst));
            }
            Op::Lea(src, dst, _)
            | Op::Movsx(src, dst, _)
            | Op::Movzx(src, dst, _)
            | Op::CvtFpToInt(src, dst, _)
            | Op::CvtFpToFp(src, dst)
            | Op::CvtIntToFp(src, dst, _) => {
                self.read(*src, &mut info);
                self.write(*dst, &mut info);
            }
            // The result is zero whatever it was before.
            Op::Xor(src, dst, _) | Op::XorFp(src, dst, _) if src == dst => {
                self.write(*dst, &mut info);
            }
            Op::Add(src, dst, _)
            | Op::Sub(src, dst, _)
            | Op::Imul(src, dst, _)
            | Op::And(src, dst, _)
            | Op::Or(src, dst, _)
            | Op::Xor(src, dst, _)
            | Op::Shl(src, dst, _)
            | Op::Shr(src, dst, _)
            | Op::Sar(src, dst, _)
            | Op::XorFp(src, dst, _)
            | Op::AddFp(src, dst, _)
            | Op::SubFp(src, dst, _)
            | Op::MulFp(src, dst, _)
            | Op::DivFp(src, dst, _) => {
                self.read(*src, &mut info);
                self.read(*dst, &mut info);
                self.write(*dst, &mut info);
            }
            Op::Cmp(src, dst, _) | Op::CmpFp(src, dst, _) => {
                self.read(*src, &mut info);
                self.read(*dst, &mut info);
            }
            Op::Not(dst, _) | Op::Neg(dst, _) => {
                self.read(*dst, &mut info);
                self.write(*dst, &mut info);
            }
            Op::Setcc { dst, .. } => {
                // Only one byte is written, the rest is left as it was.
                let is_whole = matches!(&self.stage.mir[*dst],
                    Mir::Operand(Operand::Pseudo(id), _)
                        if self.stage.pseudos[*id].size == 1);
                if !is_whole {
                    self.read(*dst, &mut info);
                }
                self.write(*dst, &mut info);
            }
            Op::Idiv(src, _) | Op::Div(src, _) => {
                self.read(*src, &mut info);
                info.reads.extend(regs(&[Register::Rax, Register::Rdx]));
                info.writes.extend(regs(&[Register::Rax, Register::Rdx]));
            }
            Op::Cqo(_) => {
                info.reads.extend(regs(&[Register::Rax]));
                info.writes.extend(regs(&[Register::Rdx]));
            }
            Op::Push(src, _)
            | Op::Fld(src, _)
            | Op::Fild(src, _)
            | Op::Fldcw(src) => self.read(*src, &mut info),
            Op::Pop(dst, _)
            | Op::Fstp(dst, _)
            | Op::Fistp(dst, _)
            | Op::Fnstcw(dst) => self.write(*dst, &mut info),
            Op::Call(func, args) => {
                info.reads = regs(args);
                self.read(*func, &mut info);
                info.writes = (0..NR_REGS)
                    .filter(|n| {
                        node_reg(*n).is_some_and(|r| !is_callee_saved(r))
                    })
                    .collect();
            }
            Op::JmpIndirect(target, _) => self.read(*target, &mut info),
            Op::Ret(results, _) => info.reads = regs(results),
            Op::PushBytes(_)
            | Op::PopBytes(_)
            | Op::Jmp(_)
            | Op::Jcc { .. }
            | Op::Fpu(_) => {}
        }

        info
    }

    fn find_blocks(&mut self, body: &[MirId]) {
        let mir = &self.stage.mir;
        let mut labels: HashMap<MirId, usize> = HashMap::new();
        let mut start = 0;

        for (pos, id) in body.iter().enumerate() {
            let is_label = matches!(&mir[*id], Mir::Meta(Meta::Label(_)));
            let is_end = matches!(
                &mir[*id],
                Mir::Op(
                    Op::Jmp(_)
                        | Op::JmpIndirect(..)
                        | Op::Jcc { .. }
                        | Op::Ret(..)
                )
            );
            let end = if is_end { pos + 1 } else { pos };

            if (is_label || is_end) && start < end {
                self.blocks.push(Block {
                    ops: start..end,
                    succs: Vec::new(),
                });
                start = end;
            }
            if is_label {
                labels.insert(*id, self.blocks.len());
            }
        }
        if start < body.len() {
            self.blocks.push(Block {
                ops: start..body.len(),
                succs: Vec::new(),
            });
        }

        let nr_blocks = self.blocks.len();
        for (idx, block) in self.blocks.iter_mut().enumerate() {
            let (targets, falls_through) = match &mir[body[block.ops.end - 1]] {
                Mir::Op(Op::Jmp(label)) => (std::slice::from_ref(label), false),
                Mir::Op(Op::JmpIndirect(_, targets)) => (&targets[..], false),
                Mir::Op(Op::Jcc { label, .. }) => {
                    (std::slice::from_ref(label), true)
                }
                Mir::Op(Op::Ret(..)) => (&[][..], false),
                _ => (&[][..], true),
            };
            block
                .succs
                .extend(targets.iter().map(|label| labels[label]));
            if falls_through && idx + 1 < nr_blocks {
                block.succs.push(idx + 1);
            }
        }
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
        let mut starts =
            vec![BitSet::empty(self.merged.len()); self.blocks.len()];
        let mut ends = starts.clone();
        let mut changed = true;

        while changed {
            changed = false;

            for (idx, block) in self.blocks.iter().enumerate().rev() {
                for succ in &block.succs {
                    ends[idx].union(&starts[*succ]);
                }

                let mut live = ends[idx].clone();
                for op in self.ops[block.ops.clone()].iter().rev() {
                    self.update_live(op, &mut live);
                }

                if live != starts[idx] {
                    starts[idx] = live;
                    changed = true;
                }
            }
        }

        ends
    }

    fn interference(&self) -> Graph {
        let is_fp: Vec<bool> =
            (0..self.merged.len()).map(|n| self.is_fp(n)).collect();
        let mut edges: Vec<Vec<NodeId>> = vec![Vec::new(); self.merged.len()];
        let mut add_edge = |a: NodeId, b: NodeId| {
            if a != b && is_fp[a] == is_fp[b] {
                edges[a].push(b);
                edges[b].push(a);
            }
        };

        for a in 0..NR_REGS {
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

    // Merges as many copies as possible, returning whether there were any.
    fn coalesce(&mut self, graph: &mut Graph) -> bool {
        let mut changed = false;

        for idx in 0..self.ops.len() {
            let Some((src, dst)) = self.ops[idx].copy else {
                continue;
            };
            let (src, dst) = (self.find(src), self.find(dst));

            if src == dst || graph.edges[src].contains(&dst) {
                continue;
            }

            let nr_colours = nr_regs(self.is_fp(src));
            let keep_src = src < NR_REGS
                || (dst >= NR_REGS
                    && graph.edges[src].len() > graph.edges[dst].len());
            let (keep, merge) = if keep_src { (src, dst) } else { (dst, src) };

            if graph.briggs_test(src, dst, nr_colours)
                || (keep < NR_REGS
                    && graph.george_test(keep, merge, nr_colours))
            {
                self.merged[merge] = keep;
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

    fn spill_costs(&self) -> Vec<usize> {
        let mut costs = vec![0; self.merged.len()];

        for op in &self.ops {
            let nodes: BTreeSet<NodeId> = op
                .reads
                .iter()
                .chain(&op.writes)
                .map(|node| self.find(*node))
                .collect();
            for node in nodes {
                costs[node] += 1;
            }
        }

        costs
    }
}

fn nr_regs(is_fp: bool) -> usize {
    if is_fp { XMM_REGS.len() } else { GP_REGS.len() }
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
        nodes: &[NodeId],
        costs: &[usize],
    ) -> HashMap<NodeId, usize> {
        let nr_colours = nodes.iter().filter(|node| **node < NR_REGS).count();
        let mut degrees: HashMap<NodeId, usize> = nodes
            .iter()
            .map(|node| (*node, self.edges[*node].len()))
            .collect();
        let mut remaining: BTreeSet<NodeId> = nodes.iter().copied().collect();
        let mut easy: Vec<NodeId> = nodes
            .iter()
            .copied()
            .filter(|node| degrees[node] < nr_colours)
            .collect();
        let mut order = Vec::with_capacity(nodes.len());

        while !remaining.is_empty() {
            // When there's nothing which is sure to get a register, set aside
            // what would be the cheapest to spill. It may still get one.
            let node = easy.pop().unwrap_or_else(|| {
                remaining
                    .iter()
                    .copied()
                    .filter(|node| *node >= NR_REGS)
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
                let degree = degrees.get_mut(neighbour).unwrap();
                *degree -= 1;
                if *degree + 1 == nr_colours && remaining.contains(neighbour) {
                    easy.push(*neighbour);
                }
            }
        }

        let mut colours: HashMap<NodeId, usize> = HashMap::new();

        for node in order.into_iter().rev() {
            let used: Vec<usize> = self.edges[node]
                .iter()
                .filter_map(|neighbour| colours.get(neighbour).copied())
                .collect();
            let mut free = (0..nr_colours).filter(|c| !used.contains(c));

            // Keep apart the registers which would have to be saved, so that
            // the others get used first.
            let colour = if node_reg(node).is_some_and(is_callee_saved) {
                free.next_back()
            } else {
                free.next()
            };
            if let Some(colour) = colour {
                colours.insert(node, colour);
            }
        }

        colours
    }
}

#[derive(Clone, Copy)]
enum Location {
    Reg(Register),
    Stack(i32),
}

pub struct RegisterAllocator {
    // Where each pseudo register ended up.
    locations: HashMap<usize, Location>,
}

impl RegisterAllocator {
    pub fn run(stage: &mut MirStage) {
        let mut allocator = Self {
            locations: HashMap::new(),
        };
        allocator
            .walk_roots(stage)
            .expect("register allocator is infallible");
        allocator.replace_pseudos(stage);
    }

    // Returns the registers to save, and how much stack is needed in total.
    fn allocate(
        &mut self,
        stage: &MirStage,
        body: &[MirId],
        mut stack: usize,
        alignment: usize,
    ) -> (Vec<Register>, usize) {
        let mut func = Function::new(stage, body);

        let mut graph = func.interference();
        while func.coalesce(&mut graph) {
            graph = func.interference();
        }

        let costs = func.spill_costs();
        let mut regs: HashMap<NodeId, Register> = HashMap::new();

        for is_fp in [false, true] {
            let nodes: Vec<NodeId> = (0..func.merged.len())
                .filter(|n| func.find(*n) == *n)
                .filter(|n| func.is_fp(*n) == is_fp)
                .collect();
            let colours = graph.colour(&nodes, &costs);
            let by_colour: HashMap<usize, Register> = nodes
                .iter()
                .filter_map(|node| {
                    Some((*colours.get(node)?, node_reg(*node)?))
                })
                .collect();
            regs.extend(colours.iter().map(|(n, c)| (*n, by_colour[c])));
        }

        let mut saved: Vec<Register> = Vec::new();
        let mut slots: HashMap<NodeId, i32> = HashMap::new();

        for (idx, pseudo) in func.pseudos.iter().enumerate() {
            let node = func.find(NR_REGS + idx);
            let location = match regs.get(&node) {
                Some(reg) => {
                    if is_callee_saved(*reg) && !saved.contains(reg) {
                        saved.push(*reg);
                    }
                    Location::Reg(*reg)
                }
                None => {
                    Location::Stack(*slots.entry(node).or_insert_with(|| {
                        stack = stack.next_multiple_of(8) + 8;
                        -(stack as i32)
                    }))
                }
            };
            self.locations.insert(*pseudo, location);
        }

        // The saved registers are pushed after making space for the rest.
        let saved_size = saved.len() * 8;
        let stack =
            (stack + saved_size).next_multiple_of(alignment) - saved_size;

        (saved, stack)
    }

    fn replace_pseudos(&self, stage: &mut MirStage) {
        let arena = &mut stage.mir.arena;
        let rbp =
            alloc_mir(arena, Mir::Operand(Operand::Reg(Register::Rbp), 8));

        for node in arena {
            if let Mir::Operand(operand, _) = node
                && let Operand::Pseudo(id) = operand
                && let Some(location) = self.locations.get(id)
            {
                *operand = match location {
                    Location::Reg(reg) => Operand::Reg(*reg),
                    Location::Stack(off) => Operand::Mem(rbp, *off),
                };
            }
        }
    }
}

impl MirVisitor for RegisterAllocator {
    fn visit_function(
        &mut self,
        stage: &mut MirStage,
        id: MirId,
    ) -> Result<(), Error> {
        let Mir::Object(Object::Function {
            mir,
            stack,
            alignment,
            ..
        }) = &stage.mir[id]
        else {
            unreachable!()
        };

        let (new_saved, new_stack) =
            self.allocate(stage, mir, *stack, *alignment);

        if let Mir::Object(Object::Function { saved, stack, .. }) =
            &mut stage.mir.arena[id.0]
        {
            *saved = new_saved;
            *stack = new_stack;
        }
        Ok(())
    }
}
