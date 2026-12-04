//! edit.py's pure parts (docs/RUST.md stage 13-6): `parse`, `find_track` and `edit`'s plan (the parsed changes, the
//! fields to clear and `undo`). What goes to Traktor/Rekordbox and the database writes stay in Python (they call
//! code already in Rust).

use crate::find::repr;
use crate::mixes::camelot;
use crate::pathpy as pp;
use crate::py;
use crate::tempo::COLOR_NAMES;
use crate::traktor::{Error, Result};
use store::pyjson::Json;
use store::{Sql, Value};

pub const FIELDS: [&str; 5] = ["colour", "key", "genre", "hype", "bpm"];
pub const CLEARABLE: [&str; 4] = ["colour", "genre", "hype", "bpm"];

fn value_err(m: String) -> Error {
    Error::Py(format!("ValueError: {m}"))
}

/// `s.isdecimal() and int(s)` (fixed: isdigit let "²" through to int(), which raised its own ValueError).
fn small_int(s: &str) -> Option<i128> {
    (!s.is_empty() && s.chars().all(|c| py::decimal(c).is_some())).then(|| py::int(s)).flatten()
}

/// `s.removesuffix(suffix)`, the suffix in any case (fixed: "A Minor", "Eb Major" were refused).
fn cut<'a>(s: &'a str, suffix: &str) -> &'a str {
    let n = s.len().checked_sub(suffix.len());
    match n {
        Some(n) if s.is_char_boundary(n) && s[n..].eq_ignore_ascii_case(suffix) => &s[..n],
        _ => s,
    }
}

/// `parse(field, str(value))`: Str or Int.
pub fn parse(field: &str, value: &str) -> Result<Json> {
    let s = py::strip(value);
    match field {
        "colour" => {
            if let Some(n) = small_int(s).filter(|n| (1..=7).contains(n)) {
                return Ok(Json::Str(COLOR_NAMES[n as usize - 1].into()));
            }
            let low = s.to_lowercase();
            if let Some(n) = COLOR_NAMES.iter().find(|n| n.to_lowercase() == low) {
                return Ok(Json::Str((*n).into()));
            }
            Err(value_err(format!("colour is one of {} (or 1-7), not {}", COLOR_NAMES.join(", "), repr(s)?)))
        }
        "key" => {
            let u: String = s.to_uppercase().replace(' ', "");
            if let Some(last) = u.chars().next_back() {
                let num = &u[..u.len() - last.len_utf8()];
                if let Some(n) = small_int(num).filter(|n| (1..=12).contains(n)) {
                    if last == 'A' || last == 'B' {
                        return Ok(Json::Str(format!("{n}{last}")));
                    }
                }
            }
            let minor = s.ends_with('m') || s.to_lowercase().ends_with("minor");
            let r0 = py::strip(cut(cut(s, "minor"), "major"));
            let root = py::strip(r0.strip_suffix('m').unwrap_or(r0));
            let mut c = root.chars();
            let cam = c.next().and_then(|f| camelot(&format!("{}{}", f.to_uppercase(), c.as_str()),
                                                    if minor { "minor" } else { "major" }));
            match cam {
                Some(c) => Ok(Json::Str(c)),
                None => Err(value_err(format!("key is Camelot (8A, 11B) or a key like Am, F#, Eb minor; not {}", repr(s)?))),
            }
        }
        "genre" => {
            if s.is_empty() {
                return Err(value_err("genre can't be empty (clear it instead)".into()));
            }
            Ok(Json::Str(s.into()))
        }
        "hype" => match small_int(s).filter(|n| (1..=10).contains(n)) {
            Some(n) => Ok(Json::Int(n as i64)),
            None => Err(value_err(format!("hype is a whole number 1-10, not {}", repr(s)?))),
        },
        "bpm" => {
            let b = py::float(s).unwrap_or(0.0);
            if !(40.0..=300.0).contains(&b) {
                return Err(value_err(format!("BPM is a number between 40 and 300, not {}", repr(s)?)));
            }
            Ok(Json::Int((b + 0.5).floor() as i64))
        }
        _ => Err(value_err(format!("field is one of {}, not {}", FIELDS.join(", "), repr(field)?))),
    }
}

/// `find_track(text)` on a connection to collection.NATIVE_DB.
pub fn find_track(sql: &mut dyn Sql, text: &str) -> Result<String> {
    let mut paths = vec![];
    for r in sql.query("SELECT path FROM tracks", &[]).map_err(Error::Raised)? {
        match &r[0] {
            Value::Text(s) => paths.push(s.clone()),
            _ => return Err(Error::Unsupported("a path that isn't text".into())),
        }
    }
    if paths.iter().any(|p| p == text) {
        return Ok(text.into());
    }
    let t = text.to_lowercase();
    let hits: Vec<&String> = paths.iter().filter(|p| p.to_lowercase().contains(&t)).collect();
    match hits.len() {
        1 => Ok(hits[0].clone()),
        0 => Err(Error::Py(format!("SystemExit: No scanned track has \"{text}\" in its path."))),
        n => {
            let names: Vec<String> = hits.iter().take(5).map(|p| pp::name(p, pp::WIN)).collect::<Result<_>>()?;
            Err(Error::Py(format!("SystemExit: \"{text}\" matches {n} tracks; use more of the name: {}{}",
                                  names.join(", "), if n > 5 { "…" } else { "" })))
        }
    }
}

pub struct Plan {
    pub changes: Vec<(String, Json)>,
    pub clear: Vec<String>,
    /// {"changes": {...}, "clear": [...]}
    pub undo: Json,
}

/// `edit`'s first part. changes: (field, str(value)) for the values that aren't None or "". The undo is built in FIELDS order (fixed: a set's order,
/// which changed with PYTHONHASHSEED).
pub struct Now {
    pub colour: Option<String>,
    pub key: Option<String>,
    pub by_hand: Vec<(String, Json)>,
    pub held: Vec<String>,
}

/// `now`: `current(path)`'s parts, called once the input is valid (as Python reads it).
pub fn plan(changes: &[(String, String)], clear: &[String], now: &mut dyn FnMut() -> Result<Now>) -> Result<Plan> {
    let mut ch: Vec<(String, Json)> = vec![];
    for (f, v) in changes {
        let p = parse(f, v)?;
        match ch.iter_mut().find(|x| &x.0 == f) {
            Some(x) => x.1 = p,
            None => ch.push((f.clone(), p)),
        }
    }
    let has = |f: &str| ch.iter().any(|x| x.0 == f);
    let got = |f: &str| ch.iter().find(|x| x.0 == f).map(|x| &x.1);
    let clear: Vec<String> = clear.iter().filter(|f| !has(f) || *f == "colour").cloned().collect();
    for f in &clear {
        if !CLEARABLE.contains(&f.as_str()) {
            return Err(value_err(format!("{f} can't be cleared, only set (clearable: {})", CLEARABLE.join(", "))));
        }
    }
    if ch.is_empty() && clear.is_empty() {
        return Err(value_err("nothing to change".into()));
    }
    let n = now()?;
    let (now_colour, now_key, by_hand, held) = (n.colour.as_deref(), n.key.as_deref(), &n.by_hand[..], &n.held[..]);
    let (mut uc, mut ucl): (Vec<(String, Json)>, Vec<Json>) = (vec![], vec![]);
    for f in FIELDS.iter().filter(|f| has(f) || clear.iter().any(|c| c == *f)) {
        match *f {
            "colour" => {
                if let Some(now) = now_colour.filter(|n| !n.is_empty()) {
                    if got("colour") != Some(&Json::Str(now.into())) {
                        uc.push(("colour".into(), Json::Str(now.into())));
                    }
                }
                if !held.iter().any(|h| h == "colour") {
                    ucl.push(Json::Str("colour".into()));
                }
            }
            "key" => {
                if let Some(now) = now_key.filter(|n| !n.is_empty()) {
                    if got("key") != Some(&Json::Str(now.into())) {
                        uc.push(("key".into(), Json::Str(now.into())));
                    }
                }
            }
            _ => match by_hand.iter().rev().find(|x| x.0 == *f) {
                Some((_, v)) => uc.push((f.to_string(), v.clone())),
                None => ucl.push(Json::Str(f.to_string())),
            },
        }
    }
    let undo = Json::Object(vec![("changes".into(), Json::Object(uc)), ("clear".into(), Json::List(ucl))]);
    Ok(Plan { changes: ch, clear, undo })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(r: Result<Json>) -> String {
        match r {
            Err(Error::Py(m)) => m,
            other => panic!("{other:?}"),
        }
    }

    /// test_edits_rust.py's superscript_digit_is_our_error: "²".isdigit() let it through to int(), which raised its
    /// own ValueError text.
    #[test]
    fn superscript_digit_is_our_error() {
        for (f, v) in [("colour", "²"), ("hype", "²"), ("key", "²A")] {
            assert!(err(parse(f, v)).starts_with(&format!("ValueError: {f} ")), "{f}");
        }
    }

    /// test_edits_rust.py's key_suffix_any_case: "A Minor" was refused (removesuffix is case-sensitive).
    #[test]
    fn key_suffix_any_case() {
        for (typed, cam) in [("A Minor", "8A"), ("Eb Major", "5B"), ("e MINOR", "9A"), ("Am", "8A")] {
            assert_eq!(parse("key", typed).unwrap(), Json::Str(cam.into()), "{typed}");
        }
    }

    /// test_edits_rust.py's undo_in_field_order: undo's order came from a set (it changed with PYTHONHASHSEED).
    /// `now` stands in for edit.current, as the monkeypatch did.
    #[test]
    fn undo_in_field_order() {
        let ch: Vec<(String, String)> = [("bpm", "140"), ("genre", "Techno"), ("hype", "5"), ("colour", "Blue")]
            .iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let mut now = || Ok(Now { colour: Some("Red".into()), key: None, by_hand: vec![("hype".into(), Json::Str("3".into()))],
                                  held: vec![] });
        let p = plan(&ch, &[], &mut now).unwrap();
        assert_eq!(p.changes.iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), ["bpm", "genre", "hype", "colour"]);
        assert_eq!(p.undo, store::pyjson::loads(r#"{"changes": {"colour": "Red", "hype": "3"}, "clear": ["colour", "genre", "bpm"]}"#).unwrap());
    }
}
