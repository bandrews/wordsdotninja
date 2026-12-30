use std::sync::Arc;

use super::parse::ANY_LETTER;
use super::*;
use crate::index::{Index, IndexWriter};
use crate::search::{ExprFilter, SearchDriver, SearchFilter};

fn query(pattern: &str, options: &TeaOptions) -> TeaQuery {
    compile_tea(pattern, options, &Limits::default(), 64 << 20).unwrap_or_else(|e| panic!("{:?}: {}", pattern, e))
}

/// Run a filter over a dictionary entry.
fn accepts(query: &TeaQuery, entry: &str) -> bool {
    fn run(f: &dyn SearchFilter, text: &str) -> bool {
        let end = text.bytes().try_fold(f.start(), |s, b| f.transition(s, b));
        end.is_some_and(|s| f.is_accepting(s))
    }
    let text = format!("{} ", entry);
    match &query.compiled {
        Compiled::Dfa(dfa) => run(&ExprFilter::new(dfa), &text),
        Compiled::Vars(filter) => run(filter.as_ref(), &text),
    }
}

fn check_with(options: &TeaOptions, pattern: &str, yes: &[&str], no: &[&str]) {
    let q = query(pattern, options);
    for y in yes {
        assert!(accepts(&q, y), "{:?} should find {:?}", pattern, y);
    }
    for n in no {
        assert!(!accepts(&q, n), "{:?} should not find {:?}", pattern, n);
    }
}

fn check(pattern: &str, yes: &[&str], no: &[&str]) {
    check_with(&TeaOptions::default(), pattern, yes, no);
}

fn error(pattern: &str) -> String {
    match compile_tea(pattern, &TeaOptions::default(), &Limits::default(), 64 << 20) {
        Ok(_) => panic!("{:?} should be an error", pattern),
        Err(e) => e.to_string(),
    }
}

/// Every example in the table on http://www.crosswordman.com/tea.html.
#[test]
fn feature_table_examples() {
    check(".l...r.n", &["electron"], &["electrons", "elector"]);
    check(".e.[jklm].r.", &["perjury", "deplore"], &["deform"]);
    check(".e.y.r*", &["dehydrate"], &["dehydr ate7", "hydrate"]);
    check(";lobikes", &["obelisk"], &["obelisks", "bikes"]);
    check(";diners[ai]", &["insider", "sardine"], &["diners", "dinners"]);
    check(";opqr*", &["propinquity"], &["proper"]);
    check("g......;tangier", &["granite"], &["ingrate", "grating"]);
    check("*;aehirlp", &["hailer", "harelip"], &["hailers", "hall"]);
    check("*;rexagdoni", &["organdie"], &["organdies"]);
    check("...-..-.....", &["fly by night"], &["flybynight", "flyb y night"]);
    check("*@@@@@*", &["miaoued"], &["miaowed"]);
    check("p*(;kea)*t", &["parakeet"], &["packet", "parrot"]);
    check(";aefgiln & !*ing", &["finagle"], &["leafing"]);
    check(".112.....12", &["coordinator"], &["coordinates", "abbcdefghbd"]);
    check("123454321", &["rotavator"], &["rotavates", "malayalam"]);
    check(";1122334455", &["arraigning"], &["arraignment", "aarrrriigg"]);
}

/// The worked examples in the TEA tutorial, steps 1.1 to 1.10.
#[test]
fn tutorial_examples() {
    check(".u...y....", &["eucalyptus"], &["eucalypts"]);
    check("?u???y????", &["eucalyptus"], &["eucalypts"]);
    check(";poorbuilt", &["politburo"], &["politburos", "poorbuild"]);
    check(";?printed", &["intrepid"], &["printed"]);
    check(";.printed", &["intrepid"], &["printed"]);
    check(";[ai]printed", &["intrepid"], &["printed", "printeds"]);
    check("q[^u]....", &["qwerty"], &["quaint"]);
    check("*gry", &["angry", "hungry", "gry"], &["gryphon"]);
    check_with(
        &TeaOptions { max_length: Some(8), ..Default::default() },
        ";aeiou*",
        &["sequoia", "aeiou"],
        &["education", "aeio"],
    );
    check("*.....;bdeillu", &["bullied", "illude"], &["bill", "bullies"]);
    check_with(
        &TeaOptions { min_length: Some(7), ..Default::default() },
        "*;rginsroag",
        &["grosgrain", "roaring"],
        &["groans", "grosgrains"],
    );
    check("12213..3.", &["toothache"], &["toothaches"]);
    check(".h..o.o.he.", &["philosopher"], &[]);
    check("1234321", &["deified"], &["defined"]);
    check("12341234", &["couscous"], &["cousouco"]);
    check("##@@##@@##", &["treadsouth"], &["eucalyptus"]);
    let scotland = TeaOptions { macro_at: "[scotland]".into(), macro_hash: "[^scotland]".into(), ..Default::default() };
    check_with(&scotland, "###@@@@@@@", &["ghiscotdna"], &["ghiscotdnb", "scotlandna"]);
    check_with(&scotland, "#@@", &["ran", "eat"], &["cat", "err"]);
    check("..... ... i..", &["break the ice"], &["breaks the ice", "breakthe ice", "breaktheice"]);
    check("earth* | *earth", &["earthquake", "unearth", "earth"], &["hearths"]);
    check(";*abcde & !*ed", &["abecedary", "back dates"], &["backed", "barricaded", "abcd"]);
    // Subpatterns: an anagram inside a template, a template inside an
    // anagram (whose letters stay together), and nesting.
    check("(;copeis)...", &["episcopal"], &["palepisco", "episcopa"]);
    check(";copeis...", &["episcopal", "palepisco"], &["episcopa"]);
    check(";quarry(...)", &["reliquary"], &["relqiuary", "quarry"]);
    check(";quarry...", &["reliquary", "relqiuary"], &["quarry"]);
    check("(;co(pe)is)...", &["pecoisabc"], &["episcopal"]);
    check(";q(u(;ra))y(...)", &["quarabcy", "yabcuarq"], &["qaurabcy"]);
}

#[test]
fn spaces_only_matter_when_asked_for() {
    check("breaktheice", &["break the ice", "breaktheice"], &["break the ices"]);
    check("break*", &["break the ice"], &[]);
    check("break *", &["break up"], &["break the ice", "breakup"]);
    check(" ;codethemorse ", &["the morse code"], &[]);
    // Punctuation in one pattern doesn't make the other one exact.
    check("*k the * & *eice", &["break the ice"], &["break these"]);
    check("(break|make) the ice", &["break the ice", "make the ice"], &["breakthe ice"]);
    check("fly-(by-|at-)night", &["fly by night", "fly at night"], &["fly night", "flyby night"]);
    check("g...... t.;tangier to", &["granite to"], &["granit eto"]);
    // Every other mark is a word break, and an apostrophe is nothing.
    check("don't know", &["dont know"], &["don t know", "dontknow"]);
    check("...'.", &["dont"], &["do nt"]);
    check("oh, no", &["oh no"], &["ohno"]);
}

#[test]
fn templates_take_letters_from_the_anagram() {
    check("*;abc", &["a", "cab", "ba"], &["aa", "cabs"]);
    check("..;abc", &["ab", "cb"], &["abc", "aa"]);
    check("*;ab.", &["ab", "bax", "x"], &["xy", "abxy"]);
    // A wildcard in the anagram: all of its letters, and more if needed.
    check("a*;bc*", &["abc", "ascrib"], &["ab", "cab"]);
}

#[test]
fn logical_operators() {
    check("!*s", &["cat", "sat"], &["cats"]);
    check("!!cat", &["cat"], &["dog"]);
    // `!` binds tightest, then `&`, then `|`.
    check("a* & *b | c*", &["ab", "cx"], &["ax", "b"]);
    check("a* & (*b | *c)", &["ab", "ac"], &["ad", "cb"]);
    check("!(a* | *b)", &["cat"], &["at", "cab"]);
    check("!1..1", &["cats"], &["that"]);
    check("1..1 & t*", &["that"], &["cats", "elle", "than"]);
    check("1..1 | c*", &["that", "cats"], &["than"]);
    check("*z | !1..1", &["quiz", "than"], &["that"]);
    check("!(1..1 | *z) & !c*", &["than"], &["that", "quiz", "cats"]);
    // Each pattern has its own variables.
    check("11* & *22", &["eeree", "llss"], &["eerie"]);
}

#[test]
fn subpatterns() {
    check("*(cat|dog)*", &["scatter", "hotdog"], &["cach"]);
    check("*(..e & c*)*", &["ace cream", "cue"], &["ice"]);
    check("c(!a)t", &["cot", "coat"], &["cat"]);
    check(";(the)rms", &["mrthes", "therms"], &["mother", "thrmes"]);
    check(";(ab)c*", &["cab", "xcxabx"], &["acb"]);
    check("*;(ab)c", &["ab", "cab", "c"], &["b", "acb"]);
    check("1(2|3)1", &["aba"], &["aaa", "abc"]);
    check("*(;12)21", &["abba", "xabba", "abab"], &["bbaa", "abaa"]);
}

#[test]
fn letter_variables() {
    check("11", &["aa"], &["ab"]);
    check("12", &["ab"], &["aa"]);
    let loose = TeaOptions { exclusive: false, ..Default::default() };
    check_with(&loose, "123454321", &["malayalam", "rotavator"], &["rotavates"]);
    check_with(&loose, "12", &["ab", "aa"], &[]);
    // A variable may be a letter that is also spelled out.
    check("a1", &["aa", "ab"], &["bb"]);
    // Template and anagram agree on what a variable is.
    check("1..;11b.", &["aba", "aab", "abx", "xax"], &["bac"]);
    check(";1122*", &["toot", "tattoo", "xoxo"], &["tot", "toos"]);
    check(";0011", &["noon"], &["none"]);
}

#[test]
fn macros() {
    check("c@t", &["cat"], &["cyt"]);
    check("#at", &["cat", "yat"], &["eat"]);
    check("c[@y]t", &["cat", "cyt"], &["cbt"]);
    check("c[^@]t", &["cbt"], &["cat"]);
    let options = TeaOptions { macro_at: "(ing|ed)".into(), macro_hash: "un".into(), ..Default::default() };
    check_with(&options, "#*@", &["undoing", "unarmed"], &["unarm"]);
    let looped = TeaOptions { macro_at: "a@".into(), ..Default::default() };
    assert!(compile_tea("@", &looped, &Limits::default(), 1 << 20).is_err());
}

#[test]
fn options_restrict_answers() {
    let words = TeaOptions { phrases: false, ..Default::default() };
    check_with(&words, "ice*", &["iceberg"], &["ice cream"]);
    check_with(&words, "1..1 | ice*", &["that", "iced"], &["tha t", "ice cream"]);
    let six = TeaOptions { min_length: Some(6), max_length: Some(6), ..Default::default() };
    // Lengths count letters, not spaces.
    check_with(&six, "*", &["abcdef", "ab cd ef"], &["abcde", "abcde f g"]);
    check_with(&six, "1*1", &["abcdea"], &["abca"]);
    let backwards = TeaOptions { min_length: Some(7), max_length: Some(6), ..Default::default() };
    assert!(compile_tea("*", &backwards, &Limits::default(), 1 << 20).is_err());
}

#[test]
fn input_is_normalised() {
    check("C\u{2026}T", &["cabct"], &["cat"]);
    check("don\u{2019}t", &["dont"], &["don t"]);
    check("fly\u{2013}by", &["fly by"], &["flyby"]);
}

#[test]
fn errors_explain_themselves() {
    for (pattern, message) in [
        ("", "expected a pattern (at character 1)"),
        ("a &", "expected a pattern (at character 4)"),
        ("| a", "expected a pattern before '|' (at character 1)"),
        (";", "expected letters to rearrange after ';' (at character 2)"),
        (";a;b", "can only have one ';'"),
        ("<listen>", "for an anagram, put ';' before the letters (at character 1)"),
        ("c_t", "use '.' for any letter (at character 2)"),
        ("(ab", "this '(' is never closed (at character 1)"),
        ("ab)", "unexpected ')' (at character 3)"),
        ("[ab", "this '[' is never closed (at character 1)"),
        ("[]", "no letters"),
        ("[a1]", "letter variables can't be used inside a choice list"),
        ("a!b", "'!' must come at the start"),
        ("caf\u{e9}", "use the plain letters a-z (at character 4)"),
        ("(1&2)3", "can't be combined with '&' inside parentheses"),
        ("a(!1)", "can't be combined with '!' inside parentheses"),
        ("a(1;1)", "can't be combined with ';' after a template inside parentheses"),
    ] {
        let got = error(pattern);
        assert!(got.contains(message), "{:?} gave {:?}", pattern, got);
        assert!(!got.contains("position"), "{:?} gave {:?}", pattern, got);
    }
    assert!(error(&"(".repeat(5000)).contains("too long"));
    assert!(error(&"(".repeat(900)).contains("too many nested"));
    assert!(error(&format!("{}a", "[".repeat(900))).contains("too many nested"));
}

#[test]
fn notes_mention_punctuation_the_index_lacks() {
    let notes = |p: &str| query(p, &TeaOptions::default()).notes;
    assert!(notes("..... ... i..").is_empty());
    assert!(notes(";mother-in-law").is_empty());
    assert_eq!(notes("...-..").len(), 1);
    assert!(notes("...-..")[0].contains("'-'"));
    assert_eq!(notes("...'. - ..").len(), 2);
}

#[test]
fn anagram_balances() {
    let balance = |p: &str, answer: &str| query(p, &TeaOptions::default()).balance.and_then(|b| b.describe(answer));
    assert_eq!(balance(";aeiou*", "sequoia").as_deref(), Some("+QS"));
    assert_eq!(balance("*.....;bdeillu", "illude").as_deref(), Some("-B"));
    assert_eq!(balance("*.....;bdeillu", "bullied"), None);
    assert_eq!(balance(";.printed", "intrepid").as_deref(), Some("+I"));
    assert_eq!(balance("*;ab.", "ax").as_deref(), Some("+X -B"));
    assert_eq!(balance(";aefgiln & !*ing", "finagle"), None);
    assert_eq!(balance(";codethemorse", "the morse code"), None);
    assert_eq!(balance(";quarry(...)", "reliquary").as_deref(), Some("+EIL"));
    assert_eq!(balance(";quar(ry)...", "reliquary").as_deref(), Some("+EIL"));
    assert_eq!(balance(";quar(ry|yr)...", "reliquary"), None);
    assert_eq!(balance(";1122", "noon"), None);
    assert_eq!(balance("*ing", "string"), None);
}

/// Search a real (in-memory) index, best first.
fn search(entries: &[(&str, i64)], pattern: &str) -> Vec<String> {
    let mut sorted: Vec<(String, i64)> = entries.iter().map(|(s, c)| (format!("{} ", s), *c)).collect();
    sorted.sort();
    let mut w = IndexWriter::new(Vec::new());
    for (s, c) in &sorted {
        w.next(s.as_bytes(), 0, *c).unwrap();
    }
    fn drain<F: SearchFilter>(mut d: SearchDriver<F>) -> Vec<String> {
        let mut out = Vec::new();
        while let Some(r) = d.next() {
            out.push(String::from_utf8_lossy(r.text).trim_end().to_string());
        }
        out
    }
    let index: Arc<Index> = Index::from_bytes(w.finish().unwrap()).unwrap();
    match query(pattern, &TeaOptions::default()).compiled {
        Compiled::Dfa(dfa) => drain(SearchDriver::new(index, ExprFilter::new(&dfa), 0.0)),
        Compiled::Vars(filter) => drain(SearchDriver::new(index, filter, 0.0)),
    }
}

#[test]
fn searches_an_index() {
    let entries =
        [("noon", 5), ("deed", 9), ("need", 20), ("no on", 1), ("ice", 7), ("break the ice", 3), ("4040", 50)];
    assert_eq!(search(&entries, "1221"), ["deed", "noon", "no on"]);
    assert_eq!(search(&entries, "!1221 & ...."), ["need"]);
    assert_eq!(search(&entries, "*ice"), ["ice", "break the ice"]);
    // Entries are looked up, never strung together.
    assert_eq!(search(&entries, ";icenoon"), Vec::<String>::new());
}

#[test]
fn huge_anagrams_are_refused() {
    let limits = Limits { max_states: crate::server::DEFAULT_MAX_STATES };
    let compile = |pattern: &str| compile_tea(pattern, &TeaOptions::default(), &limits, 1 << 20);
    for pattern in [";abcdefghijklmnopqrstu", ";abcdefghijklmnopqrstu*", "*;abcdefghijklmnopqrstuvwxyz"] {
        assert!(compile(pattern).is_err_and(|e| e.message.contains("too complex")), "{}", pattern);
    }
    // It's the different letters that count, not the length.
    for pattern in [";abcdefghijklmnopqrst", "*;abcdefghijklmnopqrst", ";thecatsatonthematthecatsatonthemat"] {
        assert!(compile(pattern).is_ok(), "{}", pattern);
    }
}

#[test]
fn running_out_of_memory_is_reported() {
    let q = compile_tea("*1*2*3*4*;123456789*", &TeaOptions::default(), &Limits::default(), 100_000).unwrap();
    let Compiled::Vars(filter) = q.compiled else { panic!("has variables") };
    let mut state = Some(filter.start());
    for b in b"abcdefghijklmnopqrstuvwxyzabcdefghijklmnop" {
        state = state.and_then(|s| filter.transition(s, *b));
    }
    assert!(filter.is_exhausted());
    assert!(filter.memory_bytes() > 100_000);
}

// ---------------------------------------------------------------------------
// A second, deliberately naive implementation to compare against: it tries
// every split, permutation and assignment by backtracking.

type Vars = [u8; 10];

struct Naive {
    exclusive: bool,
}

impl Naive {
    /// Can `items` match `text` in order, such that `then` holds for the
    /// resulting assignment?
    fn template(&self, items: &[Item], text: &[u8], vars: Vars, then: &mut dyn FnMut(Vars) -> bool) -> bool {
        let Some((item, rest)) = items.split_first() else { return text.is_empty() && then(vars) };
        (0..=text.len())
            .any(|n| self.item(item, &text[..n], vars, &mut |vars| self.template(rest, &text[n..], vars, then)))
    }

    fn item(&self, item: &Item, text: &[u8], vars: Vars, then: &mut dyn FnMut(Vars) -> bool) -> bool {
        match (item, text) {
            (Item::Wild, t) => t.iter().all(u8::is_ascii_lowercase) && then(vars),
            (Item::Apostrophe, t) => t.is_empty() && then(vars),
            (Item::Group(e), t) => self.group(e, t, vars, then),
            (Item::Break, b" ") => then(vars),
            (Item::Letters(set), [c @ b'a'..=b'z']) => set >> (c - b'a') & 1 == 1 && then(vars),
            (Item::Var(v), [c @ b'a'..=b'z']) => {
                let mut new = vars;
                new[*v as usize] = *c;
                let free = vars[*v as usize] == 0 && !(self.exclusive && vars.contains(c));
                (vars[*v as usize] == *c || free) && then(new)
            }
            _ => false,
        }
    }

    /// Place pieces of `text` on the unused `items` in any order.
    fn pool(
        &self,
        items: &[Item],
        mode: (bool, bool),
        text: &[u8],
        vars: Vars,
        then: &mut dyn FnMut(Vars) -> bool,
    ) -> bool {
        let (rack, extra) = mode;
        if text.is_empty() && (items.is_empty() || rack) && then(vars) {
            return true;
        }
        if extra && !text.is_empty() && self.pool(items, mode, &text[1..], vars, then) {
            return true;
        }
        (0..items.len()).any(|i| {
            let mut rest = items.to_vec();
            let item = rest.remove(i);
            // An item that matches nothing can go anywhere.
            (0..=text.len())
                .any(|n| self.item(&item, &text[..n], vars, &mut |vars| self.pool(&rest, mode, &text[n..], vars, then)))
        })
    }

    fn pattern(&self, p: &Pattern, text: &[u8], vars: Vars, then: &mut dyn FnMut(Vars) -> bool) -> bool {
        let letters: Vec<u8> = text.iter().copied().filter(|&b| b != b' ').collect();
        let mut anagram = |vars: Vars| match &p.anagram {
            None => then(vars),
            Some(items) => {
                let extra = items.contains(&Item::Wild);
                let items: Vec<Item> = items.iter().filter(|i| **i != Item::Wild).cloned().collect();
                self.pool(&items, (p.template.is_some() && !extra, extra), &letters, vars, then)
            }
        };
        match &p.template {
            None => anagram(vars),
            Some(items) => self.template(items, text, vars, &mut anagram),
        }
    }

    fn group(&self, e: &Expr, text: &[u8], vars: Vars, then: &mut dyn FnMut(Vars) -> bool) -> bool {
        match e {
            Expr::Pattern(p) => self.pattern(p, text, vars, then),
            Expr::Or(es) => es.iter().any(|e| self.group(e, text, vars, then)),
            Expr::And(es) => es.iter().all(|e| self.group(e, text, vars, &mut |_| true)) && then(vars),
            Expr::Not(e) => !text.contains(&b' ') && !self.group(e, text, vars, &mut |_| true) && then(vars),
        }
    }

    fn entry(&self, e: &Expr, text: &str) -> bool {
        match e {
            Expr::Or(es) => es.iter().any(|e| self.entry(e, text)),
            Expr::And(es) => es.iter().all(|e| self.entry(e, text)),
            Expr::Not(e) => !self.entry(e, text),
            Expr::Pattern(p) => {
                let exact =
                    p.template.iter().flatten().any(|i| i.any(&|i| matches!(i, Item::Break | Item::Apostrophe)));
                let text = if exact { text.to_string() } else { text.replace(' ', "") };
                self.pattern(p, text.as_bytes(), [0; 10], &mut |_| true)
            }
        }
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % n
    }

    fn items(&mut self, depth: u64, spaces: bool) -> String {
        (0..1 + self.below(4)).map(|_| self.item(depth, spaces)).collect()
    }

    fn item(&mut self, depth: u64, spaces: bool) -> String {
        match self.below(16) {
            0..=3 => ["a", "b", "c"][self.below(3) as usize].into(),
            4 | 5 => ".".into(),
            6 | 7 => "*".into(),
            8 => "[ab]".into(),
            9 => "[^a]".into(),
            10..=12 => ["1", "2", "3"][self.below(3) as usize].into(),
            13 if spaces => [" ", "-", "'"][self.below(3) as usize].into(),
            _ if depth > 0 => format!("({})", self.expr(depth - 1, spaces)),
            _ => "a".into(),
        }
    }

    fn expr(&mut self, depth: u64, spaces: bool) -> String {
        let not = if self.below(6) == 0 { "!" } else { "" };
        let pattern = match self.below(5) {
            0 | 1 => self.items(depth, spaces),
            2 => format!(";{}", self.items(depth, spaces)),
            3 => format!("{};{}", self.items(depth, spaces), self.items(depth, spaces)),
            _ if depth > 0 => {
                let op = ["&", "|"][self.below(2) as usize];
                format!("{} {} {}", self.expr(depth - 1, spaces), op, self.expr(depth - 1, spaces))
            }
            _ => self.items(depth, spaces),
        };
        if pattern.contains(" & ") || pattern.contains(" | ") {
            format!("{}({})", not, pattern)
        } else {
            format!("{}{}", not, pattern)
        }
    }
}

#[test]
fn agrees_with_a_naive_implementation() {
    // Every entry of up to 4 letters over abc, with and without a space.
    let mut entries: Vec<String> = vec!["a".into(), "b".into(), "c".into()];
    let mut i = 0;
    while entries[i].len() < 4 {
        for c in ["a", "b", "c"] {
            entries.push(format!("{}{}", entries[i], c));
        }
        i += 1;
    }
    for e in entries.clone() {
        entries.extend((1..e.len()).map(|n| format!("{} {}", &e[..n], &e[n..])));
    }
    let mut random = Random(1);
    let (mut compared, mut with_vars, mut found) = (0, 0, 0);
    for round in 0..3000 {
        let pattern = random.expr(2, round % 2 == 0);
        let options = TeaOptions { exclusive: round % 3 != 0, ..Default::default() };
        let (expr, _) = match parse::parse(&pattern, "", "") {
            Ok(parsed) => parsed,
            Err(_) => continue, // e.g. a pattern of only punctuation
        };
        let q = match compile_tea(&pattern, &options, &Limits::default(), 64 << 20) {
            Ok(q) => q,
            Err(e) => {
                assert!(e.to_string().contains("inside parentheses"), "{:?}: {}", pattern, e);
                continue;
            }
        };
        let naive = Naive { exclusive: options.exclusive };
        for entry in &entries {
            let want = naive.entry(&expr, entry);
            assert_eq!(accepts(&q, entry), want, "{:?} on {:?} ({:?})", pattern, entry, options);
            found += want as usize;
        }
        compared += 1;
        with_vars += matches!(q.compiled, Compiled::Vars(_)) as usize;
    }
    // Make sure the generator keeps producing patterns worth comparing.
    assert!(compared > 2000 && with_vars > 500 && found > 10_000, "{} {} {}", compared, with_vars, found);
    assert_eq!(ANY_LETTER.count_ones(), 26);
}
