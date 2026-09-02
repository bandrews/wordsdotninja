//! A binary max-heap that reproduces libstdc++'s `std::priority_queue`
//! element ordering exactly (including the order in which equal-priority
//! items are popped). This keeps rustomatic's output identical to the C++
//! tools even when many results share a score.

/// The ordering used by a [`StdHeap`]. Implemented by zero-sized types so
/// the comparison inlines (a `fn` pointer would not).
pub trait Less<T> {
    /// True when `a` has lower priority than `b`.
    fn less(&self, a: &T, b: &T) -> bool;
}

impl<T, F: Fn(&T, &T) -> bool> Less<T> for F {
    #[inline(always)]
    fn less(&self, a: &T, b: &T) -> bool {
        self(a, b)
    }
}

pub struct StdHeap<T, L: Less<T>> {
    data: Vec<T>,
    less: L,
}

impl<T: Copy, L: Less<T>> StdHeap<T, L> {
    pub fn new(less: L) -> StdHeap<T, L> {
        StdHeap { data: Vec::new(), less }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// `std::priority_queue::push`: append then `std::push_heap`.
    #[inline]
    pub fn push(&mut self, value: T) {
        self.data.push(value);
        let hole = self.data.len() - 1;
        self.push_heap(hole, 0, value);
    }

    /// `std::priority_queue::top` + `pop`: `std::pop_heap` then `pop_back`.
    #[inline]
    pub fn pop(&mut self) -> Option<T> {
        let len = self.data.len();
        if len == 0 {
            return None;
        }
        if len == 1 {
            return self.data.pop();
        }
        // pop_heap: the last element fills the hole left at the top.
        let top = self.data[0];
        let value = self.data[len - 1];
        self.data.pop();
        self.adjust_heap(0, len - 1, value);
        Some(top)
    }

    /// libstdc++ `__push_heap`.
    #[inline]
    fn push_heap(&mut self, mut hole: usize, top: usize, value: T) {
        let data = &mut self.data[..];
        debug_assert!(hole < data.len());
        let mut parent = (hole.wrapping_sub(1)) / 2;
        // SAFETY: `hole < data.len()` on entry and `parent < hole` whenever
        // `hole > top >= 0`, so every index below is in bounds.
        unsafe {
            while hole > top && self.less.less(data.get_unchecked(parent), &value) {
                *data.get_unchecked_mut(hole) = *data.get_unchecked(parent);
                hole = parent;
                parent = (hole.wrapping_sub(1)) / 2;
            }
            *data.get_unchecked_mut(hole) = value;
        }
    }

    /// libstdc++ `__adjust_heap`.
    #[inline]
    fn adjust_heap(&mut self, mut hole: usize, len: usize, value: T) {
        let top = hole;
        let mut second = hole;
        {
            let data = &mut self.data[..];
            debug_assert!(len <= data.len() && hole < len);
            // SAFETY: the loop maintains `second < len` (`second` is at most
            // `2 * ((len - 1) / 2 - 1) + 2 <= len - 1` inside the loop, and
            // `2 * ((len - 2) / 2 + 1) - 1 <= len - 1` in the tail case), and
            // `hole` only ever takes former values of `second`.
            unsafe {
                while second < (len - 1) / 2 {
                    second = 2 * (second + 1);
                    if self.less.less(data.get_unchecked(second), data.get_unchecked(second - 1)) {
                        second -= 1;
                    }
                    *data.get_unchecked_mut(hole) = *data.get_unchecked(second);
                    hole = second;
                }
                if len & 1 == 0 && second == (len - 2) / 2 {
                    second = 2 * (second + 1);
                    *data.get_unchecked_mut(hole) = *data.get_unchecked(second - 1);
                    hole = second - 1;
                }
            }
        }
        self.push_heap(hole, top, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pops_in_priority_order() {
        let mut h = StdHeap::new(|a: &(i32, u32), b: &(i32, u32)| a.0 < b.0);
        for (i, v) in [5, 1, 9, 3, 9, 7, 2, 8, 6, 4, 0, 9].iter().enumerate() {
            h.push((*v, i as u32));
        }
        let mut out = Vec::new();
        while let Some((v, _)) = h.pop() {
            out.push(v);
        }
        assert_eq!(out, vec![9, 9, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0]);
        assert_eq!(h.len(), 0);
    }

    #[test]
    fn tie_order_matches_libstdcxx() {
        // Sequences obtained from a C++ program (g++/libstdc++) using
        // std::priority_queue with pairs compared on .first only.
        let mut h = StdHeap::new(|a: &(i32, char), b: &(i32, char)| a.0 < b.0);
        for c in ['a', 'b', 'c', 'd', 'e', 'f'] {
            h.push((1, c));
        }
        let mut out = String::new();
        while let Some((_, c)) = h.pop() {
            out.push(c);
        }
        assert_eq!(out, "acfebd");

        let mut r = StdHeap::new(|a: &(i32, char), b: &(i32, char)| a.0 < b.0);
        let keys = [3, 1, 3, 2, 3, 1, 2, 3, 1, 2, 2, 3];
        let mut out = String::new();
        for (i, &k) in keys.iter().enumerate() {
            r.push((k, (b'a' + i as u8) as char));
            if i % 4 == 3 {
                out.push(r.pop().unwrap().1);
            }
        }
        while let Some((_, c)) = r.pop() {
            out.push(c);
        }
        assert_eq!(out, "achelgkdjbif");
    }
}
