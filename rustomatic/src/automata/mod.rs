//! Finite automata over the Nutrimatic alphabet.
//!
//! The pattern language can only ever mention the 37 symbols `0-9`, `a-z`
//! and space, so automata use a compact symbol index rather than raw bytes;
//! any other byte simply has no transition.
//!
//! This module replaces the OpenFST operations used by the C++ code
//! (`Union`, `Concat`, `Closure`, `RmEpsilon`, `Determinize`, `Minimize`,
//! `Intersect`, `Equivalent`).

mod dfa;
mod nfa;

pub use dfa::{Dfa, DEAD};
pub use nfa::{Nfa, StateId};

/// Number of symbols in the alphabet.
pub const ALPHABET: usize = 37;

/// A symbol index in `0..ALPHABET`.
pub type Sym = u8;

/// Map a byte to its symbol index, if it is in the alphabet.
#[inline]
pub fn sym_of(byte: u8) -> Option<Sym> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'z' => Some(byte - b'a' + 10),
        b' ' => Some(36),
        _ => None,
    }
}

/// Map a symbol index back to its byte.
#[inline]
pub fn byte_of(sym: Sym) -> u8 {
    match sym {
        0..=9 => b'0' + sym,
        10..=35 => b'a' + sym - 10,
        36 => b' ',
        _ => panic!("symbol {} out of range", sym),
    }
}

/// The symbol for a space.
pub const SPACE: Sym = 36;

/// A lookup table from byte to symbol (255 = not in alphabet).
pub static SYM_TABLE: [u8; 256] = {
    let mut t = [255u8; 256];
    let mut b = 0usize;
    while b < 256 {
        let byte = b as u8;
        t[b] = if byte >= b'0' && byte <= b'9' {
            byte - b'0'
        } else if byte >= b'a' && byte <= b'z' {
            byte - b'a' + 10
        } else if byte == b' ' {
            36
        } else {
            255
        };
        b += 1;
    }
    t
};

/// Convert a byte string to symbols; `None` if any byte is outside the alphabet.
pub fn syms_of(bytes: &[u8]) -> Option<Vec<Sym>> {
    bytes.iter().map(|&b| sym_of(b)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(text: &str) -> Vec<Sym> {
        syms_of(text.as_bytes()).unwrap()
    }

    fn set(chars: &str) -> Vec<Sym> {
        s(chars)
    }

    #[test]
    fn symbol_mapping_roundtrips() {
        for b in 0u16..256 {
            let b = b as u8;
            match sym_of(b) {
                Some(sym) => {
                    assert!((sym as usize) < ALPHABET);
                    assert_eq!(byte_of(sym), b);
                    assert_eq!(SYM_TABLE[b as usize], sym);
                }
                None => assert_eq!(SYM_TABLE[b as usize], 255),
            }
        }
        assert_eq!(sym_of(b' '), Some(SPACE));
        assert_eq!(syms_of(b"a b"), Some(vec![10, 36, 11]));
        assert_eq!(syms_of(b"A"), None);
    }

    #[test]
    fn literal_and_concat() {
        let nfa = Nfa::concat(Nfa::symbol_set(&set("a")), Nfa::symbol_set(&set("b")));
        let dfa = Dfa::from_nfa(&nfa);
        assert!(dfa.accepts(&s("ab")));
        assert!(!dfa.accepts(&s("a")));
        assert!(!dfa.accepts(&s("abb")));
        assert!(!dfa.accepts(&s("")));
        assert_eq!(dfa.num_states(), 3);
    }

    #[test]
    fn union_star_and_optional() {
        // (a|b)*c?
        let ab = Nfa::union(Nfa::symbol_set(&set("a")), Nfa::symbol_set(&set("b")));
        let nfa = Nfa::concat(Nfa::star(ab), Nfa::optional(Nfa::symbol_set(&set("c"))));
        let dfa = Dfa::from_nfa(&nfa).minimized();
        for yes in ["", "a", "b", "ab", "bbaab", "c", "abc", "bc"] {
            assert!(dfa.accepts(&s(yes)), "{}", yes);
        }
        for no in ["ca", "cc", "d", "acb"] {
            assert!(!dfa.accepts(&s(no)), "{}", no);
        }
        assert_eq!(dfa.num_states(), 2);
    }

    #[test]
    fn empty_language_has_no_states() {
        let dfa = Dfa::from_nfa(&Nfa::empty());
        assert_eq!(dfa.num_states(), 0);
        assert!(!dfa.accepts(&s("")));
        assert!(dfa.is_empty());
        // Concatenating with the empty language stays empty.
        let nfa = Nfa::concat(Nfa::symbol_set(&set("a")), Nfa::empty());
        assert!(Dfa::from_nfa(&nfa).is_empty());
    }

    #[test]
    fn empty_string_language() {
        let dfa = Dfa::from_nfa(&Nfa::epsilon());
        assert!(dfa.accepts(&s("")));
        assert!(!dfa.accepts(&s("a")));
        assert_eq!(dfa.num_states(), 1);
    }

    #[test]
    fn repeat_bounds() {
        let a = Nfa::symbol_set(&set("a"));
        let dfa = Dfa::from_nfa(&Nfa::repeat(a.clone(), 2, Some(4))).minimized();
        assert!(!dfa.accepts(&s("a")));
        assert!(dfa.accepts(&s("aa")));
        assert!(dfa.accepts(&s("aaaa")));
        assert!(!dfa.accepts(&s("aaaaa")));
        assert_eq!(dfa.num_states(), 5);

        let dfa = Dfa::from_nfa(&Nfa::repeat(a.clone(), 3, None)).minimized();
        assert!(!dfa.accepts(&s("aa")));
        assert!(dfa.accepts(&s("aaa")));
        assert!(dfa.accepts(&s("aaaaaaaa")));
        assert_eq!(dfa.num_states(), 4);

        let dfa = Dfa::from_nfa(&Nfa::repeat(a, 0, Some(0))).minimized();
        assert!(dfa.accepts(&s("")));
        assert!(!dfa.accepts(&s("a")));
    }

    #[test]
    fn minimization_merges_equivalent_states() {
        // (a|b)*abb, classic textbook example: minimal DFA has 4 states.
        let ab = Nfa::union(Nfa::symbol_set(&set("a")), Nfa::symbol_set(&set("b")));
        let mut nfa = Nfa::star(ab);
        for c in ["a", "b", "b"] {
            nfa = Nfa::concat(nfa, Nfa::symbol_set(&set(c)));
        }
        let dfa = Dfa::from_nfa(&nfa);
        let min = dfa.clone().minimized();
        assert_eq!(min.num_states(), 4);
        assert!(Dfa::equivalent(&dfa, &min));
        assert!(min.accepts(&s("abb")));
        assert!(min.accepts(&s("babb")));
        assert!(min.accepts(&s("abbabb")));
        assert!(!min.accepts(&s("abba")));
        // Minimizing again changes nothing.
        assert_eq!(min.clone().minimized().num_states(), 4);
    }

    #[test]
    fn dead_states_are_pruned() {
        // a(b|c) where the c branch leads to a state that can never accept:
        // build it by intersecting a(b|c) with a(b|cd)e? ... simpler: NFA with
        // an explicit dead-end state.
        let mut nfa = Nfa::symbol_set(&set("a"));
        let dead = nfa.add_state(false);
        let start = nfa.start();
        nfa.add_transition(start, sym_of(b'z').unwrap(), dead);
        let dfa = Dfa::from_nfa(&nfa);
        assert_eq!(dfa.num_states(), 2);
        assert!(dfa.accepts(&s("a")));
        assert!(!dfa.accepts(&s("z")));
    }

    #[test]
    fn intersection() {
        // a*b  &  ab*  ==  ab
        let a = Nfa::symbol_set(&set("a"));
        let b = Nfa::symbol_set(&set("b"));
        let x = Dfa::from_nfa(&Nfa::concat(Nfa::star(a.clone()), b.clone()));
        let y = Dfa::from_nfa(&Nfa::concat(a, Nfa::star(b)));
        let both = Dfa::intersect(&x, &y);
        assert!(both.accepts(&s("ab")));
        assert!(!both.accepts(&s("aab")));
        assert!(!both.accepts(&s("abb")));
        assert!(!both.accepts(&s("")));
        assert_eq!(both.num_states(), 3);
    }

    #[test]
    fn intersection_can_be_empty() {
        let a = Dfa::from_nfa(&Nfa::symbol_set(&set("a")));
        let b = Dfa::from_nfa(&Nfa::symbol_set(&set("b")));
        let both = Dfa::intersect(&a, &b);
        assert!(both.is_empty());
        assert_eq!(both.num_states(), 0);
        // And intersecting anything with an empty DFA is empty.
        assert!(Dfa::intersect(&a, &both).is_empty());
    }

    #[test]
    fn equivalence_is_structural_independent() {
        let a = Nfa::symbol_set(&set("a"));
        let x = Dfa::from_nfa(&Nfa::concat(Nfa::star(a.clone()), a.clone())); // a*a
        let y = Dfa::from_nfa(&Nfa::plus(a.clone())); // a+
        let z = Dfa::from_nfa(&Nfa::star(a)); // a*
        assert!(Dfa::equivalent(&x, &y));
        assert!(!Dfa::equivalent(&x, &z));
        assert!(Dfa::equivalent(&Dfa::from_nfa(&Nfa::empty()), &Dfa::from_nfa(&Nfa::empty())));
        assert!(!Dfa::equivalent(&Dfa::from_nfa(&Nfa::empty()), &z));
    }

    #[test]
    fn dfa_roundtrips_through_nfa() {
        let a = Nfa::symbol_set(&set("a"));
        let b = Nfa::symbol_set(&set("b"));
        let dfa = Dfa::from_nfa(&Nfa::concat(Nfa::star(a.clone()), b.clone()));
        let back = Dfa::from_nfa(&dfa.to_nfa());
        assert!(Dfa::equivalent(&dfa, &back));
        // Composition after conversion still works.
        let composed = Dfa::from_nfa(&Nfa::concat(dfa.to_nfa(), a));
        assert!(composed.accepts(&s("aaba")));
        assert!(!composed.accepts(&s("aab")));
    }

    #[test]
    fn minimal_dfa_flag_survives_only_untouched_roundtrips() {
        let a = Nfa::symbol_set(&set("a"));
        let dfa = Dfa::from_nfa(&Nfa::plus(a.clone())).minimized();
        let nfa = dfa.to_nfa();
        assert!(nfa.is_minimal_dfa());
        assert!(Dfa::equivalent(&Dfa::from_deterministic_nfa(&nfa), &dfa));
        assert!(!Nfa::concat(nfa.clone(), a).is_minimal_dfa());
        assert!(!Nfa::union(nfa.clone(), Nfa::epsilon()).is_minimal_dfa());
        assert!(!Nfa::star(nfa.clone()).is_minimal_dfa());
        let mut m = nfa.clone();
        m.add_state(true);
        assert!(!m.is_minimal_dfa());
    }

    /// Brute-force NFA simulation used as an oracle for randomized tests.
    fn nfa_accepts(nfa: &Nfa, input: &[Sym]) -> bool {
        let mut current: Vec<StateId> = vec![nfa.start()];
        let closure = |set: &mut Vec<StateId>| {
            let mut i = 0;
            while i < set.len() {
                let st = set[i];
                for &e in nfa.epsilons(st) {
                    if !set.contains(&e) {
                        set.push(e);
                    }
                }
                i += 1;
            }
        };
        closure(&mut current);
        for &c in input {
            let mut next = Vec::new();
            for &st in &current {
                for &(sym, to) in nfa.transitions(st) {
                    if sym == c && !next.contains(&to) {
                        next.push(to);
                    }
                }
            }
            closure(&mut next);
            current = next;
        }
        current.iter().any(|&st| nfa.is_accepting(st))
    }

    #[test]
    fn randomized_against_brute_force() {
        // Deterministic xorshift so failures are reproducible.
        let mut seed: u64 = 0x9E3779B97F4A7C15;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let alphabet = [sym_of(b'a').unwrap(), sym_of(b'b').unwrap()];
        for _ in 0..200 {
            let n = 2 + (rnd() % 5) as usize;
            let mut nfa = Nfa::new();
            for _ in 0..n {
                let acc = rnd() % 3 == 0;
                nfa.add_state(acc);
            }
            let m = rnd() % 10;
            for _ in 0..m {
                let from = (rnd() % n as u64) as StateId;
                let to = (rnd() % n as u64) as StateId;
                if rnd() % 4 == 0 {
                    nfa.add_epsilon(from, to);
                } else {
                    nfa.add_transition(from, alphabet[(rnd() % 2) as usize], to);
                }
            }
            let dfa = Dfa::from_nfa(&nfa);
            let min = dfa.clone().minimized();
            assert!(Dfa::equivalent(&dfa, &min));
            // Enumerate all strings up to length 5 over {a, b}.
            for len in 0..=5 {
                for bits in 0..(1u32 << len) {
                    let input: Vec<Sym> = (0..len).map(|i| alphabet[((bits >> i) & 1) as usize]).collect();
                    let want = nfa_accepts(&nfa, &input);
                    assert_eq!(dfa.accepts(&input), want, "dfa mismatch on {:?}", input);
                    assert_eq!(min.accepts(&input), want, "min mismatch on {:?}", input);
                }
            }
            // Product with itself is itself.
            assert!(Dfa::equivalent(&Dfa::intersect(&dfa, &min), &min));
        }
    }
}
