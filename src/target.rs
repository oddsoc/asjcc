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

use std::fmt::Debug;

use crate::abi::Abi;
use crate::air::tac::AirStage;
use crate::mir::MirGenerator;
use crate::mir::x86_64::sysv;

// What the program is being compiled to run on.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    #[default]
    X86_64Linux,
}

// A program which has been compiled, but hasn't been written as assembly yet.
pub trait Code: Debug {
    fn emit(&self, filepath: &str);
}

const X86_64_LINUX_MACROS: &str = r#"
#define __x86_64__ 1
#define __x86_64 1
#define __amd64__ 1
#define __amd64 1
#define __linux__ 1
#define __linux 1
#define __gnu_linux__ 1
#define __unix__ 1
#define __unix 1
#define __ELF__ 1
#define __LDBL_MANT_DIG__ 64
"#;

impl Target {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "x86_64-linux-gnu" => Some(Self::X86_64Linux),
            _ => None,
        }
    }

    pub fn abi(self) -> &'static dyn Abi {
        match self {
            Self::X86_64Linux => &sysv::SysvAbi,
        }
    }

    // Defines the macros which other targets don't have, or have other values
    // for.
    pub fn macros(self) -> &'static str {
        match self {
            Self::X86_64Linux => X86_64_LINUX_MACROS,
        }
    }

    // Where the C library's headers are.
    pub fn system_directories(self) -> &'static [&'static str] {
        match self {
            Self::X86_64Linux => &[
                "/usr/local/include",
                "/usr/include/x86_64-linux-gnu",
                "/usr/include",
            ],
        }
    }

    // The C compiler which assembles and links, and the options it needs.
    pub fn linker(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::X86_64Linux => ("cc", &["-no-pie"]),
        }
    }

    pub fn generate(self, stage: AirStage) -> Box<dyn Code> {
        match self {
            Self::X86_64Linux => {
                Box::new(sysv::mir::MirGenerator::new().lower(stage))
            }
        }
    }
}
