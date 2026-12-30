//! Parser for TEA patterns: text to syntax tree.

use crate::expr::ExprError;

/// Longest pattern accepted, counted after macros are expanded.
const MAX_EXPANDED: usize = 1000;
/// Deepest nesting of parentheses accepted.
const MAX_DEPTH: usize = 32;

/// A set of letters, bit 0 = `a` .. bit 25 = `z`.
pub type LetterSet = u32;
pub const ANY_LETTER: LetterSet = (1 << 26) - 1;

/// One element of a template or of an anagram.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    /// Exactly one letter from the set.
    Letters(LetterSet),
    /// A letter variable, `0`-`9`.
    Var(u8),
    /// `*`: any number of letters.
    Wild,
    /// A word break (a space, hyphen or other punctuation mark).
    Break,
    /// An apostrophe. The indexes drop these, so it matches nothing, but it
    /// still switches its pattern to exact punctuation.
    Apostrophe,
    /// A parenthesised subpattern.
    Group(Box<Expr>),
}

/// A template, an anagram, or a template constrained by an anagram.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Pattern {
    pub template: Option<Vec<Item>>,
    pub anagram: Option<Vec<Item>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expr {
    Pattern(Pattern),
    Not(Box<Expr>),
    And(Vec<Expr>),
    Or(Vec<Expr>),
}

impl Item {
    /// Does `test` hold for this item, or for any inside it?
    pub fn any(&self, test: &dyn Fn(&Item) -> bool) -> bool {
        test(self) || matches!(self, Item::Group(e) if e.any(test))
    }
}

impl Pattern {
    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.template.iter().chain(self.anagram.iter()).flatten()
    }
}

impl Expr {
    /// Does `test` hold for any item, at any depth?
    pub fn any(&self, test: &dyn Fn(&Item) -> bool) -> bool {
        match self {
            Expr::Pattern(p) => p.items().any(|i| i.any(test)),
            Expr::Not(e) => e.any(test),
            Expr::And(es) | Expr::Or(es) => es.iter().any(|e| e.any(test)),
        }
    }

    pub fn has_vars(&self) -> bool {
        self.any(&|i| matches!(i, Item::Var(_)))
    }
}

/// Which punctuation a pattern asked for, so the caller can explain how the
/// index stores it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Punctuation {
    pub apostrophe: bool,
    /// The first mark other than a space or apostrophe (e.g. `-`).
    pub mark: Option<char>,
}

/// Parse a pattern, replacing `@` and `#` with the given macro texts.
pub fn parse(src: &str, macro_at: &str, macro_hash: &str) -> Result<(Expr, Punctuation), ExprError> {
    let chars = expand_macros(src, macro_at, macro_hash)?;
    let mut parser = Parser { chars, pos: 0, end: src.chars().count(), depth: 0, punctuation: Punctuation::default() };
    let expr = parser.parse_or(false)?;
    match parser.peek() {
        None => Ok((expr, parser.punctuation)),
        Some(c) => Err(parser.error(format!("unexpected '{}'", c))),
    }
}

/// Replace macros and normalise look-alike characters. Each character keeps
/// the position it came from, for error messages.
fn expand_macros(src: &str, at: &str, hash: &str) -> Result<Vec<(char, usize)>, ExprError> {
    let mut out: Vec<(char, usize)> = Vec::new();
    for (pos, c) in src.chars().enumerate() {
        let text = match c {
            '@' => at,
            '#' => hash,
            _ => {
                push_normalised(c, pos, &mut out);
                continue;
            }
        };
        if text.contains(['@', '#']) {
            return Err(ExprError::new(format!("the expansion of '{}' can't itself use '@' or '#'", c), pos));
        }
        text.chars().for_each(|m| push_normalised(m, pos, &mut out));
        if out.len() > MAX_EXPANDED {
            break;
        }
    }
    if out.len() > MAX_EXPANDED {
        return Err(ExprError::new(format!("pattern too long (maximum {} characters)", MAX_EXPANDED), 0));
    }
    Ok(out)
}

/// Undo what phone keyboards and word processors do to typed punctuation.
fn push_normalised(c: char, pos: usize, out: &mut Vec<(char, usize)>) {
    match c {
        '\u{2026}' => out.extend([('.', pos); 3]),
        '\u{2018}' | '\u{2019}' => out.push(('\'', pos)),
        '\u{2010}'..='\u{2015}' => out.push(('-', pos)),
        c if c.is_whitespace() => out.push((' ', pos)),
        c => out.push((c.to_ascii_lowercase(), pos)),
    }
}

struct Parser {
    chars: Vec<(char, usize)>,
    pos: usize,
    /// Position reported for errors at the end of the input.
    end: usize,
    depth: usize,
    punctuation: Punctuation,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).map(|&(c, _)| c)
    }

    fn source_pos(&self) -> usize {
        self.chars.get(self.pos).map_or(self.end, |&(_, p)| p)
    }

    fn error(&self, message: impl Into<String>) -> ExprError {
        ExprError::new(message, self.source_pos())
    }

    fn skip_spaces(&mut self) {
        while self.peek() == Some(' ') {
            self.pos += 1;
        }
    }

    fn eat(&mut self, c: char) -> bool {
        let found = self.peek() == Some(c);
        self.pos += found as usize;
        found
    }

    /// `Or := And ('|' And)*`. `loose` is set inside an anagram, where
    /// punctuation is ignored.
    fn parse_or(&mut self, loose: bool) -> Result<Expr, ExprError> {
        let mut terms = vec![self.parse_and(loose)?];
        while self.eat('|') {
            terms.push(self.parse_and(loose)?);
        }
        Ok(if terms.len() == 1 { terms.remove(0) } else { Expr::Or(terms) })
    }

    /// `And := Unary ('&' Unary)*`
    fn parse_and(&mut self, loose: bool) -> Result<Expr, ExprError> {
        let mut terms = vec![self.parse_unary(loose)?];
        while self.eat('&') {
            terms.push(self.parse_unary(loose)?);
        }
        Ok(if terms.len() == 1 { terms.remove(0) } else { Expr::And(terms) })
    }

    /// `Unary := '!'* Pattern`
    fn parse_unary(&mut self, loose: bool) -> Result<Expr, ExprError> {
        let mut negate = false;
        self.skip_spaces();
        while self.eat('!') {
            negate = !negate;
            self.skip_spaces();
        }
        let pattern = self.parse_pattern(loose)?;
        Ok(if negate { Expr::Not(Box::new(pattern)) } else { pattern })
    }

    /// `Pattern := Item+ | ';' Item+ | Item+ ';' Item+`
    fn parse_pattern(&mut self, loose: bool) -> Result<Expr, ExprError> {
        let mut template = self.parse_items(loose)?;
        let anagram = if self.peek() == Some(';') {
            self.pos += 1;
            let items = self.parse_items(true)?;
            if items.is_empty() {
                return Err(self.error("expected letters to rearrange after ';'"));
            }
            if self.peek() == Some(';') {
                return Err(self.error("a pattern can only have one ';' (join patterns with '&')"));
            }
            Some(items)
        } else {
            None
        };
        if template.is_empty() && anagram.is_none() {
            return Err(self.error(match self.peek() {
                None => "expected a pattern".to_string(),
                Some(c) => format!("expected a pattern before '{}'", c),
            }));
        }
        // A pattern that is nothing but a group is that group's expression.
        if anagram.is_none() && matches!(template[..], [Item::Group(_)]) {
            if let Some(Item::Group(inner)) = template.pop() {
                return Ok(*inner);
            }
        }
        Ok(Expr::Pattern(Pattern { template: Some(template).filter(|t| !t.is_empty()), anagram }))
    }

    /// Items up to the next operator, `;` or `)`.
    fn parse_items(&mut self, loose: bool) -> Result<Vec<Item>, ExprError> {
        let mut items: Vec<Item> = Vec::new();
        // Is the last `Break` nothing but spaces?
        let mut blank = false;
        self.skip_spaces();
        while let Some(c) = self.peek() {
            let item = match c {
                '&' | '|' | ')' | ';' => break,
                'a'..='z' => Item::Letters(letter(c)),
                '.' | '?' => Item::Letters(ANY_LETTER),
                '0'..='9' => Item::Var(c as u8 - b'0'),
                '*' => Item::Wild,
                '[' => Item::Letters(self.parse_choice_list()?),
                '(' => Item::Group(Box::new(self.parse_group(loose)?)),
                ' ' => Item::Break,
                '\'' => {
                    self.punctuation.apostrophe |= !loose;
                    Item::Apostrophe
                }
                '-' | ',' | ':' | '/' => {
                    if !loose {
                        self.punctuation.mark.get_or_insert(c);
                    }
                    Item::Break
                }
                _ => return Err(self.error(explain_unexpected(c))),
            };
            // parse_choice_list and parse_group have consumed their input.
            if !matches!(c, '[' | '(') {
                self.pos += 1;
            }
            if item == Item::Break {
                blank = c == ' ' && (blank || items.last() != Some(&Item::Break));
            }
            match item {
                Item::Break | Item::Apostrophe if loose => {}
                // Runs of `*` or of punctuation count once.
                Item::Wild | Item::Break if items.last() == Some(&item) => {}
                item => items.push(item),
            }
        }
        // Spaces around a pattern are not significant. Other punctuation is,
        // except at the edge of the whole pattern, where the index has none.
        if items.last() == Some(&Item::Break) && (blank || self.depth == 0) {
            items.pop();
        }
        if items.first() == Some(&Item::Break) && self.depth == 0 {
            items.remove(0);
        }
        Ok(items)
    }

    /// `'(' Or ')'`
    fn parse_group(&mut self, loose: bool) -> Result<Expr, ExprError> {
        let open = self.source_pos();
        self.pos += 1;
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.error("too many nested parentheses"));
        }
        let inner = self.parse_or(loose)?;
        self.depth -= 1;
        if !self.eat(')') {
            return Err(match self.peek() {
                None => ExprError::new("this '(' is never closed", open),
                Some(c) => self.error(format!("unexpected '{}'", c)),
            });
        }
        Ok(inner)
    }

    /// `'[' '^'? (letter | letter '-' letter | choice-list)+ ']'`. A nested
    /// list is allowed so that macros can be used inside one: `[@y]`.
    fn parse_choice_list(&mut self) -> Result<LetterSet, ExprError> {
        let open = self.source_pos();
        self.pos += 1;
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.error("too many nested choice lists"));
        }
        let negate = self.eat('^');
        let mut set: LetterSet = 0;
        loop {
            match self.peek() {
                None => return Err(ExprError::new("this '[' is never closed", open)),
                Some(']') => break,
                Some('[') => {
                    set |= self.parse_choice_list()?;
                    continue;
                }
                Some(' ') => {}
                Some(first @ 'a'..='z') => {
                    set |= letter(first);
                    let next = |n: usize| self.chars.get(self.pos + n).map(|&(c, _)| c);
                    if let (Some('-'), Some(last @ 'a'..='z')) = (next(1), next(2)) {
                        if last < first {
                            return Err(self.error(format!("'{}-{}' is backwards", first, last)));
                        }
                        (first..=last).for_each(|c| set |= letter(c));
                        self.pos += 2;
                    }
                }
                Some('0'..='9') => return Err(self.error("letter variables can't be used inside a choice list")),
                Some(c) => return Err(self.error(format!("a choice list can only contain letters, not '{}'", c))),
            }
            self.pos += 1;
        }
        if set == 0 {
            return Err(self.error("this choice list has no letters in it"));
        }
        self.pos += 1;
        self.depth -= 1;
        let set = if negate { ANY_LETTER & !set } else { set };
        if set == 0 {
            return Err(ExprError::new("this choice list rules out every letter", open));
        }
        Ok(set)
    }
}

fn letter(c: char) -> LetterSet {
    1 << (c as u8 - b'a')
}

fn explain_unexpected(c: char) -> String {
    match c {
        '!' => "'!' must come at the start of a pattern".into(),
        ']' => "']' without a matching '['".into(),
        '<' | '>' => format!("'{}' isn't TEA syntax: for an anagram, put ';' before the letters", c),
        '"' | '\u{201c}' | '\u{201d}' => format!("'{}' isn't TEA syntax: a template with spaces is already exact", c),
        '_' => "'_' isn't TEA syntax: use '.' for any letter".into(),
        '+' | '{' | '}' => format!("'{}' isn't TEA syntax: use '.' for each letter, or '*' for any number", c),
        '^' => "'^' only has a meaning at the start of a choice list, like [^aeiou]".into(),
        c if c.is_alphabetic() => format!("'{}' isn't in the dictionary: use the plain letters a-z", c),
        c => format!("'{}' isn't TEA syntax", c),
    }
}
