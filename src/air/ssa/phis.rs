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

use super::find_live;
use crate::air::cfg::{self, Block};
use crate::air::optimise::{VarId, Vars, is_interchangeable};
use crate::air::*;
use crate::bitset::BitSet;
use crate::flow::Live;

// Sets of values which can share a name, as they're never needed at once.
struct Names {
    // The set which each value has been merged with, or itself.
    merged: Vec<VarId>,
    members: Vec<Vec<VarId>>,
    // The values which can't be in the same set. This is only known for those
    // which are used by phis.
    conflicts: Vec<BitSet>,
    in_phis: BitSet,
}

impl Names {
    fn new(nr_vars: usize, in_phis: BitSet) -> Self {
        let conflicts = (0..nr_vars)
            .map(|var| {
                BitSet::empty(if in_phis.contains(var) { nr_vars } else { 0 })
            })
            .collect();

        Self {
            merged: (0..nr_vars).collect(),
            members: (0..nr_vars).map(|var| vec![var]).collect(),
            conflicts,
            in_phis,
        }
    }

    fn find(&self, mut var: VarId) -> VarId {
        while self.merged[var] != var {
            var = self.merged[var];
        }
        var
    }

    // Records that a value is set while others are needed.
    fn add_conflicts(&mut self, var: VarId, live: &BitSet) {
        if !self.in_phis.contains(var) {
            return;
        }

        let mut live = live.clone();
        live.intersect(&self.in_phis);
        live.remove(var);
        for other in live.iter() {
            self.conflicts[other].insert(var);
        }
        self.conflicts[var].union(&live);
    }

    fn find_conflicts(
        &mut self,
        air: &AirArena,
        params: &[AirId],
        body: &[AirId],
        vars: &Vars,
        blocks: &[Block],
        live: &Live,
    ) {
        for (idx, block) in blocks.iter().enumerate() {
            let mut live = live.ends[idx].clone();
            let mut phis = Vec::new();

            for id in body[block.ops.clone()].iter().rev() {
                let Some(op) = air.op(*id) else {
                    continue;
                };
                let dst = op.target().and_then(|id| vars.value(id));
                if let Op::Phi { .. } = op {
                    phis.extend(dst);
                    continue;
                }

                let srcs: Vec<Option<VarId>> =
                    op.sources().into_iter().map(|id| vars.value(id)).collect();

                if let Some(dst) = dst {
                    live.remove(dst);
                    // What an instruction reads can still be needed after it
                    // has started to write its result.
                    let mut needed = live.clone();
                    for src in srcs.iter().skip(nr_read_first(op)).flatten() {
                        needed.insert(*src);
                    }
                    // Neither is ever set again, so they stay the same.
                    if let Op::Copy { .. } = op
                        && let Some(src) = srcs[0]
                    {
                        needed.remove(src);
                    }
                    self.add_conflicts(dst, &needed);
                }
                srcs.iter().flatten().for_each(|src| live.insert(*src));
            }

            // These are all set at the same time, as are the parameters.
            if idx == 0 {
                phis.extend(params.iter().filter_map(|id| vars.value(*id)));
            }
            phis.iter().for_each(|var| live.insert(*var));
            for var in phis {
                self.add_conflicts(var, &live);
            }
        }
    }

    // Gives two values the same name if possible.
    fn merge(&mut self, a: VarId, b: VarId) {
        let (a, b) = (self.find(a), self.find(b));
        if a == b
            || self.members[b]
                .iter()
                .any(|m| self.conflicts[a].contains(*m))
        {
            return;
        }

        // Parameters come first, and have to keep their names.
        let (keep, merge) = (a.min(b), a.max(b));
        self.merged[merge] = keep;
        let members = std::mem::take(&mut self.members[merge]);
        self.members[keep].extend(members);
        let conflicts =
            std::mem::replace(&mut self.conflicts[merge], BitSet::empty(0));
        self.conflicts[keep].union(&conflicts);
    }
}

// How many of the things an instruction reads are always finished with before it
// starts to write its result.
fn nr_read_first(op: &Op) -> usize {
    match op {
        Op::Call { args, .. } => args.len() + 1,
        Op::VaArg { .. } => 0,
        _ => 1,
    }
}

struct PhiRemover<'a> {
    air: &'a mut AirArena,
    vars: Vars,
    names: Names,
    next_tmp: usize,
}

impl PhiRemover<'_> {
    fn name(&self, id: AirId) -> Option<VarId> {
        self.vars.get(id).map(|var| self.names.find(var))
    }

    fn copy(&mut self, src: AirId, dst: AirId) -> AirId {
        self.air.alloc(Air::Op(Op::Copy { src, dst }))
    }

    // Makes copies which act as if they all happen at once.
    fn copy_all(&mut self, mut copies: Vec<(AirId, AirId)>) -> Vec<AirId> {
        let mut ops = Vec::new();

        while let Some((_, first_dst)) = copies.first().copied() {
            let ready = copies.iter().position(|(_, dst)| {
                let dst = self.name(*dst);
                copies.iter().all(|(src, _)| self.name(*src) != dst)
            });

            if let Some(pos) = ready {
                let (src, dst) = copies.remove(pos);
                ops.push(self.copy(src, dst));
                continue;
            }

            // They go round in a circle, so keep one of the old values.
            let ty = self.air.operand_type(first_dst);
            let name = format!(".phi.{}", self.next_tmp);
            self.next_tmp += 1;
            let tmp = self.air.alloc(Air::Operand(Operand::pseudo(ty, name)));
            ops.push(self.copy(first_dst, tmp));

            let old = self.name(first_dst);
            for (src, _) in &mut copies {
                if self.name(*src) == old {
                    *src = tmp;
                }
            }
        }

        ops
    }

    // The copies to make when going from one block to another.
    fn copies_between(
        &mut self,
        body: &[AirId],
        from: &Block,
        to: &Block,
    ) -> Vec<AirId> {
        let from = self.air.label(body[from.ops.start]);
        let mut copies = Vec::new();

        for id in &body[to.ops.clone()] {
            let Air::Op(Op::Phi { srcs, dst }) = &self.air[*id] else {
                continue;
            };
            let src = srcs
                .iter()
                .find(|(label, _)| self.air.label(*label) == from);
            if let Some((_, src)) = src
                && self.name(*src) != self.name(*dst)
            {
                copies.push((*src, *dst));
            }
        }

        self.copy_all(copies)
    }

    fn rename(&mut self) {
        let mut names = HashMap::new();
        for (id, var) in &self.vars.ids {
            if self.names.merged[*var] == *var
                && let Air::Operand(Operand::Pseudo { name, .. }) =
                    &self.air[*id]
            {
                names.insert(*var, name.clone());
            }
        }

        for (id, var) in &self.vars.ids {
            let new_var = self.names.find(*var);
            if new_var != *var
                && let Air::Operand(Operand::Pseudo { name, .. }) =
                    &mut self.air.arena[id.0]
            {
                name.clone_from(&names[&new_var]);
            }
        }
    }

    // Copies go at the end of a block which only leads to one other. If it can
    // go elsewhere then they go in a new block between the two.
    fn replace_phis(&mut self, body: &[AirId], blocks: &[Block]) -> Vec<AirId> {
        let mut new_body = Vec::with_capacity(body.len());
        let mut new_blocks = Vec::new();

        for (idx, block) in blocks.iter().enumerate() {
            new_body.extend(
                body[block.ops.clone()]
                    .iter()
                    .filter(|id| !self.air[**id].is_phi()),
            );

            let last = body[block.ops.end - 1];
            let targets = cfg::jump_targets(self.air, last);

            for succ in block.succs.iter().copied() {
                let copies = self.copies_between(body, block, &blocks[succ]);
                if copies.is_empty() {
                    continue;
                }

                if let Air::Op(Op::Jump(_)) = &self.air[last] {
                    new_body
                        .splice(new_body.len() - 1..new_body.len() - 1, copies);
                    continue;
                }

                let target = self.air.label(body[blocks[succ].ops.start]);
                if target.is_some_and(|label| targets.contains(&label)) {
                    let label = self.air.new_label();
                    let jump = self
                        .air
                        .alloc(Air::Op(Op::Jump(body[blocks[succ].ops.start])));
                    new_blocks.push(label);
                    new_blocks.extend(&copies);
                    new_blocks.push(jump);
                    self.redirect(last, target, label);
                }

                let falls_through = succ == idx + 1
                    && !matches!(&self.air[last], Air::Op(Op::Switch { .. }));
                if falls_through {
                    new_body.extend(copies);
                }
            }
        }

        new_body.extend(new_blocks);
        cfg::remove_useless_labels(self.air, &mut new_body);
        new_body
    }

    fn redirect(&mut self, jump: AirId, from: Option<usize>, to: AirId) {
        let mut op = self.air.op(jump).unwrap().clone();
        for label in op.jump_labels_mut() {
            if self.air.label(*label) == from {
                *label = to;
            }
        }
        self.air.arena[jump.0] = Air::Op(op);
    }
}

fn remove_from_function(
    air: &mut AirArena,
    params: &[AirId],
    body: &mut Vec<AirId>,
) {
    let is_phi = |id: &AirId| air[*id].is_phi();
    if !body.iter().any(is_phi) {
        return;
    }

    let vars = Vars::new(air, params, body);
    let mut in_phis = BitSet::empty(vars.len());
    let mut pairs = Vec::new();

    let phis = air.ops(body).filter_map(|op| match op {
        Op::Phi { srcs, dst } => Some((srcs, *dst)),
        _ => None,
    });
    for (srcs, dst) in phis {
        let dst_ty = air.operand_type(dst);
        let dst = vars.get(dst).unwrap();
        in_phis.insert(dst);
        for (_, src) in srcs {
            if let Some(var) = vars.value(*src)
                && is_interchangeable(&air.operand_type(*src), &dst_ty)
            {
                in_phis.insert(var);
                pairs.push((dst, var));
            }
        }
    }

    let blocks = cfg::build(air, body);
    let live = find_live(air, body, &vars, &blocks);
    let mut names = Names::new(vars.len(), in_phis);
    names.find_conflicts(air, params, body, &vars, &blocks, &live);
    for (dst, src) in pairs {
        names.merge(dst, src);
    }

    let mut remover = PhiRemover {
        air,
        vars,
        names,
        next_tmp: 0,
    };
    *body = remover.replace_phis(body, &blocks);
    remover.rename();
}

// Replaces phis with copies, for when generating code. Most of the copies
// aren't needed, as the values can share a name.
pub fn remove_phis(stage: &mut AirStage) {
    stage.air.update_functions(remove_from_function);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::set_abi;
    use crate::air::ssa::build;
    use crate::ast::BinaryOp;
    use crate::symtab::Inlining;
    use crate::target::Target;
    use crate::types::int_type;

    // Builds and runs functions with a few kinds of instruction.
    struct Code {
        stage: AirStage,
        params: Vec<AirId>,
        body: Vec<AirId>,
    }

    impl Code {
        fn new(params: &[&str]) -> Self {
            set_abi(Target::default().abi());
            let mut code = Self {
                stage: AirStage {
                    air: AirArena::default(),
                    debug: None,
                },
                params: Vec::new(),
                body: Vec::new(),
            };
            code.params = params.iter().map(|name| code.var(name)).collect();
            code
        }

        fn var(&mut self, name: &str) -> AirId {
            let var = Operand::pseudo(int_type(true), name.to_string());
            self.stage.air.alloc(Air::Operand(var))
        }

        fn constant(&mut self, value: u64) -> AirId {
            let ty = int_type(true);
            self.stage
                .air
                .alloc(Air::Operand(Operand::Integer { ty, value }))
        }

        fn label(&mut self, idx: usize) -> AirId {
            let air = &mut self.stage.air;
            air.next_label = air.next_label.max(idx + 1);
            air.alloc(Air::Meta(Meta::Label(idx)))
        }

        fn start(&mut self, idx: usize) {
            let label = self.label(idx);
            self.body.push(label);
        }

        fn op(&mut self, op: Op) {
            let op = self.stage.air.alloc(Air::Op(op));
            self.body.push(op);
        }

        fn copy(&mut self, dst: &str, src: AirId) {
            let dst = self.var(dst);
            self.op(Op::Copy { src, dst });
        }

        fn sub(&mut self, dst: &str, lhs: &str, rhs: AirId) {
            let (lhs, dst) = (self.var(lhs), self.var(dst));
            let ty = int_type(true);
            let op = BinaryOp::Subtract;
            self.op(Op::Binary {
                op,
                ty,
                lhs,
                rhs,
                dst,
            });
        }

        fn phi(&mut self, dst: &str, srcs: &[(usize, AirId)]) {
            let srcs = srcs
                .iter()
                .map(|(label, src)| (self.label(*label), *src))
                .collect();
            let dst = self.var(dst);
            self.op(Op::Phi { srcs, dst });
        }

        fn jump_if(&mut self, expr: &str, label: usize) {
            let (expr, label) = (self.var(expr), self.label(label));
            self.op(Op::JumpIf {
                expr,
                when: true,
                label,
            });
        }

        fn ret(&mut self, value: &str) {
            let value = self.var(value);
            self.op(Op::Return(int_type(true), Some(value)));
        }

        fn finish(&mut self) {
            let func = Object::Function {
                name: "f".to_string(),
                global: true,
                inlining: Inlining::IfShort,
                is_inline_definition: false,
                return_ty: int_type(true),
                alignment: 1,
                params: self.params.clone(),
                air: std::mem::take(&mut self.body),
            };
            let func = self.stage.air.alloc(Air::Object(func));
            self.stage.air.top_level.push(func);
        }

        fn ops(&self) -> Vec<&Air> {
            let air = &self.stage.air;
            let Air::Object(Object::Function { air: body, .. }) =
                &air[air.top_level[0]]
            else {
                unreachable!()
            };
            body.iter().map(|id| &air[*id]).collect()
        }

        fn nr_copies(&self) -> usize {
            self.ops()
                .iter()
                .filter(|op| matches!(op, Air::Op(Op::Copy { .. })))
                .count()
        }

        fn nr_phis(&self) -> usize {
            self.ops()
                .iter()
                .filter(|op| matches!(op, Air::Op(Op::Phi { .. })))
                .count()
        }

        fn run(&self, args: &[i64]) -> i64 {
            let air = &self.stage.air;
            let name = |id: AirId| match &air[id] {
                Air::Operand(Operand::Pseudo { name, .. }) => name.clone(),
                _ => unreachable!(),
            };
            let mut vars: HashMap<String, i64> = HashMap::new();
            for (param, arg) in self.params.iter().zip(args) {
                vars.insert(name(*param), *arg);
            }

            let ops = self.ops();
            let jump = |label: AirId| {
                let label = air.label(label);
                ops.iter()
                    .position(|op| {
                        matches!(op, Air::Meta(Meta::Label(idx))
                            if Some(*idx) == label)
                    })
                    .unwrap()
            };
            let mut pos = 0;

            loop {
                let get = |id: AirId| match &air[id] {
                    Air::Operand(Operand::Integer { value, .. }) => {
                        *value as i64
                    }
                    _ => vars[&name(id)],
                };
                let (dst, value) = match ops[pos] {
                    Air::Meta(_) => {
                        pos += 1;
                        continue;
                    }
                    Air::Op(Op::Copy { src, dst, .. }) => (*dst, get(*src)),
                    Air::Op(Op::Binary { lhs, rhs, dst, .. }) => {
                        (*dst, get(*lhs) - get(*rhs))
                    }
                    Air::Op(Op::Jump(label)) => {
                        pos = jump(*label);
                        continue;
                    }
                    Air::Op(Op::JumpIf { expr, label, .. }) => {
                        pos = if get(*expr) != 0 {
                            jump(*label)
                        } else {
                            pos + 1
                        };
                        continue;
                    }
                    Air::Op(Op::Return(_, value)) => return get(value.unwrap()),
                    op => unreachable!("{op:?}"),
                };
                vars.insert(name(dst), value);
                pos += 1;
            }
        }
    }

    #[test]
    fn swaps_values() {
        let mut code = Code::new(&["n", "x", "y"]);
        let [n, x, y] = ["n", "x", "y"].map(|name| code.var(name));
        let [i1, a, b] = ["i1", "a", "b"].map(|name| code.var(name));
        code.start(0);
        code.start(1);
        code.phi("i", &[(0, n), (1, i1)]);
        code.phi("a", &[(0, x), (1, b)]);
        code.phi("b", &[(0, y), (1, a)]);
        let one = code.constant(1);
        code.sub("i1", "i", one);
        code.jump_if("i1", 1);
        code.sub("r", "a", b);
        code.ret("r");
        code.finish();
        remove_phis(&mut code.stage);

        assert_eq!(code.run(&[1, 10, 3]), 7);
        assert_eq!(code.run(&[2, 10, 3]), -7);
        assert_eq!(code.run(&[5, 10, 3]), 7);
    }

    #[test]
    fn keeps_values_used_after_the_loop() {
        let mut code = Code::new(&["n"]);
        let [n, i1] = ["n", "i1"].map(|name| code.var(name));
        code.start(0);
        code.start(1);
        code.phi("i", &[(0, n), (1, i1)]);
        let one = code.constant(1);
        code.sub("i1", "i", one);
        code.jump_if("i1", 1);
        // This is the value from before the last time it was changed.
        code.ret("i");
        code.finish();
        remove_phis(&mut code.stage);

        assert_eq!(code.run(&[4]), 1);
    }

    #[test]
    fn copies_constants() {
        let mut code = Code::new(&["n"]);
        let (five, six) = (code.constant(5), code.constant(6));
        code.start(0);
        code.jump_if("n", 2);
        code.start(1);
        code.start(2);
        code.phi("a", &[(0, five), (1, six)]);
        code.ret("a");
        code.finish();
        remove_phis(&mut code.stage);

        assert_eq!(code.run(&[1]), 5);
        assert_eq!(code.run(&[0]), 6);
    }

    #[test]
    fn handles_jumps_to_what_comes_next() {
        let mut code = Code::new(&["n"]);
        let five = code.constant(5);
        code.start(0);
        code.jump_if("n", 1);
        code.start(1);
        code.phi("a", &[(0, five)]);
        code.ret("a");
        code.finish();
        remove_phis(&mut code.stage);

        assert_eq!(code.run(&[1]), 5);
        assert_eq!(code.run(&[0]), 5);
    }

    // The loop starts where the function does.
    fn countdown() -> Code {
        let mut code = Code::new(&["n", "x"]);
        let n = code.var("n");
        code.start(0);
        code.sub("t", "x", n);
        let t = code.var("t");
        code.copy("x", t);
        let one = code.constant(1);
        code.sub("u", "n", one);
        let u = code.var("u");
        code.copy("n", u);
        code.jump_if("n", 0);
        code.ret("x");
        code.finish();
        code
    }

    #[test]
    fn sets_values_once() {
        let mut code = countdown();
        assert_eq!(code.run(&[4, 100]), 90);
        build(&mut code.stage);
        assert_eq!(code.nr_phis(), 2);

        let mut names: Vec<String> = vec!["n".into(), "x".into()];
        for op in code.ops() {
            if let Air::Op(op) = op
                && let Some(dst) = op.target()
                && let Air::Operand(Operand::Pseudo { name, .. }) =
                    &code.stage.air[dst]
            {
                assert!(!names.contains(name), "{name} is set again");
                names.push(name.clone());
            }
        }
    }

    #[test]
    fn shares_names() {
        let mut code = countdown();
        let nr_copies = code.nr_copies();
        build(&mut code.stage);
        remove_phis(&mut code.stage);

        assert_eq!(code.run(&[4, 100]), 90);
        assert_eq!(code.nr_phis(), 0);
        assert_eq!(code.nr_copies(), nr_copies);
    }
}
