use std::sync::Arc;

use super::reader::{Choice, Index, IndexError, Node};

/// Enumerates every indexed string under a node in byte order, along with
/// its count. After construction (and after each [`IndexWalker::advance`]),
/// [`IndexWalker::text`] is `Some` until the walk is exhausted.
pub struct IndexWalker {
    index: Arc<Index>,
    buf: Vec<u8>,
    stack: Vec<State>,
    depth: usize,
    /// Number of leading bytes of the current text shared with the previous one.
    pub same: usize,
    /// Count of the current string (always > 0 while `text()` is `Some`).
    pub count: i64,
    done: bool,
}

#[derive(Default)]
struct State {
    choices: Vec<Choice>,
    next: usize,
}

impl IndexWalker {
    pub fn new(index: Arc<Index>, node: Node, count: i64) -> Result<IndexWalker, IndexError> {
        let mut first = State::default();
        index.children(node, count, &mut first.choices)?;
        let mut w =
            IndexWalker { index, buf: Vec::new(), stack: vec![first], depth: 1, same: 0, count: 0, done: false };
        w.advance()?;
        Ok(w)
    }

    /// Walk the whole index.
    pub fn all(index: Arc<Index>) -> Result<IndexWalker, IndexError> {
        let root = index.root();
        let total = index.total();
        IndexWalker::new(index, root, total)
    }

    /// The current string, or `None` once the walk is exhausted.
    #[inline]
    pub fn text(&self) -> Option<&[u8]> {
        if self.done {
            None
        } else {
            Some(&self.buf[..self.depth - 1])
        }
    }

    /// Move to the next string.
    pub fn advance(&mut self) -> Result<(), IndexError> {
        while self.depth > 0 && self.stack[self.depth - 1].next == self.stack[self.depth - 1].choices.len() {
            self.depth -= 1;
            self.stack[self.depth].choices.clear();
        }
        if self.depth == 0 {
            self.done = true;
            self.same = 0;
            self.count = 0;
            return Ok(());
        }

        self.same = self.depth - 1;
        loop {
            self.depth += 1;
            if self.depth > self.stack.len() {
                self.stack.push(State::default());
            }
            let (parents, children) = self.stack.split_at_mut(self.depth - 1);
            let parent = &mut parents[self.depth - 2];
            let child = &mut children[0];
            let choice = parent.choices[parent.next];
            parent.next += 1;
            child.next = 0;
            debug_assert!(child.choices.is_empty());
            self.count = self.index.children(choice.next, choice.count, &mut child.choices)?;
            if self.buf.len() < self.depth {
                self.buf.resize(self.depth, 0);
            }
            self.buf[self.depth - 2] = choice.ch;
            if self.count != 0 {
                break;
            }
        }
        debug_assert!(self.count > 0);
        Ok(())
    }
}
