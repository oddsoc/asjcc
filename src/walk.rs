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

use crate::ast::*;
use crate::errors::Error;

// Something which is done to every node of the AST, before its children, after
// them, or both. Those in a tuple share one walk.
pub trait Pass {
    fn enter(
        &mut self,
        _stage: &mut AstStage<'_>,
        _id: AstId,
    ) -> Result<(), Error> {
        Ok(())
    }

    fn exit(
        &mut self,
        _stage: &mut AstStage<'_>,
        _id: AstId,
    ) -> Result<(), Error> {
        Ok(())
    }

    fn walk(
        &mut self,
        stage: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.enter(stage, id)?;

        let mut index = 0;
        while let Some(child) = stage.arena.child(id, index) {
            self.walk(stage, child)?;
            index += 1;
        }

        self.exit(stage, id)
    }

    fn walk_roots(&mut self, stage: &mut AstStage<'_>) -> Result<(), Error> {
        for index in 0..stage.root.len() {
            self.walk(stage, stage.root[index])?;
        }
        Ok(())
    }
}

impl<A: Pass, B: Pass> Pass for (A, B) {
    fn enter(
        &mut self,
        stage: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.0.enter(stage, id)?;
        self.1.enter(stage, id)
    }

    fn exit(
        &mut self,
        stage: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        self.0.exit(stage, id)?;
        self.1.exit(stage, id)
    }
}

impl AstArena<'_> {
    pub fn child(&self, id: AstId, index: usize) -> Option<AstId> {
        let children = match &self[id].kind {
            AstKind::CompoundInitialiser(ci) => {
                return ci.initialisers.get(index).map(|elem| elem.value);
            }
            AstKind::Function { params, block, .. } => {
                return params.iter().chain(block).nth(index).copied();
            }
            AstKind::Block { body } => return body.get(index).copied(),
            AstKind::Call { expr, args } => {
                return std::iter::once(expr).chain(args).nth(index).copied();
            }
            AstKind::Initialiser { value: expr, .. }
            | AstKind::Variable { init: expr, .. }
            | AstKind::Return { expr } => [*expr, None, None, None],
            AstKind::ExprStmt { expr }
            | AstKind::SizeOf { operand: expr, .. }
            | AstKind::AlignOf {
                type_spec: expr, ..
            }
            | AstKind::CompoundLiteral { init: expr, .. }
            | AstKind::AtomicLoad { pointer: expr }
            | AstKind::Label { stmt: expr, .. }
            | AstKind::Default { stmt: expr }
            | AstKind::Complement { expr }
            | AstKind::Negate { expr }
            | AstKind::Plus { expr }
            | AstKind::Not { expr }
            | AstKind::PreIncr { expr }
            | AstKind::PreDecr { expr }
            | AstKind::PostIncr { expr }
            | AstKind::PostDecr { expr }
            | AstKind::AddrOf { expr }
            | AstKind::Deref { expr }
            | AstKind::Member { expr, .. } => [Some(*expr), None, None, None],
            AstKind::While {
                cond: left,
                body: right,
            }
            | AstKind::DoWhile {
                cond: left,
                body: right,
            }
            | AstKind::Switch {
                cond: left,
                body: right,
                ..
            }
            | AstKind::Case {
                expr: left,
                stmt: right,
                ..
            }
            | AstKind::VaArg {
                list: left,
                type_spec: right,
            }
            | AstKind::AtomicStore {
                pointer: left,
                value: right,
            }
            | AstKind::Add { left, right }
            | AstKind::Subtract { left, right }
            | AstKind::Multiply { left, right }
            | AstKind::Divide { left, right }
            | AstKind::Modulo { left, right }
            | AstKind::LeftShift { left, right }
            | AstKind::RightShift { left, right }
            | AstKind::And { left, right }
            | AstKind::Or { left, right }
            | AstKind::Xor { left, right }
            | AstKind::LogicAnd { left, right }
            | AstKind::LogicOr { left, right }
            | AstKind::Equal { left, right }
            | AstKind::NotEq { left, right }
            | AstKind::Less { left, right }
            | AstKind::LessOrEq { left, right }
            | AstKind::Greater { left, right }
            | AstKind::GreaterOrEq { left, right }
            | AstKind::Assign { left, right }
            | AstKind::CompoundAssign { left, right }
            | AstKind::Comma { left, right }
            | AstKind::Subscript { left, right } => {
                [Some(*left), Some(*right), None, None]
            }
            AstKind::VaOp {
                list: left,
                src: right,
                ..
            }
            | AstKind::Capability {
                value: left,
                argument: right,
                ..
            }
            | AstKind::Cast {
                expr: left,
                type_spec: right,
            } => [Some(*left), *right, None, None],
            AstKind::Ternary {
                left,
                middle,
                right,
            } => [Some(*left), Some(*middle), Some(*right), None],
            AstKind::If {
                cond,
                then,
                otherwise,
            } => [Some(*cond), Some(*then), *otherwise, None],
            AstKind::For {
                init,
                cond,
                post,
                body,
            } => [*init, *cond, *post, Some(*body)],
            _ => return None,
        };
        children.into_iter().flatten().nth(index)
    }
}
