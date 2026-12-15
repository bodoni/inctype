// Whatever is produced is required to be readable by the client implementation in
// googlefonts/fontations, which is what is checked here.

#[macro_use]
mod support;

mod client {
    mod applier;
    mod bit_set;
    mod encoder;
    mod patch {
        mod glyph_keyed;
        mod map;
        mod table_keyed;
    }
}
