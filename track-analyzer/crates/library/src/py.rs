//! Python 3.11's own rules where traktor.py leans on them: re's `\w`, `\s` and `\d` on str patterns, `str.strip()`,
//! `str.isdigit()`, `int()` and `float()` of a str, `str` slicing with -1 (a `find` that failed), `os.path.splitext`.

use crate::pytables::{ALNUM, DECIMAL, DIGIT, SPACE};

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

#[cfg(test)]
mod tests {
    use super::*;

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
