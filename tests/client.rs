//! Whatever is produced is required to be readable by the client implementation in
//! googlefonts/fontations, which is what is checked here.

#[macro_use]
mod support;

mod client {
    mod encoder;
    mod patch {
        mod glyph_keyed;
    }
    mod patch_map;
    mod sparse_bit_set;
}
