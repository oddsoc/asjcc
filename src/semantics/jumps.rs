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

// Follows the scopes of variable-length arrays, to check that nothing jumps into
// one and to find where the stack has to go back to what it was.

use std::collections::HashMap;

use crate::ast::*;
use crate::errors::{Error, ErrorClass::Semantic, SemanticError};
use crate::types::has_variable_size;

#[derive(Default)]
struct Jumps {
    // The declarations whose scopes this is in, which are the arrays and anything
    // else with a type that has a variable length.
    in_scope: Vec<AstId>,
    // What was in scope at each label, and at each goto.
    labels: HashMap<String, Vec<AstId>>,
    gotos: Vec<(AstId, String, Vec<AstId>)>,
    // How many were in scope at the start of whatever these would leave.
    breaks: Vec<usize>,
    continues: Vec<usize>,
    switches: Vec<usize>,
}

pub fn check_jumps(stage: &mut AstStage<'_>) -> Result<(), Error> {
    let arena = &mut stage.arena;
    if !arena.has_variable_lengths {
        return Ok(());
    }

    for &root in &stage.root {
        if let AstKind::Function {
            block: Some(body), ..
        } = arena[root].kind
        {
            Jumps::default().function(arena, body)?;
        }
    }
    Ok(())
}

impl Jumps {
    fn function(
        &mut self,
        arena: &mut AstArena,
        body: AstId,
    ) -> Result<(), Error> {
        self.stmt(arena, body)?;
        // Returning does this anyway.
        arena.left_arrays.remove(&body);

        for (goto, label, from) in std::mem::take(&mut self.gotos) {
            let Some(to) = self.labels.get(&label) else {
                continue;
            };
            if !from.starts_with(to) {
                return Err(jump_error(arena, goto));
            }
            leave(arena, goto, &from[to.len()..]);
        }
        Ok(())
    }

    // Goes back to when fewer were in scope.
    fn close(&mut self, arena: &mut AstArena, id: AstId, nr_kept: usize) {
        let left = self.in_scope.split_off(nr_kept);
        leave(arena, id, &left);
    }

    fn stmt(&mut self, arena: &mut AstArena, id: AstId) -> Result<(), Error> {
        let nr_before = self.in_scope.len();

        match arena[id].kind.clone() {
            AstKind::Variable { type_spec, .. }
            | AstKind::Typedef { type_spec, .. }
                if arena.variable_type(type_spec).is_some() =>
            {
                self.in_scope.push(id);
            }
            AstKind::Block { body } => {
                for &stmt in &body {
                    self.stmt(arena, stmt)?;
                }
                // The declarations at the start of a for loop aren't really in a
                // block, so are still in scope.
                let is_in_for = body
                    .first()
                    .is_some_and(|stmt| arena[*stmt].scope == arena[id].scope);
                if !is_in_for {
                    self.close(arena, id, nr_before);
                }
            }
            AstKind::If {
                cond,
                then,
                otherwise,
            } => {
                self.stmt(arena, cond)?;
                self.stmt(arena, then)?;
                if let Some(otherwise) = otherwise {
                    self.stmt(arena, otherwise)?;
                }
            }
            AstKind::While { cond, body } | AstKind::DoWhile { cond, body } => {
                self.stmt(arena, cond)?;
                self.loop_body(arena, body)?;
            }
            AstKind::For {
                init,
                cond,
                post,
                body,
            } => {
                for part in [init, cond, post].into_iter().flatten() {
                    self.stmt(arena, part)?;
                }
                self.loop_body(arena, body)?;
                self.close(arena, id, nr_before);
            }
            AstKind::Switch { cond, body, .. } => {
                self.stmt(arena, cond)?;
                self.breaks.push(nr_before);
                self.switches.push(nr_before);
                self.stmt(arena, body)?;
                self.switches.pop();
                self.breaks.pop();
            }
            AstKind::Case { stmt, .. } | AstKind::Default { stmt } => {
                if self.switches.last() != Some(&nr_before) {
                    return Err(jump_error(arena, id));
                }
                self.stmt(arena, stmt)?;
            }
            AstKind::Label { name, stmt } => {
                let name = arena.token_str(&name).to_string();
                self.labels.insert(name, self.in_scope.clone());
                self.stmt(arena, stmt)?;
            }
            AstKind::GoTo { label } => {
                let label = arena.token_str(&label).to_string();
                self.gotos.push((id, label, self.in_scope.clone()));
            }
            AstKind::Break => {
                let nr_kept = *self.breaks.last().unwrap();
                leave(arena, id, &self.in_scope[nr_kept..]);
            }
            AstKind::Continue => {
                let nr_kept = *self.continues.last().unwrap();
                leave(arena, id, &self.in_scope[nr_kept..]);
            }
            // Anything else can have an expression in it with its own statements.
            kind => {
                let mut index = 0;
                while let Some(child) = arena.child(id, index) {
                    self.stmt(arena, child)?;
                    index += 1;
                }
                if let AstKind::StatementExpr { .. } = kind {
                    self.close(arena, id, nr_before);
                }
            }
        }
        Ok(())
    }

    fn loop_body(
        &mut self,
        arena: &mut AstArena,
        body: AstId,
    ) -> Result<(), Error> {
        self.breaks.push(self.in_scope.len());
        self.continues.push(self.in_scope.len());
        self.stmt(arena, body)?;
        self.continues.pop();
        self.breaks.pop();
        Ok(())
    }
}

// Records the first of these which is an array on the stack, as going back to
// before that one gets rid of the others.
fn leave(arena: &mut AstArena, id: AstId, declarations: &[AstId]) {
    let array = declarations.iter().find(|id| {
        matches!(arena[**id].kind, AstKind::Variable { .. })
            && has_variable_size(&arena[**id].ty)
    });
    if let Some(&array) = array {
        arena.left_arrays.insert(id, array);
    }
}

fn jump_error(arena: &AstArena, id: AstId) -> Error {
    arena.node_error(id, Semantic(SemanticError::JumpPastVariableLength))
}
