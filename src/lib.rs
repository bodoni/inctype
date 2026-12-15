//! Incremental font transfer.
//!
//! ## Examples
//!
//! A font can be [encoded][example-encode] into an initial font and patches, with
//! the former then extended with the latter, or [subset][example-subset] on its
//! own:
//!
//! ```shell
//! cargo run --example encode -- SourceSerifPro-Regular.otf
//! cargo run --example subset -- SourceSerifPro-Regular.otf
//! ```
//!
//! ## Limitations
//!
//! - There is no support for `CFF2`.
//! - There is no support for design-space segments.
//!
//! [example-encode]: https://github.com/bodoni/inctype/blob/main/examples/encode.rs
//! [example-subset]: https://github.com/bodoni/inctype/blob/main/examples/subset.rs

#[macro_use(choices, flags, raise, table)]
extern crate bytewise;

pub mod applier;
pub mod bit_set;
pub mod definition;
pub mod encoder;
pub mod patch;
pub mod subsetter;
pub mod template;

mod closure;
mod font;

pub use bytewise::{Error, Result, tape, value, walue};

pub use applier::{apply, extend, select};
pub use bit_set::Record as BitSet;
pub use definition::Definition;
pub use encoder::{Encoding, encode};
pub use subsetter::subset;
pub use template::Record as Template;
