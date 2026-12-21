use std::collections::BTreeSet;

use inctype::subset;
use truetype::tables::CharacterMapping;
use truetype::tables::character_mapping::encoding;

use crate::support::{mapping, take};
use crate::{FIXTURES, definition, options};

#[test]
fn characters() {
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
