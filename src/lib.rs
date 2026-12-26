//! Incremental font transfer.
//!
//! ## Examples
//!
//! A font can be [encoded][example-encode] into an initial font and patches, with
//! the outlines coming by glyph-keyed patches and the other tables by table-keyed
//! ones or with only one of the two kinds:
//!
//! ```shell
//! cargo run --example encode -- SourceSerifPro-Regular.otf
//! cargo run --example encode -- SourceSerifPro-Regular.otf glyph-keyed
//! cargo run --example encode -- SourceSerifPro-Regular.otf table-keyed
//! ```
//!
//! The initial font can then be [extended][example-extend] with the patches that
//! given characters and features need:
//!
//! ```shell
//! cargo run --example extend -- SourceSerifPro-Regular.otf
//! ```
//!
//! A font can also be [subset][example-subset] on its own, without any patches:
//!
//! ```shell
//! cargo run --example subset -- SourceSerifPro-Regular.otf
//! ```
//!
//! As part of subsetting, the tables can be [edited][example-obfuscate], such as
//! for obfuscating the names, without reading the font a second time:
//!
//! ```shell
//! cargo run --example obfuscate -- SourceSerifPro-Regular.otf
//! ```
//!
//! ## Limitations
//!
//! - There is no support for `CFF2`.
//! - There is no support for design-space segments.
//!
//! [example-encode]: https://github.com/bodoni/inctype/blob/main/examples/encode.rs
//! [example-extend]: https://github.com/bodoni/inctype/blob/main/examples/extend.rs
//! [example-obfuscate]: https://github.com/bodoni/inctype/blob/main/examples/obfuscate.rs
//! [example-subset]: https://github.com/bodoni/inctype/blob/main/examples/subset.rs

pub extern crate opentype;

#[macro_use(choices, flags, raise, table)]
extern crate bytewise;

pub mod applier;
pub mod definition;
pub mod encoder;
pub mod patch;
pub mod set;
pub mod subsetter;
pub mod template;

mod builder;
mod closure;
mod compression;
mod glyphs;

pub use bytewise::{Error, Result, tape, value, walue};

pub use applier::{apply, extend, select};
pub use definition::Definition;
pub use encoder::{Encoding, compress, encode};
pub use set::Record as Set;
pub use subsetter::{count, subset};
pub use template::Record as Template;
