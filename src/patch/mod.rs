//! Patches.

pub mod glyph_keyed;
pub mod map;
pub mod table_keyed;

pub use glyph_keyed::Table as GlyphKeyed;
pub use map::Table as Map;
pub use table_keyed::Table as TableKeyed;

choices! {
    /// A patch format.
    pub enum Format(u8) {
        1 => TableKeyedFull,
        2 => TableKeyedPartial,
        3 => GlyphKeyed,
    }
}
