//! Incremental font transfer.
//!
//! ## Example
//!
//! ```
//! use inctype::encoder::Options;
//! use inctype::template::Operation;
//! use inctype::{Definition, Template, apply, encode};
//!
//! macro_rules! ok(($result:expr) => ($result.unwrap()));
//!
//! let path = "SourceSerifPro-Regular.otf";
//! # let path = "tests/fixtures/SourceSerifPro-Regular.otf";
//! let font = ok!(std::fs::read(path));
//!
//! // Keep Basic Latin in the initial font, and put the rest into two segments.
//! let options = Options {
//!     base: Definition::from_code_points(0x20..0x7f),
//!     segments: vec![
//!         Definition::from_code_points(0xa0..0x100),
//!         Definition::from_code_points(0x100..0x180),
//!     ],
//!     // Address each patch by its identifier followed by an extension.
//!     template: Template::from_iter([Operation::ID32, Operation::Literal(".ifgk".into())]),
//!     ..Default::default()
//! };
//! let encoding = ok!(encode(&font, &options));
//! // The patches of the two segments are followed by those of the features that are not used by
//! // default, such as old-style figures.
//! assert_eq!(encoding.patches.len(), 11);
//! assert_eq!(encoding.patches[0].0, "04.ifgk");
//!
//! // Extend the initial font with the first patch.
//! let font = ok!(apply(&encoding.font, &encoding.patches[..1]));
//! assert!(font.len() > encoding.font.len());
//! ```
//!
//! A font can also be subset on its own:
//!
//! ```
//! use inctype::subsetter::Options;
//! use inctype::{Definition, subset};
//!
//! macro_rules! ok(($result:expr) => ($result.unwrap()));
//!
//! let path = "SourceSerifPro-Regular.otf";
//! # let path = "tests/fixtures/SourceSerifPro-Regular.otf";
//! let font = ok!(std::fs::read(path));
//!
//! // Keep Basic Latin, and give the glyphs kept consecutive identifiers.
//! let definition = Definition::from_code_points(0x20..0x7f);
//! let subset = ok!(subset(&font, &definition, &Options { renumber: true }));
//! assert!(subset.len() < font.len() / 2);
//! ```
//!
//! ## Limitations
//!
//! - Only glyph-keyed patches are produced, covering `glyf` with `loca`, `gvar`,
//!   and `CFF`. There is support for neither `CFF2` nor table-keyed patches, and
//!   hence all other tables are kept whole in the initial font, and segments with
//!   design-space segments are not supported; the encoder fails on them.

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

pub use applier::apply;
pub use bit_set::Record as BitSet;
pub use definition::Definition;
pub use encoder::{Encoding, encode};
pub use subsetter::subset;
pub use template::Record as Template;
