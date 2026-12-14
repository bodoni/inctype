# IncType [![Package][package-img]][package-url] [![Documentation][documentation-img]][documentation-url] [![Build][build-img]][build-url]

The package provides incremental font transfer.

## Example

```rust
use inctype::encoder::Options;
use inctype::template::Operation;
use inctype::{Definition, Template, apply, encode};

macro_rules! ok(($result:expr) => ($result.unwrap()));

let path = "SourceSerifPro-Regular.otf";
let font = ok!(std::fs::read(path));

// Keep Basic Latin in the initial font, and put the rest into two segments.
let options = Options {
    base: Definition::from_code_points(0x20..0x7F),
    segments: vec![
        Definition::from_code_points(0xA0..0x100),
        Definition::from_code_points(0x100..0x180),
    ],
    // Address each patch by its identifier followed by an extension.
    template: Template::from_iter([Operation::ID32, Operation::Literal(".ifgk".into())]),
    ..Default::default()
};
let encoding = ok!(encode(&font, &options));
// The patches of the two segments are followed by those of the features that are not used by
// default, such as old-style figures.
assert_eq!(encoding.patches.len(), 11);
assert_eq!(encoding.patches[0].0, "04.ifgk");

// Extend the initial font with the first patch.
let font = ok!(apply(&encoding.font, &encoding.patches[..1]));
assert!(font.len() > encoding.font.len());
```

A font can also be subset on its own:

```rust
use inctype::subsetter::Options;
use inctype::{Definition, subset};

macro_rules! ok(($result:expr) => ($result.unwrap()));

let path = "SourceSerifPro-Regular.otf";
let font = ok!(std::fs::read(path));

// Keep Basic Latin, and give the glyphs kept consecutive identifiers.
let definition = Definition::from_code_points(0x20..0x7f);
let subset = ok!(subset(&font, &definition, &Options { renumber: true }));
assert!(subset.len() < font.len() / 2);
```

## Limitations

- Only glyph-keyed patches are produced, covering `glyf` with `loca`, `gvar`,
  and `CFF`. There is support for neither `CFF2` nor table-keyed patches, and
  hence all other tables are kept whole in the initial font, and segments with
  design-space segments are not supported; the encoder fails on them.

## Contribution

Your contribution is highly appreciated. Do not hesitate to open an issue or a
pull request. Note that any contribution submitted for inclusion in the project
will be licensed according to the terms given in [LICENSE.md](LICENSE.md).

[build-img]: https://github.com/bodoni/inctype/workflows/build/badge.svg
[build-url]: https://github.com/bodoni/inctype/actions/workflows/build.yml
[documentation-img]: https://docs.rs/inctype/badge.svg
[documentation-url]: https://docs.rs/inctype
[package-img]: https://img.shields.io/crates/v/inctype.svg
[package-url]: https://crates.io/crates/inctype
