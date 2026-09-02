//! Index construction utilities: ports of `make-index`, `merge-indexes` and
//! `remove-markup`.

pub mod make_index;
pub mod markup;
pub mod merge;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{Index, IndexWalker, IndexWriter};
    use std::sync::Arc;

    fn dump(index: &Arc<Index>) -> Vec<(String, i64)> {
        let mut out = Vec::new();
        let mut w = IndexWalker::all(index.clone()).unwrap();
        while let Some(t) = w.text() {
            out.push((String::from_utf8_lossy(t).into_owned(), w.count));
            w.advance().unwrap();
        }
        out
    }

    #[test]
    fn line_to_chains_windows_at_word_boundaries() {
        // Every suffix starting at a word boundary, up to 40 bytes.
        let chains = make_index::chains_for_line(b"Hello, World's end!\n");
        assert_eq!(chains, vec![b"hello worlds end ".to_vec(), b"worlds end ".to_vec(), b"end ".to_vec()]);
    }

    #[test]
    fn long_lines_are_split_into_windows() {
        let line = "a".repeat(45) + "\n";
        let chains = make_index::chains_for_line(line.as_bytes());
        // 40 'a's fill the window; there is no space, so all but the last
        // byte are dropped and the remaining 5 'a's plus a space follow.
        assert_eq!(chains[0], "a".repeat(40).into_bytes());
        assert_eq!(chains[1], b"aaaaa ".to_vec());
        assert_eq!(chains.len(), 2);
    }

    #[test]
    fn make_index_from_text_counts_titles_ten_times() {
        let text = b"BEGIN ARTICLE: Cat\nthe cat sat\nEND ARTICLE: Cat\n<doc id=\"1\">\nDog\nthe dog\n</doc>\n";
        let mut chains = Vec::new();
        make_index::collect_chains(&text[..], &mut chains, |_| Ok(())).unwrap();
        let mut w = IndexWriter::new(Vec::new());
        chains.sort();
        for c in &chains {
            w.next(c, 0, 1).unwrap();
        }
        let index = Index::from_bytes(w.finish().unwrap()).unwrap();
        let got = dump(&index);
        assert!(got.contains(&("cat ".to_string(), 10)), "{:?}", got);
        assert!(got.contains(&("dog ".to_string(), 11)), "{:?}", got);
        assert!(got.contains(&("the cat sat ".to_string(), 1)));
        assert!(got.contains(&("cat sat ".to_string(), 1)));
        assert!(got.contains(&("sat ".to_string(), 1)));
        assert!(!got.iter().any(|(t, _)| t.contains("article")));
    }

    fn build(entries: &[(&str, i64)]) -> Arc<Index> {
        let mut sorted: Vec<(&str, i64)> = entries.to_vec();
        sorted.sort();
        let mut w = IndexWriter::new(Vec::new());
        for (s, c) in sorted {
            w.next(s.as_bytes(), 0, c).unwrap();
        }
        Index::from_bytes(w.finish().unwrap()).unwrap()
    }

    #[test]
    fn merge_sums_counts_and_applies_cutoff() {
        let a = build(&[("the cat ", 2), ("the dog ", 1), ("a ", 5)]);
        let b = build(&[("the cat ", 3), ("the cow ", 1), ("b ", 1)]);
        let out = merge::merge_indexes(vec![a, b], 3, Vec::new()).unwrap();
        let merged = Index::from_bytes(out).unwrap();
        let got = dump(&merged);
        // "the cat " has 5 >= 3: kept. "the dog "/"the cow " have 1 each:
        // dropped, but their counts roll up into "the " which then has 7.
        assert_eq!(got, vec![("a ".into(), 5), ("the ".into(), 2), ("the cat ".into(), 5)], "{:?}", got);
    }

    #[test]
    fn merge_with_cutoff_one_keeps_everything() {
        // ("a " keeps the root a full table; see the index format quirk.)
        let a = build(&[("x y ", 1), ("x ", 1), ("a ", 1)]);
        let b = build(&[("x z ", 1)]);
        let out = merge::merge_indexes(vec![a, b], 1, Vec::new()).unwrap();
        let merged = Index::from_bytes(out).unwrap();
        assert_eq!(dump(&merged), vec![("a ".into(), 1), ("x ".into(), 1), ("x y ".into(), 1), ("x z ".into(), 1)]);
    }

    #[test]
    fn markup_removal_matches_cpp_tool() {
        // Expected text captured from the original remove-markup binary.
        let text = "'''Cat''' is a <ref name=\"x\">source</ref> [[animal|creature]] {{cite}} &amp; [http://x.org link] pet.<!-- c -->\n\
Piped [[a|b|c]] and plain [[dog]] and [[File:x.jpg|thumb|A caption]] and [[fr:chat]] end.\n\
{| class=\"wikitable\"\n\
| cell || cell2\n\
|}\n\
<gallery>x</gallery> done <br/> [https://e.org] BEGIN ARTICLE fake";
        let out = markup::strip_markup(text);
        assert_eq!(
            out,
            "'''Cat''' is a  creature     link pet.\n\
Piped c and plain dog and  and  end.\n\
\n\
\x20done    >BEGIN ARTICLE fake"
        );
    }

    #[test]
    fn markup_redirects_are_dropped() {
        let mut out = Vec::new();
        markup::process_xml(
            &b"<mediawiki><page><title>A</title><revision><text>#REDIRECT [[B]]</text></revision></page><page><title>B</title><revision><text>Hi &lt;b&gt;there&lt;/b&gt;</text></revision></page></mediawiki>"[..],
            &mut out,
        )
        .unwrap();
        let s = String::from_utf8(out).unwrap();
        assert!(!s.contains("BEGIN ARTICLE: A"), "{}", s);
        assert!(s.contains("BEGIN ARTICLE: B\nHi  there \nEND ARTICLE: B\n"), "{}", s);
    }
}
