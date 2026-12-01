//! The [URL template][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#url-templates

use data_encoding::{BASE32HEX_NOPAD, BASE64URL};

use crate::Result;

/// An entry identifier.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EntryID {
    /// An integer.
    Integer(u32),
    /// A string.
    String(Vec<u8>),
}

/// Expand a template given an entry identifier.
pub fn expand(mut template: &[u8], id: &EntryID) -> Result<String> {
    let data = match id {
        EntryID::Integer(value) => {
            let data = value.to_be_bytes();
            let count = data.iter().take(3).take_while(|value| **value == 0).count();
            data[count..].to_vec()
        }
        EntryID::String(value) => value.clone(),
    };
    let id32 = BASE32HEX_NOPAD.encode(&data);
    let mut value = String::new();
    while let Some((code, other)) = template.split_first() {
        template = other;
        match *code {
            0 => raise!("found a malformed URL template"),
            1..=127 => {
                let count = *code as usize;
                if count > template.len() {
                    raise!("found a malformed URL template");
                }
                let (literal, other) = template.split_at(count);
                match std::str::from_utf8(literal) {
                    Ok(literal) => value.push_str(literal),
                    _ => raise!("found a malformed URL template"),
                }
                template = other;
            }
            128 => value.push_str(&id32),
            129..=132 => value.push(
                id32.chars()
                    .rev()
                    .nth((*code - 129) as usize)
                    .unwrap_or('_'),
            ),
            133 => value.push_str(&BASE64URL.encode(&data).replace('=', "%3D")),
            code => raise!("found an unknown operation in the URL template ({code})"),
        }
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::{EntryID, expand};

    macro_rules! ok(($result:expr) => ($result.unwrap()));

    // The examples are from the specification.
    #[test]
    fn expand_integer() {
        macro_rules! check(
            ($template:expr, $id:expr, $value:expr) => (
                assert_eq!(ok!(expand(&$template, &EntryID::Integer($id))), $value)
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
        let id = EntryID::Integer(123);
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
                assert_eq!(ok!(expand(&$template, &EntryID::String($id.to_vec()))), $value)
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
}
