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

Whatever is produced is required to be readable by the client implementation in
[googlefonts/fontations][fontations], which is what Chromium builds on. Where
the specification and the client disagree, the client is followed, and the
deviation is noted in the code. The tests in `tests/client` hand the output to
the client and compare the outcome.

## truetype

- **Font file writer.** `truetype::write` takes a version and an ordered list
  of tags and table data, and handles the directory, the header fields, the
  padding, the checksums, and the `head` adjustment. This allows adding `IFT `
  and `IFTX` and replacing glyph tables with raw bytes. The writer in `font`
  is a thin wrapper over it.
- **Raw `glyf` access.** `glyph_data::split` gives the bytes of each glyph as
  driven by `loca`, and `glyph_data::join` assembles `glyf` and `loca` back from
  such bytes. The parsed `GlyphData` remains useful for extracting component
  glyph identifiers from composite descriptions.
- **`loca` writer.** `GlyphMapping` has `Write` and `from_sizes`, which derives
  the offsets from a sequence of glyph sizes. The offset format recorded in
  `head` is kept as is, since glyph-keyed patches cannot change it.
- **`cmap` lookup helpers.** `CharacterMapping::select` picks an encoding, and
  `Encoding::characters` and `Encoding::mapping` give the code points and the
  map from code point to glyph identifier for formats 0, 4, 6, and 12. For
  format 14, the default and non-default sequences behind each variation
  selector are read, and `Encoding14::mapping` gives the map from a code point
  and a variation selector to a glyph identifier for the sequences that have
  glyphs of their own.
- **Composite glyph closure.** `GlyphData::closure` takes a glyph set and
  returns it extended with the components of composite glyphs, to a fixed
  point, in the manner of the closures in `opentype`.

## opentype

- **`gvar` table.** `GlyphVariations` reads the header, the shared tuples, and
  one opaque byte vector per glyph, for both short and long offsets. With short
  offsets, a glyph's bytes include its padding. Writing regenerates the header
  and the offsets, laying out the offsets, the shared tuples, and the data in
  this order, and promotes short offsets to long when the data no longer fits.
- **Extension lookups.** `ExtensionSubstitution` and `ExtensionPositioning`
  read the table they wrap and expose it as `table`. Large fonts routinely
  place all of `GSUB` behind extensions, so the closure has to see through
  them.
- **Glyph helpers.** `Coverage::get` and `Coverage::iter` give coverage
  indices, and `Class::get` and `Class::iter` give classes, where glyphs that
  are not listed belong to class zero.
- **`GSUB` glyph closure.** `GlyphSubstitution::closure` takes a glyph set and
  returns it extended with the glyphs reachable through single, multiple,
  alternate, ligature, and reverse chained substitutions, iterating to a fixed
  point. All lookups are applied to all glyphs regardless of script, language,
  feature, and context, which is a safe superset. Contextual and chained
  substitutions need no handling of their own, since the lookups they refer to
  are applied as any other. Restriction by feature tag and by context can come
  later.
- **`COLR` table.** `ColorGlyphs` reads both versions: the glyphs and the
  layers of version 0, and the glyph paints, the layer paints, the clips, the
  delta-set index map, and the item variation store of version 1. The paints
  form a graph, and they are kept in a map keyed by offsets from the beginning
  of the table, with each paint read once.
- **`COLR` glyph closure.** `ColorGlyphs::closure` takes a glyph set and returns
  it extended with the glyphs needed for drawing them: the layer glyphs of
  version 0, and the glyphs found by walking the paints of version 1, following
  references to layers and to other glyphs. Both versions are applied, since a
  client may support only the former.

## postscript

- **`CFF` writer.** `Write` for every structure and for `FontSet` as a whole.
  The layout follows the order given in the standard, except that the
  `CharStrings` `INDEX` is written last, as the specification requires for
  incremental fonts. Offsets in `DICT`s are written at a fixed five-byte width
  so that the layout can be computed in a single pass. `Operations` preserves
  the order of appearance, and offsets are substituted at write time rather
  than stored in the parsed value.
- **`CharStrings` offset.** `FontSet::operations` reads the top dictionaries
  without reading anything else, which yields the offset for the patch map.
- **Raw charstring access.** Already provided by `Index`: reading the
  `CharStrings` `INDEX` gives one byte vector per glyph, and writing it back
  recomputes the offsets. Replacing entries, with a one-byte `endchar` for
  stripped glyphs, is the applier's job in `inctype`, just as it is for `glyf`
  via `split` and `join` in `truetype`. Subroutines stay whole in the initial
  font because patches cannot touch them.

## inctype

- **Sparse bit set.** `SparseBitSet` reads the header and the tree data,
  walking the levels to find where the data end, and writes them back.
  `SparseBitSet::values` decodes the members given a bias, and
  `SparseBitSet::new` encodes a set of values with a chosen branch factor,
  collapsing subtrees that are filled completely.
- **URL template.** `url_template::expand` expands a template for an entry
  identifier, which is either an integer or a string. The base32hex and
  base64url encodings come from `data-encoding`.
- **Patch map table.** `PatchMap` reads and writes the table behind `IFT ` and
  `IFTX`: the header, the URL template, the offsets to the charstrings of `CFF`
  and `CFF2`, the entries, and the string data. An `Entry` holds what is
  stored, with its flags telling which fields are present. `PatchMap::ids` and
  `PatchMap::urls` give the identifiers and the addresses of each entry, which
  depend on the entries before it. The deltas of the identifiers are halved
  rounding toward zero, as the client does, and not down, as the specification
  says.
- **Glyph-keyed patch** (`ifgk`). A header of 29 bytes, which is the tag, a
  reserved field, the flags, the compatibility identifier, and the largest
  size of what follows when decompressed, and then a plain Brotli stream. The
  stream holds the glyph identifiers, 16 or 24 bits wide as the flags say, the
  table tags, the offsets, one per table and glyph and one more, and the glyph
  data. The identifiers and the tags are strictly ascending, and the offsets
  are ascending. Reading and writing, with Brotli via the `brotli` crate.
- **Encoder.** Takes a font and a segmentation (sets of code points, optionally
  feature tags and design-space ranges) and emits the initial font and the
  patches. Goes from code points to glyphs via `cmap`, including the variation
  sequences of format 14, and then combines the closures over `GSUB` and `COLR`
  from `opentype` and the one over composite glyphs from `truetype`, repeating
  until nothing is added, to satisfy the glyph closure requirement: the glyphs
  in the patches loaded for a subset definition must be a superset of the
  glyph closure of that definition.
- **Applier.** Applies glyph-keyed patches to a font subset following the
  specification's algorithm, including marking entries as ignored in the patch
  map. Used in tests to verify that applying all patches reproduces the original
  glyph tables byte for byte. What the client expects of the font shapes both
  the encoder and the applier:
  - the number of glyphs is taken from `maxp`, and a patch cannot go beyond it;
  - the format of `loca` cannot change, and with the short one, each glyph is
    padded to an even size;
  - the offsets of `gvar` are promoted from short to long when needed;
  - the offset to the charstrings of `CFF` is taken from `IFT ` and not from
    `IFTX`, the number of charstrings has to equal the number of glyphs, and
    the table is rebuilt as what precedes that offset followed by a new
    `INDEX`, whose offset size grows when needed;
  - when several patches carry the same glyph, the first one wins.

## Order

1. [x] `truetype`: file writer extracted from `font`, raw `glyf`, `loca`
   writer, with a test that reads and rewrites a TrueType font unchanged.
2. [x] `postscript`: `CFF` writer and `CharStrings` relocation, with a test that
   the relocated font still parses and yields the same charstrings.
3. [x] `opentype`: `gvar`.
4. [x] `opentype`: extension lookups, `GSUB` closure, `COLR` table and
   closure.
5. [x] `truetype`: composite glyph closure and the map for variation
   sequences.
6. [x] `inctype`: sparse bit set and URL template codecs, tested against the
   examples in the specification.
7. [x] `inctype`: patch map table, reading and writing.
8. [ ] `inctype`: glyph-keyed patch, reading and writing.
9. [ ] `inctype`: encoder and applier, with a test that applying all patches
   reproduces the original glyph tables byte for byte, and another that the
   client arrives at the same.

Steps 1 through 5 are what the encoder needs from the other crates, and they
are complete. Step 7 builds on step 6, step 8 is independent of both, and
step 9 builds on all of them.

[fontations]: https://github.com/googlefonts/fontations
[ift]: https://www.w3.org/TR/IFT/
