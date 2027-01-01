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

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use super::scanner::Scanner;
use super::{Preprocessor, Result};

// System headers use plain C if they don't see a compiler which has the GNU
// extensions. Without __TINYC__ they would also remove every attribute.
const PREDEFINED: &str = r#"
#define __ASJCC__ 1
#define __TINYC__ 1

#define __STDC__ 1
#define __STDC_HOSTED__ 1
#define __STDC_UTF_16__ 1
#define __STDC_UTF_32__ 1
#define __STDC_EMBED_NOT_FOUND__ 0
#define __STDC_EMBED_FOUND__ 1
#define __STDC_EMBED_EMPTY__ 2
#define __STRICT_ANSI__ 1

/* glibc only has these for gcc and Clang. They declare something which has another
   name in the library. */
#define __REDIRECT(name, proto, alias) name proto __asm__(#alias)
#define __REDIRECT_NTH(name, proto, alias) \
    name proto __asm__(#alias) __THROW
#define __REDIRECT_NTHNL(name, proto, alias) \
    name proto __asm__(#alias) __THROWNL

#define __LP64__ 1
#define _LP64 1
#define __USER_LABEL_PREFIX__

#define __ORDER_LITTLE_ENDIAN__ 1234
#define __ORDER_BIG_ENDIAN__ 4321
#define __ORDER_PDP_ENDIAN__ 3412
#define __BYTE_ORDER__ __ORDER_LITTLE_ENDIAN__
#define __FLOAT_WORD_ORDER__ __ORDER_LITTLE_ENDIAN__

#define __ATOMIC_RELAXED 0
#define __ATOMIC_CONSUME 1
#define __ATOMIC_ACQUIRE 2
#define __ATOMIC_RELEASE 3
#define __ATOMIC_ACQ_REL 4
#define __ATOMIC_SEQ_CST 5

#define __CHAR_BIT__ 8
#define __BIGGEST_ALIGNMENT__ 16
#define __SIZEOF_SHORT__ 2
#define __SIZEOF_INT__ 4
#define __SIZEOF_LONG__ 8
#define __SIZEOF_LONG_LONG__ 8
#define __SIZEOF_FLOAT__ 4
#define __SIZEOF_DOUBLE__ 8
#define __SIZEOF_LONG_DOUBLE__ 16
#define __SIZEOF_POINTER__ 8
#define __SIZEOF_SIZE_T__ 8
#define __SIZEOF_PTRDIFF_T__ 8
#define __SIZEOF_WCHAR_T__ 4
#define __SIZEOF_WINT_T__ 4
#define __FLT_EVAL_METHOD__ 0

#define __SIZE_TYPE__ long unsigned int
#define __PTRDIFF_TYPE__ long int
#define __WCHAR_TYPE__ int
#define __WINT_TYPE__ unsigned int
#define __CHAR16_TYPE__ short unsigned int
#define __CHAR32_TYPE__ unsigned int
#define __INT8_TYPE__ signed char
#define __INT16_TYPE__ short int
#define __INT32_TYPE__ int
#define __INT64_TYPE__ long int
#define __INTMAX_TYPE__ long int
#define __INTPTR_TYPE__ long int
#define __UINT8_TYPE__ unsigned char
#define __UINT16_TYPE__ short unsigned int
#define __UINT32_TYPE__ unsigned int
#define __UINT64_TYPE__ long unsigned int
#define __UINTMAX_TYPE__ long unsigned int
#define __UINTPTR_TYPE__ long unsigned int

#define __SCHAR_MAX__ 0x7f
#define __SHRT_MAX__ 0x7fff
#define __INT_MAX__ 0x7fffffff
#define __LONG_MAX__ 0x7fffffffffffffffL
#define __LONG_LONG_MAX__ 0x7fffffffffffffffLL
#define __SIZE_MAX__ 0xffffffffffffffffUL
#define __PTRDIFF_MAX__ 0x7fffffffffffffffL
#define __WCHAR_MAX__ 0x7fffffff
#define __WCHAR_MIN__ (-__WCHAR_MAX__ - 1)
#define __WINT_MAX__ 0xffffffffU
#define __WINT_MIN__ 0U
#define __INT8_MAX__ 0x7f
#define __INT16_MAX__ 0x7fff
#define __INT32_MAX__ 0x7fffffff
#define __INT64_MAX__ 0x7fffffffffffffffL
#define __INTMAX_MAX__ 0x7fffffffffffffffL
#define __INTPTR_MAX__ 0x7fffffffffffffffL
#define __UINT8_MAX__ 0xff
#define __UINT16_MAX__ 0xffff
#define __UINT32_MAX__ 0xffffffffU
#define __UINT64_MAX__ 0xffffffffffffffffUL
#define __UINTMAX_MAX__ 0xffffffffffffffffUL
#define __UINTPTR_MAX__ 0xffffffffffffffffUL

#define __INT8_C(c) c
#define __INT16_C(c) c
#define __INT32_C(c) c
#define __INT64_C(c) c ## L
#define __INTMAX_C(c) c ## L
#define __UINT8_C(c) c
#define __UINT16_C(c) c
#define __UINT32_C(c) c ## U
#define __UINT64_C(c) c ## UL
#define __UINTMAX_C(c) c ## UL

/* The C library describes itself in this. */
#define __GCC_IEC_559_COMPLEX 0
#if __has_include(<stdc-predef.h>)
#include <stdc-predef.h>
#endif
"#;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct",
    "Nov", "Dec",
];

impl Preprocessor {
    pub fn add_predefined(&mut self) -> Result<()> {
        let path = Path::new("<built-in>");
        let version = self.standard.version();
        let macros = self.target.macros();
        let text =
            format!("{macros}{PREDEFINED}#define __STDC_VERSION__ {version}\n");
        let file = self.sources.add(path, text.into());
        file.is_system.set(true);
        self.process(Scanner::new(file, None))
    }

    // The values of __DATE__ and __TIME__, which are always in UTC.
    pub(super) fn date_and_time(&mut self) -> (String, String) {
        // This is the same for all of a file.
        let now = *self.time.get_or_insert_with(SystemTime::now);
        let seconds = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        format_time(seconds)
    }
}

fn format_time(seconds: u64) -> (String, String) {
    let mut day = seconds / 86400;
    let mut year = 1970;
    let mut month = 0;

    while day >= days_in_year(year) {
        day -= days_in_year(year);
        year += 1;
    }
    while day >= days_in_month(month, year) {
        day -= days_in_month(month, year);
        month += 1;
    }

    let date = format!("{} {:2} {}", MONTHS[month], day + 1, year);
    let (hours, minutes) = (seconds / 3600 % 24, seconds / 60 % 60);
    (date, format!("{hours:02}:{minutes:02}:{:02}", seconds % 60))
}

fn is_leap_year(year: u64) -> bool {
    year.is_multiple_of(4)
        && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

fn days_in_year(year: u64) -> u64 {
    if is_leap_year(year) { 366 } else { 365 }
}

fn days_in_month(month: usize, year: u64) -> u64 {
    match month {
        1 if is_leap_year(year) => 29,
        1 => 28,
        3 | 5 | 8 | 10 => 30,
        _ => 31,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_times() {
        for (seconds, date, time) in [
            (0, "Jan  1 1970", "00:00:00"),
            (951_782_399, "Feb 28 2000", "23:59:59"),
            (951_782_400, "Feb 29 2000", "00:00:00"),
            (1_735_689_599, "Dec 31 2024", "23:59:59"),
            (4_107_542_400, "Mar  1 2100", "00:00:00"),
        ] {
            let expected = (date.to_string(), time.to_string());
            assert_eq!(format_time(seconds), expected);
        }
    }
}
