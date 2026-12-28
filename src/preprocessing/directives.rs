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

use std::path::Path;

use super::macros::unquote;
use super::scanner::{Kind, Scanner, Token};
use super::source::ContextId;
use super::{OpenFile, Preprocessor, Result};
use crate::errors::PreprocessingError::*;
use crate::standard::Standard;

// An #if which hasn't been ended yet.
#[derive(Debug)]
pub struct Condition {
    pub directive: Token,
    // Whether one of its groups has been used, so the others can't be.
    used: bool,
    // Whether it's inside a group which is being skipped.
    skipped: bool,
    has_else: bool,
    // The macro of an #ifndef which could be around all of the file.
    guard: Option<Token>,
}

impl Preprocessor {
    // Carries out a directive, once its # has been read.
    pub(super) fn directive(&mut self) -> Result<()> {
        let name = &self.scan()?;
        // It's fine for there to be nothing after the #.
        if matches!(name.kind, Kind::Newline | Kind::End) {
            return Ok(());
        }

        let mut line = Vec::new();
        if matches!(self.text(name), "include" | "include_next" | "embed") {
            line.extend(self.scan_with(Scanner::header_name)?);
        }
        line.append(&mut self.rest_of_line()?);
        let rest = line.as_slice();

        match self.text(name) {
            "define" => self.define(name, rest),
            "undef" => {
                let token = self.macro_name(name, rest)?;
                self.check_end(name, &rest[1..]);
                let name = self.name(&token).to_string();
                self.macros.remove(name.as_str());
                Ok(())
            }
            "if" | "ifdef" | "ifndef" => {
                let used = self.is_true(name, rest)?;
                let could_be_guard = self.text(name) == "ifndef"
                    && self.conditions().is_empty()
                    && self.starts_file(name);
                let guard = rest.first().filter(|_| could_be_guard).copied();
                self.conditions().push(Condition {
                    directive: *name,
                    used,
                    skipped: false,
                    has_else: false,
                    guard,
                });
                if used { Ok(()) } else { self.skip_groups() }
            }
            "elifdef" | "elifndef" if !self.has_elifdef() => {
                let class = InvalidDirective(self.text(name).to_string());
                Err(self.error(name, class))
            }
            "elif" | "elifdef" | "elifndef" | "else" => {
                // The group before this one was used.
                self.next_group(name)?;
                if self.text(name) == "else" {
                    self.check_end(name, rest);
                }
                self.skip_groups()
            }
            "endif" => {
                let condition = self.end_condition(name)?;
                self.check_end(name, rest);
                let scanner = &self.current_file().scanner;
                if let Some(guard) = condition.guard
                    && scanner.is_finished()
                {
                    let _ = scanner.file.guard.set(self.name(&guard).into());
                }
                Ok(())
            }
            "include" => self.include(name, line, false),
            "include_next" => self.include(name, line, true),
            "embed" => self.embed(name, line),
            "line" => self.line_directive(name, line),
            // This is how the output of a preprocessor has them.
            _ if name.kind == Kind::Number => {
                line.insert(0, *name);
                self.line_directive(name, line)
            }
            "error" => {
                Err(self.error(name, ErrorDirective(self.line_text(rest))))
            }
            "warning" => {
                self.warn(name, WarningDirective(self.line_text(rest)));
                Ok(())
            }
            "pragma" => self.pragma(rest),
            text => {
                let class = InvalidDirective(text.to_string());
                Err(self.error(name, class))
            }
        }
    }

    // Before C23, #elifdef and #elifndef are ignored in a group which is skipped.
    fn has_elifdef(&self) -> bool {
        self.standard >= Standard::C23
    }

    fn rest_of_line(&mut self) -> Result<Vec<Token>> {
        let mut line: Vec<Token> = Vec::new();
        loop {
            let token = self.scan()?;
            if matches!(token.kind, Kind::Newline | Kind::End) {
                return Ok(line);
            }
            let takes_header = self.is(&token, "(")
                && line.last().is_some_and(|name| {
                    matches!(
                        self.text(name),
                        "__has_include" | "__has_include_next" | "__has_embed"
                    )
                });
            line.push(token);
            if takes_header {
                line.extend(self.scan_with(Scanner::header_name)?);
            }
        }
    }

    fn conditions(&mut self) -> &mut Vec<Condition> {
        &mut self.files.last_mut().unwrap().conditions
    }

    // Skips to the next group which should be used, or the end of the condition.
    fn skip_groups(&mut self) -> Result<()> {
        loop {
            self.scan_with(Scanner::skip_to_directive)?;
            // Files which end too early are found by whatever opened them.
            if self.scan()?.kind == Kind::End {
                return Ok(());
            }

            let name = self.scan()?;
            match self.text(&name) {
                "if" | "ifdef" | "ifndef" => {
                    self.conditions().push(Condition {
                        directive: name,
                        used: true,
                        skipped: true,
                        has_else: false,
                        guard: None,
                    });
                }
                "elifdef" | "elifndef" if !self.has_elifdef() => {}
                "elif" | "elifdef" | "elifndef" | "else" => {
                    let was_used = self.next_group(&name)?;
                    let is_else = self.text(&name) == "else";
                    let is_skipped = self.conditions().last().unwrap().skipped;
                    if was_used && (is_skipped || !is_else) {
                        continue;
                    }
                    let line = self.rest_of_line()?;
                    if is_else {
                        self.check_end(&name, &line);
                    }
                    if !was_used && (is_else || self.is_true(&name, &line)?) {
                        self.conditions().last_mut().unwrap().used = true;
                        return Ok(());
                    }
                }
                "endif" => {
                    if !self.end_condition(&name)?.skipped {
                        let line = self.rest_of_line()?;
                        self.check_end(&name, &line);
                        return Ok(());
                    }
                }
                _ => {}
            }
        }
    }

    // Goes to the next group of a condition, and returns whether an earlier one was
    // used.
    fn next_group(&mut self, directive: &Token) -> Result<bool> {
        let name = self.text(directive).to_string();
        let is_else = name == "else";

        match self.conditions().last_mut() {
            None => Err(self.error(directive, WithoutIf(name))),
            Some(condition) if condition.has_else => {
                Err(self.error(directive, AfterElse(name)))
            }
            Some(condition) => {
                condition.has_else = is_else;
                condition.guard = None;
                Ok(condition.used)
            }
        }
    }

    fn end_condition(&mut self, directive: &Token) -> Result<Condition> {
        self.conditions().pop().ok_or_else(|| {
            self.error(directive, WithoutIf("endif".to_string()))
        })
    }

    fn is_true(&mut self, directive: &Token, line: &[Token]) -> Result<bool> {
        match self.text(directive) {
            "ifdef" | "elifdef" => {
                let name = self.macro_name(directive, line)?;
                self.check_end(directive, &line[1..]);
                Ok(self.is_defined(&name))
            }
            "ifndef" | "elifndef" => {
                let name = self.macro_name(directive, line)?;
                self.check_end(directive, &line[1..]);
                Ok(!self.is_defined(&name))
            }
            _ => {
                line.iter().for_each(|token| self.check_va_args(token));
                self.evaluate(directive, line)
            }
        }
    }

    pub(super) fn is_defined(&self, name: &Token) -> bool {
        self.find_macro(name).is_some()
    }

    // Changes the line number, and maybe the name, of the lines after this one.
    fn line_directive(
        &mut self,
        directive: &Token,
        line: Vec<Token>,
    ) -> Result<()> {
        let line = self.expand_tokens(line)?;
        let mut line = line.iter().filter(|token| !token.is_padding());
        // The output of a preprocessor has numbers after the name.
        let is_written = directive.kind != Kind::Number;

        let number = line.next().unwrap_or(directive);
        let text = self.text(number);
        let new_line = Some(text)
            .filter(|text| text.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|text| text.parse::<u32>().ok())
            .ok_or_else(|| self.error(number, InvalidLineNumber))?;
        if is_written && !(1..=0x7fff_ffff).contains(&new_line) {
            self.warn(number, LineNumberOutOfRange);
        }

        let name = match line.next() {
            Some(token)
                if token.kind == Kind::String
                    && self.text(token).starts_with('"') =>
            {
                Some(self.text(token).into())
            }
            Some(token) => return Err(self.error(token, InvalidFileName)),
            None => None,
        };
        if is_written && let Some(extra) = line.next() {
            self.check_end(directive, &[*extra]);
        }

        let next_line = self.current_file().scanner.line();
        self.output.map.change_line(
            directive.origin(),
            next_line,
            new_line as usize,
            name,
        );
        Ok(())
    }

    fn line_text(&self, line: &[Token]) -> String {
        let mut text = String::new();
        for token in line {
            if token.spaced && !text.is_empty() {
                text.push(' ');
            }
            text.push_str(self.text(token));
        }
        text
    }

    // Pragmas are ignored, other than those which change what a program does.
    fn pragma(&mut self, line: &[Token]) -> Result<()> {
        let Some(name) = line.first() else {
            return Ok(());
        };
        match self.text(name) {
            "pack" => self.pack(name, &line[1..]),
            "once" => {
                self.check_end(name, &line[1..]);
                let identity = self.current_file().scanner.file.identity;
                self.once.extend(identity);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    // The string is read as though it was a file with a pragma in it.
    pub(super) fn pragma_operator(
        &mut self,
        name: &Token,
        context: ContextId,
    ) -> Result<()> {
        let invalid = |this: &Self| this.error(name, InvalidPragmaOperator);

        if !self.take_opening()? {
            return Err(invalid(self));
        }
        // A macro can make the string.
        let mut string = self.next_visible()?;
        while string.kind == Kind::Newline {
            string = self.next_visible()?;
        }
        let closing = self.next_visible_unexpanded()?;
        if string.kind != Kind::String || !self.is(&closing, ")") {
            return Err(invalid(self));
        }

        let text = self.text(&string);
        let content = unquote(text);

        let file = self.sources.add(Path::new("<_Pragma>"), content.into());
        let scanner = Scanner::new(file, Some(context));
        self.files.push(OpenFile::new(scanner, None));
        let line = self.rest_of_line();
        self.files.pop();
        self.pragma(&line?)
    }
}

#[cfg(test)]
mod tests {
    use super::super::preprocess_text;

    fn check_error(text: &str, expected: &str) {
        assert_eq!(preprocess_text(text).unwrap_err(), expected, "{text}");
    }

    #[test]
    fn chooses_a_group() {
        for (value, expected) in
            [("0", "e"), ("1", "a"), ("2", "b"), ("3", "c")]
        {
            let text = format!(
                "#define X {value}
                 #if X == 1
                 a
                 #elif X == 2
                 b
                 # /* a comment */ elif X > 2 // and another
                 c
                 #elif X == 3
                 d
                 #else
                 e
                 #endif"
            );
            let output = preprocess_text(&text).unwrap();
            assert_eq!(output.concat().trim(), expected);
        }
    }

    #[test]
    fn skips_groups_inside_others() {
        let text = "
            #if 0
            #if 1
            a
            #else
            b
            #endif
            don't stop /* here
            #else
            c
            #ifdef __LINE__
            d
            #elif 1/0
            #endif
            #undef __LINE__
            #ifndef __LINE__
            #
            e
            #endif
            #endif
            f";
        let output = preprocess_text(text).unwrap().concat();
        let output: Vec<_> = output.split_whitespace().collect();
        assert_eq!(output, ["c", "d", "e", "f"]);
    }

    #[test]
    fn obeys_directives_in_arguments() {
        let text =
            "#define f(x) x\nf(a\n#if 1\nb\n#endif\n) f\n#define g\ng (c)";
        assert_eq!(preprocess_text(text).unwrap(), ["a b f", " (c)"]);
    }

    #[test]
    fn changes_lines() {
        let text = "#define N 5
#line N \"b.c\"
__LINE__ __FILE__
#line \\
 9
__LINE__ __FILE__

# 20 \"c.c\" 1 3
__LINE__ __FILE__";
        assert_eq!(
            preprocess_text(text).unwrap(),
            ["5 \"b.c\"", "9 \"b.c\"", "20 \"c.c\""]
        );
    }

    #[test]
    fn rejects_invalid_directives() {
        check_error("#if 1", "expected #endif for this");
        check_error("#if 0\n#else", "expected #endif for this");
        check_error("#endif", "#endif without #if");
        check_error("#else", "#else without #if");
        check_error("#if 0\n#else\n#elif 1\n#endif", "#elif after #else");
        check_error("#ifdef 1", "'1' can't be the name of a macro");
        check_error("#nothing", "invalid directive '#nothing'");
        check_error("#error  don't  stop", "#error don't  stop");
        check_error("#line", "expected a line number");
        check_error("#line 0x10", "expected a line number");
        check_error("#line 1 a", "expected the name of a file in quotes");
        check_error("#line 1 \"a", "expected the name of a file in quotes");
    }
}
