//! The search filter for patterns with letter variables.
//!
//! "The same letter here and there" is not something a finite automaton of
//! reasonable size can express, so these patterns are determinized lazily:
//! a filter state is the set of ways the string so far can match, each with
//! the letters its variables have been given, and states are only created
//! when the search reaches them.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::automata::{Dfa, ALPHABET, DEAD, SPACE, SYM_TABLE};
use crate::search::{ExprFilter, SearchFilter};

use super::compile::FIRST_LETTER;

/// A pattern with letter variables. A string matches if some assignment of
/// letters to variables makes every part accept it.
pub struct Leaf {
    /// The template and/or the anagram. Digit symbols stand for variables.
    pub parts: Vec<Dfa>,
    /// See `interchangeable_vars`: a variable may only be assigned once the
    /// one named here has been.
    pub after: [Option<u8>; 10],
}

/// The part of an expression that could not be reduced to one automaton.
pub enum Node {
    Dfa(Dfa),
    Leaf(usize),
    Not(Box<Node>),
    And(Vec<Node>),
    Or(Vec<Node>),
}

/// What can still become of a string, given its prefix.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fate {
    /// No continuation matches.
    Never,
    /// Every continuation matches.
    Always,
    Open,
}

/// One way for a string to match a leaf so far.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
struct Config {
    /// State of each part (unused entries are 0).
    parts: [u32; 2],
    /// The letter given to each variable, 0 if none yet.
    vars: [u8; 10],
}

/// Interned sets of configurations of one leaf. Id 0 is the empty set.
struct LeafStates {
    ids: HashMap<Arc<[Config]>, u32>,
    sets: Vec<Arc<[Config]>>,
}

/// A filter state: the outline automaton's state, then one state per DFA or
/// leaf in the tree, in the order a depth-first walk meets them.
type State = Arc<[u32]>;

/// Bytes an interned value takes besides its contents: the reference
/// counts, a pointer in the list and an entry in the map.
const INTERNED: usize = 80;

struct Cache {
    leaves: Vec<LeafStates>,
    ids: HashMap<State, u32>,
    states: Vec<State>,
    /// Which row of `next` belongs to a state. Most states are never
    /// expanded, so rows are only added when a successor is asked for.
    rows: Vec<u32>,
    /// Successors by row and symbol: `UNKNOWN`, `DEAD` or a state id.
    next: Vec<u32>,
    accepting: Vec<bool>,
    memory: usize,
    exhausted: bool,
}

const UNKNOWN: u32 = u32::MAX - 1;

pub struct VarFilter {
    outline: ExprFilter,
    tree: Node,
    leaves: Vec<Leaf>,
    exclusive: bool,
    max_memory: usize,
    cache: Mutex<Cache>,
}

impl VarFilter {
    /// `outline` must accept everything the tree does. Unless `exclusive`
    /// is off, different variables stand for different letters.
    pub fn new(outline: &Dfa, tree: Node, leaves: Vec<Leaf>, exclusive: bool, max_memory: usize) -> VarFilter {
        let mut cache = Cache {
            leaves: Vec::new(),
            ids: HashMap::new(),
            states: Vec::new(),
            rows: Vec::new(),
            next: Vec::new(),
            accepting: Vec::new(),
            memory: 0,
            exhausted: false,
        };
        for leaf in &leaves {
            let mut states = LeafStates { ids: HashMap::new(), sets: Vec::new() };
            states.intern(Vec::new());
            let mut parts = [0; 2];
            for (slot, dfa) in parts.iter_mut().zip(&leaf.parts) {
                *slot = dfa.start();
            }
            if leaf.parts.iter().all(|p| !p.is_empty()) {
                states.intern(vec![Config { parts, vars: [0; 10] }]);
            }
            cache.leaves.push(states);
        }
        let outline = ExprFilter::new(outline);
        let mut start = vec![outline.start() as u32];
        start_states(&tree, &cache.leaves, &mut start);
        let filter = VarFilter { outline, tree, leaves, exclusive, max_memory, cache: Mutex::new(cache) };
        filter.intern(&mut filter.cache.lock().unwrap(), start);
        filter
    }

    fn intern(&self, cache: &mut Cache, state: Vec<u32>) -> u32 {
        if let Some(&id) = cache.ids.get(state.as_slice()) {
            return id;
        }
        let id = cache.states.len() as u32;
        let accepting = self.outline.is_accepting(state[0] as u64)
            && self.accepts(&self.tree, &cache.leaves, &mut state[1..].iter().copied());
        cache.accepting.push(accepting);
        cache.rows.push(UNKNOWN);
        cache.memory += state.len() * 4 + INTERNED;
        let state = State::from(state);
        cache.states.push(state.clone());
        cache.ids.insert(state, id);
        id
    }

    fn accepts(&self, node: &Node, leaves: &[LeafStates], states: &mut dyn Iterator<Item = u32>) -> bool {
        match node {
            Node::Dfa(dfa) => {
                let s = states.next().expect("one state per tree leaf");
                s != DEAD && dfa.is_accepting(s)
            }
            Node::Leaf(i) => {
                let s = states.next().expect("one state per tree leaf");
                let parts = &self.leaves[*i].parts;
                let matches = |c: &Config| parts.iter().zip(c.parts).all(|(dfa, s)| dfa.is_accepting(s));
                leaves[*i].sets[s as usize].iter().any(matches)
            }
            Node::Not(n) => !self.accepts(n, leaves, states),
            // No short-circuiting: every node has to consume its states.
            Node::And(ns) => ns.iter().filter(|n| !self.accepts(n, leaves, states)).count() == 0,
            Node::Or(ns) => ns.iter().filter(|n| self.accepts(n, leaves, states)).count() > 0,
        }
    }

    fn step(&self, cache: &mut Cache, from: u32, sym: u8) -> u32 {
        let Some(outline) =
            self.outline.transition(cache.states[from as usize][0] as u64, crate::automata::byte_of(sym))
        else {
            return DEAD;
        };
        if cache.memory > self.max_memory {
            cache.exhausted = true;
            return DEAD;
        }
        let old = cache.states[from as usize].clone();
        let mut new = vec![outline as u32];
        if self.step_tree(&self.tree, cache, &mut old[1..].iter().copied(), sym, &mut new) == Fate::Never {
            return DEAD;
        }
        self.intern(cache, new)
    }

    fn step_tree(
        &self,
        node: &Node,
        cache: &mut Cache,
        old: &mut dyn Iterator<Item = u32>,
        sym: u8,
        new: &mut Vec<u32>,
    ) -> Fate {
        match node {
            Node::Dfa(dfa) => {
                let s = old.next().expect("one state per tree leaf");
                let t = if s == DEAD { DEAD } else { dfa.step(s, sym) };
                new.push(t);
                if t == DEAD {
                    Fate::Never
                } else {
                    Fate::Open
                }
            }
            Node::Leaf(i) => {
                let s = old.next().expect("one state per tree leaf");
                let target = self.step_leaf(&self.leaves[*i], &cache.leaves[*i].sets[s as usize], sym);
                let (id, added) = cache.leaves[*i].intern(target);
                cache.memory += added;
                new.push(id);
                if id == 0 {
                    Fate::Never
                } else {
                    Fate::Open
                }
            }
            Node::Not(n) => match self.step_tree(n, cache, old, sym, new) {
                Fate::Never => Fate::Always,
                Fate::Always => Fate::Never,
                Fate::Open => Fate::Open,
            },
            Node::And(ns) => combine(ns.iter().map(|n| self.step_tree(n, cache, old, sym, new)), Fate::Never),
            Node::Or(ns) => combine(ns.iter().map(|n| self.step_tree(n, cache, old, sym, new)), Fate::Always),
        }
    }

    fn step_leaf(&self, leaf: &Leaf, from: &[Config], sym: u8) -> Vec<Config> {
        let mut out = Vec::new();
        for &config in from {
            self.step_part(leaf, 0, config, sym, &mut out);
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Advance part `i` and all later parts of `config` over `sym`.
    fn step_part(&self, leaf: &Leaf, i: usize, config: Config, sym: u8, out: &mut Vec<Config>) {
        let Some(dfa) = leaf.parts.get(i) else {
            out.push(config);
            return;
        };
        let state = config.parts[i];
        let mut take = |to: u32, mut config: Config| {
            config.parts[i] = to;
            self.step_part(leaf, i + 1, config, sym, out);
        };
        let to = dfa.step(state, sym);
        if to != DEAD {
            take(to, config);
        }
        if sym == SPACE {
            return;
        }
        for var in 0..FIRST_LETTER {
            let to = dfa.step(state, var as u8);
            if to == DEAD {
                continue;
            }
            if config.vars[var] == sym {
                take(to, config);
            } else if config.vars[var] == 0 {
                let taken = self.exclusive && config.vars.contains(&sym);
                let early = leaf.after[var].is_some_and(|v| config.vars[v as usize] == 0);
                if !taken && !early {
                    let mut assigned = config;
                    assigned.vars[var] = sym;
                    take(to, assigned);
                }
            }
        }
    }
}

/// Combine the fates of an And (`decisive` = Never) or Or (Always).
fn combine(fates: impl Iterator<Item = Fate>, decisive: Fate) -> Fate {
    let mut open = false;
    let mut decided = false;
    for fate in fates {
        decided |= fate == decisive;
        open |= fate == Fate::Open;
    }
    match (decided, open, decisive) {
        (true, _, _) => decisive,
        (_, true, _) => Fate::Open,
        (_, _, Fate::Never) => Fate::Always,
        _ => Fate::Never,
    }
}

fn start_states(node: &Node, leaves: &[LeafStates], out: &mut Vec<u32>) {
    match node {
        Node::Dfa(dfa) => out.push(dfa.start()),
        Node::Leaf(i) => out.push(leaves[*i].sets.len() as u32 - 1),
        Node::Not(n) => start_states(n, leaves, out),
        Node::And(ns) | Node::Or(ns) => ns.iter().for_each(|n| start_states(n, leaves, out)),
    }
}

impl LeafStates {
    /// The id of `set`, and how many bytes of memory adding it took.
    fn intern(&mut self, set: Vec<Config>) -> (u32, usize) {
        if let Some(&id) = self.ids.get(set.as_slice()) {
            return (id, 0);
        }
        let id = self.sets.len() as u32;
        let added = std::mem::size_of_val(set.as_slice()) + INTERNED;
        let set: Arc<[Config]> = Arc::from(set);
        self.sets.push(set.clone());
        self.ids.insert(set, id);
        (id, added)
    }
}

impl SearchFilter for VarFilter {
    fn start(&self) -> u64 {
        0
    }

    fn is_accepting(&self, state: u64) -> bool {
        self.cache.lock().unwrap().accepting[state as usize]
    }

    fn transition(&self, from: u64, ch: u8) -> Option<u64> {
        let sym = SYM_TABLE[ch as usize];
        // Digits are variables in here, never input.
        if sym == 255 || (sym as usize) < FIRST_LETTER {
            return None;
        }
        let mut cache = self.cache.lock().unwrap();
        if cache.rows[from as usize] == UNKNOWN {
            cache.rows[from as usize] = (cache.next.len() / ALPHABET) as u32;
            let len = cache.next.len();
            cache.next.resize(len + ALPHABET, UNKNOWN);
            cache.memory += ALPHABET * 4;
        }
        let slot = cache.rows[from as usize] as usize * ALPHABET + sym as usize;
        if cache.next[slot] == UNKNOWN {
            let to = self.step(&mut cache, from as u32, sym);
            cache.next[slot] = to;
        }
        Some(cache.next[slot]).filter(|&t| t != DEAD).map(u64::from)
    }

    fn memory_bytes(&self) -> usize {
        self.cache.lock().unwrap().memory
    }

    fn is_exhausted(&self) -> bool {
        self.cache.lock().unwrap().exhausted
    }
}
