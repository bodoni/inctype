use std::collections::BTreeSet;
use std::io::Cursor;

use incremental_font_transfer::patchmap::{
    FeatureSet, PatchFormat as OtherPatchFormat, SubsetDefinition,
};
use inctype::BitSet;
use inctype::Subset;
use inctype::patch::map::{entry, segment};
use inctype::patch::{Format, Map};
use inctype::value::Write;
use random::Source;
use read_fonts::collections::IntSet;
use truetype::{Tag, q32, u24};

use crate::support::{read, select};

#[test]
fn features() {
    let smcp = Tag(*b"smcp");
    let table = Map {
        format: 2,
        patch_format: Format::GlyphKeyed,
        template: [&[4], &b"foo/"[..], &[128]].concat(),
        entries: vec![
            entry::Record {
                flags: entry::Flags(0b0001_0000),
                code_points: Some(ok!(BitSet::from_values([1], 4))),
                ..Default::default()
            },
            entry::Record {
                flags: entry::Flags(0b0000_0001),
                feature_tags: vec![smcp],
                ..Default::default()
            },
            entry::Record {
                flags: entry::Flags(0b0001_0001),
                feature_tags: vec![smcp],
                code_points: Some(ok!(BitSet::from_values([1], 4))),
                ..Default::default()
            },
            entry::Record::default(),
        ],
        ..Default::default()
    };
    let urls = ok!(table.urls());
    let other = read(&table);

    // The client and the patch map select the same entries for definitions with and without
    // code points and feature tags.
    for (code_points, feature_tags) in [
        (vec![], vec![]),
        (vec![1], vec![]),
        (vec![2], vec![]),
        (vec![], vec![smcp]),
        (vec![], vec![Tag(*b"liga")]),
        (vec![1], vec![smcp]),
    ] {
        let definition = Subset {
            code_points: code_points.iter().copied().collect(),
            feature_tags: feature_tags.iter().copied().collect(),
            ..Default::default()
        };
        let expected = ok!(table.intersect(&definition))
            .into_iter()
            .map(|index| urls[index][0].clone())
            .collect::<BTreeSet<_>>();
        let mut set = IntSet::<u32>::empty();
        set.extend(code_points.iter().copied());
        let tags = feature_tags
            .iter()
            .map(|tag| read_fonts::types::Tag::new(&tag.0))
            .collect();
        let definition = SubsetDefinition::new(set, FeatureSet::Set(tags), Default::default());
        let values = ok!(other.intersecting_patches(&definition))
            .iter()
            .map(|patch| patch.url().as_str().to_string())
            .collect::<BTreeSet<_>>();
        assert_eq!(values, expected, "{code_points:?} {feature_tags:?}");
    }
}

#[test]
fn integers() {
    let table = Map {
        format: 2,
        compatibility_id: [1, 2, 3, 4],
        patch_format: Format::GlyphKeyed,
        template: [&[4], &b"foo/"[..], &[128]].concat(),
        cff_offset: Some(0x1234),
        entries: vec![
            entry::Record {
                flags: entry::Flags(0b0001_0000),
                code_points: Some(ok!(BitSet::from_values(0..=17, 4))),
                ..Default::default()
            },
            entry::Record {
                flags: entry::Flags(0b0010_0100),
                id_deltas: vec![u24(4)],
                bias: 65,
                code_points: Some(ok!(BitSet::from_values(0..=17, 4))),
                ..Default::default()
            },
            entry::Record {
                flags: entry::Flags(0b0000_1110),
                child_mode_and_count: 0b1000_0000,
                child_indices: vec![u24(0), u24(1)],
                id_deltas: vec![u24(0xFFFFF9), u24(20)],
                patch_format: Some(Format::TableKeyedFull),
                ..Default::default()
            },
            entry::Record {
                flags: entry::Flags(0b0011_0000),
                bias: 0x10000,
                code_points: Some(ok!(BitSet::from_values([2, 33, 323], 8))),
                ..Default::default()
            },
            entry::Record {
                flags: entry::Flags(0b0101_0000),
                code_points: Some(ok!(BitSet::from_values([1000], 2))),
                ..Default::default()
            },
            entry::Record {
                flags: entry::Flags(0b0001_0001),
                feature_tags: vec![Tag(*b"liga"), Tag(*b"smcp")],
                design_space_segments: vec![segment::Record {
                    tag: Tag(*b"wght"),
                    start: q32(100 << 16),
                    end: q32(900 << 16),
                }],
                code_points: Some(ok!(BitSet::from_values([2000], 32))),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    assert_eq!(
        ok!(table.urls()),
        [
            vec!["foo/04"],
            vec!["foo/0G"],
            vec!["foo/08", "foo/1K"],
            vec!["foo/1O"],
            vec!["foo/1S"],
            vec!["foo/20"],
        ],
    );
    let other = read(&table);

    let patches = ok!(other.intersecting_patches(&SubsetDefinition::all()));
    let mut values = patches
        .iter()
        .map(|patch| (patch.url().as_str().to_string(), patch.format()))
        .collect::<Vec<_>>();
    values.sort_by(|one, other| one.0.cmp(&other.0));
    let full = OtherPatchFormat::TableKeyed {
        fully_invalidating: true,
    };
    assert_eq!(
        values,
        [
            ("foo/04".to_string(), OtherPatchFormat::GlyphKeyed),
            ("foo/08".to_string(), full),
            ("foo/0G".to_string(), OtherPatchFormat::GlyphKeyed),
            ("foo/1O".to_string(), OtherPatchFormat::GlyphKeyed),
            ("foo/20".to_string(), OtherPatchFormat::GlyphKeyed),
        ],
    );

    assert_eq!(select(&other, 0), ["foo/04"]);
    assert_eq!(select(&other, 17), ["foo/04"]);
    assert_eq!(select(&other, 18), [] as [&str; 0]);
    assert_eq!(select(&other, 65), ["foo/0G"]);
    assert_eq!(select(&other, 82), ["foo/0G"]);
    assert_eq!(select(&other, 0x10002), ["foo/1O"]);
    assert_eq!(select(&other, 0x10143), ["foo/1O"]);
    assert_eq!(select(&other, 1000), [] as [&str; 0]);
    assert_eq!(select(&other, 2000), [] as [&str; 0]);
}

#[test]
fn random() {
    let mut source = random::default(42);
    let mut next = |limit: u32| source.read::<u32>() % limit;
    for round in 0..60 {
        let strings = round % 2 == 1;
        let mut last: i64 = 0;
        let mut entries = vec![];
        let mut string_data = vec![];
        for _ in 0..(1 + next(20)) {
            let mut entry = entry::Record::default();
            let mut flags = 0;
            if next(4) > 0 {
                flags |= 0b0000_0100;
                let count = 1 + next(3);
                for i in 0..count {
                    let more = i + 1 < count;
                    if strings {
                        let size = next(5);
                        string_data.extend((0..size).map(|_| next(256) as u8));
                        entry
                            .id_string_sizes
                            .push(u24(size | if more { 0x800000 } else { 0 }));
                    } else {
                        // The identifiers are allowed to decrease, which gives negative deltas.
                        let id = next((last + 40) as u32) as i64;
                        let mut delta = 2 * (id - (last + 1));
                        if more {
                            delta += if delta < 0 { -1 } else { 1 };
                        }
                        entry.id_deltas.push(u24(delta as u32 & 0xFFFFFF));
                        last = id;
                    }
                }
            } else {
                last += 1;
            }
            if next(3) > 0 {
                let count = 1 + next(50);
                let limit = [20, 500, 70000, 0x110000][next(4) as usize];
                let values = (0..count).map(|_| next(limit)).collect::<BTreeSet<_>>();
                let (bits, limit) = [
                    (0b0001_0000, 0),
                    (0b0010_0000, 0xFFFF),
                    (0b0011_0000, 0xFFFFFF),
                ][next(3) as usize];
                flags |= bits;
                entry.bias = (*ok!(values.first())).min(limit);
                entry.code_points = Some(ok!(BitSet::from_values(
                    values.iter().map(|value| value - entry.bias),
                    [2, 4, 8, 32][next(4) as usize],
                )));
            }
            if next(5) == 0 {
                flags |= 0b0000_1000;
                entry.patch_format = Some(
                    [
                        Format::TableKeyedFull,
                        Format::TableKeyedPartial,
                        Format::GlyphKeyed,
                    ][next(3) as usize],
                );
            }
            if next(6) == 0 {
                flags |= 0b0100_0000;
            }
            entry.flags = entry::Flags(flags);
            entries.push(entry);
        }
        let table = Map {
            format: 2,
            patch_format: Format::GlyphKeyed,
            template: vec![1, b'/', 128, 1, b'/', 133],
            string_offset: strings as u32,
            entries,
            string_data,
            ..Default::default()
        };
        let urls = ok!(table.urls());
        let other = read(&table);

        // Reading back gives the same.
        let data = ok!(table.to_bytes());
        let table = ok!(inctype::tape::Read::take::<Map>(&mut Cursor::new(&data)));
        assert_eq!(ok!(table.to_bytes()), data);
        assert_eq!(ok!(table.urls()), urls);

        // The entries are selected by their code points, and those without any are always
        // selected.
        for code_point in (0..100).map(|_| next(0x110000)).chain(0..300) {
            let values = table
                .entries
                .iter()
                .zip(urls.iter())
                .filter(|(entry, _)| !entry.flags.is_ignored())
                .filter(|(entry, _)| match entry.code_points {
                    Some(ref value) => ok!(value.values(entry.bias)).contains(&code_point),
                    _ => true,
                })
                .map(|(_, urls)| urls[0].clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            assert_eq!(select(&other, code_point), values, "round {round}");
        }
    }
}

#[test]
fn strings() {
    let table = Map {
        format: 2,
        patch_format: Format::TableKeyedPartial,
        template: vec![128],
        cff2_offset: Some(0x5678),
        string_offset: 1,
        entries: vec![
            entry::Record {
                flags: entry::Flags(0b0001_0100),
                id_string_sizes: vec![u24(3)],
                code_points: Some(ok!(BitSet::from_values([1], 4))),
                ..Default::default()
            },
            entry::Record {
                flags: entry::Flags(0b0001_0100),
                id_string_sizes: vec![u24(0x800001), u24(2)],
                code_points: Some(ok!(BitSet::from_values([2], 4))),
                ..Default::default()
            },
        ],
        string_data: b"abcdef".to_vec(),
        ..Default::default()
    };
    assert_eq!(ok!(table.urls()), [vec!["C5H66"], vec!["CG", "CLJ0"]]);
    let other = read(&table);
    assert_eq!(select(&other, 1), ["C5H66"]);
    assert_eq!(select(&other, 2), ["CG"]);
    let partial = OtherPatchFormat::TableKeyed {
        fully_invalidating: false,
    };
    for patch in ok!(other.intersecting_patches(&SubsetDefinition::all())) {
        assert_eq!(patch.format(), partial);
    }
}
