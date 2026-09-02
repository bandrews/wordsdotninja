use super::Sym;

pub type StateId = u32;

#[derive(Clone, Debug, Default)]
struct State {
    accepting: bool,
    transitions: Vec<(Sym, StateId)>,
    epsilons: Vec<StateId>,
}

/// A nondeterministic finite automaton with epsilon transitions.
///
/// The constructors implement a Thompson-style construction. Every NFA has
/// exactly one start state; there may be many accepting states. An NFA with
/// no states denotes the empty language.
#[derive(Clone, Debug, Default)]
pub struct Nfa {
    start: StateId,
    states: Vec<State>,
    /// Set by `Dfa::to_nfa` on a minimal DFA; cleared by any mutation or
    /// composition. Lets `determinize` skip subset construction and
    /// minimization for automata that are already minimal.
    minimal_dfa: bool,
}

impl Nfa {
    /// An NFA with no states: the empty language.
    pub fn new() -> Nfa {
        Nfa::default()
    }

    /// The empty language.
    pub fn empty() -> Nfa {
        Nfa::new()
    }

    /// The language containing only the empty string.
    pub fn epsilon() -> Nfa {
        let mut nfa = Nfa::new();
        nfa.add_state(true);
        nfa
    }

    /// A single symbol drawn from `syms`.
    pub fn symbol_set(syms: &[Sym]) -> Nfa {
        let mut nfa = Nfa::new();
        let start = nfa.add_state(false);
        let end = nfa.add_state(true);
        for &s in syms {
            nfa.add_transition(start, s, end);
        }
        nfa
    }

    pub fn num_states(&self) -> usize {
        self.states.len()
    }

    #[inline]
    pub fn start(&self) -> StateId {
        self.start
    }

    #[inline]
    pub fn is_accepting(&self, s: StateId) -> bool {
        self.states[s as usize].accepting
    }

    #[inline]
    pub fn transitions(&self, s: StateId) -> &[(Sym, StateId)] {
        &self.states[s as usize].transitions
    }

    #[inline]
    pub fn epsilons(&self, s: StateId) -> &[StateId] {
        &self.states[s as usize].epsilons
    }

    /// Is this NFA known to be a minimal DFA (see [`Nfa::mark_minimal_dfa`])?
    #[inline]
    pub fn is_minimal_dfa(&self) -> bool {
        self.minimal_dfa
    }

    /// Record that this automaton is a minimal DFA. Only `Dfa::to_nfa`
    /// should call this.
    pub(crate) fn mark_minimal_dfa(&mut self) {
        debug_assert!(self.is_deterministic());
        self.minimal_dfa = true;
    }

    /// No epsilons and at most one transition per symbol from each state.
    pub fn is_deterministic(&self) -> bool {
        self.states.iter().all(|st| {
            if !st.epsilons.is_empty() {
                return false;
            }
            let mut seen = [false; super::ALPHABET];
            st.transitions.iter().all(|&(sym, _)| !std::mem::replace(&mut seen[sym as usize], true))
        })
    }

    /// Add a state; the first state added becomes the start state.
    pub fn add_state(&mut self, accepting: bool) -> StateId {
        self.minimal_dfa = false;
        let id = self.states.len() as StateId;
        self.states.push(State { accepting, ..Default::default() });
        id
    }

    pub fn set_accepting(&mut self, s: StateId, accepting: bool) {
        self.minimal_dfa = false;
        self.states[s as usize].accepting = accepting;
    }

    pub fn set_start(&mut self, s: StateId) {
        self.minimal_dfa = false;
        self.start = s;
    }

    pub fn add_transition(&mut self, from: StateId, sym: Sym, to: StateId) {
        self.minimal_dfa = false;
        self.states[from as usize].transitions.push((sym, to));
    }

    pub fn add_epsilon(&mut self, from: StateId, to: StateId) {
        self.minimal_dfa = false;
        self.states[from as usize].epsilons.push(to);
    }

    /// Copy all states of `other` into `self`, returning the offset that was
    /// added to `other`'s state ids.
    fn absorb(&mut self, other: &Nfa) -> StateId {
        let offset = self.states.len() as StateId;
        for st in &other.states {
            self.states.push(State {
                accepting: st.accepting,
                transitions: st.transitions.iter().map(|&(s, t)| (s, t + offset)).collect(),
                epsilons: st.epsilons.iter().map(|&t| t + offset).collect(),
            });
        }
        offset
    }

    /// Accepting states of `self`.
    fn accepting_states(&self) -> Vec<StateId> {
        (0..self.states.len() as StateId).filter(|&s| self.states[s as usize].accepting).collect()
    }

    /// Language concatenation `a b`.
    pub fn concat(mut a: Nfa, b: Nfa) -> Nfa {
        if a.states.is_empty() || b.states.is_empty() {
            return Nfa::empty();
        }
        let finals = a.accepting_states();
        let offset = a.absorb(&b);
        for f in finals {
            a.set_accepting(f, false);
            a.add_epsilon(f, b.start + offset);
        }
        a
    }

    /// Language union `a | b`.
    pub fn union(a: Nfa, b: Nfa) -> Nfa {
        if a.states.is_empty() {
            return b;
        }
        if b.states.is_empty() {
            return a;
        }
        let mut out = Nfa::new();
        let start = out.add_state(false);
        let oa = out.absorb(&a);
        let ob = out.absorb(&b);
        out.add_epsilon(start, a.start + oa);
        out.add_epsilon(start, b.start + ob);
        out
    }

    /// Kleene closure `a*`.
    pub fn star(a: Nfa) -> Nfa {
        if a.states.is_empty() {
            return Nfa::epsilon();
        }
        let mut out = Nfa::new();
        let start = out.add_state(true);
        let oa = out.absorb(&a);
        out.add_epsilon(start, a.start + oa);
        for f in a.accepting_states() {
            out.add_epsilon(f + oa, start);
        }
        out
    }

    /// `a+`
    pub fn plus(a: Nfa) -> Nfa {
        Nfa::concat(a.clone(), Nfa::star(a))
    }

    /// `a?`
    pub fn optional(a: Nfa) -> Nfa {
        Nfa::union(Nfa::epsilon(), a)
    }

    /// `a{min,max}`; `max = None` means unbounded.
    pub fn repeat(a: Nfa, min: usize, max: Option<usize>) -> Nfa {
        let mut out = Nfa::empty();
        let mut many = Nfa::epsilon();
        let bounded = max.unwrap_or(usize::MAX);
        let mut i = 0;
        while i <= min || (max.is_some() && i <= bounded) {
            if i >= min {
                out = Nfa::union(out, many.clone());
            }
            if i == bounded {
                break;
            }
            many = Nfa::concat(many, a.clone());
            i += 1;
        }
        if max.is_none() {
            out = Nfa::union(out, Nfa::concat(many, Nfa::star(a)));
        }
        out
    }
}
