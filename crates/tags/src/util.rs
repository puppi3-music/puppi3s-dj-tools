//! Python's text codecs and number parsing as mutagen relies on them.

/// Latin-1 bytes as a string (every byte is a code point).
pub fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

/// `s.encode("latin1")`: None when a character is past U+00FF.
pub fn to_latin1(s: &str) -> Option<Vec<u8>> {
    s.chars().map(|c| u8::try_from(u32::from(c)).ok()).collect()
}

/// `s.encode("latin1", "replace")`: a `?` for each character past U+00FF.
pub fn to_latin1_replace(s: &str) -> Vec<u8> {
    s.chars().map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?')).collect()
}

/// `b.decode("ascii")`.
pub fn ascii(b: &[u8]) -> Option<String> {
    b.is_ascii().then(|| latin1(b))
}

/// `b.decode("utf-8", "replace")`: Python replaces each maximal invalid subpart with U+FFFD, as Rust does.
pub fn utf8_replace(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// UTF-16 with a byte order mark, little-endian, as Python's "utf-16" encoder writes it.
pub fn utf16_bom_le(s: &str) -> Vec<u8> {
    let mut out = vec![0xff, 0xfe];
    for u in s.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

pub fn utf16_be(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|u| u.to_be_bytes()).collect()
}

/// The text encodings ID3 frames use (mutagen's `Encoding`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Enc {
    Latin1,
    Utf16,
    Utf16Be,
    Utf8,
}

impl Enc {
    pub fn from_byte(b: u8) -> Option<Enc> {
        Some(match b {
            0 => Enc::Latin1,
            1 => Enc::Utf16,
            2 => Enc::Utf16Be,
            3 => Enc::Utf8,
            _ => return None,
        })
    }
}

/// mutagen's `decode_terminated(data, encoding, strict=False)`: the text up to the first NUL character and the bytes
/// after it, and whether a NUL was found. Err where Python's decoder raises. UTF-16 goes through Python's incremental decoder one byte at a time:
/// it stops at the first decoded NUL, so an error past it is never seen.
pub fn decode_terminated(data: &[u8], enc: Enc) -> Result<(String, &[u8], bool), ()> {
    match enc {
        Enc::Latin1 | Enc::Utf8 => {
            let (text, rest, found) = match data.iter().position(|&b| b == 0) {
                Some(i) => (&data[..i], &data[i + 1..], true),
                None => (data, &data[data.len()..], false),
            };
            let s = if enc == Enc::Latin1 { latin1(text) } else { String::from_utf8(text.to_vec()).map_err(|_| ())? };
            Ok((s, rest, found))
        }
        Enc::Utf16 | Enc::Utf16Be => {
            // Python's utf-16 decoder: a BOM at the very start picks the order (and is dropped), else little-endian
            // (the native order of every machine this runs on); utf_16_be never looks for one.
            let mut le = enc == Enc::Utf16;
            let mut i = 0;
            if enc == Enc::Utf16 && data.len() >= 2 {
                match (data[0], data[1]) {
                    (0xff, 0xfe) => i = 2,
                    (0xfe, 0xff) => {
                        le = false;
                        i = 2
                    }
                    _ => {}
                }
            }
            let mut out = String::new();
            let mut high: Option<u16> = None;
            while i + 2 <= data.len() {
                let u = if le { u16::from_le_bytes([data[i], data[i + 1]]) } else { u16::from_be_bytes([data[i], data[i + 1]]) };
                i += 2;
                if let Some(h) = high.take() {
                    if !(0xdc00..0xe000).contains(&u) {
                        return Err(());
                    }
                    let c = 0x10000 + ((u32::from(h) - 0xd800) << 10) + (u32::from(u) - 0xdc00);
                    out.push(char::from_u32(c).ok_or(())?);
                    continue;
                }
                match u {
                    0xd800..=0xdbff => high = Some(u),
                    0xdc00..=0xdfff => return Err(()),
                    0 => return Ok((out, &data[i..], true)),
                    _ => out.push(char::from_u32(u32::from(u)).ok_or(())?),
                }
            }
            // the end of the data: a pending surrogate or an odd byte is an error at the decoder's final flush
            if high.is_some() || i != data.len() {
                return Err(());
            }
            Ok((out, &data[data.len()..], false))
        }
    }
}

/// Encode text as mutagen's `encode_endian(value, enc, le=True)`: None where Python raises UnicodeEncodeError.
pub fn encode(s: &str, enc: Enc) -> Option<Vec<u8>> {
    match enc {
        Enc::Latin1 => to_latin1(s),
        Enc::Utf16 => Some(utf16_bom_le(s)),
        Enc::Utf16Be => Some(utf16_be(s)),
        Enc::Utf8 => Some(s.as_bytes().to_vec()),
    }
}

pub fn terminator(enc: Enc) -> &'static [u8] {
    match enc {
        Enc::Latin1 | Enc::Utf8 => b"\0",
        Enc::Utf16 | Enc::Utf16Be => b"\0\0",
    }
}

/// Python's `int(s)` for base-10 text: surrounding whitespace, a sign, underscores between digits. Digits other than
/// ASCII ones (which Python also takes) are not covered.
pub fn py_int(s: &str) -> Option<i128> {
    let t = s.trim_matches(|c: char| c.is_whitespace());
    let (neg, digits) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    if digits.is_empty() || digits.starts_with('_') || digits.ends_with('_') || digits.contains("__") {
        return None;
    }
    let mut v: i128 = 0;
    for c in digits.chars() {
        if c == '_' {
            continue;
        }
        v = v.checked_mul(10)?.checked_add(i128::from(c.to_digit(10).filter(|_| c.is_ascii_digit())?))?;
    }
    Some(if neg { -v } else { v })
}

/// Python's `str.isdecimal()` for the characters ID3 genres hold (ASCII digits; other decimal digits not covered).
pub fn is_decimal(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

/// mutagen's `intround`: round half to even.
pub fn intround(x: f64) -> i64 {
    x.round_ties_even() as i64
}

pub fn be_uint(b: &[u8]) -> u64 {
    b.iter().fold(0u64, |v, &c| (v << 8) | u64::from(c))
}

fn printable(c: char) -> bool {
    let u = u32::from(c);
    if u < 0x80 {
        return (0x20..0x7f).contains(&u);
    }
    let t = crate::printable::NONPRINTABLE;
    let i = t.partition_point(|&(_, hi)| hi < u);
    !(i < t.len() && t[i].0 <= u)
}

/// Python's `repr(s)` of a str.
pub fn py_repr_str(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::from(quote);
    for c in s.chars() {
        let u = u32::from(c);
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ if c == quote => {
                out.push('\\');
                out.push(c);
            }
            _ if printable(c) => out.push(c),
            _ if u < 0x100 => out.push_str(&format!("\\x{u:02x}")),
            _ if u < 0x10000 => out.push_str(&format!("\\u{u:04x}")),
            _ => out.push_str(&format!("\\U{u:08x}")),
        }
    }
    out.push(quote);
    out
}

/// Python's `repr(b)` of bytes.
pub fn py_repr_bytes(b: &[u8]) -> String {
    let quote = if b.contains(&b'\'') && !b.contains(&b'"') { b'"' } else { b'\'' };
    let mut out = String::from("b");
    out.push(quote as char);
    for &c in b {
        match c {
            b'\\' => out.push_str("\\\\"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            _ if c == quote => {
                out.push('\\');
                out.push(c as char);
            }
            0x20..=0x7e => out.push(c as char),
            _ => out.push_str(&format!("\\x{c:02x}")),
        }
    }
    out.push(quote as char);
    out
}

/// `b.decode("utf-16-le")` (strict: an odd byte or a lone surrogate is an error; a BOM stays a character).
pub fn utf16le_strict(b: &[u8]) -> Option<String> {
    if b.len() % 2 != 0 {
        return None;
    }
    char::decode_utf16(b.chunks(2).map(|p| u16::from_le_bytes([p[0], p[1]]))).collect::<Result<String, _>>().ok()
}

pub fn utf16le(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

/// Python's slice `b[a:z]` for a start and end that may be past the end (or z < a: empty).
pub fn sl(b: &[u8], a: i128, z: i128) -> &[u8] {
    let n = b.len() as i128;
    let a = a.clamp(0, n) as usize;
    let z = z.clamp(0, n) as usize;
    if z <= a { &[] } else { &b[a..z] }
}
