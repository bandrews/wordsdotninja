use crate::automata::{Dfa, ALPHABET, DEAD, SYM_TABLE};

/// A deterministic acceptor that constrains the search. States are opaque
/// integers chosen by the filter.
pub trait SearchFilter: Send + Sync {
    /// The initial state.
    fn start(&self) -> u64;
    /// Does the string consumed so far match?
    fn is_accepting(&self, state: u64) -> bool;
    /// The state after consuming `ch` from `from`, if any.
    fn transition(&self, from: u64, ch: u8) -> Option<u64>;
    /// Memory that grows as the search explores the filter, in bytes.
    fn memory_bytes(&self) -> usize {
        0
    }
    /// Did the filter hit a memory cap of its own and start rejecting
    /// strings it could not examine?
    fn is_exhausted(&self) -> bool {
        false
    }
}

impl<F: SearchFilter + ?Sized> SearchFilter for Box<F> {
    #[inline]
    fn start(&self) -> u64 {
        (**self).start()
    }
    #[inline]
    fn is_accepting(&self, state: u64) -> bool {
        (**self).is_accepting(state)
    }
    #[inline]
    fn transition(&self, from: u64, ch: u8) -> Option<u64> {
        (**self).transition(from, ch)
    }
    fn memory_bytes(&self) -> usize {
        (**self).memory_bytes()
    }
    fn is_exhausted(&self) -> bool {
        (**self).is_exhausted()
    }
}

/// A filter driven by a compiled expression DFA.
pub struct ExprFilter {
    start: u32,
    accepting: Vec<bool>,
    next: Vec<u32>,
}

impl ExprFilter {
    pub fn new(dfa: &Dfa) -> ExprFilter {
        if dfa.is_empty() {
            // A single state that accepts nothing and goes nowhere.
            return ExprFilter { start: 0, accepting: vec![false], next: vec![DEAD; ALPHABET] };
        }
        ExprFilter {
            start: dfa.start(),
            accepting: dfa.accepting_table().to_vec(),
            next: dfa.transition_table().to_vec(),
        }
    }

    pub fn num_states(&self) -> usize {
        self.accepting.len()
    }

    /// Approximate heap memory used by the tables, in bytes.
    pub fn memory_bytes(&self) -> usize {
        self.accepting.len() + self.next.len() * 4
    }
}

impl SearchFilter for ExprFilter {
    #[inline]
    fn start(&self) -> u64 {
        self.start as u64
    }

    #[inline]
    fn is_accepting(&self, state: u64) -> bool {
        self.accepting[state as usize]
    }

    #[inline]
    fn transition(&self, from: u64, ch: u8) -> Option<u64> {
        let sym = SYM_TABLE[ch as usize];
        if sym == 255 {
            return None;
        }
        let t = self.next[from as usize * ALPHABET + sym as usize];
        if t == DEAD {
            None
        } else {
            Some(t as u64)
        }
    }
}

/// Matches strings that use exactly the given multiset of letters (spaces
/// are free), followed by a space. This is the `find-anagrams` filter.
///
/// The state packs one mixed-radix digit per distinct letter counting how
/// many times it has been used; the value `product` marks the accepting
/// state reached by a space once every letter has been used.
pub struct AnagramFilter {
    /// Modulus for each letter's digit position (0 if letter unused).
    modulus: [u64; 256],
    /// Place value for each letter's digit (0 if letter unused).
    value: [u64; 256],
    product: u64,
}

impl AnagramFilter {
    pub fn try_new(letters: &[u8]) -> Result<AnagramFilter, String> {
        let mut count = [0u64; 256];
        for &c in letters {
            count[c as usize] += 1;
        }
        let mut modulus = [0u64; 256];
        let mut value = [0u64; 256];
        let mut product: u64 = 1;
        for i in 0..256 {
            if count[i] == 0 {
                continue;
            }
            let radix = count[i] + 1;
            let next = product.checked_mul(radix).ok_or_else(|| "anagram too long".to_string())?;
            value[i] = product;
            modulus[i] = next;
            product = next;
        }
        Ok(AnagramFilter { modulus, value, product })
    }

    pub fn new(letters: &[u8]) -> AnagramFilter {
        AnagramFilter::try_new(letters).expect("anagram too long")
    }
}

impl SearchFilter for AnagramFilter {
    fn start(&self) -> u64 {
        0
    }

    fn is_accepting(&self, state: u64) -> bool {
        state == self.product
    }

    fn transition(&self, from: u64, ch: u8) -> Option<u64> {
        if ch == b' ' {
            return Some(if from == self.product - 1 { self.product } else { from });
        }
        let v = self.value[ch as usize];
        if v == 0 {
            return None;
        }
        let next = from + v;
        if next % self.modulus[ch as usize] < v {
            return None; // that letter's digit overflowed
        }
        Some(next)
    }
}

/// Matches words that spell the given digits on a phone keypad, followed
/// by a space. This is the `find-phone-words` filter.
pub struct PhoneFilter {
    digits: Vec<u8>,
}

impl PhoneFilter {
    pub fn new(digits: &[u8]) -> PhoneFilter {
        PhoneFilter { digits: digits.to_vec() }
    }

    fn keypad(ch: u8) -> Option<u8> {
        Some(match ch {
            b'0'..=b'9' => ch,
            b'a'..=b'c' => b'2',
            b'd'..=b'f' => b'3',
            b'g'..=b'i' => b'4',
            b'j'..=b'l' => b'5',
            b'm'..=b'o' => b'6',
            b'p'..=b's' => b'7',
            b't'..=b'v' => b'8',
            b'w'..=b'z' => b'9',
            _ => return None,
        })
    }
}

impl SearchFilter for PhoneFilter {
    fn start(&self) -> u64 {
        0
    }

    fn is_accepting(&self, state: u64) -> bool {
        state == self.digits.len() as u64 + 1
    }

    fn transition(&self, from: u64, ch: u8) -> Option<u64> {
        let len = self.digits.len() as u64;
        if from == len + 1 {
            return None;
        }
        if ch == b' ' {
            return Some(if from == len { from + 1 } else { from });
        }
        if from == len {
            return None;
        }
        let key = Self::keypad(ch)?;
        if self.digits[from as usize] != key {
            return None;
        }
        Some(from + 1)
    }
}
