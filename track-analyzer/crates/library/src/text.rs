//! Text rules the writers lean on: `unicodedata.normalize("NFC", s)` (on nfc.rs, generated from the venv's
//! unicodedata by scripts/gen_library_tables.py) and comments.py's `HYPE_RE` / `with_hype`.

use crate::nfc::{CCC, COMPOSE, DECOMP};
use crate::py;

fn ccc(c: char) -> u8 {
    let cp = c as u32;
    match CCC.binary_search_by(|&(a, b, _)| if b < cp { std::cmp::Ordering::Less } else if a > cp { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Equal }) {
        Ok(i) => CCC[i].2,
        Err(_) => 0,
    }
}

const S_BASE: u32 = 0xAC00;
const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
const T_BASE: u32 = 0x11A7;
const L_COUNT: u32 = 19;
const V_COUNT: u32 = 21;
const T_COUNT: u32 = 28;
const N_COUNT: u32 = V_COUNT * T_COUNT;
const S_COUNT: u32 = L_COUNT * N_COUNT;

fn decompose(c: char, out: &mut Vec<char>) {
    let cp = c as u32;
    if (S_BASE..S_BASE + S_COUNT).contains(&cp) {
        let s = cp - S_BASE;
        out.push(char::from_u32(L_BASE + s / N_COUNT).unwrap());
        out.push(char::from_u32(V_BASE + (s % N_COUNT) / T_COUNT).unwrap());
        if s % T_COUNT != 0 {
            out.push(char::from_u32(T_BASE + s % T_COUNT).unwrap());
        }
        return;
    }
    match DECOMP.binary_search_by_key(&cp, |d| d.0) {
        Ok(i) => {
            let (_, a, b) = DECOMP[i];
            decompose(char::from_u32(a).unwrap(), out);
            if b != 0 {
                decompose(char::from_u32(b).unwrap(), out);
            }
        }
        Err(_) => out.push(c),
    }
}

fn compose(a: char, b: char) -> Option<char> {
    let (a, b) = (a as u32, b as u32);
    if (L_BASE..L_BASE + L_COUNT).contains(&a) && (V_BASE..V_BASE + V_COUNT).contains(&b) {
        return char::from_u32(S_BASE + ((a - L_BASE) * V_COUNT + (b - V_BASE)) * T_COUNT);
    }
    if (S_BASE..S_BASE + S_COUNT).contains(&a) && (a - S_BASE) % T_COUNT == 0 && (T_BASE + 1..T_BASE + T_COUNT).contains(&b) {
        return char::from_u32(a + b - T_BASE);
    }
    COMPOSE.binary_search_by_key(&(a, b), |c| (c.0, c.1)).ok().and_then(|i| char::from_u32(COMPOSE[i].2))
}

/// `unicodedata.normalize("NFC", s)`.
pub fn nfc(s: &str) -> String {
    if s.is_ascii() {
        return s.to_string();
    }
    let mut d = Vec::with_capacity(s.len());
    for c in s.chars() {
        decompose(c, &mut d);
    }
    // canonical ordering: a stable sort of each run of non-starters by class
    let mut i = 0;
    while i < d.len() {
        if ccc(d[i]) == 0 {
            i += 1;
            continue;
        }
        let j = (i..d.len()).find(|&k| ccc(d[k]) == 0).unwrap_or(d.len());
        d[i..j].sort_by_key(|&c| ccc(c));
        i = j;
    }
    let mut res: Vec<char> = Vec::with_capacity(d.len());
    let mut sp: Option<usize> = None;
    for c in d {
        let cc = ccc(c);
        if let Some(p) = sp {
            let last = *res.last().unwrap();
            let blocked = res.len() - 1 > p && ccc(last) >= cc;
            if !blocked && let Some(m) = compose(res[p], c) {
                res[p] = m;
                continue;
            }
        }
        if cc == 0 {
            sp = Some(res.len());
        }
        res.push(c);
    }
    res.into_iter().collect()
}

/// Where `HYPE_RE` (`\s*(?:·\s*)?Hype \d{2}\s*$`) first matches; it always runs to the end of the text.
pub fn hype_at(s: &str) -> Option<usize> {
    let at = |i: usize| -> bool {
        let mut r = &s[i..];
        r = r.trim_start_matches(py::is_space);
        if let Some(x) = r.strip_prefix('·') {
            r = x.trim_start_matches(py::is_space);
        }
        let Some(x) = r.strip_prefix("Hype ") else { return false };
        let mut cs = x.chars();
        let (Some(a), Some(b)) = (cs.next(), cs.next()) else { return false };
        if py::decimal(a).is_none() || py::decimal(b).is_none() {
            return false;
        }
        cs.as_str().chars().all(py::is_space)
    };
    s.char_indices().map(|(i, _)| i).find(|&i| at(i))
}

/// `HYPE_RE.sub("", s)`.
pub fn hype_sub(s: &str) -> &str {
    match hype_at(s) {
        Some(i) => &s[..i],
        None => s,
    }
}

/// `with_hype(comment, hype)`.
pub fn with_hype(comment: Option<&str>, hype: Option<i64>) -> String {
    let rest = py::strip(hype_sub(comment.unwrap_or("")));
    match hype {
        None => rest.to_string(),
        Some(h) if rest.is_empty() => format!("Hype {h:02}"),
        Some(h) => format!("{rest} · Hype {h:02}"),
    }
}

#[cfg(test)]
mod tests_e2 {
    use super::*;

    /// tests/test_smalls_rust.py's with_hype (docs/RUST-tests.md, 15-7e2); Python's True is hype 1.
    #[test]
    fn with_hype_cases() {
        assert_eq!(with_hype(None, Some(7)), "Hype 07");
        assert_eq!(with_hype(Some("x · Hype 03"), Some(7)), "x · Hype 07");
        assert_eq!(with_hype(Some("x · Hype 03"), None), "x");
        assert_eq!(with_hype(Some("x\u{3000}Hype \u{660}\u{663}\u{3000}"), Some(1)), "x · Hype 01");
    }
}
