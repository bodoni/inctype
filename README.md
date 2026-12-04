# IncType [![Package][package-img]][package-url] [![Documentation][documentation-img]][documentation-url] [![Build][build-img]][build-url]

The package provides incremental font transfer.

## Example

```rust
use inctype::encoder::Options;
use inctype::template::Operation;
use inctype::{Subset, Template, apply, encode};

macro_rules! ok(($result:expr) => ($result.unwrap()));

let path = "SourceSerifPro-Regular.otf";
let font = ok!(std::fs::read(path));

// Keep Basic Latin in the initial font, and put the rest into two segments.
let base = Subset::from_code_points(0x20..0x7F);
let segments = [
    Subset::from_code_points(0xA0..0x100),
    Subset::from_code_points(0x100..0x180),
];
// Address each patch by its identifier followed by an extension.
let template = Template::from_iter([Operation::ID32, Operation::Literal(".ifgk".into())]);
let options = Options {
    template,
    ..Default::default()
};
let encoding = ok!(encode(&font, &base, &segments, &options));
// The patches of the two segments are followed by those of the features that are not used by
// default, such as old-style figures.
assert_eq!(encoding.patches.len(), 11);
assert_eq!(encoding.patches[0].0, "04.ifgk");

// Extend the initial font with the first patch.
let font = ok!(apply(&encoding.font, &encoding.patches[..1]));
assert!(font.len() > encoding.font.len());
```

## Limitations

The encoder is at an early stage:

- Only glyph-keyed patches are produced, covering `glyf` with `loca`, `gvar`,
  and `CFF`. There is support for neither `CFF2` nor table-keyed patches, and
  hence all other tables are kept whole in the initial font, and segments with
  design-space segments are not supported; the encoder fails on them.
- The segments are to be given by the caller; they are not derived from the
  font.
- Segments combining code points and feature tags are not supported; the
  encoder fails on them. Segments with feature tags alone are supported, and
  one is added for each optional feature of the font that is not covered.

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
