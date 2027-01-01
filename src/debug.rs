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

// What a debugger is told about a program, other than what its code does. This
// is only collected when it's asked for.

use std::collections::HashMap;
use std::env;

use crate::preprocessing::Preprocessor;
use crate::symtab::ScopeId;
use crate::types::TypeRef;

// Somewhere in the source, as the programmer sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    // An index into the names of the files.
    pub file: usize,
    pub line: usize,
    pub column: usize,
}

// Where the code after this comes from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    pub place: Place,
    pub scope: ScopeId,
    // Whether the parameters are now where the debugger looks for them.
    pub is_body_start: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Storage {
    // On the stack, at an offset from the frame pointer once that's known.
    Stack(Option<i32>),
    Static,
    ThreadLocal,
}

#[derive(Debug, Clone)]
pub struct Variable {
    pub name: String,
    // What it's called in the code which is generated.
    pub symbol: String,
    pub ty: TypeRef,
    pub alignment: usize,
    pub scope: ScopeId,
    pub place: Option<Place>,
    pub storage: Storage,
    pub is_param: bool,
    pub is_global: bool,
}

#[derive(Debug, Clone)]
pub struct Function {
    pub name: String,
    // What the assembler knows it as.
    pub symbol: String,
    pub ty: TypeRef,
    pub scope: ScopeId,
    pub place: Option<Place>,
    pub is_global: bool,
    pub variables: Vec<Variable>,
    // Where the lengths of arrays are on the stack, for those which aren't
    // constant. These have the same names as in the code which is generated.
    pub lengths: Vec<(String, Option<i32>)>,
}

#[derive(Debug, Clone)]
pub struct Typedef {
    pub name: String,
    pub ty: TypeRef,
    pub place: Option<Place>,
}

#[derive(Debug, Clone, Default)]
pub struct DebugInfo {
    // What was compiled, and the directory which any relative paths are from.
    pub main_file: String,
    pub directory: String,
    pub files: Vec<String>,
    pub functions: Vec<Function>,
    pub variables: Vec<Variable>,
    // Only those outside of any function.
    pub typedefs: Vec<Typedef>,
    pub enums: Vec<TypeRef>,
    // The scope which each scope is in.
    pub scope_parents: Vec<Option<ScopeId>>,
}

impl DebugInfo {
    // Whether a scope is another one, or is somewhere inside it.
    pub fn is_within(&self, scope: ScopeId, outer: ScopeId) -> bool {
        std::iter::successors(Some(scope), |scope| self.scope_parents[scope.0])
            .any(|scope| scope == outer)
    }
}

pub struct DebugBuilder<'a> {
    preprocessor: &'a Preprocessor,
    file_ids: HashMap<String, usize>,
    pub info: DebugInfo,
}

impl<'a> DebugBuilder<'a> {
    pub fn new(preprocessor: &'a Preprocessor) -> Self {
        Self {
            preprocessor,
            file_ids: HashMap::new(),
            info: DebugInfo {
                main_file: preprocessor.main_file_name(),
                directory: env::current_dir()
                    .map(|dir| dir.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                ..DebugInfo::default()
            },
        }
    }

    // Finds what's at an offset into the preprocessed text.
    pub fn place(&mut self, offset: usize) -> Option<Place> {
        let (name, line, column) = self.preprocessor.locate(offset)?;
        let file = match self.file_ids.get(&name) {
            Some(file) => *file,
            None => {
                let file = self.info.files.len();
                self.info.files.push(name.clone());
                self.file_ids.insert(name, file);
                file
            }
        };

        Some(Place { file, line, column })
    }
}
