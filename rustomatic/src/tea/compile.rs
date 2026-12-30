//! Compiles TEA syntax trees.
//!
//! Everything without letter variables becomes one DFA. Inside this module
//! automata are "dry" until the last moment: they are built over letters
//! only, and spaces are added when a whole pattern is complete, because
//! whether spaces matter depends on whether the pattern contains any
//! punctuation. TEA has no digits in its alphabet, so the digit symbols are
//! free to stand for letter variables.

use crate::automata::{Dfa, Nfa, Sym, ALPHABET, DEAD, SPACE};
use crate::expr::{determinize, ExprError, Limits};

use super::filter::{Leaf, Node, VarFilter};
use super::parse::{Expr, Item, LetterSet, Pattern, ANY_LETTER};
use super::pool::{build_piece_pool, build_pool, PoolMode};
use super::TeaOptions;

/// Symbols 0-9 are digits (used for variables), 10-35 are letters.
pub const FIRST_LETTER: usize = 10;
/// Cap on the automaton that approximates patterns with variables. It only
/// speeds the search up, so it is dropped rather than allowed to grow.
const MAX_OUTLINE_STATES: usize = 20_000;

/// A compiled query: a plain DFA when there are no letter variables.
pub enum Compiled {
    Dfa(Dfa),
    Vars(Box<VarFilter>),
}

/// A dry automaton, and whether punctuation in it is exact.
struct Dry {
    dfa: Dfa,
    punctuated: bool,
}

fn letter_mask(set: LetterSet) -> u64 {
    (set as u64) << FIRST_LETTER
}

fn symbols(mask: u64) -> Nfa {
    let syms: Vec<Sym> = (0..ALPHABET as Sym).filter(|s| mask >> s & 1 == 1).collect();
    Nfa::symbol_set(&syms)
}

fn any_letters() -> Nfa {
    Nfa::star(symbols(letter_mask(ANY_LETTER)))
}

fn any_letters_and_spaces() -> Nfa {
    Nfa::star(symbols(letter_mask(ANY_LETTER) | 1 << SPACE))
}

fn is_punctuation(item: &Item) -> bool {
    matches!(item, Item::Break | Item::Apostrophe)
}

pub struct Compiler<'a> {
    pub limits: &'a Limits,
    pub options: &'a TeaOptions,
    /// Memory the letter-variable filter may use, in bytes.
    pub filter_memory: usize,
}

impl Compiler<'_> {
    pub fn compile(&self, expr: &Expr) -> Result<Compiled, ExprError> {
        let mut leaves = Vec::new();
        let tree = self.build_tree(expr, &mut leaves)?;
        if let Node::Dfa(dfa) = tree {
            return Ok(Compiled::Dfa(self.restrict(dfa)?));
        }
        let outline = match self.outline(&tree, &leaves)? {
            Some(outline) => self.restrict(outline)?,
            None => self.entries()?,
        };
        let filter = VarFilter::new(&outline, tree, leaves, self.options.exclusive, self.filter_memory);
        Ok(Compiled::Vars(Box::new(filter)))
    }

    fn det(&self, nfa: &Nfa) -> Result<Dfa, ExprError> {
        determinize(nfa, self.limits, 0)
    }

    fn intersect(&self, a: &Dfa, b: &Dfa) -> Result<Dfa, ExprError> {
        let both = Dfa::intersect_limited(a, b, self.limits.max_states).ok_or_else(|| ExprError::too_complex(0))?;
        Ok(both.minimized())
    }

    /// Apply the options that limit which entries are found.
    fn restrict(&self, dfa: Dfa) -> Result<Dfa, ExprError> {
        if self.options.phrases && self.options.min_length.is_none() && self.options.max_length.is_none() {
            return Ok(dfa);
        }
        self.intersect(&dfa, &self.entries()?)
    }

    /// Every dictionary entry the options allow, with its trailing space:
    /// letters (and spaces, if phrases are wanted) within the length limits.
    fn entries(&self) -> Result<Dfa, ExprError> {
        let letter = symbols(letter_mask(ANY_LETTER));
        let min = self.options.min_length.unwrap_or(1).max(1);
        let letters = self.det(&Nfa::repeat(letter, min, self.options.max_length))?;
        let entry = if self.options.phrases { with_free_spaces(&letters) } else { letters };
        self.det(&Nfa::concat(entry.to_nfa(), Nfa::symbol_set(&[SPACE])))
    }

    /// The strings of `dry` as they appear in the index: with a trailing
    /// space, and with spaces anywhere unless punctuation is exact.
    fn finish(&self, dry: &Dfa, punctuated: bool) -> Result<Dfa, ExprError> {
        if punctuated {
            return self.det(&Nfa::concat(dry.to_nfa(), Nfa::symbol_set(&[SPACE])));
        }
        if dry.is_empty() {
            return Ok(Dfa::empty());
        }
        // Spaces loop on every state, except that from an accepting one they
        // lead to a copy of it, and only those copies accept. If `dry` is
        // minimal (as everything built here is) then so is the result.
        let n = dry.num_states();
        let mut next = with_free_spaces(dry).transition_table().to_vec();
        let mut accepting = vec![false; n];
        for state in (0..n).filter(|&s| dry.is_accepting(s as u32)) {
            let copy = accepting.len() as u32;
            next[state * ALPHABET + SPACE as usize] = copy;
            next.extend_from_within(state * ALPHABET..(state + 1) * ALPHABET);
            accepting.push(true);
        }
        Ok(Dfa::from_table(dry.start(), accepting, next))
    }

    /// Compile the part of an expression outside any subpattern. Operators
    /// over variable-free patterns are carried out on automata at once; the
    /// rest is left for the filter to evaluate.
    fn build_tree(&self, expr: &Expr, leaves: &mut Vec<Leaf>) -> Result<Node, ExprError> {
        match expr {
            Expr::Pattern(p) if expr.has_vars() => {
                leaves.push(self.build_leaf(p)?);
                Ok(Node::Leaf(leaves.len() - 1))
            }
            Expr::Pattern(p) => {
                let dry = self.pattern(p)?;
                Ok(Node::Dfa(self.finish(&dry.dfa, dry.punctuated)?))
            }
            Expr::Not(e) => Ok(match self.build_tree(e, leaves)? {
                Node::Dfa(dfa) => {
                    let everything = Nfa::concat(any_letters_and_spaces(), Nfa::symbol_set(&[SPACE]));
                    Node::Dfa(self.subtract(&everything, &dfa)?)
                }
                node => Node::Not(Box::new(node)),
            }),
            Expr::And(es) | Expr::Or(es) => {
                let is_and = matches!(expr, Expr::And(_));
                let mut nodes: Vec<Node> = Vec::new();
                let mut merged: Option<Dfa> = None;
                for e in es {
                    match self.build_tree(e, leaves)? {
                        Node::Dfa(dfa) => {
                            merged = Some(match merged {
                                None => dfa,
                                Some(m) if is_and => self.intersect(&m, &dfa)?,
                                Some(m) => self.det(&Nfa::union(m.to_nfa(), dfa.to_nfa()))?,
                            })
                        }
                        node => nodes.push(node),
                    }
                }
                nodes.extend(merged.map(Node::Dfa));
                Ok(match nodes.len() {
                    1 => nodes.remove(0),
                    _ if is_and => Node::And(nodes),
                    _ => Node::Or(nodes),
                })
            }
        }
    }

    /// The strings of `all` that are not in `dfa`.
    fn subtract(&self, all: &Nfa, dfa: &Dfa) -> Result<Dfa, ExprError> {
        self.intersect(&self.det(all)?, &complement(dfa))
    }

    /// A pattern with letter variables: its template and anagram stay
    /// separate because they have to agree on what each variable stands for.
    fn build_leaf(&self, p: &Pattern) -> Result<Leaf, ExprError> {
        let mut parts = Vec::new();
        if let Some(items) = &p.template {
            let punctuated = items.iter().any(|i| i.any(&is_punctuation));
            parts.push(self.finish(&self.template(items)?, punctuated)?);
        }
        if let Some(items) = &p.anagram {
            parts.push(self.finish(&self.anagram(items, p.template.is_some())?, false)?);
        }
        Ok(Leaf { parts, after: interchangeable_vars(p) })
    }

    /// Compile a pattern (at any depth) without splitting it up.
    fn pattern(&self, p: &Pattern) -> Result<Dry, ExprError> {
        let punctuated = p.template.iter().flatten().any(|i| i.any(&is_punctuation));
        let dfa = match (&p.template, &p.anagram) {
            (Some(t), None) => self.template(t)?,
            (None, Some(a)) => self.anagram(a, false)?,
            (Some(t), Some(a)) => {
                let pool = with_free_spaces(&self.anagram(a, true)?);
                self.intersect(&self.template(t)?, &pool)?
            }
            (None, None) => Dfa::empty(),
        };
        Ok(Dry { dfa, punctuated })
    }

    fn template(&self, items: &[Item]) -> Result<Dfa, ExprError> {
        let mut nfa = Nfa::epsilon();
        for item in items {
            if let Some(piece) = self.item(item)? {
                nfa = Nfa::concat(nfa, piece);
            }
        }
        self.det(&nfa)
    }

    fn item(&self, item: &Item) -> Result<Option<Nfa>, ExprError> {
        Ok(Some(match item {
            Item::Letters(set) => symbols(letter_mask(*set)),
            Item::Var(v) => Nfa::symbol_set(&[*v]),
            Item::Wild => any_letters(),
            Item::Break => Nfa::symbol_set(&[SPACE]),
            Item::Apostrophe => return Ok(None),
            Item::Group(e) => self.group(e)?.dfa.to_nfa(),
        }))
    }

    /// Compile a subpattern.
    fn group(&self, expr: &Expr) -> Result<Dry, ExprError> {
        let vars = |what: &str| {
            ExprError::new(format!("letter variables can't be combined with {} inside parentheses", what), 0)
        };
        match expr {
            Expr::Pattern(p) => {
                if p.template.is_some() && p.anagram.is_some() && expr.has_vars() {
                    return Err(vars("';' after a template"));
                }
                self.pattern(p)
            }
            Expr::Not(e) => {
                if e.has_vars() {
                    return Err(vars("'!'"));
                }
                // Punctuation has to be asked for, so what a negated
                // subpattern does match is letters only.
                let dfa = self.subtract(&any_letters(), &self.group(e)?.dfa)?;
                Ok(Dry { dfa, punctuated: false })
            }
            Expr::Or(es) => {
                let mut nfa = Nfa::empty();
                for e in es {
                    nfa = Nfa::union(nfa, self.group(e)?.dfa.to_nfa());
                }
                Ok(Dry { dfa: self.det(&nfa)?, punctuated: expr.any(&is_punctuation) })
            }
            Expr::And(es) => {
                if expr.has_vars() {
                    return Err(vars("'&'"));
                }
                let mut dries = es.iter().map(|e| self.group(e)).collect::<Result<Vec<_>, _>>()?;
                let punctuated = dries.iter().any(|d| d.punctuated);
                if punctuated {
                    for d in dries.iter_mut().filter(|d| !d.punctuated) {
                        d.dfa = with_free_spaces(&d.dfa);
                    }
                }
                let mut dfa = dries.remove(0).dfa;
                for d in &dries {
                    dfa = self.intersect(&dfa, &d.dfa)?;
                }
                Ok(Dry { dfa, punctuated })
            }
        }
    }

    fn anagram(&self, items: &[Item], has_template: bool) -> Result<Dfa, ExprError> {
        let mode = if items.contains(&Item::Wild) {
            PoolMode::AtLeast
        } else if has_template {
            PoolMode::Rack
        } else {
            PoolMode::Exact
        };
        let mut masks: Vec<u64> = Vec::new();
        for item in items.iter().filter(|i| **i != Item::Wild) {
            match item {
                Item::Letters(set) => masks.push(letter_mask(*set)),
                Item::Var(v) => masks.push(1 << v),
                _ => {
                    let mut pieces = Vec::new();
                    for item in items.iter().filter(|i| **i != Item::Wild) {
                        pieces.extend(self.item(item)?);
                    }
                    return build_piece_pool(pieces, any_letters(), mode, self.limits);
                }
            }
        }
        build_pool(&masks, letter_mask(ANY_LETTER), mode, self.limits)
    }

    /// An automaton for (at least) everything the tree accepts, ignoring
    /// that variables have to be consistent. `None` means it is not worth
    /// having: it would be too big, or it would accept everything.
    fn outline(&self, node: &Node, leaves: &[Leaf]) -> Result<Option<Dfa>, ExprError> {
        Ok(match node {
            Node::Dfa(dfa) => Some(dfa.clone()),
            Node::Leaf(i) => {
                let mut acc: Option<Dfa> = None;
                for part in &leaves[*i].parts {
                    let Some(dfa) = Dfa::from_nfa_limited(&vars_as_letters(part), MAX_OUTLINE_STATES) else { continue };
                    let dfa = dfa.minimized();
                    acc = match acc {
                        None => Some(dfa),
                        Some(a) => Dfa::intersect_limited(&a, &dfa, MAX_OUTLINE_STATES).map(Dfa::minimized).or(Some(a)),
                    };
                }
                acc
            }
            Node::Not(_) => None,
            Node::And(nodes) => {
                let mut acc: Option<Dfa> = None;
                for n in nodes {
                    acc = match (acc, self.outline(n, leaves)?) {
                        (Some(a), Some(b)) => Some(self.intersect(&a, &b)?),
                        (a, b) => a.or(b),
                    };
                }
                acc
            }
            Node::Or(nodes) => {
                let mut nfa = Nfa::empty();
                for n in nodes {
                    match self.outline(n, leaves)? {
                        Some(dfa) => nfa = Nfa::union(nfa, dfa.to_nfa()),
                        None => return Ok(None),
                    }
                }
                Dfa::from_nfa_limited(&nfa, MAX_OUTLINE_STATES).map(Dfa::minimized)
            }
        })
    }
}

/// Allow any number of spaces anywhere. `dfa` must not use spaces.
fn with_free_spaces(dfa: &Dfa) -> Dfa {
    if dfa.is_empty() {
        return Dfa::empty();
    }
    let mut next = dfa.transition_table().to_vec();
    for state in 0..dfa.num_states() {
        debug_assert_eq!(next[state * ALPHABET + SPACE as usize], DEAD);
        next[state * ALPHABET + SPACE as usize] = state as u32;
    }
    Dfa::from_table(dfa.start(), dfa.accepting_table().to_vec(), next)
}

/// Every string over the whole alphabet that `dfa` does not accept.
fn complement(dfa: &Dfa) -> Dfa {
    let sink = dfa.num_states() as u32;
    let mut accepting: Vec<bool> = dfa.accepting_table().iter().map(|a| !a).collect();
    accepting.push(true);
    let mut next: Vec<u32> = dfa.transition_table().iter().map(|&t| if t == DEAD { sink } else { t }).collect();
    next.resize(next.len() + ALPHABET, sink);
    Dfa::from_table(if dfa.is_empty() { sink } else { dfa.start() }, accepting, next)
}

/// Let each letter variable be any letter, independently.
fn vars_as_letters(dfa: &Dfa) -> Nfa {
    let mut nfa = Nfa::new();
    for s in 0..dfa.num_states() as u32 {
        nfa.add_state(dfa.is_accepting(s));
    }
    for s in 0..dfa.num_states() as u32 {
        for sym in 0..ALPHABET {
            let to = dfa.step(s, sym as Sym);
            if to == DEAD {
                continue;
            }
            if sym < FIRST_LETTER {
                (FIRST_LETTER..FIRST_LETTER + 26).for_each(|l| nfa.add_transition(s, l as Sym, to));
            } else {
                nfa.add_transition(s, sym as Sym, to);
            }
        }
    }
    if dfa.num_states() > 0 {
        nfa.set_start(dfa.start());
    }
    nfa
}

/// Find variables that are interchangeable: they occur the same number of
/// times in the anagram and nowhere else (in `;1122` it makes no difference
/// which pair is called 1). For each variable this gives the one that must
/// be assigned before it, so that only one of the equivalent assignments is
/// explored. Without this `;1122334455` would track 5! of them.
fn interchangeable_vars(p: &Pattern) -> [Option<u8>; 10] {
    let mut fixed = [false; 10];
    let mut count = [0usize; 10];
    let pinned = p.template.iter().flatten().chain(p.anagram.iter().flatten().filter(|i| matches!(i, Item::Group(_))));
    for item in pinned {
        for v in 0..10u8 {
            fixed[v as usize] |= item.any(&|i| *i == Item::Var(v));
        }
    }
    for item in p.anagram.iter().flatten() {
        if let Item::Var(v) = item {
            count[*v as usize] += 1;
        }
    }
    let mut after = [None; 10];
    for v in 0..10 {
        if count[v] > 0 && !fixed[v] {
            after[v] = (0..v).rev().find(|&u| count[u] == count[v] && !fixed[u]).map(|u| u as u8);
        }
    }
    after
}
