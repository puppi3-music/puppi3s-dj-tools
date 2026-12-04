//! names.py's pure parts (docs/RUST.md stage 13-6): `usable`, `plan` and the NML rewrite of `_stamp`. Writing the
//! tags, the record and `traktor._save` stay in Python (they call code already in Rust).

use crate::pathpy as pp;
use crate::py;
use crate::text::nfc;
use crate::traktor::{attrs, location_paths, Error, Result};
use crate::write::{file_tags, stamp_if_unchanged};
use store::{Sql, Value};

pub const FIELDS: [&str; 2] = ["artist", "title"];

/// `Path(p).stem` (POSIX).
pub fn stem(p: &str) -> Result<String> {
    let name = pp::name(p, pp::WIN)?;
    Ok(match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => name[..i].to_string(),
        _ => name,
    })
}

/// `re.search(rf"(?<!\w){re.escape(v)}(?!\w)", stem)` for a non-empty v.
fn whole(v: &str, stem: &str) -> bool {
    stem.match_indices(v).map(|(i, _)| i).chain(
        // overlapping starts too: re.search tries every position
        (1..stem.len()).filter(|&i| stem.is_char_boundary(i) && stem[i..].starts_with(v)),
    ).any(|i| {
        let before = stem[..i].chars().next_back().is_none_or(|c| !py::is_word(c));
        let after = stem[i + v.len()..].chars().next().is_none_or(|c| !py::is_word(c));
        before && after
    })
}

/// `usable(path, dj)`: [(field, value)] with dj's artist and title (None: missing or not truthy).
pub fn usable(path: &str, dj: &[(&str, Option<&str>)]) -> Result<Vec<(&'static str, String)>> {
    let stem = nfc(&stem(path)?);
    let mut out = vec![];
    for k in FIELDS {
        let raw = dj.iter().find(|(f, _)| *f == k).and_then(|x| x.1).unwrap_or("");
        let v = nfc(py::strip(raw));
        if v.is_empty() || (k == "title" && v == stem) {
            continue;
        }
        if stem.contains(&v) && !whole(&v, &stem) {
            continue;
        }
        out.push((k, v));
    }
    Ok(out)
}

/// `plan(meta)` on Python's connection; `meta(path)`: the DJ app's (artist, title), None for a path it lacks.
#[allow(clippy::type_complexity)]
pub fn plan(sql: &mut dyn Sql, meta: &mut dyn FnMut(&str) -> Result<Option<[Option<String>; 2]>>)
    -> Result<Vec<(String, Vec<(&'static str, String)>)>> {
    let rows = sql.query("SELECT path FROM tracks WHERE COALESCE(artist, '') = '' OR COALESCE(title, '') = ''", &[])
        .map_err(Error::Raised)?;
    let mut out = vec![];
    for r in rows {
        let path = match &r[0] {
            Value::Text(s) => s.clone(),
            _ => return Err(Error::Unsupported("a path that isn't text".into())),
        };
        let dj = meta(&path)?.unwrap_or_default();
        if !dj.iter().any(|v| v.as_deref().is_some_and(|s| !s.is_empty())) || !pp::is_file(&path)? {
            continue;
        }
        let Some(tags) = file_tags(&path) else { continue };
        let has = |k: &str| tags.iter().any(|(f, v)| *f == k && v.as_deref().is_some_and(|s| !py::strip(s).is_empty()));
        let pairs = [("artist", dj[0].as_deref()), ("title", dj[1].as_deref())];
        let want: Vec<_> = usable(&path, &pairs)?.into_iter().filter(|(k, _)| !has(k)).collect();
        if !want.is_empty() {
            out.push((path, want));
        }
    }
    Ok(out)
}

/// `<ENTRY\b.*?</ENTRY>` (DOTALL) matches: byte ranges.
fn entries(t: &str) -> Vec<(usize, usize)> {
    let (mut out, mut i) = (vec![], 0);
    while let Some(k) = t[i..].find("<ENTRY") {
        let s = i + k;
        let a = s + 6;
        if !t[a..].chars().next().is_none_or(|c| !py::is_word(c)) {
            i = s + 1;
            continue;
        }
        let Some(e) = t[a..].find("</ENTRY>") else { break };
        let e = a + e + 8;
        out.push((s, e));
        i = e;
    }
    out
}

/// `re.search(r"<LOCATION\b(?:[^>\x22]|\x22[^\x22]*\x22)*>", entry)`.
fn location(entry: &str) -> Option<&str> {
    let b = entry.as_bytes();
    let mut i = 0;
    while let Some(k) = entry[i..].find("<LOCATION") {
        let s = i + k;
        let mut j = s + 9;
        if entry[j..].chars().next().is_none_or(|c| !py::is_word(c)) {
            loop {
                match b.get(j) {
                    None => break,
                    Some(b'>') => return Some(&entry[s..=j]),
                    Some(b'"') => match entry[j + 1..].find('"') {
                        Some(q) => j += q + 2,
                        None => break,
                    },
                    Some(_) => j += 1,
                }
            }
        }
        i = s + 1;
    }
    None
}

/// `_stamp`'s edit of the text: (new text, stamped, not stamped). `nml`: the file's name for the error.
pub fn stamp_text(text: &str, paths: &[String], nml: &str) -> Result<(String, usize, usize)> {
    let (Some(c0), Some(c1)) = (text.find("<COLLECTION"), text.find("</COLLECTION>")) else {
        return Err(Error::Py(format!("SystemExit: {nml} doesn't look like a Traktor collection (no COLLECTION section).")));
    };
    let (mut stamped, mut not) = (0, 0);
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..c0]);
    if c0 <= c1 {
        let body = &text[c0..c1];
        let mut last = 0;
        for (s, e) in entries(body) {
            out.push_str(&body[last..s]);
            let entry = &body[s..e];
            let found = location(entry).map(|l| location_paths(&attrs(l))).unwrap_or_default();
            if found.iter().any(|f| paths.contains(f)) {
                let (new, how) = stamp_if_unchanged(entry, &found)?;
                stamped += (how == "stamped") as usize;
                not += (how == "tags_changed") as usize;
                out.push_str(&new);
            } else {
                out.push_str(entry);
            }
            last = e;
        }
        out.push_str(&body[last..]);
    }
    // text[c0:c1] is empty when </COLLECTION> comes first; text[c1:] then repeats what lies between
    out.push_str(&text[c1..]);
    Ok((out, stamped, not))
}
