use inctype::patch::TableKeyed;
use inctype::patch::table_keyed::Patch;
use inctype::value::Write;
use inctype::{Definition, subset};
use random::Source;
use read_fonts::tables::ift::{
    CompatibilityId, TableKeyedPatch as OtherTableKeyedPatch, TablePatchFlags,
};
use read_fonts::{FontData, FontRead};
use shared_brotli_patch_decoder::{BuiltInBrotliDecoder, SharedBrotliDecoder};
use truetype::Tag;

use crate::support::{Fixture, tables};

#[test]
fn fonts() {
    // The tables of a subset are turned into those of the font and the other way around.
    for fixture in [
        Fixture::CrimsonText,
        Fixture::HindMysuru,
        Fixture::KalniaGlaze,
        Fixture::SourceSerifPro,
    ] {
        let font = fixture.data();
        let definition = Definition::from_code_points(0x20..0x7f);
        let options = inctype::subsetter::Options {
            complement: false,
            limit: None,
            renumber: true,
        };
        let subset = ok!(subset(&font, &definition, &options));
        let (font, subset) = (tables(&font), tables(&subset));
        for (current, new) in [(&subset, &font), (&font, &subset)] {
            let table = ok!(TableKeyed::from_tables(
                [1, 2, 3, 4],
                current.iter().map(|(tag, data)| (*tag, &**data)),
                new.iter().map(|(tag, data)| (*tag, &**data)),
                9,
            ));
            assert!(!table.patches.is_empty());
            let data = ok!(table.to_bytes());
            let mut size = 0;
            for (tag, flags, limit, stream) in read(&data, [1, 2, 3, 4]) {
                let find = |tables: &[(Tag, Vec<u8>)]| {
                    tables
                        .iter()
                        .find(|(other, _)| *other == tag)
                        .map(|(_, data)| data.clone())
                };
                let (current, new) = (find(current), find(new));
                assert_ne!(current, new);
                if flags.contains(TablePatchFlags::DROP_TABLE) {
                    assert!(new.is_none());
                    continue;
                }
                let dictionary = if flags.contains(TablePatchFlags::REPLACE_TABLE) {
                    assert!(current.as_ref().is_none_or(|data| data.is_empty()));
                    None
                } else {
                    current.as_deref()
                };
                let other = ok!(BuiltInBrotliDecoder.decode(&stream, dictionary, limit));
                assert_eq!(Some(other), new);
                size += stream.len();
            }
            // The differences are smaller than the new tables compressed on their own.
            let other = new
                .iter()
                .filter(|(tag, data)| {
                    current
                        .iter()
                        .all(|(other, value)| other != tag || value != data)
                })
                .map(|(tag, data)| ok!(Patch::from_data(*tag, data, 9)).stream.len())
                .sum::<usize>();
            assert!(size < other);
        }
    }
}

#[test]
fn streams() {
    let mut source = random::default(42);
    let mut next = |limit: u32| source.read::<u32>() % limit;
    // The sizes go beyond the largest window, which is 16 MiB.
    let sizes = [
        (1, 1),
        (1, 2000),
        (2000, 1),
        (10, 300),
        (5000, 70_000),
        (70_000, 5000),
        (1 << 16, 1 << 16),
        (300_000, 250_000),
        (2_500_000, 3_000_000),
        (9_000_000, 9_000_000),
        (18_000_000, 100_000),
        (100_000, 18_000_000),
    ];
    for (round, (current_size, new_size)) in sizes.into_iter().enumerate() {
        // The new data are made of pieces of the current ones and of something else, both
        // being compressible to an extent.
        let mut current = Vec::with_capacity(current_size);
        while current.len() < current_size {
            let value = next(64) as u8;
            current.extend(std::iter::repeat_n(value, 1 + next(4) as usize));
        }
        current.truncate(current_size);
        let mut new = Vec::with_capacity(new_size);
        while new.len() < new_size {
            if next(4) == 0 {
                new.extend((0..next(200)).map(|_| 64 + next(64) as u8));
            } else {
                let start = next(current_size as u32) as usize;
                let end = (start + next(20_000) as usize).min(current_size);
                new.extend_from_slice(&current[start..end]);
            }
        }
        new.truncate(new_size);
        let quality = if current_size + new_size > 1_000_000 {
            2
        } else {
            [5, 9, 11][round % 3]
        };

        let patch = ok!(Patch::from_difference(
            Tag(*b"tab1"),
            &current,
            &new,
            quality
        ));
        assert_eq!(patch.flags.0, 0);
        assert_eq!(ok!(patch.apply(Some(&current))), Some(new.clone()));
        let table = TableKeyed::from_patches(
            [next(1 << 24), next(1 << 24), next(1 << 24), next(1 << 24)],
            vec![patch, ok!(Patch::from_data(Tag(*b"tab2"), &new, quality))],
        );
        let data = ok!(table.to_bytes());
        let patches = read(&data, table.compatibility_id);
        assert_eq!(patches.len(), 2);
        let (tag, flags, limit, stream) = &patches[0];
        assert_eq!((tag, *limit), (&Tag(*b"tab1"), new_size));
        assert!(flags.is_empty());
        assert!(ok!(BuiltInBrotliDecoder.decode(stream, Some(&current), *limit)) == new);
        let (tag, flags, limit, stream) = &patches[1];
        assert_eq!((tag, *limit), (&Tag(*b"tab2"), new_size));
        assert_eq!(*flags, TablePatchFlags::REPLACE_TABLE);
        assert!(ok!(BuiltInBrotliDecoder.decode(stream, None, *limit)) == new);
        // The difference is much smaller when there is enough to refer to and to look for.
        if current_size >= 5000 && quality >= 5 {
            assert!(4 * patches[0].3.len() < patches[1].3.len());
        }
    }
}

// Read the patches using the client as it does when applying them.
fn read(data: &[u8], compatibility_id: [u32; 4]) -> Vec<(Tag, TablePatchFlags, usize, Vec<u8>)> {
    let other = ok!(OtherTableKeyedPatch::read(FontData::new(data)));
    assert_eq!(other.format(), read_fonts::types::Tag::new(b"iftk"));
    assert_eq!(
        other.compatibility_id(),
        CompatibilityId::from_u32s(compatibility_id),
    );
    let count = other.patches_count() as usize;
    let offsets = other.patch_offsets();
    assert_eq!(offsets.len(), count + 1);
    other
        .patches()
        .iter()
        .take(count)
        .enumerate()
        .map(|(index, patch)| {
            let patch = ok!(patch);
            let size = offsets[index + 1].get().to_u32() - offsets[index].get().to_u32() - 9;
            (
                Tag(patch.tag().to_be_bytes()),
                patch.flags(),
                patch.max_uncompressed_length() as usize,
                patch.brotli_stream()[..size as usize].to_vec(),
            )
        })
        .collect()
}
