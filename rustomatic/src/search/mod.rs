//! Best-first search over the index, constrained by a filter automaton.
//!
//! The driver explores the trie in decreasing frequency order, keeping a
//! priority queue of `(trie node, filter state)` pairs. Whenever it pops a
//! pair whose filter state is accepting, it reports the corresponding string.
//! Because the trie only holds phrases up to a fixed window length, the
//! driver can also *restart* from the root after a space, multiplying the
//! score by a small penalty; that is how long multi-word phrases are found.

mod driver;
mod filter;
mod format;
mod radix;

pub use driver::{SearchDriver, SearchResult};
pub use filter::{AnagramFilter, ExprFilter, PhoneFilter, SearchFilter};
pub use format::format_g8;
pub use radix::RadixHeap;

/// The restart penalty used by all the original Nutrimatic tools.
pub const DEFAULT_RESTART: f64 = 1e-6;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::compile;
    use crate::index::{Index, IndexWriter};
    use std::sync::Arc;

    fn index_of(entries: &[(&str, i64)]) -> Arc<Index> {
        let mut sorted: Vec<(&str, i64)> = entries.to_vec();
        sorted.sort();
        let mut w = IndexWriter::new(Vec::new());
        for (s, c) in sorted {
            w.next(s.as_bytes(), 0, c).unwrap();
        }
        Index::from_bytes(w.finish().unwrap()).unwrap()
    }

    fn results(index: &Arc<Index>, expr: &str) -> Vec<(String, f64)> {
        let filter = ExprFilter::new(&compile(expr).unwrap());
        let mut driver = SearchDriver::new(index.clone(), Box::new(filter), DEFAULT_RESTART);
        let mut out = Vec::new();
        while let Some(r) = driver.next() {
            out.push((String::from_utf8(r.text.to_vec()).unwrap(), r.score));
        }
        out
    }

    /// Mirrors the C++ test-expr harness: build an index holding `yes` and
    /// `no`, search for `expr`, and require that the first (best) result is
    /// `yes` (or nothing when `yes` is `None`) and that any second result
    /// scores strictly lower.
    fn test_index(expr: &str, yes: Option<&str>, no: Option<&str>) {
        let entries: Vec<(&str, i64)> = yes.into_iter().chain(no).map(|s| (s, 1)).collect();
        let index = index_of(&entries);
        let filter = ExprFilter::new(&compile(expr).unwrap());
        let mut driver = SearchDriver::new(index, Box::new(filter), DEFAULT_RESTART);
        let first = driver.next().map(|r| (String::from_utf8(r.text.to_vec()).unwrap(), r.score));
        match (first, yes) {
            (None, None) => {}
            (None, Some(y)) => panic!("[{}] -> nothing (expected {:?})", expr, y),
            (Some((t, _)), None) => panic!("[{}] -> {:?} (expected nothing)", expr, t),
            (Some((t, score)), Some(y)) => {
                assert_eq!(t, y, "[{}]", expr);
                if let Some(r) = driver.next() {
                    assert!(r.score < score, "[{}] -> extra {:?}", expr, String::from_utf8_lossy(r.text));
                }
            }
        }
    }

    // The ten cases from the original test-expr.cpp, one test each.

    #[test]
    fn orig_1_empty_intersection() {
        test_index("foo&bar", None, Some(" "));
    }

    #[test]
    fn orig_2_chitchat() {
        test_index("\"(((((m?o)?c)?h)?i)t?)_(h(a(t(o(ry?)?)?)?)?)?&_{5,}\" ", Some("chitchat "), Some("itch "));
    }

    #[test]
    fn orig_3_mayim_bialik() {
        test_index(
            "(\"<(-may)?(-sit)?(tit)?(ble)?(com)?(iks)?(ial)?(im-b)?(-mon)?>\"&_{18}) ",
            Some("mayim bialiks sitcom "),
            Some("mayim bialiks common "),
        );
    }

    #[test]
    fn orig_4_new_hampshire() {
        test_index(
            "([aehimnprsw]*&_*a_*&_*e_*&_*h_*&_*i_*&_*m_*&_*n_*&_*p_*&_*r_*&_*s_*&_*w_*) ",
            Some("new hampshire "),
            Some("minesweeper ship "),
        );
    }

    #[test]
    fn orig_5_equuleus() {
        test_index("<eelqsuuu> ", Some("equuleus "), Some("equus "));
    }

    #[test]
    fn orig_6_charlton_heston() {
        test_index(
            "(c?h?a?r?m?&____)(e?l?t?o?n?&____)(c?h?e?s?t?&____)(o?n?e?&__) ",
            Some("charlton heston "),
            Some("charmton heston "),
        );
    }

    #[test]
    fn orig_7_blood_and_whiskey() {
        test_index(
            "(<(cerb)?(ecto)?(lonm)?(ddog)?(fblo)?(iero)?(skey)?(ells)?(dwhi)?(atra)?(subj)?(odan)?(thel)?>&_{24}) ",
            Some("subject of blood and whiskey "),
            Some("subject of blood and whisubj "),
        );
    }

    #[test]
    fn orig_8_thermodynamics() {
        test_index("\"<(cs)(dy)(er)(i)(mo)(n)(th)(__?)>\" ", Some("thermodynamics "), Some("thermodyanmics "));
    }

    #[test]
    fn orig_9_wheat_germ() {
        test_index("(<waterhegm>&_*w_*a_*t_*e_*r_*) ", Some("wheat germ "), Some("merge what "));
    }

    #[test]
    fn orig_10_iceland() {
        test_index(
            "<het><ral><seg><tan><rut><bla><oody><afl><ndi><cin><awe><ter> ",
            Some("the largest natural body of land in ice water "),
            Some("the largest natural body of water in iceland "),
        );
    }

    #[test]
    fn results_come_in_decreasing_score_order() {
        let index = index_of(&[("cat ", 5), ("cot ", 9), ("cut ", 1), ("dog ", 20)]);
        let got = results(&index, "c_t ");
        assert_eq!(got, vec![("cot ".into(), 9.0), ("cat ".into(), 5.0), ("cut ".into(), 1.0)]);
    }

    #[test]
    fn restart_finds_phrases_across_windows() {
        // "hello " and "world " are separate entries; "hello world " is not,
        // but restarting after the space glues them together at a penalty.
        let index = index_of(&[("hello ", 10), ("world ", 10), ("hello there ", 2)]);
        let got = results(&index, "hello world ");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, "hello world ");
        assert!(got[0].1 < 1.0, "restart penalty applied: {}", got[0].1);
        // scale = count("hello ") / total * restart; the "hello " node's
        // count (12) includes "hello there ".
        assert!((got[0].1 - 12.0 / 22.0 * 1e-6 * 10.0).abs() < 1e-15);
    }

    #[test]
    fn restart_can_be_disabled() {
        let index = index_of(&[("hello ", 10), ("world ", 10)]);
        let filter = ExprFilter::new(&compile("hello world ").unwrap());
        let mut driver = SearchDriver::new(index, Box::new(filter), 0.0);
        assert!(driver.next().is_none());
    }

    #[test]
    fn duplicates_via_restart_are_suppressed() {
        // "a b " exists directly and can also be assembled from "a " + "b ".
        let index = index_of(&[("a b ", 3), ("a ", 4), ("b ", 4)]);
        let got = results(&index, "a b ");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0], ("a b ".into(), 3.0));
    }

    #[test]
    fn step_budget_is_reported() {
        let index = index_of(&[("aaaa ", 1), ("aaab ", 1), ("aaba ", 1), ("abaa ", 1)]);
        let filter = ExprFilter::new(&compile("a* ").unwrap());
        let mut driver = SearchDriver::new(index, Box::new(filter), 0.0);
        let before = driver.steps();
        assert!(driver.next().is_some());
        assert!(driver.steps() > before);
        while driver.next().is_some() {}
        assert!(driver.is_done());
    }

    #[test]
    fn anagram_filter() {
        let index = index_of(&[("silent ", 3), ("listen ", 2), ("tin sel ", 1), ("listens ", 9), ("lit ", 1)]);
        let mut driver = SearchDriver::new(index, Box::new(AnagramFilter::new(b"listen")), 0.0);
        let mut got = Vec::new();
        while let Some(r) = driver.next() {
            got.push(String::from_utf8(r.text.to_vec()).unwrap());
        }
        assert_eq!(got, vec!["silent ", "listen ", "tin sel "]);
    }

    #[test]
    fn phone_filter() {
        let index = index_of(&[("cat ", 3), ("bat ", 2), ("act ", 1), ("cats ", 9), ("228 ", 1), ("c at ", 1)]);
        let mut driver = SearchDriver::new(index, Box::new(PhoneFilter::new(b"228")), 0.0);
        let mut got = Vec::new();
        while let Some(r) = driver.next() {
            got.push(String::from_utf8(r.text.to_vec()).unwrap());
        }
        assert_eq!(&got[..2], &["cat ", "bat "]);
        let mut rest = got[2..].to_vec();
        rest.sort();
        assert_eq!(rest, vec!["228 ", "act ", "c at "]);
    }

    #[test]
    fn format_matches_printf_g8() {
        assert_eq!(format_g8(20.0), "20");
        assert_eq!(format_g8(1.8417635e-08), "1.8417635e-08");
        assert_eq!(format_g8(0.5), "0.5");
        assert_eq!(format_g8(2898198.0), "2898198");
        assert_eq!(format_g8(123456789.0), "1.2345679e+08");
        assert_eq!(format_g8(0.0001), "0.0001");
        assert_eq!(format_g8(0.00001), "1e-05");
        assert_eq!(format_g8(2.1419964e-06), "2.1419964e-06");
        assert_eq!(format_g8(1.0), "1");
        assert_eq!(format_g8(0.0), "0");
        assert_eq!(format_g8(99999999.0), "99999999");
        assert_eq!(format_g8(999999995.0), "1e+09");
        assert_eq!(format_g8(1.5e-300), "1.5e-300");
        assert_eq!(format_g8(3.0000000001), "3");
        assert_eq!(format_g8(12345.678901), "12345.679");
    }
}
