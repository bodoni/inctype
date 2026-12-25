use std::collections::BTreeSet;

use inctype::subsetter::{Absence, Excess, Options};
use inctype::{Definition, subset};
use opentype::value::Write;
use truetype::tables::CharacterMapping;
use truetype::tables::character_mapping::{Record, encoding};

use crate::support::{Fixture, extend, glyph_count, mapping, take};
use crate::{FIXTURES, definition, options};

#[test]
fn count() {
    for fixture in FIXTURES {
        let data = fixture.data();
        let definition = definition(fixture);
        for complement in [false, true] {
            let options = Options {
                complement,
                limit: None,
                renumber: true,
            };
            // The glyphs counted are those that the subset has once they are renumbered.
            let font = ok!(subset(&data, &definition, &options));
            let (kept, total) = ok!(inctype::count(&data, &definition, &options));
            assert_eq!(kept, glyph_count(&font));
            assert_eq!(total, glyph_count(&data));
            assert!(0 < kept && kept < total);
        }
    }
}

#[test]
fn subset_absence() {
    for fixture in FIXTURES {
        let data = fixture.data();
        let original = mapping(&data);
        for options in options() {
            // The subset is not made when the font has none of the code points.
            let definition = Definition::from_code_points([0x10fffd]);
            let error = subset(&data, &definition, &options).unwrap_err();
            ok!(error.downcast::<Absence>());
            // Neither is the complement when the definition has all the code points of the font.
            let definition = Definition::from_code_points(original.keys().copied());
            let options = Options {
                complement: true,
                ..options
            };
            let error = subset(&data, &definition, &options).unwrap_err();
            ok!(error.downcast::<Absence>());
        }
    }
}

#[test]
fn subset_base() {
    for fixture in FIXTURES {
        let data = fixture.data();
        let definition = definition(fixture);
        let original = mapping(&data);
        for options in options() {
            let font = ok!(subset(&data, &definition, &options));
            // The glyphs are found by shaping, which is checked elsewhere.
            let table: CharacterMapping = take(&font, b"cmap");
            let mut count = 0;
            for record in table.records.iter() {
                if !matches!(
                    (record.platform_id, record.encoding_id),
                    (0, _) | (3, 1) | (3, 10),
                ) {
                    continue;
                }
                let code_points: BTreeSet<u32> = match &*record.encoding {
                    encoding::Record::Format14(table) => table
                        .mapping::<u32>()
                        .into_keys()
                        .chain(table.default_sequences::<u32>())
                        .flat_map(|(code_point, selector)| [code_point, selector])
                        .collect(),
                    value => ok!(value.mapping::<u32>()).into_keys().collect(),
                };
                assert!(code_points.is_subset(&definition.code_points));
                count += 1;
            }
            assert!(count > 0);
            // The code points of the definition that the font has stay.
            assert_eq!(
                mapping(&font).into_keys().collect::<BTreeSet<_>>(),
                original
                    .keys()
                    .copied()
                    .filter(|code_point| definition.code_points.contains(code_point))
                    .collect::<BTreeSet<_>>(),
            );
        }
    }
}

#[test]
fn subset_complement() {
    for fixture in FIXTURES {
        let data = fixture.data();
        let definition = definition(fixture);
        let original = mapping(&data);
        for options in options() {
            let font = ok!(subset(&data, &definition, &options));
            let other = ok!(subset(
                &data,
                &definition,
                &Options {
                    complement: true,
                    ..options.clone()
                },
            ));
            // The two have the code points of the font between them and none in common.
            let one = mapping(&font).into_keys().collect::<BTreeSet<_>>();
            let another = mapping(&other).into_keys().collect::<BTreeSet<_>>();
            assert!(!one.is_empty() && !another.is_empty());
            assert!(one.is_disjoint(&another));
            assert!(another.is_disjoint(&definition.code_points));
            assert_eq!(
                one.union(&another).copied().collect::<BTreeSet<_>>(),
                original.keys().copied().collect::<BTreeSet<_>>(),
            );
            // It is the subset for those code points given as they are.
            let mut definition = definition.clone();
            definition.code_points = another;
            assert!(other == ok!(subset(&data, &definition, &options)));
        }
    }
}

#[test]
fn subset_limit() {
    for fixture in FIXTURES {
        let data = fixture.data();
        let definition = definition(fixture);
        let total = glyph_count(&data);
        // The glyphs counted are those that the subset has once they are renumbered, also when
        // it is the complement that is taken.
        let options = Options {
            complement: false,
            limit: None,
            renumber: true,
        };
        let kept = glyph_count(&ok!(subset(&data, &definition, &options)));
        assert!(0 < kept && kept < total);
        let share = kept as f64 / total as f64;
        for complement in [false, true] {
            let options = |limit| Options {
                complement,
                limit,
                renumber: true,
            };
            // The subset is made below the limit and not made starting from it.
            ok!(subset(&data, &definition, &options(Some(share + 0.001))));
            for limit in [share, share - 0.001, 0.0] {
                let error = subset(&data, &definition, &options(Some(limit))).unwrap_err();
                let error = ok!(error.downcast::<Excess>());
                assert_eq!(error, Excess { kept, total });
            }
        }
    }
}

#[test]
fn subset_sequences() {
    const SELECTOR: u32 = 0xfe00;

    // The font is given a variation sequence, which has a glyph other than the default one.
    let data = Fixture::CrimsonText.data();
    let glyph_id = mapping(&data)[&('B' as u32)];
    let mut table: CharacterMapping = take(&data, b"cmap");
    table.records.push(Record {
        platform_id: 0,
        encoding_id: 5,
        encoding: encoding::Record::Format14(ok!(encoding::Format14::from_mapping(
            [(('A' as u32, SELECTOR), glyph_id)],
            [],
        )))
        .into(),
    });
    table.record_count += 1;
    let data = extend(&data, b"cmap", ok!(table.to_bytes()));
    let sequences = |font: &[u8]| {
        let table: CharacterMapping = take(font, b"cmap");
        table
            .records
            .iter()
            .filter_map(|record| match &*record.encoding {
                encoding::Record::Format14(table) => Some(table.mapping::<u32>().len()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    for options in options() {
        // The sequence stays when the subset has both the character and the selector.
        let definition = Definition::from_code_points(['A' as u32, SELECTOR]);
        assert_eq!(sequences(&ok!(subset(&data, &definition, &options))), [1]);
        // An encoding with no sequences left is an error to those who check fonts before making
        // use of them, such as browsers, and hence it is not kept.
        let definition = Definition::from_code_points(['A' as u32]);
        assert!(sequences(&ok!(subset(&data, &definition, &options))).is_empty());
    }
}
