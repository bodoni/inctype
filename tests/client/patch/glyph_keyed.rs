use inctype::patch::GlyphKeyed;
use inctype::patch::glyph_keyed::Patches;
use inctype::value::Write;
use random::Source;
use read_fonts::tables::ift::{
    CompatibilityId, GlyphKeyedPatch as OtherGlyphKeyedPatch, GlyphPatches as OtherGlyphPatches,
};
use read_fonts::{FontData, FontRead};
use shared_brotli_patch_decoder::{BuiltInBrotliDecoder, SharedBrotliDecoder};
use truetype::Tag;

#[test]
fn patches() {
    let mut source = random::default(42);
    let mut next = |limit: u32| source.read::<u32>() % limit;
    for round in 0..30 {
        let wide = round % 3 == 0;
        let glyph_count = next(30);
        let mut glyph_ids = vec![];
        let mut glyph_id = next(100);
        for _ in 0..glyph_count {
            glyph_ids.push(glyph_id);
            glyph_id += 1 + next(if wide { 5000 } else { 1000 });
        }
        if wide {
            glyph_ids.push(0x10000 + next(0xff0000));
        }
        let tags = [b"CFF ", b"CFF2", b"glyf", b"gvar"]
            .into_iter()
            .filter(|_| next(2) == 0)
            .map(|tag| Tag(*tag))
            .collect::<Vec<_>>();
        let data = (0..glyph_ids.len() * tags.len())
            .map(|_| {
                let size = [0, next(10), next(100), next(1000)][next(4) as usize];
                (0..size).map(|_| next(8) as u8).collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let patches = Patches {
            glyph_ids,
            tags,
            data,
            ..Default::default()
        };
        let compatibility_id = [next(1 << 24), next(1 << 24), next(1 << 24), next(1 << 24)];
        let table = ok!(GlyphKeyed::from_patches(
            compatibility_id,
            &patches,
            Some(11)
        ));
        assert_eq!(table.flags.has_wide_glyph_ids(), wide);
        let data = ok!(table.to_bytes());

        let other = ok!(OtherGlyphKeyedPatch::read(FontData::new(&data)));
        assert_eq!(other.format(), read_fonts::types::Tag::new(b"ifgk"));
        assert_eq!(
            other.compatibility_id(),
            CompatibilityId::from_u32s(compatibility_id),
        );
        assert_eq!(other.max_uncompressed_length(), table.max_uncompressed_size);
        let data = ok!(BuiltInBrotliDecoder.decode(
            other.brotli_stream(),
            None,
            other.max_uncompressed_length() as usize,
        ));
        assert_eq!(data.len(), table.max_uncompressed_size as usize);
        let other = ok!(OtherGlyphPatches::read_with_args(
            FontData::new(&data),
            other.flags(),
        ));
        assert_eq!(other.glyph_count() as usize, patches.glyph_ids.len());
        assert_eq!(
            other
                .tables()
                .iter()
                .map(|tag| Tag(tag.get().to_be_bytes()))
                .collect::<Vec<_>>(),
            patches.tags,
        );
        for i in 0..patches.tags.len() {
            let values = other
                .glyph_data_for_table(i)
                .map(|value| ok!(value))
                .map(|(glyph_id, data)| (glyph_id.to_u32(), data.to_vec()))
                .collect::<Vec<_>>();
            assert_eq!(values.len(), patches.glyph_ids.len());
            for (j, (glyph_id, data)) in values.into_iter().enumerate() {
                assert_eq!(glyph_id, patches.glyph_ids[j]);
                assert_eq!(Some(&*data), patches.get(i, j));
            }
        }
    }
}
