use std::collections::BTreeSet;

use inctype::subsetter::Options;
use inctype::{count, subset};
use truetype::tables::CharacterMapping;
use truetype::tables::character_mapping::encoding;

use crate::support::{glyph_count, mapping, take};
use crate::{FIXTURES, definition, options};

#[test]
fn count() {
    for fixture in FIXTURES {
        let data = fixture.data();
        let definition = definition(fixture);
        for complement in [false, true] {
            let options = Options {
                complement,
                renumber: true,
            };
            // The glyphs counted are those that the subset has once they are renumbered.
            let font = ok!(subset(&data, &definition, &options));
            let (kept, total) = ok!(count(&data, &definition, &options));
            assert_eq!(kept, glyph_count(&font));
            assert_eq!(total, glyph_count(&data));
            assert!(0 < kept && kept < total);
        }
    }
}

#[test]
fn base() {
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
fn complement() {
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
