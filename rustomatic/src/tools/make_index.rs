//! Turn plain text into index chains, as `make-index` does.
//!
//! Each input line is normalised to lowercase alphanumerics separated by
//! single spaces (apostrophes are dropped, every other punctuation becomes a
//! space). The normalised line is then cut into 40-byte windows that start
//! at word boundaries, so that every phrase of up to 40 characters appears
//! as a prefix of some chain.

use std::io::{self, BufRead, Write};

use crate::index::IndexWriter;

/// Chains are flushed to a numbered index file whenever this many have
/// accumulated.
pub const CHAINS_PER_FILE: usize = 1_000_000;
/// Longest line the C++ tool would read in one go (`fgets` buffer size - 1).
pub const MAX_LINE_LENGTH: usize = 65535;
/// Size of each chain window.
pub const HISTORY_WINDOW_SIZE: usize = 40;
/// Article titles are counted this many times.
pub const TITLE_MULTIPLIER: usize = 10;

fn flush_window(buf: &mut Vec<u8>, out: &mut Vec<Vec<u8>>) {
    out.push(buf.clone());
    let cut = match buf.iter().position(|&b| b == b' ') {
        Some(p) => p + 1,
        None => buf.len(),
    };
    buf.drain(..cut);
}

/// Normalise one line (which may include its trailing newline) and append
/// its chains to `out`.
pub fn line_chains(line: &[u8], out: &mut Vec<Vec<u8>>) {
    let mut buf: Vec<u8> = Vec::with_capacity(HISTORY_WINDOW_SIZE);
    for &c in line {
        if buf.len() == HISTORY_WINDOW_SIZE {
            flush_window(&mut buf, out);
        }
        if c.is_ascii_alphanumeric() {
            buf.push(c.to_ascii_lowercase());
        } else if c != b'\'' && !buf.is_empty() && *buf.last().unwrap() != b' ' {
            buf.push(b' ');
        }
    }
    while !buf.is_empty() {
        flush_window(&mut buf, out);
    }
}

/// Convenience wrapper returning the chains for a single line.
pub fn chains_for_line(line: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    line_chains(line, &mut out);
    out
}

/// Read article text from `input` and accumulate chains, calling `flush`
/// with the sorted batch whenever [`CHAINS_PER_FILE`] chains have been
/// collected. Any chains remaining at the end are left in `chains`.
///
/// Both `remove-markup` output (`BEGIN ARTICLE:` / `END ARTICLE:` lines)
/// and WikiExtractor output (`<doc ...>` / `</doc>`) are understood.
pub fn collect_chains<R: BufRead, F: FnMut(&mut Vec<Vec<u8>>) -> io::Result<()>>(
    mut input: R,
    chains: &mut Vec<Vec<u8>>,
    mut flush: F,
) -> io::Result<()> {
    let mut line: Vec<u8> = Vec::new();
    let mut next_line_is_title = false;
    loop {
        line.clear();
        let n = input.read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        // Mimic fgets: overly long lines are processed in fixed-size pieces.
        let mut start = 0;
        while start < line.len() {
            let end = (start + MAX_LINE_LENGTH).min(line.len());
            let piece = &line[start..end];
            start = end;
            if let Some(rest) = piece.strip_prefix(b"BEGIN ARTICLE:") {
                for _ in 0..TITLE_MULTIPLIER {
                    line_chains(rest, chains);
                }
            } else if piece.starts_with(b"<doc ") {
                next_line_is_title = true;
            } else if next_line_is_title {
                for _ in 0..TITLE_MULTIPLIER {
                    line_chains(piece, chains);
                }
                next_line_is_title = false;
            } else if !piece.starts_with(b"END ARTICLE:") && !piece.starts_with(b"</doc>") {
                line_chains(piece, chains);
            }
            if chains.len() >= CHAINS_PER_FILE {
                flush(chains)?;
            }
        }
    }
    Ok(())
}

/// Sort the chains and write them as an index (consuming them).
pub fn write_chains<W: Write>(chains: &mut Vec<Vec<u8>>, out: W) -> io::Result<W> {
    chains.sort_unstable();
    let mut writer = IndexWriter::new(out);
    let mut prev: &[u8] = &[];
    for chain in chains.iter() {
        let same = prev.iter().zip(chain.iter()).take_while(|(a, b)| a == b).count();
        writer.next(chain, same, 1)?;
        prev = chain;
    }
    chains.clear();
    writer.finish()
}
