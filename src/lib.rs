//! Incremental font transfer.

#[macro_use(raise, table)]
extern crate typeface;

pub mod sparse_bit_set;
pub mod url_template;

pub use typeface::{Error, Result, tape, value, walue};

pub use sparse_bit_set::SparseBitSet;
