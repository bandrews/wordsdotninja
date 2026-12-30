//! TEA pattern syntax.
//!
//! TEA is the pattern language of Ross Beresford's *TEA Crossword Helper*
//! (Crossword Man). This module runs TEA patterns against the same indexes
//! as the Nutrimatic language in [`crate::expr`]. `docs/tea-syntax.md` is
//! the user-level description, including what can't be reproduced.
//!
//! ```text
//! Or      := And ('|' And)*
//! And     := Unary ('&' Unary)*
//! Unary   := '!'* Pattern
//! Pattern := Item+                  template: letters in this order
//!          | ';' Item+              anagram: letters in any order
//!          | Item+ ';' Item+        template filled from the anagram's letters
//! Item    := a-z                    that letter
//!          | '.' | '?'              any letter
//!          | '*'                    any number of letters
//!          | '[' '^'? letters ']'   choice list
//!          | 0-9                    letter variable
//!          | '@' | '#'              macro (by default a vowel, a consonant)
//!          | '(' Or ')'             subpattern
//!          | punctuation            makes the template's punctuation exact
//! ```
//!
//! Differences from the Nutrimatic language that shape the implementation:
//! only dictionary entries are found (no phrases assembled across entries),
//! every entry consists of letters and spaces (digits are variables), and
//! patterns can be negated.

mod compile;
mod filter;
mod parse;
mod pool;

use std::fmt;

use crate::expr::{ExprError, Limits};

pub use compile::Compiled;
pub use filter::VarFilter;

use parse::{Expr, Item, Pattern, Punctuation};

/// The most a macro may expand to, in bytes.
const MAX_MACRO: usize = 200;

/// Largest automaton a pattern may need. An anagram needs a state for
/// every combination of its different letters, so this allows 18 of them.
/// Compiling happens before a search's own limits apply, and anything bigger
/// would take many seconds and over a gigabyte.
const MAX_STATES: usize = 300_000;

/// Settings from TEA's own options dialog and search window.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TeaOptions {
    /// What `@` expands to.
    pub macro_at: String,
    /// What `#` expands to.
    pub macro_hash: String,
    /// Must different letter variables be different letters?
    pub exclusive: bool,
    /// Fewest and most letters in an answer.
    pub min_length: Option<usize>,
    pub max_length: Option<usize>,
    /// Include answers of more than one word?
    pub phrases: bool,
}

impl Default for TeaOptions {
    fn default() -> TeaOptions {
        TeaOptions {
            macro_at: "[aeiou]".into(),
            macro_hash: "[^aeiou]".into(),
            exclusive: true,
            min_length: None,
            max_length: None,
            phrases: true,
        }
    }
}

/// Why a TEA pattern can't be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeaError {
    pub message: String,
    /// The character of the pattern the problem was found at, counted from
    /// 0, unless it concerns the pattern as a whole.
    pub position: Option<usize>,
}

impl TeaError {
    fn general(message: impl Into<String>) -> TeaError {
        TeaError { message: message.into(), position: None }
    }
}

impl fmt::Display for TeaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)?;
        match self.position {
            Some(p) => write!(f, " (at character {})", p + 1),
            None => Ok(()),
        }
    }
}

impl std::error::Error for TeaError {}

/// A TEA pattern ready to search with.
pub struct TeaQuery {
    pub compiled: Compiled,
    /// Things the user should know about how the pattern was interpreted.
    pub notes: Vec<String>,
    pub balance: Option<Balance>,
}

/// Compile a TEA pattern. `filter_memory` bounds the memory that tracking
/// letter variables may take during the search, in bytes.
pub fn compile_tea(
    pattern: &str,
    options: &TeaOptions,
    limits: &Limits,
    filter_memory: usize,
) -> Result<TeaQuery, TeaError> {
    if options.macro_at.len() > MAX_MACRO || options.macro_hash.len() > MAX_MACRO {
        return Err(TeaError::general(format!("macro too long (maximum {} characters)", MAX_MACRO)));
    }
    let max = options.max_length.unwrap_or(usize::MAX);
    if max > 255 && options.max_length.is_some() || options.min_length.unwrap_or(0) > max.min(255) {
        return Err(TeaError::general("the shortest length must not be more than the longest (maximum 255)"));
    }
    let (expr, punctuation) = parse::parse(pattern, &options.macro_at, &options.macro_hash)
        .map_err(|e| TeaError { message: e.message, position: Some(e.position) })?;
    // The compiler works on the syntax tree and has no positions to report.
    let limits = Limits { max_states: limits.max_states.min(MAX_STATES) };
    let compiled = compile::Compiler { limits: &limits, options, filter_memory }
        .compile(&expr)
        .map_err(|e: ExprError| TeaError::general(e.message))?;
    Ok(TeaQuery { compiled, notes: notes(punctuation), balance: Balance::of(&expr) })
}

fn notes(punctuation: Punctuation) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some(mark) = punctuation.mark {
        notes.push(format!(
            "The dictionary doesn't record which punctuation was used, so '{}' matches any break between words.",
            mark
        ));
    }
    if punctuation.apostrophe {
        notes.push(
            "The dictionary has no apostrophes (don't is stored as dont), so ' is skipped rather than checked.".into(),
        );
    }
    notes
}

/// Works out TEA's "anagram balance": the letters an answer needed beyond
/// those given in the anagram, and those given that it did not use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Balance {
    given: [i32; 26],
}

impl Balance {
    /// The balance for the first anagram every answer has to match, if it
    /// makes sense: there's no telling which letters are given if some are
    /// variables or depend on logic inside a subpattern.
    fn of(expr: &Expr) -> Option<Balance> {
        match expr {
            Expr::Pattern(p) => {
                let mut given = [0; 26];
                count_given(p.anagram.as_ref()?, &mut given)?;
                Some(Balance { given }).filter(|b| b.given != [0; 26])
            }
            Expr::And(es) => es.iter().find_map(Balance::of),
            Expr::Not(_) | Expr::Or(_) => None,
        }
    }

    /// The balance of one answer, like `+QS` or `-B`, if it isn't even.
    pub fn describe(&self, answer: &str) -> Option<String> {
        let mut diff = self.given.map(|n| -n);
        answer.bytes().filter(u8::is_ascii_lowercase).for_each(|b| diff[(b - b'a') as usize] += 1);
        let side = |sign: i32| -> String {
            let letters: String = ('A'..='Z')
                .zip(diff)
                .map(|(letter, n)| letter.to_string().repeat((n * sign).max(0) as usize))
                .collect();
            match (letters.is_empty(), sign) {
                (true, _) => letters,
                (_, 1) => format!("+{}", letters),
                _ => format!("-{}", letters),
            }
        };
        let parts: Vec<String> = [side(1), side(-1)].into_iter().filter(|s| !s.is_empty()).collect();
        Some(parts.join(" ")).filter(|s| !s.is_empty())
    }
}

/// Count the letters that are spelled out in `items`.
fn count_given(items: &[Item], given: &mut [i32; 26]) -> Option<()> {
    for item in items {
        match item {
            Item::Letters(set) if set.count_ones() == 1 => given[set.trailing_zeros() as usize] += 1,
            Item::Letters(_) | Item::Wild | Item::Break | Item::Apostrophe => {}
            Item::Var(_) => return None,
            Item::Group(e) => match e.as_ref() {
                Expr::Pattern(Pattern { template: Some(items), anagram: None })
                | Expr::Pattern(Pattern { template: None, anagram: Some(items) }) => count_given(items, given)?,
                _ => return None,
            },
        }
    }
    Some(())
}

#[cfg(test)]
mod tests;
