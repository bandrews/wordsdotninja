use std::fmt;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use memmap2::Mmap;

/// A position in the index file. Node positions point one past the node's
/// header byte (i.e. the node occupies bytes *before* this position).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct Node(pub u64);

impl Node {
    /// Sentinel for "this entry has no child node".
    pub const NONE: Node = Node(u64::MAX);

    #[inline]
    pub fn is_none(self) -> bool {
        self == Node::NONE
    }
}

/// One entry of a trie node's child table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Choice {
    pub ch: u8,
    pub count: i64,
    pub next: Node,
}

#[derive(Debug)]
pub enum IndexError {
    Io(std::io::Error),
    Corrupt { pos: u64, byte: u8, message: &'static str },
}

impl fmt::Display for IndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IndexError::Io(e) => write!(f, "{}", e),
            IndexError::Corrupt { pos, byte, message } => {
                write!(f, "corrupt index: pos {} = 0x{:02x}: {}", pos, byte, message)
            }
        }
    }
}

impl std::error::Error for IndexError {}

impl From<std::io::Error> for IndexError {
    fn from(e: std::io::Error) -> Self {
        IndexError::Io(e)
    }
}

enum Data {
    Mapped(Mmap),
    Owned(Vec<u8>),
}

impl Data {
    #[inline]
    fn bytes(&self) -> &[u8] {
        match self {
            Data::Mapped(m) => m,
            Data::Owned(v) => v,
        }
    }
}

/// A read-only view of an index. Cheap to share via [`Arc`].
pub struct Index {
    data: Data,
    total: i64,
}

impl fmt::Debug for Index {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Index").field("len", &self.len()).field("total", &self.total).finish()
    }
}

impl Index {
    /// Memory-map an index file.
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Arc<Index>, IndexError> {
        let file = File::open(path)?;
        // SAFETY: the file is opened read-only; we assume nobody truncates it
        // while mapped, which is the same assumption the C++ version makes.
        let map = unsafe { Mmap::map(&file)? };
        Index::from_data(Data::Mapped(map))
    }

    /// Build an index over an in-memory byte buffer (useful for tests).
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Arc<Index>, IndexError> {
        Index::from_data(Data::Owned(bytes))
    }

    fn from_data(data: Data) -> Result<Arc<Index>, IndexError> {
        let mut index = Index { data, total: 0 };
        // Descend through single-child chains at the top to find the first
        // real table; the total is the sum of its counts.
        let mut top = Vec::new();
        index.children(index.root(), 0, &mut top)?;
        while top.len() == 1 && top[0].count == 0 {
            let node = top[0].next;
            top.clear();
            index.children(node, 0, &mut top)?;
        }
        index.total = top.iter().map(|c| c.count).sum();
        Ok(Arc::new(index))
    }

    #[inline]
    pub fn len(&self) -> u64 {
        self.data.bytes().len() as u64
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The root node (the last node in the file).
    #[inline]
    pub fn root(&self) -> Node {
        Node(self.len())
    }

    /// Total number of indexed strings (sum of the top-level counts).
    #[inline]
    pub fn total(&self) -> i64 {
        self.total
    }

    /// Decode the child table of `node`, appending entries to `out`.
    ///
    /// `count` is the frequency associated with `node` by its parent; the
    /// return value is `count` minus the children's counts, i.e. how many
    /// indexed strings end exactly at this node.
    #[inline]
    pub fn children(&self, node: Node, count: i64, out: &mut Vec<Choice>) -> Result<i64, IndexError> {
        self.decode(node, count, |_| true, out)
    }

    /// Like [`Index::children`] but only decodes entries whose letter
    /// satisfies `keep`, skipping the count/offset decoding of the rest. The
    /// returned remainder subtracts only the kept entries.
    #[inline]
    pub fn children_if<K: Fn(u8) -> bool>(
        &self,
        node: Node,
        count: i64,
        keep: K,
        out: &mut Vec<Choice>,
    ) -> Result<i64, IndexError> {
        self.decode(node, count, keep, out)
    }

    /// Like [`Index::children`] but only returns entries whose letter is in
    /// `min..=max`. The returned remainder still subtracts only the returned
    /// entries, matching the C++ behaviour.
    pub fn children_in_range(
        &self,
        node: Node,
        count: i64,
        min: u8,
        max: u8,
        out: &mut Vec<Choice>,
    ) -> Result<i64, IndexError> {
        self.decode(node, count, |ch| ch >= min && ch <= max, out)
    }

    #[inline]
    fn decode<K: Fn(u8) -> bool>(
        &self,
        node: Node,
        mut count: i64,
        keep: K,
        out: &mut Vec<Choice>,
    ) -> Result<i64, IndexError> {
        if node.is_none() {
            return Ok(count);
        }
        let data = self.data.bytes();
        let fail = |pos: u64, message: &'static str| IndexError::Corrupt {
            pos,
            byte: data.get(pos as usize).copied().unwrap_or(0),
            message,
        };

        let mut n = node.0 as usize;
        if n < 1 || n > data.len() {
            return Err(fail(node.0, "node position out of range"));
        }
        n -= 1;
        let header = data[n];

        if (0x20..0x80).contains(&header) {
            // Single child immediately preceding, same count as this node.
            if n < 1 {
                return Err(fail(n as u64, "need immediate next"));
            }
            if keep(header) {
                out.push(Choice { ch: header, count, next: Node(n as u64) });
            }
            return Ok(0);
        }

        let count_size = if header < 0xC0 {
            1
        } else if header < 0xE0 {
            2
        } else {
            8
        };
        let offset_size = if header < 0x20 {
            0
        } else if header < 0xA0 {
            1
        } else if header < 0xE0 {
            2
        } else {
            8
        };

        let mut num = (header & 0x1F) as usize;
        if num == 0 {
            if n < 1 {
                return Err(fail(n as u64, "need count"));
            }
            n -= 1;
            num = data[n] as usize;
        }

        let size = count_size + offset_size + 1;
        if num == 0 || n < num * size {
            return Err(fail(n as u64, "bad size"));
        }

        let start = n - num * size;
        let table = &data[start..n];
        for entry in table.chunks_exact(size) {
            let ch = entry[0];
            if !keep(ch) {
                continue;
            }
            let cnt = match count_size {
                1 => entry[1] as i64,
                2 => u16::from_le_bytes([entry[1], entry[2]]) as i64,
                _ => u64::from_le_bytes(entry[1..9].try_into().unwrap()) as i64,
            };
            if cnt <= 0 {
                return Err(fail((start + 1) as u64, "bad count"));
            }
            let next = if offset_size == 0 {
                Node::NONE
            } else {
                let o = &entry[1 + count_size..];
                let (raw, none) = match offset_size {
                    1 => (o[0] as u64, 0xFF),
                    2 => (u16::from_le_bytes([o[0], o[1]]) as u64, 0xFFFF),
                    _ => (u64::from_le_bytes(o[..8].try_into().unwrap()), u64::MAX),
                };
                if raw == none {
                    Node::NONE
                } else if raw > start as u64 {
                    return Err(fail((start + 1 + count_size) as u64, "bad offset"));
                } else {
                    Node(start as u64 - raw)
                }
            };
            out.push(Choice { ch, count: cnt, next });
            count -= cnt;
        }
        Ok(count)
    }
}
