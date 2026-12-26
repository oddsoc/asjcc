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

use super::{Parser, Tag};
use crate::errors::{
    Error, ErrorClass, MAX_ERRORS, ParsingError, SourceLoc, SymbolError, error,
    error_at,
};
use crate::standard::Standard;
use crate::symtab::ScopeId;
use crate::tokenising::Token;

// Where the parser was when it started something, such as a statement, which it can
// recover from an error in.
pub struct Start {
    offset: Option<usize>,
    scope: ScopeId,
    nr_cases: usize,
    braces: usize,
    parens: usize,
    fn_param: bool,
    backtracking: bool,
}

// Each of these returns an error if there's no carrying on from it. Whatever is
// parsed after an error is only used to find more of them.
impl Parser<'_, '_> {
    pub(super) fn start(&self) -> Start {
        Start {
            offset: self.next_offset(),
            scope: self.state.scope,
            nr_cases: self.state.cases.len(),
            braces: self.state.braces,
            parens: self.state.parens,
            fn_param: self.state.fn_param,
            backtracking: self.state.backtracking,
        }
    }

    // Skips the rest of a statement, a declaration or a member.
    pub(super) fn recover(
        &mut self,
        error: Error,
        start: &Start,
    ) -> Result<(), Error> {
        self.check_recoverable(&error, start)?;
        if self.is_nested_function(&error) {
            self.state.braces = start.braces;
            self.state.parens = start.parens;
        }
        self.report(error, start);
        self.skip_item(start)?;
        self.state.braces = start.braces;
        self.state.parens = start.parens;
        Ok(())
    }

    // Skips the rest of what's in the parentheses after an if, for and so on.
    pub(super) fn recover_header(
        &mut self,
        error: Error,
        start: &Start,
        is_for: bool,
    ) -> Result<(), Error> {
        self.check_recoverable(&error, start)?;

        while !self.eof() {
            let is_last = self.state.parens <= start.parens + 1;
            let is_close = is_last && self.next_is(Tag::RightParen);
            // There's no ) if the body has started.
            let is_end = is_close
                || self.next_is(Tag::LeftBrace)
                || self.is_statement_keyword();

            if is_end {
                self.report(error, start);
                if is_close {
                    self.advance()?;
                }
                self.state.parens = start.parens;
                return Ok(());
            }
            if self.next_is(Tag::RightBrace)
                || (!is_for && self.next_is(Tag::Semicolon))
            {
                break;
            }
            self.skip_token(&error, start)?;
        }

        Err(error)
    }

    // Skips the rest of a variable's initialiser.
    pub(super) fn recover_initialiser(
        &mut self,
        error: Error,
        start: &Start,
    ) -> Result<(), Error> {
        self.check_recoverable(&error, start)?;

        while !self.eof() && self.state.braces >= start.braces {
            if self.state.braces == start.braces {
                let is_comma = self.state.parens <= start.parens
                    && self.next_is(Tag::Comma);

                if is_comma || self.next_is(Tag::Semicolon) {
                    self.report(error, start);
                    self.state.parens = start.parens;
                    return Ok(());
                }
                if self.next_is(Tag::RightBrace) || self.starts_another(start) {
                    break;
                }
            }
            self.skip_token(&error, start)?;
        }

        Err(error)
    }

    // Reports something which is new in C23 if that isn't what's being compiled.
    // It's still clear what it means, so nothing has to be skipped.
    pub(super) fn expect_c23(
        &mut self,
        feature: &'static str,
        token: Option<Token>,
    ) -> Result<(), Error> {
        if self.standard >= Standard::C23 {
            return Ok(());
        }

        let class = ErrorClass::Parsing(ParsingError::NeedsC23(feature));
        let error = match token {
            Some(token) => error_at(token.loc, class),
            None => error(class),
        };
        let start = self.start();
        self.check_recoverable(&error, &start)?;
        self.report(error, &start);
        Ok(())
    }

    // Skips a token before an error has been reported, which has to be done first
    // if there's something wrong with the token after it too.
    fn skip_token(
        &mut self,
        error: &Error,
        start: &Start,
    ) -> Result<(), Error> {
        self.advance()
            .inspect_err(|_| self.report(error.clone(), start))
    }

    fn check_recoverable(
        &self,
        error: &Error,
        start: &Start,
    ) -> Result<(), Error> {
        let is_recoverable = !matches!(error.class, ErrorClass::Tokenising(_))
            && self.errors.len() <= MAX_ERRORS
            && !start.backtracking
            && !(start.braces > 0 && self.is_nested_function(error))
            && !self.eof();

        if is_recoverable {
            Ok(())
        } else {
            Err(error.clone())
        }
    }

    // Whether an error is for defining a function inside another one. That's likely
    // to be from a missing }, so it's treated as though it's outside.
    fn is_nested_function(&self, error: &Error) -> bool {
        self.state.braces > 0
            && self.next_is(Tag::LeftBrace)
            && matches!(
                error.class,
                ErrorClass::Symbolic(
                    SymbolError::InvalidStorageClassForFunction(_)
                )
            )
    }

    // Keeps an error for later, and goes back to how things were at the start.
    fn report(&mut self, mut error: Error, start: &Start) {
        self.state.scope = start.scope;
        self.state.cases.truncate(start.nr_cases);
        self.state.fn_param = start.fn_param;
        self.state.backtracking = start.backtracking;

        // The same missing name is likely to be used again.
        if let ErrorClass::Parsing(ParsingError::UndeclaredIdentifier(name)) =
            &error.class
        {
            if self.undeclared.contains_key(name) {
                return;
            }
            self.undeclared.insert(name.clone(), false);
        }

        self.locate(&mut error);
        self.errors.push(error);
    }

    // Some errors don't say where they are, so are shown at the next token.
    pub(super) fn locate(&self, error: &mut Error) {
        if error.loc.is_some() {
            return;
        }

        let [last, next, _] = &self.state.tokens;

        // The bad token itself was never read, but it's after the next one.
        error.loc = if matches!(error.class, ErrorClass::Tokenising(_)) {
            let end = next.as_ref().map_or(0, |token| token.loc.end);
            let mut rest = self.buf[end..].trim_start();
            // Lines which start with this aren't read as tokens.
            while rest.starts_with('#') {
                rest = rest.split_once('\n').map_or("", |(_, rest)| rest);
                rest = rest.trim_start();
            }

            let start = self.buf.len() - rest.len();
            rest.split_whitespace().next().map(|bad| SourceLoc {
                start,
                end: start + bad.len(),
            })
        } else {
            next.as_ref().or(last.as_ref()).map(|token| token.loc)
        };
    }

    fn skip_item(&mut self, start: &Start) -> Result<(), Error> {
        let is_top = start.braces == 0;
        // Whether these are the braces around some statements.
        let mut is_body = false;

        while let Some(tag) = self.next_tag() {
            let is_outside = self.state.braces <= start.braces;
            let mut is_end = false;

            if is_outside {
                match tag {
                    Tag::Semicolon => is_end = true,
                    Tag::RightBrace if is_top => is_end = true,
                    Tag::RightBrace => return Ok(()),
                    Tag::LeftBrace => is_body = self.is_before_body(),
                    _ if self.starts_another(start) => return Ok(()),
                    // This might have been going to declare it.
                    Tag::Identifier => self.expect_undeclared(is_top),
                    _ => {}
                }
            }

            self.advance()?;
            if !is_outside && self.state.braces <= start.braces {
                is_end = is_body && !self.continues_expr();
            }
            // Outside of functions, what's left of one isn't worth reporting.
            if is_end && (!is_top || self.could_be_declaration()) {
                return Ok(());
            }
            if is_top && is_end {
                self.state.braces = 0;
                self.state.parens = 0;
            }
        }

        Ok(())
    }

    // Whether the next token can only be the start of something else, as when a
    // semicolon is missing.
    fn starts_another(&self, start: &Start) -> bool {
        self.next_offset() != start.offset
            && self.state.parens <= start.parens
            && (self.is_declspec()
                || self.next_is(Tag::StaticAssert)
                || (start.braces > 0 && self.is_statement_keyword()))
    }

    // Stops the next token, which is a name, from being reported as undeclared.
    fn expect_undeclared(&mut self, is_global: bool) {
        if let Some(token) = &self.state.tokens[1] {
            let name = token.to_string(self.buf);
            *self.undeclared.entry(name).or_default() |= is_global;
        }
    }

    fn next_is(&self, tag: Tag) -> bool {
        self.next_tag() == Some(&tag)
    }

    fn is_statement_keyword(&self) -> bool {
        matches!(
            self.next_tag(),
            Some(
                Tag::Return
                    | Tag::If
                    | Tag::Else
                    | Tag::While
                    | Tag::For
                    | Tag::Do
                    | Tag::Switch
                    | Tag::GoTo
                    | Tag::Break
                    | Tag::Continue
                    | Tag::Case
                    | Tag::Default
            )
        )
    }

    // Whether the { which is next is around statements, rather than an initialiser
    // or the members of a struct.
    fn is_before_body(&self) -> bool {
        self.state.tokens[0].as_ref().is_some_and(|token| {
            matches!(
                token.tag,
                Tag::RightParen | Tag::Else | Tag::Do | Tag::Colon
            )
        })
    }

    fn continues_expr(&self) -> bool {
        matches!(
            self.next_tag(),
            Some(Tag::Comma | Tag::RightParen | Tag::RightBracket)
        )
    }

    fn could_be_declaration(&self) -> bool {
        let is_name = |token: &Option<super::Token>| {
            token
                .as_ref()
                .is_some_and(|token| matches!(token.tag, Tag::Identifier))
        };
        self.is_declspec()
            || self.next_is(Tag::StaticAssert)
            || (is_name(&self.state.tokens[1])
                && is_name(&self.state.tokens[2]))
            || matches!(self.next_tag(), Some(Tag::Extension))
    }

    fn next_tag(&self) -> Option<&Tag> {
        self.state.tokens[1].as_ref().map(|token| &token.tag)
    }

    fn next_offset(&self) -> Option<usize> {
        self.state.tokens[1].as_ref().map(|token| token.loc.start)
    }
}
