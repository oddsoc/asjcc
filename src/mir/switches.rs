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

use crate::air::{AirArena, AirId};
use crate::types::{TypeRef, is_signed};

// A jump table needs this many cases to be worthwhile, and no more than this
// many entries for each of them.
const MIN_TABLE_CASES: usize = 5;
const MAX_ENTRIES_PER_CASE: u64 = 4;

// Any more than this are searched rather than being tried in turn.
const MAX_CASES_IN_TURN: usize = 4;

// Something to do with the value of a switch, going on to the next step if it
// doesn't jump. The labels are where to go.
pub enum Step {
    IfEqual(u64, usize),
    IfAtLeast(u64, usize),
    // Has a label for each value from the first one, and another for the rest.
    Table(u64, Vec<usize>, usize),
    Jump(usize),
    Label(usize),
}

// Works out how to find the case for a value of some type.
pub fn plan(
    air: &AirArena,
    ty: &TypeRef,
    cases: &[(u64, AirId)],
    default: AirId,
    has_tables: bool,
    next_label: &mut usize,
) -> Vec<Step> {
    let label = |id: AirId| air.label(id).unwrap();
    let mut cases: Vec<(u64, usize)> = cases
        .iter()
        .map(|(value, id)| (*value, label(*id)))
        .collect();
    // This puts them in order whether they're signed or not.
    let bias = (is_signed(ty) as u64) << 63;
    cases.sort_by_key(|(value, _)| value ^ bias);

    let groups = if has_tables {
        group_cases(&cases)
    } else {
        cases.chunks(1).collect()
    };
    let mut planner = Planner {
        default: label(default),
        next_label,
        steps: Vec::new(),
    };
    planner.search(&groups);
    planner.steps
}

struct Planner<'a> {
    default: usize,
    next_label: &'a mut usize,
    steps: Vec<Step>,
}

impl Planner<'_> {
    fn search(&mut self, groups: &[&[(u64, usize)]]) {
        if groups.len() > MAX_CASES_IN_TURN {
            let (low, high) = groups.split_at(groups.len() / 2);
            let label = new_label(self.next_label);
            self.steps.push(Step::IfAtLeast(high[0][0].0, label));
            self.search(low);
            self.steps.push(Step::Label(label));
            self.search(high);
            return;
        }

        for group in groups {
            if let [(case, label)] = group {
                self.steps.push(Step::IfEqual(*case, *label));
                continue;
            }
            let first = group[0].0;
            let last = group[group.len() - 1].0.wrapping_sub(first);
            let mut labels = vec![self.default; last as usize + 1];
            for (case, label) in *group {
                labels[case.wrapping_sub(first) as usize] = *label;
            }
            let next = new_label(self.next_label);
            self.steps.push(Step::Table(first, labels, next));
            self.steps.push(Step::Label(next));
        }
        self.steps.push(Step::Jump(self.default));
    }
}

pub fn new_label(next_label: &mut usize) -> usize {
    *next_label += 1;
    *next_label - 1
}

// Splits sorted cases into those which get a jump table, and single ones.
fn group_cases(cases: &[(u64, usize)]) -> Vec<&[(u64, usize)]> {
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
