use super::expand;
use crate::patch::map::entry;

macro_rules! ok(($result:expr) => ($result.unwrap()));

// The examples are from the specification.
#[test]
fn expand_integer() {
    macro_rules! check(
        ($template:expr, $id:expr, $value:expr) => (
            assert_eq!(ok!(expand(&$template, &entry::ID::Integer($id))), $value)
        );
    );
    check!(
        [b"\x10https://foo.bar/" as &[u8], &[128]].concat(),
        123,
        "https://foo.bar/FC"
    );
    check!(
        [b"\x08foo?bar=" as &[u8], &[128]].concat(),
        123,
        "foo?bar=FC"
    );
    check!(
        [b"\x0A//foo.bar/" as &[u8], &[128]].concat(),
        0,
        "//foo.bar/00"
    );
    check!(
        [b"\x05/foo/" as &[u8], &[129, 1, b'/', 130, 1, b'/', 128]].concat(),
        478,
        "/foo/0/F/07F0"
    );
    check!(
        [
            b"\x05/foo/" as &[u8],
            &[129, 1, b'/', 130, 1, b'/', 131, 1, b'/', 128],
        ]
        .concat(),
        123,
        "/foo/C/F/_/FC"
    );
    check!(
        [b"\x0A//foo.bar/" as &[u8], &[133]].concat(),
        14_000_000,
        "//foo.bar/1Z-A"
    );
    check!(
        [b"\x0A//foo.bar/" as &[u8], &[133]].concat(),
        0,
        "//foo.bar/AA%3D%3D"
    );
    check!(
        [b"\x0A//foo.bar/" as &[u8], &[133]].concat(),
        17_000_000,
        "//foo.bar/AQNmQA%3D%3D"
    );
    check!([132, 131, 130, 129], 0, "__00");
    check!([], 123, "");
}

#[test]
fn expand_malformed() {
    let id = entry::ID::Integer(123);
    // The operation is unknown.
    assert!(expand(&[4, b'f', b'o', b'o', b'/', 150], &id).is_err());
    // The literal is empty.
    assert!(expand(&[4, b'f', b'o', b'o', b'/', 0, 128], &id).is_err());
    // The literal is incomplete.
    assert!(expand(&[10, b'f', b'o', b'o', b'/', 128], &id).is_err());
    // The literal is not in UTF-8.
    assert!(expand(&[4, b'f', b'o', b'o', 0x85, 128], &id).is_err());
}

#[test]
fn expand_string() {
    macro_rules! check(
        ($template:expr, $id:expr, $value:expr) => (
            assert_eq!(ok!(expand(&$template, &entry::ID::String($id.to_vec()))), $value)
        );
    );
    let template = [
        b"\x04foo/" as &[u8],
        &[129, 1, b'/', 130, 1, b'/', 131, 1, b'/', 128],
    ]
    .concat();
    check!(template, b"baz", "foo/K/N/G/C9GNK");
    check!(template, b"z", "foo/8/F/_/F8");
    check!(
        [b"\x0A//foo.bar/" as &[u8], &[133]].concat(),
        [0xc3, 0xa0, 0x62, 0x63],
        "//foo.bar/w6BiYw%3D%3D"
    );
}
