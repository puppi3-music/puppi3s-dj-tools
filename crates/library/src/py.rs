//! Python 3.11's own rules where traktor.py leans on them: re's `\w`, `\s` and `\d` on str patterns, `str.strip()`,
//! `str.isdigit()`, `str.lower()`, `int()` and `float()` of a str, `str` slicing with -1 (a `find` that failed), `os.path.splitext`.

use crate::pytables::{ALNUM, CASED, CASE_IGNORABLE, DECIMAL, DIGIT, LOWER, SPACE};

fn in_ranges(t: &[(u32, u32)], c: char) -> bool {
    let c = c as u32;
    t.binary_search_by(|&(a, b)| {
        if b < c {
            std::cmp::Ordering::Less
        } else if a > c {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    })
    .is_ok()
}

/// re's `\s` (= `str.isspace`).
pub fn is_space(c: char) -> bool {
    if c.is_ascii() {
        return matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c' | '\x1c'..='\x1f');
    }
    in_ranges(SPACE, c)
}

/// re's `\w` (= `str.isalnum()` or "_").
pub fn is_word(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric() || c == '_';
    }
    in_ranges(ALNUM, c)
}

/// The digit value of a `str.isdecimal` character (re's `\d`), else None.
pub fn decimal(c: char) -> Option<u32> {
    if c.is_ascii() {
        return c.to_digit(10);
    }
    let u = c as u32;
    let i = DECIMAL.partition_point(|&(_, b, _)| b < u);
    match DECIMAL.get(i) {
        Some(&(a, _, v)) if a <= u => Some(v + (u - a)),
        _ => None,
    }
}

/// `s.isdigit()`.
pub fn isdigit(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| if c.is_ascii() { c.is_ascii_digit() } else { in_ranges(DIGIT, c) })
}

/// `s.lower()`: Python 3.11's table (Unicode 14), with CPython's final-sigma rule for Σ.
pub fn lower(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    let c: Vec<char> = s.chars().collect();
    let skip = |x: char| in_ranges(CASE_IGNORABLE, x);
    let mut out = String::with_capacity(s.len());
    for (i, &x) in c.iter().enumerate() {
        if x == '\u{3a3}' {
            let before = c[..i].iter().rev().find(|&&y| !skip(y));
            let after = c[i + 1..].iter().find(|&&y| !skip(y));
            let last = before.is_some_and(|&y| in_ranges(CASED, y)) && !after.is_some_and(|&y| in_ranges(CASED, y));
            out.push(if last { '\u{3c2}' } else { '\u{3c3}' });
            continue;
        }
        match LOWER.binary_search_by_key(&(x as u32), |e| e.0) {
            Ok(k) => out.push_str(LOWER[k].1),
            Err(_) => out.push(x),
        }
    }
    out
}

/// `s.splitlines()`: Python's line boundaries (\r\n as one), no empty last line after a final break.
pub fn splitlines(s: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if matches!(c, '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}') {
            out.push(&s[start..i]);
            start = i + c.len_utf8();
            if c == '\r' && it.peek().is_some_and(|&(_, d)| d == '\n') {
                it.next();
                start += 1;
            }
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// `s.strip()`.
pub fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// re's `\b` just after a word character ending at byte `i`: the end, or a non-word character next.
pub fn boundary_at(t: &str, i: usize) -> bool {
    t[i..].chars().next().is_none_or(|c| !is_word(c))
}

/// Decimal digits (any script, as `\d`) with "_" only between two of them, as `int()` and `float()` take them;
/// ASCII digits out, None where `int()` would raise.
fn digits_ascii(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let cs: Vec<char> = s.chars().collect();
    for (k, &c) in cs.iter().enumerate() {
        if c == '_' {
            let ok = k > 0 && decimal(cs[k - 1]).is_some() && cs.get(k + 1).is_some_and(|&n| decimal(n).is_some());
            if !ok {
                return None;
            }
            continue;
        }
        out.push(char::from_digit(decimal(c)?, 10)?);
    }
    (!out.is_empty()).then_some(out)
}

/// `int(s)` (base 10) as i128, saturated; None where Python raises ValueError.
pub fn int(s: &str) -> Option<i128> {
    let t = strip(s);
    let (neg, body) = match t.chars().next() {
        Some('-') => (true, &t[1..]),
        Some('+') => (false, &t[1..]),
        _ => (false, t),
    };
    let d = digits_ascii(body)?;
    let mut v: i128 = 0;
    for b in d.bytes() {
        v = v.saturating_mul(10).saturating_add((b - b'0') as i128);
    }
    Some(if neg { -v } else { v })
}

/// `float(s)`; None where Python raises ValueError.
pub fn float(s: &str) -> Option<f64> {
    // PyFloat_FromString: other scripts' decimal digits become ASCII, any other non-ASCII fails, ASCII spaces trim
    let t = strip(s);
    let mut a = String::with_capacity(t.len());
    for c in t.chars() {
        if c.is_ascii() {
            a.push(c);
        } else {
            a.push(char::from_digit(decimal(c)?, 10)?);
        }
    }
    if a.contains('_') {
        let b = a.as_bytes();
        for (k, &c) in b.iter().enumerate() {
            if c == b'_' && !(k > 0 && b[k - 1].is_ascii_digit() && b.get(k + 1).is_some_and(|n| n.is_ascii_digit())) {
                return None;
            }
        }
        a.retain(|c| c != '_');
    }
    // PyOS_string_to_double: [sign] (digits [. digits] | . digits) [e [sign] digits] | inf | infinity | nan
    let b = a.as_bytes();
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let rest = a[i..].to_ascii_lowercase();
    if rest == "inf" || rest == "infinity" || rest == "nan" {
        return a.parse::<f64>().ok().or(Some(if rest == "nan" { f64::NAN } else if b[0] == b'-' {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        }));
    }
    let start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let mut nd = i - start;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let f = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        nd += i - f;
    }
    if nd == 0 {
        return None;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let e = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == e {
            return None;
        }
    }
    if i != b.len() {
        return None;
    }
    a.parse::<f64>().ok()
}

/// Python's `round(x)` to an int: ties to even; Err with Python's message for NaN and infinity, None (the caller
/// falls back to Python) past i64.
pub fn round(x: f64) -> Result<Option<i64>, String> {
    if x.is_nan() {
        return Err("ValueError: cannot convert float NaN to integer".into());
    }
    if x.is_infinite() {
        return Err("OverflowError: cannot convert float infinity to integer".into());
    }
    let r = x.round_ties_even();
    Ok((r.abs() < 9.2e18).then_some(r as i64))
}

/// The byte offset for a Python slice bound that a failed `find` made -1: the last character's start.
pub fn bound(t: &str, i: Option<usize>) -> usize {
    match i {
        Some(i) => i,
        None => t.char_indices().last().map_or(0, |(k, _)| k),
    }
}

/// `t[a:b]` with Python's rule for a start past the end.
pub fn slice(t: &str, a: usize, b: usize) -> &str {
    if a >= b { "" } else { &t[a..b] }
}

#[cfg(windows)]
fn is_sep(c: char) -> bool {
    c == '\\' || c == '/'
}
#[cfg(not(windows))]
fn is_sep(c: char) -> bool {
    c == '/'
}

/// `os.path.splitext(p)[1]`.
pub fn splitext_ext(p: &str) -> &str {
    let sep = p.char_indices().filter(|&(_, c)| is_sep(c)).map(|(k, _)| k + 1).last().unwrap_or(0);
    match p.rfind('.') {
        Some(dot) if dot >= sep && p[sep..dot].chars().any(|c| c != '.') => &p[dot..],
        _ => "",
    }
}

/// Character index → byte offset (Python's str indices at the bindings).
pub fn byte_at(t: &str, ci: usize) -> usize {
    if t.is_ascii() {
        return ci.min(t.len());
    }
    t.char_indices().nth(ci).map_or(t.len(), |(k, _)| k)
}

/// Byte offset → character index.
pub fn char_at(t: &str, bi: usize) -> usize {
    if t.is_ascii() { bi } else { t[..bi].chars().count() }
}

/// `b.decode("utf-8")`'s UnicodeDecodeError text for bytes that aren't UTF-8 ("'utf-8' codec can't decode byte 0xff
/// in position 3: invalid start byte"), None for UTF-8. CPython's and Rust's decoders agree on what is valid and on
/// the bad run's length (the maximal subpart), so the run is `error_len()` (None: the data ended).
pub fn utf8_error(b: &[u8]) -> Option<String> {
    let e = std::str::from_utf8(b).err()?;
    let at = e.valid_up_to();
    let end = at + e.error_len().unwrap_or(b.len() - at);
    let reason = if e.error_len().is_none() {
        "unexpected end of data"
    } else if matches!(b[at], 0x80..=0xC1 | 0xF5..=0xFF) {
        "invalid start byte"
    } else {
        "invalid continuation byte"
    };
    Some(if end - at == 1 {
        format!("'utf-8' codec can't decode byte 0x{:02x} in position {at}: {reason}", b[at])
    } else {
        format!("'utf-8' codec can't decode bytes in position {at}-{}: {reason}", end - 1)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_errors_like_python() {
        // each checked against Python 3.11's bytes.decode("utf-8")
        let cases: [(&[u8], &str); 8] = [
            (b"ab\xffc", "byte 0xff in position 2: invalid start byte"),
            (b"ab\xc3", "byte 0xc3 in position 2: unexpected end of data"),
            (b"\xe2\x82", "bytes in position 0-1: unexpected end of data"),
            (b"\xe2\x82A", "bytes in position 0-1: invalid continuation byte"),
            (b"x\xe0\x80\x80", "byte 0xe0 in position 1: invalid continuation byte"),
            (b"\xed\xa0\x80", "byte 0xed in position 0: invalid continuation byte"),
            (b"\xc0\xaf", "byte 0xc0 in position 0: invalid start byte"),
            (b"\xf0\x9f\x98", "bytes in position 0-2: unexpected end of data"),
        ];
        for (b, want) in cases {
            assert_eq!(utf8_error(b).unwrap(), format!("'utf-8' codec can't decode {want}"), "{b:?}");
        }
        assert_eq!(utf8_error("é".as_bytes()), None);
    }

    #[test]
    fn splitlines_like_python() {
        assert_eq!(splitlines("a\r\nb\rc\u{2028}d\x1c\n"), ["a", "b", "c", "d", ""]);
        assert_eq!(splitlines(""), Vec::<&str>::new());
        assert_eq!(splitlines("x\n"), ["x"]);
    }

    #[test]
    fn lower_like_python() {
        // expected values from Python 3.11's str.lower
        for (t, want) in [("ΟΔΟΣ", "οδος"), ("ΟΔΟΣ ΚΑΙ", "οδος και"), ("Σ", "σ"), ("AΣ\u{301}", "aς\u{301}"),
            ("AΣ\u{301}B", "aσ\u{301}b"), ("ΑΣ.", "ας."), ("İX", "i\u{307}x"), ("ẞ", "ß"), ("Ⓐ", "ⓐ"), ("GENRE", "genre"),
            ("\u{1e900}", "\u{1e922}")] {
            assert_eq!(lower(t), want, "{t}");
        }
    }

    #[test]
    fn numbers() {
        assert_eq!(int(" ١٢ "), Some(12));
        assert_eq!(int("1_0"), Some(10));
        assert_eq!(int("1__0"), None);
        assert_eq!(int("²"), None);
        assert!(isdigit("²"));
        assert_eq!(float(" 1_2.5e1 "), Some(125.0));
        assert_eq!(float("."), None);
        assert!(float("-Infinity").unwrap().is_infinite());
        assert_eq!(float("1e"), None);
        assert_eq!(round(2.5), Ok(Some(2)));
        assert_eq!(splitext_ext("/a/.b"), "");
        assert_eq!(splitext_ext("/a/x.MP3"), ".MP3");
        assert_eq!(splitext_ext("/a.b/x"), "");
    }
}
