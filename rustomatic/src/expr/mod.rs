//! The Nutrimatic pattern language.
//!
//! ```text
//! Expr    := Branch ('|' Branch)*
//! Branch  := Factor ('&' Factor)*
//! Factor  := Piece*
//! Piece   := Atom ('*' | '+' | '?' | '{' n '}' | '{' n ',' '}' | '{' n ',' m '}')?
//! Atom    := '"' Expr '"'            exact match: no implicit spaces inside
//!          | '(' Expr ')'
//!          | '<' Piece* '>'          anagram: the pieces in any order
//!          | '[' '^'? Class+ ']'     character set, with 'x-y' ranges
//!          | Class
//! Class   := [a-z0-9 ]               literal
//!          | '.'                     any letter, digit or space
//!          | '_'                     any letter or digit
//!          | '#'                     any digit
//!          | 'A'                     any letter
//!          | 'C'                     any consonant (including y)
//!          | 'V'                     any vowel (aeiou)
//!          | '-'                     an optional space
//! ```
//!
//! Outside of double quotes, every atom implicitly allows any number of
//! spaces before and after it, so `cat` matches `c a t` and `cat`. Inside
//! quotes spaces must be written explicitly.

mod anagram;
mod compile;
mod parse;

pub(crate) use anagram::{build_anagram, build_letter_pool, PoolMode};
pub(crate) use compile::determinize;
pub use compile::{compile, compile_with_limits, ExprError, Limits};
pub use parse::{parse_char_class, Parser};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automata::Dfa;

    fn dfa(expr: &str) -> Dfa {
        compile(expr).unwrap_or_else(|e| panic!("{:?}: {}", expr, e))
    }

    fn check(expr: &str, yes: &[&str], no: &[&str]) {
        let d = dfa(expr);
        for y in yes {
            assert!(d.accepts_bytes(y.as_bytes()), "{:?} should match {:?}", expr, y);
        }
        for n in no {
            assert!(!d.accepts_bytes(n.as_bytes()), "{:?} should not match {:?}", expr, n);
        }
    }

    #[test]
    fn literals_allow_implicit_spaces_when_unquoted() {
        check("cat", &["cat", "c at", " cat ", "c a t"], &["cats", "ca", "act"]);
        check("\"cat\"", &["cat"], &["c at", " cat", "cat "]);
        check("\"c at\"", &["c at"], &["cat"]);
    }

    #[test]
    fn character_classes() {
        check("\"c.t\"", &["cat", "c t", "c5t"], &["ct", "cAt"]);
        check("\"c_t\"", &["cat", "c5t"], &["c t"]);
        check("\"##\"", &["42"], &["4a", "4"]);
        check("\"A\"", &["q"], &["5", " "]);
        check("\"C\"", &["b", "y"], &["a", "e", "i", "o", "u", "5"]);
        check("\"V\"", &["a", "e", "i", "o", "u"], &["y", "b"]);
        check("\"a-b\"", &["ab", "a b"], &["a  b"]);
        check("\"[abc]\"", &["a", "b", "c"], &["d", "ab"]);
        check("\"[^abc]\"", &["d", "5", " "], &["a", "b", "c", "ab"]);
        check("\"[a-d]\"", &["a", "b", "c", "d"], &["e"]);
        check("\"[0-9a-c]\"", &["0", "9", "a", "c"], &["d"]);
        check("\"[^V]\"", &["b", "5", " "], &["a"]);
        check("\"[AV]\"", &["a", "b"], &["5"]);
        check("\"[#]\"", &["7"], &["a"]);
        check("\"[ a]\"", &[" ", "a"], &["b"]);
    }

    #[test]
    fn quantifiers() {
        check("\"ab*\"", &["a", "ab", "abbb"], &["", "b", "aab"]);
        check("\"ab+\"", &["ab", "abbb"], &["a", "b"]);
        check("\"ab?\"", &["a", "ab"], &["abb"]);
        check("\"a{3}\"", &["aaa"], &["aa", "aaaa"]);
        check("\"a{2,3}\"", &["aa", "aaa"], &["a", "aaaa"]);
        check("\"a{2,}\"", &["aa", "aaaaaa"], &["a"]);
        check("\"a{0}\"", &[""], &["a"]);
        check("\"(ab){2}\"", &["abab"], &["ab", "ababab"]);
        // Quantifiers on unquoted atoms include the implicit spaces.
        check("a{2}", &["aa", "a a", " a  a "], &["a", "aaa"]);
    }

    #[test]
    fn alternation_and_grouping() {
        check("\"cat|dog\"", &["cat", "dog"], &["cog", "catdog"]);
        check("\"(c|d)at\"", &["cat", "dat"], &["bat"]);
        check("\"(cat|dog)s\"", &["cats", "dogs"], &["cat"]);
        check("\"|a\"", &["", "a"], &["b"]);
    }

    #[test]
    fn intersection() {
        check("\"C*t&_*b_*\"", &["bt", "cbt", "bct"], &["bat", "tb", "ct"]);
        check("\"_{5}&_*e_*&_*x_*\"", &["exxxx", "abcex"], &["abcde"]);
        check("\"a&b\"", &[], &["a", "b", ""]);
        check("\"a*&b*\"", &[""], &["a", "b"]);
    }

    #[test]
    fn nested_quotes_and_groups() {
        // The quoted part gets no implicit spaces, the unquoted `t` does.
        check("(\"c a\")t", &["c at", "c a t", "c at "], &["cat", " c at"]);
        check("\"(a|b)c\"", &["ac", "bc"], &["a c"]);
    }

    #[test]
    fn simple_anagrams() {
        check("\"<listen>\"", &["silent", "listen", "enlist", "tinsel"], &["listens", "liste", "lisens"]);
        check("<listen>", &["silent", "tin sel", " enlist "], &["listens"]);
        check("\"<aab>\"", &["aab", "aba", "baa"], &["ab", "abb", "aaab"]);
        check("\"<>\"", &[""], &["a", " "]);
        check("<>", &[""], &["a", " "]);
    }

    #[test]
    fn anagram_with_classes_and_groups() {
        check("\"<a_>\"", &["ab", "ba", "aa", "5a"], &["a", "abc", "a "]);
        check("\"<(ab)c>\"", &["abc", "cab"], &["acb", "bca"]);
        check("\"<(ab)?(cd)?>\"", &["", "ab", "cd", "abcd", "cdab"], &["a", "abab"]);
        check("\"<a+b>\"", &["ab", "ba", "aab", "aaab"], &["b", "aba"]);
        check("\"<(a|b)c>\"", &["ac", "bc", "ca", "cb"], &["ab"]);
        check("\"<aC>\"", &["ab", "ba", "ay"], &["ae"]);
    }

    #[test]
    fn anagram_semantics_are_exact_for_ambiguous_parts() {
        // Parts "ab", "b", "a": every valid rearrangement has length 4.
        // (The C++ implementation also accepted "aba" here.)
        check("\"<(ab)(b)(a)>\"", &["abba", "abab", "baba", "baab", "aabb"], &["aba", "abb", "ab"]);
        check("\"<(ab)(bc)>\"", &["abbc", "bcab"], &["abc", "bcba"]);
    }

    #[test]
    fn anagram_repeated_parts_collapse() {
        check("\"<(ab)(ab)>\"", &["abab"], &["ab", "ababab"]);
        check("\"<a[a]>\"", &["aa"], &["a"]);
    }

    #[test]
    fn anagram_composes_with_other_operators() {
        check("\"<abc>&a_*\"", &["abc", "acb"], &["bac"]);
        check("\"<abc>d\"", &["abcd", "cbad"], &["dabc"]);
        check("\"(<ab>|c)\"", &["ab", "ba", "c"], &["abc"]);
        check("\"<abc>{2}\"", &["abccba", "abcabc"], &["abc"]);
    }

    #[test]
    fn anagram_of_many_distinct_letters_is_fast() {
        let start = std::time::Instant::now();
        let d = dfa("<abcdefghijklmnop>");
        assert!(d.accepts_bytes(b"ponmlkjihgfedcba"));
        assert!(!d.accepts_bytes(b"ponmlkjihgfedcbaa"));
        assert_eq!(d.num_states(), 1 << 16);
        assert!(start.elapsed().as_secs() < 5, "took {:?}", start.elapsed());
    }

    #[test]
    fn following_space_is_the_same_as_concatenating_one() {
        use crate::automata::{Nfa, SPACE};
        for expr in [
            "",
            "\"\"",
            "cat",
            "\"cat\"",
            "<listen>",
            "\"<listen>\"",
            "\"a( b)*\"",
            "\"a( |b)*\"",
            "\"(a|b )*\"",
            "\" *\"",
            "\"a *b?\"",
            "a*&\"_ _*\"",
            "\"(a|ab )( c)?\"",
            "\"a&b\"",
            "\".*\"",
            "cat|\"the dog\"",
        ] {
            let direct = dfa(expr).followed_by_space();
            let general = Nfa::concat(dfa(expr).to_nfa(), Nfa::symbol_set(&[SPACE]));
            let general = Dfa::from_nfa(&general).minimized();
            assert!(Dfa::equivalent(&direct, &general), "{:?}", expr);
            assert_eq!(direct.num_states(), general.num_states(), "{:?}", expr);
        }
    }

    #[test]
    fn letter_pools_match_the_general_construction() {
        // A second part that can't be told apart from a letter at first
        // sight sends the anagram down the general path.
        for (pool, general) in [
            ("<listen>", "<list(e|e)(n|n)>"),
            ("<aab>", "<(a|\"\"a)ab>"),
            ("<[xy][xy]ab>", "<(x|y)(y|x)ab>"),
            ("\"<aab >\"", "\"<a(aa?&__?&a)b >\""),
        ] {
            let (pool, general) = (dfa(pool), dfa(general));
            assert!(Dfa::equivalent(&pool, &general));
            assert_eq!(pool.num_states(), general.num_states());
        }
        // Overlapping sets are not letter pools.
        check("\"<[ab]a>\"", &["aa", "ba", "ab"], &["bb", "a"]);
        check("\"<_a>\"", &["aa", "ba", "ab"], &["bb"]);
        check("\"<a?b>\"", &["b", "ab", "ba"], &["a", ""]);
    }

    #[test]
    fn long_anagrams_are_cheap() {
        // 25 letters of ordinary English: about a million multisets.
        let limits = Limits { max_states: crate::server::DEFAULT_MAX_STATES };
        let start = std::time::Instant::now();
        let d = compile_with_limits("<thequickbrownfoxatehislunchand>", &limits);
        assert!(d.is_err(), "31 letters, 21 of them different, is beyond the limit");
        let d = compile_with_limits("<itwasthebestoftimesitwasth>", &limits).unwrap();
        assert!(d.accepts_bytes(b"it was the best of times it was th"));
        assert!(!d.accepts_bytes(b"it was the best of times it was"));
        assert!(start.elapsed().as_secs() < 5, "took {:?}", start.elapsed());
    }

    #[test]
    fn parse_errors() {
        for bad in ["(", ")", "a)", "[abc", "a{2,1}", "a{3", "<ab", "\"a", "a\"", "Z", "a{300}", "[-a]", "[a-", "?"] {
            assert!(compile(bad).is_err(), "{:?} should fail to parse", bad);
        }
        let err = compile("abc)").unwrap_err();
        assert!(err.to_string().contains(")"), "{}", err);
    }

    #[test]
    fn empty_expression_matches_empty_string() {
        // An empty factor has no atoms, hence no implicit spaces.
        check("", &[""], &[" ", "a"]);
        check("\"\"", &[""], &[" "]);
    }

    #[test]
    fn state_limit_is_enforced() {
        let limits = Limits { max_states: 100 };
        let err = compile_with_limits("<abcdefghijklmnop>", &limits).unwrap_err();
        assert!(err.to_string().contains("complex"), "{}", err);
    }

    /// Brute-force anagram oracle: every interleaving-free concatenation of
    /// the parts in some order.
    fn permutations(parts: &[&str]) -> Vec<String> {
        fn go(rest: &mut Vec<&str>, cur: &mut String, out: &mut Vec<String>) {
            if rest.is_empty() {
                out.push(cur.clone());
                return;
            }
            for i in 0..rest.len() {
                let p = rest.remove(i);
                let len = cur.len();
                cur.push_str(p);
                go(rest, cur, out);
                cur.truncate(len);
                rest.insert(i, p);
            }
        }
        let mut out = Vec::new();
        go(&mut parts.to_vec(), &mut String::new(), &mut out);
        out.sort();
        out.dedup();
        out
    }

    #[test]
    fn anagram_matches_brute_force_permutations() {
        let cases: Vec<Vec<&str>> = vec![
            vec!["a", "b", "c"],
            vec!["ab", "b", "a"],
            vec!["ab", "bc", "c"],
            vec!["a", "a", "ab"],
            vec!["xy", "yx", "x"],
            vec!["ab", "ba", "ab"],
        ];
        let alphabet = ['a', 'b', 'c', 'x', 'y'];
        for parts in cases {
            let expr = format!("\"<{}>\"", parts.iter().map(|p| format!("({})", p)).collect::<String>());
            let d = dfa(&expr);
            let valid = permutations(&parts);
            let total_len: usize = parts.iter().map(|p| p.len()).sum();
            // Every string up to total_len over the alphabet: accepted iff valid.
            let mut stack: Vec<String> = vec![String::new()];
            while let Some(s) = stack.pop() {
                let want = valid.binary_search(&s).is_ok();
                assert_eq!(d.accepts_bytes(s.as_bytes()), want, "{} on {:?}", expr, s);
                if s.len() < total_len {
                    for c in alphabet {
                        let mut t = s.clone();
                        t.push(c);
                        stack.push(t);
                    }
                }
            }
        }
    }
}
