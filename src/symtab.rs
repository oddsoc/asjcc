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
use std::rc::Rc;

use crate::ast::*;
use crate::errors::{Error, ParsingError, SymbolError, error_at};
use crate::tokenising::Token;
use crate::types::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ScopeId(pub usize);

pub const FILE_SCOPE: ScopeId = ScopeId(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SymId(pub usize);

#[derive(Debug, Clone)]
pub struct SymTab {
    arena: Vec<Symbol>,
    entries: HashMap<String, Vec<SymId>>,
    scopes: Vec<Scope>,
    // What the assembler knows something as, if that isn't its own name.
    assembly_names: HashMap<String, String>,
    // Every enum which has been defined, and where.
    pub enums: Vec<(ScopeId, TypeRef)>,
}

#[derive(Debug, Clone)]
pub struct SymDecl<'a> {
    pub id: ScopeId,
    pub name: &'a str,
    pub kind: SymKind,
    pub storage_class: Option<StorageClass>,
    pub definition: Option<Definition>,
    pub node: Option<AstId>,
    pub token: Token,
}

impl Default for SymTab {
    fn default() -> Self {
        Self {
            arena: Vec::new(),
            entries: HashMap::new(),
            assembly_names: HashMap::new(),
            scopes: vec![Scope::new(None, ScopeKind::File)],
            enums: Vec::new(),
        }
    }
}

impl SymTab {
    pub fn new() -> Self {
        Self::default()
    }

    fn best_def_from(&self, syms: &[SymId]) -> Option<SymId> {
        let find = |definition| {
            let is_match = |id: &&SymId| self[**id].definition == definition;
            syms.iter().find(is_match).copied()
        };

        find(Some(Definition::Concrete))
            .or_else(|| find(Some(Definition::Tentative)))
    }

    // Adds a symbol, which its scope knows by the name it was declared with.
    fn add_sym(&mut self, sym: Symbol, declared_name: &str) -> SymId {
        let id = SymId(self.arena.len());

        self[sym.at_scope]
            .name_map
            .insert(declared_name.to_string(), sym.name.clone());
        self.entries.entry(sym.name.clone()).or_default().push(id);
        self.arena.push(sym);

        id
    }
}

impl std::ops::Index<SymId> for SymTab {
    type Output = Symbol;

    fn index(&self, id: SymId) -> &Symbol {
        &self.arena[id.0]
    }
}

impl std::ops::IndexMut<SymId> for SymTab {
    fn index_mut(&mut self, id: SymId) -> &mut Symbol {
        &mut self.arena[id.0]
    }
}

impl std::ops::Index<ScopeId> for SymTab {
    type Output = Scope;

    fn index(&self, id: ScopeId) -> &Scope {
        &self.scopes[id.0]
    }
}

impl std::ops::IndexMut<ScopeId> for SymTab {
    fn index_mut(&mut self, id: ScopeId) -> &mut Scope {
        &mut self.scopes[id.0]
    }
}

pub type Labels = HashMap<String, AstId>;

#[derive(Debug, Clone)]
pub struct Scope {
    parent: Option<ScopeId>,
    kind: ScopeKind,
    name_map: HashMap<String, String>,
    labels: Labels,
    tags: HashMap<String, TagDef>,
}

// Structs, unions and enums share a namespace.
#[derive(Debug, Clone)]
pub enum TagDef {
    Struct(StructRef),
    Enum(TypeRef),
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum ScopeKind {
    File,
    Function,
    Block,
    // The statements in an expression.
    Expression,
    Loop,
    Switch,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum SymKind {
    Function,
    Variable,
    Enumerator,
    Typedef,
}

#[derive(Debug, Clone)]
pub struct Symbol {
    pub at_scope: ScopeId,
    pub kind: SymKind,
    pub name: String,
    pub node: Option<AstId>,
    pub linkage: Option<Linkage>,
    pub storage_class: Option<StorageClass>,
    pub definition: Option<Definition>,
    // Whether this declaration uses inline without extern.
    pub is_inline: bool,
    // Whether this declaration asks for a function not to be inlined.
    pub is_noinline: bool,
    // What this declaration asks for a variable to be aligned to, or zero if it
    // doesn't.
    pub alignment: usize,
    // Whether each thread has its own.
    pub is_thread_local: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Definition {
    Tentative,
    Concrete,
}

// Whether a function should be put where it's called.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Inlining {
    Never,
    IfShort,
    // This can be longer.
    Preferred,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Linkage {
    Internal,
    External,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StorageClass {
    Static,
    Extern,
    Auto,
    Register,
    Typedef,
}

impl Scope {
    fn new(parent: Option<ScopeId>, kind: ScopeKind) -> Self {
        Scope {
            parent,
            kind,
            name_map: HashMap::new(),
            labels: HashMap::new(),
            tags: HashMap::new(),
        }
    }
}

impl SymTab {
    pub fn open_scope(&mut self, id: ScopeId, kind: ScopeKind) -> ScopeId {
        self.scopes.push(Scope::new(Some(id), kind));
        ScopeId(self.scopes.len() - 1)
    }

    pub fn parent_of(&self, id: ScopeId) -> ScopeId {
        self[id].parent.expect("non-file scope must have a parent")
    }

    pub fn has_parent(&self, id: ScopeId) -> bool {
        self[id].parent.is_some()
    }

    // The scope which each one is in.
    pub fn scope_parents(&self) -> Vec<Option<ScopeId>> {
        self.scopes.iter().map(|scope| scope.parent).collect()
    }

    // A scope and those which it's in, from the inside out.
    fn enclosing(&self, id: ScopeId) -> impl Iterator<Item = ScopeId> {
        std::iter::successors(Some(id), |&id| self[id].parent)
    }

    pub fn upto(&self, id: ScopeId, kinds: &[ScopeKind]) -> Option<ScopeId> {
        self.enclosing(id)
            .find(|&id| kinds.contains(&self[id].kind))
    }

    // Whether any statements in an expression which have one scope in them have
    // another one in them too.
    pub fn is_in_same_expr(&self, id: ScopeId, other: ScopeId) -> bool {
        self.upto(id, &[ScopeKind::Expression])
            .is_none_or(|expr| self.enclosing(other).any(|scope| scope == expr))
    }

    pub fn add_label(
        &mut self,
        id: ScopeId,
        name: &str,
        stmt: AstId,
        token: Token,
    ) -> Result<(), Error> {
        let function = self
            .upto(id, &[ScopeKind::Function])
            .expect("label must be inside a function scope");
        let labels = &mut self[function].labels;

        if labels.contains_key(name) {
            let error = ParsingError::LabelAlreadyDefined(name.to_string());
            return Err(error_at(token.loc, error));
        }
        labels.insert(name.to_string(), stmt);
        Ok(())
    }

    pub fn get_label(&self, id: ScopeId, name: &str) -> Option<AstId> {
        let function = self.upto(id, &[ScopeKind::Function])?;
        self[function].labels.get(name).copied()
    }

    // Returns nothing if the tag is already that of an enum.
    pub fn declare_struct_tag(
        &mut self,
        id: ScopeId,
        name: &str,
        kind: StructKind,
    ) -> Option<StructRef> {
        let tag = self[id].tags.entry(name.to_string()).or_insert_with(|| {
            let name = Some(name.to_string());
            TagDef::Struct(Rc::new(StructType::new(name, kind)))
        });

        match tag {
            TagDef::Struct(def) => Some(def.clone()),
            TagDef::Enum(_) => None,
        }
    }

    // The type checker goes through the file again from the start, and has to
    // notice when a struct is used before its definition.
    pub fn reset_struct_tags(&self) {
        for scope in &self.scopes {
            for tag in scope.tags.values() {
                if let TagDef::Struct(def) = tag {
                    def.set_complete(false);
                }
            }
        }
    }

    // Returns false if the tag has already been declared in this scope.
    pub fn declare_enum_tag(
        &mut self,
        id: ScopeId,
        name: &str,
        ty: &TypeRef,
    ) -> bool {
        let tags = &mut self[id].tags;

        if tags.contains_key(name) {
            false
        } else {
            tags.insert(name.to_string(), TagDef::Enum(ty.clone()));
            true
        }
    }

    pub fn get_tag(&self, id: ScopeId, name: &str) -> Option<TagDef> {
        self.enclosing(id)
            .find_map(|scope| self[scope].tags.get(name))
            .cloned()
    }

    // Whether a tag or an enumerator was declared in this scope itself.
    pub fn has_type_decls(&self, id: ScopeId) -> bool {
        // The scopes are numbered in the order they were opened.
        let has_enum = self
            .enums
            .iter()
            .rev()
            .take_while(|(scope, _)| scope.0 >= id.0)
            .any(|(scope, _)| *scope == id);

        has_enum || !self[id].tags.is_empty()
    }

    pub fn current_scope_decl(&self, id: ScopeId, name: &str) -> Option<SymId> {
        self.decl(self[id].name_map.get(name)?)
    }

    fn determine_linkage(&self, decl: &SymDecl) -> Option<Linkage> {
        let is_file = self[decl.id].kind == ScopeKind::File;
        let is_function = decl.kind == SymKind::Function;

        match decl.storage_class {
            _ if matches!(
                decl.kind,
                SymKind::Enumerator | SymKind::Typedef
            ) =>
            {
                None
            }
            Some(StorageClass::Extern) => Some(Linkage::External),
            Some(StorageClass::Static) if is_file => Some(Linkage::Internal),
            None if is_file || is_function => Some(Linkage::External),
            _ => None,
        }
    }

    pub fn declare_sym(&mut self, decl: SymDecl<'_>) -> Result<SymId, Error> {
        let is_file = !self.has_parent(decl.id);
        let name = || decl.name.to_string();

        match decl.storage_class {
            Some(StorageClass::Static)
                if !is_file && decl.kind == SymKind::Function =>
            {
                return Err(invalid_storage(decl.token, name()));
            }
            Some(StorageClass::Auto | StorageClass::Register) if is_file => {
                let error = ParsingError::InvalidStorageClass;
                return Err(error_at(decl.token.loc, error));
            }
            _ => {}
        }

        let mut linkage = self.determine_linkage(&decl);
        let mut storage_class = decl.storage_class;
        let mut unique_name = name();

        if linkage.is_some() {
            self.check_linked(&decl, linkage, decl.definition)?;

            if storage_class.is_none()
                && decl.kind != SymKind::Function
                && let Some(sym) = self.current_scope_decl(decl.id, decl.name)
                && self[sym].linkage == Some(Linkage::Internal)
            {
                return Err(invalid_storage(
                    decl.token,
                    format!(
                        "extern declaration of {} follows declaration with \
                         internal linkage",
                        decl.name
                    ),
                ));
            }
            if let Some(existing) = self.decl(decl.name) {
                linkage = self[existing].linkage;
                storage_class = self[existing].storage_class;
            }
        } else if self[decl.id].name_map.contains_key(decl.name) {
            return Err(multiple_definitions(&decl));
        } else {
            unique_name = format!("{}.{}", decl.name, decl.id.0);
        }

        let sym = Symbol {
            at_scope: decl.id,
            kind: decl.kind,
            name: unique_name,
            node: decl.node,
            linkage,
            storage_class,
            definition: decl.definition,
            is_inline: false,
            is_noinline: false,
            alignment: 0,
            is_thread_local: false,
        };
        Ok(self.add_sym(sym, decl.name))
    }

    // Checks that a declaration or a definition of something with linkage goes
    // with those which there have been already.
    fn check_linked(
        &self,
        decl: &SymDecl<'_>,
        linkage: Option<Linkage>,
        definition: Option<Definition>,
    ) -> Result<(), Error> {
        let name = decl.name;
        let invalid = |reason| Err(invalid_storage(decl.token, reason));

        if definition == Some(Definition::Concrete) {
            if self.has_parent(decl.id) {
                return invalid(format!(
                    "extern definition of {name} not allowed here"
                ));
            }
            if self.has_concrete_def(name) {
                return Err(multiple_definitions(decl));
            }
            if linkage == Some(Linkage::External)
                && let Some(def) = self.def(name)
                && self[def].storage_class == Some(StorageClass::Static)
            {
                return invalid(format!(
                    "non-static declaration of '{name}' follows static \
                     declaration"
                ));
            }
        }

        if linkage == Some(Linkage::Internal)
            && let Some(existing) = self.decl(name)
            && self[existing].linkage == Some(Linkage::External)
        {
            return invalid(format!(
                "static declaration of '{name}' follows non-static declaration"
            ));
        }

        if let Some(existing) = self.current_scope_decl(decl.id, name)
            && self[existing].linkage.is_none()
        {
            return invalid(format!(
                "extern declaration of {name} follows declaration with no \
                 linkage"
            ));
        }

        Ok(())
    }

    // Records whether a declaration is also a definition, once that's known.
    pub fn define_sym(
        &mut self,
        sym: SymId,
        definition: Option<Definition>,
        token: Token,
    ) -> Result<(), Error> {
        let symbol = &self[sym];

        if symbol.linkage.is_some() {
            let decl = SymDecl {
                id: symbol.at_scope,
                name: &symbol.name,
                kind: symbol.kind,
                storage_class: symbol.storage_class,
                definition,
                node: symbol.node,
                token,
            };
            self.check_linked(&decl, symbol.linkage, definition)?;
        }

        self[sym].definition = definition;
        Ok(())
    }

    // Gives something a different name in the assembly. Only what has linkage can
    // have one, and it applies to all of its declarations.
    pub fn set_assembly_name(
        &mut self,
        id: SymId,
        name: String,
        token: Token,
    ) -> Result<(), Error> {
        if self[id].linkage.is_none() {
            let error = ParsingError::InvalidAssemblyName;
            return Err(error_at(token.loc, error));
        }
        let declared = self[id].name.clone();
        let existing = self.assembly_names.entry(declared);
        if *existing.or_insert_with(|| name.clone()) != name {
            let error = ParsingError::DifferentAssemblyName;
            return Err(error_at(token.loc, error));
        }
        Ok(())
    }

    // What a symbol is called in the assembly.
    pub fn assembly_name(&self, id: SymId) -> &str {
        let name = &self[id].name;
        self.assembly_names.get(name).unwrap_or(name)
    }

    pub fn set_thread_local(
        &mut self,
        id: SymId,
        is_thread_local: bool,
        token: Token,
    ) -> Result<(), Error> {
        self[id].is_thread_local = is_thread_local;

        let name = &self[id].name;
        let first = self.decl(name).unwrap_or(id);
        if self[first].is_thread_local == is_thread_local {
            Ok(())
        } else {
            Err(error_at(
                token.loc,
                SymbolError::ThreadLocalMismatch(name.clone()),
            ))
        }
    }

    // What a variable was asked to be aligned to, or zero if it wasn't. Any of
    // its declarations can ask.
    pub fn alignment(&self, sym: SymId) -> usize {
        self.decls(sym)
            .iter()
            .map(|&decl| self[decl].alignment)
            .max()
            .unwrap_or(0)
    }

    // What a function's declarations ask for, any of which can.
    pub fn inlining(&self, sym: SymId) -> Inlining {
        let decls = self.decls(sym);
        if decls.iter().any(|&decl| self[decl].is_noinline) {
            Inlining::Never
        } else if decls.iter().any(|&decl| self[decl].is_inline) {
            Inlining::Preferred
        } else {
            Inlining::IfShort
        }
    }

    // Whether a function is only defined for use in this file, so another file
    // has to provide the definition with external linkage.
    pub fn is_inline_definition(&self, sym: SymId) -> bool {
        self[sym].linkage == Some(Linkage::External)
            && self
                .decls(sym)
                .iter()
                .filter(|&&decl| !self.has_parent(self[decl].at_scope))
                .all(|&decl| self[decl].is_inline)
    }

    // What a name is known as everywhere, given what can be seen from a scope.
    fn unique_name(&self, id: ScopeId, name: &str) -> Option<&str> {
        self.enclosing(id)
            .find_map(|scope| self[scope].name_map.get(name))
            .map(String::as_str)
    }

    pub fn get_sym(&self, id: ScopeId, name: &str) -> Option<SymId> {
        self.decl(self.unique_name(id, name)?)
    }

    // The declarations of something with linkage which can be seen from a scope. Any
    // in other functions can't, or any beyond something else with the same name.
    pub fn visible_decls(
        &self,
        id: ScopeId,
        sym: SymId,
    ) -> impl Iterator<Item = SymId> {
        let name = &self[sym].name;
        let mut scopes: Vec<ScopeId> = Vec::new();
        let mut inner: Option<SymId> = None;

        for scope in self.enclosing(id) {
            let Some(known_as) = self[scope].name_map.get(name) else {
                continue;
            };
            if known_as == name {
                scopes.push(scope);
                inner = self
                    .decls(sym)
                    .iter()
                    .copied()
                    .find(|&decl| self[decl].at_scope == scope);
            } else if let (Some(inner), Some(other)) =
                (inner, self.decl(known_as))
                && other.0 < inner.0
            {
                // Something else only hides those outside if it came first.
                break;
            }
        }

        self.decls(sym)
            .iter()
            .copied()
            .filter(move |&decl| scopes.contains(&self[decl].at_scope))
    }

    // Every declaration of a name with linkage, wherever they are.
    pub fn linked_decls(&self, name: &str) -> &[SymId] {
        self.entries.get(name).map_or(&[], Vec::as_slice)
    }

    // Every declaration of what a symbol is.
    pub fn decls(&self, sym: SymId) -> &[SymId] {
        &self.entries[&self[sym].name]
    }

    fn decl(&self, name: &str) -> Option<SymId> {
        self.entries.get(name)?.first().copied()
    }

    fn def(&self, name: &str) -> Option<SymId> {
        self.best_def_from(self.entries.get(name)?)
    }

    // These are in the order they were declared.
    pub fn defs(&self) -> Vec<SymId> {
        let mut defs: Vec<SymId> = self
            .entries
            .values()
            .filter_map(|syms| self.best_def_from(syms))
            .collect();
        defs.sort_by_key(|sym| sym.0);
        defs
    }

    fn has_concrete_def(&self, name: &str) -> bool {
        self.def(name).is_some_and(|sym| {
            self[sym].definition == Some(Definition::Concrete)
        })
    }
}

fn invalid_storage(token: Token, reason: String) -> Error {
    let error = SymbolError::InvalidStorageClassForFunction(reason);
    error_at(token.loc, error)
}

fn multiple_definitions(decl: &SymDecl<'_>) -> Error {
    let error = SymbolError::MultipleDefinitions(decl.name.to_string());
    error_at(decl.token.loc, error)
}

pub fn resolve(symtab: &SymTab, arena: &AstArena, id: &AstId) -> Option<SymId> {
    let binding = &arena[*id];

    match &binding.kind {
        AstKind::Identifier { sym, .. } => *sym,
        AstKind::Variable { name, .. } | AstKind::Parameter { name, .. } => {
            symtab.get_sym(binding.scope, arena.token_str(name))
        }
        AstKind::Cast { expr, .. } => resolve(symtab, arena, expr),
        _ => None,
    }
}

pub fn has_linkage(symtab: &SymTab, sym: SymId) -> bool {
    symtab[sym].linkage.is_some()
}

pub fn has_static_storage_duration(symtab: &SymTab, sym: SymId) -> bool {
    let s = &symtab[sym];
    s.at_scope == FILE_SCOPE
        || matches!(
            s.storage_class,
            Some(StorageClass::Static) | Some(StorageClass::Extern)
        )
}

pub fn sym_as_node(symtab: &SymTab, sym: SymId) -> Option<AstId> {
    symtab[sym].node
}
