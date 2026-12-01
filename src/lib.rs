//! Incremental font transfer.

#[macro_use(choices, flags, raise, table)]
extern crate typeface;

pub mod glyph_keyed_patch;
pub mod patch_map;
pub mod sparse_bit_set;
pub mod url_template;

pub use typeface::{Error, Result, tape, value, walue};

pub use glyph_keyed_patch::GlyphKeyedPatch;
pub use patch_map::PatchMap;
pub use sparse_bit_set::SparseBitSet;
