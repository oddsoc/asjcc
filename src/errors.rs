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
#[allow(unused)]
pub struct Error {
    pub loc: Option<SourceLoc>,
    pub class: ErrorClass,
}

#[derive(Debug, Clone)]
pub enum PreprocessingError {
    ExpectedMacroName(String),
    InvalidMacroName(String),
    ExpectedMacroParameter(String),
    DuplicateMacroParameter(String),
    UnterminatedParameterList,
    StringiseNeedsParameter,
    PasteAtEnd,
    UnterminatedVaOpt,
    InvalidPaste(String, String),
    WrongNumberOfArguments(String, usize, usize),
    UnterminatedArguments(String),
    MacroRedefined(String),
    InvalidPragmaOperator,
    InvalidPack,
    InvalidPackLimit(String),
    PopWithoutPush,
    InvalidDirective(String),
    ExpectedHeader,
    FileNotFound(String),
    UnreadableFile(String, String),
    IncludeTooDeep,
    InvalidLineNumber,
    InvalidFileName,
    ExpectedEmbedParameter,
    UnknownEmbedParameter(String),
    DuplicateEmbedParameter(String),
    NegativeEmbedParameter,
    OnlyInCondition(String),
    UnterminatedOperand,
    ExpectedOperandName,
    WarningDirective(String),
    ErrorDirective(String),
    WithoutIf(String),
    AfterElse(String),
    UnterminatedIf,
    EmptyCondition,
    ExpectedOperand(String),
    InvalidOperand(String),
    ExpectedOperator(String),
    ExpectedInCondition(String),
    DefinedNeedsName,
    FloatInCondition,
    DivisionByZero,
    InvalidUtf8,
}

#[derive(Debug, Clone)]
#[allow(unused)]
pub enum TokenisingError {
    InvalidDoubleLiteral,
    ExpectedOctalDigits,
    ExpectedHexadecimalDigits,
    ExpectedDigits,
    NotValidHexEscapeSequence,
    NotValidUnicodeEscapeSequence,
    NotValidOctalEscapeSequence,
    LeadingZeroInIntegerConstant,
    InvalidIntegerLiteral,
    InvalidIdentifier(String),
    UnterminatedBlockComment,
    UnterminatedString,
    UnterminatedCharLiteral,
    NewlineInStringLiteral,
    NewlineInCharLiteral,
    InvalidCharLiteral,
}

#[derive(Debug, Clone)]
#[allow(unused)]
pub enum ParsingError {
    ExpectedTokButGot(String),
    UnexpectedEof,
    TypeNamesCannotHaveStorageClass,
    ArrayDimensionCannotBeNegative(i64),
    ArrayDimensionMustBeConstantIntegerExpression,
    InvalidTypeSpecifier,
    InvalidStorageClass,
    InvalidInline,
    InvalidNoReturn,
    ExcessElementsInInitialiser,
    EmptyInitialiserList,
    NeedsC23(&'static str),
    StaticAssertionFailed(String),
    NoAssociation,
    DuplicateAssociation,
    DuplicateDefaultAssociation,
    InvalidAssociation,
    ExpectedMessage,
    MixedStringPrefixes,
    InvalidDesignator,
    DesignatorOutOfRange,
    InitialisingIncompleteType,
    EmptyMemberList,
    EmptyEnumeratorList,
    EnumeratorOutOfRange(String),
    UndefinedEnum(String),
    EnumRedefinition(String),
    InvalidMemberDeclarator,
    InvalidBitFieldWidth,
    UnsupportedAttribute(String),
    UnsupportedAlignment,
    MisplacedAlignment,
    InvalidThreadLocal,
    AlignmentTooSmall,
    UnsupportedMemoryOrder,
    InvalidTypeQualifier,
    UnknownStorageClassSpecifier,
    LoopInitialDeclarationIsInvalid,
    LabelAlreadyDefined(String),
    InvalidPostfixExpression,
    UndeclaredIdentifier(String),
    ADeclaratorListCannotContainFunctionDefinition,
    AbstractDeclaratorCannotHaveIdentifier,
    MalformedBinaryExpression,
    MalformedExpression,
    MissingName,
    MissingParameterType(String),
}

#[derive(Debug, Clone)]
#[allow(unused)]
pub enum TypeCheckingError {
    CannotConvertTypeForAssign,
    IncompatibleExprTypes,
    TypeMismatch,
    CannotReturnArray,
    SurplusVoidParam,
    MissingParameterTypes,
    CannotReturnFunction,
    ExpectedScalarType,
    ExpectedArithmeticType,
    NonIntegerSwitchExprType,
    CannotAssignToArrayType,
    CannotAssignToNonLvalue,
    CannotModifyConst,
    DiscardedQualifier,
    InvalidSubscriptOperands,
    InvalidAddOperands,
    SubtractingDifferingPointers,
    InvalidSubtractOperands,
    ExpectedIntegerType,
    DereferencingRvalue,
    ComparePointerNonZeroInteger,
    IncompatibleTypes,
    CannotCastPointerToFp,
    CannotCastFpToPointer,
    TooManyArguments,
    TooFewArguments,
    ExpectedVaList,
    BitFieldTooWide,
    InvalidBitFieldType,
    AddressOfBitField,
    SizeOfBitField,
    InvalidVaArgType,
    InvalidAtomic,
    ExpectedCapability,
    NotVariadic,
    FunctionArray,
    IncompatibleElementInArrayInitialiser,
    InvalidArrayInitialiser,
    CompoundInitialiserForScalar,
    StringInitialiserTooLong,
    VoidVariable,
    IncompleteType,
    IncompleteArrayElement,
    PointerToIncompleteType,
    ExpectedPointerType,
    ReturnValueFromVoidFunction,
    MissingReturnValue,
    IncompleteStruct,
    IncompleteMember(String),
    DuplicateMember(String),
    NoSuchMember(String),
    ExpectedStructType,
    TagRedefinition,
    TagKindMismatch,
}

#[derive(Debug, Clone)]
#[allow(unused)]
pub enum SemanticError {
    NotAConstExpression,
    NotAFunction,
    NotAnLvalue,
    ContinueNotInALoop,
    BreakNotInALoopOrSwitch,
    LabelNotFound(String),
    CaseOutsideOfSwitch,
    DefaultOutsideOfSwitch,
    DuplicateCaseExpression,
    DuplicateDefaultCase,
}

#[derive(Debug, Clone)]
#[allow(unused)]
pub enum SymbolError {
    InvalidStorageClassForFunction(String),
    MultipleDefinitions(String),
    RedeclarationWithNoLinkage(String),
    ThreadLocalMismatch(String),
}

#[derive(Debug, Clone)]
#[allow(unused)]
pub enum ErrorClass {
    Preprocessing(PreprocessingError),
    Tokenising(TokenisingError),
    Parsing(ParsingError),
    TypeChecking(TypeCheckingError),
    Semantic(SemanticError),
    Symbolic(SymbolError),
}

impl From<PreprocessingError> for ErrorClass {
    fn from(error: PreprocessingError) -> Self {
        ErrorClass::Preprocessing(error)
    }
}

impl PreprocessingError {
    pub fn message(&self) -> String {
        match self {
            PreprocessingError::ExpectedMacroName(directive) => {
                format!("#{} needs the name of a macro", directive)
            }
            PreprocessingError::InvalidMacroName(name) => {
                format!("'{}' can't be the name of a macro", name)
            }
            PreprocessingError::ExpectedMacroParameter(got) => {
                format!("expected a macro parameter but got '{}'", got)
            }
            PreprocessingError::DuplicateMacroParameter(name) => {
                format!("duplicate macro parameter '{}'", name)
            }
            PreprocessingError::UnterminatedParameterList => {
                "expected ')' after the macro's parameters".to_string()
            }
            PreprocessingError::StringiseNeedsParameter => {
                "'#' must be followed by a macro parameter".to_string()
            }
            PreprocessingError::PasteAtEnd => {
                "'##' can't be at either end of a macro".to_string()
            }
            PreprocessingError::UnterminatedVaOpt => {
                "expected '(' and ')' after __VA_OPT__".to_string()
            }
            PreprocessingError::InvalidPaste(left, right) => {
                format!("'{}' and '{}' can't be joined by '##'", left, right)
            }
            PreprocessingError::WrongNumberOfArguments(name, needs, got) => {
                format!(
                    "macro '{}' needs {} arguments but got {}",
                    name, needs, got
                )
            }
            PreprocessingError::UnterminatedArguments(name) => {
                format!("expected ')' after the arguments of macro '{}'", name)
            }
            PreprocessingError::MacroRedefined(name) => {
                format!("macro '{}' has been redefined", name)
            }
            PreprocessingError::InvalidPragmaOperator => {
                "_Pragma needs a string in parentheses".to_string()
            }
            PreprocessingError::InvalidPack => {
                "expected 'pack(<alignment>)', 'pack(push)' or 'pack(pop)'"
                    .to_string()
            }
            PreprocessingError::InvalidPackLimit(limit) => {
                format!("alignment must be 1, 2, 4, 8 or 16, not '{}'", limit)
            }
            PreprocessingError::PopWithoutPush => {
                "nothing has been pushed for this 'pop'".to_string()
            }
            PreprocessingError::InvalidDirective(name) => {
                format!("invalid directive '#{}'", name)
            }
            PreprocessingError::ExpectedHeader => {
                "expected \"file\" or <file>".to_string()
            }
            PreprocessingError::FileNotFound(name) => {
                format!("can't find '{}'", name)
            }
            PreprocessingError::UnreadableFile(path, reason) => {
                format!("can't read '{}': {}", path, reason)
            }
            PreprocessingError::IncludeTooDeep => {
                "too many files are inside each other".to_string()
            }
            PreprocessingError::InvalidLineNumber => {
                "expected a line number".to_string()
            }
            PreprocessingError::InvalidFileName => {
                "expected the name of a file in quotes".to_string()
            }
            PreprocessingError::ExpectedEmbedParameter => {
                "expected the name of an #embed parameter".to_string()
            }
            PreprocessingError::UnknownEmbedParameter(name) => {
                format!("unknown #embed parameter '{}'", name)
            }
            PreprocessingError::DuplicateEmbedParameter(name) => {
                format!("duplicate #embed parameter '{}'", name)
            }
            PreprocessingError::NegativeEmbedParameter => {
                "this #embed parameter can't be negative".to_string()
            }
            PreprocessingError::OnlyInCondition(name) => {
                format!("'{}' can only be used in #if and #elif", name)
            }
            PreprocessingError::UnterminatedOperand => {
                "expected '(' and ')' after this".to_string()
            }
            PreprocessingError::ExpectedOperandName => {
                "this needs a name in the parentheses".to_string()
            }
            PreprocessingError::WarningDirective(text) => {
                format!("#warning {}", text)
            }
            PreprocessingError::ErrorDirective(text) => {
                format!("#error {}", text)
            }
            PreprocessingError::WithoutIf(directive) => {
                format!("#{} without #if", directive)
            }
            PreprocessingError::AfterElse(directive) => {
                format!("#{} after #else", directive)
            }
            PreprocessingError::UnterminatedIf => {
                "expected #endif for this".to_string()
            }
            PreprocessingError::EmptyCondition => {
                "expected an expression".to_string()
            }
            PreprocessingError::ExpectedOperand(operator) => {
                format!("expected an operand after '{}'", operator)
            }
            PreprocessingError::InvalidOperand(token) => {
                format!(
                    "'{}' can't be used in a preprocessor expression",
                    token
                )
            }
            PreprocessingError::ExpectedOperator(token) => {
                format!("expected an operator before '{}'", token)
            }
            PreprocessingError::ExpectedInCondition(token) => {
                format!("expected '{}' in the expression", token)
            }
            PreprocessingError::DefinedNeedsName => {
                "'defined' needs a name".to_string()
            }
            PreprocessingError::FloatInCondition => {
                "a preprocessor expression can't have floating point constants"
                    .to_string()
            }
            PreprocessingError::DivisionByZero => {
                "division by zero in a preprocessor expression".to_string()
            }
            PreprocessingError::InvalidUtf8 => {
                "this isn't valid UTF-8".to_string()
            }
        }
    }
}

impl TokenisingError {
    pub fn message(&self) -> String {
        match self {
            TokenisingError::InvalidDoubleLiteral => {
                "invalid double literal".to_string()
            }
            TokenisingError::ExpectedOctalDigits => {
                "expected octal digits".to_string()
            }
            TokenisingError::ExpectedHexadecimalDigits => {
                "expected hexadecimal digits".to_string()
            }
            TokenisingError::ExpectedDigits => "expected digits".to_string(),
            TokenisingError::NotValidHexEscapeSequence => {
                "not a valid hex escape sequence".to_string()
            }
            TokenisingError::NotValidUnicodeEscapeSequence => {
                "not a valid unicode escape sequence".to_string()
            }
            TokenisingError::NotValidOctalEscapeSequence => {
                "not a valid octal escape sequence".to_string()
            }
            TokenisingError::LeadingZeroInIntegerConstant => {
                "leading zero in integer constant".to_string()
            }
            TokenisingError::InvalidIntegerLiteral => {
                "invalid integer literal".to_string()
            }
            TokenisingError::InvalidIdentifier(ident) => {
                format!("invalid identifier: {}", ident)
            }
            TokenisingError::UnterminatedBlockComment => {
                "unterminated block comment".to_string()
            }
            TokenisingError::UnterminatedString => {
                "unterminated string literal".to_string()
            }
            TokenisingError::UnterminatedCharLiteral => {
                "unterminated character literal".to_string()
            }
            TokenisingError::NewlineInStringLiteral => {
                "newline in string literal".to_string()
            }
            TokenisingError::NewlineInCharLiteral => {
                "newline in character literal".to_string()
            }
            TokenisingError::InvalidCharLiteral => {
                "invalid character literal".to_string()
            }
        }
    }
}

impl ParsingError {
    pub fn message(&self) -> String {
        match self {
            ParsingError::ExpectedTokButGot(got) => {
                format!("unexpected token '{}'", got)
            }
            ParsingError::UnexpectedEof => "unexpected end of file".to_string(),
            ParsingError::TypeNamesCannotHaveStorageClass => {
                "type names cannot have a storage class".to_string()
            }
            ParsingError::ArrayDimensionCannotBeNegative(val) => {
                format!("array dimension cannot be negative: {}", val)
            }
            ParsingError::ArrayDimensionMustBeConstantIntegerExpression => {
                "array dimension must be a constant integer expression"
                    .to_string()
            }
            ParsingError::InvalidTypeSpecifier => {
                "invalid type specifier".to_string()
            }
            ParsingError::InvalidStorageClass => {
                "invalid storage class".to_string()
            }
            ParsingError::InvalidNoReturn => {
                "only functions can be _Noreturn".to_string()
            }
            ParsingError::InvalidInline => {
                "only functions other than main can be inline".to_string()
            }
            ParsingError::ExcessElementsInInitialiser => {
                "excess elements in initialiser".to_string()
            }
            ParsingError::InvalidDesignator => {
                "this kind of designator doesn't suit the type".to_string()
            }
            ParsingError::DesignatorOutOfRange => {
                "designator is outside of the array".to_string()
            }
            ParsingError::EmptyInitialiserList => {
                "cannot have an empty initialiser list".to_string()
            }
            ParsingError::NoAssociation => {
                "no association for this type".to_string()
            }
            ParsingError::DuplicateAssociation => {
                "more than one association for this type".to_string()
            }
            ParsingError::DuplicateDefaultAssociation => {
                "more than one default association".to_string()
            }
            ParsingError::InvalidAssociation => {
                "cannot have an association for a function or an incomplete type"
                    .to_string()
            }
            ParsingError::ExpectedMessage => {
                "expected a message in quotes".to_string()
            }
            ParsingError::MixedStringPrefixes => {
                "strings with different prefixes can't be joined together"
                    .to_string()
            }
            ParsingError::StaticAssertionFailed(message) => {
                format!("static assertion failed: {message}")
            }
            ParsingError::NeedsC23(feature) => {
                format!("{feature} needs -std=c23")
            }
            ParsingError::InitialisingIncompleteType => {
                "cannot initialise a variable of incomplete type".to_string()
            }
            ParsingError::MissingName => {
                "expected a name to declare".to_string()
            }
            ParsingError::MissingParameterType(name) => {
                format!("the parameter '{}' hasn't been given a type", name)
            }
            ParsingError::EmptyEnumeratorList => {
                "an enum must have at least one enumerator".to_string()
            }
            ParsingError::EnumeratorOutOfRange(name) => {
                format!("the value of '{}' doesn't fit in an int", name)
            }
            ParsingError::UndefinedEnum(name) => {
                format!("enum '{}' hasn't been defined", name)
            }
            ParsingError::EnumRedefinition(name) => {
                format!("tag '{}' has already been declared", name)
            }
            ParsingError::EmptyMemberList => {
                "a struct or union must have at least one member".to_string()
            }
            ParsingError::UnsupportedAttribute(name) => {
                format!("unsupported attribute '{}'", name)
            }
            ParsingError::UnsupportedMemoryOrder => {
                "unsupported memory order".to_string()
            }
            ParsingError::UnsupportedAlignment => {
                "unsupported alignment".to_string()
            }
            ParsingError::InvalidThreadLocal => {
                "only variables with static storage can be thread-local"
                    .to_string()
            }
            ParsingError::MisplacedAlignment => {
                "only variables and members can have an alignment".to_string()
            }
            ParsingError::AlignmentTooSmall => {
                "alignment is less than the type needs".to_string()
            }
            ParsingError::InvalidBitFieldWidth => {
                "invalid width for a bit-field".to_string()
            }
            ParsingError::InvalidMemberDeclarator => {
                "expected a struct or union member name".to_string()
            }
            ParsingError::InvalidTypeQualifier => {
                "invalid type qualifier".to_string()
            }
            ParsingError::UnknownStorageClassSpecifier => {
                "unknown storage class specifier".to_string()
            }
            ParsingError::LoopInitialDeclarationIsInvalid => {
                "loop initial declaration is invalid".to_string()
            }
            ParsingError::LabelAlreadyDefined(label) => {
                format!("'{}' label already defined", label)
            }
            ParsingError::InvalidPostfixExpression => {
                "invalid postfix expression".to_string()
            }
            ParsingError::UndeclaredIdentifier(ident) => {
                format!("'{}' undeclared", ident)
            }
            ParsingError::ADeclaratorListCannotContainFunctionDefinition => {
                "a declarator list cannot contain a function definition"
                    .to_string()
            }
            ParsingError::AbstractDeclaratorCannotHaveIdentifier => {
                "abstract declarator cannot have an identifier".to_string()
            }
            ParsingError::MalformedBinaryExpression => {
                "malformed binary expression".to_string()
            }
            ParsingError::MalformedExpression => {
                "malformed expression".to_string()
            }
        }
    }
}

impl TypeCheckingError {
    pub fn message(&self) -> String {
        match self {
            TypeCheckingError::IncompleteStruct => {
                "struct or union type is incomplete here".to_string()
            }
            TypeCheckingError::IncompleteMember(name) => {
                format!("member '{}' has an incomplete or function type", name)
            }
            TypeCheckingError::DuplicateMember(name) => {
                format!("duplicate member '{}'", name)
            }
            TypeCheckingError::NoSuchMember(name) => {
                format!("struct or union has no member named '{}'", name)
            }
            TypeCheckingError::ExpectedStructType => {
                "expected a struct or union".to_string()
            }
            TypeCheckingError::TagRedefinition => {
                "struct or union is already defined".to_string()
            }
            TypeCheckingError::TagKindMismatch => {
                "tag was declared as another kind of type".to_string()
            }
            TypeCheckingError::CannotConvertTypeForAssign => {
                "cannot convert type for assignment".to_string()
            }
            TypeCheckingError::IncompatibleExprTypes => {
                "expressions have incompatible types".to_string()
            }
            TypeCheckingError::TypeMismatch => "mismatching types".to_string(),
            TypeCheckingError::CannotReturnArray => {
                "a function cannot return an array".to_string()
            }
            TypeCheckingError::SurplusVoidParam => {
                "void must be the only parameter".to_string()
            }
            TypeCheckingError::MissingParameterTypes => {
                "the parameters need types here".to_string()
            }
            TypeCheckingError::CannotReturnFunction => {
                "a function cannot return a function".to_string()
            }
            TypeCheckingError::ExpectedScalarType => {
                "expected a scalar type".to_string()
            }
            TypeCheckingError::ExpectedArithmeticType => {
                "expected an arithmetic type".to_string()
            }
            TypeCheckingError::NonIntegerSwitchExprType => {
                "switch expression type must be an integer".to_string()
            }
            TypeCheckingError::CannotAssignToArrayType => {
                "cannot assign to an array".to_string()
            }
            TypeCheckingError::CannotAssignToNonLvalue => {
                "cannot assign to a non-lvalue".to_string()
            }
            TypeCheckingError::CannotModifyConst => {
                "cannot modify a const object".to_string()
            }
            TypeCheckingError::DiscardedQualifier => {
                "conversion discards a qualifier of the pointed-to type"
                    .to_string()
            }
            TypeCheckingError::InvalidSubscriptOperands => {
                "invalid operands to subscript expression".to_string()
            }
            TypeCheckingError::InvalidAddOperands => {
                "invalid operands to add expression".to_string()
            }
            TypeCheckingError::SubtractingDifferingPointers => {
                "cannot subtract with pointers of differing types".to_string()
            }
            TypeCheckingError::InvalidSubtractOperands => {
                "invalid operands to subtract expression".to_string()
            }
            TypeCheckingError::ExpectedIntegerType => {
                "expected integer type".to_string()
            }
            TypeCheckingError::DereferencingRvalue => {
                "cannot dereference an rvalue".to_string()
            }
            TypeCheckingError::ComparePointerNonZeroInteger => {
                "comparing a pointer with a non-zero integer is invalid"
                    .to_string()
            }
            TypeCheckingError::IncompatibleTypes => {
                "incompatible types".to_string()
            }
            TypeCheckingError::CannotCastPointerToFp => {
                "cannot cast pointer to floating point".to_string()
            }
            TypeCheckingError::CannotCastFpToPointer => {
                "cannot cast floating point to pointer".to_string()
            }
            TypeCheckingError::TooManyArguments => {
                "too many arguments".to_string()
            }
            TypeCheckingError::BitFieldTooWide => {
                "bit-field is wider than its type".to_string()
            }
            TypeCheckingError::InvalidBitFieldType => {
                "bit-field doesn't have an integer type".to_string()
            }
            TypeCheckingError::AddressOfBitField => {
                "cannot take the address of a bit-field".to_string()
            }
            TypeCheckingError::SizeOfBitField => {
                "cannot take the size of a bit-field".to_string()
            }
            TypeCheckingError::ExpectedVaList => {
                "expected a va_list".to_string()
            }
            TypeCheckingError::InvalidVaArgType => {
                "arguments can't have this type".to_string()
            }
            TypeCheckingError::ExpectedCapability => {
                "expected a pointer or a __uintcap_t".to_string()
            }
            TypeCheckingError::InvalidAtomic => {
                "expected a pointer to an integer or to another pointer"
                    .to_string()
            }
            TypeCheckingError::NotVariadic => {
                "va_start used in a function which isn't variadic".to_string()
            }
            TypeCheckingError::TooFewArguments => {
                "too few arguments".to_string()
            }
            TypeCheckingError::FunctionArray => {
                "cannot have an array of functions".to_string()
            }
            TypeCheckingError::IncompatibleElementInArrayInitialiser => {
                "incompatible element in array initialiser".to_string()
            }
            TypeCheckingError::InvalidArrayInitialiser => {
                "an array must be initialised with an initialiser list, or a \
                 string literal if it is an array of characters"
                    .to_string()
            }
            TypeCheckingError::CompoundInitialiserForScalar => {
                "cannot initialise a scalar with an initialiser list"
                    .to_string()
            }
            TypeCheckingError::StringInitialiserTooLong => {
                "string literal is too long for array".to_string()
            }
            TypeCheckingError::VoidVariable => {
                "a variable or parameter cannot have type void".to_string()
            }
            TypeCheckingError::IncompleteType => {
                "cannot take the size of an incomplete or function type"
                    .to_string()
            }
            TypeCheckingError::IncompleteArrayElement => {
                "cannot have an array of an incomplete type".to_string()
            }
            TypeCheckingError::PointerToIncompleteType => {
                "cannot use a pointer to an incomplete type here".to_string()
            }
            TypeCheckingError::ExpectedPointerType => {
                "expected a pointer type".to_string()
            }
            TypeCheckingError::ReturnValueFromVoidFunction => {
                "a void function cannot return a value".to_string()
            }
            TypeCheckingError::MissingReturnValue => {
                "a non-void function must return a value".to_string()
            }
        }
    }
}

impl SemanticError {
    pub fn message(&self) -> String {
        match self {
            SemanticError::NotAConstExpression => {
                "not a const expression".to_string()
            }
            SemanticError::NotAnLvalue => "not an lvalue".to_string(),
            SemanticError::NotAFunction => "not a function".to_string(),
            SemanticError::ContinueNotInALoop => {
                "continue not in a loop".to_string()
            }
            SemanticError::BreakNotInALoopOrSwitch => {
                "break not in a loop or switch".to_string()
            }
            SemanticError::LabelNotFound(label) => {
                format!("label {} not found", label)
            }
            SemanticError::CaseOutsideOfSwitch => {
                "case outside of a switch statement".to_string()
            }
            SemanticError::DefaultOutsideOfSwitch => {
                "default outside of a switch statement".to_string()
            }
            SemanticError::DuplicateCaseExpression => {
                "duplicate case expression".to_string()
            }
            SemanticError::DuplicateDefaultCase => {
                "duplicate default case".to_string()
            }
        }
    }
}

impl SymbolError {
    pub fn message(&self) -> String {
        match self {
            SymbolError::ThreadLocalMismatch(name) => {
                format!("not every declaration of '{name}' is thread-local")
            }
            SymbolError::InvalidStorageClassForFunction(name) => {
                format!("invalid storage class for function '{}'", name)
            }
            SymbolError::MultipleDefinitions(name) => {
                format!("multiple definitions of {}", name)
            }
            SymbolError::RedeclarationWithNoLinkage(name) => {
                format!("redeclaration of {} with no linkage", name)
            }
        }
    }
}

impl ErrorClass {
    pub fn message(&self) -> String {
        match self {
            ErrorClass::Preprocessing(code) => code.message(),
            ErrorClass::Tokenising(code) => code.message(),
            ErrorClass::Parsing(code) => code.message(),
            ErrorClass::TypeChecking(code) => code.message(),
            ErrorClass::Semantic(code) => code.message(),
            ErrorClass::Symbolic(code) => code.message(),
        }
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

pub fn error(class: ErrorClass) -> Error {
    Error { loc: None, class }
}

pub fn error_at(loc: SourceLoc, class: ErrorClass) -> Error {
    Error {
        loc: Some(loc),
        class,
    }
}
