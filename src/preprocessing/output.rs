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

use super::macros::Spacing;
use super::scanner::{Kind, Token, plain_name};
use super::source::{FileId, Origin, SCRATCH, SourceMap, Sources};

// More blank lines than this are replaced by a line marker.
const MAX_BLANK_LINES: usize = 8;

// The text which is given to the tokeniser.
#[derive(Debug, Default)]
pub struct Output {
    text: String,
    pub map: SourceMap,
    // The line this is up to, and the file which it's in.
    line: usize,
    file: Option<(FileId, Option<Rc<str>>)>,
    last: Option<Token>,
    spacing: Spacing,
}

impl Output {
    pub fn end_line(&mut self) {
        self.spacing = Spacing::default();
        if self.last.take().is_some() {
            self.text.push('\n');
            self.line += 1;
        }
    }

    pub fn pad(&mut self, padding: &Token) {
        self.spacing.add(padding);
    }

    // Writes a token, which is from this place in a file or from a macro there.
    pub fn write(&mut self, token: &Token, place: Origin, sources: &Sources) {
        let spaced = self.spacing.is_spaced(token);

        if let Some(last) = &self.last {
            if spaced || would_join(last, token, sources) {
                self.text.push(' ');
            }
        } else {
            self.go_to(place, sources);
            if place == token.origin() {
                self.text.push_str(indentation(place, sources));
            }
        }

        let text = match token.kind {
            Kind::Name => plain_name(sources.text(token)),
            _ => sources.text(token).into(),
        };

        if token.file == SCRATCH {
            let origin = self.map.in_file(token.origin());
            self.map.add_made(self.text.len(), origin);
        } else if let Cow::Owned(_) = text {
            self.map.add_made(self.text.len(), token.origin());
        } else {
            self.map.add(self.text.len(), token.origin());
        }
        self.text.push_str(&text);
        self.last = Some(*token);
    }

    // Makes the next line the same one as it is in the file.
    fn go_to(&mut self, place: Origin, sources: &Sources) {
        let (line, name) = self.map.line(&place, sources);
        let file = Some((place.file, name.cloned()));
        let nr_blank = line.wrapping_sub(self.line);

        if self.file == file && nr_blank <= MAX_BLANK_LINES {
            for _ in 0..nr_blank {
                self.text.push('\n');
            }
        } else {
            let name = self.map.file_name(&place, sources);
            self.text.push_str(&format!("# {line} {name}\n"));
        }
        self.file = file;
        self.line = line;
    }

    // Writes a #pragma pack on a line of its own, and returns where it ends.
    pub fn write_pack(
        &mut self,
        limit: Option<u8>,
        place: Origin,
        sources: &Sources,
    ) -> usize {
        self.end_line();
        self.go_to(place, sources);
        let limit = limit.map_or(String::new(), |n| n.to_string());
        self.text.push_str(&format!("#pragma pack({limit})\n"));
        self.line += 1;
        self.text.len()
    }

    // Takes the text, but keeps the map of where it came from.
    pub fn finish(&mut self) -> String {
        self.end_line();
        mem::take(&mut self.text)
    }
}

// The spaces which a line starts with.
fn indentation(place: Origin, sources: &Sources) -> &str {
    let before = &sources.get(place.file).text[..place.offset as usize];
    let len = before
        .bytes()
        .rev()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count();
    &before[before.len() - len..]
}

// Whether two tokens would be read as something else if they weren't separated.
fn would_join(left: &Token, right: &Token, sources: &Sources) -> bool {
    let were_together = left.file == right.file
        && left.end == right.start
        && left.context == right.context;
    if were_together {
        return false;
    }

    let is_word = |kind| matches!(kind, Kind::Name | Kind::Number);
    match (left.kind, right.kind) {
        (Kind::Punctuator, Kind::Punctuator) => {
            let last = *sources.text(left).as_bytes().last().unwrap();
            would_join_punctuators(last, sources.text(right).as_bytes()[0])
        }
        (Kind::Punctuator, Kind::Number) => sources.text(left) == ".",
        (Kind::Number, Kind::Punctuator) => {
            let is_exponent =
                sources.text(left).ends_with(['e', 'E', 'p', 'P']);
            match sources.text(right).as_bytes()[0] {
                b'.' => true,
                b'+' | b'-' => is_exponent,
                _ => false,
            }
        }
        (Kind::Name | Kind::Number, Kind::String | Kind::Char) => true,
        (Kind::Other, _) | (_, Kind::Other) => true,
        (left, right) => is_word(left) && is_word(right),
    }
}

fn would_join_punctuators(last: u8, next: u8) -> bool {
    match next {
        b'=' => b"+-*/%&|^<>=!".contains(&last),
        b'+' | b'-' | b'&' | b'|' | b'<' | b'#' | b'/' | b'.' => last == next,
        b'>' => b">-%:".contains(&last),
        b'*' => last == b'/',
        b':' => b"<%".contains(&last),
        b'%' => last == b'<',
        _ => false,
    }
}
