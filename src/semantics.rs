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

use std::collections::HashSet;

use crate::ast::*;
use crate::errors::{
    Error,
    ErrorClass::{Parsing, Semantic},
    ParsingError, SemanticError,
};
use crate::expr::*;
use crate::symtab::*;
use crate::types::{CONST, has_qualifier, is_callable_type, type_of};
use crate::walk::Pass;

#[derive(Default)]
pub struct Analyser {
    // Whether this is in a function which another file has to define as well.
    in_inline: bool,
}

impl Analyser {
    // Another file couldn't use the same static things.
    fn check_inline(
        &self,
        arena: &AstArena,
        symtab: &SymTab,
        id: AstId,
    ) -> Option<SemanticError> {
        if !self.in_inline {
            return None;
        }
        let sym = resolve(symtab, arena, &id)?;
        let name = arena.token_str(&arena.key_token(id)?).to_string();

        match &arena[id].kind {
            AstKind::Identifier { .. }
                if symtab[sym].linkage == Some(Linkage::Internal) =>
            {
                Some(SemanticError::StaticUsedInInline(name))
            }
            AstKind::Variable { .. }
                if symtab[sym].linkage.is_none()
                    && has_static_storage_duration(symtab, sym)
                    && !has_qualifier(&arena[id].ty, CONST) =>
            {
                Some(SemanticError::StaticInInline(name))
            }
            _ => None,
        }
    }
}

impl Pass for Analyser {
    fn enter(
        &mut self,
        stage: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        let AstStage { arena, symtab, .. } = stage;
        let is_in = |kinds| symtab.upto(arena[id].scope, kinds).is_some();

        if let AstKind::Function {
            sym: Some(sym),
            block: Some(_),
            ..
        } = arena[id].kind
        {
            self.in_inline = symtab.is_inline_definition(sym);
        }
        if let Some(error) = self.check_inline(arena, symtab, id) {
            return Err(arena.node_error(id, Semantic(error)));
        }

        let error = match &arena[id].kind {
            AstKind::Identifier { name, .. }
                if resolve(symtab, arena, &id).is_none() =>
            {
                Parsing(ParsingError::UndeclaredIdentifier(
                    arena.token_str(name).to_string(),
                ))
            }
            AstKind::Assign { left, .. }
            | AstKind::CompoundAssign { left, .. }
                if !is_lvalue(arena, *left) =>
            {
                Semantic(SemanticError::NotAnLvalue)
            }
            AstKind::Case { .. } if !is_in(&[ScopeKind::Switch]) => {
                Semantic(SemanticError::CaseOutsideOfSwitch)
            }
            AstKind::Default { .. } if !is_in(&[ScopeKind::Switch]) => {
                Semantic(SemanticError::DefaultOutsideOfSwitch)
            }
            _ => return Ok(()),
        };
        Err(arena.node_error(id, error))
    }

    fn exit(
        &mut self,
        stage: &mut AstStage<'_>,
        id: AstId,
    ) -> Result<(), Error> {
        let AstStage { arena, symtab, .. } = stage;
        let scope = arena[id].scope;
        let is_in = |kinds| symtab.upto(scope, kinds).is_some();

        let error = match &arena[id].kind {
            AstKind::Break if !is_in(&[ScopeKind::Loop, ScopeKind::Switch]) => {
                SemanticError::BreakNotInALoopOrSwitch
            }
            AstKind::Continue if !is_in(&[ScopeKind::Loop]) => {
                SemanticError::ContinueNotInALoop
            }
            AstKind::GoTo { label } => {
                let name = arena.token_str(label);
                if symtab.get_label(scope, name).is_some() {
                    return Ok(());
                }
                SemanticError::LabelNotFound(name.to_string())
            }
            AstKind::Variable {
                init: Some(init), ..
            } if resolve(symtab, arena, &id).is_some_and(|sym| {
                has_static_storage_duration(symtab, sym)
            }) && !is_const_expr(arena, symtab, *init) =>
            {
                SemanticError::NotAConstExpression
            }
            AstKind::CompoundLiteral { init, .. }
                if is_static_literal(arena, id)
                    && !is_const_expr(arena, symtab, *init) =>
            {
                SemanticError::NotAConstExpression
            }
            AstKind::Case { expr, .. }
                if const_int_value(arena, *expr).is_none() =>
            {
                SemanticError::NotAConstExpression
            }
            AstKind::Switch { cases, .. } => {
                let Some(error) = check_cases(arena, cases) else {
                    return Ok(());
                };
                error
            }
            AstKind::Call { expr, .. }
                if !is_callable_type(&type_of(arena, *expr)) =>
            {
                SemanticError::NotAFunction
            }
            AstKind::PreStep { expr, .. } | AstKind::PostStep { expr, .. }
                if !is_lvalue(arena, *expr) =>
            {
                SemanticError::NotAnLvalue
            }
            _ => return Ok(()),
        };
        Err(arena.node_error(id, Semantic(error)))
    }
}

fn check_cases(arena: &AstArena, cases: &[AstId]) -> Option<SemanticError> {
    let mut values = HashSet::new();
    let mut has_default = false;

    cases.iter().find_map(|case| match &arena[*case].kind {
        AstKind::Case { expr, .. } => match const_int_value(arena, *expr) {
            Some(value) => (!values.insert(value))
                .then_some(SemanticError::DuplicateCaseExpression),
            None => Some(SemanticError::NotAConstExpression),
        },
        AstKind::Default { .. } => std::mem::replace(&mut has_default, true)
            .then_some(SemanticError::DuplicateDefaultCase),
        _ => unreachable!(),
    })
}
