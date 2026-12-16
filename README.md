# IncType [![Package][package-img]][package-url] [![Documentation][documentation-img]][documentation-url] [![Build][build-img]][build-url]

The package provides incremental font transfer.

## Examples

A font can be [encoded][example-encode] into an initial font and patches, with
the outlines coming by glyph-keyed patches and the other tables by table-keyed
ones or with only one of the two kinds:

```shell
cargo run --example encode -- SourceSerifPro-Regular.otf
cargo run --example encode -- SourceSerifPro-Regular.otf glyph-keyed
cargo run --example encode -- SourceSerifPro-Regular.otf table-keyed
```

The initial font can then be [extended][example-extend] with the patches that
given characters and features need:

```shell
cargo run --example extend -- SourceSerifPro-Regular.otf
```

A font can also be [subset][example-subset] on its own, without any patches:

```shell
cargo run --example subset -- SourceSerifPro-Regular.otf
```

As part of subsetting, the tables can be [edited][example-obfuscate], such as
for obfuscating the names, without reading the font a second time:

```shell
cargo run --example obfuscate -- SourceSerifPro-Regular.otf
```

## Limitations

- There is no support for `CFF2`.
- There is no support for design-space segments.

## Contribution

Your contribution is highly appreciated. Do not hesitate to open an issue or a
pull request. Note that any contribution submitted for inclusion in the project
will be licensed according to the terms given in [LICENSE.md](LICENSE.md).

[build-img]: https://github.com/bodoni/inctype/workflows/build/badge.svg
[build-url]: https://github.com/bodoni/inctype/actions/workflows/build.yml
[documentation-img]: https://docs.rs/inctype/badge.svg
[documentation-url]: https://docs.rs/inctype
[example-encode]: https://github.com/bodoni/inctype/blob/main/examples/encode.rs
[example-extend]: https://github.com/bodoni/inctype/blob/main/examples/extend.rs
[example-obfuscate]: https://github.com/bodoni/inctype/blob/main/examples/obfuscate.rs
[example-subset]: https://github.com/bodoni/inctype/blob/main/examples/subset.rs
[package-img]: https://img.shields.io/crates/v/inctype.svg
[package-url]: https://crates.io/crates/inctype
