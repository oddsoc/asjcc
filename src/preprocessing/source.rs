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

use std::cell::{Cell, OnceCell};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::num::NonZeroU32;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::{io, str};

use super::macros::quote;
use super::scanner::Token;
use super::{decode, preprocess};
use crate::errors::SourceLoc;
use crate::standard::Standard;

// Takes the place of any byte which isn't valid UTF-8.
const INVALID_BYTE: u8 = 0x1A;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileId(u32);

// Text which macros have made, rather than being in a file.
pub const SCRATCH: FileId = FileId(u32::MAX);

// A place where a continued line was joined to the next one, or just after a
// trigraph.
#[derive(Debug, PartialEq)]
struct Join {
    // Where it is in the joined text.
    offset: usize,
    // How many bytes have been removed, up to and including this one.
    removed: usize,
}

// Where something is in a file, as it was written.
#[derive(Debug, PartialEq)]
pub struct Location {
    pub line: usize,
    pub column: usize,
}

#[derive(Debug)]
pub struct SourceFile {
    pub id: FileId,
    pub path: PathBuf,
    // This has had its continued lines joined.
    pub text: String,
    // Whether some of it wasn't valid UTF-8.
    invalid: bool,
    original: Vec<u8>,
    joins: Vec<Join>,
    line_starts: OnceCell<Vec<usize>>,
    // The device and inode, which are the same for every path to a file.
    pub identity: Option<(u64, u64)>,
    // If this macro is defined, there's nothing in the file which would be used.
    pub guard: OnceCell<Box<str>>,
    pub is_system: Cell<bool>,
}

impl SourceFile {
    fn new(
        id: FileId,
        path: &Path,
        original: Vec<u8>,
        identity: Option<(u64, u64)>,
        has_trigraphs: bool,
    ) -> Self {
        let (decoded, joins) = if has_trigraphs {
            let (text, joins) = replace_trigraphs(&original);
            (decode(text), joins)
        } else {
            (preprocess(original.clone()), find_joins(&original))
        };
        let (text, invalid) = match decoded {
            Ok(text) => (text, false),
            Err(e) => (replace_invalid(e.into_bytes(), INVALID_BYTE), true),
        };

        Self {
            id,
            path: path.to_path_buf(),
            text,
            invalid,
            joins,
            original,
            line_starts: OnceCell::new(),
            identity,
            guard: OnceCell::new(),
            is_system: Cell::new(false),
        }
    }

    pub fn text_of(&self, token: &Token) -> &str {
        &self.text[token.start as usize..token.end as usize]
    }

    pub fn is_valid(&self, token: &Token) -> bool {
        !self.invalid || !self.text_of(token).contains(INVALID_BYTE as char)
    }

    pub fn original_range(&self, start: usize, end: usize) -> SourceLoc {
        // The end could be just before a join.
        let last = end.saturating_sub(1).max(start);
        SourceLoc {
            start: self.original_offset(start),
            end: self.original_offset(last) + (end - last),
        }
    }

    pub fn line(&self, offset: usize) -> usize {
        let offset = self.original_offset(offset);
        self.line_starts().partition_point(|&start| start <= offset)
    }

    // Finds the original line and column of an offset into the text.
    pub fn locate(&self, offset: usize) -> Location {
        let offset = self.original_offset(offset);
        let line_starts = self.line_starts();
        let line = line_starts.partition_point(|&start| start <= offset);
        let before = &self.original[line_starts[line - 1]..offset];
        let before = replace_invalid(before.to_vec(), b'?');

        Location {
            line,
            column: before.chars().count() + 1,
        }
    }

    // The text of a line as it was written, other than any bytes which aren't
    // valid.
    pub fn line_text(&self, line: usize) -> String {
        let line_starts = self.line_starts();
        let end = line_starts
            .get(line)
            .map_or(self.original.len(), |&next| next - 1);
        let text = &self.original[line_starts[line - 1]..end];
        let text = text.strip_suffix(b"\r").unwrap_or(text);
        replace_invalid(text.to_vec(), b'?')
    }

    fn original_offset(&self, offset: usize) -> usize {
        let nr_joins = self.joins.partition_point(|join| join.offset <= offset);
        let removed = match nr_joins {
            0 => 0,
            n => self.joins[n - 1].removed,
        };
        (offset + removed).min(self.original.len())
    }

    fn line_starts(&self) -> &[usize] {
        self.line_starts.get_or_init(|| {
            let newlines = self
                .original
                .iter()
                .enumerate()
                .filter(|&(_, &b)| b == b'\n')
                .map(|(i, _)| i + 1);
            std::iter::once(0).chain(newlines).collect()
        })
    }
}

// Finds what preprocess() removes from a file.
fn find_joins(original: &[u8]) -> Vec<Join> {
    let mut joins = Vec::new();
    let mut removed = 0;
    let mut pos = 0;

    while let Some(n) = original[pos..].iter().position(|&b| b == b'\\') {
        let start = pos + n;
        let len = match original[start + 1..] {
            [b'\n', ..] => 2,
            [b'\r', b'\n', ..] => 3,
            _ => 0,
        };

        if len > 0 {
            let offset = start - removed;
            removed += len;
            joins.push(Join { offset, removed });
        }
        pos = start + len.max(1);
    }

    joins
}

fn trigraph(text: &[u8]) -> Option<u8> {
    match text {
        [b'?', b'?', last, ..] => match last {
            b'=' => Some(b'#'),
            b'(' => Some(b'['),
            b')' => Some(b']'),
            b'<' => Some(b'{'),
            b'>' => Some(b'}'),
            b'/' => Some(b'\\'),
            b'\'' => Some(b'^'),
            b'!' => Some(b'|'),
            b'-' => Some(b'~'),
            _ => None,
        },
        _ => None,
    }
}

// Replaces trigraphs, and joins continued lines as a trigraph can be the \.
fn replace_trigraphs(original: &[u8]) -> (Vec<u8>, Vec<Join>) {
    let mut text = Vec::with_capacity(original.len());
    let mut joins = Vec::new();
    let mut pos = 0;

    while pos < original.len() {
        let (byte, len) = match trigraph(&original[pos..]) {
            Some(byte) => (byte, 3),
            None => (original[pos], 1),
        };
        pos += len;

        let newline_len = match original[pos..] {
            [b'\n', ..] if byte == b'\\' => 1,
            [b'\r', b'\n', ..] if byte == b'\\' => 2,
            _ => 0,
        };
        pos += newline_len;
        if newline_len == 0 {
            text.push(byte);
        }
        if newline_len > 0 || len > 1 {
            joins.push(Join {
                offset: text.len(),
                removed: pos - text.len(),
            });
        }
    }

    (text, joins)
}

// Comments can be in other encodings. This keeps everything at the same offset.
fn replace_invalid(mut bytes: Vec<u8>, replacement: u8) -> String {
    let mut pos = 0;

    while let Err(e) = str::from_utf8(&bytes[pos..]) {
        let start = pos + e.valid_up_to();
        pos = e.error_len().map_or(bytes.len(), |len| start + len);
        bytes[start..pos].fill(replacement);
    }

    String::from_utf8(bytes).unwrap()
}

// Every file which has been read. Each is only read once.
#[derive(Debug, Default)]
pub struct Sources {
    // Whether files can have trigraphs, which were removed in C23.
    has_trigraphs: bool,
    files: Vec<Rc<SourceFile>>,
    by_path: HashMap<PathBuf, FileId>,
    scratch: String,
}

impl Sources {
    pub fn new(standard: Standard) -> Self {
        Self {
            has_trigraphs: standard < Standard::C23,
            ..Self::default()
        }
    }

    pub fn load(&mut self, path: &Path) -> io::Result<Rc<SourceFile>> {
        if let Some(&id) = self.by_path.get(path) {
            return Ok(self.get(id).clone());
        }

        let mut file = File::open(path)?;
        let metadata = file.metadata()?;
        let mut original = Vec::with_capacity(metadata.len() as usize);
        file.read_to_end(&mut original)?;
        // Offsets into files are kept as 32 bits.
        if u32::try_from(original.len()).is_err() {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        let identity = (metadata.dev(), metadata.ino());
        let has_trigraphs =
            self.has_trigraphs && original.windows(2).any(|w| w == b"??");
        Ok(self.add_file(path, original, Some(identity), has_trigraphs))
    }

    // Adds a file which isn't on the disk.
    pub fn add(&mut self, path: &Path, original: Vec<u8>) -> Rc<SourceFile> {
        self.add_file(path, original, None, false)
    }

    fn add_file(
        &mut self,
        path: &Path,
        original: Vec<u8>,
        identity: Option<(u64, u64)>,
        has_trigraphs: bool,
    ) -> Rc<SourceFile> {
        let id = FileId(self.files.len() as u32);
        let file = Rc::new(SourceFile::new(
            id,
            path,
            original,
            identity,
            has_trigraphs,
        ));
        self.files.push(file.clone());
        self.by_path.insert(path.to_path_buf(), id);
        file
    }

    pub fn exists(&self, path: &Path) -> bool {
        self.by_path.contains_key(path) || path.is_file()
    }

    pub fn get(&self, id: FileId) -> &Rc<SourceFile> {
        &self.files[id.0 as usize]
    }

    pub fn text(&self, token: &Token) -> &str {
        if token.file == SCRATCH {
            &self.scratch[token.start as usize..token.end as usize]
        } else {
            self.get(token.file).text_of(token)
        }
    }

    // Returns where the text starts and ends in the scratch text.
    pub fn add_scratch(&mut self, text: &str) -> (u32, u32) {
        let start = self.scratch.len() as u32;
        self.scratch.push_str(text);
        (start, self.scratch.len() as u32)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ContextId(NonZeroU32);

// Where some of the output came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Origin {
    pub file: FileId,
    pub offset: u32,
    pub context: Option<ContextId>,
}

// Why some text is part of the output, if it isn't just from the main file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Context {
    IncludedFrom(Origin),
    ExpandedFrom(Origin),
}

// Where a #line says that the lines after it came from.
#[derive(Debug)]
struct LineChange {
    offset: u32,
    // The line after it, and what that should be instead.
    line: usize,
    new_line: usize,
    // The new name of the file if there is one, in quotes.
    name: Option<Rc<str>>,
}

#[derive(Debug)]
struct Run {
    output: u32,
    origin: Origin,
    // Whether it was made by whatever is at the origin, instead of copied.
    is_made: bool,
}

// Finds where each part of the output came from. The output is made of runs,
// each of which was copied from one place.
#[derive(Debug, Default)]
pub struct SourceMap {
    runs: Vec<Run>,
    contexts: Vec<Context>,
    // These are separate for each time that a file is included.
    line_changes: HashMap<(FileId, Option<ContextId>), Vec<LineChange>>,
}

impl SourceMap {
    pub fn add_context(&mut self, context: Context) -> ContextId {
        self.contexts.push(context);
        ContextId(NonZeroU32::new(self.contexts.len() as u32).unwrap())
    }

    pub fn context(&self, id: ContextId) -> Context {
        self.contexts[id.0.get() as usize - 1]
    }

    pub fn context_of(&self, place: &Origin) -> Option<Context> {
        place.context.map(|id| self.context(id))
    }

    // The place which led to a context.
    pub fn context_origin(&self, id: ContextId) -> Origin {
        let (Context::IncludedFrom(origin) | Context::ExpandedFrom(origin)) =
            self.context(id);
        origin
    }

    // The place in a file which led to this, if it's text that macros have made.
    pub fn in_file(&self, mut origin: Origin) -> Origin {
        while origin.file == SCRATCH
            && let Some(id) = origin.context
        {
            origin = self.context_origin(id);
        }
        origin
    }

    // The place in a file which led to this, if that's inside a macro.
    pub fn expanded_from(&self, mut origin: Origin) -> Origin {
        while let Some(id) = origin.context
            && let Context::ExpandedFrom(outer) = self.context(id)
        {
            origin = outer;
        }
        origin
    }

    // Changes the number of a line, and maybe the name of its file, from there on.
    pub fn change_line(
        &mut self,
        directive: Origin,
        line: usize,
        new_line: usize,
        name: Option<Rc<str>>,
    ) {
        let changes = self
            .line_changes
            .entry((directive.file, directive.context))
            .or_default();
        let name = name.or_else(|| changes.last()?.name.clone());
        changes.push(LineChange {
            offset: directive.offset,
            line,
            new_line,
            name,
        });
    }

    fn line_change(&self, place: &Origin) -> Option<&LineChange> {
        let changes = self.line_changes.get(&(place.file, place.context))?;
        let n = changes.partition_point(|c| c.offset <= place.offset);
        changes[..n].last()
    }

    // The line of a place in a file, and the file's name if #line has changed it.
    pub fn line(
        &self,
        place: &Origin,
        sources: &Sources,
    ) -> (usize, Option<&Rc<str>>) {
        let line = sources.get(place.file).line(place.offset as usize);
        match self.line_change(place) {
            // The directive itself can be over a few lines.
            Some(change) => (
                (line + change.new_line).saturating_sub(change.line),
                change.name.as_ref(),
            ),
            None => (line, None),
        }
    }

    // The name of the file which a place is in, in quotes.
    pub fn file_name(&self, place: &Origin, sources: &Sources) -> Rc<str> {
        match self.line_change(place) {
            Some(LineChange {
                name: Some(name), ..
            }) => name.clone(),
            _ => {
                let path = &sources.get(place.file).path;
                quote(&path.to_string_lossy()).into()
            }
        }
    }

    // Records where the output comes from, from this offset on. Offsets must be
    // added in order.
    pub fn add(&mut self, output: usize, origin: Origin) {
        let output = output as u32;

        if let Some(last) = self.runs.last() {
            debug_assert!(last.output <= output);
            if !last.is_made && last.origin_at(output) == origin {
                return;
            }
        }
        self.runs.push(Run {
            output,
            origin,
            is_made: false,
        });
    }

    // Records what made the output from this offset on.
    pub fn add_made(&mut self, output: usize, origin: Origin) {
        self.runs.push(Run {
            output: output as u32,
            origin,
            is_made: true,
        });
    }

    pub fn find(&self, output: usize) -> Option<Origin> {
        let output = output as u32;
        let nr_runs = self.runs.partition_point(|run| run.output <= output);
        let run = &self.runs[nr_runs.checked_sub(1)?];
        Some(run.origin_at(output))
    }
}

impl Run {
    fn origin_at(&self, output: u32) -> Origin {
        let copied = if self.is_made {
            0
        } else {
            output - self.output
        };
        Origin {
            offset: self.origin.offset + copied,
            ..self.origin
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(text: &[u8]) -> SourceFile {
        file_with(text, false)
    }

    fn file_with(text: &[u8], has_trigraphs: bool) -> SourceFile {
        let path = Path::new("test.c");
        SourceFile::new(FileId(0), path, text.to_vec(), None, has_trigraphs)
    }

    fn origin(offset: u32, context: Option<ContextId>) -> Origin {
        Origin {
            file: FileId(0),
            offset,
            context,
        }
    }

    #[test]
    fn finds_lines_and_columns() {
        let file = file(b"int a;\n  int \xC3\xA9 = b;\r\n");
        let b = file.text.find('b').unwrap();
        let location = file.locate(b);
        assert_eq!((location.line, location.column), (2, 11));
        assert_eq!(file.line_text(2), "  int \u{e9} = b;");
    }

    #[test]
    fn finds_places_in_continued_lines() {
        let file = file(b"a \\\n b\\\\\n\\\r\n\\\nc\\d\ne");
        assert!(file.text.starts_with("a  b\\c\\d\ne"));

        let places = [
            ('a', 1, 1, "a \\"),
            ('b', 2, 2, " b\\\\"),
            ('c', 5, 1, "c\\d"),
            ('d', 5, 3, "c\\d"),
            ('e', 6, 1, "e"),
        ];
        for (name, line, column, text) in places {
            let location = file.locate(file.text.find(name).unwrap());
            assert_eq!(location, Location { line, column });
            assert_eq!(file.line_text(line), text);
        }
    }

    #[test]
    fn joins_match_the_text() {
        // Long enough to use whole SIMD chunks.
        let mut text = Vec::new();
        for i in 0..200 {
            text.extend(vec![b'x'; i % 71]);
            text.extend(
                [&b"\\\n"[..], b"\\\r\n", b"\\", b"\\\\\n", b"\n"][i % 5],
            );
        }
        let file = file(&text);

        for offset in 0..file.text.len() - 4 {
            let original = file.original[file.original_offset(offset)];
            assert_eq!(file.text.as_bytes()[offset], original);
        }
    }

    #[test]
    fn replaces_trigraphs() {
        let file = file_with(b"a??(b??)??=\nc???/\r\nd\\\ne??", true);
        assert!(file.text.starts_with("a[b]#\nc?de??"), "{}", file.text);

        for (name, line, column) in [
            ('[', 1, 2),
            ('b', 1, 5),
            ('#', 1, 9),
            ('d', 3, 1),
            ('e', 4, 1),
        ] {
            let location = file.locate(file.text.find(name).unwrap());
            assert_eq!(location, Location { line, column }, "{name}");
        }
    }

    #[test]
    fn finds_the_end() {
        assert_eq!(file(b"").locate(0).line, 1);
        assert_eq!(file(b"a\\\n").locate(1).line, 2);
        assert_eq!(file(b"a\nb").locate(100).column, 2);
    }

    #[test]
    fn keeps_offsets_with_invalid_utf8() {
        let file = file(b"/* \xE9t\xE9 */ \xF0\x9F a");
        assert!(file.text.starts_with("/* \x1At\x1A */ \x1A\x1A a"));
        assert_eq!(file.locate(12).column, 13);
        assert_eq!(file.line_text(1), "/* ?t? */ ?? a");
    }

    #[test]
    fn maps_output_to_its_origin() {
        let mut map = SourceMap::default();
        map.add(2, origin(10, None));
        map.add(4, origin(12, None));
        assert_eq!(map.runs.len(), 1);

        let context = map.add_context(Context::ExpandedFrom(origin(20, None)));
        map.add(8, origin(3, Some(context)));
        map.add(9, origin(21, None));

        assert_eq!(map.find(1), None);
        assert_eq!(map.find(2), Some(origin(10, None)));
        assert_eq!(map.find(7), Some(origin(15, None)));
        assert_eq!(map.find(8), Some(origin(3, Some(context))));
        assert_eq!(map.find(100), Some(origin(112, None)));
        assert_eq!(
            map.context(context),
            Context::ExpandedFrom(origin(20, None))
        );
    }
}
