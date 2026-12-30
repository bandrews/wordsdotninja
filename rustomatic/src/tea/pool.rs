//! Automata for the anagram half of a pattern: a pool of letters.

use std::collections::HashMap;

use crate::automata::{Dfa, Nfa, ALPHABET, DEAD};
use crate::expr::{build_anagram, build_letter_pool, determinize, ExprError, Limits, PoolMode};

/// A pool whose items are single symbols. Each item is the set of symbols
/// it can stand for, one bit per symbol; `letters` is the set of symbols
/// that `*` can stand for.
///
/// This is a subset construction whose NFA states are the multisets of
/// items not used yet. Sets are kept small by dropping a multiset when
/// another in the same set can do everything it can: one with fewer items
/// left to place in `AtLeast` mode, or with more to choose from in `Rack`.
pub fn build_pool(items: &[u64], letters: u64, mode: PoolMode, limits: &Limits) -> Result<Dfa, ExprError> {
    let mut kinds: Vec<(u64, u64)> = Vec::new(); // (symbols, count)
    for &item in items {
        match kinds.iter_mut().find(|k| k.0 == item) {
            Some(k) => k.1 += 1,
            None => kinds.push((item, 1)),
        }
    }
    let any = kinds.iter().fold(0, |acc, k| acc | k.0);
    if kinds.iter().map(|k| k.0.count_ones()).sum::<u32>() == any.count_ones() {
        // No symbol is in two kinds.
        let kinds: Vec<(u64, u32)> = kinds.iter().map(|&(symbols, count)| (symbols, count as u32)).collect();
        return build_letter_pool(&kinds, letters, mode, limits, 0);
    }
    // Multisets are mixed-radix numbers with one digit per kind.
    let mut strides: Vec<u64> = Vec::with_capacity(kinds.len());
    let mut total: u64 = 1;
    for &(_, count) in &kinds {
        strides.push(total);
        total = total.saturating_mul(count + 1);
        if total > limits.max_states as u64 {
            return Err(ExprError::too_complex(0));
        }
    }
    let digit = |rest: u64, i: usize| (rest / strides[i]) % (kinds[i].1 + 1);
    let covers = |a: u64, b: u64| (0..kinds.len()).all(|i| digit(a, i) >= digit(b, i));
    let simplify = |set: &mut Vec<u64>| {
        set.sort_unstable();
        set.dedup();
        if set.len() < 2 || mode == PoolMode::Exact {
            return;
        }
        let all = set.clone();
        set.retain(|&s| {
            !all.iter().any(|&o| o != s && if mode == PoolMode::Rack { covers(o, s) } else { covers(s, o) })
        });
    };
    let accepts = |set: &[u64]| mode == PoolMode::Rack || set.contains(&0);
    let takers: Vec<Vec<usize>> =
        (0..ALPHABET).map(|sym| (0..kinds.len()).filter(|&i| kinds[i].0 >> sym & 1 == 1).collect()).collect();

    let mut ids: HashMap<Vec<u64>, u32> = HashMap::new();
    let mut sets: Vec<Vec<u64>> = vec![vec![total - 1]];
    let mut accepting = vec![accepts(&sets[0])];
    let mut next: Vec<u32> = Vec::new();
    ids.insert(sets[0].clone(), 0);
    let mut target: Vec<u64> = Vec::new();
    let mut state = 0;
    while state < sets.len() {
        let base = next.len();
        next.resize(base + ALPHABET, DEAD);
        for sym in 0..ALPHABET {
            let extra = mode == PoolMode::AtLeast && letters >> sym & 1 == 1;
            if takers[sym].is_empty() {
                if extra {
                    next[base + sym] = state as u32;
                }
                continue;
            }
            target.clear();
            for &rest in &sets[state] {
                target.extend(takers[sym].iter().filter(|&&i| digit(rest, i) > 0).map(|&i| rest - strides[i]));
                if extra {
                    target.push(rest);
                }
            }
            if target.is_empty() {
                continue;
            }
            simplify(&mut target);
            next[base + sym] = match ids.get(&target) {
                Some(&id) => id,
                None => {
                    if sets.len() >= limits.max_states {
                        return Err(ExprError::too_complex(0));
                    }
                    let id = sets.len() as u32;
                    accepting.push(accepts(&target));
                    ids.insert(target.clone(), id);
                    sets.push(target.clone());
                    id
                }
            };
        }
        state += 1;
    }
    Ok(Dfa::from_table(0, accepting, next).minimized())
}

/// A pool where some items are longer than one letter (subpatterns), which
/// must stay in one piece. `filler` matches any run of letters.
pub fn build_piece_pool(pieces: Vec<Nfa>, filler: Nfa, mode: PoolMode, limits: &Limits) -> Result<Dfa, ExprError> {
    match mode {
        PoolMode::Exact => build_anagram(pieces, limits, 0),
        PoolMode::Rack => build_anagram(pieces.into_iter().map(Nfa::optional).collect(), limits, 0),
        PoolMode::AtLeast => {
            // Let every piece carry the unrelated letters that follow it.
            let padded = pieces.into_iter().map(|p| Nfa::concat(p, filler.clone())).collect();
            let rest = build_anagram(padded, limits, 0)?;
            determinize(&Nfa::concat(filler, rest.to_nfa()), limits, 0)
        }
    }
}
