//! `html.unescape` of Python 3.11: HTML5's named references (with and without ";", the longest known prefix of an
//! unknown name), numeric references with HTML5's replacements for invalid ones.

use crate::html5::{HTML5, INVALID_CHARREFS, INVALID_CODEPOINTS};

fn named(s: &str) -> Option<&'static str> {
    HTML5.binary_search_by(|&(k, _)| k.cmp(s)).ok().map(|i| HTML5[i].1)
}

fn numeric(num: u64) -> String {
    if let Ok(i) = INVALID_CHARREFS.binary_search_by(|&(k, _)| (k as u64).cmp(&num)) {
        return INVALID_CHARREFS[i].1.to_string();
    }
    if (0xD800..=0xDFFF).contains(&num) || num > 0x10FFFF {
        return "\u{FFFD}".into();
    }
    let c = num as u32;
    if INVALID_CODEPOINTS.iter().any(|&(a, b)| a <= c && c <= b) {
        return String::new();
    }
    char::from_u32(c).map(String::from).unwrap_or_default()
}

/// `html.unescape(s)`.
pub fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(k) = rest.find('&') {
        out.push_str(&rest[..k]);
        let after = &rest[k + 1..];
        let b = after.as_bytes();
        // &(#[0-9]+;?|#[xX][0-9a-fA-F]+;?|[^\t\n\f <&#;]{1,32};?)
        let mut used = 0; // bytes of `after` taken by the reference; 0 = no match at this "&"
        if b.first() == Some(&b'#') {
            let (hex, d0) = if matches!(b.get(1), Some(b'x' | b'X')) { (true, 2) } else { (false, 1) };
            let mut j = d0;
            while j < b.len() && (if hex { b[j].is_ascii_hexdigit() } else { b[j].is_ascii_digit() }) {
                j += 1;
            }
            if j > d0 {
                let mut num: u64 = 0;
                for &c in &b[d0..j] {
                    num = num.saturating_mul(if hex { 16 } else { 10 }).saturating_add((c as char).to_digit(16).unwrap() as u64);
                }
                used = j + usize::from(b.get(j) == Some(&b';'));
                out.push_str(&numeric(num));
            }
        } else {
            let mut j = 0;
            for (n, c) in after.chars().enumerate() {
                if n == 32 || matches!(c, '\t' | '\n' | '\x0c' | ' ' | '<' | '&' | '#' | ';') {
                    break;
                }
                j += c.len_utf8();
            }
            if j > 0 {
                let full = j + usize::from(b.get(j) == Some(&b';'));
                let name = &after[..full];
                used = full;
                if let Some(v) = named(name) {
                    out.push_str(v);
                } else {
                    let idx: Vec<usize> = name.char_indices().map(|(i, _)| i).collect();
                    // prefixes of len(name)-1 .. 2 characters
                    match (2..idx.len()).rev().find_map(|x| named(&name[..idx[x]]).map(|v| (v, idx[x]))) {
                        Some((v, at)) => {
                            out.push_str(v);
                            out.push_str(&name[at..]);
                        }
                        None => {
                            out.push('&');
                            out.push_str(name);
                        }
                    }
                }
            }
        }
        if used == 0 {
            out.push('&');
        }
        rest = &after[used..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::unescape;

    #[test]
    fn refs() {
        assert_eq!(unescape("a &amp; b"), "a & b");
        assert_eq!(unescape("&ampx &copy2 &#233;&#x41 &#128; &#0; &#1; &#xD800; &# &x;"),
                   "&x ©2 éA € \u{FFFD}  \u{FFFD} &# &x;");
        assert_eq!(unescape("&notit;"), "¬it;");
        assert_eq!(unescape("&quot;q&quot;&lt;"), "\"q\"<");
    }
}
