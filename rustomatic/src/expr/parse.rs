use crate::automata::{sym_of, Dfa, Nfa, Sym, ALPHABET, SPACE};

use super::anagram::build_anagram;
use super::compile::{determinize, ExprError, Limits};

/// A parsed character class: a set of symbols, optionally also matching the
/// empty string (only `-`, the optional space, does that).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CharClass {
    pub syms: Vec<Sym>,
    pub epsilon: bool,
}

/// Parse a single character-class character (`a`, `.`, `_`, `#`, `A`, `C`,
/// `V`, `-`, or a literal digit/letter/space).
pub fn parse_char_class(c: u8) -> Option<CharClass> {
    let mut syms = Vec::new();
    let mut epsilon = false;
    match c {
        b'a'..=b'z' | b'0'..=b'9' | b' ' => syms.push(sym_of(c).unwrap()),
        b'-' => {
            epsilon = true;
            syms.push(SPACE);
        }
        b'.' => {
            syms.extend((b'0'..=b'9').map(|b| sym_of(b).unwrap()));
            syms.extend((b'a'..=b'z').map(|b| sym_of(b).unwrap()));
            syms.push(SPACE);
        }
        b'_' => {
            syms.extend((b'0'..=b'9').map(|b| sym_of(b).unwrap()));
            syms.extend((b'a'..=b'z').map(|b| sym_of(b).unwrap()));
        }
        b'#' => syms.extend((b'0'..=b'9').map(|b| sym_of(b).unwrap())),
        b'A' => syms.extend((b'a'..=b'z').map(|b| sym_of(b).unwrap())),
        b'C' => syms.extend((b'a'..=b'z').filter(|b| !b"aeiou".contains(b)).map(|b| sym_of(b).unwrap())),
        b'V' => syms.extend(b"aeiou".iter().map(|&b| sym_of(b).unwrap())),
        _ => return None,
    }
    Some(CharClass { syms, epsilon })
}

fn is_literal(c: u8) -> bool {
    matches!(c, b'a'..=b'z' | b'0'..=b'9' | b' ')
}

fn starts_class(c: u8) -> bool {
    is_literal(c) || matches!(c, b'-' | b'.' | b'_' | b'#' | b'A' | b'C' | b'V')
}

/// Recursive-descent parser producing an NFA.
pub struct Parser<'a> {
    src: &'a [u8],
    pos: usize,
    limits: &'a Limits,
}

impl<'a> Parser<'a> {
    pub fn new(src: &'a str, limits: &'a Limits) -> Parser<'a> {
        Parser { src: src.as_bytes(), pos: 0, limits }
    }

    /// Parse the whole input as an unquoted expression.
    pub fn parse_all(&mut self) -> Result<Nfa, ExprError> {
        let nfa = self.parse_expr(false)?;
        match self.peek() {
            None => Ok(nfa),
            Some(c) => Err(self.error(format!("unexpected '{}'", c as char))),
        }
    }

    #[inline]
    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn error(&self, message: impl Into<String>) -> ExprError {
        ExprError::new(message, self.pos)
    }

    fn starts_atom(&self, quoted: bool) -> bool {
        match self.peek() {
            Some(b'"') => !quoted,
            Some(b'(') | Some(b'<') | Some(b'[') => true,
            Some(c) => starts_class(c),
            None => false,
        }
    }

    /// `Expr := Branch ('|' Branch)*`
    pub fn parse_expr(&mut self, quoted: bool) -> Result<Nfa, ExprError> {
        let mut nfa = self.parse_branch(quoted)?;
        while self.peek() == Some(b'|') {
            self.pos += 1;
            let branch = self.parse_branch(quoted)?;
            nfa = Nfa::union(nfa, branch);
        }
        Ok(nfa)
    }

    /// `Branch := Factor ('&' Factor)*`
    fn parse_branch(&mut self, quoted: bool) -> Result<Nfa, ExprError> {
        let first = self.parse_factor(quoted)?;
        if self.peek() != Some(b'&') {
            return Ok(first);
        }
        let mut dfas = vec![determinize(&first, self.limits, self.pos)?];
        while self.peek() == Some(b'&') {
            self.pos += 1;
            let next = self.parse_factor(quoted)?;
            dfas.push(determinize(&next, self.limits, self.pos)?);
        }
        // Intersect pairwise, smallest first, to keep intermediates small.
        dfas.sort_by_key(|d| d.num_states());
        let mut acc = dfas.remove(0);
        for d in dfas {
            acc = match Dfa::intersect_limited(&acc, &d, self.limits.max_states) {
                Some(dfa) => dfa.minimized(),
                None => return Err(ExprError::too_complex(self.pos)),
            };
            if acc.is_empty() {
                break;
            }
        }
        Ok(acc.to_nfa())
    }

    /// `Factor := Piece*`
    fn parse_factor(&mut self, quoted: bool) -> Result<Nfa, ExprError> {
        // Start from the first piece itself (not epsilon . piece) so a lone
        // piece that is already a minimal DFA keeps that property.
        let mut nfa: Option<Nfa> = None;
        while self.starts_atom(quoted) {
            let piece = self.parse_piece(quoted)?;
            nfa = Some(match nfa {
                None => piece,
                Some(prev) => Nfa::concat(prev, piece),
            });
        }
        Ok(nfa.unwrap_or_else(Nfa::epsilon))
    }

    /// `Piece := Atom Quantifier?`
    pub fn parse_piece(&mut self, quoted: bool) -> Result<Nfa, ExprError> {
        let atom = self.parse_atom(quoted)?;
        let (min, max): (usize, Option<usize>) = match self.peek() {
            Some(b'*') => {
                self.pos += 1;
                (0, None)
            }
            Some(b'+') => {
                self.pos += 1;
                (1, None)
            }
            Some(b'?') => {
                self.pos += 1;
                (0, Some(1))
            }
            Some(b'{') => {
                let brace = self.pos;
                self.pos += 1;
                let min = self.parse_number()?;
                let max = if self.peek() == Some(b',') {
                    self.pos += 1;
                    if self.peek() == Some(b'}') {
                        None
                    } else {
                        Some(self.parse_number()?)
                    }
                } else {
                    Some(min)
                };
                if self.peek() != Some(b'}') {
                    return Err(self.error("expected '}' to close repetition count"));
                }
                self.pos += 1;
                if let Some(max) = max {
                    if max < min {
                        return Err(ExprError::new("repetition maximum is less than minimum", brace));
                    }
                    if max > 255 {
                        return Err(ExprError::new("repetition count too large (maximum 255)", brace));
                    }
                }
                (min, max)
            }
            _ => (1, Some(1)),
        };
        if (min, max) == (1, Some(1)) {
            return Ok(atom);
        }
        Ok(Nfa::repeat(atom, min, max))
    }

    fn parse_number(&mut self) -> Result<usize, ExprError> {
        let mut value: usize = 0;
        while let Some(c @ b'0'..=b'9') = self.peek() {
            value = value
                .checked_mul(10)
                .and_then(|v| v.checked_add((c - b'0') as usize))
                .ok_or_else(|| self.error("number too large"))?;
            self.pos += 1;
        }
        Ok(value)
    }

    /// `Atom := '"' Expr '"' | '(' Expr ')' | '<' Anagram '>' | '[' ... ']' | Class`
    fn parse_atom(&mut self, quoted: bool) -> Result<Nfa, ExprError> {
        match self.peek() {
            Some(b'"') if !quoted => {
                self.pos += 1;
                let inner = self.parse_expr(true)?;
                if self.peek() != Some(b'"') {
                    return Err(self.error("expected closing '\"'"));
                }
                self.pos += 1;
                Ok(inner)
            }
            Some(b'(') => {
                self.pos += 1;
                let inner = self.parse_expr(quoted)?;
                if self.peek() != Some(b')') {
                    return Err(self.error("expected closing ')'"));
                }
                self.pos += 1;
                Ok(inner)
            }
            Some(b'<') => {
                self.pos += 1;
                let dfa = self.parse_anagram(quoted)?;
                if self.peek() != Some(b'>') {
                    return Err(self.error("expected closing '>'"));
                }
                self.pos += 1;
                Ok(dfa.to_nfa())
            }
            Some(b'[') => {
                self.pos += 1;
                let (syms, negate) = self.parse_bracket()?;
                let syms = if negate {
                    let all = parse_char_class(b'.').unwrap().syms;
                    all.into_iter().filter(|s| !syms.contains(s)).collect()
                } else {
                    syms
                };
                Ok(Self::class_nfa(&CharClass { syms, epsilon: false }, quoted))
            }
            Some(c) => match parse_char_class(c) {
                Some(class) => {
                    self.pos += 1;
                    Ok(Self::class_nfa(&class, quoted))
                }
                None => Err(self.error(format!("unexpected '{}'", c as char))),
            },
            None => Err(self.error("unexpected end of expression")),
        }
    }

    /// Parse the inside of `[...]` (after the `[`), consuming the `]`.
    fn parse_bracket(&mut self) -> Result<(Vec<Sym>, bool), ExprError> {
        let mut negate = false;
        if self.peek() == Some(b'^') {
            negate = true;
            self.pos += 1;
        }
        let mut syms: Vec<Sym> = Vec::new();
        let mut last_literal: Option<u8> = None;
        loop {
            match self.peek() {
                None => return Err(self.error("expected closing ']'")),
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                Some(b'-') => {
                    let first = match last_literal {
                        Some(f) => f,
                        None => return Err(self.error("range must start with a letter, digit or space")),
                    };
                    let last = match self.src.get(self.pos + 1) {
                        Some(&l) if l != b']' => l,
                        _ => return Err(self.error("range is missing its end")),
                    };
                    for c in (first + 1)..=last {
                        if !is_literal(c) {
                            return Err(self.error(format!("range includes invalid character '{}'", c as char)));
                        }
                        syms.push(sym_of(c).unwrap());
                    }
                    self.pos += 2;
                    last_literal = None;
                }
                Some(c) => match parse_char_class(c) {
                    Some(class) => {
                        syms.extend(class.syms);
                        last_literal = if is_literal(c) { Some(c) } else { None };
                        self.pos += 1;
                    }
                    None => return Err(self.error(format!("unexpected '{}' in character set", c as char))),
                },
            }
        }
        Ok((syms, negate))
    }

    /// Build the NFA for a character class atom. Outside quotes, any number
    /// of spaces may surround the character.
    fn class_nfa(class: &CharClass, quoted: bool) -> Nfa {
        let mut nfa = Nfa::new();
        let start = nfa.add_state(false);
        let end = nfa.add_state(true);
        let mut seen = [false; ALPHABET];
        for &s in &class.syms {
            if !seen[s as usize] {
                seen[s as usize] = true;
                nfa.add_transition(start, s, end);
            }
        }
        if class.epsilon {
            nfa.add_epsilon(start, end);
        }
        if !quoted {
            nfa.add_transition(start, SPACE, start);
            nfa.add_transition(end, SPACE, end);
        }
        nfa
    }

    /// Parse the pieces of an anagram (after the `<`), stopping at `>`.
    fn parse_anagram(&mut self, quoted: bool) -> Result<Dfa, ExprError> {
        let start = self.pos;
        let mut parts = Vec::new();
        loop {
            match self.peek() {
                Some(b'>') => break,
                None => return Err(self.error("expected closing '>'")),
                _ => parts.push(self.parse_piece(quoted)?),
            }
        }
        build_anagram(parts, self.limits, start)
    }
}
