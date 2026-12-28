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

use std::mem;

use super::scanner::{Kind, Token};
use super::{Failure, Layer, LayerKind, Preprocessor, Result, pad};
use crate::errors::PreprocessingError::*;
use crate::errors::SemanticError;
use crate::standard::Standard;
use crate::tokenising::{Encoding, TokenTag, Tokeniser, is_too_large};

// These are always 64 bits.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Value {
    bits: u64,
    unsigned: bool,
}

impl Value {
    fn signed(value: i64) -> Self {
        Self {
            bits: value as u64,
            unsigned: false,
        }
    }

    fn is_true(self) -> bool {
        self.bits != 0
    }

    fn is_negative(self) -> bool {
        !self.unsigned && (self.bits as i64) < 0
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::signed(value as i64)
    }
}

impl Preprocessor {
    // Finds whether the expression after an #if or an #elif is true.
    pub(super) fn evaluate(
        &mut self,
        directive: &Token,
        line: &[Token],
    ) -> Result<bool> {
        self.value(directive, line).map(Value::is_true)
    }

    // Finds the value of an expression, or nothing if it's negative.
    pub(super) fn evaluate_unsigned(
        &mut self,
        directive: &Token,
        line: &[Token],
    ) -> Result<Option<u64>> {
        let value = self.value(directive, line)?;
        Ok((!value.is_negative()).then_some(value.bits))
    }

    fn value(&mut self, directive: &Token, line: &[Token]) -> Result<Value> {
        if line.is_empty() {
            return Err(self.error(directive, EmptyCondition));
        }

        let was_in_condition = mem::replace(&mut self.in_condition, true);

        self.layers
            .push(Layer::new(line.to_vec(), LayerKind::Alone));
        let mut evaluator = Evaluator {
            preprocessor: self,
            token: *directive,
            last: *directive,
        };
        evaluator.advance()?;
        let value = evaluator.comma(true)?;

        let token = evaluator.token;
        if token.kind != Kind::End {
            let text = self.text(&token).to_string();
            let class = match token.kind {
                Kind::Punctuator => InvalidOperand(text),
                _ => ExpectedOperator(text),
            };
            return Err(self.error(&token, class));
        }

        self.layers.pop();
        self.in_condition = was_in_condition;
        Ok(value)
    }

    // Finds the value of a constant, which has to be all of the text.
    pub(super) fn constant(
        &self,
        token: &Token,
        text: &str,
    ) -> Result<TokenTag> {
        let padded = pad(text.to_string());
        let mut tokeniser =
            Tokeniser::new(&padded).with_standard(self.standard);

        match tokeniser.iter().next() {
            Some(Ok(found)) if found.loc.end == text.len() => Ok(found.tag),
            Some(Err(error)) => Err(self.error(token, error.class)),
            _ => Err(self.error(token, InvalidOperand(text.to_string()))),
        }
    }
}

struct Evaluator<'a> {
    preprocessor: &'a mut Preprocessor,
    // The next token, and the one before it.
    token: Token,
    last: Token,
}

// How tightly an operator binds, from the loosest.
fn precedence(operator: &str) -> Option<u32> {
    Some(match operator {
        "||" => 1,
        "&&" => 2,
        "|" => 3,
        "^" => 4,
        "&" => 5,
        "==" | "!=" => 6,
        "<" | ">" | "<=" | ">=" => 7,
        "<<" | ">>" => 8,
        "+" | "-" => 9,
        "*" | "/" | "%" => 10,
        _ => return None,
    })
}

// Each of these is told whether its value is needed. If it isn't, dividing by zero
// is fine.
impl Evaluator<'_> {
    fn advance(&mut self) -> Result<()> {
        let next = self.preprocessor.next_visible()?;
        self.last = mem::replace(&mut self.token, next);
        Ok(())
    }

    fn advance_unexpanded(&mut self) -> Result<()> {
        let next = self.preprocessor.next_visible_unexpanded()?;
        self.last = mem::replace(&mut self.token, next);
        Ok(())
    }

    fn text(&self) -> &str {
        if self.token.kind == Kind::End {
            ""
        } else {
            self.preprocessor.text(&self.token)
        }
    }

    fn take(&mut self, text: &str) -> Result<bool> {
        let found = self.text() == text;
        if found {
            self.advance()?;
        }
        Ok(found)
    }

    fn expect(&mut self, text: &str) -> Result<()> {
        if self.take(text)? {
            Ok(())
        } else {
            let class = ExpectedInCondition(text.to_string());
            Err(self.preprocessor.error(&self.last, class))
        }
    }

    fn comma(&mut self, needed: bool) -> Result<Value> {
        let mut value = self.conditional(needed)?;
        while self.take(",")? {
            value = self.conditional(needed)?;
        }
        Ok(value)
    }

    fn conditional(&mut self, needed: bool) -> Result<Value> {
        let condition = self.binary(1, needed)?;
        if !self.take("?")? {
            return Ok(condition);
        }

        let is_true = condition.is_true();
        let left = self.comma(needed && is_true)?;
        self.expect(":")?;
        let right = self.conditional(needed && !is_true)?;

        Ok(Value {
            bits: if is_true { left.bits } else { right.bits },
            unsigned: left.unsigned || right.unsigned,
        })
    }

    fn binary(&mut self, lowest: u32, needed: bool) -> Result<Value> {
        let mut left = self.unary(needed)?;

        while let Some(level) =
            precedence(self.text()).filter(|&level| level >= lowest)
        {
            let operator = self.token;
            let text = self.text().to_string();
            self.advance()?;

            left = match text.as_str() {
                "&&" => {
                    let needed = needed && left.is_true();
                    let right = self.binary(level + 1, needed)?;
                    (left.is_true() && right.is_true()).into()
                }
                "||" => {
                    let needed = needed && !left.is_true();
                    let right = self.binary(level + 1, needed)?;
                    (left.is_true() || right.is_true()).into()
                }
                text => {
                    let right = self.binary(level + 1, needed)?;
                    match calculate(text, left, right) {
                        Some(value) => value,
                        None if needed => {
                            return Err(self
                                .preprocessor
                                .error(&operator, DivisionByZero));
                        }
                        None => Value {
                            bits: 0,
                            unsigned: left.unsigned || right.unsigned,
                        },
                    }
                }
            };
        }

        Ok(left)
    }

    fn unary(&mut self, needed: bool) -> Result<Value> {
        let token = self.token;
        match token.kind {
            Kind::Number => self.number(),
            Kind::Char => self.character(),
            Kind::Name if self.text() == "defined" => self.defined(),
            // Any other name which isn't a macro is zero.
            Kind::Name => {
                let is_true = self.preprocessor.standard >= Standard::C23
                    && self.text() == "true";
                self.advance()?;
                Ok(is_true.into())
            }
            Kind::Punctuator => {
                let text = self.text().to_string();
                if !matches!(text.as_str(), "(" | "+" | "-" | "~" | "!") {
                    return Err(self.invalid_operand());
                }
                self.advance()?;
                if text == "(" {
                    let value = self.comma(needed)?;
                    self.expect(")")?;
                    return Ok(value);
                }

                let value = self.unary(needed)?;
                Ok(match text.as_str() {
                    "-" => Value {
                        bits: value.bits.wrapping_neg(),
                        ..value
                    },
                    "~" => Value {
                        bits: !value.bits,
                        ..value
                    },
                    "!" => (!value.is_true()).into(),
                    _ => value,
                })
            }
            _ => Err(self.invalid_operand()),
        }
    }

    fn invalid_operand(&self) -> Failure {
        let (token, class) = if self.token.kind == Kind::End {
            let last = self.preprocessor.text(&self.last).to_string();
            (&self.last, ExpectedOperand(last))
        } else {
            (&self.token, InvalidOperand(self.text().to_string()))
        };
        self.preprocessor.error(token, class)
    }

    fn defined(&mut self) -> Result<Value> {
        let operator = self.token;
        self.advance_unexpanded()?;
        let has_parens = self.text() == "(";
        if has_parens {
            self.advance_unexpanded()?;
        }

        if self.token.kind != Kind::Name {
            return Err(self.preprocessor.error(&operator, DefinedNeedsName));
        }
        let is_defined = self.preprocessor.is_defined(&self.token);
        self.advance()?;
        if has_parens {
            self.expect(")")?;
        }
        Ok(is_defined.into())
    }

    fn number(&mut self) -> Result<Value> {
        let text = self.text().to_string();
        let bits = match self.preprocessor.constant(&self.token, &text)? {
            TokenTag::ConstInt(value)
            | TokenTag::ConstLong(value)
            | TokenTag::ConstLongLong(value) => value as u64,
            TokenTag::ConstUnsignedInt(value)
            | TokenTag::ConstUnsignedLong(value)
            | TokenTag::ConstUnsignedLongLong(value) => value,
            _ => {
                return Err(self
                    .preprocessor
                    .error(&self.token, FloatInCondition));
            }
        };
        if is_too_large(&text, bits)
            && !self.preprocessor.is_in_system_header(&self.token)
        {
            self.preprocessor
                .warn(&self.token, SemanticError::ConstantTooLarge);
        }
        self.advance()?;

        // Without a suffix, they're only unsigned if they have to be.
        let unsigned = text.contains(['u', 'U']) || bits > i64::MAX as u64;
        Ok(Value { bits, unsigned })
    }

    fn character(&mut self) -> Result<Value> {
        let text = self.text().to_string();
        let (encoding, _) = Encoding::split(&text);
        if encoding == Encoding::Plain && !text.is_ascii() {
            return Err(self.invalid_operand());
        }

        let TokenTag::ConstChar(value) =
            self.preprocessor.constant(&self.token, &text)?
        else {
            return Err(self.invalid_operand());
        };
        self.advance()?;
        Ok(match (encoding, value) {
            // A plain char can be signed, but there can be more than one of them.
            (Encoding::Plain, 0x80..=0xFF)
                if self.preprocessor.target.abi().is_char_signed =>
            {
                Value::signed(value as i8 as i64)
            }
            (Encoding::Utf16 | Encoding::Utf32, _) => Value {
                bits: value as u32 as u64,
                unsigned: true,
            },
            _ => Value::signed(value as i64),
        })
    }
}

// Returns nothing if it would divide by zero.
fn calculate(operator: &str, left: Value, right: Value) -> Option<Value> {
    let unsigned = left.unsigned || right.unsigned;
    let (a, b) = (left.bits, right.bits);
    let (signed_a, signed_b) = (a as i64, b as i64);

    let ordering = if unsigned {
        a.cmp(&b)
    } else {
        signed_a.cmp(&signed_b)
    };
    let bits = match operator {
        "==" => return Some((a == b).into()),
        "!=" => return Some((a != b).into()),
        "<" => return Some(ordering.is_lt().into()),
        ">" => return Some(ordering.is_gt().into()),
        "<=" => return Some(ordering.is_le().into()),
        ">=" => return Some(ordering.is_ge().into()),
        "<<" => return Some(shift(left, right, true)),
        ">>" => return Some(shift(left, right, false)),
        "/" | "%" if b == 0 => return None,
        "/" if unsigned => a / b,
        "%" if unsigned => a % b,
        "/" => signed_a.wrapping_div(signed_b) as u64,
        "%" => signed_a.wrapping_rem(signed_b) as u64,
        "*" => a.wrapping_mul(b),
        "+" => a.wrapping_add(b),
        "-" => a.wrapping_sub(b),
        "&" => a & b,
        "^" => a ^ b,
        "|" => a | b,
        _ => unreachable!(),
    };
    Some(Value { bits, unsigned })
}

// Shifting by a negative amount shifts the other way.
fn shift(value: Value, by: Value, to_left: bool) -> Value {
    let to_left = to_left != by.is_negative();
    let distance = if by.is_negative() {
        by.bits.wrapping_neg()
    } else {
        by.bits
    };
    let distance = distance.min(64) as u32;

    let bits = if to_left {
        value.bits.checked_shl(distance).unwrap_or(0)
    } else if value.is_negative() {
        ((value.bits as i64) >> distance.min(63)) as u64
    } else {
        value.bits.checked_shr(distance).unwrap_or(0)
    };
    Value { bits, ..value }
}

#[cfg(test)]
mod tests {
    use super::super::preprocess_text;

    fn evaluate(expression: &str) -> Result<bool, String> {
        let text = format!(
            "#define A 3\n#define F(x) x\n#if {expression}\nyes\n#endif"
        );
        preprocess_text(&text).map(|lines| !lines.is_empty())
    }

    #[test]
    fn finds_values() {
        for expression in [
            "1 + 2 * 3 == 7 && 10 - 4 - 3 == 3",
            "A == 3 && B == 0 && F(A) == 3 && F == 0",
            "defined A && defined(F) && !defined B",
            "-1 < 0 && -1 > 0u && 0xffffffffffffffff > 0",
            "(1 ? 2 : 0u) - 3 > 0",
            "0 ? 1/0 : 1 || 1/0",
            "-8 >> 1 == -4 && 1 << 63 < 0 && 8 << -2 == 2 && -1 >> 99 == -1",
            "'a' == 97 && '\\n' == 10 && '\\377' < 0 && L'\\377' > 0",
            "L'\\400' == 256 && L'\\xffffffff' < 0 && U'\\xffffffff' > 0",
            "L'é' == 0xe9 && u'\\u20ac' == 0x20ac && u'a' - 98 > 0",
            "(2, 1)",
            "~0 == -1 && !0 && +1 && - -1",
            "-7 / 2 == -3 && -7 % 2 == -1",
        ] {
            assert_eq!(evaluate(expression), Ok(true), "{expression}");
        }
        for expression in ["0", "B", "1 && 0 || 0", "1 == 2 != 0"] {
            assert_eq!(evaluate(expression), Ok(false), "{expression}");
        }
    }

    #[test]
    fn rejects_invalid_expressions() {
        for (expression, expected) in [
            ("", "expected an expression"),
            ("1 +", "expected an operand after '+'"),
            ("1 2", "expected an operator before '2'"),
            ("(1", "expected ')' in the expression"),
            ("1 ? 2", "expected ':' in the expression"),
            ("A = 1", "'=' can't be used in a preprocessor expression"),
            (
                "\"a\"",
                "'\"a\"' can't be used in a preprocessor expression",
            ),
            ("defined 1", "'defined' needs a name"),
            ("1 % 0", "division by zero in a preprocessor expression"),
            ("08", "invalid integer literal"),
        ] {
            assert_eq!(evaluate(expression), Err(expected.to_string()));
        }
        assert!(evaluate("1.0").is_err());
    }
}
