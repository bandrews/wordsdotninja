use std::collections::{HashMap, VecDeque};

use super::nfa::{Nfa, StateId};
use super::{Sym, ALPHABET};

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

    /// Hopcroft minimization.
    pub fn minimized(self) -> Dfa {
        let n = self.num_states();
        if n <= 1 {
            return self;
        }
        // Work with an explicit sink state so every transition is total.
        let sink = n as u32;
        let total = n + 1;
        let delta = |q: usize, c: usize| -> u32 {
            if q == n {
                sink
            } else {
                let t = self.next[q * ALPHABET + c];
                if t == DEAD {
                    sink
                } else {
                    t
                }
            }
        };

        // Reverse transitions per symbol in CSR form.
        let mut rev_off: Vec<Vec<u32>> = vec![vec![0; total + 1]; ALPHABET];
        let mut rev: Vec<Vec<u32>> = vec![Vec::new(); ALPHABET];
        for c in 0..ALPHABET {
            let off = &mut rev_off[c];
            for q in 0..total {
                off[delta(q, c) as usize + 1] += 1;
            }
            for i in 0..total {
                off[i + 1] += off[i];
            }
            let mut fill = off.clone();
            let list = &mut rev[c];
            list.resize(total, 0);
            for q in 0..total {
                let t = delta(q, c) as usize;
                list[fill[t] as usize] = q as u32;
                fill[t] += 1;
            }
        }

        // Partition: states are permuted in `elems`; each block is a range.
        let mut elems: Vec<u32> = Vec::with_capacity(total);
        let mut pos: Vec<u32> = vec![0; total];
        let mut block: Vec<u32> = vec![0; total];
        let mut blocks: Vec<(usize, usize)> = Vec::new();
        {
            let acc: Vec<u32> = (0..n as u32).filter(|&q| self.accepting[q as usize]).collect();
            let non: Vec<u32> = (0..total as u32).filter(|&q| q == sink || !self.accepting[q as usize]).collect();
            for group in [acc, non] {
                if group.is_empty() {
                    continue;
                }
                let start = elems.len();
                for &q in &group {
                    block[q as usize] = blocks.len() as u32;
                    pos[q as usize] = elems.len() as u32;
                    elems.push(q);
                }
                blocks.push((start, elems.len()));
            }
        }
        // Hopcroft: seed the worklist with the smaller of the two initial
        // blocks; the larger one is refined implicitly.
        let seed = if blocks.len() == 1 || blocks[0].1 - blocks[0].0 <= blocks[1].1 - blocks[1].0 { 0 } else { 1 };
        let mut worklist: Vec<u32> = vec![seed as u32];
        let mut in_work: Vec<bool> = (0..blocks.len()).map(|b| b == seed).collect();
        let mut marked: Vec<u32> = vec![0; blocks.len()];
        let mut touched: Vec<u32> = Vec::new();
        let mut a_states: Vec<u32> = Vec::new();

        while let Some(a) = worklist.pop() {
            in_work[a as usize] = false;
            let (s, e) = blocks[a as usize];
            a_states.clear();
            a_states.extend_from_slice(&elems[s..e]);
            for c in 0..ALPHABET {
                touched.clear();
                for &q in &a_states {
                    let off = &rev_off[c];
                    for &p in &rev[c][off[q as usize] as usize..off[q as usize + 1] as usize] {
                        let b = block[p as usize] as usize;
                        if marked[b] == 0 {
                            touched.push(b as u32);
                        }
                        let i = pos[p as usize] as usize;
                        let j = blocks[b].0 + marked[b] as usize;
                        if i != j {
                            let other = elems[j];
                            elems.swap(i, j);
                            pos[other as usize] = i as u32;
                            pos[p as usize] = j as u32;
                        }
                        marked[b] += 1;
                    }
                }
                for &b in &touched {
                    let b = b as usize;
                    let m = marked[b] as usize;
                    marked[b] = 0;
                    let (s, e) = blocks[b];
                    if m == e - s {
                        continue;
                    }
                    // Split: marked part becomes a new block.
                    let nb = blocks.len();
                    blocks.push((s, s + m));
                    blocks[b] = (s + m, e);
                    for i in s..s + m {
                        block[elems[i] as usize] = nb as u32;
                    }
                    marked.push(0);
                    if in_work[b] {
                        in_work.push(true);
                        worklist.push(nb as u32);
                    } else {
                        let push_new = m <= e - s - m;
                        in_work.push(push_new);
                        if push_new {
                            worklist.push(nb as u32);
                        } else {
                            in_work[b] = true;
                            worklist.push(b as u32);
                        }
                    }
                }
            }
        }

        // Rebuild: one state per block, except the sink's block.
        let sink_block = block[sink as usize];
        let mut renumber: Vec<u32> = vec![DEAD; blocks.len()];
        let mut count = 0u32;
        for b in 0..blocks.len() as u32 {
            if b != sink_block {
                renumber[b as usize] = count;
                count += 1;
            }
        }
        let mut accepting = vec![false; count as usize];
        let mut next = vec![DEAD; count as usize * ALPHABET];
        for b in 0..blocks.len() {
            if b as u32 == sink_block {
                continue;
            }
            let rep = elems[blocks[b].0] as usize;
            let id = renumber[b] as usize;
            accepting[id] = self.accepting[rep];
            for c in 0..ALPHABET {
                let t = delta(rep, c);
                let tb = block[t as usize];
                next[id * ALPHABET + c] = renumber[tb as usize];
            }
        }
        let start = renumber[block[self.start as usize] as usize];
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
