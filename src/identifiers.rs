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

// The version of C which is being compiled.

use std::ops::RangeInclusive;

use unicode_ident::{is_xid_continue, is_xid_start};

// What C17 allows in names, other than ASCII. C23 has its own rules, which are
// the XID ones.
const ALLOWED: [RangeInclusive<char>; 42] = [
    '\u{a8}'..='\u{a8}',
    '\u{aa}'..='\u{aa}',
    '\u{ad}'..='\u{ad}',
    '\u{af}'..='\u{af}',
    '\u{b2}'..='\u{b5}',
    '\u{b7}'..='\u{ba}',
    '\u{bc}'..='\u{be}',
    '\u{c0}'..='\u{d6}',
    '\u{d8}'..='\u{f6}',
    '\u{f8}'..='\u{167f}',
    '\u{1681}'..='\u{180d}',
    '\u{180f}'..='\u{1fff}',
    '\u{200b}'..='\u{200d}',
    '\u{202a}'..='\u{202e}',
    '\u{203f}'..='\u{2040}',
    '\u{2054}'..='\u{2054}',
    '\u{2060}'..='\u{218f}',
    '\u{2460}'..='\u{24ff}',
    '\u{2776}'..='\u{2793}',
    '\u{2c00}'..='\u{2dff}',
    '\u{2e80}'..='\u{2fff}',
    '\u{3004}'..='\u{3007}',
    '\u{3021}'..='\u{302f}',
    '\u{3031}'..='\u{d7ff}',
    '\u{f900}'..='\u{fd3d}',
    '\u{fd40}'..='\u{fdcf}',
    '\u{fdf0}'..='\u{fe44}',
    '\u{fe47}'..='\u{fffd}',
    '\u{10000}'..='\u{1fffd}',
    '\u{20000}'..='\u{2fffd}',
    '\u{30000}'..='\u{3fffd}',
    '\u{40000}'..='\u{4fffd}',
    '\u{50000}'..='\u{5fffd}',
    '\u{60000}'..='\u{6fffd}',
    '\u{70000}'..='\u{7fffd}',
    '\u{80000}'..='\u{8fffd}',
    '\u{90000}'..='\u{9fffd}',
    '\u{a0000}'..='\u{afffd}',
    '\u{b0000}'..='\u{bfffd}',
    '\u{c0000}'..='\u{cfffd}',
    '\u{d0000}'..='\u{dfffd}',
    '\u{e0000}'..='\u{efffd}',
];

// These can't come first.
const COMBINING: [RangeInclusive<char>; 4] = [
    '\u{300}'..='\u{36f}',
    '\u{1dc0}'..='\u{1dff}',
    '\u{20d0}'..='\u{20ff}',
    '\u{fe20}'..='\u{fe2f}',
];

fn is_in(ranges: &[RangeInclusive<char>], ch: char) -> bool {
    ranges.iter().any(|range| range.contains(&ch))
}

// Whether a name can start with a character which isn't ASCII.
pub fn can_start(ch: char) -> bool {
    is_xid_start(ch) || (is_in(&ALLOWED, ch) && !is_in(&COMBINING, ch))
}

// Whether a character which isn't ASCII can be in the rest of a name.
pub fn can_continue(ch: char) -> bool {
    is_xid_continue(ch) || is_in(&ALLOWED, ch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_what_names_can_have() {
        for ch in ['\u{e9}', '\u{3c0}', '\u{b2}', '\u{1f600}'] {
            assert!(can_start(ch) && can_continue(ch), "{ch}");
        }
        assert!(!can_start('\u{301}') && can_continue('\u{301}'));
        for ch in ['\u{ab}', '\u{b6}', '\u{d7}', '\u{2190}'] {
            assert!(!can_start(ch) && !can_continue(ch), "{ch}");
        }
    }
}
