//! ECMAScript character escapes and Unicode set syntax that differ from
//! the regular expression backend.

use std::{iter::Peekable, str::Chars};

use super::{Error, ErrorKind};

type Input<'a> = Peekable<Chars<'a>>;

pub(super) fn hex(chars: &mut Input<'_>, width: usize) -> Option<u32> {
    let mut tail = chars.clone();
    let mut value = 0;
    for _ in 0..width {
        value = value * 16 + tail.next()?.to_digit(16)?;
    }
    *chars = tail;
    Some(value)
}

// Combine two fixed-width surrogate escapes only in a Unicode context.
// A braced escape already denotes a single code point.
pub(super) fn unicode_escape(chars: &mut Input<'_>, unicode: bool) -> Option<u32> {
    if unicode && chars.next_if_eq(&'{').is_some() {
        let mut value: u32 = chars.next()?.to_digit(16)?;
        while let Some(c) = chars.next_if(|ch| ch.is_ascii_hexdigit()) {
            value = value * 16 + c.to_digit(16)?;
            if value > 0x10ffff {
                return None;
            }
        }
        chars.next_if_eq(&'}')?;
        return Some(value);
    }
    let high = hex(chars, 4)?;
    if unicode && (0xd800..0xdc00).contains(&high) {
        let mut tail = chars.clone();
        if tail.next() == Some('\\')
            && tail.next() == Some('u')
            && let Some(low @ 0xdc00..=0xdfff) = hex(&mut tail, 4)
        {
            *chars = tail;
            return Some(0x10000 + ((high - 0xd800) << 10) + (low - 0xdc00));
        }
    }
    Some(high)
}

fn invalid_set() -> Error {
    Error::new(ErrorKind::Syntax, "invalid Unicode set expression")
}

// A v-mode class consists of a union, an intersection or a subtraction.
// Operators take an individual character or a nested set on each side.
// Validate before rewriting class escapes into backend character classes.
#[derive(Default)]
struct Class {
    operands: usize,
    operator: Option<char>,
    needs_operand: bool,
    range: bool,
    character: bool,
}

impl Class {
    fn operand(&mut self, character: bool) -> Result<(), Error> {
        if self.range {
            if !character {
                return Err(invalid_set());
            }
            self.range = false;
            self.character = false;
            // A range cannot be an operand of && or --.
            self.operands += 1;
        } else {
            if self.operator.is_some() && !self.needs_operand {
                return Err(invalid_set());
            }
            self.character = character;
            self.needs_operand = false;
            self.operands += 1;
        }
        Ok(())
    }

    fn operator(&mut self, op: char) -> Result<(), Error> {
        if self.range
            || self.needs_operand
            || self.operands == 0
            || (self.operator.is_none() && self.operands != 1)
            || self.operator.is_some_and(|prev| prev != op)
        {
            return Err(invalid_set());
        }
        self.operator = Some(op);
        self.needs_operand = true;
        self.character = false;
        Ok(())
    }
}

pub(super) fn validate_sets(source: &str) -> Result<(), Error> {
    let mut stack = Vec::<Class>::new();
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '[' {
            if let Some(parent) = stack.last_mut() {
                parent.operand(false)?;
            }
            chars.next_if_eq(&'^');
            stack.push(Class::default());
            continue;
        }
        let Some(class) = stack.last_mut() else {
            if c == '\\' {
                chars.next();
            } else if c == ']' {
                return Err(invalid_set());
            }
            continue;
        };
        match c {
            ']' => {
                if class.range || class.needs_operand {
                    return Err(invalid_set());
                }
                stack.pop();
            }
            '\\' => {
                let escape = chars.next().ok_or_else(invalid_set)?;
                match escape {
                    'p' | 'P' | 'q' => {
                        chars.next_if_eq(&'{').ok_or_else(invalid_set)?;
                        loop {
                            match chars.next().ok_or_else(invalid_set)? {
                                '}' => break,
                                '\\' => {
                                    chars.next();
                                }
                                _ => {}
                            }
                        }
                    }
                    'u' => {
                        unicode_escape(&mut chars, true).ok_or_else(invalid_set)?;
                    }
                    'x' => {
                        hex(&mut chars, 2).ok_or_else(invalid_set)?;
                    }
                    'c' => {
                        chars
                            .next_if(char::is_ascii_alphabetic)
                            .ok_or_else(invalid_set)?;
                    }
                    _ => {}
                }
                class.operand(!matches!(
                    escape,
                    's' | 'S' | 'd' | 'D' | 'w' | 'W' | 'p' | 'P' | 'q'
                ))?;
            }
            '(' | ')' | '{' | '}' | '/' | '|' => return Err(invalid_set()),
            '&' | '-' if chars.next_if_eq(&c).is_some() => {
                if chars.peek() == Some(&c) {
                    return Err(invalid_set());
                }
                class.operator(c)?;
            }
            '-' => {
                if !class.character || class.operator.is_some() || class.range {
                    return Err(invalid_set());
                }
                class.range = true;
            }
            _ if "!#$%*+,.:;<=>?@^`~".contains(c) && chars.peek() == Some(&c) => {
                return Err(invalid_set());
            }
            _ => class.operand(true)?,
        }
    }
    if stack.is_empty() {
        Ok(())
    } else {
        Err(invalid_set())
    }
}
