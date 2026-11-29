# Plan

The goal is an encoder for [Incremental Font Transfer][ift] (IFT) that takes an
ordinary OpenType or TrueType font and produces an initial font subset plus a
set of patches, together with the pieces of a client needed to verify the
encoding by applying the patches back.

Scope for the first iteration:

- glyph-keyed patches only (format 3, no invalidation);
- `glyf`/`loca`, `gvar`, and `CFF` as patchable tables;
- no table-keyed patches, no `CFF2`.

With glyph-keyed patches, the initial font keeps every non-outline table
verbatim, and only glyph data is stripped out into patches. Glyph data must be
moved as opaque byte ranges, never through a parsed glyph model, because patches
replace exact bytes and must leave hinting, composite flags, and variation
records untouched.

## truetype

- **Font file writer.** The table directory is currently read only. Add a
  builder that takes a list of tags and byte slices, sorts the directory, pads
  tables to four bytes, computes table checksums, and sets `checkSumAdjustment`
  in `head`. Every initial font and every test round trip goes through this.
- **Raw `glyf` access.** Add a byte-range view over `glyf` driven by `loca`, so
  that glyph `i` can be read as a slice and a new `glyf` can be assembled from a
  map from glyph identifier to slice. The parsed `GlyphData` remains useful for
  extracting component glyph identifiers from composite descriptions.
- **`loca` writer.** `GlyphMapping` has no `Write` implementation. Add one,
  along with a constructor deriving offsets from a sequence of glyph lengths.
  The offset format recorded in `head` is kept as is, since glyph-keyed patches
  cannot change it.
- **`cmap` lookup helpers.** Formats 4, 6, 12, and 14 already parse. Expose a
  map from code point to glyph identifier and a map for variation sequences so
  that the encoder can go from a code-point segment to glyph identifiers.

## opentype

- **`gvar` table.** Not present. Parse the header, shared tuples, and the
  per-glyph offset array with its short or long flag, exposing each glyph's
  variation data as a slice. Writing must regenerate offsets and promote short
  to long when restored data no longer fits. Glyph records stay opaque.
- **`GSUB` glyph closure.** All lookup types already parse. Add a function that
  takes a glyph set and returns the glyphs reachable through single, multiple,
  alternate, ligature, contextual, chained, and reverse chained substitutions,
  iterating to a fixed point. Closing over all lookups regardless of feature is
  a safe superset to start with; restriction by feature tag can come later.
- **`COLR` layer closure.** Optional. Only needed for color fonts.

## postscript

- **`CFF` writer.** There is no `Write` support. The encoder needs to emit the
  header, `INDEX` structures with recomputed `offSize`, and `DICT` operands.
  Offsets in `DICT`s should be written at a fixed five-byte width so that moving
  the `CharStrings` `INDEX` does not perturb other offsets.
- **`CharStrings` relocation.** A transform that moves the `CharStrings`
  `INDEX` to the end of the table, updates the `CharStrings`, `Private`,
  `charset`, `Encoding`, `FDArray`, and `FDSelect` offsets that shift, and
  reports the final `CharStrings` offset for the patch map. The specification
  requires `CharStrings` to be last with nothing overlapping it.
- **Raw charstring access.** Per-glyph byte slices and a rebuild from a map
  from glyph identifier to slice. Stripped glyphs become a one-byte `endchar`.
  Subroutines stay whole in the initial font because patches cannot touch them.

## inctype

- **Patch map table** (`IFT ` and `IFTX`, format 2): reading and writing,
  including the entry encoding, the sparse bit set codec, and the URL template
  expansion. The specification's worked examples serve as test vectors.
- **Glyph-keyed patch** (`ifgk`): reading and writing, with Brotli via the
  `brotli` crate.
- **Encoder.** Takes a font and a segmentation (sets of code points, optionally
  feature tags and design-space ranges) and emits the initial font and the
  patches. Uses the closure from `opentype` and composite components from
  `truetype` to satisfy the glyph closure requirement: the glyphs in the
  patches loaded for a subset definition must be a superset of the glyph
  closure of that definition.
- **Applier.** Applies glyph-keyed patches to a font subset following the
  specification's algorithm, including marking entries as ignored in the patch
  map. Used in tests to verify that applying all patches reproduces the original
  glyph tables byte for byte.

## Order

1. `truetype`: file writer, raw `glyf`, `loca` writer, with a test that reads
   and rewrites a TrueType font unchanged.
2. `postscript`: `CFF` writer and `CharStrings` relocation, with a test that the
   relocated font still parses and yields the same charstrings.
3. `opentype`: `gvar`.
4. `opentype`: `GSUB` closure, combined with composite closure from `truetype`.
5. `inctype`: patch map, patch format, encoder, applier.

Steps 1 and 2 are independent. Step 5 cannot be exercised end to end until
steps 1 through 4 exist, but the sparse bit set and URL template codecs can be
built and tested against the specification's examples at any time.

[ift]: https://www.w3.org/TR/IFT/
