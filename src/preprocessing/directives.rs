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

use super::scanner::{Kind, Token};
use super::{Failure, Preprocessor, Result};
use crate::errors::PreprocessingError::*;

// An #if which hasn't been ended yet.
#[derive(Debug)]
pub struct Condition {
    pub directive: Token,
    // Whether one of its groups has been used, so the others can't be.
    used: bool,
    // Whether it's inside a group which is being skipped.
    skipped: bool,
    has_else: bool,
}

impl Preprocessor {
    // Carries out a directive, once its # has been read.
    pub(super) fn directive(&mut self) -> Result<()> {
        let line = self.rest_of_line()?;
        // It's fine for there to be nothing after the #.
        let Some((name, rest)) = line.split_first() else {
            return Ok(());
        };

        match self.text(name) {
            "define" => self.define(name, rest),
            "undef" => {
                let token = self.macro_name(name, rest)?;
                let name = self.text(&token).to_string();
                self.macros.remove(name.as_str());
                Ok(())
            }
            "if" | "ifdef" | "ifndef" => {
                let used = self.is_true(name, rest)?;
                self.conditions().push(Condition {
                    directive: *name,
                    used,
                    skipped: false,
                    has_else: false,
                });
                if used { Ok(()) } else { self.skip_groups() }
            }
            "elif" | "elifdef" | "elifndef" | "else" => {
                // The group before this one was used.
                self.next_group(name)?;
                self.skip_groups()
            }
            "endif" => self.end_condition(name).map(|_| ()),
            "error" => Err(self.error_directive(name, rest)),
            "pragma" => self.pragma(rest),
            "include" | "include_next" | "embed" | "line" | "warning" => {
                let class = UnsupportedDirective(self.text(name).to_string());
                Err(self.error(name, class))
            }
            text => {
                let class = InvalidDirective(text.to_string());
                Err(self.error(name, class))
            }
        }
    }

    fn rest_of_line(&mut self) -> Result<Vec<Token>> {
        let mut line = Vec::new();
        loop {
            let token = self.scan()?;
            if matches!(token.kind, Kind::Newline | Kind::End) {
                return Ok(line);
            }
            line.push(token);
        }
    }

    fn conditions(&mut self) -> &mut Vec<Condition> {
        &mut self.files.last_mut().unwrap().conditions
    }

    // Skips to the next group which should be used, or the end of the condition.
    fn skip_groups(&mut self) -> Result<()> {
        loop {
            let scanner = &mut self.files.last_mut().unwrap().scanner;
            scanner.skip_to_directive().map_err(|error| Failure {
                file: scanner.file.id,
                error,
            })?;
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
                    });
                }
                "elif" | "elifdef" | "elifndef" | "else" => {
                    if self.next_group(&name)? {
                        continue;
                    }
                    let line = self.rest_of_line()?;
                    if self.text(&name) == "else"
                        || self.is_true(&name, &line)?
                    {
                        self.conditions().last_mut().unwrap().used = true;
                        return Ok(());
                    }
                }
                "endif" => {
                    if !self.end_condition(&name)?.skipped {
                        return self.rest_of_line().map(|_| ());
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
                Ok(self.is_defined(&name))
            }
            "ifndef" | "elifndef" => {
                let name = self.macro_name(directive, line)?;
                Ok(!self.is_defined(&name))
            }
            _ => self.evaluate(directive, line),
        }
    }

    pub(super) fn is_defined(&self, name: &Token) -> bool {
        self.find_macro(name).is_some()
    }

    fn error_directive(&self, directive: &Token, line: &[Token]) -> Failure {
        let mut text = String::new();
        for token in line {
            if token.spaced && !text.is_empty() {
                text.push(' ');
            }
            text.push_str(self.text(token));
        }
        self.error(directive, ErrorDirective(text))
    }

    // Pragmas are ignored, other than those which change what a program does.
    fn pragma(&self, line: &[Token]) -> Result<()> {
        match line.first() {
            Some(name) if self.text(name) == "pack" => {
                Err(self.error(name, UnsupportedPragma("pack".to_string())))
            }
            _ => Ok(()),
        }
    }

    pub(super) fn pragma_operator(&mut self, name: &Token) -> Result<()> {
        let invalid = |this: &Self| this.error(name, InvalidPragmaOperator);

        if !self.take_opening()? {
            return Err(invalid(self));
        }
        let string = self.next_unpadded()?;
        let closing = self.next_unpadded()?;
        if string.kind != Kind::String || !self.is(&closing, ")") {
            return Err(invalid(self));
        }

        let text = self.text(&string);
        let content = &text[text.find('"').unwrap() + 1..];
        if content.trim_start().starts_with("pack") {
            return Err(self.error(name, UnsupportedPragma("pack".to_string())));
        }
        Ok(())
    }

    // The next token which isn't padding or a new line, without expanding macros.
    fn next_unpadded(&mut self) -> Result<Token> {
        loop {
            let token = self.next_unexpanded()?;
            if !token.is_padding() && token.kind != Kind::Newline {
                return Ok(token);
            }
        }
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
    fn rejects_invalid_directives() {
        check_error("#if 1", "expected #endif for this");
        check_error("#if 0\n#else", "expected #endif for this");
        check_error("#endif", "#endif without #if");
        check_error("#else", "#else without #if");
        check_error("#if 0\n#else\n#elif 1\n#endif", "#elif after #else");
        check_error("#ifdef 1", "'1' can't be the name of a macro");
        check_error("#nothing", "invalid directive '#nothing'");
        check_error("#error  don't  stop", "#error don't  stop");
        check_error("#pragma pack(1)", "unsupported pragma 'pack'");
    }
}
