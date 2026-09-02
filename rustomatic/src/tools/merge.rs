//! Merge several indexes into one, dropping rare phrases (`merge-indexes`).

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::io::{self, Write};
use std::sync::Arc;

use crate::index::{Index, IndexError, IndexWalker, IndexWriter};

/// Wraps an [`IndexWriter`], only passing through phrases whose total count
/// (summed over every chain sharing that word-boundary prefix) reaches the
/// cutoff. Counts of dropped phrases roll up into their parent phrase.
pub struct FrequencyCutoffWriter<W: Write> {
    output: IndexWriter<W>,
    cutoff: i64,
    output_same: usize,
    saved: Vec<u8>,
    /// `(prefix length ending after a space, accumulated count)`.
    words: Vec<(usize, i64)>,
}

impl<W: Write> FrequencyCutoffWriter<W> {
    pub fn new(output: IndexWriter<W>, cutoff: i64) -> FrequencyCutoffWriter<W> {
        FrequencyCutoffWriter { output, cutoff, output_same: 0, saved: Vec::new(), words: vec![(0, 0)] }
    }

    /// Feed the next string (in sorted order); `same` may underestimate the
    /// prefix shared with the previous string.
    pub fn next(&mut self, text: &[u8], mut same: usize, count: i64) -> io::Result<()> {
        while same < self.saved.len() && same < text.len() && text[same] == self.saved[same] {
            same += 1;
        }
        self.unwind(same)?;
        self.saved.truncate(same);
        self.saved.extend_from_slice(&text[same..]);
        for (i, &b) in text.iter().enumerate().skip(same) {
            if b == b' ' {
                self.words.push((i + 1, 0));
            }
        }
        if let Some(last) = self.words.last_mut() {
            last.1 += count;
        }
        Ok(())
    }

    fn unwind(&mut self, same: usize) -> io::Result<()> {
        while self.words.last().map(|w| w.0 > same).unwrap_or(false) {
            let (len, count) = self.words.pop().unwrap();
            self.saved.truncate(len);
            self.output_same = self.output_same.min(self.saved.len());
            let parent_len = self.words.last().map(|w| w.0).unwrap_or(0);
            if count >= self.cutoff || (count > 0 && self.output_same == len) {
                self.output.next(&self.saved, self.output_same, count)?;
                self.output_same = parent_len;
            } else {
                if let Some(parent) = self.words.last_mut() {
                    parent.1 += count;
                }
                self.output_same = self.output_same.min(parent_len);
            }
        }
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<W> {
        self.unwind(0)?;
        self.output.finish()
    }
}

struct Entry {
    walker: IndexWalker,
}

impl PartialEq for Entry {
    fn eq(&self, other: &Entry) -> bool {
        self.walker.text() == other.walker.text()
    }
}
impl Eq for Entry {}
impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Entry) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Entry {
    // Reversed so the BinaryHeap pops the smallest text first.
    fn cmp(&self, other: &Entry) -> Ordering {
        other.walker.text().cmp(&self.walker.text())
    }
}

/// Merge `indexes` into a single index written to `out`, keeping only
/// phrases with a total count of at least `cutoff`.
pub fn merge_indexes<W: Write>(indexes: Vec<Arc<Index>>, cutoff: i64, out: W) -> Result<W, MergeError> {
    let mut heap = BinaryHeap::new();
    for index in indexes {
        let walker = IndexWalker::all(index)?;
        if walker.text().is_some() {
            heap.push(Entry { walker });
        }
    }
    let mut writer = FrequencyCutoffWriter::new(IndexWriter::new(out), cutoff);
    while let Some(mut entry) = heap.pop() {
        {
            let text = entry.walker.text().expect("exhausted walkers are not queued");
            writer.next(text, entry.walker.same, entry.walker.count)?;
        }
        entry.walker.advance()?;
        if entry.walker.text().is_some() {
            heap.push(entry);
        }
    }
    Ok(writer.finish()?)
}

#[derive(Debug)]
pub enum MergeError {
    Io(io::Error),
    Index(IndexError),
}

impl std::fmt::Display for MergeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MergeError::Io(e) => write!(f, "{}", e),
            MergeError::Index(e) => write!(f, "{}", e),
        }
    }
}

impl std::error::Error for MergeError {}

impl From<io::Error> for MergeError {
    fn from(e: io::Error) -> Self {
        MergeError::Io(e)
    }
}

impl From<IndexError> for MergeError {
    fn from(e: IndexError) -> Self {
        MergeError::Index(e)
    }
}
