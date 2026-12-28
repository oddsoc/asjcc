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

use std::borrow::Cow;
use std::mem;
use std::rc::Rc;

use super::PADDING;
use super::source::{ContextId, FileId, Origin, SourceFile};
use crate::errors::{Error, SourceLoc, TokenisingError, error_at};
use crate::identifiers::{can_continue, can_start};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Name,
    Number,
    Char,
    String,
    Punctuator,
    // The name of a file, such as <stdio.h>, where a directive allows one.
    Header,
    // Anything else. A quote without a partner takes the rest of its line.
    Other,
    Newline,
    End,
    // These two are only made by expanding macros, and keep track of where spaces
    // go. The next token has a space before it if this one does.
    Padding,
    // The next token goes back to having a space if it was written with one.
    Separator,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub kind: Kind,
    // Whether there's a space or a comment before it.
    pub spaced: bool,
    // Whether it's the first on its line.
    pub first: bool,
    // Whether it's the name of a macro which was found in its own expansion.
    pub no_expand: bool,
    pub file: FileId,
    pub start: u32,
    pub end: u32,
    pub context: Option<ContextId>,
}

impl Token {
    pub fn origin(&self) -> Origin {
        Origin {
            file: self.file,
            offset: self.start,
            context: self.context,
        }
    }

    pub fn is_padding(&self) -> bool {
        matches!(self.kind, Kind::Padding | Kind::Separator)
    }
}

// Splits a file into just enough for directives and macros to work with. The
// tokeniser is what checks that literals are valid and finds their values.
#[derive(Debug, Clone)]
pub struct Scanner {
    pub file: Rc<SourceFile>,
    context: Option<ContextId>,
    pos: usize,
    first: bool,
}

impl Scanner {
    pub fn new(file: Rc<SourceFile>, context: Option<ContextId>) -> Self {
        let pos = if file.text.starts_with('\u{feff}') {
            3
        } else {
            0
        };
        Self {
            file,
            context,
            pos,
            first: true,
        }
    }

    pub fn next_token(&mut self) -> Result<Token, Error> {
        let mut cursor = Cursor::new(&self.file.text, self.pos);
        let spaced = cursor.skip_space()?;
        let start = cursor.pos;
        let kind = cursor.scan();
        let end = cursor.pos;

        Ok(self.take(kind, spaced, start, end))
    }

    // The next token which isn't a new line.
    pub fn next_on_any_line(&mut self) -> Result<Token, Error> {
        loop {
            let token = self.next_token()?;
            if token.kind != Kind::Newline {
                return Ok(token);
            }
        }
    }

    fn take(
        &mut self,
        kind: Kind,
        spaced: bool,
        start: usize,
        end: usize,
    ) -> Token {
        self.pos = end;

        Token {
            kind,
            spaced,
            first: mem::replace(&mut self.first, kind == Kind::Newline),
            no_expand: false,
            file: self.file.id,
            start: start as u32,
            end: end as u32,
            context: self.context,
        }
    }

    // Takes a name such as <stdio.h> or "file.h" if it's next. Nothing in it is
    // escaped.
    pub fn header_name(&mut self) -> Result<Option<Token>, Error> {
        let mut cursor = Cursor::new(&self.file.text, self.pos);
        let spaced = cursor.skip_space()?;
        let start = cursor.pos;
        if !cursor.take_header_name() {
            return Ok(None);
        }
        let end = cursor.pos;

        Ok(Some(self.take(Kind::Header, spaced, start, end)))
    }

    pub fn origin(&self, offset: usize) -> Origin {
        Origin {
            file: self.file.id,
            offset: offset as u32,
            context: self.context,
        }
    }

    // The line which will be read next, if the last one has been finished.
    pub fn line(&self) -> usize {
        self.file.line(self.pos)
    }

    // Whether there's nothing left but blank lines and comments.
    pub fn is_finished(&self) -> bool {
        self.clone()
            .next_on_any_line()
            .is_ok_and(|token| token.kind == Kind::End)
    }

    // Goes to the next directive, passing over what's left of this line.
    pub fn skip_to_directive(&mut self) -> Result<(), Error> {
        let mut cursor = Cursor::new(&self.file.text, self.pos);
        cursor.skip_to_directive(self.first)?;
        self.pos = cursor.pos;
        self.first = true;
        Ok(())
    }
}

// Reads one such as \u00e9 from the start of some text, and returns how long it is.
fn escaped_char(text: &str) -> Option<(char, usize)> {
    let len = match text.as_bytes() {
        [b'\\', b'u', ..] => 6,
        [b'\\', b'U', ..] => 10,
        _ => return None,
    };
    let digits = text.get(2..len)?;
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    Some((char::from_u32(value)?, len))
}

// A name can be written in a few ways, as \u00e9 is the same as \u00E9 and the
// character itself. This gives the last of those.
pub fn plain_name(text: &str) -> Cow<'_, str> {
    if !text.contains('\\') {
        return text.into();
    }

    let mut name = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(ch) = rest.chars().next() {
        let (ch, len) = escaped_char(rest).unwrap_or((ch, ch.len_utf8()));
        name.push(ch);
        rest = &rest[len..];
    }
    name.into()
}

// The kind of token which some padded text is, if it's just one.
pub fn kind_of(text: &str) -> Option<Kind> {
    let mut cursor = Cursor::new(text, 0);
    if cursor.skip_space().ok()? {
        return None;
    }
    let kind = cursor.scan();
    cursor.at_end().then_some(kind)
}

// Where the token which starts at an offset ends.
pub fn token_end(text: &str, start: usize) -> usize {
    let mut cursor = Cursor::new(text, start);
    cursor.scan();
    cursor.pos
}

struct Cursor<'a> {
    text: &'a str,
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(text: &'a str, pos: usize) -> Self {
        Self { text, pos }
    }

    // This can be past the end, because of the padding.
    #[inline(always)]
    fn peek(&self, n: usize) -> u8 {
        self.text.as_bytes()[self.pos + n]
    }

    fn at_end(&self) -> bool {
        self.pos + PADDING.len() == self.text.len()
    }

    fn peek_char(&self) -> char {
        self.text[self.pos..].chars().next().unwrap()
    }

    fn skip_space(&mut self) -> Result<bool, Error> {
        let start = self.pos;

        loop {
            match (self.peek(0), self.peek(1)) {
                (b' ' | b'\t' | b'\r' | b'\x0B' | b'\x0C', _) => self.pos += 1,
                (b'/', b'/') => self.skip_line(),
                (b'/', b'*') => self.skip_block_comment()?,
                // There are spaces after a \ which continues the line.
                (b'\\', b' ' | b'\t' | b'\x0B' | b'\x0C')
                    if self.is_blank_to_end(1) =>
                {
                    self.skip_line();
                    self.pos += 1;
                }
                _ => return Ok(self.pos != start),
            }
        }
    }

    fn skip_to_directive(&mut self, mut first: bool) -> Result<(), Error> {
        loop {
            self.skip_space()?;
            let next = (self.peek(0), self.peek(1));

            match next {
                (b'#', _) | (b'%', b':') if first => return Ok(()),
                (0, _) if self.at_end() => return Ok(()),
                (quote @ (b'"' | b'\''), _) => {
                    self.literal(0, quote);
                }
                _ => self.pos += 1,
            }
            first = next.0 == b'\n';
        }
    }

    fn take_header_name(&mut self) -> bool {
        let closing = match self.peek(0) {
            b'<' => b'>',
            b'"' => b'"',
            _ => return false,
        };
        let rest = &self.text.as_bytes()[self.pos + 1..];
        let len = rest.iter().position(|&b| b == closing || b == b'\n');

        match len {
            Some(len) if rest[len] == closing => {
                self.pos += len + 2;
                true
            }
            _ => false,
        }
    }

    // Whether there's only space from here to the end of the line.
    fn is_blank_to_end(&self, start: usize) -> bool {
        let rest = &self.text.as_bytes()[self.pos + start..];
        let next = rest
            .iter()
            .find(|&&b| b == b'\n' || !b.is_ascii_whitespace());
        next == Some(&b'\n')
    }

    fn skip_line(&mut self) {
        while self.peek(0) != b'\n' && !self.at_end() {
            self.pos += 1;
        }
    }

    fn skip_block_comment(&mut self) -> Result<(), Error> {
        let start = self.pos;
        self.pos += 2;

        while (self.peek(0), self.peek(1)) != (b'*', b'/') {
            if self.at_end() {
                let loc = SourceLoc {
                    start,
                    end: start + 2,
                };
                return Err(error_at(
                    loc,
                    TokenisingError::UnterminatedBlockComment,
                ));
            }
            self.pos += 1;
        }

        self.pos += 2;
        Ok(())
    }

    fn scan(&mut self) -> Kind {
        match self.peek(0) {
            0 if self.at_end() => Kind::End,
            b'\n' => {
                self.pos += 1;
                Kind::Newline
            }
            b'0'..=b'9' => self.number(),
            b'.' if self.peek(1).is_ascii_digit() => self.number(),
            quote @ (b'"' | b'\'') => self.literal(0, quote),
            b'L' | b'u' | b'U' => self.name_or_literal(),
            _ => {
                if self.take_name_char(is_name_start) {
                    self.name()
                } else {
                    self.punctuator()
                }
            }
        }
    }

    fn name_or_literal(&mut self) -> Kind {
        match (self.peek(0), self.peek(1), self.peek(2)) {
            (_, quote @ (b'"' | b'\''), _) => self.literal(1, quote),
            (b'u', b'8', quote @ b'"') => self.literal(2, quote),
            _ => self.name(),
        }
    }

    fn name(&mut self) -> Kind {
        while self.take_name_char(is_name_continue) {}
        Kind::Name
    }

    fn number(&mut self) -> Kind {
        loop {
            match (self.peek(0), self.peek(1)) {
                (b'e' | b'E' | b'p' | b'P', b'+' | b'-') => self.pos += 2,
                (b'.', _) => self.pos += 1,
                _ if self.take_name_char(is_name_continue) => {}
                _ => return Kind::Number,
            }
        }
    }

    // Takes a character if it can be in a name, including one such as \u00e9.
    #[inline(always)]
    fn take_name_char(&mut self, allowed: fn(char) -> bool) -> bool {
        let len = match self.peek(0) {
            b'\\' => self.escaped_char_len(allowed),
            b if b.is_ascii() => allowed(b as char) as usize,
            _ => match self.peek_char() {
                ch if allowed(ch) => ch.len_utf8(),
                _ => 0,
            },
        };
        self.pos += len;
        len > 0
    }

    fn escaped_char_len(&self, allowed: fn(char) -> bool) -> usize {
        match escaped_char(&self.text[self.pos..]) {
            Some((ch, len)) if !ch.is_ascii() && allowed(ch) => len,
            _ => 0,
        }
    }

    // A quote without a partner isn't an error here, as it could be in the text
    // of an #error.
    fn literal(&mut self, prefix: usize, quote: u8) -> Kind {
        self.pos += prefix + 1;

        loop {
            match self.peek(0) {
                b'\n' => return Kind::Other,
                0 if self.at_end() => return Kind::Other,
                b'\\' if self.peek(1) != b'\n' => {
                    self.pos += 1;
                    if !self.at_end() {
                        self.pos += 1;
                    }
                }
                b if b == quote => break,
                _ => self.pos += 1,
            }
        }

        self.pos += 1;
        if quote == b'"' {
            Kind::String
        } else {
            Kind::Char
        }
    }

    fn punctuator(&mut self) -> Kind {
        let next = [self.peek(0), self.peek(1), self.peek(2), self.peek(3)];
        let len = match next {
            [b'%', b':', b'%', b':'] => 4,
            [b'.', b'.', b'.', _]
            | [b'<', b'<', b'=', _]
            | [b'>', b'>', b'=', _] => 3,
            [b'-', b'>' | b'-' | b'=', ..]
            | [b'+', b'+' | b'=', ..]
            | [b'&', b'&' | b'=', ..]
            | [b'|', b'|' | b'=', ..]
            | [b'<', b'<' | b'=' | b':' | b'%', ..]
            | [b'>', b'>' | b'=', ..]
            | [b'%', b'=' | b'>' | b':', ..]
            | [b'*' | b'/' | b'^' | b'=' | b'!', b'=', ..]
            | [b':', b'>', ..]
            | [b'#', b'#', ..] => 2,
            [
                b'[' | b']' | b'(' | b')' | b'{' | b'}' | b'.' | b'&' | b'*'
                | b'+' | b'-' | b'~' | b'!' | b'/' | b'%' | b'<' | b'>' | b'^'
                | b'|' | b'?' | b':' | b';' | b'=' | b',' | b'#',
                ..,
            ] => 1,
            _ => {
                self.pos += self.peek_char().len_utf8();
                return Kind::Other;
            }
        };
        self.pos += len;
        Kind::Punctuator
    }
}

fn is_name_start(ch: char) -> bool {
    match ch {
        'a'..='z' | 'A'..='Z' | '_' | '$' => true,
        _ => !ch.is_ascii() && can_start(ch),
    }
}

fn is_name_continue(ch: char) -> bool {
    match ch {
        'a'..='z' | 'A'..='Z' | '0'..='9' | '_' | '$' => true,
        _ => !ch.is_ascii() && can_continue(ch),
    }
}

#[cfg(test)]
mod tests {
    use super::super::source::Sources;
    use super::*;
    use Kind::*;
    use std::path::Path;

    fn file(text: &str) -> Rc<SourceFile> {
        Sources::default().add(Path::new("test.c"), text.into())
    }

    fn scan(text: &str) -> Vec<(Kind, std::string::String, Token)> {
        let file = file(text);
        let mut scanner = Scanner::new(file.clone(), None);
        std::iter::from_fn(|| {
            let token = scanner.next_token().unwrap();
            (token.kind != End)
                .then(|| (token.kind, file.text_of(&token).to_string(), token))
        })
        .collect()
    }

    fn check(text: &str, expected: &[(Kind, &str)]) {
        let tokens = scan(text);
        let tokens: Vec<_> = tokens
            .iter()
            .map(|(kind, s, _)| (*kind, s.as_str()))
            .collect();
        assert_eq!(tokens, expected, "{text}");
    }

    #[test]
    fn scans_names() {
        check("int x1 _y", &[(Name, "int"), (Name, "x1"), (Name, "_y")]);
        check("L u8 U", &[(Name, "L"), (Name, "u8"), (Name, "U")]);
        check(
            "\u{e9}t\u{e9} a$b",
            &[(Name, "\u{e9}t\u{e9}"), (Name, "a$b")],
        );
        check(r"a\u00e9b", &[(Name, r"a\u00e9b")]);
        check(r"a\u0062", &[(Name, "a"), (Other, r"\"), (Name, "u0062")]);
        check(r"a\u00e", &[(Name, "a"), (Other, r"\"), (Name, "u00e")]);
    }

    #[test]
    fn finds_plain_names() {
        assert_eq!(plain_name("abc"), "abc");
        assert_eq!(plain_name(r"\u00e9t\U000000E9_"), "\u{e9}t\u{e9}_");
    }

    #[test]
    fn scans_numbers() {
        for number in
            ["0", "1.5e+3", ".5", "0x1.fp-2", "0x1e+2", "1..2", "3llu"]
        {
            check(number, &[(Number, number)]);
        }
        check("1+2", &[(Number, "1"), (Punctuator, "+"), (Number, "2")]);
        check("1'a'", &[(Number, "1"), (Char, "'a'")]);
    }

    #[test]
    fn scans_literals() {
        for string in [r#""a\"b""#, r#"L"a""#, r#"u8"a""#, r#""/*a//""#] {
            check(string, &[(String, string)]);
        }
        for ch in ["'a'", r"'\''", r"L'\\'", "U'a'"] {
            check(ch, &[(Char, ch)]);
        }
        check("don't /*", &[(Name, "don"), (Other, "'t /*")]);
        check("L\"a\nb", &[(Other, "L\"a"), (Newline, "\n"), (Name, "b")]);
        check("\"a\\", &[(Other, "\"a\\")]);
    }

    #[test]
    fn skips_to_directives() {
        let text = "a #b\n\"/*\"\nc 'd /*\n/*\n#e\n*/ /**/ # f\n%: g\nh";
        let mut scanner = Scanner::new(file(text), None);
        for expected in ["#", "%:", ""] {
            scanner.skip_to_directive().unwrap();
            let token = scanner.next_token().unwrap();
            assert_eq!(scanner.file.text_of(&token), expected);
            assert!(token.first);
        }
    }

    #[test]
    fn finds_the_kind_of_text() {
        assert_eq!(kind_of("a1\0\0\0\0"), Some(Name));
        assert_eq!(kind_of("<<=\0\0\0\0"), Some(Punctuator));
        for text in ["+a\0\0\0\0", "//\0\0\0\0", "/*\0\0\0\0", " a\0\0\0\0"] {
            assert_eq!(kind_of(text), None);
        }
    }

    #[test]
    fn scans_punctuators() {
        for p in [
            "...", "<<=", ">>=", "->", "++", "--", "<<", ">>", "<=", ">=",
            "==", "!=", "&&", "||", "*=", "/=", "%=", "+=", "-=", "&=", "^=",
            "|=", "##", "<:", ":>", "<%", "%>", "%:", "%:%:", "#", "(", "/",
        ] {
            check(p, &[(Punctuator, p)]);
        }
        check(
            "a+++b",
            &[
                (Name, "a"),
                (Punctuator, "++"),
                (Punctuator, "+"),
                (Name, "b"),
            ],
        );
        check("..", &[(Punctuator, "."), (Punctuator, ".")]);
        check("@`\0", &[(Other, "@"), (Other, "`"), (Other, "\0")]);
    }

    #[test]
    fn notes_spaces_and_lines() {
        let tokens = scan("a b/**/c // d\n #e\\\nf /*\n*/g");
        let tokens: Vec<_> = tokens
            .iter()
            .map(|(_, s, token)| (s.as_str(), token.spaced, token.first))
            .collect();
        assert_eq!(
            tokens,
            [
                ("a", false, true),
                ("b", true, false),
                ("c", true, false),
                ("\n", true, false),
                ("#", true, true),
                ("ef", false, false),
                ("g", true, false),
            ]
        );
    }

    #[test]
    fn needs_comments_to_end() {
        for text in ["/*", "/*/", "/* *"] {
            let error =
                Scanner::new(file(text), None).next_token().unwrap_err();
            assert_eq!(error.loc, Some(SourceLoc { start: 0, end: 2 }));
        }
        check("/**/ // a", &[]);
    }

    #[test]
    fn continues_lines_which_end_in_spaces() {
        check("a \\ \t\nb", &[(Name, "a"), (Name, "b")]);
        check("a \\ b", &[(Name, "a"), (Other, "\\"), (Name, "b")]);
    }
}
