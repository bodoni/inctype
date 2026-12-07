# Plan: table-keyed patches

## Goal

Encodings produced by inctype are currently glyph-keyed only. Glyph-keyed
patches can modify only `glyf` with `loca`, `gvar`, `CFF`, and `CFF2`, so every
other table has to be complete in the initial font for the fully expanded font
to be equivalent to the original one. The initial font is therefore heavier
than a classical subset. Measured with a Latin subset (U+0020–U+007E), as WOFF2:

| Font                    | fontTools subset | Initial font today |
| ----------------------- | ---------------: | -----------------: |
| Source Serif Pro        |          14.5 KB |            26.4 KB |
| Crimson Text            |          16.8 KB |            24.7 KB |
| Open Sans Italic        |           8.4 KB |            28.0 KB |
| M+ 2p                   |           8.2 KB |            60.2 KB |
| Proxima Nova Devanagari |          11.5 KB |            48.2 KB |
| Noto Serif Bengali      |          40.6 KB |            98.5 KB |

The excess consists of `cmap`, `GSUB`, `GPOS`, `GDEF`, `kern`, and `post` kept
whole. Keeping glyph identifiers costs almost nothing once compressed
(fontTools with `--retain-gids` is within 0–15 percent of fully renumbered as
WOFF2), so the plan keeps glyph identifiers throughout.

Table-keyed patches replace or update whole tables, which allows the initial
font to carry tables reduced to the base and patches to extend them. The goal is
an initial font within 10–20 percent of fontTools with `--retain-gids` as WOFF2,
with the fully expanded font equivalent to the original one.

## Background

The following is taken from the editor's draft of the specification (4
November 2026), the reference encoder, w3c/ift-encoder, and the client,
googlefonts/fontations (`incremental-font-transfer` 0.11), as established in
phase 1.

- Glyph-keyed patches may modify only glyph data, and "No other tables in the
  font can be modified" (§6.3.1), so a glyph-keyed encoding "will have to
  include all other font table data in the initial font file" (§7.1).
- Encoders should, not must, produce fully expanded fonts equivalent to the
  original ones (§7, requirement 4), and "functionally equivalent" is not
  defined. Dropping glyph names is taken to be acceptable.
- Table-keyed patches replace or update whole tables (§6.2) and may replace
  the patch maps themselves, which they typically do.
- The patch format of a patch map is 1 for table-keyed patches with full
  invalidation, 2 for table-keyed patches with partial invalidation, and 3 for
  glyph-keyed patches with no invalidation (§6.1); `patch::Format` already
  distinguishes them.

## Phase 1: specification (done)

The questions are settled as follows.

1. Layout (§6.2). The patch is the tag `iftk`, a reserved `u32` set to zero,
   the compatibility identifier as four `u32`, `patchesCount` (`u16`), and
   `patchesCount + 1` offsets (`Offset32`) from the start of the patch in
   ascending order. Each entry is a tag, flags (`u8`), the largest size of the
   decompressed data (`u32`), and a Brotli stream extending to the next offset.
   Bit 0 of the flags replaces the table, and bit 1 removes it, which takes
   precedence; the other bits are undefined. Entries are processed in order,
   and the first entry for a tag wins. Unused data in a Brotli stream is an
   error. Nothing is said about data after the last entry.
2. Application (§6.2.1). The compatibility identifier of the patch has to equal
   the one of the patch map that listed it, or application fails. Replacing
   entries are decompressed without a dictionary. Other entries are
   decompressed with the current table as a shared LZ77 dictionary, and a
   missing table is an error. Tables without entries are copied. Nothing
   forbids replacing `IFT ` or `IFTX`, and the specification's own example
   updates `IFT `.
3. Invalidation (§4.1, §4.3). Full invalidation invalidates every other patch
   and changes both compatibility identifiers. Partial invalidation invalidates
   the patches of its own patch map and changes only that map's identifier. No
   invalidation changes nothing. The identifiers of `IFT ` and `IFTX` must
   differ. The client reparses the patch maps after every application and
   selects patches with full invalidation first, then with partial
   invalidation, `IFT ` before `IFTX`, and then the rest. At most 100
   invalidating patches and 2000 patches in total are applied per extension.
4. Compatibility identifiers (§5.3). They should be random and never reused
   within an encoding. Every state of the font gets a new identifier for each
   patch map that changes; the reference encoder generates one per state.
5. Glyph count. Table-keyed patches may change `maxp`, but they "must not
   change the glyph to glyph ID assignments used in the original font" (§7.1),
   and glyph-keyed patches cannot change the count at all (§6.3.1). The initial
   font of a mixed encoding therefore needs the full glyph count, which keeping
   glyph identifiers provides. With WOFF2 and transformed `glyf` and `loca`,
   table-keyed patches should not modify those two tables (§5.1).
6. Mixed encodings (§5, §7.1). All table-keyed entries go into one patch map
   and all glyph-keyed entries into the other. Table-keyed patches with partial
   invalidation in `IFT ` leave the glyph-keyed patches in `IFTX` valid, as long
   as they do not alter glyph data.
7. Reference encoder. It uses mixed mode whenever outlines are segmented, with
   table-keyed patches for all tables except `glyf`, `loca`, `gvar`, `CFF`, and
   `CFF2`, partial invalidation in mixed mode, and full invalidation when only
   table-keyed patches are used. Each state is cut by HarfBuzz with glyph
   identifiers kept, the outline of `.notdef` kept, and CFF desubroutinized.
   The patch graph has one node per state and, by default, one outgoing patch
   per remaining segment; `jump_ahead` (default 1) adds patches covering
   several segments at once, `max_depth` (default unlimited) caps the depth,
   and prefetch lists are optional. Patches are always Brotli diffs against
   the previous state at quality 11; no path for replacement was found.
8. Brotli with a custom dictionary is available in pure Rust on both sides:
   `brotli` exports `BrotliCompressCustomIoCustomDict` and
   `set_custom_dictionary`, and `brotli-decompressor` provides
   `Decompressor::new_with_custom_dict`, while the client attaches the
   dictionary to `brotli-decompressor` directly. That the two agree is to be
   verified by tests against the client in phase 5.

## Phase 2: truetype (done)

Writing support for the tables that are reduced or rewritten:

1. `cmap`: done in 0.52.0. All encodings and the table can be written, the
   latter sharing identical encodings, and encodings in formats 4, 12, and 14
   can be created from mappings (`Format4::from_mapping`,
   `Format12::from_mapping`, and `Format14::from_mapping`, the last together
   with `Format14::default_sequences`). Formats 0 and 6 have no builders, as
   formats 4 and 12 are written instead.
2. `post`: done in 0.52.1. Versions 1 and 3 can be written, and any version
   can be converted to version 3 via `PostScript::to_version3`, which keeps the
   header and drops the glyph names. Version 2 stays read-only.
3. `kern`: done in 0.52.1 (`tables::kerning`, re-exported as `Kerning`). The
   table is used by some TrueType-outline fonts alongside or instead of `GPOS`
   and is large in some, such as Open Sans. Subtables in format 0 are read
   relying on the number of pairs, since their length overflows in fonts with
   many pairs, written as read, and created via `Format0::from_pairs`, which
   sorts the pairs and computes the counts and the search fields; pruning is
   filtering the pairs. Subtables in other formats are kept as raw bytes and
   copied unchanged. Apple's version 1 of the table is not supported.
4. Tables keeping their size with identifiers kept (`hmtx`, `vmtx`, `hhea`,
   `maxp`, `OS/2`, `head`) need no changes. `OS/2` Unicode ranges and
   `head`/`hhea` bounds are left as they are at first; updating them is a later
   refinement.

## Phase 3: opentype

Writing and pruning of the layout tables, the largest part of the work.

All tables that subsetting or table-keyed patches change can now be written:
`cmap`, `post`, and `kern` in `truetype` (0.52.1); `GDEF`, `GPOS`, `GSUB`, and
`COLR` in `opentype` (0.45.0), along with `gvar`; CFF in `postscript`; and
`glyf` with `loca` via the font layer of `inctype`. The other tables (`hmtx`,
`hhea`, `maxp`, `OS/2`, `CPAL`, `fvar`, and so on) do not depend on which
glyphs are kept, since glyph identifiers are kept, and are copied as raw bytes.

1. Writing of `GSUB` and `GPOS`. `GPOS` is done in 0.45.0: the directory, the
   script list (with language systems), the feature list, feature variations,
   the lookup list with flags and mark-filtering sets, contexts and chained
   contexts in all three formats (shared with `GSUB`), extension lookups, and
   all lookup types with value and anchor records, including device and
   variation-index tables. Lookup headers are placed before their tables and the
   tables of extensions at the end of the table, as compilers do, and the
   ligature array shares its anchors across ligatures. The tables of the
   fixtures and of several larger fonts read back equivalent to the original
   ones, ignoring offsets, with sizes between 4 percent smaller and 24 percent
   larger. `GSUB` is done in 0.45.0 as well, with all lookup types, including
   reversed chained contexts; the tables of the fixtures, feature variations
   included, and of several larger fonts read back equivalent to the original
   ones, with sizes between 12 percent smaller and 14 percent larger.
2. Reading of feature variations in full: done in 0.45.0, together with their
   writing. Feature parameters (`size`, `ss01`–`ss20`, and `cv01`–`cv99`),
   which were not kept, are now read according to the feature.
3. Writing of `GDEF`: done in 0.45.0. Glyph classes, attachment points,
   ligature carets (all three formats, with device and variation-index
   corrections), mark classes, mark-glyph sets, and the item variation store
   (with its region list, which is now read as well) are written, with offsets
   computed and identical subtables written once. The tables of the fixtures
   are written back with their original sizes, and byte for byte in all but
   one case, which orders shared subtables differently. Three bugs in reading
   were fixed along the way: the item variation store of version 1.3 was read
   from the offset of the mark-glyph sets, ligature carets failed to parse due
   to reading their format as 32 bits, and device corrections read one word
   too many when their deltas filled whole words.
4. A serializer for sharing across the whole table, which precedes pruning.
   Done: `bytewise` (formerly `typeface`) serializes via an object graph with
   typed offsets, sharing identical subtables across the whole table, and
   `opentype` 0.46 writes `GSUB`, `GPOS`, `GDEF`, and `COLR` through it, at
   most at the original sizes, deterministically, and with lookups turned into
   extensions when offsets do not fit.
   `inctype` depends on `bytewise` 0.8, `truetype` 0.54, and `opentype` 0.46.
5. Pruning given the glyphs to keep, and, for renumbered glyphs, remapping
   them, with lookup indices kept stable (lookups that become empty stay as
   empty lookups) so that features and feature variations keep referring to
   the right lookups:
   - coverage tables and class definitions are reduced to kept glyphs, and the
     data indexed by coverage (substitutes, ligatures, pair sets, anchors) is
     reduced alongside;
   - rules are dropped when they need a glyph that is not kept, and subtables
     when nothing remains;
   - glyph classes, attachment points, carets, and mark sets in `GDEF` are
     reduced to kept glyphs.
   Done in `opentype` (`layout::mapping`): a `Mapping` from kept glyphs to
   their new identifiers, which keeps or renumbers them in their order, and
   `Remap` implemented for the three tables, which prunes and remaps at once.
   Classes of no glyph kept are dropped from pair adjustments and contexts in
   format 2, together with their records and rules. The item variation store
   of `GDEF` is pruned to the delta sets still referred to by `GDEF` and
   `GPOS`, whose references are renumbered (`prune_variations`).
6. Round-trip tests on all fixtures (read, write, read, compare) before any
   pruning, and closure tests after pruning (the closure over the pruned table
   equals the closure over the original restricted to kept glyphs).
   Done in `tests/remap.rs`: for the printable ASCII of each fixture, the
   closure over `GSUB` pruned to the closure of the request equals that
   closure, renumbered or not; the adjustments of all pairs of kept glyphs and
   the rules of contexts in format 2, expanded into kept glyphs, are the same
   before and after; and the pruned tables are written, read back, and are no
   larger than the original ones.
7. `COLR`: writing is done in 0.45.0, for both versions. The paints are placed
   in the order of the original table, which keeps the offsets between them
   forward, and their color lines and transformations follow them, with
   identical ones placed once. The tables of the fixtures, including the
   83,843 paints of Noto Color Emoji, are written back with their original
   sizes and read back equivalent. Pruning is left for later, as it matters
   for color fonts only.

## Phase 4: subsetting in inctype

A standalone subsetter, which validates phases 2 and 3 and is useful on its own:

1. `subset(font, &definition) -> Result<Vec<u8>>`, keeping glyph identifiers:
   the closure (as in the encoder), emptying the other glyphs, `cmap` reduced to
   the code points of the definition (formats 4 and 12 rebuilt, 14 filtered, 0
   and 6 adjusted in place), `GSUB`, `GPOS`, `GDEF`, and `kern` pruned, and
   `post` converted to version 3.
2. Tests: the result parses, code points outside the definition are absent
   from every encoding, kept glyphs equal the original ones, layout refers only
   to kept glyphs, and the result shapes like the original for text within the
   definition (checked against the client where possible).
3. Renumbering as an option: the glyphs kept get consecutive identifiers in
   their original order, and every table indexed by glyph or referring to
   glyphs is rewritten accordingly, so that the result is a true subset
   without placeholder entries. Done for `cmap`, `kern`, `glyf` with `loca`,
   `hmtx` with `hhea`, `maxp`, `OS/2` (whose ranges of characters are pruned
   to the characters kept), and `post` in `truetype` 0.54.2, and for `GSUB`,
   `GPOS`, `GDEF`, `COLR`, and `gvar` in `opentype`, all via `Mapping` and
   `Remap` in `truetype::glyph`. The layer list of `COLR` is pruned to the
   layer ranges that the paints reachable from the glyph paints kept refer
   to, shared and overlapping ones once, with those paints renumbered and the
   paints reachable only from the other layers no longer written, which takes
   `COLR` of Noto Color Emoji pruned to the closure of printable ASCII and the
   emoticons from 1078260 bytes to 17289. The same is done for CFF:
   - CFF in `postscript` 0.25.1, in this order:
     - remapping: done via `FontSet::remap`, which takes pairs of original and
       new identifiers since `postscript` does not depend on `truetype`. The
       character strings move to their new identifiers, with the identifiers
       that no glyph is mapped to getting `endchar`; the character set is
       rebuilt in its most compact format, with the ISO Adobe one made explicit;
       the glyph-to-dictionary encoding is rebuilt in format 3 or 0, whichever
       is smaller; and custom encodings map their codes to the new identifiers
       unless these are kept. Keeping the first 150 glyphs of Noto Sans JP takes
       its CFF from 4210955 bytes to 247427, which consist mostly of
       subroutines;
     - dropping the font dictionaries that no glyph kept selects, together with
       their private dictionaries and local subroutines, and renumbering the
       glyph-to-dictionary encoding: done as part of `FontSet::remap`, with the
       identifiers that no glyph is mapped to referring to the first dictionary
       kept. Keeping the first 150 glyphs of Noto Sans JP leaves 3 of its 18
       dictionaries and takes its CFF to 48433 bytes;
     - pruning the strings to those still referred to by the character set,
       the top and font dictionaries, and custom encodings, and renumbering
       their identifiers: done as part of `FontSet::remap`, keeping the strings
       in their order. Keeping the first 150 glyphs takes the strings of Noto
       Sans JP from 23 to 8 and those of Source Serif Pro from 322 to 54, and
       the CFF of Noto Sans JP to 47971 bytes;
     - pruning the global and local subroutines to those the character strings
       kept call, directly or not, and rewriting the calls, whose operands
       depend on the number of subroutines via the bias: done as part of
       `FontSet::remap`, following the character strings as executed so that
       hint masks are skipped correctly. The subroutines stay as they are if a
       character string computes its operands with arithmetic, storage, or
       conditional operators, or calls a subroutine with an operand given
       elsewhere. Keeping the first 150 glyphs takes the CFF of Noto Sans JP to
       11716 bytes and that of Source Serif Pro from 37741 to 13366.
4. Measurement against fontTools with and without `--retain-gids` on the fonts
   above, raw and as WOFF2, recorded in this document.

## Phase 5: table-keyed patches in inctype

1. `patch::table_keyed` with `Table` (re-exported as `patch::TableKeyed`) and
   the entry type, reading and writing, following the conventions of
   `patch::glyph_keyed`.
2. Creation of entries: replacement (Brotli without dictionary, as for
   glyph-keyed patches) first for its simplicity, then diffs (Brotli with the
   current table as a custom dictionary), which make table-keyed patches
   compact and which the reference encoder uses exclusively.
3. Application in `apply`: the compatibility check, decompression with or
   without the dictionary (`brotli-decompressor` with a custom dictionary),
   dropping and replacing tables in the order of entries with the first entry
   per tag winning, copying the others, and taking the patch maps from the
   patch.
4. Invalidation in `apply` and in `Map::intersect`-based selection, following
   the order of the client, so that a sequence of selections and applications
   in inctype matches the client.
5. Tests against the client: patches written by inctype are applied by the
   client with the same result, and selection agrees at every step.

## Phase 6: encoding with table-keyed patches

Table-keyed patches with invalidation require patches from every state the font
can reach, which grows combinatorially with the number of segments, so the
encoder starts simple:

1. Table-keyed alone, two states: the initial font is the subset of phase 4 for
   the base with glyphs renumbered, and a single patch with full invalidation
   (format 1, as the reference encoder uses without glyph-keyed patches) turns
   it into the full font (tables and glyphs), selected whenever the request goes
   beyond the base. This already brings the first load to the level of a subset.
   The full font carries no patch map.
2. Table-keyed alone, a chain of states, each a subset with glyphs renumbered:
   segments are applied in a fixed order (for instance by script), each state
   offering one patch to the next state that covers what the request needs. The
   number of patches stays linear.
3. Mixed with glyph-keyed patches, the target design: `IFT ` with table-keyed
   patches with partial invalidation (format 2) for coarse steps (all tables
   except glyph data, per group of segments such as a script), and `IFTX` with
   the existing glyph-keyed patches for outlines, which stay valid across
   table-keyed patches. Each state gets a new random identifier for `IFT `, and
   `IFTX` keeps its own, different one. The initial font keeps the full glyph
   count.
4. Options for choosing between the designs and the granularity of the steps,
   modeled on `jump_ahead` and `max_depth` of the reference encoder, with
   defaults chosen by measurement.
5. Measurement: first load, the bytes for typical sequences of pages, and the
   number of round trips, against fontTools subsets and the current
   glyph-keyed encoding.

## Testing

Each phase adds round-trip tests for what it writes, tests against the client
for what it produces, and keeps the existing tests of the glyph-keyed encoding
passing. Fixtures stay small and openly licensed; measurements on larger fonts
are run locally and recorded here.

## Out of scope

- `CFF2` and desubroutinization of CFF.
- Glyphs reachable only via `MATH`, `JSTF`, AAT tables, or CFF `seac`. For
  the last, `FontSet::remap` refuses character strings composing accented
  characters with `endchar` instead of silently breaking them.
- Design-space segments, which table-keyed patches would enable, are left for
  a later plan.
