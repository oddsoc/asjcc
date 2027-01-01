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

use crate::errors::SourceLoc;

#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Token {
    pub loc: SourceLoc,
    pub tag: TokenTag,
}

// Functions which the compiler provides itself.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum BuiltinFn {
    VaStart,
    VaCopy,
    VaEnd,
    VaArg,
    OffsetOf,
    Complex,
    // Makes space on the stack, which lasts until the function returns.
    Alloca,
    // Reverses the bytes of an integer which has this many.
    SwapBytes(usize),
    // Counts the zeros above the highest bit which is set in an integer of this
    // many bytes.
    LeadingZeros(&'static str, usize),
    Atomic(AtomicFn, AtomicObject),
    Capability(CapabilityFn),
}

// What a function which is atomic can be used on.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum AtomicObject {
    // Only objects which are _Atomic.
    Qualified,
    // An ordinary integer or pointer.
    Plain,
}

// Those which use an object in one step, as far as other threads can tell.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum AtomicFn {
    Load,
    Store,
    Exchange,
    CompareExchange,
    FetchAdd,
    FetchSub,
    FetchAnd,
    FetchOr,
    FetchXor,
    AddFetch,
    SubFetch,
    AndFetch,
    OrFetch,
    XorFetch,
    ThreadFence,
    SignalFence,
    IsLockFree,
}

impl AtomicFn {
    const ALL: [(Self, AtomicObject, &'static str); 28] = {
        use AtomicObject::*;
        [
            (Self::Load, Qualified, "__c11_atomic_load"),
            (Self::Store, Qualified, "__c11_atomic_store"),
            (Self::Exchange, Qualified, "__c11_atomic_exchange"),
            (
                Self::CompareExchange,
                Qualified,
                "__c11_atomic_compare_exchange_strong",
            ),
            (Self::FetchAdd, Qualified, "__c11_atomic_fetch_add"),
            (Self::FetchSub, Qualified, "__c11_atomic_fetch_sub"),
            (Self::FetchAnd, Qualified, "__c11_atomic_fetch_and"),
            (Self::FetchOr, Qualified, "__c11_atomic_fetch_or"),
            (Self::FetchXor, Qualified, "__c11_atomic_fetch_xor"),
            (Self::ThreadFence, Qualified, "__c11_atomic_thread_fence"),
            (Self::SignalFence, Qualified, "__c11_atomic_signal_fence"),
            (Self::IsLockFree, Plain, "__atomic_is_lock_free"),
            (Self::ThreadFence, Plain, "__atomic_thread_fence"),
            (Self::SignalFence, Plain, "__atomic_signal_fence"),
            (Self::Load, Plain, "__atomic_load_n"),
            (Self::Store, Plain, "__atomic_store_n"),
            (Self::Exchange, Plain, "__atomic_exchange_n"),
            (Self::CompareExchange, Plain, "__atomic_compare_exchange_n"),
            (Self::FetchAdd, Plain, "__atomic_fetch_add"),
            (Self::FetchSub, Plain, "__atomic_fetch_sub"),
            (Self::FetchAnd, Plain, "__atomic_fetch_and"),
            (Self::FetchOr, Plain, "__atomic_fetch_or"),
            (Self::FetchXor, Plain, "__atomic_fetch_xor"),
            (Self::AddFetch, Plain, "__atomic_add_fetch"),
            (Self::SubFetch, Plain, "__atomic_sub_fetch"),
            (Self::AndFetch, Plain, "__atomic_and_fetch"),
            (Self::OrFetch, Plain, "__atomic_or_fetch"),
            (Self::XorFetch, Plain, "__atomic_xor_fetch"),
        ]
    };

    pub fn from_name(name: &str) -> Option<(Self, AtomicObject)> {
        let (function, object, _) =
            Self::ALL.iter().find(|(_, _, n)| *n == name)?;
        Some((*function, *object))
    }

    pub fn name(self, object: AtomicObject) -> &'static str {
        let is_same = |entry: &&(Self, AtomicObject, _)| {
            entry.0 == self && entry.1 == object
        };
        Self::ALL.iter().find(is_same).unwrap().2
    }

    pub fn nr_args(self, object: AtomicObject) -> usize {
        match self {
            Self::ThreadFence | Self::SignalFence => 1,
            Self::Load | Self::IsLockFree => 2,
            // This is also told whether it can fail for no reason.
            Self::CompareExchange if object == AtomicObject::Plain => 6,
            Self::CompareExchange => 5,
            _ => 3,
        }
    }

    // How many of the arguments at the end say how it's ordered with the rest of
    // the program.
    pub fn nr_orders(self) -> usize {
        match self {
            Self::IsLockFree => 0,
            Self::CompareExchange => 2,
            _ => 1,
        }
    }
}

// Those which use capabilities, for the targets which have them.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum CapabilityFn {
    GetTag,
    GetAddress,
    GetBase,
    GetLength,
    GetOffset,
    GetPermissions,
    GetType,
    IsSealed,
    SetAddress,
    SetOffset,
    SetBounds,
    SetExactBounds,
    KeepPermissions,
    ClearTag,
    IsSame,
}

impl CapabilityFn {
    const ALL: [(Self, &'static str); 15] = [
        (Self::GetTag, "__builtin_cheri_tag_get"),
        (Self::GetAddress, "__builtin_cheri_address_get"),
        (Self::GetBase, "__builtin_cheri_base_get"),
        (Self::GetLength, "__builtin_cheri_length_get"),
        (Self::GetOffset, "__builtin_cheri_offset_get"),
        (Self::GetPermissions, "__builtin_cheri_perms_get"),
        (Self::GetType, "__builtin_cheri_type_get"),
        (Self::IsSealed, "__builtin_cheri_sealed_get"),
        (Self::SetAddress, "__builtin_cheri_address_set"),
        (Self::SetOffset, "__builtin_cheri_offset_set"),
        (Self::SetBounds, "__builtin_cheri_bounds_set"),
        (Self::SetExactBounds, "__builtin_cheri_bounds_set_exact"),
        (Self::KeepPermissions, "__builtin_cheri_perms_and"),
        (Self::ClearTag, "__builtin_cheri_tag_clear"),
        (Self::IsSame, "__builtin_cheri_equal_exact"),
    ];

    pub fn from_name(name: &str) -> Option<Self> {
        let (function, _) = Self::ALL.iter().find(|(_, n)| *n == name)?;
        Some(*function)
    }

    pub fn name(self) -> &'static str {
        let (_, name) = Self::ALL.iter().find(|(f, _)| *f == self).unwrap();
        name
    }

    // Whether it changes a capability, instead of finding something out.
    pub fn is_change(self) -> bool {
        matches!(
            self,
            Self::SetAddress
                | Self::SetOffset
                | Self::SetBounds
                | Self::SetExactBounds
                | Self::KeepPermissions
                | Self::ClearTag
        )
    }

    pub fn has_second_argument(self) -> bool {
        self == Self::IsSame || (self.is_change() && self != Self::ClearTag)
    }
}

impl std::fmt::Display for BuiltinFn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            BuiltinFn::VaStart => "__builtin_va_start",
            BuiltinFn::VaCopy => "__builtin_va_copy",
            BuiltinFn::VaEnd => "__builtin_va_end",
            BuiltinFn::VaArg => "__builtin_va_arg",
            BuiltinFn::OffsetOf => "__builtin_offsetof",
            BuiltinFn::Complex => "__builtin_complex",
            BuiltinFn::Alloca => "__builtin_alloca",
            BuiltinFn::SwapBytes(2) => "__builtin_bswap16",
            BuiltinFn::SwapBytes(4) => "__builtin_bswap32",
            BuiltinFn::SwapBytes(_) => "__builtin_bswap64",
            BuiltinFn::LeadingZeros(name, _) => name,
            BuiltinFn::Atomic(function, object) => function.name(*object),
            BuiltinFn::Capability(function) => function.name(),
        };
        write!(f, "{name}")
    }
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum TokenTag {
    Start,
    LeftParen,
    RightParen,
    LeftBrace,
    RightBrace,
    LeftBracket,
    RightBracket,
    Colon,
    Semicolon,
    Comma,
    Dot,
    Ellipsis,
    Arrow,
    DoubleQuote,
    Quote,
    Question,
    Tilde,
    Minus,
    MinusEq,
    Plus,
    PlusEq,
    Asterisk,
    MultEq,
    ForwardSlash,
    DivideEq,
    Percent,
    ModEq,
    LeftShift,
    LeftShiftEq,
    RightShift,
    RightShiftEq,
    Less,
    LessOrEq,
    Greater,
    GreaterOrEq,
    Eq,
    NotEq,
    Assign,
    Ampersand,
    AndEq,
    Bar,
    OrEq,
    Caret,
    XorEq,
    LAnd,
    LOr,
    Bang,
    InvEq,
    Decr,
    Incr,
    Void,
    Int,
    Long,
    Signed,
    Unsigned,
    Double,
    GoTo,
    Return,
    If,
    Else,
    Do,
    While,
    For,
    Switch,
    Case,
    Default,
    Break,
    Continue,
    Static,
    Extern,
    Auto,
    Register,
    Const,
    Volatile,
    Restrict,
    Union,
    Enum,
    Struct,
    TypeDef,
    SizeOf,
    Short,
    Inline,
    NoReturn,
    Float,
    VaList,
    IntCap,
    Extension,
    Attribute,
    Asm,
    AlignAs,
    Atomic,
    AlignOf,
    Generic,
    StaticAssert,
    ThreadLocal,
    Builtin(BuiltinFn),
    // The name of the function which it's used in.
    FunctionName,
    Char,
    _Bool,
    False,
    True,
    _Complex,
    _Imaginary,
    Identifier,
    ConstInt(i64),
    ConstLong(i64),
    ConstLongLong(i64),
    ConstUnsignedInt(u64),
    ConstUnsignedLong(u64),
    ConstUnsignedLongLong(u64),
    ConstFloat(f32),
    ConstDouble(f64),
    // This isn't given its value until it's parsed, to keep tokens small.
    ConstLongDouble,
    ConstString(bool),
    ConstChar(i32),
    End,
}

// What the prefix of a string or character says that it's made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Encoding {
    Plain,
    Utf8,
    Utf16,
    Utf32,
    Wide,
}

impl Encoding {
    // Takes the prefix off a literal.
    pub fn split(literal: &str) -> (Self, &str) {
        let (encoding, len) = match literal.as_bytes() {
            [b'u', b'8', ..] => (Self::Utf8, 2),
            [b'u', ..] => (Self::Utf16, 1),
            [b'U', ..] => (Self::Utf32, 1),
            [b'L', ..] => (Self::Wide, 1),
            _ => (Self::Plain, 0),
        };
        (encoding, &literal[len..])
    }

    // How many bytes each element of a string takes up.
    pub fn size(self) -> usize {
        match self {
            Self::Plain | Self::Utf8 => 1,
            Self::Utf16 => 2,
            Self::Utf32 | Self::Wide => 4,
        }
    }

    // The part of an escape sequence's value which fits in an element.
    pub fn truncate(self, value: u32) -> u32 {
        value & (u32::MAX >> (32 - 8 * self.size()))
    }

    pub fn push_value(self, bytes: &mut Vec<u8>, value: u32) {
        bytes.extend_from_slice(&value.to_le_bytes()[..self.size()]);
    }

    pub fn push_char(self, bytes: &mut Vec<u8>, ch: char) {
        match self {
            Self::Plain | Self::Utf8 => {
                let mut utf8 = [0; 4];
                bytes.extend_from_slice(ch.encode_utf8(&mut utf8).as_bytes());
            }
            Self::Utf16 => {
                for unit in ch.encode_utf16(&mut [0; 2]) {
                    self.push_value(bytes, *unit as u32);
                }
            }
            Self::Utf32 | Self::Wide => self.push_value(bytes, ch as u32),
        }
    }
}

impl std::fmt::Display for TokenTag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TokenTag::Start => write!(f, "start"),
            TokenTag::LeftParen => write!(f, "("),
            TokenTag::RightParen => write!(f, ")"),
            TokenTag::LeftBrace => write!(f, "{{"),
            TokenTag::RightBrace => write!(f, "}}"),
            TokenTag::LeftBracket => write!(f, "["),
            TokenTag::RightBracket => write!(f, "]"),
            TokenTag::Colon => write!(f, ":"),
            TokenTag::Semicolon => write!(f, ";"),
            TokenTag::Comma => write!(f, ","),
            TokenTag::Dot => write!(f, "."),
            TokenTag::Ellipsis => write!(f, "..."),
            TokenTag::Arrow => write!(f, "->"),
            TokenTag::DoubleQuote => write!(f, "\""),
            TokenTag::Quote => write!(f, "'"),
            TokenTag::Question => write!(f, "?"),
            TokenTag::Tilde => write!(f, "~"),
            TokenTag::Minus => write!(f, "-"),
            TokenTag::MinusEq => write!(f, "-="),
            TokenTag::Plus => write!(f, "+"),
            TokenTag::PlusEq => write!(f, "+="),
            TokenTag::Asterisk => write!(f, "*"),
            TokenTag::MultEq => write!(f, "*="),
            TokenTag::ForwardSlash => write!(f, "/"),
            TokenTag::DivideEq => write!(f, "/="),
            TokenTag::Percent => write!(f, "%"),
            TokenTag::ModEq => write!(f, "%="),
            TokenTag::LeftShift => write!(f, "<<"),
            TokenTag::LeftShiftEq => write!(f, "<<="),
            TokenTag::RightShift => write!(f, ">>"),
            TokenTag::RightShiftEq => write!(f, ">>="),
            TokenTag::Less => write!(f, "<"),
            TokenTag::LessOrEq => write!(f, "<="),
            TokenTag::Greater => write!(f, ">"),
            TokenTag::GreaterOrEq => write!(f, ">="),
            TokenTag::Eq => write!(f, "=="),
            TokenTag::NotEq => write!(f, "!="),
            TokenTag::Assign => write!(f, "="),
            TokenTag::Ampersand => write!(f, "&"),
            TokenTag::AndEq => write!(f, "&="),
            TokenTag::Bar => write!(f, "|"),
            TokenTag::OrEq => write!(f, "|="),
            TokenTag::Caret => write!(f, "^"),
            TokenTag::XorEq => write!(f, "^="),
            TokenTag::LAnd => write!(f, "&&"),
            TokenTag::LOr => write!(f, "||"),
            TokenTag::Bang => write!(f, "!"),
            TokenTag::InvEq => write!(f, "!="),
            TokenTag::Decr => write!(f, "--"),
            TokenTag::Incr => write!(f, "++"),
            TokenTag::Void => write!(f, "void"),
            TokenTag::Int => write!(f, "int"),
            TokenTag::Long => write!(f, "long"),
            TokenTag::Signed => write!(f, "signed"),
            TokenTag::Unsigned => write!(f, "unsigned"),
            TokenTag::Double => write!(f, "double"),
            TokenTag::GoTo => write!(f, "goto"),
            TokenTag::Return => write!(f, "return"),
            TokenTag::If => write!(f, "if"),
            TokenTag::Else => write!(f, "else"),
            TokenTag::Do => write!(f, "do"),
            TokenTag::While => write!(f, "while"),
            TokenTag::For => write!(f, "for"),
            TokenTag::Switch => write!(f, "switch"),
            TokenTag::Case => write!(f, "case"),
            TokenTag::Default => write!(f, "default"),
            TokenTag::Break => write!(f, "break"),
            TokenTag::Continue => write!(f, "continue"),
            TokenTag::Static => write!(f, "static"),
            TokenTag::Extern => write!(f, "extern"),
            TokenTag::Auto => write!(f, "auto"),
            TokenTag::Register => write!(f, "register"),
            TokenTag::Const => write!(f, "const"),
            TokenTag::Volatile => write!(f, "volatile"),
            TokenTag::Restrict => write!(f, "restrict"),
            TokenTag::Union => write!(f, "union"),
            TokenTag::Enum => write!(f, "enum"),
            TokenTag::Struct => write!(f, "struct"),
            TokenTag::TypeDef => write!(f, "typedef"),
            TokenTag::SizeOf => write!(f, "sizeof"),
            TokenTag::Short => write!(f, "short"),
            TokenTag::Inline => write!(f, "inline"),
            TokenTag::NoReturn => write!(f, "_Noreturn"),
            TokenTag::Float => write!(f, "float"),
            TokenTag::VaList => write!(f, "__builtin_va_list"),
            TokenTag::IntCap => write!(f, "__intcap"),
            TokenTag::Extension => write!(f, "__extension__"),
            TokenTag::Attribute => write!(f, "__attribute__"),
            TokenTag::Asm => write!(f, "__asm__"),
            TokenTag::AlignAs => write!(f, "_Alignas"),
            TokenTag::Atomic => write!(f, "_Atomic"),
            TokenTag::AlignOf => write!(f, "_Alignof"),
            TokenTag::Generic => write!(f, "_Generic"),
            TokenTag::ThreadLocal => write!(f, "_Thread_local"),
            TokenTag::StaticAssert => write!(f, "_Static_assert"),
            TokenTag::Builtin(builtin) => write!(f, "{builtin}"),
            TokenTag::FunctionName => write!(f, "__func__"),
            TokenTag::Char => write!(f, "char"),
            TokenTag::_Bool => write!(f, "bool"),
            TokenTag::False => write!(f, "false"),
            TokenTag::True => write!(f, "true"),
            TokenTag::_Complex => write!(f, "_Complex"),
            TokenTag::_Imaginary => write!(f, "_Imaginary"),
            TokenTag::Identifier => write!(f, "identifier"),
            TokenTag::ConstInt(val) => write!(f, "{}", val),
            TokenTag::ConstLong(val) => write!(f, "{}L", val),
            TokenTag::ConstLongLong(val) => write!(f, "{}LL", val),
            TokenTag::ConstUnsignedInt(val) => write!(f, "{}U", val),
            TokenTag::ConstUnsignedLong(val) => write!(f, "{}UL", val),
            TokenTag::ConstUnsignedLongLong(val) => write!(f, "{}ULL", val),
            TokenTag::ConstFloat(val) => write!(f, "{}f", val),
            TokenTag::ConstDouble(val) => write!(f, "{}", val),
            TokenTag::ConstLongDouble => write!(f, "long double constant"),
            TokenTag::ConstString(escaped) => {
                if *escaped {
                    write!(f, "string literal")
                } else {
                    write!(f, "\"...\"")
                }
            }
            TokenTag::ConstChar(val) => {
                let v = *val as u32;
                if (0x20..=0x7E).contains(&v) {
                    write!(f, "'{}'", v as u8 as char)
                } else if v <= 0xFF {
                    write!(f, "'\\x{:02x}'", v)
                } else {
                    write!(f, "'\\x{:x}'", v)
                }
            }
            TokenTag::End => write!(f, "end of file"),
        }
    }
}

impl Default for Token {
    fn default() -> Self {
        Self {
            loc: SourceLoc { start: 0, end: 0 },
            tag: TokenTag::Start,
        }
    }
}

impl<'buf> Token {
    #[inline]
    pub fn as_str(&self, buf: &'buf str) -> &'buf str {
        &buf[self.loc.start..self.loc.end]
    }

    #[inline]
    pub fn to_string(&self, buf: &'buf str) -> String {
        self.as_str(buf).to_string()
    }
}
