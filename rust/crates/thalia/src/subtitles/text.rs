//! Port of lib/thalia/subtitles/text.ex.
//!
//! A subtitle file's text as UTF-8. Subtitle files next to the media come in whatever encoding
//! their author's editor used: by their byte order mark if they have one, else UTF-8 if they
//! are valid UTF-8, else Windows-1252 (what most older European subtitles are, and which never
//! fails to decode).

/// Windows-1252's 0x80-0x9F, where it differs from Latin-1 (whose C1 controls those are). The
/// five unassigned bytes stay as Latin-1 has them.
fn cp1252(byte: u8) -> char {
    let code = match byte {
        0x80 => 0x20AC,
        0x82 => 0x201A,
        0x83 => 0x0192,
        0x84 => 0x201E,
        0x85 => 0x2026,
        0x86 => 0x2020,
        0x87 => 0x2021,
        0x88 => 0x02C6,
        0x89 => 0x2030,
        0x8A => 0x0160,
        0x8B => 0x2039,
        0x8C => 0x0152,
        0x8E => 0x017D,
        0x91 => 0x2018,
        0x92 => 0x2019,
        0x93 => 0x201C,
        0x94 => 0x201D,
        0x95 => 0x2022,
        0x96 => 0x2013,
        0x97 => 0x2014,
        0x98 => 0x02DC,
        0x99 => 0x2122,
        0x9A => 0x0161,
        0x9B => 0x203A,
        0x9C => 0x0153,
        0x9E => 0x017E,
        0x9F => 0x0178,
        other => u32::from(other),
    };
    char::from_u32(code).expect("a Windows-1252 code point")
}

/// The bytes as UTF-8 text, without a byte order mark. Err for UTF-16 that isn't.
pub fn decode(bytes: &[u8]) -> Result<Vec<u8>, String> {
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => Ok(rest.to_vec()),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes, "little"),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes, "big"),
        _ => match std::str::from_utf8(bytes) {
            Ok(_) => Ok(bytes.to_vec()),
            Err(_) => Ok(bytes
                .iter()
                .map(|b| cp1252(*b))
                .collect::<String>()
                .into_bytes()),
        },
    }
}

fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16, endian: &str) -> Result<Vec<u8>, String> {
    let not = || format!("not UTF-16 ({endian} endian) after its byte order mark");
    if !bytes.len().is_multiple_of(2) {
        return Err(not());
    }
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| unit([c[0], c[1]])).collect();
    String::from_utf16(&units)
        .map(String::into_bytes)
        .map_err(|_| not())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_by_byte_order_mark_then_utf8_then_windows_1252() {
        assert_eq!(decode(b"\xEF\xBB\xBFhi").unwrap(), b"hi");
        assert_eq!(decode(b"\xFF\xFEh\0i\0").unwrap(), b"hi");
        assert_eq!(decode(b"\xFE\xFF\0h\0i").unwrap(), b"hi");
        assert_eq!(decode("Café €".as_bytes()).unwrap(), "Café €".as_bytes());
        assert_eq!(decode(b"Caf\xE9 5 \x80").unwrap(), "Café 5 €".as_bytes());
        assert!(decode(b"\xFF\xFEh").is_err());
    }
}
