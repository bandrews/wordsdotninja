//! Strip MediaWiki markup from a Wikipedia XML dump (`remove-markup`).
//!
//! Reads the `pages-articles.xml` stream on stdin and writes plain text
//! articles delimited by `BEGIN ARTICLE:` / `END ARTICLE:` lines, which
//! `make-index` understands.
//!
//! The original used the TRE regex engine in ungreedy mode; the patterns
//! here are translated to Rust `regex` syntax with lazy quantifiers, and
//! the wikilink rule (which relied on POSIX subexpression priorities to pick
//! the last `|`-separated segment) is done explicitly. Output has been
//! checked against the C++ tool on sample input, but exotic markup may
//! still differ slightly between the two regex engines.

use std::io::{self, BufRead, Write};
use std::sync::OnceLock;

use quick_xml::events::Event;
use quick_xml::Reader;
use regex::Regex;

/// `(?:[][]?[^][])*` in the original: a run of characters with no two
/// consecutive brackets.
const NB: &str = r"(?:[\[\]]?[^\[\]])*?";

struct Patterns {
    redirect: Regex,
    remove: Regex,
    markup: Regex,
    entity: Regex,
    urllink: Regex,
    wikilink: Regex,
    marker: Regex,
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| Patterns {
        redirect: Regex::new(r"(?is)^#REDIRECT").unwrap(),
        remove: Regex::new(&format!(
            "(?is){}",
            [
                r"<!--.*?-->",
                r"<ref([^>]*?[^/>])??>.*?</ref>",
                r"<gallery([^>]*?[^/>])??>.*?</gallery>",
                r"<imagemap([^>]*?[^/>])??>.*?</imagemap>",
                &format!(r"\[\[[a-z-]*?:{}\]\]", NB),
                r"\{\|(?:[^{|]|\{[^|]|\|[^}])*?\|+?\}",
                r"\{\{[^{}]*?\}\}",
            ]
            .join("|")
        ))
        .unwrap(),
        markup: Regex::new(r"(?is)</?[a-z][a-z0-9]*?( [^>]*?)??/?>").unwrap(),
        entity: Regex::new(r"(?is)&[a-z]+?;").unwrap(),
        urllink: Regex::new(r"(?is)\[(?:http|https|ftp)://[^\] ]*?( [^\]]*?)??\]").unwrap(),
        wikilink: Regex::new(&format!(r"(?is)\[\[({})\]\]", NB)).unwrap(),
        marker: Regex::new(r"(?is)(BEGIN|END) ARTICLE").unwrap(),
    })
}

/// Apply `re`, replacing each match with `repl` (a `regex` replacement
/// string). Returns true if anything changed.
fn replace(text: &mut String, re: &Regex, repl: &str) -> bool {
    match re.replace_all(text, repl) {
        std::borrow::Cow::Borrowed(_) => false,
        std::borrow::Cow::Owned(s) => {
            *text = s;
            true
        }
    }
}

/// `[[target|display]]` becomes the last `|`-separated segment.
fn replace_wikilinks(text: &mut String, re: &Regex) -> bool {
    let replaced = re.replace_all(text, |caps: &regex::Captures| {
        let inner = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        inner.rsplit('|').next().unwrap_or("").to_string()
    });
    match replaced {
        std::borrow::Cow::Borrowed(_) => false,
        std::borrow::Cow::Owned(s) => {
            *text = s;
            true
        }
    }
}

/// Strip markup from article text. Returns `None` for redirects.
pub fn strip_article(text: &str) -> Option<String> {
    let p = patterns();
    if p.redirect.is_match(text) {
        return None;
    }
    let mut text = text.to_string();
    while replace(&mut text, &p.remove, "")
        || replace(&mut text, &p.markup, " ")
        || replace(&mut text, &p.entity, " ")
        || replace_wikilinks(&mut text, &p.wikilink)
        || replace(&mut text, &p.urllink, "$1")
    {}
    // Make sure article text can never be mistaken for a delimiter line.
    replace(&mut text, &p.marker, ">$0");
    Some(text)
}

/// Strip markup, treating redirects as empty.
pub fn strip_markup(text: &str) -> String {
    strip_article(text).unwrap_or_default()
}

fn emit_page<W: Write>(title: &str, text: &str, out: &mut W) -> io::Result<()> {
    if title.is_empty() || text.is_empty() {
        return Ok(());
    }
    if let Some(body) = strip_article(text) {
        writeln!(out, "BEGIN ARTICLE: {}", title)?;
        writeln!(out, "{}", body)?;
        writeln!(out, "END ARTICLE: {}", title)?;
    }
    Ok(())
}

/// Process a MediaWiki XML export from `input`, writing articles to `out`.
pub fn process_xml<R: BufRead, W: Write>(input: R, out: &mut W) -> Result<(), Box<dyn std::error::Error>> {
    let mut reader = Reader::from_reader(input);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut title = String::new();
    let mut text = String::new();
    #[derive(PartialEq)]
    enum Current {
        None,
        Title,
        Text,
    }
    let mut current = Current::None;
    loop {
        match reader.read_event_into(&mut buf)? {
            Event::Eof => break,
            Event::Start(e) => match e.local_name().as_ref() {
                b"page" => {
                    emit_page(&title, &text, out)?;
                    title.clear();
                    text.clear();
                }
                b"title" => current = Current::Title,
                b"text" => current = Current::Text,
                _ => {}
            },
            Event::End(e) => {
                if e.local_name().as_ref() == b"page" {
                    emit_page(&title, &text, out)?;
                    title.clear();
                    text.clear();
                }
                current = Current::None;
            }
            Event::Text(e) => {
                let s = e.unescape()?;
                match current {
                    Current::Title => title.push_str(&s),
                    Current::Text => text.push_str(&s),
                    Current::None => {}
                }
            }
            Event::CData(e) => {
                let s = String::from_utf8_lossy(&e).into_owned();
                match current {
                    Current::Title => title.push_str(&s),
                    Current::Text => text.push_str(&s),
                    Current::None => {}
                }
            }
            _ => {}
        }
        buf.clear();
    }
    out.flush()?;
    Ok(())
}
