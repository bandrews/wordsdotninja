//! Rustomatic: a Rust port of [Nutrimatic](https://nutrimatic.org/).
//!
//! Nutrimatic searches a frequency-annotated trie of phrases (built from
//! Wikipedia or a word list) for strings matching a regular-expression-like
//! pattern language extended with anagram operators, returning matches in
//! decreasing frequency order.
//!
//! This crate contains:
//! * [`index`] – reader/writer for the on-disk trie format (compatible with
//!   existing `.index` files),
//! * [`automata`] – NFA/DFA machinery replacing OpenFST,
//! * [`expr`] – the pattern parser and compiler,
//! * [`tea`] – an alternative pattern language, TEA, over the same indexes,
//! * [`search`] – the best-first search driver and filters,
//! * [`tools`] – index construction (`make-index`, `merge-indexes`,
//!   `remove-markup`),
//! * [`server`] – an HTTP API for the Words.ninja frontend.

pub mod automata;
pub mod expr;
pub mod index;
pub mod search;
pub mod server;
pub mod tea;
pub mod tools;
