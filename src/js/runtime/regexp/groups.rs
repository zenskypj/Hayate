//! Parse JS capture names as identifiers. Keep names separate from the
//! matcher so each match can reuse their UTF-16 keys, including duplicates
//! on mutually exclusive branches.

use super::{Error, ErrorKind, JsString, syntax};
use crate::hash::{HashMap, HashSet};
use crate::js::lexer::{identifier_continue, identifier_start};
use std::{fmt::Write, iter::Peekable, str::Chars};

fn invalid() -> Error {
    Error::new(
        ErrorKind::Syntax,
        "invalid regular expression capture or backreference",
    )
}

fn name(chars: &mut Peekable<Chars<'_>>) -> Result<JsString, Error> {
    let mut units = Vec::new();
    loop {
        let c = match chars.next().ok_or_else(invalid)? {
            '>' if !units.is_empty() => break,
            '\\' => {
                chars.next_if_eq(&'u').ok_or_else(invalid)?;
                let value = syntax::unicode_escape(chars, true).ok_or_else(invalid)?;
                char::from_u32(value).ok_or_else(invalid)?
            }
            c => c,
        };
        let valid = if units.is_empty() {
            identifier_start(c)
        } else {
            identifier_continue(c)
        };
        if !valid {
            return Err(invalid());
        }
        units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
    }
    Ok(JsString::from_units(units))
}

#[derive(Default)]
struct Group {
    index: Option<usize>,
    first_child: usize,
    conditional: bool,
    branch: HashSet<JsString>,
    alternatives: HashSet<JsString>,
}

#[derive(Clone, Copy)]
enum Capture {
    Open,
    Required,
    Optional,
}

#[derive(Default)]
pub(super) struct Groups {
    pub(super) count: usize,
    pub(super) named: bool,
    names: Vec<(JsString, usize)>,
    indices: HashMap<JsString, Vec<usize>>,
    forward: HashSet<JsString>,
    captures: Vec<Capture>,
    stack: Vec<Group>,
}

impl Groups {
    pub(super) fn scan(source: &str, sets: bool) -> Self {
        let mut groups = Self::default();
        if !source.contains("(?<")
            && !source
                .as_bytes()
                .windows(2)
                .any(|c| c[0] == b'\\' && c[1].is_ascii_digit())
        {
            return groups;
        }
        let mut chars = source.chars().peekable();
        let mut depth = 0usize;
        while let Some(ch) = chars.next() {
            match ch {
                '\\' => {
                    chars.next();
                }
                '[' if sets || depth == 0 => depth += 1,
                ']' => depth = depth.saturating_sub(1),
                '(' if depth == 0 => {
                    let mut after = chars.clone();
                    if after.next() != Some('?') {
                        groups.count += 1;
                    } else if after.next() == Some('<') && !matches!(after.next(), Some('=' | '!'))
                    {
                        groups.named = true;
                        groups.count += 1;
                    }
                }
                _ => {}
            }
        }
        if groups.count > 0 {
            groups.stack.push(Group::default());
        }
        groups
    }

    // Consume the name (but not a lookbehind marker) and emit an unnamed
    // numbered group to the backend. Non-capturing groups also delimit branches.
    pub(super) fn token(&mut self, c: char, chars: &mut Peekable<Chars<'_>>) -> Result<(), Error> {
        if self.count == 0 {
            return Ok(());
        }
        match c {
            '(' => {
                if self.stack.len() > 256 {
                    return Err(Error::new(
                        ErrorKind::Limit,
                        "too many nested RegExp groups",
                    ));
                }
                let mut tail = chars.clone();
                let mut assertion = chars.clone();
                let negative = assertion.next_if_eq(&'?').is_some() && {
                    assertion.next_if_eq(&'<');
                    assertion.peek() == Some(&'!')
                };
                let capture = if tail.next() != Some('?') {
                    true
                } else if tail.next() == Some('<') && !matches!(tail.peek(), Some('=' | '!')) {
                    let key = name(&mut tail)?;
                    let index = self.captures.len() + 1;
                    if !self
                        .stack
                        .last_mut()
                        .ok_or_else(invalid)?
                        .branch
                        .insert(key.clone())
                    {
                        return Err(invalid());
                    }
                    self.names.push((key.clone(), index));
                    self.indices.entry(key).or_default().push(index);
                    *chars = tail;
                    true
                } else {
                    false
                };
                let index = capture.then(|| {
                    self.captures.push(Capture::Open);
                    self.captures.len() - 1
                });
                self.stack.push(Group {
                    index,
                    first_child: self.captures.len(),
                    conditional: negative,
                    ..Default::default()
                });
            }
            '|' => {
                let group = self.stack.last_mut().ok_or_else(invalid)?;
                group.conditional = true;
                // An earlier alternative cannot supply a required backreference.
                self.captures[group.first_child..].fill(Capture::Optional);
                if self.named {
                    group.alternatives.extend(group.branch.drain());
                }
            }
            ')' => {
                let mut child = self.stack.pop().ok_or_else(invalid)?;
                let parent = self.stack.last_mut().ok_or_else(invalid)?;
                let optional = matches!(chars.peek(), Some('?' | '*' | '{'));
                if optional || child.conditional {
                    self.captures[child.first_child..].fill(Capture::Optional);
                }
                if let Some(index) = child.index {
                    self.captures[index] = if optional {
                        Capture::Optional
                    } else {
                        Capture::Required
                    };
                }
                if self.named {
                    child.branch.extend(child.alternatives);
                    for key in child.branch {
                        if !parent.branch.insert(key) {
                            return Err(invalid());
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    // Backreferences to a non-participating group, including a forward
    // reference or the group currently being matched, consume no characters.
    pub(super) fn reference(&self, index: usize, out: &mut String) -> Result<(), Error> {
        if index == 0 || index > self.count {
            return Err(invalid());
        }
        // Keep a required backreference fixed-width when the capture is:
        // wrapping it in a conditional would invalidate fixed lookbehinds.
        match self.captures.get(index - 1) {
            Some(Capture::Required) => write!(out, r"\{index}").unwrap(),
            Some(Capture::Optional) => write!(out, r"(?({index})\{index}|)").unwrap(),
            Some(Capture::Open) | None => out.push_str("(?:)"),
        }
        if out.len() > 8 * 1024 * 1024 {
            return Err(Error::new(
                ErrorKind::Limit,
                "regular expression expansion limit",
            ));
        }
        Ok(())
    }

    pub(super) fn named_reference(
        &mut self,
        chars: &mut Peekable<Chars<'_>>,
        out: &mut String,
    ) -> Result<(), Error> {
        chars.next_if_eq(&'<').ok_or_else(invalid)?;
        let key = name(chars)?;
        out.push_str("(?:");
        if let Some(indices) = self.indices.get(&key) {
            for &index in indices {
                self.reference(index, out)?;
            }
        } else {
            self.forward.insert(key);
        }
        out.push(')');
        Ok(())
    }

    pub(super) fn finish(self) -> Result<Box<[(JsString, usize)]>, Error> {
        if self.forward.iter().any(|k| !self.indices.contains_key(k)) {
            return Err(invalid());
        }
        Ok(self.names.into_boxed_slice())
    }
}
