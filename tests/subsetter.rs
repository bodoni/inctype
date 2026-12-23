#[macro_use]
mod support;

mod subsetter {
    mod characters;
    mod layout;
    mod metrics;
    mod outlines;
    mod shaping;
    mod unsupported;
}

use inctype::Definition;
use inctype::subsetter::Options;

use crate::support::Fixture;

const FIXTURES: [Fixture; 5] = [
    Fixture::CrimsonText,
    Fixture::Gingham,
    Fixture::HindMysuru,
    Fixture::KalniaGlaze,
    Fixture::SourceSerifPro,
];

const KANNADA: &str = "ಕನ್ನಡ ಕ್ಷತ್ರಿಯ ಸ್ತ್ರೀ ಶ್ರೀ ಕೃಷ್ಣ ಜ್ಞಾನ ವಿಶ್ವವಿದ್ಯಾಲಯ ಕರ್ನಾಟಕ ರಾಷ್ಟ್ರೀಯ";

const LATIN: &str = "AVATAR Type Waffle office, fjord; affix \"Yo.\" 1/2 (r,) T. V. f) [fi] {fl}";

fn definition(fixture: Fixture) -> Definition {
    let mut definition = Definition::from_code_points(0x20..0x7f);
    if let Fixture::HindMysuru = fixture {
        definition.extend(&Definition::from_code_points(
            (0xc80..0xd00).chain([0x200c, 0x200d, 0x25cc]),
        ));
    }
    definition
}

fn options() -> [Options; 2] {
    [
        Options {
            complement: false,
            limit: None,
            renumber: false,
        },
        Options {
            complement: false,
            limit: None,
            renumber: true,
        },
    ]
}
