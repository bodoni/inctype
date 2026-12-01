//! Incremental font transfer.

#[macro_use(choices, flags, raise, table)]
extern crate typeface;

pub mod applier;
pub mod encoder;
pub mod glyph_keyed_patch;
pub mod patch_map;
pub mod sparse_bit_set;
pub mod subset_definition;
pub mod url_template;

mod font;

pub use typeface::{Error, Result, tape, value, walue};

pub use applier::apply;
pub use encoder::{Encoding, encode};
pub use glyph_keyed_patch::GlyphKeyedPatch;
pub use patch_map::PatchMap;
pub use sparse_bit_set::SparseBitSet;
pub use subset_definition::SubsetDefinition;
