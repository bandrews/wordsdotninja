//! Anagram construction.
//!
//! `<p1 p2 ... pn>` matches any concatenation of the parts in any order. The
//! C++ implementation built this as an intersection of n+1 automata, which
//! is exponentially slow for many distinct parts and, for ambiguous
//! multi-character parts, over-approximates the language. Here we build the
//! DFA directly by subset construction over an *implicit* NFA whose states
//! are
//!
//! * `Between(r)`: we are between parts, with remaining multiset `r`, and
//! * `Inside(r, i, s)`: we are in state `s` of part `i`'s DFA, with `r`
//!   being the multiset remaining *after* part `i` is consumed.
//!
//! Remaining multisets are encoded as mixed-radix integers. Equivalent parts
//! are collapsed into one part with a multiplicity, which keeps the number
//! of multisets small for repeated letters.
//!
//! A part that accepts the empty string ("optional", e.g. `(abc)?`) may be
//! skipped at any point, which would make every closure enumerate all
//! subsets of skippable parts. Instead, states are kept as an *antichain*:
//! an entry that can be obtained from another entry in the same set purely
//! by skipping optional parts is implied by it and is left out.
//!
//! Outside quotes every part allows arbitrary spaces around it. When every
//! part's language is closed under inserting and deleting spaces we strip
//! the space transitions, build the anagram over the "dry" parts, and add a
//! space self-loop to every resulting state. This yields the same language
//! but keeps the subset construction to one implicit state per multiset.

use std::collections::HashMap;

use crate::automata::{Dfa, Nfa, ALPHABET, DEAD, SPACE};

use super::compile::{determinize, ExprError, Limits};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
struct Tup {
    vec: u32,
    /// `PART_NONE` for a `Between` state.
    part: u32,
    state: u32,
}

const PART_NONE: u32 = u32::MAX;

struct Part {
    dfa: Dfa,
    count: u32,
    /// Does `state` have any outgoing transition?
    has_out: Vec<bool>,
    /// Does the part accept the empty string (so it may be skipped)?
    optional: bool,
}

/// How the letters of a string relate to a pool of letters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolMode {
    /// Use every letter exactly once.
    Exact,
    /// Use any of the letters, each at most once.
    Rack,
    /// Use every letter, plus any number of the extra ones.
    AtLeast,
}

/// How many states a letter pool may have for each one that a compiled
/// expression may have in general. Pools are written out directly rather
/// than discovered, and take about a quarter of the memory per state.
const POOL_ALLOWANCE: usize = 4;

/// The minimal automaton for a pool of single letters, by far the most common
/// kind of anagram and the one that gets big: it has a state for each
/// multiset of letters that can be left. Each kind is a set of
/// interchangeable symbols (one bit per symbol) and how many of them there
/// are; no symbol may be in two kinds, so there is never a choice of which
/// letter to use up. `extra` is only used by [`PoolMode::AtLeast`].
pub fn build_letter_pool(
    kinds: &[(u64, u32)],
    extra: u64,
    mode: PoolMode,
    limits: &Limits,
    position: usize,
) -> Result<Dfa, ExprError> {
    // Multisets are numbered in mixed radix, one digit per kind.
    let max_states = limits.max_states.saturating_mul(POOL_ALLOWANCE).min(DEAD as usize / 2);
    let mut strides: Vec<usize> = Vec::with_capacity(kinds.len());
    let mut total: usize = 1;
    for &(_, count) in kinds {
        strides.push(total);
        total = total.saturating_mul(count as usize + 1);
        if total > max_states {
            return Err(ExprError::too_complex(position));
        }
    }
    let kind_of: Vec<Option<usize>> =
        (0..ALPHABET).map(|sym| kinds.iter().position(|&(mask, _)| mask >> sym & 1 == 1)).collect();

    let mut next: Vec<u32> = Vec::with_capacity(total * ALPHABET);
    let mut left: Vec<u32> = vec![0; kinds.len()];
    for state in 0..total {
        next.extend((0..ALPHABET).map(|sym| match kind_of[sym] {
            Some(kind) if left[kind] > 0 => (state - strides[kind]) as u32,
            _ if mode == PoolMode::AtLeast && extra >> sym & 1 == 1 => state as u32,
            _ => DEAD,
        }));
        // Count up to the next multiset.
        for (digit, &(_, count)) in left.iter_mut().zip(kinds) {
            if *digit < count {
                *digit += 1;
                break;
            }
            *digit = 0;
        }
    }
    let accepting = (0..total).map(|state| state == 0 || mode == PoolMode::Rack).collect();
    Ok(Dfa::from_live_table(total as u32 - 1, accepting, next))
}

/// If every part is a single letter (or one of a set of letters) and no
/// letter could stand for two different parts, the anagram as letter kinds.
fn as_letter_kinds(parts: &[Part]) -> Option<Vec<(u64, u32)>> {
    let mut seen = 0u64;
    let mut kinds = Vec::with_capacity(parts.len());
    for p in parts {
        let start = p.dfa.start();
        if p.dfa.num_states() != 2 || p.dfa.is_accepting(start) {
            return None;
        }
        let mut mask = 0u64;
        for sym in 0..ALPHABET as u8 {
            let to = p.dfa.step(start, sym);
            if to == start || p.dfa.step(1 - start, sym) != DEAD {
                return None;
            }
            mask |= ((to != DEAD) as u64) << sym;
        }
        if seen & mask != 0 {
            return None;
        }
        seen |= mask;
        kinds.push((mask, p.count));
    }
    Some(kinds)
}

pub fn build_anagram(parts: Vec<Nfa>, limits: &Limits, position: usize) -> Result<Dfa, ExprError> {
    if parts.is_empty() {
        return Ok(Dfa::from_nfa(&Nfa::epsilon()));
    }

    // Determinize parts and collapse equivalent ones.
    let mut unique: Vec<Part> = Vec::new();
    for nfa in &parts {
        let dfa = determinize(nfa, limits, position)?;
        if dfa.is_empty() {
            return Ok(Dfa::empty());
        }
        if let Some(existing) = unique.iter_mut().find(|p| Dfa::equivalent(&p.dfa, &dfa)) {
            existing.count += 1;
        } else {
            unique.push(Part { dfa, count: 1, has_out: Vec::new(), optional: false });
        }
    }

    // Space handling: if every state of every part loops on space, work
    // with dry parts and re-add the loops at the end.
    let spacey = unique.iter().all(|p| (0..p.dfa.num_states() as u32).all(|s| p.dfa.step(s, SPACE) == s));
    if spacey {
        for p in unique.iter_mut() {
            p.dfa = p.dfa.without_symbol(SPACE);
            if p.dfa.is_empty() {
                return Ok(Dfa::empty());
            }
        }
    }
    if let Some(kinds) = as_letter_kinds(&unique) {
        let dfa = build_letter_pool(&kinds, 0, PoolMode::Exact, limits, position)?;
        return Ok(if spacey { dfa.with_free_spaces() } else { dfa });
    }
    for p in unique.iter_mut() {
        p.has_out =
            (0..p.dfa.num_states() as u32).map(|s| (0..ALPHABET as u8).any(|c| p.dfa.step(s, c) != DEAD)).collect();
        p.optional = p.dfa.is_accepting(p.dfa.start());
    }

    // Mixed-radix encoding of remaining multisets.
    let mut strides: Vec<u32> = Vec::with_capacity(unique.len());
    let mut total: u64 = 1;
    for p in &unique {
        strides.push(total as u32);
        total *= (p.count + 1) as u64;
        if total > limits.max_states as u64 {
            return Err(ExprError::too_complex(position));
        }
    }
    let full = (total - 1) as u32; // every digit at its maximum
    let digit = |vec: u32, i: usize| -> u32 { (vec / strides[i]) % (unique[i].count + 1) };
    // Can `a` be turned into `b` by skipping optional parts?
    let dominates = |a: u32, b: u32| -> bool {
        if a == b {
            return true;
        }
        (0..unique.len()).all(|i| {
            let (da, db) = (digit(a, i), digit(b, i));
            da == db || (da > db && unique[i].optional)
        })
    };
    // Can every remaining part in `vec` be skipped?
    let skippable = |vec: u32| -> bool { (0..unique.len()).all(|i| digit(vec, i) == 0 || unique[i].optional) };

    // For each symbol, which parts can start with it (and where they go).
    let mut starts_on: Vec<Vec<(u32, u32)>> = vec![Vec::new(); ALPHABET];
    for (i, p) in unique.iter().enumerate() {
        for c in 0..ALPHABET as u8 {
            let t = p.dfa.step(p.dfa.start(), c);
            if t != DEAD {
                starts_on[c as usize].push((i as u32, t));
            }
        }
    }

    // Epsilon-closure + canonicalization of a kernel set. Sets are tiny, so
    // a plain vector with linear membership tests beats hashing.
    let closure = |kernel: &[Tup], seen: &mut Vec<Tup>, work: &mut Vec<Tup>, out: &mut Vec<Tup>| {
        seen.clear();
        work.clear();
        let insert = |seen: &mut Vec<Tup>, t: Tup| -> bool {
            if seen.contains(&t) {
                false
            } else {
                seen.push(t);
                true
            }
        };
        for &t in kernel {
            if insert(seen, t) {
                work.push(t);
            }
        }
        while let Some(t) = work.pop() {
            if t.part == PART_NONE {
                // Start entries reached from a Between state are implied by
                // it (they are dropped from the canonical form below) and
                // expanding them could only add skips of optional parts,
                // which `t` already implies. Nothing to do.
            } else {
                let p = &unique[t.part as usize];
                if p.dfa.is_accepting(t.state) {
                    let n = Tup { vec: t.vec - strides[t.part as usize], part: PART_NONE, state: 0 };
                    if insert(seen, n) {
                        work.push(n);
                    }
                }
            }
        }
        out.clear();
        for &t in seen.iter() {
            if t.part != PART_NONE {
                let p = &unique[t.part as usize];
                let between = Tup { vec: t.vec, part: PART_NONE, state: 0 };
                // Start states are implied by their Between state; accepting
                // states without outgoing transitions are implied by the
                // Between state they lead to.
                if t.state == p.dfa.start() && seen.contains(&between) {
                    continue;
                }
                if !p.has_out[t.state as usize] {
                    continue;
                }
            }
            out.push(t);
        }
        // Keep only the maximal entries under the skip order. Entries are
        // grouped by (part, state); groups are tiny in practice.
        out.sort_unstable_by_key(|t| (t.part, t.state, t.vec));
        let mut i = 0;
        let mut kept = 0;
        while i < out.len() {
            let mut j = i;
            while j < out.len() && out[j].part == out[i].part && out[j].state == out[i].state {
                j += 1;
            }
            for k in i..j {
                let implied = (i..j).any(|m| m != k && dominates(out[m].vec, out[k].vec));
                if !implied {
                    out[kept] = out[k];
                    kept += 1;
                }
            }
            i = j;
        }
        out.truncate(kept);
        out.sort_unstable();
    };
    let accepts = |set: &[Tup]| -> bool { set.iter().any(|t| t.part == PART_NONE && skippable(t.vec)) };

    let t0 = std::time::Instant::now();
    let mut ids: HashMap<Vec<Tup>, u32> = HashMap::new();
    let mut sets: Vec<Vec<Tup>> = Vec::new();
    let mut accepting: Vec<bool> = Vec::new();
    let mut next: Vec<u32> = Vec::new();
    let mut seen: Vec<Tup> = Vec::new();
    let mut work: Vec<Tup> = Vec::new();
    let mut canon: Vec<Tup> = Vec::new();

    closure(&[Tup { vec: full, part: PART_NONE, state: 0 }], &mut seen, &mut work, &mut canon);
    accepting.push(accepts(&canon));
    ids.insert(canon.clone(), 0);
    sets.push(canon.clone());

    let mut kernel: Vec<Tup> = Vec::new();
    let mut state = 0usize;
    while state < sets.len() {
        let base = next.len();
        next.resize(base + ALPHABET, DEAD);
        for c in 0..ALPHABET {
            if spacey && c == SPACE as usize {
                continue;
            }
            kernel.clear();
            for t in &sets[state] {
                if t.part == PART_NONE {
                    for &(i, s) in &starts_on[c] {
                        if digit(t.vec, i as usize) > 0 {
                            kernel.push(Tup { vec: t.vec, part: i, state: s });
                        }
                    }
                } else {
                    let s = unique[t.part as usize].dfa.step(t.state, c as u8);
                    if s != DEAD {
                        kernel.push(Tup { vec: t.vec, part: t.part, state: s });
                    }
                }
            }
            if kernel.is_empty() {
                continue;
            }
            closure(&kernel, &mut seen, &mut work, &mut canon);
            let id = match ids.get(&canon) {
                Some(&id) => id,
                None => {
                    let id = sets.len() as u32;
                    if sets.len() >= limits.max_states {
                        return Err(ExprError::too_complex(position));
                    }
                    accepting.push(accepts(&canon));
                    ids.insert(canon.clone(), id);
                    sets.push(canon.clone());
                    id
                }
            };
            next[base + c] = id;
        }
        if spacey {
            next[base + SPACE as usize] = state as u32;
        }
        state += 1;
    }
    drop(ids);
    drop(sets);

    let t_build = t0.elapsed();
    let t1 = std::time::Instant::now();
    let dfa = Dfa::from_table(0, accepting, next);
    let t_prune = t1.elapsed();
    let t2 = std::time::Instant::now();
    let n_before = dfa.num_states();
    let dfa = dfa.minimized();
    if std::env::var_os("DEBUG_ANAGRAM").is_some() {
        eprintln!(
            "anagram: build {:?} ({} states), prune {:?}, minimize {:?} ({} -> {})",
            t_build,
            state,
            t_prune,
            t2.elapsed(),
            n_before,
            dfa.num_states()
        );
    }
    Ok(dfa)
}
