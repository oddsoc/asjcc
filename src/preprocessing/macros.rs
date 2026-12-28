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

use std::cell::Cell;
use std::iter::Peekable;
use std::rc::Rc;
use std::slice::Iter;

use super::scanner::{Kind, Token, kind_of, plain_name};
use super::source::{Context, ContextId, SCRATCH};
use super::{Failure, Layer, LayerKind, PADDING, Preprocessor, Result, pad};
use crate::errors::PreprocessingError::*;
use crate::standard::Standard;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Builtin {
    Line,
    File,
    BaseFile,
    IncludeLevel,
    Counter,
    Date,
    Time,
    Pragma,
    HasInclude,
    HasIncludeNext,
    HasEmbed,
    HasAttribute,
    HasBuiltinFunction,
    HasCAttribute,
    HasExtension,
}

pub const BUILTINS: [(&str, Builtin); 15] = [
    ("__LINE__", Builtin::Line),
    ("__FILE__", Builtin::File),
    ("__BASE_FILE__", Builtin::BaseFile),
    ("__INCLUDE_LEVEL__", Builtin::IncludeLevel),
    ("__COUNTER__", Builtin::Counter),
    ("__DATE__", Builtin::Date),
    ("__TIME__", Builtin::Time),
    ("_Pragma", Builtin::Pragma),
    ("__has_include", Builtin::HasInclude),
    ("__has_include_next", Builtin::HasIncludeNext),
    ("__has_embed", Builtin::HasEmbed),
    ("__has_attribute", Builtin::HasAttribute),
    ("__has_builtin", Builtin::HasBuiltinFunction),
    ("__has_c_attribute", Builtin::HasCAttribute),
    ("__has_extension", Builtin::HasExtension),
];

#[derive(Debug)]
pub struct Macro {
    pub name: String,
    pub kind: MacroKind,
    // Whether it's being expanded, so it can't be expanded again.
    pub disabled: Cell<bool>,
}

#[derive(Debug)]
pub enum MacroKind {
    Builtin(Builtin),
    Object(Definition),
    Function(Parameters, Definition),
}

#[derive(Debug, Default, PartialEq)]
pub struct Parameters {
    // These are as they were written, which matters for comparing definitions.
    names: Vec<String>,
    // Whether the last one takes any number of arguments.
    variadic: bool,
}

impl Parameters {
    // Whether there's a ... which wasn't given a name.
    fn has_va_args(&self) -> bool {
        self.variadic
            && self.names.last().is_some_and(|name| name == "__VA_ARGS__")
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|n| plain_name(n) == name)
    }
}

#[derive(Debug)]
pub struct Definition {
    // What was written, which is needed to compare definitions.
    tokens: Vec<Token>,
    parts: Vec<Part>,
}

#[derive(Debug)]
struct Part {
    token: Token,
    kind: PartKind,
    // Whether it's joined to the next part by ##.
    pasted: bool,
}

#[derive(Debug)]
enum PartKind {
    Token,
    Parameter(usize),
    StringisedParameter(usize),
    VaOpt(Vec<Part>),
    StringisedVaOpt(Vec<Part>),
}

#[derive(Debug, Default)]
struct Argument {
    tokens: Vec<Token>,
    // This is only found if it's needed.
    expanded: Option<Vec<Token>>,
}

#[derive(Debug, Default)]
struct Arguments {
    list: Vec<Argument>,
    // Whether the last one is for a variadic parameter.
    variadic: bool,
    // Whether there weren't any for the variadic parameter, not even an empty one.
    variadic_omitted: bool,
}

impl Arguments {
    fn is_variadic(&self, n: usize) -> bool {
        self.variadic && n == self.list.len() - 1
    }
}

// Works out which tokens have a space before them, once those which came from macros
// are put together.
#[derive(Debug, Default)]
pub struct Spacing(Option<bool>);

impl Spacing {
    pub fn add(&mut self, padding: &Token) {
        match (padding.kind, self.0) {
            (Kind::Padding, None) => self.0 = Some(padding.spaced),
            (Kind::Separator, Some(false)) => self.0 = None,
            _ => {}
        }
    }

    pub fn is_spaced(&mut self, token: &Token) -> bool {
        self.0.take().unwrap_or(token.spaced)
    }
}

type Tokens<'a> = Peekable<Iter<'a, Token>>;

impl Preprocessor {
    // Defines a macro from the tokens which come after #define.
    pub(super) fn define(
        &mut self,
        directive: &Token,
        line: &[Token],
    ) -> Result<()> {
        let name_token = self.macro_name(directive, line)?;
        let name = self.name(&name_token).to_string();

        let mut tokens = line[1..].iter().peekable();
        let opening =
            tokens.next_if(|token| !token.spaced && self.is(token, "("));
        let mut has_va_args = false;
        let kind = if let Some(opening) = opening {
            let parameters = self.parameters(opening, &mut tokens)?;
            let definition = self.definition(tokens, Some(&parameters))?;
            has_va_args = parameters.has_va_args();
            MacroKind::Function(parameters, definition)
        } else {
            if let Some(first) = tokens.peek()
                && !first.spaced
            {
                return Err(self.error(first, MissingSpaceInMacro(name)));
            }
            MacroKind::Object(self.definition(tokens, None)?)
        };

        if !has_va_args {
            line[1..].iter().for_each(|token| self.check_va_args(token));
        }

        if let Some(old) = self.macros.get(name.as_str())
            && !self.is_same_macro(&old.kind, &kind)
            && !self.current_file().scanner.file.is_system.get()
        {
            self.warn(&name_token, MacroRedefined(name.clone()));
        }
        self.add_macro(&name, kind);
        Ok(())
    }

    pub(super) fn add_macro(&mut self, name: &str, kind: MacroKind) {
        let definition = Macro {
            name: name.to_string(),
            kind,
            disabled: Cell::new(false),
        };
        self.macros.insert(name.into(), Rc::new(definition));
    }

    // Takes the name which has to come after a directive such as #ifdef.
    pub(super) fn macro_name(
        &self,
        directive: &Token,
        line: &[Token],
    ) -> Result<Token> {
        let Some(token) = line.first() else {
            let directive_name = self.text(directive).to_string();
            return Err(
                self.error(directive, ExpectedMacroName(directive_name))
            );
        };
        let name = self.text(token);
        // It's fine to ask about this one, but it can't be changed.
        let is_reserved = name == "defined"
            && matches!(self.text(directive), "define" | "undef");
        if token.kind != Kind::Name || is_reserved {
            return Err(self.error(token, InvalidMacroName(name.to_string())));
        }
        self.check_va_args(token);
        Ok(*token)
    }

    fn parameters(
        &self,
        opening: &Token,
        tokens: &mut Tokens,
    ) -> Result<Parameters> {
        let mut parameters = Parameters::default();
        let unterminated = || self.error(opening, UnterminatedParameterList);

        if tokens.next_if(|token| self.is(token, ")")).is_some() {
            return Ok(parameters);
        }

        loop {
            let token = tokens.next().ok_or_else(unterminated)?;
            let text = self.text(token);

            if text == "..." {
                parameters.names.push("__VA_ARGS__".to_string());
                parameters.variadic = true;
            } else if token.kind != Kind::Name {
                let got = text.to_string();
                return Err(self.error(token, ExpectedMacroParameter(got)));
            } else if parameters.find(&plain_name(text)).is_some() {
                let name = text.to_string();
                return Err(self.error(token, DuplicateMacroParameter(name)));
            } else {
                parameters.names.push(text.to_string());
                parameters.variadic =
                    tokens.next_if(|token| self.is(token, "...")).is_some();
            }

            let token = tokens.next().ok_or_else(unterminated)?;
            match self.text(token) {
                ")" => return Ok(parameters),
                "," if !parameters.variadic => {}
                _ => return Err(self.error(token, UnterminatedParameterList)),
            }
        }
    }

    fn definition(
        &self,
        tokens: Tokens,
        parameters: Option<&Parameters>,
    ) -> Result<Definition> {
        let mut tokens: Vec<Token> = tokens.copied().collect();
        // Any space before the first one isn't part of the macro.
        if let Some(first) = tokens.first_mut() {
            first.spaced = false;
        }

        let parts = self.parts(&mut tokens.iter().peekable(), parameters)?;
        Ok(Definition { tokens, parts })
    }

    fn parts(
        &self,
        tokens: &mut Tokens,
        parameters: Option<&Parameters>,
    ) -> Result<Vec<Part>> {
        let mut parts: Vec<Part> = Vec::new();

        while let Some(token) = tokens.next() {
            if self.is_paste(token) {
                match parts.last_mut() {
                    Some(last) if tokens.peek().is_some() => last.pasted = true,
                    _ => return Err(self.error(token, PasteAtEnd)),
                }
                continue;
            }

            let kind = match parameters {
                Some(parameters) => self.part(token, tokens, parameters)?,
                None => PartKind::Token,
            };
            parts.push(Part {
                token: *token,
                kind,
                pasted: false,
            });
        }

        Ok(parts)
    }

    fn part(
        &self,
        token: &Token,
        tokens: &mut Tokens,
        parameters: &Parameters,
    ) -> Result<PartKind> {
        let kind = self.parameter_part(token, tokens, parameters)?;
        if !self.is_hash(token) {
            return Ok(kind.unwrap_or(PartKind::Token));
        }

        let error = || self.error(token, StringiseNeedsParameter);
        let operand = tokens.next().ok_or_else(error)?;
        match self.parameter_part(operand, tokens, parameters)? {
            Some(PartKind::Parameter(n)) => {
                Ok(PartKind::StringisedParameter(n))
            }
            Some(PartKind::VaOpt(parts)) => {
                Ok(PartKind::StringisedVaOpt(parts))
            }
            _ => Err(error()),
        }
    }

    fn parameter_part(
        &self,
        token: &Token,
        tokens: &mut Tokens,
        parameters: &Parameters,
    ) -> Result<Option<PartKind>> {
        if token.kind != Kind::Name {
            return Ok(None);
        }

        let name = &*self.name(token);
        if name != "__VA_OPT__" || !parameters.variadic {
            return Ok(parameters.find(name).map(PartKind::Parameter));
        }

        let content = self
            .parenthesised(tokens)
            .ok_or_else(|| self.error(token, UnterminatedVaOpt))?;
        let mut content = content.iter().peekable();
        let parts = self.parts(&mut content, Some(parameters))?;
        Ok(Some(PartKind::VaOpt(parts)))
    }

    pub(super) fn parenthesised(
        &self,
        tokens: &mut Tokens,
    ) -> Option<Vec<Token>> {
        tokens.next_if(|token| self.is(token, "("))?;
        let mut content = Vec::new();
        let mut depth = 0;

        loop {
            let token = tokens.next()?;
            match self.text(token) {
                "(" => depth += 1,
                ")" if depth == 0 => return Some(content),
                ")" => depth -= 1,
                _ => {}
            }
            content.push(*token);
        }
    }

    fn is_same_macro(&self, a: &MacroKind, b: &MacroKind) -> bool {
        let (a, b) = match (a, b) {
            (MacroKind::Object(a), MacroKind::Object(b)) => (a, b),
            (MacroKind::Function(p, a), MacroKind::Function(q, b))
                if p == q =>
            {
                (a, b)
            }
            _ => return false,
        };

        a.tokens.len() == b.tokens.len()
            && a.tokens.iter().zip(&b.tokens).all(|(a, b)| {
                a.spaced == b.spaced && self.text(a) == self.text(b)
            })
    }

    // Starts to expand a macro, or returns false if it's a function without any
    // arguments after it.
    pub(super) fn expand(
        &mut self,
        definition: &Rc<Macro>,
        name: &Token,
    ) -> Result<bool> {
        // A pragma has to wait until what's before it has been written.
        if let MacroKind::Builtin(Builtin::Pragma) = definition.kind
            && self.is_expanding_alone()
        {
            return Ok(false);
        }

        let mut arguments = Arguments::default();
        if let MacroKind::Function(parameters, _) = &definition.kind {
            if !self.take_opening()? {
                return Ok(false);
            }
            arguments = self.arguments(definition, parameters, name)?;
        }

        let mut tokens = vec![Token {
            kind: Kind::Padding,
            ..*name
        }];
        let context = self
            .output
            .map
            .add_context(Context::ExpandedFrom(name.origin()));

        match &definition.kind {
            MacroKind::Builtin(builtin) => {
                tokens.extend(self.expand_builtin(*builtin, name, context)?);
            }
            MacroKind::Object(body) | MacroKind::Function(_, body) => {
                self.substitute(
                    &body.parts,
                    &mut arguments,
                    context,
                    &mut tokens,
                )?;
            }
        }

        definition.disabled.set(true);
        self.layers
            .push(Layer::new(tokens, LayerKind::Macro(definition.clone())));
        Ok(true)
    }

    fn expand_builtin(
        &mut self,
        builtin: Builtin,
        name: &Token,
        context: ContextId,
    ) -> Result<Option<Token>> {
        let place = self.place(name);
        let number = |n: usize| (Kind::Number, n.to_string());

        let (kind, text) = match builtin {
            Builtin::Line => {
                number(self.output.map.line(&place, &self.sources).0)
            }
            Builtin::File => {
                let name = self.output.map.file_name(&place, &self.sources);
                (Kind::String, name.to_string())
            }
            Builtin::BaseFile => {
                let path = &self.files[0].scanner.file.path;
                (Kind::String, quote(&path.to_string_lossy()))
            }
            Builtin::IncludeLevel => number(self.files.len() - 1),
            Builtin::Counter => {
                self.counter += 1;
                number(self.counter - 1)
            }
            Builtin::Date => (Kind::String, quote(&self.date_and_time().0)),
            Builtin::Time => (Kind::String, quote(&self.date_and_time().1)),
            Builtin::Pragma => {
                self.pragma_operator(name, context)?;
                return Ok(None);
            }
            _ => number(self.has(builtin, name)?),
        };
        Ok(Some(self.new_token(kind, &text, false, context)))
    }

    pub(super) fn new_token(
        &mut self,
        kind: Kind,
        text: &str,
        spaced: bool,
        context: ContextId,
    ) -> Token {
        let (start, end) = self.sources.add_scratch(text);
        Token {
            kind,
            spaced,
            first: false,
            no_expand: false,
            file: SCRATCH,
            start,
            end,
            context: Some(context),
        }
    }

    // Takes the arguments of a macro, once its ( has been taken.
    fn arguments(
        &mut self,
        definition: &Macro,
        parameters: &Parameters,
        name: &Token,
    ) -> Result<Arguments> {
        let nr_parameters = parameters.names.len();
        let mut list = vec![Argument::default()];
        let mut depth = 0;
        let mut new_line = false;

        loop {
            let mut token = self.next_unexpanded()?;
            let nr_arguments = list.len();
            let tokens = &mut list[nr_arguments - 1].tokens;

            match token.kind {
                Kind::Newline => {
                    new_line = true;
                    continue;
                }
                Kind::End => {
                    let name_text = definition.name.clone();
                    return Err(
                        self.error(name, UnterminatedArguments(name_text))
                    );
                }
                Kind::Padding | Kind::Separator => {
                    tokens.push(token);
                    continue;
                }
                Kind::Name => {
                    token.no_expand |= self
                        .find_macro(&token)
                        .is_some_and(|definition| definition.disabled.get());
                }
                Kind::Punctuator => match self.text(&token) {
                    "(" => depth += 1,
                    ")" if depth == 0 => break,
                    ")" => depth -= 1,
                    "," if depth == 0
                        && !(parameters.variadic
                            && nr_arguments == nr_parameters) =>
                    {
                        list.push(Argument::default());
                        new_line = false;
                        continue;
                    }
                    _ => {}
                },
                _ => {}
            }

            token.spaced |= new_line;
            new_line = false;
            tokens.push(token);
        }

        for argument in &mut list {
            trim_padding(&mut argument.tokens);
        }

        let nr_arguments = list.len();
        let is_empty = nr_arguments == 1 && list[0].tokens.is_empty();
        let variadic_omitted =
            parameters.variadic && nr_arguments + 1 == nr_parameters;
        if variadic_omitted {
            if self.standard < Standard::C23 && !self.is_in_system_header(name)
            {
                let name_text = definition.name.clone();
                self.warn(name, MissingVariadicArgument(name_text));
            }
            list.push(Argument::default());
        } else if nr_arguments != nr_parameters
            && !(nr_parameters == 0 && is_empty)
        {
            let nr_arguments = if is_empty { 0 } else { nr_arguments };
            return Err(self.error(
                name,
                WrongNumberOfArguments(
                    definition.name.clone(),
                    nr_parameters,
                    nr_arguments,
                ),
            ));
        }

        Ok(Arguments {
            list,
            variadic: parameters.variadic,
            variadic_omitted,
        })
    }

    // Adds what some parts of a macro become to the output.
    fn substitute(
        &mut self,
        parts: &[Part],
        arguments: &mut Arguments,
        context: ContextId,
        output: &mut Vec<Token>,
    ) -> Result<()> {
        // Whether the last part is pasted to this one, and whether it had any
        // tokens.
        let mut pasting = false;
        let mut has_left = false;

        for part in parts {
            let token = Token {
                context: Some(context),
                ..part.token
            };

            if let PartKind::Token = part.kind
                && !pasting
            {
                output.push(token);
                pasting = part.pasted;
                has_left = true;
                continue;
            }

            let mut after_comma = false;
            let tokens = match &part.kind {
                PartKind::Token => vec![token],
                PartKind::Parameter(n) => {
                    // A comma pasted to the variadic parameter is only there if
                    // that has an argument.
                    after_comma = pasting
                        && has_left
                        && arguments.is_variadic(*n)
                        && output.last().is_some_and(|t| self.is(t, ","));
                    if after_comma && arguments.variadic_omitted {
                        output.pop();
                        has_left = false;
                    }

                    if pasting || part.pasted {
                        arguments.list[*n].tokens.clone()
                    } else {
                        self.expanded_argument(*n, arguments)?.to_vec()
                    }
                }
                PartKind::StringisedParameter(n) => {
                    let tokens = &arguments.list[*n].tokens;
                    vec![self.stringise(tokens, &token)]
                }
                PartKind::VaOpt(content) => {
                    let mut tokens =
                        self.va_opt(content, arguments, context)?;
                    if pasting || part.pasted {
                        trim_padding(&mut tokens);
                    }
                    tokens
                }
                PartKind::StringisedVaOpt(content) => {
                    let tokens = self.va_opt(content, arguments, context)?;
                    vec![self.stringise(&tokens, &token)]
                }
            };

            let has_padding = matches!(
                part.kind,
                PartKind::Parameter(_) | PartKind::VaOpt(_)
            );
            if has_padding && !pasting {
                output.push(Token {
                    kind: Kind::Padding,
                    ..token
                });
            }

            let mut tokens = tokens.into_iter();
            if pasting
                && has_left
                && !after_comma
                && let Some(right) = tokens.next()
            {
                let left = output.pop().unwrap();
                output.push(self.paste(&left, &right, context)?);
            }
            let nr_tokens = output.len();
            output.extend(tokens);

            has_left = (pasting && has_left) || output.len() > nr_tokens;
            pasting = part.pasted;

            if has_padding && !pasting {
                output.push(Token {
                    kind: Kind::Separator,
                    ..token
                });
            }
        }

        Ok(())
    }

    fn va_opt(
        &mut self,
        content: &[Part],
        arguments: &mut Arguments,
        context: ContextId,
    ) -> Result<Vec<Token>> {
        let mut tokens = Vec::new();
        let last = arguments.list.len() - 1;
        let variadic = self.expanded_argument(last, arguments)?;

        if !variadic.iter().all(Token::is_padding) {
            self.substitute(content, arguments, context, &mut tokens)?;
        }
        Ok(tokens)
    }

    fn expanded_argument<'a>(
        &mut self,
        n: usize,
        arguments: &'a mut Arguments,
    ) -> Result<&'a [Token]> {
        let argument = &mut arguments.list[n];
        if argument.expanded.is_none() {
            let tokens = argument.tokens.clone();
            argument.expanded = Some(self.expand_tokens(tokens)?);
        }
        Ok(argument.expanded.as_ref().unwrap())
    }

    pub(super) fn expand_tokens(
        &mut self,
        tokens: Vec<Token>,
    ) -> Result<Vec<Token>> {
        let mut expanded = Vec::with_capacity(tokens.len());
        if tokens.is_empty() {
            return Ok(expanded);
        }

        self.layers.push(Layer::new(tokens, LayerKind::Alone));

        loop {
            let token = self.next_token()?;
            if token.kind == Kind::End {
                break;
            }
            expanded.push(token);
        }

        self.layers.pop();
        Ok(expanded)
    }

    // Whether some tokens are being expanded before they're put where they belong.
    fn is_expanding_alone(&self) -> bool {
        self.layers
            .iter()
            .any(|layer| matches!(layer.kind, LayerKind::Alone))
    }

    fn stringise(&mut self, tokens: &[Token], operator: &Token) -> Token {
        let mut text = "\"".to_string();
        let mut spacing = Spacing::default();

        for token in tokens {
            if token.is_padding() {
                spacing.add(token);
                continue;
            }
            if spacing.is_spaced(token) && text.len() > 1 {
                text.push(' ');
            }

            let token_text = self.text(token);
            if matches!(token.kind, Kind::String | Kind::Char) {
                push_escaped(&mut text, token_text);
            } else {
                text.push_str(token_text);
            }
        }

        // A \ at the end would escape the quote.
        let nr_escapes = text.len() - text.trim_end_matches('\\').len();
        if nr_escapes % 2 == 1 {
            text.pop();
        }
        text.push('"');

        let context = operator.context.unwrap();
        self.new_token(Kind::String, &text, operator.spaced, context)
    }

    fn paste(
        &mut self,
        left: &Token,
        right: &Token,
        context: ContextId,
    ) -> Result<Token> {
        let (left_text, right_text) = (self.text(left), self.text(right));
        let mut text = pad(format!("{left_text}{right_text}"));

        let Some(kind) = kind_of(&text) else {
            let class = InvalidPaste(left_text.into(), right_text.into());
            return Err(Failure {
                origin: self.output.map.context_origin(context),
                end: None,
                class: class.into(),
            });
        };

        text.truncate(text.len() - PADDING.len());
        Ok(self.new_token(kind, &text, left.spaced, context))
    }
}

fn trim_padding(tokens: &mut Vec<Token>) {
    let is_kept = |token: &Token| !token.is_padding();
    let start = tokens.iter().position(is_kept).unwrap_or(tokens.len());
    tokens.drain(..start);
    let end = tokens.iter().rposition(is_kept).map_or(0, |last| last + 1);
    tokens.truncate(end);
}

pub fn quote(text: &str) -> String {
    let mut quoted = "\"".to_string();
    push_escaped(&mut quoted, text);
    quoted.push('"');
    quoted
}

// Finds what's in a string, which might have a prefix.
pub fn unquote(text: &str) -> String {
    let content = &text[text.find('"').unwrap() + 1..text.len() - 1];
    content.replace("\\\"", "\"").replace("\\\\", "\\")
}

fn push_escaped(output: &mut String, text: &str) {
    for ch in text.chars() {
        if ch == '"' || ch == '\\' {
            output.push('\\');
        }
        output.push(ch);
    }
}

#[cfg(test)]
mod tests {
    use super::super::preprocess_text;

    fn check(text: &str, expected: &[&str]) {
        assert_eq!(preprocess_text(text).unwrap(), expected, "{text}");
    }

    fn check_error(text: &str, expected: &str) {
        assert_eq!(preprocess_text(text).unwrap_err(), expected, "{text}");
    }

    #[test]
    fn expands_again_but_not_itself() {
        let macros = "
            #define x 3
            #define f(a) f(x * (a))
            #undef x
            #define x 2
            #define g f
            #define z z[0]
            #define h g(~
            #define m(a) a(w)
            #define w 0,1
            #define t(a) a
            #define p() int
            #define q(x) x
            #define r(x,y) x ## y
            #define str(x) # x\n";
        let lines = [
            (
                "f(y+1) + f(f(z)) % t(t(g)(0) + t)(1);",
                "f(2 * (y+1)) + f(2 * (f(2 * (z[0])))) % f(2 * (0)) + t(1);",
            ),
            (
                "g(x+(3,4)-w) | h 5) & m\n(f)^m(m);",
                "f(2 * (2+(3,4)-0,1)) | f(2 * (~ 5)) & f(2 * (0,1))^m(0,1);",
            ),
            (
                "p() i[q()] = { q(1), r(2,3), r(4,), r(,5), r(,) };",
                "int i[] = { 1, 23, 4, 5, };",
            ),
            (
                "char c[2][6] = { str(hello), str() };",
                "char c[2][6] = { \"hello\", \"\" };",
            ),
        ];
        for (line, expected) in lines {
            check(&format!("{macros}{line}"), &[expected]);
        }

        let macros = "#define f(a) a*g\n#define g(a) f(a)\n";
        check(&format!("{macros}f(2)(9)"), &["2*9*g"]);
    }

    #[test]
    fn makes_strings_and_pastes() {
        let macros = r##"
            #define str(s) # s
            #define xstr(s) str(s)
            #define debug(s, t) printf("x" # s "= %d, x" # t "= %s", \
                        x ## s, x ## t)
            #define INCFILE(n) vers ## n
            #define glue(a, b) a ## b
            #define xglue(a, b) glue(a, b)
            #define HIGHLOW "hello"
            #define LOW LOW ", world"
            #define hash_hash # ## #
            #define mkstr(a) # a
            #define in_between(a) mkstr(a)
            #define join(c, d) in_between(c hash_hash d)
            "##;
        let lines = [
            (
                "debug(1, 2);",
                r#"printf("x" "1" "= %d, x" "2" "= %s", x1, x2);"#,
            ),
            (
                r#"str(strncmp("abc\0d", "abc", '\4') == 0) str(: @\n)"#,
                r#""strncmp(\"abc\\0d\", \"abc\", '\\4') == 0" ": @\n""#,
            ),
            ("xstr(INCFILE(2).h)", "\"vers2.h\""),
            ("glue(HIGH, LOW);", "\"hello\";"),
            ("xglue(HIGH, LOW)", "\"hello\" \", world\""),
            ("join(x, y)", "\"x ## y\""),
            ("str( a  /* b */ c )", "\"a c\""),
        ];
        for (line, expected) in lines {
            check(&format!("{macros}\n{line}"), &[expected]);
        }
        check(
            "#define t(x,y,z) x ## y ## z\nt(1,2,3) t(,4,5) t(6,,7) t(8,9,) t(10,,) t(,11,) t(,,12) t(,,)",
            &["123 45 67 89 10 11 12"],
        );
    }

    #[test]
    fn takes_any_number_of_arguments() {
        check(
            "#define show(...) puts(#__VA_ARGS__)\nshow(a, \"b\",  c) show()",
            &[r#"puts("a, \"b\", c") puts("")"#],
        );
        let macros = "
            #define e(f, ...) p(f, ## __VA_ARGS__)
            #define g(f, rest...) p(f __VA_OPT__(,) rest)\n";
        check(&format!("{macros}e(1) e(1, 2, 3)"), &["p(1) p(1, 2, 3)"]);
        check(&format!("{macros}g(1) g(1, 2, 3)"), &["p(1 ) p(1 , 2, 3)"]);
    }

    #[test]
    fn keeps_tokens_apart() {
        check(
            "#define p(x) -x+x\n#define e\n#define n 1\np(-) -e- n.n xn n\"a\"",
            &["- -+- - - 1 . 1 xn 1 \"a\""],
        );
    }

    #[test]
    fn has_built_in_macros() {
        check(
            "#define l __LINE__\n#define f(x) x l\nf(\nl) __LINE__\n__FILE__",
            &["4 3 4", "\"a.c\""],
        );
        check("__COUNTER__ __COUNTER__ __INCLUDE_LEVEL__", &["0 1 0"]);
        check("a _Pragma(\"once\") b", &["a b"]);
        check(
            "#define s(x) #x\n#define p(x) _Pragma(s(x))\n\
             p(once) a p(b) _Pragma(\ns(c)) d",
            &[" a d"],
        );
    }

    #[test]
    fn rejects_invalid_macros() {
        check_error("#define", "#define needs the name of a macro");
        check_error("#define 1", "'1' can't be the name of a macro");
        check_error("#define f(a,a)", "duplicate macro parameter 'a'");
        check_error("#define f(1)", "expected a macro parameter but got '1'");
        check_error("#define f(a", "expected ')' after the macro's parameters");
        check_error(
            "#define f(a) #b",
            "'#' must be followed by a macro parameter",
        );
        check_error("#define a b ##", "'##' can't be at either end of a macro");
        check_error(
            "#define a + ## 1\na",
            "'+' and '1' can't be joined by '##'",
        );
        check_error(
            "#define f(a,b)\nf(1)",
            "macro 'f' needs 2 arguments but got 1",
        );
        check_error(
            "#define f(a)\nf((1)",
            "expected ')' after the arguments of macro 'f'",
        );
    }
}
