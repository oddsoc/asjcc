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

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use super::macros::Builtin;
use super::scanner::{Kind, Scanner, Token};
use super::source::{Context, Sources};
use super::{Layer, LayerKind, OpenFile, Preprocessor, Result};
use crate::errors::PreprocessingError::*;
use crate::parsing::{attribute_name, supports_attribute};
use crate::target::Target;
use crate::tokenising::TokenTag;

// The headers which are part of the compiler, which look as if they're in a
// directory with this name.
const OWN_DIRECTORY: &str = "<asjcc>";

const OWN_HEADERS: [(&str, &str); 11] = [
    ("cheriintrin.h", include_str!("../../include/cheriintrin.h")),
    ("complex.h", include_str!("../../include/complex.h")),
    ("float.h", include_str!("../../include/float.h")),
    ("iso646.h", include_str!("../../include/iso646.h")),
    ("stdalign.h", include_str!("../../include/stdalign.h")),
    ("stdarg.h", include_str!("../../include/stdarg.h")),
    ("stdatomic.h", include_str!("../../include/stdatomic.h")),
    ("stdbool.h", include_str!("../../include/stdbool.h")),
    ("stddef.h", include_str!("../../include/stddef.h")),
    ("stdnoreturn.h", include_str!("../../include/stdnoreturn.h")),
    ("tgmath.h", include_str!("../../include/tgmath.h")),
];

const MAX_INCLUDE_DEPTH: usize = 200;

// Where headers are looked for, in order. Those from -I are before the others.
#[derive(Debug, Default)]
pub struct Directories {
    paths: Vec<PathBuf>,
    nr_added: usize,
}

impl Directories {
    pub fn new(target: Target) -> Self {
        let system = target.system_directories();
        let paths = std::iter::once(&OWN_DIRECTORY).chain(system);
        Self {
            paths: paths.map(PathBuf::from).collect(),
            nr_added: 0,
        }
    }

    // Looks for the C library's headers somewhere other than in /.
    pub fn set_sysroot(&mut self, sysroot: &Path) {
        // Those which asjcc has itself come first.
        for path in &mut self.paths[self.nr_added + 1..] {
            if let Ok(rest) = path.strip_prefix("/") {
                *path = sysroot.join(rest);
            }
        }
    }

    // Adding one which is already there does nothing, so that #include_next never
    // finds the same file again.
    pub fn add(&mut self, path: &Path) {
        let Ok(real) = path.canonicalize() else {
            return;
        };
        let is_same =
            |p: &PathBuf| p.canonicalize().is_ok_and(|other| other == real);

        if !self.paths.iter().any(is_same) {
            self.paths.insert(self.nr_added, path.to_path_buf());
            self.nr_added += 1;
        }
    }
}

struct HeaderName {
    token: Token,
    text: String,
    quoted: bool,
}

// What #embed can have after the name of the file.
#[derive(Debug, Default)]
struct EmbedParameters {
    limit: Option<u64>,
    offset: u64,
    prefix: Vec<Token>,
    suffix: Vec<Token>,
    if_empty: Vec<Token>,
    unknown: Option<Token>,
}

impl EmbedParameters {
    fn select<'a>(&self, data: &'a [u8]) -> &'a [u8] {
        let start = self.offset.min(data.len() as u64) as usize;
        let data = &data[start..];
        let len = self.limit.unwrap_or(u64::MAX).min(data.len() as u64);
        &data[..len as usize]
    }
}

impl Preprocessor {
    pub(super) fn add_own_headers(&mut self) {
        for (name, text) in OWN_HEADERS {
            let path = Path::new(OWN_DIRECTORY).join(name);
            self.sources.add(&path, text.into());
        }
    }

    pub(super) fn include(
        &mut self,
        directive: &Token,
        line: Vec<Token>,
        next: bool,
    ) -> Result<()> {
        self.start_line(directive, line);
        let header = self.read_header(directive)?;
        // The name could be part of what a macro became.
        let mut rest = Vec::new();
        loop {
            let token = self.next_token()?;
            if token.kind == Kind::End {
                break;
            }
            rest.push(token);
        }
        self.layers.pop();
        self.check_end(directive, &rest);

        let (file, directory) =
            self.find(&header, next, |sources, path| sources.load(path))?;

        let is_guarded = file
            .guard
            .get()
            .is_some_and(|name| self.macros.contains_key(name));
        let is_repeated =
            file.identity.is_some_and(|id| self.once.contains(&id));
        if is_guarded || is_repeated {
            return Ok(());
        }
        if self.files.len() > MAX_INCLUDE_DEPTH {
            return Err(self.error(&header.token, IncludeTooDeep));
        }

        let context = self
            .output
            .map
            .add_context(Context::IncludedFrom(directive.origin()));
        file.is_system.set(match directory {
            Some(n) => n >= self.directories.nr_added,
            None => self.current_file().scanner.file.is_system.get(),
        });
        let scanner = Scanner::new(file, Some(context));
        self.files.push(OpenFile::new(scanner, directory));
        Ok(())
    }

    // Makes the rest of a directive's line what's read next.
    fn start_line(&mut self, directive: &Token, line: Vec<Token>) {
        let mut tokens = vec![Token {
            kind: Kind::Padding,
            ..*directive
        }];
        tokens.extend(line);
        self.layers.push(Layer::new(tokens, LayerKind::Alone));
    }

    // Reads the name of a header, once any macros have been expanded.
    fn read_header(&mut self, directive: &Token) -> Result<HeaderName> {
        let first = self.next_visible()?;
        let token = if first.kind == Kind::End {
            *directive
        } else {
            first
        };
        let text = self.text(&token);

        let (text, quoted) = match first.kind {
            Kind::Header | Kind::String
                if !text.starts_with(['u', 'U', 'L']) =>
            {
                (text[1..text.len() - 1].to_string(), text.starts_with('"'))
            }
            Kind::Punctuator if text == "<" => {
                let mut name = String::new();
                loop {
                    let part = self.next_visible()?;
                    if part.kind == Kind::End {
                        return Err(self.error(&token, ExpectedHeader));
                    }
                    if self.is(&part, ">") {
                        break;
                    }
                    if part.spaced && !name.is_empty() {
                        name.push(' ');
                    }
                    name.push_str(self.text(&part));
                }
                (name, false)
            }
            _ => return Err(self.error(&token, ExpectedHeader)),
        };

        if text.is_empty() {
            return Err(self.error(&token, ExpectedHeader));
        }
        Ok(HeaderName {
            token,
            text,
            quoted,
        })
    }

    // Tries to read a file from each place it could be. Also returns which of the
    // directories it was in, unless it was next to the file which includes it.
    fn find<T>(
        &mut self,
        header: &HeaderName,
        next: bool,
        mut read: impl FnMut(&mut Sources, &Path) -> io::Result<T>,
    ) -> Result<(T, Option<usize>)> {
        let file = self.current_file();
        // There's nothing to carry on from in the main file.
        let next = next && self.files.len() > 1;
        let first = match file.directory {
            Some(n) if next => n + 1,
            _ => 0,
        };
        let beside = file.scanner.file.path.parent();
        let beside = beside.filter(|_| header.quoted && !next);

        let places = beside.map(|path| (path, None)).into_iter().chain(
            self.directories
                .paths
                .iter()
                .enumerate()
                .skip(first)
                .map(|(n, path)| (path.as_path(), Some(n))),
        );
        let paths: Vec<_> = places
            .map(|(path, n)| (path.join(&header.text), n))
            .collect();

        for (path, directory) in paths {
            match read(&mut self.sources, &path) {
                Ok(found) => return Ok((found, directory)),
                Err(e) => match e.kind() {
                    ErrorKind::NotFound
                    | ErrorKind::NotADirectory
                    | ErrorKind::IsADirectory => {}
                    _ => {
                        let path = path.to_string_lossy().into_owned();
                        let class = UnreadableFile(path, e.to_string());
                        return Err(self.error(&header.token, class));
                    }
                },
            }
        }
        Err(self.error(&header.token, FileNotFound(header.text.clone())))
    }

    // Whether a directive is the first thing in its file.
    pub(super) fn starts_file(&self, directive: &Token) -> bool {
        let file = self.current_file().scanner.file.clone();
        let mut scanner = Scanner::new(file, None);

        let Ok(hash) = scanner.next_on_any_line() else {
            return false;
        };
        self.is_hash(&hash)
            && scanner
                .next_token()
                .is_ok_and(|token| token.start == directive.start)
    }

    // Replaces an #embed with the value of each byte in the file.
    pub(super) fn embed(
        &mut self,
        directive: &Token,
        line: Vec<Token>,
    ) -> Result<()> {
        self.start_line(directive, line);
        let header = self.read_header(directive)?;
        let (rest, closing) = self.rest_of_operand()?;
        if let Some(token) = closing {
            return Err(self.error(&token, ExpectedEmbedParameter));
        }
        self.layers.pop();

        let parameters = self.embed_parameters(&rest)?;
        if let Some(token) = parameters.unknown {
            let name = self.text(&token).to_string();
            return Err(self.error(&token, UnknownEmbedParameter(name)));
        }
        let (data, _) = self.find(&header, false, |_, path| fs::read(path))?;
        let data = parameters.select(&data);

        let mut tokens = if data.is_empty() {
            parameters.if_empty
        } else {
            let numbers = self.embedded_tokens(directive, data);
            [parameters.prefix, numbers, parameters.suffix].concat()
        };
        // The end of the line has been read already.
        tokens.push(Token {
            kind: Kind::Newline,
            ..*directive
        });
        self.layers.push(Layer::new(tokens, LayerKind::Returned));
        Ok(())
    }

    fn embedded_tokens(
        &mut self,
        directive: &Token,
        data: &[u8],
    ) -> Vec<Token> {
        let context = self
            .output
            .map
            .add_context(Context::ExpandedFrom(directive.origin()));
        let comma = self.new_token(Kind::Punctuator, ",", false, context);
        let mut numbers = [None; 256];
        let mut tokens = Vec::with_capacity(data.len() * 2);

        for &byte in data {
            if !tokens.is_empty() {
                tokens.push(comma);
            }
            tokens.push(*numbers[byte as usize].get_or_insert_with(|| {
                let text = byte.to_string();
                self.new_token(Kind::Number, &text, false, context)
            }));
        }
        tokens
    }

    fn embed_parameters(
        &mut self,
        tokens: &[Token],
    ) -> Result<EmbedParameters> {
        let mut parameters = EmbedParameters::default();
        let mut seen: Vec<String> = Vec::new();
        let mut tokens = tokens.to_vec();
        tokens.retain(|token| !token.is_padding());
        let mut tokens = tokens.iter().peekable();

        while let Some(token) = tokens.next() {
            if token.kind != Kind::Name {
                return Err(self.error(token, ExpectedEmbedParameter));
            }
            let mut name = attribute_name(self.text(token)).to_string();
            while tokens.next_if(|t| self.is(t, ":")).is_some() {
                name.push(':');
                if let Some(part) = tokens.next_if(|t| t.kind == Kind::Name) {
                    name.push_str(attribute_name(self.text(part)));
                }
            }
            if seen.contains(&name) {
                return Err(self.error(token, DuplicateEmbedParameter(name)));
            }

            let value = if tokens.peek().is_some_and(|t| self.is(t, "(")) {
                let value = self.parenthesised(&mut tokens);
                value.ok_or_else(|| self.error(token, UnterminatedOperand))?
            } else {
                Vec::new()
            };
            match name.as_str() {
                "limit" => {
                    parameters.limit = Some(self.embed_number(token, &value)?);
                }
                "gnu::offset" => {
                    parameters.offset = self.embed_number(token, &value)?;
                }
                "prefix" => parameters.prefix = value,
                "suffix" => parameters.suffix = value,
                "if_empty" => parameters.if_empty = value,
                _ => parameters.unknown = Some(*token),
            }
            seen.push(name);
        }
        Ok(parameters)
    }

    fn embed_number(&mut self, name: &Token, value: &[Token]) -> Result<u64> {
        self.evaluate_unsigned(name, value)?
            .ok_or_else(|| self.error(name, NegativeEmbedParameter))
    }

    // The rest of what's in some parentheses, and the closing one if it's there.
    fn rest_of_operand(&mut self) -> Result<(Vec<Token>, Option<Token>)> {
        let mut tokens = Vec::new();
        let mut depth = 0;

        loop {
            let token = self.next_token()?;
            match token.kind {
                Kind::End => return Ok((tokens, None)),
                Kind::Punctuator => match self.text(&token) {
                    "(" => depth += 1,
                    ")" if depth == 0 => return Ok((tokens, Some(token))),
                    ")" => depth -= 1,
                    _ => {}
                },
                _ => {}
            }
            tokens.push(token);
        }
    }

    // Finds the value of __has_include and the others which are like it.
    pub(super) fn has(
        &mut self,
        builtin: Builtin,
        name: &Token,
    ) -> Result<usize> {
        match builtin {
            Builtin::HasInclude
            | Builtin::HasIncludeNext
            | Builtin::HasEmbed => self.has_file(builtin, name),
            _ => self.has_feature(builtin, name).map(usize::from),
        }
    }

    fn has_file(&mut self, builtin: Builtin, name: &Token) -> Result<usize> {
        if !self.in_condition {
            let name_text = self.text(name).to_string();
            return Err(self.error(name, OnlyInCondition(name_text)));
        }

        self.open_operand(name)?;
        let header = self.read_header(name)?;
        let operand = self.close_operand(name)?;

        if builtin != Builtin::HasEmbed {
            let next = builtin == Builtin::HasIncludeNext;
            return Ok(self.find(&header, next, exists).is_ok() as usize);
        }
        let parameters = self.embed_parameters(&operand)?;
        let data = self.find(&header, false, |_, path| fs::read(path));
        Ok(match data {
            Ok((data, _)) if parameters.unknown.is_none() => {
                if parameters.select(&data).is_empty() {
                    2
                } else {
                    1
                }
            }
            _ => 0,
        })
    }

    fn has_feature(&mut self, builtin: Builtin, name: &Token) -> Result<bool> {
        self.open_operand(name)?;
        let operand = self.close_operand(name)?;
        let Some(operand) = operand.iter().find(|t| !t.is_padding()) else {
            return Err(self.error(name, ExpectedOperandName));
        };

        Ok(match builtin {
            Builtin::HasAttribute => supports_attribute(self.text(operand)),
            Builtin::HasBuiltinFunction => {
                let tag = self.constant(operand, self.text(operand));
                matches!(tag, Ok(TokenTag::Builtin(_)))
            }
            Builtin::HasExtension => matches!(
                self.text(operand),
                "c_atomic" | "c_generic_selections" | "c_static_assert"
            ),
            // There aren't any attributes like this before C23.
            _ => false,
        })
    }

    fn open_operand(&mut self, name: &Token) -> Result<()> {
        if self.take_opening()? {
            Ok(())
        } else {
            Err(self.error(name, UnterminatedOperand))
        }
    }

    fn close_operand(&mut self, name: &Token) -> Result<Vec<Token>> {
        match self.rest_of_operand()? {
            (operand, Some(_)) => Ok(operand),
            (_, None) => Err(self.error(name, UnterminatedOperand)),
        }
    }
}

fn exists(sources: &mut Sources, path: &Path) -> io::Result<()> {
    if sources.exists(path) {
        Ok(())
    } else {
        Err(ErrorKind::NotFound.into())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Preprocessor, preprocess_files};
    use super::*;
    use crate::standard::Standard;

    fn check(files: &[(&str, &str)], expected: &[&str]) {
        assert_eq!(preprocess_files(files).unwrap(), expected, "{files:?}");
    }

    fn check_error(files: &[(&str, &str)], expected: &str) {
        assert_eq!(preprocess_files(files).unwrap_err(), expected, "{files:?}");
    }

    #[test]
    fn finds_headers() {
        let header = ("dir/b.h", "#include \"c.h\"\nb");
        let other = ("dir/c.h", "c __INCLUDE_LEVEL__ __FILE__");
        let expected = ["a", "c 2 \"dir/c.h\"", "b", "a 0"];

        for name in [
            "#include \"dir/b.h\"",
            "#define NAME(x) STRING(dir/x.h)\n#define STRING(x) #x\n\
             #include NAME(b)",
        ] {
            let text = format!("a\n{name}\na __INCLUDE_LEVEL__");
            check(&[("a.c", &text), header, other], &expected);
        }
        check(
            &[
                ("a.c", "#define L <\n#include L b.h>\n#include <b.h>"),
                ("/usr/include/b.h", "b"),
            ],
            &["b", "b"],
        );
    }

    #[test]
    fn finds_the_next_header() {
        check(
            &[
                ("a.c", "#include <float.h>\n#include_next \"b.h\""),
                ("<asjcc>/float.h", "own\n#include_next <float.h>"),
                ("/usr/local/include/float.h", "next"),
                ("b.h", "b"),
            ],
            &["own", "next", "b"],
        );
    }

    #[test]
    fn includes_guarded_files_once() {
        let main = "#include \"b.h\"\n#include \"b.h\"\n#undef B\n\
                    #include \"b.h\"";
        let header = "/* b */\n#ifndef B\n#define B\nb\n#endif // B\n\n";
        check(&[("a.c", main), ("b.h", header)], &["b", "b"]);

        // None of these have a guard around everything.
        for (header, nr_lines) in [
            ("#ifndef B\n#define B\nb\n#endif\nb", 5),
            ("#ifndef B\n#define B\nb\n#else\nb\n#endif", 3),
            ("b\n#ifndef B\n#define B\nb\n#endif", 5),
            ("#ifdef C\n#endif\n#ifndef B\n#define B\nb\n#endif", 2),
        ] {
            let expected = vec!["b"; nr_lines];
            check(&[("a.c", main), ("b.h", header)], &expected);
        }
    }

    #[test]
    fn files_end_what_they_start() {
        check(
            &[
                ("a.c", "#define f(x) x\n#include \"b.h\"\n(1)"),
                ("b.h", "f"),
            ],
            &["f", "(1)"],
        );
        check_error(
            &[("a.c", "#include \"b.h\"\n#endif"), ("b.h", "#if 1")],
            "expected #endif for this",
        );
        check_error(
            &[("a.c", "#if 1\n#include \"b.h\""), ("b.h", "#endif")],
            "#endif without #if",
        );
    }

    #[test]
    fn asks_what_there_is() {
        let text = "#ifdef __has_include
            #define HAS(x) __has_include(x)
            #if __has_include(\"b.h\") && HAS(<stddef.h>) \\
                && !HAS(<no.h>) && !__has_include(<no//no.h>)
            a
            #endif
            #endif
            #if __has_attribute(__packed__) && !__has_attribute(cleanup) \\
                && __has_builtin(__builtin_offsetof) \\
                && !__has_builtin(offsetof) && !__has_c_attribute(gnu::packed) \\
                && __has_extension(c_atomic) && !__has_extension(other)
            b
            #endif";
        let lines = preprocess_files(&[("a.c", text), ("b.h", "")]).unwrap();
        assert_eq!(lines.concat().split_whitespace().count(), 2);
    }

    #[test]
    fn rejects_invalid_includes() {
        let nothing = "expected \"file\" or <file>";
        for (text, expected) in [
            ("#include", nothing),
            ("#include \"\"", nothing),
            ("#include <a", nothing),
            ("#include a", nothing),
            ("#embed", nothing),
            ("#if __has_include()\n#endif", nothing),
            ("#include \"no.h\"", "can't find 'no.h'"),
            ("#include \"a.c\"", "too many files are inside each other"),
            (
                "#if __has_include\n#endif",
                "expected '(' and ')' after this",
            ),
            (
                "__has_include(<a.h>)",
                "'__has_include' can only be used in #if and #elif",
            ),
        ] {
            check_error(&[("a.c", text)], expected);
        }
    }

    #[test]
    fn reads_embed_parameters() {
        let mut preprocessor =
            Preprocessor::new(Standard::default(), Target::default());
        let text = "limit(1 + 1) __prefix__(a, (b)) gnu::offset(1) if_empty()";
        let file = preprocessor.sources.add(Path::new("a.c"), text.into());
        let mut scanner = Scanner::new(file, None);
        let tokens: Vec<_> = std::iter::from_fn(|| scanner.next_token().ok())
            .take_while(|token| token.kind != Kind::End)
            .collect();

        let parameters = preprocessor.embed_parameters(&tokens).unwrap();
        assert_eq!(parameters.select(&[1, 2, 3, 4]), [2, 3]);
        assert_eq!(parameters.select(&[1]), []);
        assert_eq!(parameters.prefix.len(), 5);
        assert!(parameters.unknown.is_none());
    }
}
