use std::collections::{HashMap, VecDeque};

use super::nfa::{Nfa, StateId};
use super::{Sym, ALPHABET, SPACE};

/// Marker for "no transition" / "no state".
pub const DEAD: u32 = u32::MAX;

/// A deterministic finite automaton over the Nutrimatic alphabet.
///
/// Invariants maintained by every constructor:
/// * every state is reachable from the start state,
/// * every state can reach an accepting state (no dead-end states; missing
///   transitions are represented by [`DEAD`]),
/// * an empty language has zero states and `start == DEAD`.
#[derive(Clone, Debug)]
pub struct Dfa {
    start: u32,
    accepting: Vec<bool>,
    /// Transition table, `next[state * ALPHABET + sym]`.
    next: Vec<u32>,
}

impl Dfa {
    /// The empty language.
    pub fn empty() -> Dfa {
        Dfa { start: DEAD, accepting: Vec::new(), next: Vec::new() }
    }

    /// Build a DFA from raw tables, pruning unreachable and dead-end states.
    /// Transitions must be `DEAD` or a valid state index.
    pub fn from_table(start: u32, accepting: Vec<bool>, next: Vec<u32>) -> Dfa {
        assert_eq!(next.len(), accepting.len() * ALPHABET);
        Dfa { start, accepting, next }.pruned()
    }

    /// Like [`Dfa::from_table`], for tables that are known to have no
    /// unreachable or dead-end states. Checking takes longer, and more
    /// memory, than it takes to build a big anagram.
    pub(crate) fn from_live_table(start: u32, accepting: Vec<bool>, next: Vec<u32>) -> Dfa {
        debug_assert_eq!(next.len(), accepting.len() * ALPHABET);
        Dfa { start, accepting, next }
    }

    /// Which states accept, and the transition table.
    pub fn into_tables(self) -> (Vec<bool>, Vec<u32>) {
        (self.accepting, self.next)
    }

    #[inline]
    pub fn num_states(&self) -> usize {
        self.accepting.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.start == DEAD
    }

    #[inline]
    pub fn start(&self) -> u32 {
        self.start
    }

    #[inline]
    pub fn is_accepting(&self, state: u32) -> bool {
        self.accepting[state as usize]
    }

    #[inline]
    pub fn step(&self, state: u32, sym: Sym) -> u32 {
        self.next[state as usize * ALPHABET + sym as usize]
    }

    /// The accepting flags, indexed by state.
    pub fn accepting_table(&self) -> &[bool] {
        &self.accepting
    }

    /// The flat transition table (`state * ALPHABET + sym`).
    pub fn transition_table(&self) -> &[u32] {
        &self.next
    }

    /// Does the automaton accept `input`?
    pub fn accepts(&self, input: &[Sym]) -> bool {
        let mut s = self.start;
        for &c in input {
            if s == DEAD {
                return false;
            }
            s = self.step(s, c);
        }
        s != DEAD && self.accepting[s as usize]
    }

    /// Does the automaton accept the byte string? Bytes outside the alphabet
    /// never match.
    pub fn accepts_bytes(&self, input: &[u8]) -> bool {
        match super::syms_of(input) {
            Some(syms) => self.accepts(&syms),
            None => false,
        }
    }

    /// Subset construction (with epsilon closure). The result is pruned but
    /// not minimized.
    pub fn from_nfa(nfa: &Nfa) -> Dfa {
        Dfa::from_nfa_limited(nfa, usize::MAX).expect("unlimited")
    }

    /// Like [`Dfa::from_nfa`], but gives up (returning `None`) if more than
    /// `max_states` states would be created.
    pub fn from_nfa_limited(nfa: &Nfa, max_states: usize) -> Option<Dfa> {
        if nfa.num_states() == 0 {
            return Some(Dfa::empty());
        }
        let n = nfa.num_states();
        let mut mark: Vec<u32> = vec![0; n];
        let mut generation: u32 = 0;

        // Epsilon-closure of `set` in place (set holds distinct states).
        let mut stack: Vec<StateId> = Vec::new();
        let mut close = |set: &mut Vec<StateId>, mark: &mut Vec<u32>, generation: &mut u32| {
            *generation += 1;
            let g = *generation;
            stack.clear();
            for &q in set.iter() {
                mark[q as usize] = g;
                stack.push(q);
            }
            while let Some(q) = stack.pop() {
                for &e in nfa.epsilons(q) {
                    if mark[e as usize] != g {
                        mark[e as usize] = g;
                        set.push(e);
                        stack.push(e);
                    }
                }
            }
            set.sort_unstable();
        };

        let mut subsets: HashMap<Vec<StateId>, u32> = HashMap::new();
        let mut members: Vec<Vec<StateId>> = Vec::new();
        let mut accepting: Vec<bool> = Vec::new();
        let mut next: Vec<u32> = Vec::new();

        let mut initial = vec![nfa.start()];
        close(&mut initial, &mut mark, &mut generation);
        accepting.push(initial.iter().any(|&q| nfa.is_accepting(q)));
        subsets.insert(initial.clone(), 0);
        members.push(initial);

        let mut buckets: Vec<Vec<StateId>> = (0..ALPHABET).map(|_| Vec::new()).collect();
        let mut state = 0usize;
        while state < members.len() {
            for b in buckets.iter_mut() {
                b.clear();
            }
            // Gather moves per symbol in one pass; dedup via mark generations.
            for &q in &members[state] {
                for &(sym, to) in nfa.transitions(q) {
                    buckets[sym as usize].push(to);
                }
            }
            let base = next.len();
            next.resize(base + ALPHABET, DEAD);
            for sym in 0..ALPHABET {
                if buckets[sym].is_empty() {
                    continue;
                }
                let mut target = std::mem::take(&mut buckets[sym]);
                target.sort_unstable();
                target.dedup();
                close(&mut target, &mut mark, &mut generation);
                let id = match subsets.get(&target) {
                    Some(&id) => id,
                    None => {
                        let id = members.len() as u32;
                        if members.len() >= max_states {
                            return None;
                        }
                        accepting.push(target.iter().any(|&q| nfa.is_accepting(q)));
                        subsets.insert(target.clone(), id);
                        members.push(target);
                        id
                    }
                };
                next[base + sym] = id;
            }
            state += 1;
        }

        Some(Dfa { start: 0, accepting, next }.pruned())
    }

    /// Convert an NFA that came from [`Dfa::to_nfa`] (no epsilons, at most
    /// one transition per symbol) straight back to a DFA.
    pub fn from_deterministic_nfa(nfa: &Nfa) -> Dfa {
        debug_assert!(nfa.is_deterministic());
        if nfa.num_states() == 0 {
            return Dfa::empty();
        }
        let n = nfa.num_states();
        let mut accepting = Vec::with_capacity(n);
        let mut next = vec![DEAD; n * ALPHABET];
        for s in 0..n {
            accepting.push(nfa.is_accepting(s as StateId));
            for &(sym, to) in nfa.transitions(s as StateId) {
                next[s * ALPHABET + sym as usize] = to;
            }
        }
        Dfa { start: nfa.start(), accepting, next }.pruned()
    }

    /// Remove states that cannot reach an accepting state (and any that are
    /// unreachable from the start), renumbering the rest.
    fn pruned(self) -> Dfa {
        let n = self.num_states();
        if n == 0 || self.start == DEAD {
            return Dfa::empty();
        }
        // Forward reachability.
        let mut fwd = vec![false; n];
        let mut queue = VecDeque::new();
        fwd[self.start as usize] = true;
        queue.push_back(self.start);
        while let Some(s) = queue.pop_front() {
            for sym in 0..ALPHABET {
                let t = self.next[s as usize * ALPHABET + sym];
                if t != DEAD && !fwd[t as usize] {
                    fwd[t as usize] = true;
                    queue.push_back(t);
                }
            }
        }
        // Backward reachability from accepting states.
        let mut rev: Vec<Vec<u32>> = vec![Vec::new(); n];
        for (s, &reachable) in fwd.iter().enumerate() {
            if !reachable {
                continue;
            }
            for sym in 0..ALPHABET {
                let t = self.next[s * ALPHABET + sym];
                if t != DEAD {
                    rev[t as usize].push(s as u32);
                }
            }
        }
        let mut live = vec![false; n];
        for (s, slot) in live.iter_mut().enumerate() {
            if fwd[s] && self.accepting[s] {
                *slot = true;
                queue.push_back(s as u32);
            }
        }
        while let Some(s) = queue.pop_front() {
            for &p in &rev[s as usize] {
                if !live[p as usize] {
                    live[p as usize] = true;
                    queue.push_back(p);
                }
            }
        }
        if !live[self.start as usize] {
            return Dfa::empty();
        }
        if live.iter().all(|&l| l) {
            return self;
        }
        let mut renumber = vec![DEAD; n];
        let mut count = 0u32;
        for (s, &is_live) in live.iter().enumerate() {
            if is_live {
                renumber[s] = count;
                count += 1;
            }
        }
        let mut accepting = Vec::with_capacity(count as usize);
        let mut next = Vec::with_capacity(count as usize * ALPHABET);
        for (s, &is_live) in live.iter().enumerate() {
            if !is_live {
                continue;
            }
            accepting.push(self.accepting[s]);
            for sym in 0..ALPHABET {
                let t = self.next[s * ALPHABET + sym];
                next.push(if t == DEAD { DEAD } else { renumber[t as usize] });
            }
        }
        Dfa { start: renumber[self.start as usize], accepting, next }
    }

    /// DFA minimization (Valmari & Lehtinen, "Fast brief practical DFA
    /// minimization", 2012): partition refinement over both states and
    /// transitions, working directly on the partial transition function.
    /// The automaton must be pruned (it always is here).
    pub fn minimized(self) -> Dfa {
        let n = self.num_states();
        if n <= 1 {
            return self;
        }
        // Transitions: tail, label, head.
        let mut tail: Vec<u32> = Vec::new();
        let mut label: Vec<u8> = Vec::new();
        let mut head: Vec<u32> = Vec::new();
        for q in 0..n {
            for c in 0..ALPHABET {
                let t = self.next[q * ALPHABET + c];
                if t != DEAD {
                    tail.push(q as u32);
                    label.push(c as u8);
                    head.push(t);
                }
            }
        }
        let m = tail.len();

        // Incoming transitions of each state, in CSR form.
        let mut in_off: Vec<u32> = vec![0; n + 1];
        for &h in &head {
            in_off[h as usize + 1] += 1;
        }
        for i in 0..n {
            in_off[i + 1] += in_off[i];
        }
        let mut fill = in_off.clone();
        let mut incoming: Vec<u32> = vec![0; m];
        for (t, &h) in head.iter().enumerate() {
            incoming[fill[h as usize] as usize] = t as u32;
            fill[h as usize] += 1;
        }

        let mut blocks = Refinement::new(n);
        let mut cords = Refinement::new(m);

        // Split states by acceptance.
        for q in 0..n {
            if self.accepting[q] {
                blocks.mark(q as u32);
            }
        }
        blocks.split();

        // Split transitions by label.
        cords.elems.sort_unstable_by_key(|&t| label[t as usize]);
        for (i, &t) in cords.elems.iter().enumerate() {
            cords.loc[t as usize] = i as u32;
        }
        if m > 0 {
            cords.count = 0;
            let mut current = label[cords.elems[0] as usize];
            cords.first[0] = 0;
            for i in 0..m {
                let t = cords.elems[i] as usize;
                if label[t] != current {
                    current = label[t];
                    cords.past[cords.count] = i as u32;
                    cords.count += 1;
                    cords.first[cords.count] = i as u32;
                }
                cords.set[t] = cords.count as u32;
            }
            cords.past[cords.count] = m as u32;
            cords.count += 1;
        }

        // Main refinement loop.
        let mut b = 1usize;
        let mut c = 0usize;
        while c < cords.count {
            for i in cords.first[c]..cords.past[c] {
                blocks.mark(tail[cords.elems[i as usize] as usize]);
            }
            blocks.split();
            c += 1;
            while b < blocks.count {
                for i in blocks.first[b]..blocks.past[b] {
                    let q = blocks.elems[i as usize] as usize;
                    for &t in &incoming[in_off[q] as usize..in_off[q + 1] as usize] {
                        cords.mark(t);
                    }
                }
                cords.split();
                b += 1;
            }
        }

        // Rebuild: one state per block; blocks are numbered so that the
        // block of the start state can be anything, so renumber.
        let k = blocks.count;
        let mut accepting = vec![false; k];
        let mut next = vec![DEAD; k * ALPHABET];
        for q in 0..n {
            let bq = blocks.set[q] as usize;
            accepting[bq] = self.accepting[q];
        }
        for t in 0..m {
            let from = blocks.set[tail[t] as usize] as usize;
            let to = blocks.set[head[t] as usize];
            next[from * ALPHABET + label[t] as usize] = to;
        }
        let start = blocks.set[self.start as usize];
        Dfa { start, accepting, next }.pruned()
    }

    /// Product construction: the language accepted by both `a` and `b`.
    /// The result is pruned but not minimized.
    pub fn intersect(a: &Dfa, b: &Dfa) -> Dfa {
        Dfa::intersect_limited(a, b, usize::MAX).expect("unlimited")
    }

    /// Like [`Dfa::intersect`], but gives up (returning `None`) if more than
    /// `max_states` states would be created.
    pub fn intersect_limited(a: &Dfa, b: &Dfa, max_states: usize) -> Option<Dfa> {
        if a.is_empty() || b.is_empty() {
            return Some(Dfa::empty());
        }
        let mut pairs: HashMap<(u32, u32), u32> = HashMap::new();
        let mut list: Vec<(u32, u32)> = Vec::new();
        let mut accepting: Vec<bool> = Vec::new();
        let mut next: Vec<u32> = Vec::new();
        pairs.insert((a.start, b.start), 0);
        list.push((a.start, b.start));
        accepting.push(a.accepting[a.start as usize] && b.accepting[b.start as usize]);
        let mut i = 0;
        while i < list.len() {
            let (pa, pb) = list[i];
            let base = next.len();
            next.resize(base + ALPHABET, DEAD);
            for c in 0..ALPHABET {
                let ta = a.next[pa as usize * ALPHABET + c];
                let tb = b.next[pb as usize * ALPHABET + c];
                if ta == DEAD || tb == DEAD {
                    continue;
                }
                let id = match pairs.get(&(ta, tb)) {
                    Some(&id) => id,
                    None => {
                        let id = list.len() as u32;
                        if list.len() >= max_states {
                            return None;
                        }
                        pairs.insert((ta, tb), id);
                        list.push((ta, tb));
                        accepting.push(a.accepting[ta as usize] && b.accepting[tb as usize]);
                        id
                    }
                };
                next[base + c] = id;
            }
            i += 1;
        }
        Some(Dfa { start: 0, accepting, next }.pruned())
    }

    /// The strings of this language with any number of spaces inserted
    /// anywhere. The language must not use spaces itself.
    pub fn with_free_spaces(mut self) -> Dfa {
        for s in 0..self.num_states() {
            debug_assert_eq!(self.next[s * ALPHABET + SPACE as usize], DEAD);
            self.next[s * ALPHABET + SPACE as usize] = s as u32;
        }
        self
    }

    /// The strings of this language with a space added at the end. If this
    /// automaton is minimal then so is the result.
    ///
    /// The general way (concatenate, determinize, minimize) works out sets of
    /// states, but only two kinds can occur: a state `s`, or `s` having just
    /// read what may be the final space. So each `s` that can be reached by a
    /// space from an accepting state gets a copy, and only copies accept.
    pub fn followed_by_space(mut self) -> Dfa {
        let n = self.num_states();
        let only_loops = (0..n).all(|s| !self.accepting[s] || self.next[s * ALPHABET + SPACE as usize] == s as u32);
        let mut copy_of: Vec<u32> = vec![DEAD; n];
        // The copy for when no more input is possible after the space.
        let mut end = DEAD;
        let mut copied: Vec<u32> = Vec::new();
        for s in (0..n).filter(|&s| self.accepting[s]) {
            let slot = &mut self.next[s * ALPHABET + SPACE as usize];
            let copy = if *slot == DEAD { &mut end } else { &mut copy_of[*slot as usize] };
            if *copy == DEAD {
                *copy = (n + copied.len()) as u32;
                copied.push(*slot);
            }
            *slot = *copy;
        }
        for &s in &copied {
            if s == DEAD {
                self.next.resize(self.next.len() + ALPHABET, DEAD);
            } else {
                self.next.extend_from_within(s as usize * ALPHABET..(s as usize + 1) * ALPHABET);
            }
        }
        self.accepting = vec![false; n];
        self.accepting.resize(n + copied.len(), true);
        // Copies may have made some originals unreachable, but not if they
        // only stand in for loops.
        if only_loops {
            self
        } else {
            self.pruned()
        }
    }

    /// A copy with every transition on `sym` removed (then pruned).
    pub fn without_symbol(&self, sym: Sym) -> Dfa {
        let mut copy = self.clone();
        for s in 0..copy.num_states() {
            copy.next[s * ALPHABET + sym as usize] = DEAD;
        }
        copy.pruned()
    }

    /// Do `a` and `b` accept the same language?
    pub fn equivalent(a: &Dfa, b: &Dfa) -> bool {
        if a.is_empty() || b.is_empty() {
            return a.is_empty() && b.is_empty();
        }
        // Because both are pruned, a live state is never equivalent to DEAD.
        let mut seen: HashMap<(u32, u32), ()> = HashMap::new();
        let mut queue = VecDeque::new();
        seen.insert((a.start, b.start), ());
        queue.push_back((a.start, b.start));
        while let Some((pa, pb)) = queue.pop_front() {
            if a.accepting[pa as usize] != b.accepting[pb as usize] {
                return false;
            }
            for c in 0..ALPHABET {
                let ta = a.next[pa as usize * ALPHABET + c];
                let tb = b.next[pb as usize * ALPHABET + c];
                if (ta == DEAD) != (tb == DEAD) {
                    return false;
                }
                if ta != DEAD && seen.insert((ta, tb), ()).is_none() {
                    queue.push_back((ta, tb));
                }
            }
        }
        true
    }

    /// Convert to an NFA (for further composition). The NFA remembers that
    /// it is a minimal DFA so a later determinization can skip the work.
    pub fn to_nfa(&self) -> Nfa {
        let mut nfa = Nfa::new();
        if self.is_empty() {
            return nfa;
        }
        for s in 0..self.num_states() {
            nfa.add_state(self.accepting[s]);
        }
        for s in 0..self.num_states() {
            for c in 0..ALPHABET {
                let t = self.next[s * ALPHABET + c];
                if t != DEAD {
                    nfa.add_transition(s as StateId, c as Sym, t);
                }
            }
        }
        nfa.set_start(self.start);
        nfa.mark_minimal_dfa();
        nfa
    }
}

/// The refinable partition of Valmari & Lehtinen: elements are permuted in
/// `elems` so each set is a contiguous range `first[s]..past[s]`; marking
/// moves an element to the front of its set, and `split` cuts every set
/// with marked elements in two.
struct Refinement {
    count: usize,
    elems: Vec<u32>,
    loc: Vec<u32>,
    set: Vec<u32>,
    first: Vec<u32>,
    past: Vec<u32>,
    marked: Vec<u32>,
    touched: Vec<u32>,
}

impl Refinement {
    fn new(n: usize) -> Refinement {
        let count = usize::from(n > 0);
        Refinement {
            count,
            elems: (0..n as u32).collect(),
            loc: (0..n as u32).collect(),
            set: vec![0; n],
            first: vec![0; n + 1],
            past: {
                let mut p = vec![0; n + 1];
                p[0] = n as u32;
                p
            },
            marked: vec![0; n + 1],
            touched: Vec::new(),
        }
    }

    #[inline]
    fn mark(&mut self, e: u32) {
        let s = self.set[e as usize] as usize;
        let i = self.loc[e as usize];
        let j = self.first[s] + self.marked[s];
        if i >= j {
            // Not yet marked (marked elements sit at the front of the set).
            let other = self.elems[j as usize];
            self.elems[i as usize] = other;
            self.loc[other as usize] = i;
            self.elems[j as usize] = e;
            self.loc[e as usize] = j;
            if self.marked[s] == 0 {
                self.touched.push(s as u32);
            }
            self.marked[s] += 1;
        }
    }

    fn split(&mut self) {
        while let Some(s) = self.touched.pop() {
            let s = s as usize;
            let j = self.first[s] + self.marked[s];
            if j == self.past[s] {
                self.marked[s] = 0;
                continue;
            }
            // The smaller half becomes the new set.
            let z = self.count;
            if self.marked[s] <= self.past[s] - j {
                self.first[z] = self.first[s];
                self.past[z] = j;
                self.first[s] = j;
            } else {
                self.past[z] = self.past[s];
                self.first[z] = j;
                self.past[s] = j;
            }
            for i in self.first[z]..self.past[z] {
                self.set[self.elems[i as usize] as usize] = z as u32;
            }
            self.marked[s] = 0;
            self.marked[z] = 0;
            self.count += 1;
        }
    }
}
