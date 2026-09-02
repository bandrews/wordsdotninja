//! A radix heap: a priority queue for *monotone* workloads, where every key
//! pushed is no better than the key most recently popped. The best-first
//! search has exactly this property (a child's frequency never exceeds its
//! parent's, and restarts only scale scores down), which lets the queue run
//! in amortized O(1) per operation with mostly sequential memory access,
//! unlike a binary heap whose sift operations touch O(log n) random cache
//! lines.
//!
//! Keys are `u64` and the queue pops the *smallest* key; callers map scores
//! to keys so that a higher score is a smaller key (see [`score_key`]).
//! Elements are kept in 65 buckets by the position of the most significant
//! bit in which their key differs from the last popped key; bucket 0 holds
//! keys equal to it. Popping from an empty bucket 0 redistributes the first
//! non-empty bucket, whose elements all move to strictly lower buckets, so
//! each element is moved at most 64 times overall.

/// Map a positive score to a key so that larger scores give smaller keys.
/// The bit pattern of a non-negative IEEE double is monotone in its value.
#[inline]
pub fn score_key(score: f64) -> u64 {
    debug_assert!(score >= 0.0);
    u64::MAX - score.to_bits()
}

pub struct RadixHeap<T> {
    buckets: Vec<Vec<(u64, T)>>,
    last: u64,
    len: usize,
}

impl<T> Default for RadixHeap<T> {
    fn default() -> Self {
        RadixHeap::new()
    }
}

impl<T> RadixHeap<T> {
    pub fn new() -> RadixHeap<T> {
        RadixHeap { buckets: (0..65).map(|_| Vec::new()).collect(), last: 0, len: 0 }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    fn bucket_of(last: u64, key: u64) -> usize {
        (64 - (key ^ last).leading_zeros()) as usize
    }

    /// Insert `item` with `key`. `key` must be >= the last popped key.
    #[inline]
    pub fn push(&mut self, key: u64, item: T) {
        debug_assert!(key >= self.last, "radix heap keys must be monotone");
        let b = Self::bucket_of(self.last, key);
        self.buckets[b].push((key, item));
        self.len += 1;
    }

    /// Remove and return an item with the smallest key.
    pub fn pop(&mut self) -> Option<(u64, T)> {
        if self.len == 0 {
            return None;
        }
        if self.buckets[0].is_empty() {
            self.redistribute();
        }
        self.len -= 1;
        self.buckets[0].pop()
    }

    /// Move the contents of the first non-empty bucket into lower buckets,
    /// relative to its minimum key (which becomes the new `last`).
    #[cold]
    fn redistribute(&mut self) {
        let i = (1..65).find(|&i| !self.buckets[i].is_empty()).expect("non-empty heap");
        let mut bucket = std::mem::take(&mut self.buckets[i]);
        let min = bucket.iter().map(|(k, _)| *k).min().expect("non-empty bucket");
        self.last = min;
        for (key, item) in bucket.drain(..) {
            let b = Self::bucket_of(min, key);
            debug_assert!(b < i);
            self.buckets[b].push((key, item));
        }
        // Keep the (now empty) allocation for reuse.
        self.buckets[i] = bucket;
    }

    /// Approximate heap memory used, in bytes.
    pub fn memory_bytes(&self) -> usize {
        self.buckets.iter().map(|b| b.capacity()).sum::<usize>() * std::mem::size_of::<(u64, T)>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_key_orders_larger_scores_first() {
        assert!(score_key(2.0) < score_key(1.0));
        assert!(score_key(1e-9) < score_key(0.0));
        assert!(score_key(1.0000001) < score_key(1.0));
        assert_eq!(score_key(3.5), score_key(3.5));
    }

    #[test]
    fn pops_in_nondecreasing_key_order() {
        let mut h = RadixHeap::new();
        // Monotone workload: push keys >= the last popped.
        let mut seed: u64 = 12345;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut last = 0u64;
        let mut pushed = 0usize;
        let mut popped = Vec::new();
        for round in 0..20_000 {
            let key = last + rnd() % 1000;
            h.push(key, round);
            pushed += 1;
            if rnd() % 3 == 0 {
                let (k, _) = h.pop().unwrap();
                assert!(k >= last);
                last = k;
                popped.push(k);
            }
        }
        while let Some((k, _)) = h.pop() {
            assert!(k >= last);
            last = k;
            popped.push(k);
        }
        assert_eq!(popped.len(), pushed);
        assert!(h.is_empty());
    }

    #[test]
    fn equal_keys_and_extremes() {
        let mut h = RadixHeap::new();
        h.push(0, 'a');
        h.push(0, 'b');
        h.push(u64::MAX, 'z');
        h.push(7, 'c');
        assert_eq!(h.len(), 4);
        let mut out: Vec<(u64, char)> = Vec::new();
        while let Some(x) = h.pop() {
            out.push(x);
        }
        let keys: Vec<u64> = out.iter().map(|(k, _)| *k).collect();
        assert_eq!(keys, vec![0, 0, 7, u64::MAX]);
        assert_eq!(out[3].1, 'z');
    }

    #[test]
    fn scores_pop_in_decreasing_order() {
        let mut h = RadixHeap::new();
        let scores = [5.0, 1e-8, 3.0, 3.0, 2.5e6, 0.5];
        for (i, s) in scores.iter().enumerate() {
            h.push(score_key(*s), i);
        }
        let mut prev = f64::INFINITY;
        while let Some((k, i)) = h.pop() {
            assert_eq!(k, score_key(scores[i]));
            assert!(scores[i] <= prev);
            prev = scores[i];
        }
    }
}
