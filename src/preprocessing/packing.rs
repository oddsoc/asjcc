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
use super::{Preprocessor, Result};
use crate::errors::PreprocessingError::*;

// The most which the members of a struct can be aligned to, if there's a limit.
type Limit = Option<u8>;

#[derive(Debug, Default)]
pub struct Packing {
    current: Limit,
    // Those which were pushed, and the names some of them were given.
    saved: Vec<(Option<String>, Limit)>,
    // Each limit, and the offset in the output which it starts from.
    changes: Vec<(usize, Limit)>,
}

impl Packing {
    // The limit for a struct whose definition ends at this offset.
    pub fn limit_at(&self, offset: usize) -> Limit {
        let n = self.changes.partition_point(|(start, _)| *start <= offset);
        self.changes[..n].last().and_then(|(_, limit)| *limit)
    }

    // Goes back to how things were at the last push, or the last with this name.
    fn pop(&mut self, name: Option<&str>) -> bool {
        let found = self
            .saved
            .iter()
            .rposition(|(saved, _)| name.is_none() || saved.as_deref() == name);

        if let Some(n) = found {
            self.current = self.saved[n].1;
            self.saved.truncate(n);
        }
        found.is_some()
    }
}

impl Preprocessor {
    pub fn packing(&self) -> &Packing {
        &self.packing
    }

    // Takes what comes after #pragma pack.
    pub(super) fn pack(&mut self, name: &Token, rest: &[Token]) -> Result<()> {
        let [open, args @ .., close] = rest else {
            return Err(self.error(name, InvalidPack));
        };
        if !self.is(open, "(") {
            return Err(self.error(open, InvalidPack));
        }
        if !self.is(close, ")") {
            return Err(self.error(close, InvalidPack));
        }

        let is_name = |token: &Token| token.kind == Kind::Name;

        match args {
            [] => self.packing.current = None,
            [push, rest @ ..] if self.text(push) == "push" => {
                let (label, rest) = match rest {
                    [comma, label, rest @ ..]
                        if self.is(comma, ",") && is_name(label) =>
                    {
                        (Some(self.text(label).to_string()), rest)
                    }
                    _ => (None, rest),
                };
                let limit = match rest {
                    [] => self.packing.current,
                    [comma, limit] if self.is(comma, ",") => {
                        self.pack_limit(limit)?
                    }
                    [token, ..] => return Err(self.error(token, InvalidPack)),
                };
                self.packing.saved.push((label, self.packing.current));
                self.packing.current = limit;
            }
            [pop, rest @ ..] if self.text(pop) == "pop" => {
                let label = match rest {
                    [] => None,
                    [comma, label] if self.is(comma, ",") && is_name(label) => {
                        Some(self.text(label).to_string())
                    }
                    [token, ..] => return Err(self.error(token, InvalidPack)),
                };
                if !self.packing.pop(label.as_deref()) {
                    return Err(self.error(pop, PopWithoutPush));
                }
            }
            [limit] => self.packing.current = self.pack_limit(limit)?,
            [_, token, ..] => return Err(self.error(token, InvalidPack)),
        }

        let limit = self.packing.current;
        let start =
            self.output
                .write_pack(limit, self.place(name), &self.sources);
        self.packing.changes.push((start, limit));
        Ok(())
    }

    fn pack_limit(&self, token: &Token) -> Result<Limit> {
        if token.kind != Kind::Number {
            return Err(self.error(token, InvalidPack));
        }
        let text = self.text(token);
        match text.parse() {
            Ok(0) => Ok(None),
            Ok(limit @ (1 | 2 | 4 | 8 | 16)) => Ok(Some(limit)),
            _ => Err(self.error(token, InvalidPackLimit(text.to_string()))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Preprocessor, preprocess_text};
    use crate::standard::Standard;
    use crate::target::Target;
    use std::path::Path;

    // Checks the limits at each x in the output.
    fn check(text: &str, expected: &[u8]) {
        let mut preprocessor =
            Preprocessor::new(Standard::default(), Target::default());
        preprocessor.sources.add(Path::new("a.c"), text.into());
        let output = preprocessor.run(Path::new("a.c")).unwrap().unwrap();
        let limits: Vec<u8> = output
            .match_indices('x')
            .map(|(n, _)| preprocessor.packing().limit_at(n).unwrap_or(0))
            .collect();
        assert_eq!(limits, expected, "{text}");
    }

    #[test]
    fn keeps_a_stack() {
        check("x\n#pragma pack(2)\nx\n#pragma pack()\nx", &[0, 2, 0]);
        check(
            "#pragma pack(push, 1)
            x
            #pragma pack ( push )
            #pragma pack(4)
            x
            #pragma pack(pop)
            x
            #pragma pack(pop)
            x",
            &[1, 4, 1, 0],
        );
        check(
            "#pragma pack(push, outer, 1)
            #pragma pack(push, 2)
            #pragma pack(push, inner)
            x
            #pragma pack(pop, outer)
            x
            #pragma pack(16)
            x
            #pragma pack(0)
            x",
            &[2, 0, 16, 0],
        );
    }

    #[test]
    fn follows_the_order_of_the_output() {
        check(
            "#define PACKED(a) _Pragma(\"pack(push, 1)\") a _Pragma(\"pack(pop)\")
            #define SAME(a) a
            PACKED(x) x
            SAME(x PACKED(x) x)
            SAME(SAME(x PACKED(x) x)) x",
            &[1, 0, 0, 1, 0, 0, 1, 0, 0],
        );
    }

    #[test]
    fn rejects_invalid_packing() {
        let invalid =
            "expected 'pack(<alignment>)', 'pack(push)' or 'pack(pop)'";
        for args in [
            "",
            " 1",
            "(1",
            "(1) 2",
            "(,)",
            "(1, 2)",
            "(a)",
            "(push 1)",
            "(push, 1, a)",
            "(push,)",
            "(pop, 1)",
            "(pop, a, 1)",
        ] {
            let text = format!("#pragma pack{args}");
            assert_eq!(preprocess_text(&text).unwrap_err(), invalid, "{text}");
        }

        for limit in ["3", "32", "1000", "0x1", "1.0"] {
            let expected =
                format!("alignment must be 1, 2, 4, 8 or 16, not '{limit}'");
            let text = format!("_Pragma(\"pack({limit})\")");
            assert_eq!(preprocess_text(&text).unwrap_err(), expected);
        }

        for args in ["pop", "push, a)\n#pragma pack(pop, b"] {
            let text = format!("#pragma pack({args})");
            assert_eq!(
                preprocess_text(&text).unwrap_err(),
                "nothing has been pushed for this 'pop'"
            );
        }
    }
}
