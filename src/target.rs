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
use crate::air::AirStage;
use crate::air::optimise::Optimisations;
use crate::mir::{
    riscv64,
    x86_64::sysv::{
        self,
        shorten::{load_whole_registers, shorten},
    },
};

// What the program is being compiled to run on.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    #[default]
    X86_64Linux,
    Riscv64Linux,
    // Bare metal, where every pointer is a CHERI capability.
    Riscv64Purecap,
    // The same with CheriBSD.
    Riscv64Cheribsd,
}

// What the code is going to be part of.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    #[default]
    Program,
    // A program which can be loaded anywhere in memory.
    PositionIndependentProgram,
    SharedLibrary,
}

impl Output {
    // Whether something else can have its own version of a function or variable,
    // which is used instead.
    pub fn is_replaceable(self) -> bool {
        self == Self::SharedLibrary
    }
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

macro_rules! riscv64_macros {
    ($others:literal) => {
        concat!(
            r#"
#define __riscv 1
#define __riscv_xlen 64
#define __riscv_flen 64
#define __riscv_float_abi_double 1
#define __riscv_mul 1
#define __riscv_div 1
#define __riscv_muldiv 1
#define __riscv_atomic 1
#define __riscv_fdiv 1
#define __riscv_fsqrt 1
#define __riscv_compressed 1
#define __riscv_cmodel_medany 1
#define __CHAR_UNSIGNED__ 1
#define __ELF__ 1
#define __LDBL_MANT_DIG__ 113
"#,
            $others
        )
    };
}

const RISCV64_LINUX_MACROS: &str = riscv64_macros!(
    r#"
#define __linux__ 1
#define __linux 1
#define __gnu_linux__ 1
#define __unix__ 1
#define __unix 1
"#
);

macro_rules! riscv64_purecap_macros {
    ($others:literal) => {
        concat!(
            riscv64_macros!(
                r#"
#define __riscv_y 910000
#define __riscv_clen 128
#define __CHERI__ 1
#define __CHERI_PURE_CAPABILITY__ 2
#define __CHERI_CAPABILITY_WIDTH__ 128
#define __CHERI_ADDRESS_BITS__ 64
#define __SIZEOF_CHERI_CAPABILITY__ 16
#define __SIZEOF_INTCAP__ 16
#define __SIZEOF_UINTCAP__ 16
#define __intcap_t __intcap
#define __uintcap_t unsigned __intcap
#define __capability
#define __has_feature(name) __asjcc_feature_##name
#define __has_extension(name) __asjcc_feature_##name
#define __asjcc_feature_capabilities 1
#define __asjcc_feature_c_alignas 1
#define __asjcc_feature_c_generic_selections 1
#define __asjcc_feature_c_static_assert 1
#define __asjcc_feature_c_thread_local 1
"#
            ),
            $others
        )
    };
}

const RISCV64_PURECAP_MACROS: &str = riscv64_purecap_macros!("");

const RISCV64_CHERIBSD_MACROS: &str = riscv64_purecap_macros!(
    r#"
#define __FreeBSD__ 15
#define __CHERI_TGOT_TLS__ 1
#define __unix__ 1
#define __unix 1
#define _USE_CTYPE_INLINE_ 1
"#
);

impl Target {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "x86_64-linux-gnu" => Some(Self::X86_64Linux),
            "riscv64-linux-gnu" => Some(Self::Riscv64Linux),
            "riscv64y-none-elf" => Some(Self::Riscv64Purecap),
            "riscv64y-unknown-freebsd" => Some(Self::Riscv64Cheribsd),
            _ => None,
        }
    }

    pub fn abi(self) -> &'static Abi {
        match self {
            Self::X86_64Linux => &sysv::SYSV,
            Self::Riscv64Linux => &riscv64::LP64D,
            Self::Riscv64Purecap => &riscv64::L64PC128D,
            Self::Riscv64Cheribsd => &riscv64::CHERIBSD,
        }
    }

    // Whether something can be loaded or stored at any address, and quickly.
    pub fn allows_unaligned(self) -> bool {
        self == Self::X86_64Linux
    }

    // Whether pointers are capabilities.
    pub fn is_purecap(self) -> bool {
        matches!(self, Self::Riscv64Purecap | Self::Riscv64Cheribsd)
    }

    // Whether the functions in <math.h> set errno when they're given something
    // which doesn't have a result. FreeBSD's never do.
    pub fn maths_sets_errno(self) -> bool {
        self != Self::Riscv64Cheribsd
    }

    // Whether code can be made for shared libraries, and for programs which can be
    // loaded anywhere. For CheriBSD all of it can, as symbols are always found
    // through the table of capabilities.
    pub fn has_position_independent_code(self) -> bool {
        matches!(self, Self::X86_64Linux | Self::Riscv64Cheribsd)
    }

    // Whether there's an instruction which chooses between two values.
    pub fn has_conditional_moves(self) -> bool {
        self == Self::X86_64Linux
    }

    // Defines the macros which other targets don't have, or have other values
    // for.
    pub fn macros(self) -> &'static str {
        match self {
            Self::X86_64Linux => X86_64_LINUX_MACROS,
            Self::Riscv64Linux => RISCV64_LINUX_MACROS,
            Self::Riscv64Purecap => RISCV64_PURECAP_MACROS,
            Self::Riscv64Cheribsd => RISCV64_CHERIBSD_MACROS,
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
            Self::Riscv64Linux => &["/usr/riscv64-linux-gnu/include"],
            Self::Riscv64Purecap => &[],
            Self::Riscv64Cheribsd => &["/usr/include"],
        }
    }

    // The C compiler which assembles and links, and the options it needs.
    pub fn linker(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::X86_64Linux => ("cc", &[]),
            Self::Riscv64Linux => ("riscv64-linux-gnu-gcc", &[]),
            Self::Riscv64Purecap => (
                "clang",
                &[
                    "--target=riscv64-none-elf",
                    "-march=rv64y0p910mafdc",
                    "-menable-experimental-extensions",
                    "-mabi=l64pc128d",
                    "-nostdlib",
                    "-static",
                    "-Wno-unused-command-line-argument",
                ],
            ),
            Self::Riscv64Cheribsd => (
                "clang",
                &[
                    "--target=riscv64-unknown-freebsd15",
                    "-march=rv64y0p910mafdc",
                    "-menable-experimental-extensions",
                    "-mabi=l64pc128d",
                    "-cheri-tgot-tls",
                    "-fuse-ld=lld",
                    "-Wno-unused-command-line-argument",
                ],
            ),
        }
    }

    // The option which says what to link, if it isn't what's made without one.
    pub fn output_option(self, output: Output) -> Option<&'static str> {
        match output {
            Output::Program => {
                let is_linux =
                    matches!(self, Self::X86_64Linux | Self::Riscv64Linux);
                is_linux.then_some("-no-pie")
            }
            Output::PositionIndependentProgram => Some("-pie"),
            Output::SharedLibrary => Some("-shared"),
        }
    }

    pub fn generate(
        self,
        stage: AirStage,
        options: &Optimisations,
        output: Output,
    ) -> Box<dyn Code> {
        match self {
            Self::X86_64Linux => {
                let mut program = sysv::lower::lower(stage, options, output);
                if options.shorten_instructions {
                    shorten(&mut program.objects);
                }
                if options.load_whole_registers {
                    load_whole_registers(&mut program.objects);
                }
                Box::new(program)
            }
            Self::Riscv64Linux
            | Self::Riscv64Purecap
            | Self::Riscv64Cheribsd => {
                Box::new(riscv64::lower::lower(stage, options, output))
            }
        }
    }
}
