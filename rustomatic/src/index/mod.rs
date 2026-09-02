//! The Nutrimatic index format.
//!
//! An index is a trie of byte strings stored with parents *following* their
//! children, so the root node is at the very end of the file. Each node is a
//! table of `(letter, frequency, child-offset)` entries followed by a header
//! byte describing the table's layout. Offsets are measured backwards from the
//! start of the parent node's table to the *end* of the child node.
//!
//! Several node layouts exist to save space (see [`reader`] for the decoder
//! and [`writer`] for the encoder). The format is byte-for-byte compatible with
//! the original C++ implementation, so existing index files can be used as-is.
//!
//! ```text
//! Parent of leaves, byte frequencies:      (letter freq)*            (n[01..1F]        | n 00)
//! Single child immediately preceding:      letter[20-7F]
//! Byte frequency, byte offset:             (letter freq off)*        (n[01..1F]+80     | n 80)
//! Byte frequency, 2-byte offset:           (letter freq off:2)*      (n[01..1F]+A0     | n A0)
//! 2-byte frequency, 2-byte offset:         (letter freq:2 off:2)*    (n[01..1F]+C0     | n C0)
//! 8-byte frequency, 8-byte offset:         (letter freq:8 off:8)*    (n[01..1F]+E0     | n E0)
//! ```

mod reader;
mod walker;
mod writer;

pub use reader::{Choice, Index, IndexError, Node};
pub use walker::IndexWalker;
pub use writer::IndexWriter;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn build(entries: &[(&str, i64)]) -> Vec<u8> {
        let mut sorted: Vec<(&str, i64)> = entries.to_vec();
        sorted.sort();
        let mut w = IndexWriter::new(Vec::new());
        for (s, c) in sorted {
            w.next(s.as_bytes(), 0, c).unwrap();
        }
        w.finish().unwrap()
    }

    fn dump(index: &Arc<Index>) -> Vec<(String, i64)> {
        let mut out = Vec::new();
        let mut w = IndexWalker::all(index.clone()).unwrap();
        while let Some(t) = w.text() {
            out.push((String::from_utf8(t.to_vec()).unwrap(), w.count));
            w.advance().unwrap();
        }
        out
    }

    #[test]
    fn hand_encoded_two_leaves() {
        // "ab" and "ac": node a = [b:1, c:1] in leaf mode, root = single 'a'.
        let bytes = build(&[("ab", 1), ("ac", 1)]);
        assert_eq!(bytes, b"b\x01c\x01\x02a");
        let index = Index::from_bytes(bytes).unwrap();
        assert_eq!(index.total(), 2);
        assert_eq!(dump(&index), vec![("ab".into(), 1), ("ac".into(), 1)]);
    }

    #[test]
    fn single_string_chain() {
        // "abc" x 3: c leaf under b (leaf mode), then single-byte chain nodes.
        let bytes = build(&[("abc", 3)]);
        assert_eq!(bytes, b"c\x03\x01ba");
        let index = Index::from_bytes(bytes).unwrap();
        assert_eq!(index.total(), 3);
        assert_eq!(dump(&index), vec![("abc".into(), 3)]);
    }

    #[test]
    fn single_byte_root_loses_chain_counts() {
        // "a" x 2 and "ab" x 1: node a has own count 2 and a leaf child.
        // node a: [b:1] leaf table -> "b\x01\x01" (ends at pos 3)
        // root: own count 0, single child 'a' ending at the current pos,
        // so it collapses to the one-byte form "a" -- which has nowhere to
        // store a's count. This is a quirk of the format (shared with the
        // C++ reader): the total is taken from the first real table, and
        // strings ending inside the top chain are lost. Real indexes always
        // have a full root table, so this never matters in practice.
        let bytes = build(&[("a", 2), ("ab", 1)]);
        assert_eq!(bytes, b"b\x01\x01a");
        let index = Index::from_bytes(bytes).unwrap();
        assert_eq!(index.total(), 1);
        assert_eq!(dump(&index), vec![("ab".into(), 1)]);
    }

    #[test]
    fn offset_mode_when_parent_has_own_count() {
        // "a" x 1, "ab" x 1, "b" x 1: root has two children so it cannot use
        // the one-byte form; child a has a node (offset) -> mode 0x80.
        let bytes = build(&[("a", 1), ("ab", 1), ("b", 1)]);
        // node a: leaf table [b:1] -> "b\x01\x01" (ends at pos 3)
        // root table at pos 3: a: count 2, offset 3-3=0; b: count 1, no node (0xff)
        assert_eq!(bytes, b"b\x01\x01a\x02\x00b\x01\xff\x82");
        let index = Index::from_bytes(bytes).unwrap();
        assert_eq!(index.total(), 3);
        assert_eq!(dump(&index), vec![("a".into(), 1), ("ab".into(), 1), ("b".into(), 1)]);
    }

    #[test]
    fn wide_counts_and_offsets_roundtrip() {
        // Force 2-byte count modes and long offsets.
        let mut entries = vec![("zz", 70000i64), ("zy", 300), ("a", 1)];
        // Lots of siblings to push offsets past 255 bytes.
        let words: Vec<String> = (0..300).map(|i| format!("m{:03}", i)).collect();
        for w in &words {
            entries.push((w.as_str(), 1));
        }
        let bytes = build(&entries);
        let index = Index::from_bytes(bytes).unwrap();
        let got = dump(&index);
        let mut want: Vec<(String, i64)> = entries.iter().map(|(s, c)| (s.to_string(), *c)).collect();
        want.sort();
        assert_eq!(got, want);
        assert_eq!(index.total(), 70000 + 300 + 1 + 300);
    }

    #[test]
    fn huge_count_uses_eight_byte_mode() {
        let bytes = build(&[("a", 1 << 40), ("b", 5)]);
        let index = Index::from_bytes(bytes).unwrap();
        assert_eq!(index.total(), (1 << 40) + 5);
        assert_eq!(dump(&index), vec![("a".into(), 1 << 40), ("b".into(), 5)]);
    }

    #[test]
    fn walker_reports_same_prefix_length() {
        let bytes = build(&[("ab", 1), ("abc", 1), ("b", 1)]);
        let index = Index::from_bytes(bytes).unwrap();
        let mut w = IndexWalker::all(index).unwrap();
        assert_eq!(w.text(), Some(&b"ab"[..]));
        assert_eq!(w.same, 0);
        w.advance().unwrap();
        assert_eq!(w.text(), Some(&b"abc"[..]));
        assert_eq!(w.same, 2);
        w.advance().unwrap();
        assert_eq!(w.text(), Some(&b"b"[..]));
        assert_eq!(w.same, 0);
        w.advance().unwrap();
        assert_eq!(w.text(), None);
    }

    #[test]
    fn same_hint_may_be_underestimate() {
        let mut w = IndexWriter::new(Vec::new());
        w.next(b"abc", 0, 1).unwrap();
        w.next(b"abd", 0, 1).unwrap(); // same=0 hint, real shared prefix 2
        w.next(b"abd", 2, 4).unwrap(); // repeated string accumulates
        let bytes = w.finish().unwrap();
        let index = Index::from_bytes(bytes).unwrap();
        assert_eq!(dump(&index), vec![("abc".into(), 1), ("abd".into(), 5)]);
    }

    #[test]
    fn children_in_range_filters_letters() {
        let bytes = build(&[("a", 1), ("b", 2), ("c", 3)]);
        let index = Index::from_bytes(bytes).unwrap();
        let mut kids = Vec::new();
        let rem = index.children_in_range(index.root(), 6, b'b', b'b', &mut kids).unwrap();
        assert_eq!(kids.len(), 1);
        assert_eq!(kids[0].ch, b'b');
        assert_eq!(rem, 4);
    }

    #[test]
    fn corrupt_index_is_an_error() {
        assert!(Index::from_bytes(vec![0x00]).is_err());
        assert!(Index::from_bytes(vec![0x05]).is_err());
    }

    #[test]
    fn real_12dicts_index_if_present() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../data/12dicts.index");
        if !std::path::Path::new(path).exists() {
            eprintln!("skipping: {} not found", path);
            return;
        }
        let index = Index::open(path).unwrap();
        assert!(index.total() > 0);
        let mut w = IndexWalker::all(index.clone()).unwrap();
        let mut n = 0;
        let mut prev: Vec<u8> = Vec::new();
        while let Some(t) = w.text() {
            assert!(t > &prev[..], "walk must be sorted");
            assert!(w.count > 0);
            prev = t.to_vec();
            n += 1;
            w.advance().unwrap();
        }
        assert!(n > 10000, "expected many entries, got {}", n);
    }
}
