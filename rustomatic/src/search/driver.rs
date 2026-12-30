use std::collections::HashSet;
use std::sync::Arc;

use crate::index::{Choice, Index, Node};

use super::filter::SearchFilter;
use super::radix::{score_key, RadixHeap};

/// One search hit: the matched text (including any trailing space) and its
/// score (frequency, scaled down by restart penalties).
#[derive(Debug, Clone, Copy)]
pub struct SearchResult<'a> {
    pub text: &'a [u8],
    pub score: f64,
}

/// A queue entry: one trie edge (`ch` leading to `node`) together with the
/// filter state reached by taking it.
#[derive(Clone, Copy)]
struct Next {
    scale: f64,
    count: i64,
    node: Node,
    state: u64,
    crumb: u32,
    ch: u8,
}

impl Next {
    #[inline]
    fn new(crumb: u32, scale: f64, choice: Choice, state: u64) -> Next {
        Next { scale, count: choice.count, node: choice.next, state, crumb, ch: choice.ch }
    }

    /// The score: `count * scale`, as in the C++ driver.
    #[inline]
    fn key(&self) -> f64 {
        (self.count as f64) * self.scale
    }
}

const NO_CRUMB: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct Crumb {
    parent: u32,
    ch: u8,
}

/// The best-first search driver. Create one per query and call
/// [`SearchDriver::next`] repeatedly; results arrive in decreasing score
/// order.
///
/// The queue is a radix heap: every entry pushed scores no higher than the
/// entry just popped (a child's count never exceeds its parent's and
/// restarts only scale down), which the radix heap exploits for amortized
/// O(1) operations. Entries with equal scores may pop in a different order
/// than the C++ binary-heap implementation, but the same results with the
/// same scores are produced in decreasing-score order.
pub struct SearchDriver<F: SearchFilter> {
    index: Arc<Index>,
    filter: F,
    restart: f64,
    nexts: RadixHeap<Next>,
    crumbs: Vec<Crumb>,
    tmp: Vec<Choice>,
    /// The root's decoded children: restarts re-expand the root constantly.
    root_children: Vec<Choice>,
    seen: HashSet<Vec<u8>>,
    steps: u64,
    done: bool,
    text: Vec<u8>,
    score: f64,
}

impl<F: SearchFilter> SearchDriver<F> {
    /// `restart` is the penalty factor applied when the search jumps back
    /// to the root after a space (0 disables restarts).
    pub fn new(index: Arc<Index>, filter: F, restart: f64) -> SearchDriver<F> {
        let mut nexts = RadixHeap::new();
        let seed = Next::new(NO_CRUMB, 1.0, Choice { ch: 0, count: index.total(), next: index.root() }, filter.start());
        nexts.push(score_key(seed.key()), seed);
        let mut root_children = Vec::new();
        index.children(index.root(), index.total(), &mut root_children).expect("corrupt index");
        SearchDriver {
            index,
            filter,
            restart,
            nexts,
            crumbs: Vec::new(),
            tmp: Vec::new(),
            root_children,
            seen: HashSet::new(),
            steps: 0,
            done: false,
            text: Vec::new(),
            score: 0.0,
        }
    }

    /// Number of search steps (queue pops) performed so far. This is the
    /// "computation" measure the original tools report every 100000 steps.
    #[inline]
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// True once the search space is exhausted.
    #[inline]
    pub fn is_done(&self) -> bool {
        self.done
    }

    /// Distinct results produced so far.
    pub fn results_found(&self) -> usize {
        self.seen.len()
    }

    /// Approximate heap memory in use, in bytes.
    pub fn memory_bytes(&self) -> usize {
        self.nexts.memory_bytes()
            + self.crumbs.len() * std::mem::size_of::<Crumb>()
            + self.seen.iter().map(|s| s.len() + 32).sum::<usize>()
            + self.filter.memory_bytes()
    }

    /// Did the filter run out of memory (see [`SearchFilter::is_exhausted`])?
    pub fn filter_exhausted(&self) -> bool {
        self.filter.is_exhausted()
    }

    /// Run until the next result (or exhaustion). (Not an `Iterator`: the
    /// result borrows the driver.)
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<SearchResult<'_>> {
        loop {
            match self.step() {
                Step::Found => return Some(SearchResult { text: &self.text, score: self.score }),
                Step::Exhausted => return None,
                Step::Continue => {}
            }
        }
    }

    /// Run until the next result, exhaustion, or `max_steps` total steps.
    /// Returns `None` in the latter two cases; check [`SearchDriver::is_done`]
    /// to distinguish them.
    pub fn next_within(&mut self, max_steps: u64) -> Option<SearchResult<'_>> {
        loop {
            if self.steps >= max_steps {
                return None;
            }
            match self.step() {
                Step::Found => return Some(SearchResult { text: &self.text, score: self.score }),
                Step::Exhausted => return None,
                Step::Continue => {}
            }
        }
    }

    fn step(&mut self) -> Step {
        let next = match self.nexts.pop() {
            Some((_, n)) => n,
            None => {
                self.done = true;
                return Step::Exhausted;
            }
        };
        self.steps += 1;

        // Expand: decode only the children the filter accepts.
        let new_crumb = self.crumbs.len() as u32;
        let filter = &self.filter;
        let state = next.state;
        self.tmp.clear();
        if next.node == self.index.root() {
            self.tmp.extend(self.root_children.iter().filter(|c| filter.transition(state, c.ch).is_some()));
        } else {
            // A corrupt index is a fatal condition, as in the C++ tools.
            self.index
                .children_if(next.node, next.count, |ch| filter.transition(state, ch).is_some(), &mut self.tmp)
                .expect("corrupt index");
        }
        if !self.tmp.is_empty() {
            self.crumbs.push(Crumb { parent: next.crumb, ch: next.ch });
        }
        for &choice in &self.tmp {
            let st = filter.transition(state, choice.ch).expect("accepted above");
            let entry = Next::new(new_crumb, next.scale, choice, st);
            self.nexts.push(score_key(entry.key()), entry);
        }

        if next.crumb != NO_CRUMB && self.filter.is_accepting(next.state) {
            let mut len = 0usize;
            let mut i = next.crumb;
            while i != NO_CRUMB {
                len += 1;
                i = self.crumbs[i as usize].parent;
            }
            let mut buffer = vec![0u8; len];
            buffer[len - 1] = next.ch;
            let mut pos = len - 1;
            let mut i = next.crumb;
            while i != NO_CRUMB && pos > 0 {
                pos -= 1;
                buffer[pos] = self.crumbs[i as usize].ch;
                i = self.crumbs[i as usize].parent;
            }
            debug_assert_eq!(pos, 0);
            if !self.seen.contains(&buffer) {
                self.text = buffer.clone();
                self.score = next.key();
                self.seen.insert(buffer);
                // Like the C++ driver, a reported result does not also
                // spawn a restart entry.
                return Step::Found;
            }
        }

        if self.restart > 0.0 && next.ch == b' ' && next.node != self.index.root() {
            let total = self.index.total();
            let entry = Next::new(
                next.crumb,
                next.scale * next.count as f64 / total as f64 * self.restart,
                Choice { ch: next.ch, count: total, next: self.index.root() },
                next.state,
            );
            self.nexts.push(score_key(entry.key()), entry);
        }

        Step::Continue
    }
}

enum Step {
    Found,
    Continue,
    Exhausted,
}
