//! Incremental font transfer.

#[macro_use(choices, flags, raise, table)]
extern crate typeface;

pub mod patch_map;
pub mod sparse_bit_set;
pub mod url_template;

pub use typeface::{Error, Result, tape, value, walue};

pub use patch_map::PatchMap;
pub use sparse_bit_set::SparseBitSet;
