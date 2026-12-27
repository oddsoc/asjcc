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

// A jump table needs this many cases to be worthwhile, and no more than this
// many entries for each of them.
const MIN_TABLE_CASES: usize = 5;
const MAX_ENTRIES_PER_CASE: u64 = 4;

// Any more than this are searched rather than being tried in turn.
pub const MAX_CASES_IN_TURN: usize = 4;

// Splits sorted cases into those which get a jump table, and single ones.
pub fn group_cases<L>(cases: &[(u64, L)]) -> Vec<&[(u64, L)]> {
    let mut groups = Vec::new();
    let mut rest = cases;

    while let Some((first, _)) = rest.first() {
        let len = rest
            .iter()
            .zip(1..)
            .take_while(|((value, _), count)| {
                value.wrapping_sub(*first) < count * MAX_ENTRIES_PER_CASE
            })
            .count();
        let (group, others) = rest.split_at(len);

        if len >= MIN_TABLE_CASES {
            groups.push(group);
        } else {
            groups.extend(group.chunks(1));
        }
        rest = others;
    }

    groups
}
