use inctype::subset;

use crate::support::{Fixture, extend, get};
use crate::{definition, options};

#[test]
fn unsupported() {
    let data = Fixture::CrimsonText.data();
    let definition = definition(Fixture::CrimsonText);
    let options = options();
    // With the glyphs renumbered, the tables private to font editors are dropped, and the tables
    // that might depend on the glyph identifiers are rejected, known or not.
    let font = extend(&data, b"PfEd", vec![0; 8]);
    assert!(get(&ok!(subset(&font, &definition, &options[0])), b"PfEd").is_some());
    assert!(get(&ok!(subset(&font, &definition, &options[1])), b"PfEd").is_none());
    let font = extend(&data, b"TSI1", vec![0; 8]);
    assert!(get(&ok!(subset(&font, &definition, &options[1])), b"TSI1").is_none());
    for tag in [b"VORG", b"abcd"] {
        let font = extend(&data, tag, vec![0; 8]);
        assert!(get(&ok!(subset(&font, &definition, &options[0])), tag).is_some());
        assert!(subset(&font, &definition, &options[1]).is_err());
    }
    // The tables referring to glyphs that the closure does not follow are rejected or, if they
    // are rarely used, dropped.
    for tag in [b"MATH", b"morx"] {
        let font = extend(&data, tag, vec![0; 8]);
        assert!(subset(&font, &definition, &options[0]).is_err());
        assert!(subset(&font, &definition, &options[1]).is_err());
    }
    for tag in [b"JSTF", b"Silf"] {
        let font = extend(&data, tag, vec![0; 8]);
        assert!(get(&ok!(subset(&font, &definition, &options[0])), tag).is_none());
        assert!(get(&ok!(subset(&font, &definition, &options[1])), tag).is_none());
    }
    // The tables that do not depend on the glyph identifiers are kept.
    let font = ok!(subset(&data, &definition, &options[1]));
    for tag in [b"cvt ", b"fpgm", b"gasp", b"head", b"name", b"prep"] {
        assert!(get(&font, tag).is_some());
    }
}
