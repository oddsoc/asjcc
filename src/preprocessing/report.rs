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

use super::macros::unquote;
use super::scanner::token_end;
use super::source::{Context, Origin};
use super::{Failure, Preprocessor};
use crate::errors::{
    Error, ErrorClass, Excerpt, MAX_ERRORS, Report, SemanticError, SourceLoc,
    print,
};

// How many lines are shown before the one with the error.
const NR_LINES_BEFORE: usize = 2;

// How many macros and files are listed as being around an error.
const MAX_NOTES: usize = 10;

impl Preprocessor {
    // Shows an error which stopped the preprocessor.
    pub fn report(&self, failure: &Failure) {
        print("error", &[self.failure_report(failure)]);
    }

    pub(super) fn report_warning(&self, failure: &Failure) {
        print("warning", &[self.failure_report(failure)]);
    }

    // Shows errors from after preprocessing, which have places in the output.
    pub fn report_errors(&self, errors: &[Error]) {
        let shown = &errors[..errors.len().min(MAX_ERRORS)];
        let reports: Vec<_> = shown
            .iter()
            .map(|error| self.output_report(error))
            .collect();
        print("error", &reports);

        if errors.len() > MAX_ERRORS {
            let name = self.main_file_name();
            eprintln!("{}: too many errors, stopping now", name);
        }
    }

    // Shows warnings from after preprocessing, other than those which are about a
    // system header.
    pub fn report_warnings(&self, warnings: &[Error]) {
        let is_shown = |warning: &&Error| {
            let place = warning.loc.and_then(|loc| self.find_in_output(loc));
            place.is_none_or(|(origin, _)| {
                let place = self.outside_system_macros(origin);
                let is_system = |origin: Origin| {
                    self.sources.get(origin.file).is_system.get()
                };
                // Only the C library can do anything about this. Its headers say
                // not to warn about it, but only to compilers that they know.
                let is_library = is_system(origin)
                    && matches!(
                        warning.class,
                        ErrorClass::Semantic(
                            SemanticError::StatementsInExpression
                        )
                    );
                !is_library && !is_system(place)
            })
        };
        let reports: Vec<_> = warnings
            .iter()
            .filter(is_shown)
            .take(MAX_ERRORS)
            .map(|warning| self.output_report(warning))
            .collect();
        print("warning", &reports);
    }

    fn failure_report(&self, failure: &Failure) -> Report {
        self.place_report(failure.origin, failure.end, failure.class.message())
    }

    fn output_report(&self, error: &Error) -> Report {
        let message = error.class.message();
        match error.loc.and_then(|loc| self.find_in_output(loc)) {
            Some((origin, end)) => self.place_report(origin, end, message),
            None => Report {
                file: self.main_file_name(),
                message,
                excerpt: None,
                notes: Vec::new(),
            },
        }
    }

    // The file, line and column which some of the output came from. For what a
    // macro became, that's where the macro was used.
    pub fn locate(&self, offset: usize) -> Option<(String, usize, usize)> {
        let map = &self.output.map;
        let place = map.in_file(map.expanded_from(map.find(offset)?));
        let file = self.sources.get(place.file);

        Some((
            self.name_of_file(&place),
            map.line(&place, &self.sources).0,
            file.locate(place.offset as usize).column,
        ))
    }

    // Finds where some of the output starts and ends. The end isn't known if
    // they're from different places.
    fn find_in_output(&self, loc: SourceLoc) -> Option<(Origin, Option<u32>)> {
        let map = &self.output.map;
        let start = map.find(loc.start)?;
        let last = map.find(loc.end.saturating_sub(1).max(loc.start))?;

        let is_together = start.file == last.file
            && start.context == last.context
            && start.offset < last.offset;
        Some((start, is_together.then_some(last.offset + 1)))
    }

    fn place_report(
        &self,
        origin: Origin,
        end: Option<u32>,
        message: String,
    ) -> Report {
        let place = self.outside_system_macros(origin);
        let end = end.filter(|_| place == origin);
        Report {
            file: self.name_of_file(&place),
            message,
            excerpt: Some(self.excerpt(&place, end)),
            notes: self.notes(place),
        }
    }

    // An error inside a system header's macro is shown where the macro was used.
    fn outside_system_macros(&self, origin: Origin) -> Origin {
        let map = &self.output.map;
        let mut place = map.in_file(origin);

        while self.sources.get(place.file).is_system.get()
            && let Some(Context::ExpandedFrom(outer)) = map.context_of(&place)
        {
            place = map.in_file(outer);
        }
        place
    }

    fn excerpt(&self, place: &Origin, end: Option<u32>) -> Excerpt {
        let file = self.sources.get(place.file);
        let start = place.offset as usize;
        let end =
            end.map_or_else(|| token_end(&file.text, start), |n| n as usize);

        let location = file.locate(start);
        let first = location.line.saturating_sub(NR_LINES_BEFORE).max(1);
        let lines = (first..=location.line).map(|n| file.line_text(n));
        let range = file.original_range(start, end);

        Excerpt {
            line: self.output.map.line(place, &self.sources).0,
            column: location.column,
            len: range.end - range.start,
            lines: lines.collect(),
        }
    }

    // Lists the macros and files which are around a place.
    fn notes(&self, mut place: Origin) -> Vec<String> {
        let map = &self.output.map;
        let mut notes = Vec::new();

        while let Some(context) = map.context_of(&place) {
            let (Context::ExpandedFrom(outer) | Context::IncludedFrom(outer)) =
                context;
            place = map.in_file(outer);

            let file = self.sources.get(place.file);
            let start = place.offset as usize;
            let name = self.name_of_file(&place);
            let line = map.line(&place, &self.sources).0;
            notes.push(match context {
                Context::ExpandedFrom(_) => format!(
                    "{}:{}:{}: in the expansion of '{}'",
                    name,
                    line,
                    file.locate(start).column,
                    &file.text[start..token_end(&file.text, start)],
                ),
                Context::IncludedFrom(_) => {
                    format!("{name}:{line}: in a file included from here")
                }
            });
        }

        if notes.len() > MAX_NOTES {
            let nr_left = notes.len() - MAX_NOTES;
            notes.truncate(MAX_NOTES);
            notes.push(format!("... and {nr_left} more"));
        }
        notes
    }

    fn name_of_file(&self, place: &Origin) -> String {
        unquote(&self.output.map.file_name(place, &self.sources))
    }

    pub fn main_file_name(&self) -> String {
        self.main_path.to_string_lossy().into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::standard::Standard;
    use crate::target::Target;
    use std::path::Path;

    // Reports an error at some text in the output, or the preprocessor's error.
    fn report(files: &[(&str, &str)], wanted: &str) -> String {
        let mut preprocessor =
            Preprocessor::new(Standard::default(), Target::default());
        for (path, text) in files {
            preprocessor.sources.add(Path::new(path), (*text).into());
        }

        let report = match preprocessor.run(Path::new(files[0].0)).unwrap() {
            Ok(text) => {
                let start = text.find(wanted).unwrap();
                let end = start + wanted.len();
                let loc = SourceLoc { start, end };
                let place = preprocessor.find_in_output(loc).unwrap();
                preprocessor.place_report(place.0, place.1, "bad".to_string())
            }
            Err(failure) => preprocessor.failure_report(&failure),
        };
        let text = report.format("error", 1);
        text.replace("\x1b[31m", "").replace("\x1b[0m", "")
    }

    #[test]
    fn shows_the_original_line() {
        let text = "int a;\n\n\tint \u{e9} = \\\n\tbroken; // b\n";
        assert_eq!(
            report(&[("a.c", text)], "broken"),
            "a.c:4:2: error: bad\n \
             2 │  \n \
             3 │  \tint \u{e9} = \\\n \
             4 │  \tbroken; // b\n   \
               │  \t~~~~~^\n"
        );
    }

    #[test]
    fn lists_what_is_around_an_error() {
        let files = [
            ("a.c", "#include \"b.h\"\n"),
            ("b.h", "#define F(x) (x + y)\n#define G F(1)\nG"),
        ];
        assert_eq!(
            report(&files, "y"),
            "b.h:1:19: error: bad\n \
             1 │  #define F(x) (x + y)\n   \
               │                    ^\n\
             b.h:2:11: in the expansion of 'F'\n\
             b.h:3:1: in the expansion of 'G'\n\
             a.c:1: in a file included from here\n"
        );
    }

    #[test]
    fn shows_arguments_where_they_were_written() {
        let text = "#define F(x) (x)\nF(abc)";
        let shown = report(&[("a.c", text)], "abc");
        assert!(shown.starts_with("a.c:2:3: error"), "{shown}");
        assert!(!shown.contains("expansion"), "{shown}");
    }

    #[test]
    fn shows_what_made_some_text() {
        for text in ["#define F(x) x##c\nF(ab) d", "#define G F\nabc d"] {
            let shown = report(&[("a.c", text)], "abc");
            assert!(shown.starts_with("a.c:2:1: error"), "{shown}");
        }
        let shown = report(&[("a.c", "#define F a ## +\nx F")], "");
        assert!(shown.starts_with("a.c:2:3: error"), "{shown}");
    }

    #[test]
    fn shows_where_system_macros_are_used() {
        let files = [
            ("a.c", "#include <b.h>\n#define F SYSTEM\nF"),
            ("/usr/include/b.h", "#define SYSTEM OTHER\n#define OTHER y"),
        ];
        let shown = report(&files, "y");
        assert!(shown.starts_with("a.c:2:11: error"), "{shown}");
        assert!(shown.ends_with("a.c:3:1: in the expansion of 'F'\n"));
    }

    #[test]
    fn limits_how_much_is_listed() {
        let shown = report(&[("a.c", "#include \"a.c\"")], "");
        assert_eq!(shown.matches("included from").count(), MAX_NOTES);
        assert!(shown.ends_with("... and 190 more\n"), "{shown}");
    }

    #[test]
    fn locates_macros_where_they_are_used() {
        let mut preprocessor =
            Preprocessor::new(Standard::default(), Target::default());
        let text = "#define F(x) (x + y)\n#define G F(1)\n\n  G;\n";
        preprocessor.sources.add(Path::new("a.c"), text.into());
        let output = preprocessor.run(Path::new("a.c")).unwrap().unwrap();
        for wanted in ["y", "1", "("] {
            let offset = output.find(wanted).unwrap();
            let place = preprocessor.locate(offset);
            assert_eq!(place, Some(("a.c".to_string(), 4, 3)), "{wanted}");
        }
    }

    #[test]
    fn uses_changed_lines() {
        let text = "#line 50 \"dir\\\\b.y\"\n\nabc";
        let shown = report(&[("a.c", text)], "abc");
        assert!(shown.starts_with("dir\\b.y:51:1: error"), "{shown}");
    }
}
