//! The [URL template][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#url-templates

#[cfg(test)]
mod tests;

use data_encoding::{BASE32HEX_NOPAD, BASE64URL};

use crate::Result;
use crate::patch::map::entry;

/// Expand a URL template given an entry identifier.
pub fn expand(mut template: &[u8], id: &entry::ID) -> Result<String> {
    let data = match id {
        entry::ID::Integer(value) => {
            let data = value.to_be_bytes();
            let count = data.iter().take(3).take_while(|value| **value == 0).count();
            data[count..].to_vec()
        }
        entry::ID::String(value) => value.clone(),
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
