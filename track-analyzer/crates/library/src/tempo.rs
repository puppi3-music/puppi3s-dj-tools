//! The pure parts of tempo.py (docs/RUST.md stage 11a): `shifted_colour`, `compare_rows` on the rows Python joined,
//! `report` and `report_text`. Numbers follow Python and numpy: `round()` to even on the exact value, `np.mean`'s
//! pairwise sum, `np.median`, `collections.Counter.most_common` (by count, ties in first-seen order), `sorted`
//! (stable), `str.format`'s `:g`, `:+.Nf`, widths in code points.

pub const COLOR_NAMES: [&str; 7] = ["Red", "Orange", "Yellow", "Green", "Blue", "Violet", "Magenta"];

/// Python's `round(x, ndigits)`: the nearest decimal to the exact value (ties to even), read back.
pub fn py_round(x: f64, ndigits: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{x:.ndigits$}").parse().expect("a formatted float reads back")
}

/// numpy's pairwise sum of a float64 array (`np.add.reduce`, as `np.mean` uses).
pub fn pairwise_sum(a: &[f64]) -> f64 {
    let n = a.len();
    if n < 8 {
        return a.iter().fold(-0.0, |r, v| r + v);
    }
    if n > 128 {
        let mut n2 = n / 2;
        n2 -= n2 % 8;
        return pairwise_sum(&a[..n2]) + pairwise_sum(&a[n2..]);
    }
    let mut r = [a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]];
    let mut i = 8;
    while i < n - n % 8 {
        for j in 0..8 {
            r[j] += a[i + j];
        }
        i += 8;
    }
    let mut res = ((r[0] + r[1]) + (r[2] + r[3])) + ((r[4] + r[5]) + (r[6] + r[7]));
    while i < n {
        res += a[i];
        i += 1;
    }
    res
}

/// `float(np.mean(a))` of a non-empty list.
pub fn np_mean(a: &[f64]) -> f64 {
    pairwise_sum(a) / a.len() as f64
}

/// `float(np.median(a))` of a non-empty list without NaN.
pub fn np_median(a: &[f64]) -> f64 {
    let mut s = a.to_vec();
    s.sort_by(|x, y| x.partial_cmp(y).expect("no NaN"));
    let n = s.len();
    if n % 2 == 1 { s[n / 2] } else { np_mean(&s[n / 2 - 1..n / 2 + 1]) }
}

/// `_colour_index`: 1..7 for a colour name.
pub fn colour_index(name: Option<&str>) -> Option<i64> {
    name.and_then(|n| COLOR_NAMES.iter().position(|c| *c == n)).map(|i| i as i64 + 1)
}

/// `shifted_colour`: your colour moved by the model's shift, kept on the scale. Err on NaN (Python's round raises).
pub fn shifted_colour(yours: Option<i64>, view: Option<f64>, native: Option<f64>) -> Result<Option<i64>, String> {
    let (Some(y), Some(v), Some(n)) = (yours, view, native) else { return Ok(None) };
    let x = y as f64 + (v - n);
    if !x.is_finite() {
        return Err(format!("cannot convert float {} to integer", if x.is_nan() { "NaN" } else { "infinity" }));
    }
    Ok(Some((x.round_ties_even() as i64).clamp(1, COLOR_NAMES.len() as i64)))
}

/// One view row joined with its native row, as `compare_rows` reads them (genres_multi = `multi_genre` of the row,
/// None when its genre is empty).
#[derive(Clone, Debug)]
pub struct Joined {
    pub path: String,
    pub artist: Option<String>,
    pub title: Option<String>,
    pub filename: Option<String>,
    pub source_bpm: Option<f64>,
    pub genre: Option<String>,
    pub genres_multi: Option<String>,
    pub color_position: Option<f64>,
    pub native_color_position: Option<f64>,
    pub hype: Option<i64>,
    pub native_genre: Option<String>,
    pub native_genres_multi: Option<String>,
    pub traktor_color: Option<String>,
    pub native_hype: Option<i64>,
}

/// A `compare_rows` dict.
#[derive(Clone, Debug, PartialEq)]
pub struct Compared {
    pub path: String,
    pub artist: Option<String>,
    pub title: Option<String>,
    pub filename: Option<String>,
    pub source_bpm: Option<i64>,
    pub tempo_change_pct: Option<f64>,
    pub native_genres: Option<String>,
    pub genres: Option<String>,
    pub native_genre: Option<String>,
    pub genre: Option<String>,
    pub your_colour: Option<String>,
    pub colour_shift: Option<f64>,
    pub colour_at_bpm: Option<String>,
    pub native_hype: Option<i64>,
    pub hype: Option<i64>,
}

fn truthy(s: &Option<String>) -> bool {
    s.as_deref().is_some_and(|s| !s.is_empty())
}

/// analysis.round_bpm: halves up, None for None and 0.
pub fn round_bpm(bpm: Option<f64>) -> Option<i64> {
    bpm.filter(|b| *b != 0.0).map(|b| (b + 0.5).floor() as i64)
}

pub fn compare(bpm: f64, rows: &[Joined]) -> Result<Vec<Compared>, String> {
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let yours = colour_index(r.traktor_color.as_deref());
        let shift = match (r.color_position, r.native_color_position) {
            (Some(a), Some(b)) => Some(a - b),
            _ => None,
        };
        let at = shifted_colour(yours, r.color_position, r.native_color_position)?;
        out.push(Compared {
            path: r.path.clone(),
            artist: r.artist.clone(),
            title: r.title.clone(),
            filename: r.filename.clone(),
            source_bpm: round_bpm(r.source_bpm),
            tempo_change_pct: r.source_bpm.filter(|s| *s != 0.0).map(|s| py_round(100.0 * (bpm / s - 1.0), 1)),
            native_genres: if truthy(&r.native_genre) { r.native_genres_multi.clone() } else { None },
            genres: if truthy(&r.genre) { r.genres_multi.clone() } else { None },
            native_genre: r.native_genre.clone(),
            genre: r.genre.clone(),
            your_colour: r.traktor_color.clone(),
            colour_shift: shift.map(|s| py_round(s, 2)),
            colour_at_bpm: at.map(|a| COLOR_NAMES[a as usize - 1].to_string()),
            native_hype: r.native_hype,
            hype: r.hype,
        });
    }
    Ok(out)
}

/// `Counter(keys).most_common()`: by count, ties in first-seen order.
pub fn most_common<K: PartialEq + Clone>(keys: impl IntoIterator<Item = K>) -> Vec<(K, i64)> {
    let mut c = counter(keys);
    c.sort_by(|a, b| b.1.cmp(&a.1)); // stable
    c
}

/// `dict(Counter(keys))`: first-seen order.
pub fn counter<K: PartialEq + Clone>(keys: impl IntoIterator<Item = K>) -> Vec<(K, i64)> {
    let mut c: Vec<(K, i64)> = Vec::new();
    for k in keys {
        match c.iter_mut().find(|e| e.0 == k) {
            Some(e) => e.1 += 1,
            None => c.push((k, 1)),
        }
    }
    c
}

#[derive(Clone, Debug, PartialEq)]
pub struct Brief {
    pub track: String,
    pub bpm: Option<i64>,
    pub genres: String,
    pub colour: Option<String>,
    pub hype: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ByColour {
    pub name: String,
    pub tracks: i64,
    pub mean_shift: f64,
    pub now: Vec<(String, i64)>,
}

/// `report`'s dict but "bpm" (Python puts back the value it was given).
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub tracks: i64,
    pub min_pct: f64,
    pub median_pct: f64,
    pub max_pct: f64,
    pub genres_native: Vec<(String, i64)>,
    pub genres_at_bpm: Vec<(String, i64)>,
    pub genre_changed: i64,
    pub genre_flips: Vec<(String, String, i64)>,
    pub colour_mean_shift: Option<f64>,
    pub colour_changed: i64,
    pub colours_coloured_tracks: i64,
    pub colours_native: Vec<(String, i64)>,
    pub colours_at_bpm: Vec<(String, i64)>,
    pub by_your_colour: Vec<ByColour>,
    pub hardest_turns: Vec<Brief>,
    pub prettiest_turns: Vec<Brief>,
    pub most_hype: Vec<Brief>,
    pub hype_risers: Vec<Brief>,
}

fn or_dash(s: &Option<String>) -> &str {
    match s.as_deref() {
        Some(s) if !s.is_empty() => s,
        _ => "-",
    }
}

fn hype_str(h: Option<i64>) -> String {
    match h {
        Some(h) if h != 0 => h.to_string(),
        _ => "-".into(),
    }
}

fn none_str(s: &Option<String>) -> &str {
    s.as_deref().unwrap_or("None")
}

fn brief(r: &Compared) -> Brief {
    let name = if truthy(&r.title) { r.title.as_deref() } else { r.filename.as_deref() };
    let track = format!("{} - {}", r.artist.as_deref().unwrap_or(""), name.unwrap_or("None"));
    Brief {
        track: track.trim_matches([' ', '-']).to_string(),
        bpm: r.source_bpm,
        genres: format!("{} → {}", none_str(&r.native_genres), none_str(&r.genres)),
        colour: r.colour_shift.map(|s| format!("{} → {} ({s:+.2})", or_dash(&r.your_colour), or_dash(&r.colour_at_bpm))),
        hype: format!("{} → {}", hype_str(r.native_hype), hype_str(r.hype)),
    }
}

fn or_none(s: &Option<String>) -> String {
    if truthy(s) { s.clone().unwrap() } else { "(none)".into() }
}

/// `report` of `compare_rows`: None when there are no rows (Python raises), Err when no row has a tempo change
/// (Python's `min` raises).
pub fn report(rows: &[Compared], limit: usize) -> Result<Option<Report>, String> {
    if rows.is_empty() {
        return Ok(None);
    }
    let flips = most_common(rows.iter().filter(|r| r.native_genre != r.genre).map(|r| (or_none(&r.native_genre), or_none(&r.genre))));
    let shifts: Vec<&Compared> = rows.iter().filter(|r| r.colour_shift.is_some()).collect();
    let coloured: Vec<&Compared> = rows.iter().filter(|r| truthy(&r.your_colour) && truthy(&r.colour_at_bpm)).collect();
    let pct: Vec<f64> = rows.iter().filter_map(|r| r.tempo_change_pct).collect();
    if pct.is_empty() {
        return Err("min() iterable argument is empty".into());
    }
    let mut by = Vec::new();
    for name in COLOR_NAMES {
        let s: Vec<f64> = shifts.iter().filter(|r| r.your_colour.as_deref() == Some(name)).map(|r| r.colour_shift.unwrap()).collect();
        if !s.is_empty() {
            by.push(ByColour {
                name: name.into(),
                tracks: s.len() as i64,
                mean_shift: py_round(np_mean(&s), 2),
                now: most_common(coloured.iter().filter(|r| r.your_colour.as_deref() == Some(name)).map(|r| r.colour_at_bpm.clone().unwrap())),
            });
        }
    }
    let top = |mut v: Vec<&Compared>, key: &dyn Fn(&Compared) -> f64| -> Vec<Brief> {
        v.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal));
        v.into_iter().take(limit).map(brief).collect()
    };
    let all: Vec<&Compared> = rows.iter().collect();
    let h = |x: Option<i64>| x.unwrap_or(0);
    let min = pct.iter().copied().fold(f64::INFINITY, |a, b| if b < a { b } else { a });
    let max = pct.iter().copied().fold(f64::NEG_INFINITY, |a, b| if b > a { b } else { a });
    let shift_vals: Vec<f64> = shifts.iter().map(|r| r.colour_shift.unwrap()).collect();
    Ok(Some(Report {
        tracks: rows.len() as i64,
        min_pct: min,
        median_pct: np_median(&pct),
        max_pct: max,
        genres_native: most_common(rows.iter().map(|r| or_none(&r.native_genre))),
        genres_at_bpm: most_common(rows.iter().map(|r| or_none(&r.genre))),
        genre_changed: flips.iter().map(|f| f.1).sum(),
        genre_flips: flips.into_iter().take(limit).map(|((a, b), n)| (a, b, n)).collect(),
        colour_mean_shift: if shifts.is_empty() { None } else { Some(py_round(np_mean(&shift_vals), 2)) },
        colour_changed: coloured.iter().filter(|r| r.your_colour != r.colour_at_bpm).count() as i64,
        colours_coloured_tracks: coloured.len() as i64,
        colours_native: counter(coloured.iter().map(|r| r.your_colour.clone().unwrap())),
        colours_at_bpm: counter(coloured.iter().map(|r| r.colour_at_bpm.clone().unwrap())),
        by_your_colour: by,
        hardest_turns: top(shifts.clone(), &|r| r.colour_shift.unwrap()),
        prettiest_turns: top(shifts.clone(), &|r| -r.colour_shift.unwrap()),
        most_hype: top(all.clone(), &|r| -(h(r.hype) as f64)),
        hype_risers: top(all, &|r| -((h(r.hype) - h(r.native_hype)) as f64)),
    }))
}

/// Python's `format(x, "g")`.
pub fn fmt_g(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0".into() } else { "0".into() };
    }
    let e = format!("{x:.5e}");
    let (mant, exp) = e.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let strip = |s: &str| -> String {
        if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s.to_string() }
    };
    if (-4..6).contains(&exp) {
        let p = (5 - exp) as usize;
        strip(&format!("{x:.p$}"))
    } else {
        format!("{}e{}{:02}", strip(mant), if exp < 0 { '-' } else { '+' }, exp.abs())
    }
}

/// Python's `s[:n]` then `format(s, f"{w}s")` (left-aligned, code points).
fn pad(s: &str, cut: Option<usize>, w: usize) -> String {
    let s: String = match cut { Some(n) => s.chars().take(n).collect(), None => s.to_string() };
    let n = s.chars().count();
    if n >= w { s } else { s + &" ".repeat(w - n) }
}

pub fn report_text(bpm: f64, d: &Report) -> String {
    let counts = |c: &[(String, i64)], order: Option<&[&str]>| -> String {
        let pick: Vec<String> = match order {
            Some(o) => o.iter().filter_map(|k| c.iter().find(|e| e.0 == *k).filter(|e| e.1 != 0).map(|e| format!("{} {}", e.0, e.1))).collect(),
            None => c.iter().filter(|e| e.1 != 0).map(|e| format!("{} {}", e.0, e.1)).collect(),
        };
        pick.join(", ")
    };
    let g = fmt_g(bpm);
    let mut lines = vec![
        format!("Your catalogue at {g} BPM (key lock): {} tracks, tempo change {:+.0}% to {:+.0}% (median {:+.0}%)",
                d.tracks, d.min_pct, d.max_pct, d.median_pct),
        String::new(),
        "Top genre".into(),
        format!("  normally: {}", counts(&d.genres_native, None)),
        format!("  at {g}:   {}", counts(&d.genres_at_bpm, None)),
        format!("  {} of {} tracks change top genre. Most common changes:", d.genre_changed, d.tracks),
    ];
    for (a, b, n) in &d.genre_flips {
        lines.push(format!("    {n:4}  {a} → {b}"));
    }
    if let Some(m) = d.colour_mean_shift {
        lines.push(String::new());
        lines.push("Colour (your colour, moved by the model's shift; - = harder, + = prettier)".into());
        lines.push(format!("  average shift {m:+.2} colours; {} of {} coloured tracks land on another colour",
                           d.colour_changed, d.colours_coloured_tracks));
        lines.push(format!("  normally: {}", counts(&d.colours_native, Some(&COLOR_NAMES))));
        lines.push(format!("  at {g}:   {}", counts(&d.colours_at_bpm, Some(&COLOR_NAMES))));
        for c in &d.by_your_colour {
            let now: Vec<String> = c.now.iter().map(|(k, v)| format!("{k} {v}")).collect();
            lines.push(format!("    {} ({:3})  shift {:+.2}  → {}", pad(&c.name, None, 8), c.tracks, c.mean_shift, now.join(", ")));
        }
    }
    let titles = [(&d.hardest_turns, "Turn hardest".to_string()), (&d.prettiest_turns, "Stay prettiest / turn prettier".into()),
                  (&d.most_hype, format!("Most hype at {g}")), (&d.hype_risers, "Biggest hype risers".into())];
    for (list, title) in titles {
        lines.push(String::new());
        lines.push(title);
        for r in list.iter() {
            let bpm = match r.bpm { Some(b) if b != 0 => format!("{b:>6}"), _ => " ".repeat(6) };
            lines.push(format!("  {} {bpm}  {} hype {} {}", pad(&r.track, Some(46), 46),
                               pad(r.colour.as_deref().unwrap_or(""), None, 28), pad(&r.hype, None, 7), r.genres));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn g_and_rounding_like_python() {
        assert_eq!(fmt_g(145.0), "145");
        assert_eq!(fmt_g(145.5), "145.5");
        assert_eq!(fmt_g(1234567.0), "1.23457e+06");
        assert_eq!(fmt_g(0.0001), "0.0001");
        assert_eq!(fmt_g(0.00001), "1e-05");
        assert_eq!(format!("{:+.0}", 0.5), "+0");
        assert_eq!(format!("{:+.0}", 2.5), "+2");
        assert_eq!(format!("{:+.0}", -0.4), "-0");
        assert_eq!(py_round(0.125, 2), 0.12);
        assert_eq!(py_round(2.675, 2), 2.67);
    }

    #[test]
    fn shifted() {
        assert_eq!(shifted_colour(Some(3), Some(1.5), Some(1.0)).unwrap(), Some(4)); // 3.5 → 4 (even)
        assert_eq!(shifted_colour(Some(3), Some(0.5), Some(1.0)).unwrap(), Some(2)); // 2.5 → 2
        assert_eq!(shifted_colour(Some(7), Some(9.0), Some(1.0)).unwrap(), Some(7));
        assert_eq!(shifted_colour(Some(1), Some(-9.0), Some(1.0)).unwrap(), Some(1));
        assert_eq!(shifted_colour(None, Some(1.0), Some(1.0)).unwrap(), None);
        assert!(shifted_colour(Some(1), Some(f64::NAN), Some(1.0)).is_err());
    }
}

// ---------------------------------------------------------------------------------------------------------------
// build_view / unload: the passes over the COLLECTION's ENTRYs (stage 11b). Python keeps the view DB, the
// SystemExits, the stats dict and the Smartlist folder (on traktor's own Rust helpers).
// ---------------------------------------------------------------------------------------------------------------

use crate::py;
use crate::traktor::{self as tk, Attrs, Error, Result as TkResult, attrs, get, search_tag};
use crate::write as w;
use std::collections::{HashMap, HashSet};

/// One row of the view, as `build_view`'s fix_entry reads it (genres_multi = `multi_genre`, None without a genre).
pub struct ViewEntry {
    pub path: String,
    pub genres_multi: Option<String>,
    pub color_position: Option<f64>,
    pub native_color_position: Option<f64>,
    pub hype: Option<i64>,
}

/// (field, before, after): `remembered`'s `[your value, view value]`.
pub type Change = (String, Option<String>, Option<String>);

pub struct BuildPass {
    pub text: String,
    /// in fix_entry's order; a key seen twice is in twice (Python's dict keeps the first place, the last value)
    pub remembered: Vec<(String, Vec<Change>)>,
    /// tracks_in_view, genres_set, colours_moved, colours_same, hype_set, genre_held, colour_held,
    /// old_hype_out_of_comment2, not_stamped_file_tags_changed
    pub counts: [i64; 9],
    pub examples: Vec<String>,
    /// genres_seen (a set in Python: only its members count)
    pub genres_seen: Vec<String>,
}

/// `_loc_key(entry)`: None without a LOCATION.
fn loc_key(entry: &str) -> Option<(String, Vec<String>)> {
    let (s, e) = search_tag(entry, "LOCATION", 0)?;
    let a = attrs(&entry[s..e]);
    let g = |k| get(&a, k).unwrap_or("");
    Some((format!("{}|{}|{}", g("VOLUME"), g("DIR"), g("FILE")), tk::location_paths(&a)))
}

/// `_info(entry)`.
fn info(entry: &str) -> Attrs {
    search_tag(entry, "INFO", 0).map(|(s, e)| attrs(&entry[s..e])).unwrap_or_default()
}

fn cur_get(a: &Attrs, k: &str) -> Option<String> {
    get(a, k).map(str::to_string)
}

/// `_set_or_drop(entry, name, value)`: an empty value is set, None drops it.
fn set_or_drop(entry: &str, name: &str, value: Option<&str>) -> TkResult<String> {
    match value {
        Some(v) => Ok(w::set_info_attr(entry, name, v)?.0),
        None => Ok(w::drop_info_attr(entry, name)),
    }
}

/// `COLOR_NAMES[int(v) - 1]` for a digit string (Python's negative index); None out of range.
fn colour_name(v: &str) -> Option<&'static str> {
    let k = py::int(v)? - 1;
    let k = if k < 0 { k + COLOR_NAMES.len() as i128 } else { k };
    COLOR_NAMES.get(usize::try_from(k).ok()?).copied()
}

fn first_name(paths: &[String]) -> TkResult<&str> {
    paths.first().map(|p| w::path_name(p)).ok_or_else(|| Error::Unsupported("entry without paths".into()))
}

fn has(ch: &[Change], f: &str) -> bool {
    ch.iter().any(|c| c.0 == f)
}

/// `build_view`'s pass: the entries with the view's genre, colour and hype (the text must have a COLLECTION).
pub fn build_view_pass(t: &str, view: &HashMap<String, ViewEntry>, genre_held: &HashSet<String>,
                       colour_held: &HashSet<String>) -> TkResult<BuildPass> {
    let mut c = [0i64; 9];
    let (mut remembered, mut examples, mut seen) = (vec![], vec![], vec![]);
    let text = w::each_entry(t, |entry| {
        let Some((key, paths)) = loc_key(entry) else { return Ok(entry.to_string()) };
        let Some(r) = paths.iter().find_map(|p| view.get(p)) else { return Ok(entry.to_string()) };
        c[0] += 1;
        let cur = info(entry);
        let mut entry = entry.to_string();
        let mut want: Vec<(&str, String)> = vec![];
        if genre_held.contains(&r.path) {
            c[5] += 1;
            for g in get(&cur, "GENRE").unwrap_or("").split(';') {
                let g = py::strip(g);
                if !g.is_empty() {
                    seen.push(g.to_string());
                }
            }
        } else if let Some(g) = &r.genres_multi {
            seen.extend(g.split(';').map(|x| py::strip(x).to_string()));
            want.push(("GENRE", g.clone()));
        }
        let col = get(&cur, "COLOR").unwrap_or("");
        let yours = if py::isdigit(col) { py::int(col).filter(|i| (1..=7).contains(i)).map(|i| i as i64) } else { None };
        let at = shifted_colour(yours, r.color_position, r.native_color_position).map_err(Error::Unsupported)?;
        if colour_held.contains(&r.path) {
            c[6] += 1;
        } else if let Some(at) = at {
            want.push(("COLOR", at.to_string()));
            c[if Some(at) != yours { 2 } else { 3 }] += 1;
        }
        if let Some(h) = r.hype {
            want.push(("COMMENT", crate::text::with_hype(get(&cur, "COMMENT"), Some(h))));
        }
        if let Some(old2) = get(&cur, "RATING").filter(|o| !o.is_empty() && crate::text::hype_at(o).is_some()) {
            let v = crate::text::with_hype(Some(old2), None);
            entry = set_or_drop(&entry, "RATING", Some(v.as_str()).filter(|v| !v.is_empty()))?;
            c[7] += 1;
        }
        let mut changed: Vec<Change> = vec![];
        for (field, value) in want {
            let before = cur_get(&cur, field);
            if before.as_deref() != Some(value.as_str()) {
                entry = set_or_drop(&entry, field, Some(&value))?;
                changed.push((field.to_string(), before, Some(value)));
            }
        }
        if !changed.is_empty() {
            let before = tk::entry_stamp(&entry);
            let (e, how) = w::stamp_if_unchanged(&entry, &paths)?;
            entry = e;
            if how == "stamped" {
                changed.push(("MODIFIED".into(), before, tk::entry_stamp(&entry)));
            } else if how == "tags_changed" {
                c[8] += 1;
            }
            c[1] += has(&changed, "GENRE") as i64;
            c[4] += has(&changed, "COMMENT") as i64;
            if examples.len() < 12 && (has(&changed, "GENRE") || has(&changed, "COLOR")) {
                let mut bits = vec![];
                for f in ["GENRE", "COLOR"] {
                    let Some((_, a, b)) = changed.iter().find(|x| x.0 == f) else { continue };
                    let (a, b) = (a.as_deref().unwrap_or(""), b.as_deref().unwrap_or(""));
                    let (a, b) = if f == "COLOR" {
                        let n = |v: &str| colour_name(v).ok_or_else(|| Error::Unsupported("colour index".into()));
                        (n(a)?, n(b)?)
                    } else {
                        (a, b)
                    };
                    bits.push(format!("{} → {b}", if a.is_empty() { "(empty)" } else { a }));
                }
                examples.push(format!("{}: {}", first_name(&paths)?, bits.join("; ")));
            }
            remembered.push((key, changed));
        }
        Ok(entry)
    })?
    .ok_or_else(|| Error::Unsupported("no COLLECTION".into()))?;
    Ok(BuildPass { text, remembered, counts: c, examples, genres_seen: seen })
}

/// How `unload`'s messages show a value: a colour number by name (`isdecimal()` and 1-7 only: docs/notes/bugs.md), else the value or "(empty)".
fn show(field: &str, v: Option<&str>) -> String {
    match v {
        Some(v) if field == "COLOR" && !v.is_empty() && v.chars().all(|c| py::decimal(c).is_some())
            && py::int(v).is_some_and(|i| (1..=COLOR_NAMES.len() as i128).contains(&i)) => colour_name(v).unwrap().into(),
        Some(v) if !v.is_empty() => v.into(),
        _ => "(empty)".into(),
    }
}

pub struct UnloadPass {
    pub text: String,
    pub restored: i64,
    pub kept_your_changes: i64,
    pub kept: Vec<String>,
}

/// `unload`'s pass: your values back where the view's are still there (the text must have a COLLECTION).
pub fn unload_pass(t: &str, tracks: &HashMap<String, Vec<Change>>) -> TkResult<UnloadPass> {
    let (mut restored, mut n_kept, mut kept) = (0, 0, vec![]);
    let text = w::each_entry(t, |entry| {
        let Some((key, paths)) = loc_key(entry) else { return Ok(entry.to_string()) };
        let Some(fields) = tracks.get(&key) else { return Ok(entry.to_string()) };
        let cur = info(entry);
        let mut entry = entry.to_string();
        for (field, yours, view) in fields {
            if field == "MODIFIED" {
                if tk::entry_stamp(&entry) == *view {
                    entry = tk::set_entry_stamp(&entry, yours.as_deref())?;
                }
                continue;
            }
            let now = get(&cur, field);
            if now == view.as_deref() {
                entry = set_or_drop(&entry, field, yours.as_deref())?;
                restored += 1;
            } else if now != yours.as_deref() {
                n_kept += 1;
                if kept.len() < 30 {
                    kept.push(format!("{}: {} {} (view had {}, normally {})", first_name(&paths)?,
                                      field.to_lowercase(), show(field, now), show(field, view.as_deref()),
                                      show(field, yours.as_deref())));
                }
            }
        }
        Ok(entry)
    })?
    .ok_or_else(|| Error::Unsupported("no COLLECTION".into()))?;
    Ok(UnloadPass { text, restored, kept_your_changes: n_kept, kept })
}

#[cfg(test)]
mod tests_e2 {
    //! tests/test_tempo_lexicon_rs.py's report_negative_limit_shows_none and test_tempo_unload_colours.py
    //! (docs/RUST-tests.md, 15-7e2), Python's answers written in.
    use super::*;

    #[test]
    fn report_limit_zero_shows_none() {
        // the binary takes a negative --limit as 0 (native.rs tempo_report, webread.rs): Python's [:-2] showed some
        let rows: Vec<Joined> = (0..6).map(|i| Joined {
            path: format!("/m/{i}.mp3"), artist: Some("A".into()), title: Some(format!("T{i}")),
            filename: Some(format!("{i}.mp3")), source_bpm: Some(120.0 + i as f64),
            genre: Some(["House", "Techno"][i % 2].into()), genres_multi: None,
            color_position: Some(2.0 + i as f64 / 3.0), native_color_position: Some(2.5), hype: Some(3 + i as i64),
            native_genre: Some(["House", "Techno"][i % 2].into()), native_genres_multi: None,
            traktor_color: [Some("Red"), Some("Blue"), None][i % 3].map(String::from), native_hype: Some(3 + i as i64),
        }).collect();
        let c = compare(145.0, &rows).unwrap();
        let r = report(&c, 0).unwrap().unwrap();
        assert!(r.genre_flips.is_empty() && r.hardest_turns.is_empty());
        assert_eq!(r.tracks, 6);
        assert_eq!(report(&c, 2).unwrap().unwrap().hardest_turns.len(), 2);
    }

    const NML: &str = concat!(r#"<NML><COLLECTION ENTRIES="1"><ENTRY MODIFIED_DATE="2026/1/1" MODIFIED_TIME="5" TITLE="t">"#,
        r#"<LOCATION DIR="/:m/:" FILE="a.mp3" VOLUME=""></LOCATION><INFO COLOR="{c}" GENRE="Mine"></INFO></ENTRY>"#,
        "</COLLECTION></NML>");

    /// unload's "kept your change" names a colour only for 1-7: "0" was shown as Magenta and "8" raised IndexError
    /// (docs/notes/bugs.md).
    #[test]
    fn kept_colour_shown() {
        for (now, shown) in [("0", "0"), ("8", "8"), ("3", "Yellow"), ("", "(empty)")] {
            let tracks: HashMap<String, Vec<Change>> = [("|/:m/:|a.mp3".to_string(), vec![
                ("COLOR".to_string(), Some("7".to_string()), Some("6".to_string())),
                ("GENRE".to_string(), Some("Yours".to_string()), Some("Mine".to_string()))])].into_iter().collect();
            let p = unload_pass(&NML.replace("{c}", now), &tracks).unwrap();
            assert_eq!((p.restored, p.kept_your_changes), (1, 1), "{now}");
            assert_eq!(p.kept, [format!("a.mp3: color {shown} (view had Violet, normally Magenta)")]);
            assert!(p.text.contains(r#"GENRE="Yours""#) && p.text.contains(&format!(r#"COLOR="{now}""#)));
        }
    }
}
