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
4. Tables keeping their size with identifiers kept (`hhea`, `maxp`, `head`)
   need no changes. The metrics of the glyphs not kept are zeroed in `hmtx`
   and `vmtx`, and the Unicode ranges of `OS/2` are pruned, as phase 4 found
   necessary. The bounds of `head`/`hhea` are left as they are; updating them
   is a later refinement.

## Phase 3: opentype (done)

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
   `inctype` depends on `bytewise` 0.8, `truetype` 0.57, and `opentype` 0.49.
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
   sizes and read back equivalent. Pruning is done as well, via `Remap` with
   glyph identifiers kept or renumbered: the base glyphs, glyph paints, and
   clip boxes of the glyphs not kept are dropped, the layers of the base
   glyphs kept stay, shared ones once, and the layer list is pruned as
   described in phase 4. In `tests/remap.rs`, the closure, paints, layers, and
   clip boxes of the glyphs kept are the same before and after. It is not yet
   used in `inctype`, which reads `COLR` only for the closure.

## Phase 4: subsetting in inctype (done)

A standalone subsetter, which validates phases 2 and 3 and is useful on its
own. It is `subsetter::subset(font, &definition, &options) -> Result<Vec<u8>>`,
re-exported as `inctype::subset`, with `renumber` as its only option. The
subset definition, formerly `Subset`, is now `Definition`.

1. Keeping glyph identifiers and the number of glyphs. Done: the closure (as
   in the encoder, moved to a module of its own), emptying the other glyphs in
   `glyf`, `gvar`, and CFF, `cmap` reduced to the code points of the definition
   (formats 4 and 12 rebuilt and 14 filtered in the Unicode encodings, the
   others reduced to the glyphs kept, and those in unknown formats dropped),
   `GSUB`, `GPOS`, `GDEF` (with its delta sets), `kern`, and `COLR` pruned,
   `post` converted to version 3, and `DSIG` dropped. Beyond the original plan,
   the metrics of the glyphs not kept are zeroed in `hmtx` and `vmtx`, which
   were the main excess (M+ 2p was 2.85 times fontTools as WOFF2 before and
   1.09 after), and the Unicode ranges of `OS/2` are pruned. The other tables,
   `HVAR` included, are kept as they are. For CFF, the last glyph is kept
   through `FontSet::remap` and emptied afterward so that the number of glyphs
   stays.
2. Tests. Done in `tests/subsetter.rs` on all fixtures in both modes: the code
   points of the Unicode encodings are within the definition, and those of the
   definition that the font has stay; the closures over `GSUB` and `COLR` stay
   within the glyphs; the glyphs kept with identifiers kept are those
   renumbered, in the same order; and texts within the definition, Kannada
   included, are shaped as by the original font, with the same glyphs,
   positions, and outlines, those of color layers included, at the default and
   at another location of variable fonts, and with optional features. The
   shaping is done by `harfrust` and the outlines are drawn by `read-fonts`,
   since the client does neither. In addition, fontTools finds the outlines
   and metrics of Basic Latin unchanged in the subsets of the fonts measured.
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
   Done in `inctype` as well, where `maxp`, `hmtx` with `hhea`, `vmtx` with
   `vhea` (read as the horizontal ones with the version set aside, since
   `truetype` rejects version 1.1 of the header), `glyf` with `loca`, `gvar`,
   CFF, and `HVAR` are rewritten. `HVAR` gets maps for the glyphs kept, and its
   delta sets are pruned to those referred to; this is done in `inctype` and
   would sit better in `opentype`. Dropping `HVAR` instead changes advances by
   a unit away from the default location. The other tables go by an allowlist:
   those known not to depend on glyph identifiers are kept (`BASE`, `CPAL`,
   `MVAR`, `PCLT`, `STAT`, `TTFA`, `VDMX`, `avar`, `cvar`, `cvt `, `fdsc`,
   `feat`, `fpgm`, `fvar`, `gasp`, `head`, `ltag`, `meta`, `name`, `prep`, and
   `trak`); `hdmx`, `LTSH`, and those private to font editors (`Debg`, `FFTM`,
   `PfEd`, and `TSI*`) are dropped; and any other table is rejected, as are
   `kern` subtables in formats other than 0 and metrics without a header.
   `BASE` is kept even though its coordinates in format 2 refer to glyphs.
4. Measurement against fontTools with and without `--retain-gids`. Done for
   Basic Latin (U+0020–U+007E), raw and as WOFF2 in KB, with fontTools set to
   keep what `inctype` keeps (the outline of `.notdef`, all names, and legacy
   `cmap` and `kern`) and to drop glyph names, which makes its results larger
   than in the table of the goal:

   | Font                    | Kept, fontTools | Kept, inctype | Ratio | Renumbered, fontTools | Renumbered, inctype | Ratio |
   | ----------------------- | --------------: | ------------: | ----: | --------------------: | ------------------: | ----: |
   | Source Serif Pro        |     42.2 / 18.5 |   42.0 / 17.8 |  0.97 |           36.2 / 16.4 |         37.8 / 16.8 |  1.02 |
   | Crimson Text            |     40.2 / 17.8 |   42.1 / 18.5 |  1.04 |           36.3 / 17.3 |         38.4 / 18.1 |  1.05 |
   | Open Sans Italic        |      23.2 / 9.5 |    23.7 / 9.7 |  1.02 |            18.2 / 9.5 |          18.7 / 9.7 |  1.02 |
   | M+ 2p                   |     106.8 / 8.9 |   129.7 / 9.7 |  1.09 |            24.0 / 8.8 |          25.4 / 9.2 |  1.05 |
   | Proxima Nova Devanagari |     39.8 / 12.3 |   49.5 / 13.9 |  1.14 |           29.1 / 11.8 |         35.4 / 13.5 |  1.15 |
   | Noto Serif Bengali      |     83.9 / 42.2 |   94.4 / 47.7 |  1.13 |           75.5 / 41.6 |         79.1 / 43.3 |  1.04 |

   The ratios are of the WOFF2 sizes, all within the target of 10–20 percent.
   The rest of the difference is mostly in `GSUB` and `GPOS`, which keep all
   scripts and features and the lookups that became empty.

5. A sweep over a broad collection. Done on 37,765 fonts, each subset to
   Basic Latin, to a part of its own code points, and to a run of them, in
   both modes, and compared with the original by shaping and outlines. Two
   defects were found and fixed: the class definition of `GDEF` was dropped
   when no glyph kept had a class, upon which shapers fall back to classes
   derived from Unicode and zero the advances of marks, so an empty one is
   now kept; and fonts with `morx` were subset as if they had no layout. The
   tables whose glyphs are not followed (`MATH`, `mort`, and `morx`) are now
   rejected in both modes, and `JSTF` and those of Graphite (`Feat`, `Glat`,
   `Gloc`, `Silf`, and `Sill`) are dropped in both. After the fixes, no subset
   differs from its original; 272 fonts are rejected in one mode or both.
   The sweep also showed the serializer of `bytewise` to be quadratic in the
   number of offsets that do not fit, taking up to 46 seconds for a subset of
   Noto Sans Duployan, since it attached one target at a time and reordered
   the objects after each. As of `bytewise` 0.8.5, the targets of all such
   offsets are attached at once, and the slowest subset takes 0.34 seconds.
   The output is the same for all but 63 of 225,687 subsets, which are 0.29
   percent larger taken together, the largest growth being 11 percent.

Left open:

- `VORG` and `VVAR` cannot be written, so fonts having them, such as Noto Sans
  JP, are rejected when renumbering (101 and 49 fonts of the sweep), as are
  those with `Silt` (49), `SVG ` (8), `prop` (4), and `GISD` (4).
- `truetype` rejects composite glyphs with a reserved flag set (13 fonts, the
  Ubuntu family), and `opentype` rejects a null offset to the script list (11
  fonts), in both modes.
- The class definition of `GDEF` is kept by `inctype` and would sit better in
  `opentype`.
- Resolving the offsets that do not fit undoes the sharing of objects, and
  lookups are promoted to extensions only when that fails, which costs size
  in the largest layout tables.
- `FontSet::remap` gives the glyphs emptied with identifiers kept the string
  or character identifier zero, whereas fontTools and HarfBuzz keep their
  original ones. The subsets are rendered and shaped correctly, but fontTools
  cannot recompile the CFF of a CID-keyed one. The subset of Noto Sans JP is
  0.70 of the one of fontTools as WOFF2 for the same reason.
- Glyph-keyed patches for CFF carry the original character strings, which call
  subroutines by their original numbers, so the mixed design of phase 6 cannot
  prune subroutines in the initial font as the subsetter does.

## Phase 5: table-keyed patches in inctype (done)

1. The patch. Done in `patch::table_keyed` with `Table` (re-exported as
   `patch::TableKeyed`) and `Patch` for the entry of a table, with reading and
   writing, following the conventions of `patch::glyph_keyed`.
2. Creation. Done: `Patch::from_data` replaces a table (Brotli without a
   dictionary), `Patch::from_difference` turns the current table into the new
   one (Brotli with the current table as a custom dictionary), and
   `Patch::from_removal` removes it. `Table::from_tables` turns one set of
   tables into another, leaving out those that are the same, removing those
   that are gone, and taking differences otherwise. The window covers the
   dictionary and the data up to 16 MiB, beyond which only the end of the
   dictionary is of use. A table that is empty is replaced, since the client
   fails on an empty dictionary. The dictionary pays off from quality 5; at
   quality 2 the differences are barely smaller than replacements.
3. Application. Done in `apply`: the patch is found by the entry listing its
   URL, its compatibility identifier has to be the one of that patch map, the
   tables are removed or replaced in the order of the entries with the first
   one per tag winning and each referring to the table as it was, the others
   are kept, and the patch maps are those that result. Data past the end of a
   stream and data larger than stated are errors.
4. Invalidation. Done: `select` gives the URLs to apply next in the order of
   the client, which is the first match with full invalidation alone, or
   else, for each of `IFT ` and `IFTX`, the first match with partial
   invalidation or all the matches without invalidation. Among the matches
   with invalidation, the largest intersection wins, and the earliest entry
   among equals. `apply` takes one step, applying a single table-keyed patch
   and leaving the rest for the next step, and `extend` repeats selecting,
   fetching, and applying until nothing is left, within the limits of 100
   invalidating patches and 2000 in total.
5. Tests against the client. Done in `tests/client`: the streams written are
   decoded by the client's decoder to the same data for sizes from one byte
   to 18 MB; a subset with glyphs renumbered and a single patch with full
   invalidation give the original font; and with table-keyed patches with
   partial invalidation in `IFT ` next to glyph-keyed ones in `IFTX`, the
   selection is the same at every step and so are the fonts. Streams produced
   by google/brotli are decoded as well.

Left open:

- The intersections are compared by code points and feature tags; the design
  space, which the specification prescribes comparing as well, is not.
- Glyph-keyed patches are tied to their patch map by the compatibility
  identifier alone, not by the entry listing their URL.
- An example with table-keyed patches is to come with the encoder of phase 6.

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
