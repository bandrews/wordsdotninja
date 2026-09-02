use std::io::{self, Write};

use super::reader::Node;

/// Streams a sorted sequence of `(string, count)` pairs into the index
/// format. Strings must be fed in non-decreasing byte order; `same` is a hint
/// for how many leading bytes are shared with the previous string (it may be
/// an underestimate). Repeated strings accumulate their counts.
///
/// The output is byte-for-byte identical to the C++ `IndexWriter`.
pub struct IndexWriter<W: Write> {
    out: W,
    pos: u64,
    chain: Vec<Pending>,
    chain_len: usize,
}

#[derive(Clone, Copy)]
struct Saved {
    ch: u8,
    count: i64,
    pos: Node,
}

#[derive(Default)]
struct Pending {
    ch: u8,
    count: i64,
    choices: Vec<Saved>,
}

impl<W: Write> IndexWriter<W> {
    pub fn new(out: W) -> IndexWriter<W> {
        IndexWriter { out, pos: 0, chain: vec![Pending::default()], chain_len: 1 }
    }

    /// Add `count` occurrences of `text`.
    pub fn next(&mut self, text: &[u8], mut same: usize, count: i64) -> io::Result<()> {
        assert!(count > 0, "counts must be positive");
        while same + 1 < self.chain_len && same < text.len() && text[same] == self.chain[same + 1].ch {
            same += 1;
        }
        self.unwind_to(same)?;

        while text.len() > self.chain_len - 1 {
            let ch = text[self.chain_len - 1];
            self.chain_len += 1;
            if self.chain_len > self.chain.len() {
                self.chain.push(Pending::default());
            }
            let p = &mut self.chain[self.chain_len - 1];
            debug_assert!(p.choices.is_empty());
            p.ch = ch;
            p.count = 0;
        }
        self.chain[self.chain_len - 1].count += count;
        Ok(())
    }

    /// Write out the remaining nodes (including the root) and flush.
    pub fn finish(mut self) -> io::Result<W> {
        self.unwind_to(0)?;
        let root = std::mem::take(&mut self.chain[0]);
        self.write_node(&root)?;
        self.out.flush()?;
        Ok(self.out)
    }

    fn unwind_to(&mut self, same: usize) -> io::Result<()> {
        while self.chain_len - 1 > same {
            self.chain_len -= 1;
            let pending = std::mem::take(&mut self.chain[self.chain_len]);
            let saved = self.write_node(&pending)?;
            self.chain[self.chain_len - 1].choices.push(saved);
        }
        Ok(())
    }

    fn write_node(&mut self, node: &Pending) -> io::Result<Saved> {
        let mut out = Saved { ch: node.ch, count: node.count, pos: Node::NONE };
        if node.choices.is_empty() {
            assert!(out.count > 0);
            return Ok(out);
        }

        if node.choices.len() == 1
            && node.count == 0
            && (0x20..0x80).contains(&node.choices[0].ch)
            && node.choices[0].pos == Node(self.pos)
        {
            self.out.write_all(&[node.choices[0].ch])?;
            self.pos += 1;
            out.pos = Node(self.pos);
            out.count = node.choices[0].count;
            assert!(out.count > 0);
            return Ok(out);
        }

        let mut max_count: i64 = 0;
        let mut max_offset: u64 = 0;
        for (i, c) in node.choices.iter().enumerate() {
            assert!(i == 0 || c.ch > node.choices[i - 1].ch, "children out of order");
            assert!(c.count > 0);
            out.count += c.count;
            max_count = max_count.max(c.count);
            if !c.pos.is_none() {
                max_offset = max_offset.max((self.pos - c.pos.0).max(1));
            }
        }

        let pos = self.pos;
        let offset_of = |c: &Saved| -> u64 {
            if c.pos.is_none() {
                u64::MAX
            } else {
                pos - c.pos.0
            }
        };

        let mut buf: Vec<u8> = Vec::with_capacity(node.choices.len() * 17 + 2);
        let mode: u8;
        if max_offset == 0 && max_count < 0x100 {
            mode = 0x00;
            for c in &node.choices {
                buf.push(c.ch);
                buf.push(c.count as u8);
            }
        } else if max_offset < 0xFF && max_count < 0x100 {
            mode = 0x80;
            for c in &node.choices {
                buf.push(c.ch);
                buf.push(c.count as u8);
                buf.push(offset_of(c) as u8);
            }
        } else if max_offset < 0xFFFF && max_count < 0x100 {
            mode = 0xA0;
            for c in &node.choices {
                buf.push(c.ch);
                buf.push(c.count as u8);
                buf.extend_from_slice(&(offset_of(c) as u16).to_le_bytes());
            }
        } else if max_offset < 0xFFFF && max_count < 0x10000 {
            mode = 0xC0;
            for c in &node.choices {
                buf.push(c.ch);
                buf.extend_from_slice(&(c.count as u16).to_le_bytes());
                buf.extend_from_slice(&(offset_of(c) as u16).to_le_bytes());
            }
        } else {
            mode = 0xE0;
            for c in &node.choices {
                buf.push(c.ch);
                buf.extend_from_slice(&(c.count as u64).to_le_bytes());
                buf.extend_from_slice(&offset_of(c).to_le_bytes());
            }
        }

        assert!(node.choices.len() < 0x100, "too many children");
        if node.choices.len() < 0x20 {
            buf.push(node.choices.len() as u8 + mode);
        } else {
            buf.push(node.choices.len() as u8);
            buf.push(mode);
        }

        self.out.write_all(&buf)?;
        self.pos += buf.len() as u64;
        out.pos = Node(self.pos);
        assert!(out.count > 0);
        Ok(out)
    }
}
