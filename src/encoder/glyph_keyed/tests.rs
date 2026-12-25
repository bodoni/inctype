use std::collections::BTreeSet;

use super::partition;
use crate::builder;
use crate::closure::Closure;
use crate::definition::Definition;

macro_rules! ok(($result:expr) => ($result.unwrap()));

// The pairs found are the same as when trying each pair of segments.
#[test]
fn pairs() {
    let mut count = 0;
    for name in [
        "CrimsonText-Regular.ttf",
        "Gingham.ttf",
        "HindMysuru-Regular.ttf",
        "SourceSerifPro-Regular.otf",
    ] {
        let data = ok!(std::fs::read(format!("tests/fixtures/{name}")));
        let closure = ok!(Closure::read(&ok!(builder::read(&data))));
        let mut code_points = closure.mapping.keys().copied().collect::<Vec<_>>();
        code_points.sort_unstable();
        for (base, size, limit) in [(vec![], 1, 150), (vec![0x20, 0x66], 3, 150)] {
            let base = Definition::from_code_points(base);
            let segments = code_points
                .chunks(size)
                .take(limit)
                .map(|code_points| Definition::from_code_points(code_points.iter().copied()))
                .collect::<Vec<_>>();
            let partition = ok!(partition(&closure, &base, &segments));
            let mut pairs = vec![];
            for first in 0..segments.len() {
                for second in (first + 1)..segments.len() {
                    let (one, other) =
                        (&partition.segments[first].1, &partition.segments[second].1);
                    if one.is_empty() || other.is_empty() {
                        continue;
                    }
                    let mut definition = base.clone();
                    definition.extend(&segments[first]);
                    definition.extend(&segments[second]);
                    let glyph_ids = ok!(closure.glyphs(&definition))
                        .into_iter()
                        .filter(|glyph_id| {
                            !partition.initial.contains(glyph_id)
                                && !one.contains(glyph_id)
                                && !other.contains(glyph_id)
                        })
                        .collect::<BTreeSet<_>>();
                    if !glyph_ids.is_empty() {
                        pairs.push((first, second, glyph_ids));
                    }
                }
            }
            assert_eq!(partition.pairs, pairs, "{name}");
            count += pairs.len();
        }
    }
    assert_eq!(count, 623);
}
