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

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceLoc {
    pub start: usize,
    pub end: usize,
}

pub const MAX_ERRORS: usize = 20;

#[derive(Debug, Clone)]
pub struct Error {
    pub loc: Option<SourceLoc>,
    pub class: ErrorClass,
}

// Defines a kind of error, with the message for each one.
macro_rules! errors {
    ($name:ident {
        $($error:ident $(($($arg:ident: $ty:ty),*))? => $message:literal,)*
    }) => {
        #[derive(Debug, Clone)]
        pub enum $name {
            $($error $(($($ty),*))?,)*
        }

        impl $name {
            pub fn message(&self) -> String {
                match self {
                    $(Self::$error $(($($arg),*))? => format!($message),)*
                }
            }
        }
    };
}

macro_rules! error_classes {
    ($($class:ident($name:ident),)*) => {
        #[derive(Debug, Clone)]
        pub enum ErrorClass {
            $($class($name),)*
        }

        impl ErrorClass {
            pub fn message(&self) -> String {
                match self {
                    $(Self::$class(error) => error.message(),)*
                }
            }
        }

        $(impl From<$name> for ErrorClass {
            fn from(error: $name) -> Self {
                Self::$class(error)
            }
        })*
    };
}

error_classes! {
    Preprocessing(PreprocessingError),
    Tokenising(TokenisingError),
    Parsing(ParsingError),
    TypeChecking(TypeCheckingError),
    Semantic(SemanticError),
    Symbolic(SymbolError),
}

errors! {
    PreprocessingError {
        ExpectedMacroName(directive: String) =>
            "#{directive} needs the name of a macro",
        InvalidMacroName(name: String) =>
            "'{name}' can't be the name of a macro",
        ExpectedMacroParameter(got: String) =>
            "expected a macro parameter but got '{got}'",
        DuplicateMacroParameter(name: String) =>
            "duplicate macro parameter '{name}'",
        UnterminatedParameterList =>
            "expected ')' after the macro's parameters",
        StringiseNeedsParameter => "'#' must be followed by a macro parameter",
        PasteAtEnd => "'##' can't be at either end of a macro",
        UnterminatedVaOpt => "expected '(' and ')' after __VA_OPT__",
        InvalidPaste(left: String, right: String) =>
            "'{left}' and '{right}' can't be joined by '##'",
        WrongNumberOfArguments(name: String, needs: usize, got: usize) =>
            "macro '{name}' needs {needs} arguments but got {got}",
        UnterminatedArguments(name: String) =>
            "expected ')' after the arguments of macro '{name}'",
        MissingSpaceInMacro(name: String) =>
            "there must be a space after the name of macro '{name}'",
        MacroRedefined(name: String) => "macro '{name}' has been redefined",
        VaArgsOutsideMacro =>
            "__VA_ARGS__ is only for the definition of a macro with a '...'",
        ExtraTokens(directive: String) =>
            "there shouldn't be anything here, at the end of the #{directive}",
        MissingVariadicArgument(name: String) =>
            "macro '{name}' needs an argument for its '...' before C23",
        LineNumberOutOfRange =>
            "a line number should be between 1 and 2147483647",
        InvalidPragmaOperator => "_Pragma needs a string in parentheses",
        InvalidPack =>
            "expected 'pack(<alignment>)', 'pack(push)' or 'pack(pop)'",
        InvalidPackLimit(limit: String) =>
            "alignment must be 1, 2, 4, 8 or 16, not '{limit}'",
        PopWithoutPush => "nothing has been pushed for this 'pop'",
        InvalidDirective(name: String) => "invalid directive '#{name}'",
        ExpectedHeader => "expected \"file\" or <file>",
        FileNotFound(name: String) => "can't find '{name}'",
        UnreadableFile(path: String, reason: String) =>
            "can't read '{path}': {reason}",
        IncludeTooDeep => "too many files are inside each other",
        InvalidLineNumber => "expected a line number",
        InvalidFileName => "expected the name of a file in quotes",
        ExpectedEmbedParameter => "expected the name of an #embed parameter",
        UnknownEmbedParameter(name: String) =>
            "unknown #embed parameter '{name}'",
        DuplicateEmbedParameter(name: String) =>
            "duplicate #embed parameter '{name}'",
        NegativeEmbedParameter => "this #embed parameter can't be negative",
        OnlyInCondition(name: String) =>
            "'{name}' can only be used in #if and #elif",
        UnterminatedOperand => "expected '(' and ')' after this",
        ExpectedOperandName => "this needs a name in the parentheses",
        WarningDirective(text: String) => "#warning {text}",
        ErrorDirective(text: String) => "#error {text}",
        WithoutIf(directive: String) => "#{directive} without #if",
        AfterElse(directive: String) => "#{directive} after #else",
        UnterminatedIf => "expected #endif for this",
        EmptyCondition => "expected an expression",
        ExpectedOperand(operator: String) =>
            "expected an operand after '{operator}'",
        InvalidOperand(token: String) =>
            "'{token}' can't be used in a preprocessor expression",
        ExpectedOperator(token: String) =>
            "expected an operator before '{token}'",
        ExpectedInCondition(token: String) =>
            "expected '{token}' in the expression",
        DefinedNeedsName => "'defined' needs a name",
        FloatInCondition =>
            "a preprocessor expression can't have floating point constants",
        DivisionByZero => "division by zero in a preprocessor expression",
        InvalidUtf8 => "this isn't valid UTF-8",
    }
}

errors! {
    TokenisingError {
        InvalidDoubleLiteral => "invalid double literal",
        ExpectedHexadecimalDigits => "expected hexadecimal digits",
        ExpectedDigits => "expected digits",
        NotValidHexEscapeSequence => "not a valid hex escape sequence",
        NotValidUnicodeEscapeSequence => "not a valid unicode escape sequence",
        NotValidOctalEscapeSequence => "not a valid octal escape sequence",
        InvalidIntegerLiteral => "invalid integer literal",
        InvalidIdentifier(ident: String) => "invalid identifier: {ident}",
        UnterminatedBlockComment => "unterminated block comment",
        UnterminatedString => "unterminated string literal",
        UnterminatedCharLiteral => "unterminated character literal",
        NewlineInStringLiteral => "newline in string literal",
        NewlineInCharLiteral => "newline in character literal",
        InvalidCharLiteral => "invalid character literal",
    }
}

errors! {
    ParsingError {
        ExpectedTokButGot(got: String) => "unexpected token '{got}'",
        UnexpectedEof => "unexpected end of file",
        TypeNamesCannotHaveStorageClass =>
            "type names cannot have a storage class",
        ArrayDimensionCannotBeNegative(val: i64) =>
            "array dimension cannot be negative: {val}",
        VariableLengthInitialiser =>
            "an array with a variable length can't be initialised",
        ArrayDimensionMustBeConstantIntegerExpression =>
            "array dimension must be a constant integer expression",
        InvalidTypeSpecifier => "invalid type specifier",
        InvalidStorageClass => "invalid storage class",
        QualifiedVoidParam =>
            "void can't have a qualifier or storage class when it's the only parameter",
        InvalidNoReturn => "only functions can be _Noreturn",
        InvalidInline => "only functions other than main can be inline",
        ExcessElementsInInitialiser => "excess elements in initialiser",
        InvalidDesignator => "this kind of designator doesn't suit the type",
        DesignatorOutOfRange => "designator is outside of the array",
        EmptyInitialiserList => "cannot have an empty initialiser list",
        NoAssociation => "no association for this type",
        DuplicateAssociation => "more than one association for this type",
        DuplicateDefaultAssociation => "more than one default association",
        InvalidAssociation =>
            "cannot have an association for a function, or for a type which is \
             incomplete or has a variable length",
        ExpectedMessage => "expected a message in quotes",
        MixedStringPrefixes =>
            "strings with different prefixes can't be joined together",
        StaticAssertionFailed(message: String) =>
            "static assertion failed: {message}",
        NeedsC23(feature: &'static str) => "{feature} needs -std=c23",
        InitialisingIncompleteType =>
            "cannot initialise a variable of incomplete type",
        MissingName => "expected a name to declare",
        MissingParameterType(name: String) =>
            "the parameter '{name}' hasn't been given a type",
        EmptyEnumeratorList => "an enum must have at least one enumerator",
        EnumeratorTooLarge(name: String) =>
            "there's no type for an enum with the value of '{name}'",
        UndefinedEnum(name: String) => "enum '{name}' hasn't been defined",
        EnumRedefinition(name: String) =>
            "tag '{name}' has already been declared",
        EmptyMemberList => "a struct or union must have at least one member",
        UnsupportedAttribute(name: String) => "unsupported attribute '{name}'",
        UnsupportedAlignment => "unsupported alignment",
        InvalidThreadLocal =>
            "only variables with static storage can be thread-local",
        MisplacedAlignment =>
            "only variables and members can have an alignment",
        AlignmentTooSmall => "alignment is less than the type needs",
        InvalidBitFieldWidth => "invalid width for a bit-field",
        InvalidMemberDeclarator => "expected a struct or union member name",
        InvalidTypeQualifier => "invalid type qualifier",
        LoopInitialDeclarationIsInvalid =>
            "loop initial declaration is invalid",
        LabelAlreadyDefined(label: String) => "'{label}' label already defined",
        UndeclaredIdentifier(ident: String) => "'{ident}' undeclared",
        ADeclaratorListCannotContainFunctionDefinition =>
            "a declarator list cannot contain a function definition",
        AbstractDeclaratorCannotHaveIdentifier =>
            "abstract declarator cannot have an identifier",
        MalformedExpression => "malformed expression",
        InvalidAssemblyName =>
            "only something with linkage can have another name in the assembly",
        DifferentAssemblyName =>
            "this was given another name in the assembly before",
        StatementsOutsideFunction =>
            "statements can only be in an expression inside a function",
    }
}

errors! {
    TypeCheckingError {
        IncompleteStruct => "struct or union type is incomplete here",
        IncompleteMember(name: String) =>
            "member '{name}' has an incomplete or function type",
        DuplicateMember(name: String) => "duplicate member '{name}'",
        NoSuchMember(name: String) =>
            "struct or union has no member named '{name}'",
        ExpectedStructType => "expected a struct or union",
        TagRedefinition => "struct or union is already defined",
        TagKindMismatch => "tag was declared as another kind of type",
        CannotConvertTypeForAssign => "cannot convert type for assignment",
        IncompatibleExprTypes => "expressions have incompatible types",
        TypeMismatch => "mismatching types",
        CannotReturnArray => "a function cannot return an array",
        SurplusVoidParam => "void must be the only parameter",
        MissingParameterTypes => "the parameters need types here",
        VariableLengthReturned =>
            "the type a function returns can't have a variable length in it",
        VariableLengthLinkage =>
            "something static or extern can't have a variable length",
        VariableLengthMember =>
            "a member of a struct or union can't have a variable length",
        VariableLengthTypedef =>
            "a type with a variable length can't be declared twice",
        UnspecifiedLength =>
            "the length can only be * where a function isn't being defined",
        CannotReturnFunction => "a function cannot return a function",
        ExpectedScalarType => "expected a scalar type",
        ExpectedArithmeticType => "expected an arithmetic type",
        ExpectedRealType => "a complex number can't be used here",
        InvalidComplexParts =>
            "both parts of a complex number must have the same floating point type",
        NonIntegerSwitchExprType => "switch expression type must be an integer",
        CannotAssignToNonLvalue => "cannot assign to a non-lvalue",
        CannotModifyConst => "cannot modify a const object",
        DiscardedQualifier =>
            "conversion discards a qualifier of the pointed-to type",
        InvalidSubscriptOperands => "invalid operands to subscript expression",
        InvalidAddOperands => "invalid operands to add expression",
        SubtractingDifferingPointers =>
            "cannot subtract with pointers of differing types",
        InvalidSubtractOperands => "invalid operands to subtract expression",
        ExpectedIntegerType => "expected integer type",
        DereferencingRvalue => "cannot dereference an rvalue",
        ComparePointerNonZeroInteger =>
            "comparing a pointer with a non-zero integer is invalid",
        CannotCastPointerToFp => "cannot cast pointer to floating point",
        CannotCastFpToPointer => "cannot cast floating point to pointer",
        TooManyArguments => "too many arguments",
        BitFieldTooWide => "bit-field is wider than its type",
        InvalidBitFieldType => "bit-field doesn't have an integer type",
        AtomicBitField => "bit-fields can't be atomic",
        AddressOfBitField => "cannot take the address of a bit-field",
        SizeOfBitField => "cannot take the size of a bit-field",
        ExpectedVaList => "expected a va_list",
        InvalidVaArgType => "arguments can't have this type",
        ExpectedCapability => "expected a pointer or a __uintcap_t",
        InvalidAtomic =>
            "expected a pointer to an integer or to another pointer",
        ExpectedAtomicPointer => "expected a pointer to an atomic object",
        AtomicMember =>
            "using a member of an atomic struct or union is undefined, unlike \
             copying all of it",
        NotVariadic => "va_start used in a function which isn't variadic",
        TooFewArguments => "too few arguments",
        FunctionArray => "cannot have an array of functions",
        IncompatibleElementInArrayInitialiser =>
            "incompatible element in array initialiser",
        InvalidArrayInitialiser =>
            "an array must be initialised with an initialiser list, or a string literal if it is an array of characters",
        CompoundInitialiserForScalar =>
            "cannot initialise a scalar with an initialiser list",
        StringInitialiserTooLong => "string literal is too long for array",
        VoidVariable => "a variable or parameter cannot have type void",
        IncompleteType =>
            "cannot take the size of an incomplete or function type",
        FlexibleInside =>
            "this contains an array without a length, so shouldn't be inside \
             anything else",
        ArrayWithoutLength => "this array needs a length or an initialiser",
        StaticWithoutLength =>
            "a static array needs a length or an initialiser in standard C",
        TypeTooLarge => "this type is too large",
        FunctionToVoidPointer =>
            "only a cast can convert between a pointer to a function and a \
             void pointer in standard C",
        IncompleteArrayElement => "cannot have an array of an incomplete type",
        MisalignedArrayElement =>
            "the size of an array's elements has to be a multiple of their alignment",
        PointerToIncompleteType =>
            "cannot use a pointer to an incomplete type here",
        ExpectedPointerType => "expected a pointer type",
        ReturnValueFromVoidFunction => "a void function cannot return a value",
        MissingReturnValue => "a non-void function must return a value",
    }
}

errors! {
    SemanticError {
        NotAConstExpression => "not a const expression",
        NotAnLvalue => "not an lvalue",
        NotAFunction => "not a function",
        ContinueNotInALoop => "continue not in a loop",
        BreakNotInALoopOrSwitch => "break not in a loop or switch",
        LabelNotFound(label: String) => "label {label} not found",
        CaseOutsideOfSwitch => "case outside of a switch statement",
        DefaultOutsideOfSwitch => "default outside of a switch statement",
        DuplicateCaseExpression => "duplicate case expression",
        DuplicateDefaultCase => "duplicate default case",
        NotAnIntegerConstant =>
            "this isn't an integer constant expression in standard C",
        ConstantTooLarge =>
            "this constant is too large for a signed type, so it's unsigned",
        ExtraSemicolon =>
            "there can't be an extra ';' outside of a function in standard C",
        DeclaresNothing => "this doesn't declare anything",
        UnusedSpecifiers =>
            "only a type is declared here, so its other specifiers aren't used",
        LoopDeclaresType =>
            "a for loop can only declare variables in standard C",
        Overflow => "the value of this doesn't fit in its type",
        ShiftOutOfRange => "the type of this isn't wide enough for the shift",
        StaticUsedInInline(name: String) =>
            "'{name}' is static, so can't be used in an inline function which \
             isn't",
        EnumeratorOutOfRange(name: String) =>
            "the value of '{name}' doesn't fit in an int, which it has to in C17",
        StatementsInExpression =>
            "standard C doesn't allow statements in an expression",
        JumpIntoExpression =>
            "this jumps into the statements in an expression",
        JumpPastVariableLength =>
            "this jumps past the declaration of something with a variable \
             length",
        StaticInInline(name: String) =>
            "'{name}' can't be static in an inline function which isn't, \
             unless it's const",
    }
}

errors! {
    SymbolError {
        ThreadLocalMismatch(name: String) =>
            "not every declaration of '{name}' is thread-local",
        InvalidStorageClassForFunction(name: String) =>
            "invalid storage class for function '{name}'",
        MultipleDefinitions(name: String) => "multiple definitions of {name}",
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.class.message())
    }
}

const RED: &str = "\x1b[31m";
const RESET: &str = "\x1b[0m";

// What's shown for an error or a warning.
pub struct Report {
    pub file: String,
    pub message: String,
    pub excerpt: Option<Excerpt>,
    pub notes: Vec<String>,
}

// The part of a file which an error is in.
pub struct Excerpt {
    pub line: usize,
    pub column: usize,
    // How many bytes to underline, which can go past the end of the line.
    pub len: usize,
    // The line itself is last, after any which are shown before it.
    pub lines: Vec<String>,
}

pub fn print(severity: &str, reports: &[Report]) {
    let last_line = reports
        .iter()
        .filter_map(|report| report.excerpt.as_ref())
        .map(|excerpt| excerpt.line)
        .max();
    let width = last_line.map_or(1, |n| n.to_string().len());

    for report in reports {
        eprint!("{}", report.format(severity, width));
    }
}

impl Report {
    pub fn format(&self, severity: &str, width: usize) -> String {
        let Self { file, message, .. } = self;
        let mut text = match &self.excerpt {
            Some(excerpt) => format!(
                "{}:{}:{}: {}: {}\n{}",
                file,
                excerpt.line,
                excerpt.column,
                severity,
                message,
                excerpt.format(width),
            ),
            None => format!("{file}: {severity}: {message}\n"),
        };
        for note in &self.notes {
            text += &format!("{note}\n");
        }
        text
    }
}

impl Excerpt {
    fn format(&self, width: usize) -> String {
        let mut text = String::new();
        for (i, line) in self.lines.iter().rev().enumerate().rev() {
            // A #line can make the numbers start again.
            if let Some(number) = self.line.checked_sub(i).filter(|&n| n > 0) {
                text += &format!(" {number:>width$} │  {line}\n");
            }
        }

        let line = self.lines.last().map_or("", String::as_str);
        let start = line
            .char_indices()
            .nth(self.column - 1)
            .map_or(line.len(), |(offset, _)| offset);
        let end = line.floor_char_boundary(start + self.len);
        // Tabs are kept so that the marker is in the right place.
        let indent = line[..start].replace(|ch| ch != '\t', " ");
        let marker = "~".repeat(line[start..end].chars().count().max(1) - 1);
        text + &format!(" {:>width$} │  {indent}{RED}{marker}^{RESET}\n", "")
    }
}

pub fn error(class: impl Into<ErrorClass>) -> Error {
    let class = class.into();
    Error { loc: None, class }
}

pub fn error_at(loc: SourceLoc, class: impl Into<ErrorClass>) -> Error {
    let loc = Some(loc);
    let class = class.into();
    Error { loc, class }
}
