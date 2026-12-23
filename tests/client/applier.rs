use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Cursor;

use incremental_font_transfer::patch_group::{PatchGroup, UrlStatus};
use incremental_font_transfer::patchmap::{
    FeatureSet, PatchUrl, SubsetDefinition as OtherDefinition,
};
use inctype::encoder::{Mode, Options};
use inctype::patch::map::entry;
use inctype::patch::{Format, Map, TableKeyed};
use inctype::template::Operation;
use inctype::value::Write;
use inctype::{Definition, Set, Template, apply, encode, extend, select, subset};
use read_fonts::FontRef;
use read_fonts::collections::IntSet;
use truetype::{Tag, u24};

use crate::support::{Fixture, tables};

type Tables = Vec<(Tag, Vec<u8>)>;

#[test]
fn full() {
    // The initial font is a subset with the glyphs renumbered, and a single patch with full
    // invalidation turns it into the original font.
    for fixture in [Fixture::CrimsonText, Fixture::SourceSerifPro] {
        let font = fixture.data();
        let base = Definition::from_code_points(0x20..0x7f);
        let options = inctype::subsetter::Options {
            complement: false,
            limit: None,
            renumber: true,
        };
        let mut initial = tables(&ok!(subset(&font, &base, &options)));
        let rest = (0xa0..0x250).collect::<Vec<_>>();
        let map = map([1, 2, 3, 4], Format::TableKeyedFull, "full/", &[&rest]);
        initial.insert(0, (Tag(*b"IFT "), ok!(map.to_bytes())));
        let patch = ok!(TableKeyed::from_tables(
            [1, 2, 3, 4],
            borrow(&initial),
            borrow(&tables(&font)),
            9,
        ));
        let patches = HashMap::from([("full/04".to_string(), ok!(patch.to_bytes()))]);
        let initial = write(&initial);
        assert!(initial.len() + patches["full/04"].len() < font.len());

        // Nothing is needed for the base.
        let (steps, other) = run(&initial, &base, &patches);
        assert!(steps.is_empty());
        compare(&other, &initial);

        // Anything else brings the whole font, which has no patch map.
        let definition = Definition::from_code_points([0x41, 0xe9]);
        let (steps, other) = run(&initial, &definition, &patches);
        assert_eq!(steps, [["full/04"]]);
        compare(&other, &font);
    }
}

#[test]
fn incompatible() {
    let mut initial = tables(&Fixture::CrimsonText.data());
    let map = map([1, 2, 3, 4], Format::TableKeyedFull, "full/", &[&[0x41]]);
    initial.insert(0, (Tag(*b"IFT "), ok!(map.to_bytes())));
    let mut new = initial.clone();
    new.remove(0);
    let initial = write(&initial);
    let definition = Definition::from_code_points([0x41]);
    for (compatibility_id, success) in [([1, 2, 3, 4], true), ([1, 2, 3, 5], false)] {
        let patch = ok!(TableKeyed::from_tables(
            compatibility_id,
            borrow(&tables(&initial)),
            borrow(&new),
            5,
        ));
        let patches = vec![("full/04".to_string(), ok!(patch.to_bytes()))];
        assert_eq!(apply(&initial, &patches).is_ok(), success);

        let font = ok!(FontRef::new(&initial));
        let mut statuses = HashMap::new();
        let group = ok!(PatchGroup::select_next_patches(
            font,
            &statuses,
            &convert(&definition)
        ));
        statuses.insert(
            PatchUrl::new("full/04"),
            UrlStatus::Pending(patches[0].1.clone()),
        );
        assert_eq!(group.apply_next_patches(&mut statuses).is_ok(), success);
    }
    // A patch has to be listed.
    let patch = ok!(TableKeyed::from_patches([1, 2, 3, 4], vec![]).to_bytes());
    assert!(apply(&initial, &[("full/08".to_string(), patch)]).is_err());
}

#[test]
fn mixed() {
    // The outlines come by glyph-keyed patches listed in IFTX, and another table changes by
    // table-keyed patches with partial invalidation listed in IFT, going from the initial state
    // to the first one, to the second one, or to the first one and then to the second one.
    let font = Fixture::CrimsonText.data();
    let (first, second) = (
        (0x41..0x4b).collect::<Vec<_>>(),
        (0x61..0x6b).collect::<Vec<_>>(),
    );
    let both = [&*first, &*second].concat();
    let options = Options {
        mode: Mode::GlyphKeyed(Default::default()),
        base: Definition::from_code_points([0x20]),
        segments: vec![
            Definition::from_code_points(first.iter().copied()),
            Definition::from_code_points(second.iter().copied()),
            Definition::from_code_points(0x30..0x3a),
        ],
        template: Template::from_iter([Operation::Literal("glyphs/".into()), Operation::ID32]),
        ..Default::default()
    };
    let encoding = ok!(encode(&font, &options));
    let mut patches = encoding.patches.into_iter().collect::<HashMap<_, _>>();

    let state = |index: u32, entries: &[&[u32]]| -> Tables {
        let mut state = tables(&encoding.font);
        for (tag, data) in state.iter_mut() {
            match &tag.0 {
                b"IFT " => *tag = Tag(*b"IFTX"),
                b"name" => data.extend(std::iter::repeat_n(index as u8, 10 * index as usize)),
                _ => {}
            }
        }
        let map = map(
            [9, 9, 9, index],
            Format::TableKeyedPartial,
            &format!("state{index}/"),
            entries,
        );
        state.insert(0, (Tag(*b"IFT "), ok!(map.to_bytes())));
        state
    };
    // The entry for both groups comes last, and it still wins when both are needed, since its
    // intersection is the largest one, while the earliest entry wins among equals.
    let states = [
        state(0, &[&first, &second, &both]),
        state(1, &[&second]),
        state(2, &[]),
    ];
    for (current, new, url) in [
        (0, 1, "state0/04"),
        (0, 2, "state0/08"),
        (0, 2, "state0/0C"),
        (1, 2, "state1/04"),
    ] {
        let patch = ok!(TableKeyed::from_tables(
            [9, 9, 9, current as u32],
            borrow(&states[current]),
            borrow(&states[new]),
            9,
        ));
        patches.insert(url.to_string(), ok!(patch.to_bytes()));
    }
    let initial = write(&states[0]);
    let name = |data: &[u8]| ok!(tables(data).into_iter().find(|(tag, _)| tag == b"name")).1;

    // Nothing is needed for the base.
    let (steps, _) = run(&initial, &options.base, &patches);
    assert!(steps.is_empty());

    // The first group goes through the first state, and the second one then goes on.
    let definition = Definition::from_code_points([0x42]);
    let (steps, other) = run(&initial, &definition, &patches);
    assert_eq!(steps, [vec!["state0/04"], vec!["glyphs/04"]]);
    assert_eq!(name(&other), name(&write(&states[1])));
    let definition = Definition::from_code_points([0x42, 0x62]);
    let (steps, other) = run(&other, &definition, &patches);
    assert_eq!(steps, [vec!["state1/04"], vec!["glyphs/08"]]);
    assert_eq!(name(&other), name(&write(&states[2])));

    // The second group alone skips the first state.
    let definition = Definition::from_code_points([0x62]);
    let (steps, other) = run(&initial, &definition, &patches);
    assert_eq!(steps, [vec!["state0/08"], vec!["glyphs/08"]]);
    assert_eq!(name(&other), name(&write(&states[2])));

    // Both groups at once take the patch with the largest intersection, and the digits come
    // without any change of the state.
    let definition = Definition::from_code_points([0x31, 0x42, 0x62]);
    let (steps, other) = run(&initial, &definition, &patches);
    assert_eq!(
        steps,
        [
            vec!["state0/0C"],
            vec!["glyphs/04", "glyphs/08", "glyphs/0C"]
        ],
    );
    assert_eq!(name(&other), name(&write(&states[2])));
    let definition = Definition::from_code_points([0x31]);
    let (steps, other) = run(&initial, &definition, &patches);
    assert_eq!(steps, [["glyphs/0C"]]);
    assert_eq!(name(&other), name(&initial));
}

fn borrow(tables: &Tables) -> impl Iterator<Item = (Tag, &[u8])> {
    tables.iter().map(|(tag, data)| (*tag, &**data))
}

fn convert(definition: &Definition) -> OtherDefinition {
    let mut code_points = IntSet::<u32>::empty();
    code_points.extend(definition.code_points.iter().copied());
    let feature_tags = definition
        .feature_tags
        .iter()
        .map(|tag| read_fonts::types::Tag::new(&tag.0))
        .collect();
    OtherDefinition::new(
        code_points,
        FeatureSet::Set(feature_tags),
        Default::default(),
    )
}

// Create a patch map with an entry for each set of code points.
fn map(compatibility_id: [u32; 4], format: Format, prefix: &str, entries: &[&[u32]]) -> Map {
    let template = Template::from_iter([Operation::Literal(prefix.into()), Operation::ID32]);
    let entries = entries
        .iter()
        .map(|code_points| {
            let mut entry = entry::Record::default();
            ok!(entry.flags.set_code_points(2));
            entry.bias = code_points[0];
            entry.code_points = Some(ok!(Set::from_values(
                code_points.iter().map(|value| value - code_points[0]),
                4,
            )));
            entry
        })
        .collect();
    Map {
        format: 2,
        reserved: u24(0),
        compatibility_id,
        patch_format: format,
        template: ok!(template.to_bytes()),
        entries,
        ..Default::default()
    }
}

// Extend a font step by step using the client and all at once using the applier, checking that
// the selection is the same at each step and so is the outcome, and return the URLs applied at
// each step and the outcome.
pub fn run(
    font: &[u8],
    definition: &Definition,
    patches: &HashMap<String, Vec<u8>>,
) -> (Vec<Vec<String>>, Vec<u8>) {
    let mut other = font.to_vec();
    let mut statuses = HashMap::new();
    let mut steps = vec![];
    for _ in 0..10 {
        let urls = {
            let font = ok!(FontRef::new(&other));
            // A font without patch maps cannot be extended any further.
            if tables(&other)
                .iter()
                .all(|(tag, _)| tag != b"IFT " && tag != b"IFTX")
            {
                break;
            }
            let group = ok!(PatchGroup::select_next_patches(
                font,
                &statuses,
                &convert(definition),
            ));
            let urls = group
                .urls()
                .map(|url| url.as_ref().to_string())
                .collect::<Vec<_>>();
            // The selection is the same.
            assert_eq!(ok!(select(&other, definition)), urls);
            if urls.is_empty() {
                break;
            }
            for url in urls.iter() {
                statuses
                    .entry(PatchUrl::new(url))
                    .or_insert_with(|| UrlStatus::Pending(patches[url].clone()));
            }
            let before = applied(&statuses);
            let new = ok!(group.apply_next_patches(&mut statuses));
            // A single step of the applier with the same patches gives the same.
            let given = urls
                .iter()
                .map(|url| (url.clone(), patches[url].clone()))
                .collect::<Vec<_>>();
            compare(&ok!(apply(&other, &given)), &new);
            steps.push(
                applied(&statuses)
                    .difference(&before)
                    .cloned()
                    .collect::<Vec<_>>(),
            );
            new
        };
        other = urls;
    }

    let mut fetched = vec![];
    let font = ok!(extend(font, definition, |url| {
        fetched.push(url.to_string());
        Ok(patches[url].clone())
    }));
    assert_eq!(fetched, steps.concat());
    compare(&font, &other);
    (steps, font)
}

fn applied(statuses: &HashMap<PatchUrl, UrlStatus>) -> BTreeSet<String> {
    statuses
        .iter()
        .filter(|(_, status)| **status == UrlStatus::Applied)
        .map(|(url, _)| url.as_ref().to_string())
        .collect()
}

// Check that two fonts have the same tables regardless of their order and of the checksum of
// the whole font, which depends on how the font is written.
pub fn compare(one: &[u8], other: &[u8]) {
    let read = |data: &[u8]| {
        let mut tables = tables(data).into_iter().collect::<BTreeMap<_, _>>();
        if let Some(data) = tables.get_mut(&Tag(*b"head")) {
            data[8..12].fill(0);
        }
        tables
    };
    let (one, other) = (read(one), read(other));
    assert_eq!(
        one.keys().collect::<Vec<_>>(),
        other.keys().collect::<Vec<_>>(),
    );
    for (tag, data) in one {
        assert!(data == other[&tag], "found a difference in {tag:?}");
    }
}

pub fn write(tables: &Tables) -> Vec<u8> {
    let mut tape = Cursor::new(vec![]);
    ok!(truetype::write(
        &mut tape,
        Tag([0, 1, 0, 0]),
        tables.iter().map(|(tag, data)| (*tag, data)),
    ));
    tape.into_inner()
}
