# IncType [![Package][package-img]][package-url] [![Documentation][documentation-img]][documentation-url] [![Build][build-img]][build-url]

The package provides incremental font transfer.

## Examples

A font can be [encoded][example-encode] into an initial font and patches, with
the former then extended with the latter, or [subset][example-subset] on its
own:

```shell
cargo run --example encode -- SourceSerifPro-Regular.otf
cargo run --example subset -- SourceSerifPro-Regular.otf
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
[example-subset]: https://github.com/bodoni/inctype/blob/main/examples/subset.rs
[package-img]: https://img.shields.io/crates/v/inctype.svg
[package-url]: https://crates.io/crates/inctype
