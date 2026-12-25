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

mod condition;
mod directives;
mod include;
mod macros;
mod output;
mod predefined;
pub mod scanner;
pub mod source;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
#[cfg(feature = "simd")]
use std::simd::prelude::*;
use std::string::FromUtf8Error;
use std::time::SystemTime;
use std::{io, mem};

use crate::errors::{
    Error, ErrorClass, PreprocessingError, SourceLoc, error_at, report_error,
    report_warning,
};
use directives::Condition;
use include::Directories;
use macros::{BUILTINS, Macro, MacroKind};
use output::Output;
use scanner::{Kind, Scanner, Token, token_end};
use source::{ContextId, FileId, Origin, Sources};

// An error, and the file it's in.
#[derive(Debug)]
pub struct Failure {
    file: FileId,
    error: Error,
}

type Result<T, E = Failure> = std::result::Result<T, E>;

#[derive(Debug)]
struct OpenFile {
    scanner: Scanner,
    conditions: Vec<Condition>,
    // Which of the directories it was found in, if it was one of those.
    directory: Option<usize>,
    in_system_header: bool,
}

// Tokens which are read before any more of the file.
#[derive(Debug)]
struct Layer {
    tokens: Vec<Token>,
    pos: usize,
    kind: LayerKind,
}

#[derive(Debug)]
enum LayerKind {
    // What a macro became. It's disabled until all of this has been read.
    Macro(Rc<Macro>),
    // Nothing past the end of these can be read until they've been removed.
    Alone,
    // Some which were put back.
    Returned,
}

#[derive(Debug, Default)]
pub struct Preprocessor {
    sources: Sources,
    macros: HashMap<Box<str>, Rc<Macro>>,
    files: Vec<OpenFile>,
    directories: Directories,
    // The files which have a #pragma once.
    once: HashSet<(u64, u64)>,
    layers: Vec<Layer>,
    output: Output,
    // The next value of __COUNTER__.
    counter: usize,
    // When __DATE__ or __TIME__ was first used.
    time: Option<SystemTime>,
    in_condition: bool,
}

impl Preprocessor {
    pub fn new() -> Self {
        let mut preprocessor = Self {
            directories: Directories::new(),
            ..Self::default()
        };
        preprocessor.add_own_headers();
        for (name, builtin) in BUILTINS {
            preprocessor.add_macro(name, MacroKind::Builtin(builtin));
        }
        preprocessor
    }

    // Takes the -D, -U and -I options, each followed by its value.
    pub fn add_options(&mut self, options: &[String]) -> Result<()> {
        let mut text = String::new();

        for [option, value] in options.as_chunks().0 {
            text += &match (option.as_str(), value.split_once('=')) {
                ("-D", Some((name, body))) => {
                    format!("#define {name} {body}\n")
                }
                ("-D", None) => format!("#define {value} 1\n"),
                ("-U", _) => format!("#undef {value}\n"),
                _ => {
                    self.directories.add(Path::new(value));
                    continue;
                }
            };
        }

        let path = Path::new("<command line>");
        let file = self.sources.add(path, text.into());
        self.process(Scanner::new(file, None))
    }

    pub fn run(&mut self, path: &Path) -> io::Result<Result<String>> {
        let file = self.sources.load(path)?;
        let result = self.process(Scanner::new(file, None));
        Ok(result.map(|()| mem::take(&mut self.output).finish()))
    }

    fn process(&mut self, scanner: Scanner) -> Result<()> {
        self.files.push(OpenFile {
            scanner,
            conditions: Vec::new(),
            directory: None,
            in_system_header: false,
        });

        loop {
            let token = self.next_token()?;
            match token.kind {
                Kind::End => {
                    self.output.end_line();
                    self.close_file()?;
                    if self.files.is_empty() {
                        return Ok(());
                    }
                }
                Kind::Newline => self.output.end_line(),
                Kind::Padding | Kind::Separator => self.output.pad(&token),
                _ => self.write(&token)?,
            }
        }
    }

    fn close_file(&mut self) -> Result<()> {
        let file = self.files.pop().unwrap();
        match file.conditions.last() {
            Some(condition) => Err(self.error(
                &condition.directive,
                PreprocessingError::UnterminatedIf,
            )),
            None => Ok(()),
        }
    }

    fn write(&mut self, token: &Token) -> Result<()> {
        if token.file != source::SCRATCH
            && !self.sources.get(token.file).is_valid(token)
        {
            return Err(self.error(token, PreprocessingError::InvalidUtf8));
        }

        let place = self.place(token);
        self.output.write(token, place, &self.sources);
        Ok(())
    }

    // The next token, once any macros have been expanded.
    fn next_token(&mut self) -> Result<Token> {
        loop {
            let mut token = self.next_unexpanded()?;
            if token.kind != Kind::Name || token.no_expand {
                return Ok(token);
            }

            let Some(definition) = self.find_macro(&token) else {
                return Ok(token);
            };
            if definition.disabled.get() {
                token.no_expand = true;
                return Ok(token);
            }

            let definition = definition.clone();
            if !self.expand(&definition, &token)? {
                return Ok(token);
            }
        }
    }

    fn next_unexpanded(&mut self) -> Result<Token> {
        let Some(layer) = self.layers.last_mut() else {
            return self.next_from_file();
        };
        if let Some(token) = layer.tokens.get(layer.pos) {
            layer.pos += 1;
            return Ok(*token);
        }

        // Every layer has had a token from somewhere.
        let mut token = *layer.tokens.last().unwrap();
        if let LayerKind::Alone = layer.kind {
            token.kind = Kind::End;
        } else {
            token.kind = Kind::Separator;
            self.leave_layer();
        }
        Ok(token)
    }

    fn next_from_file(&mut self) -> Result<Token> {
        loop {
            let token = self.scan()?;
            if !token.first || !self.is_hash(&token) {
                return Ok(token);
            }
            self.directive()?;
            // An #embed is replaced by some tokens.
            if !self.layers.is_empty() {
                return self.next_unexpanded();
            }
        }
    }

    fn scan(&mut self) -> Result<Token> {
        self.scan_with(Scanner::next_token)
    }

    fn scan_with<T>(
        &mut self,
        scan: impl FnOnce(&mut Scanner) -> std::result::Result<T, Error>,
    ) -> Result<T> {
        let scanner = &mut self.files.last_mut().unwrap().scanner;
        scan(scanner).map_err(|error| Failure {
            file: scanner.file.id,
            error,
        })
    }

    fn current_file(&self) -> &OpenFile {
        self.files.last().unwrap()
    }

    fn leave_layer(&mut self) {
        if let Some(Layer {
            kind: LayerKind::Macro(definition),
            ..
        }) = self.layers.pop()
        {
            definition.disabled.set(false);
        }
    }

    // Takes a ( if it's next, which it can be after the end of a macro or on another
    // line.
    fn take_opening(&mut self) -> Result<bool> {
        let mut last_padding = None;

        while let Some(layer) = self.layers.last_mut() {
            if let Some(&token) = layer.tokens.get(layer.pos) {
                if !token.is_padding() {
                    let found = self.is(&token, "(");
                    if found {
                        self.layers.last_mut().unwrap().pos += 1;
                    } else {
                        self.return_padding(last_padding);
                    }
                    return Ok(found);
                }
                layer.pos += 1;
                last_padding = combine_padding(last_padding, token);
            } else if let LayerKind::Alone = layer.kind {
                self.return_padding(last_padding);
                return Ok(false);
            } else {
                let token = self.next_unexpanded()?;
                last_padding = combine_padding(last_padding, token);
            }
        }

        let start = self.files.last().unwrap().scanner.clone();
        let mut token = self.scan()?;
        while token.kind == Kind::Newline {
            token = self.scan()?;
        }

        let found = self.is(&token, "(");
        if !found {
            self.files.last_mut().unwrap().scanner = start;
            self.return_padding(last_padding);
        }
        Ok(found)
    }

    fn return_padding(&mut self, padding: Option<Token>) {
        if let Some(token) = padding {
            self.layers.push(Layer {
                tokens: vec![token],
                pos: 0,
                kind: LayerKind::Returned,
            });
        }
    }

    fn find_macro(&self, name: &Token) -> Option<&Rc<Macro>> {
        self.macros.get(self.text(name))
    }

    fn text(&self, token: &Token) -> &str {
        self.sources.text(token)
    }

    fn is(&self, token: &Token, text: &str) -> bool {
        token.kind == Kind::Punctuator && self.text(token) == text
    }

    fn is_hash(&self, token: &Token) -> bool {
        self.is(token, "#") || self.is(token, "%:")
    }

    fn is_paste(&self, token: &Token) -> bool {
        self.is(token, "##") || self.is(token, "%:%:")
    }

    // Where a token came from, or the macro which led to it.
    fn place(&self, token: &Token) -> Origin {
        self.output.map.expanded_from(token.origin())
    }

    fn error(&self, token: &Token, class: impl Into<ErrorClass>) -> Failure {
        let place = self.place(token);
        let mut failure = self.error_at(&place, class);
        if place == token.origin()
            && let Some(loc) = &mut failure.error.loc
        {
            loc.end = token.end as usize;
        }
        failure
    }

    fn error_at(
        &self,
        place: &Origin,
        class: impl Into<ErrorClass>,
    ) -> Failure {
        let text = &self.sources.get(place.file).text;
        let start = place.offset as usize;
        let loc = SourceLoc {
            start,
            end: token_end(text, start),
        };
        Failure {
            file: place.file,
            error: error_at(loc, class.into()),
        }
    }

    fn expansion_place(&self, context: ContextId) -> Origin {
        self.output.map.context_origin(context)
    }

    fn warn(&self, token: &Token, class: PreprocessingError) {
        self.show(&self.error(token, class), report_warning);
    }

    pub fn report(&self, failure: &Failure) {
        self.show(failure, report_error);
    }

    fn show(&self, failure: &Failure, report: fn(&Error, &str, &str)) {
        let file = self.sources.get(failure.file);
        let mut error = failure.error.clone();
        error.loc =
            error.loc.map(|loc| file.original_range(loc.start, loc.end));
        report(&error, &file.original_text(), &file.path.to_string_lossy());
    }
}

fn combine_padding(last: Option<Token>, token: Token) -> Option<Token> {
    match last {
        Some(last) if last.kind == Kind::Padding => {
            let replaced = !last.spaced && token.kind == Kind::Separator;
            Some(if replaced { token } else { last })
        }
        _ => Some(token),
    }
}

// The tokeniser can look past the end, so there are a few zeros there.
pub fn decode(mut buf: Vec<u8>) -> Result<String, FromUtf8Error> {
    buf.extend_from_slice(&[0u8; 4]);
    String::from_utf8(buf)
}

#[cfg(feature = "simd")]
pub fn preprocess(buf: Vec<u8>) -> Result<String, FromUtf8Error> {
    decode_and_strip_continuations_simd(buf)
}

#[cfg(not(feature = "simd"))]
pub fn preprocess(buf: Vec<u8>) -> Result<String, FromUtf8Error> {
    decode_and_strip_continuations(buf)
}

#[cfg(not(feature = "simd"))]
fn decode_and_strip_continuations(
    mut buf: Vec<u8>,
) -> Result<String, FromUtf8Error> {
    let mut i = 0;
    let mut o = 0;

    while i < buf.len() {
        if buf[i] == b'\\' {
            if i + 1 < buf.len() && buf[i + 1] == b'\n' {
                i += 2;
                continue;
            }
            if i + 2 < buf.len() && buf[i + 1] == b'\r' && buf[i + 2] == b'\n' {
                i += 3;
                continue;
            }
        }

        buf[o] = buf[i];
        i += 1;
        o += 1;
    }

    buf.truncate(o);
    decode(buf)
}

#[cfg(feature = "simd")]
fn decode_and_strip_continuations_simd(
    mut buf: Vec<u8>,
) -> Result<String, FromUtf8Error> {
    let mut i = 0;
    let mut o = 0;
    let len = buf.len();

    while i < len {
        let chunk_len = (len - i).min(64);

        let mask = if chunk_len == 64 {
            let chunk = u8x64::from_slice(&buf[i..i + 64]);
            chunk.simd_eq(u8x64::splat(b'\\')).to_bitmask()
        } else {
            1
        };

        if mask != 0 {
            let mut j = 0;
            while j < chunk_len {
                let pos = i + j;

                if buf[pos] == b'\\' {
                    if pos + 1 < len && buf[pos + 1] == b'\n' {
                        i = pos + 2;
                        break;
                    }
                    if pos + 2 < len
                        && buf[pos + 1] == b'\r'
                        && buf[pos + 2] == b'\n'
                    {
                        i = pos + 3;
                        break;
                    }
                }

                buf[o] = buf[pos];
                o += 1;
                j += 1;
            }

            if j == chunk_len {
                i += chunk_len;
            }
        } else {
            buf.copy_within(i..i + 64, o);
            i += 64;
            o += 64;
        }
    }

    buf.truncate(o);
    decode(buf)
}

// Returns the lines of the output which aren't blank, or the first error.
#[cfg(test)]
fn preprocess_text(text: &str) -> std::result::Result<Vec<String>, String> {
    preprocess_files(&[("a.c", text)])
}

// The first file is the main one, and the others can be included.
#[cfg(test)]
fn preprocess_files(
    files: &[(&str, &str)],
) -> std::result::Result<Vec<String>, String> {
    let mut preprocessor = Preprocessor::new();
    for (path, text) in files {
        preprocessor.sources.add(Path::new(path), (*text).into());
    }

    match preprocessor.run(Path::new(files[0].0)).unwrap() {
        Ok(text) => Ok(text
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(str::to_string)
            .collect()),
        Err(failure) => Err(failure.error.class.message()),
    }
}
