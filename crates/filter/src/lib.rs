//! Parser daftar blokir dan matcher domain untuk sinkhole.
//!
//! Crate ini sengaja tidak punya dependensi dan tidak tahu apa-apa soal DNS
//! atau jaringan, jadi bisa dites, di-fuzz, dan dibenchmark secara terpisah.

pub mod domain;
pub mod matcher;
pub mod parser;
pub mod trie;

pub use matcher::{DomainMatcher, HashSetMatcher, Verdict};
pub use parser::{parse_list, Rule};
pub use trie::TrieMatcher;
