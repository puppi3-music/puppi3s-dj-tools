//! keys.py's pure parts (docs/RUST.md stage 13-6): `index_of`, `relation`, `compare`, `report`, `report_text`.
//! The CNN backfill (worker processes, audio) is crates/app's (stage 14-3a-1: native.rs keys, media.rs, workers.rs).

use crate::pathpy as pp;
use crate::py;
use crate::tempo::py_round;
use crate::traktor::{Error, Result};
use store::pyjson::Json;
use store::{Sql, Value};

pub const WEIGHTS: [(&str, f64); 5] = [("same", 1.0), ("fifth", 0.5), ("relative", 0.3), ("parallel", 0.2), ("other", 0.0)];
const MINOR: [u8; 12] = [5, 12, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10]; // analysis.CAMELOT_MINOR by pitch class
const MAJOR: [u8; 12] = [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1];

/// `index_of(camelot)`: 0-11 = 1A-12A, 12-23 = 1B-12B; None for anything else (fixed: "xA" raised, "13A" was 1B).
pub fn index_of(camelot: Option<&str>) -> Option<usize> {
    let c = camelot?;
    let last = c.chars().next_back()?;
    if last != 'A' && last != 'B' {
        return None;
    }
    let num = &c[..c.len() - 1];
    if num.is_empty() || !num.chars().all(|ch| py::decimal(ch).is_some()) {
        return None;
    }
    let n = py::int(num)?;
    if !(1..=12).contains(&n) {
        return None;
    }
    Some(n as usize - 1 + if last == 'A' { 0 } else { 12 })
}

/// `_tonic(index)`: (pitch class, minor).
fn tonic(i: usize) -> (usize, bool) {
    let t = if i < 12 { &MINOR } else { &MAJOR };
    let n = (i % 12 + 1) as u8;
    (t.iter().position(|&x| x == n).expect("1-12 is in the table"), i < 12)
}

pub fn relation(est: usize, r: usize) -> &'static str {
    if est == r {
        return "same";
    }
    let d = (est as i64 - r as i64).rem_euclid(12);
    if (est < 12) == (r < 12) && (d == 1 || d == 11) {
        return "fifth";
    }
    if est % 12 == r % 12 {
        return "relative";
    }
    if tonic(est).0 == tonic(r).0 {
        return "parallel";
    }
    "other"
}

/// `compare(pairs)`.
pub fn compare(pairs: &[(usize, usize)]) -> Json {
    let n = pairs.len();
    if n == 0 {
        return Json::Object(vec![("tracks".into(), Json::Int(0))]);
    }
    let mut c: Vec<(&str, usize)> = vec![]; // Counter: first-seen order (the weighted sum adds in it)
    for &(e, r) in pairs {
        let k = relation(e, r);
        match c.iter_mut().find(|x| x.0 == k) {
            Some(x) => x.1 += 1,
            None => c.push((k, 1)),
        }
    }
    let w = |k: &str| WEIGHTS.iter().find(|x| x.0 == k).unwrap().1;
    let sum = c.iter().fold(0.0, |s, &(k, v)| s + w(k) * v as f64);
    let mut out = vec![("tracks".into(), Json::Int(n as i64)),
                       ("weighted".into(), Json::Float(py_round(100.0 * sum / n as f64, 1)))];
    for (k, _) in WEIGHTS {
        let v = c.iter().find(|x| x.0 == k).map_or(0, |x| x.1);
        out.push((k.into(), Json::Float(py_round((100 * v) as f64 / n as f64, 1))));
    }
    Json::Object(out)
}

fn text(v: &Value) -> Result<Option<String>> {
    match v {
        Value::Null => Ok(None),
        Value::Text(s) => Ok(Some(s.clone())),
        _ => Err(Error::Unsupported("a key that isn't text".into())),
    }
}

fn opt(s: &Option<String>) -> Json {
    s.clone().map_or(Json::Null, Json::Str)
}

/// `report(con, show)`.
pub fn report(sql: &mut dyn Sql, show: usize) -> Result<Json> {
    struct R { path: String, cam: Option<String>, tk: Option<String>, cnn: Option<String>, conf: f64 }
    let mut rows = vec![];
    for r in sql.query("SELECT path, camelot, traktor_camelot, cnn_camelot, cnn_confidence FROM tracks \
                        WHERE cnn_camelot IS NOT NULL ORDER BY path", &[]).map_err(Error::Raised)? {
        let conf = match r[4] {
            Value::Real(x) => x,
            _ => return Err(Error::Unsupported("a confidence that isn't a float".into())),
        };
        let path = text(&r[0])?.ok_or_else(|| Error::Unsupported("no path".into()))?;
        rows.push(R { path, cam: text(&r[1])?, tk: text(&r[2])?, cnn: text(&r[3])?, conf });
    }
    let idx = |s: &Option<String>| index_of(s.as_deref());
    let tk: Vec<&R> = rows.iter().filter(|r| idx(&r.tk).is_some()).collect();
    let ess: Vec<_> = tk.iter().filter_map(|r| Some((idx(&r.cam)?, idx(&r.tk)?))).collect();
    // cnn_camelot without a valid index: Python's compare got None and raised; such pairs are left out now
    let cnn: Vec<_> = tk.iter().filter_map(|r| Some((idx(&r.cnn)?, idx(&r.tk)?))).collect();
    let ce: Vec<_> = rows.iter().filter_map(|r| Some((idx(&r.cnn)?, idx(&r.cam)?))).collect();
    let mut least: Vec<&R> = rows.iter().collect();
    least.sort_by(|a, b| a.conf.partial_cmp(&b.conf).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.path.cmp(&b.path)));
    if rows.iter().any(|r| r.conf.is_nan()) {
        return Err(Error::Unsupported("NaN confidence".into()));
    }
    let mut lc = vec![];
    for r in least.into_iter().take(show) {
        lc.push(Json::Object(vec![
            ("track".into(), Json::Str(pp::name(&r.path, pp::WIN)?)), ("cnn".into(), opt(&r.cnn)),
            ("cnn_confidence".into(), Json::Float(r.conf)), ("essentia".into(), opt(&r.cam)), ("traktor".into(), opt(&r.tk)),
        ]));
    }
    Ok(Json::Object(vec![
        ("tracks_with_cnn_key".into(), Json::Int(rows.len() as i64)),
        ("against_traktor".into(), Json::Object(vec![("essentia".into(), compare(&ess)), ("cnn".into(), compare(&cnn))])),
        ("cnn_against_essentia".into(), compare(&ce)),
        ("least_confident".into(), Json::List(lc)),
    ]))
}

fn get<'a>(j: &'a Json, k: &str) -> Option<&'a Json> {
    match j {
        Json::Object(v) => v.iter().rev().find(|x| x.0 == k).map(|x| &x.1),
        _ => None,
    }
}

fn num(j: Option<&Json>) -> Result<f64> {
    match j {
        Some(Json::Float(x)) => Ok(*x),
        Some(Json::Int(x)) => Ok(*x as f64),
        _ => Err(Error::Unsupported("not a number".into())),
    }
}

fn s<'a>(j: Option<&'a Json>) -> Result<&'a str> {
    match j {
        Some(Json::Str(x)) => Ok(x),
        _ => Err(Error::Unsupported("not a str".into())),
    }
}

/// `f"{x:w.pf}"`, left-padded with spaces.
fn f(x: f64, w: usize, p: usize) -> String {
    format!("{x:>w$.p$}")
}

fn pad(t: &str, w: usize, right: bool) -> String {
    let n = t.chars().count();
    let sp = " ".repeat(w.saturating_sub(n));
    if right { format!("{sp}{t}") } else { format!("{t}{sp}") }
}

/// `report_text(out)`.
pub fn report_text(out: &Json) -> Result<String> {
    let line = |name: &str, c: Option<&Json>| -> Result<String> {
        let c = c.ok_or_else(|| Error::Unsupported("missing".into()))?;
        if !get(c, "tracks").is_some_and(Json::truthy) {
            return Ok(format!("  {} -", pad(name, 24, false)));
        }
        let tracks = match get(c, "tracks") {
            Some(Json::Int(t)) => t.to_string(),
            _ => return Err(Error::Unsupported("tracks".into())),
        };
        Ok(format!("  {} {}% same  {} MIREX   fifth {}  relative {}  parallel {}  other {}  ({tracks} tracks)",
                   pad(name, 24, false), f(num(get(c, "same"))?, 5, 1), f(num(get(c, "weighted"))?, 5, 1),
                   f(num(get(c, "fifth"))?, 0, 1), f(num(get(c, "relative"))?, 0, 1),
                   f(num(get(c, "parallel"))?, 0, 1), f(num(get(c, "other"))?, 0, 1)))
    };
    let at = get(out, "against_traktor").ok_or_else(|| Error::Unsupported("against_traktor".into()))?;
    let n = match get(out, "tracks_with_cnn_key") {
        Some(Json::Int(t)) => *t,
        _ => return Err(Error::Unsupported("count".into())),
    };
    let mut lines = vec![format!("Tracks with a CNN key: {n}"), String::new(), "Against Traktor's key (not ground truth):".into(),
                         line("Essentia (edma)", get(at, "essentia"))?, line("CNN", get(at, "cnn"))?, String::new(),
                         "CNN against Essentia:".into(), line("CNN vs Essentia", get(out, "cnn_against_essentia"))?];
    let Some(Json::List(lc)) = get(out, "least_confident") else { return Err(Error::Unsupported("least".into())) };
    if !lc.is_empty() {
        lines.push(String::new());
        lines.push("Least confident CNN keys:".into());
        lines.push(format!("  {} {:>4} {:>5} {:>8} {:>7}", pad("track", 48, false), "CNN", "conf", "Essentia", "Traktor"));
        for d in lc {
            let track: String = s(get(d, "track"))?.chars().take(48).collect();
            let or = |k: &str| -> Result<String> {
                match get(d, k) {
                    Some(Json::Str(x)) if !x.is_empty() => Ok(x.clone()),
                    Some(Json::Str(_)) | Some(Json::Null) => Ok("-".into()),
                    _ => Err(Error::Unsupported(k.into())),
                }
            };
            lines.push(format!("  {} {} {} {} {}", pad(&track, 48, false), pad(s(get(d, "cnn"))?, 4, true),
                               f(num(get(d, "cnn_confidence"))?, 5, 2), pad(&or("essentia")?, 8, true), pad(&or("traktor")?, 7, true)));
        }
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsql::Mem;

    fn get<'a>(j: &'a Json, path: &[&str]) -> &'a Json {
        path.iter().fold(j, |j, k| match j {
            Json::Object(o) => &o.iter().find(|x| x.0 == *k).unwrap().1,
            _ => panic!("{k}"),
        })
    }

    /// test_edits_rust.py's odd_camelot_is_no_key: int("x") raised in the keys report, "13A" came out as 1B.
    #[test]
    fn odd_camelot_is_no_key() {
        for c in ["xA", "A", "13A", "0B", "²A", "-1A"] {
            assert_eq!(index_of(Some(c)), None, "{c}");
        }
        assert_eq!((index_of(Some("1A")), index_of(Some("12B"))), (Some(0), Some(23)));
    }

    fn con(rows: &[(&str, &str, f64)]) -> Mem {
        let mut m = Mem::new("CREATE TABLE tracks (path, camelot, traktor_camelot, cnn_camelot, cnn_confidence)");
        for (p, cnn, conf) in rows {
            m.execute("INSERT INTO tracks VALUES (?, '8A', '8A', ?, ?)",
                      &[Value::Text(p.to_string()), Value::Text(cnn.to_string()), Value::Real(*conf)]).unwrap();
        }
        m
    }

    /// test_edits_rust.py's report_skips_odd_cnn_key: an odd CNN key raised TypeError in compare.
    #[test]
    fn report_skips_odd_cnn_key() {
        let out = report(&mut con(&[("/a.flac", "xA", 0.5), ("/b.flac", "8A", 0.9)]), 10).unwrap();
        assert_eq!(get(&out, &["against_traktor", "cnn", "tracks"]), &Json::Int(1));
        assert_eq!(get(&out, &["cnn_against_essentia", "same"]), &Json::Float(100.0));
    }

    /// test_edits_rust.py's report_negative_show_lists_none: `keys --show -2` is `show.max(0)` in native.rs (the
    /// Rust hook raised OverflowError; Python's slice hid the last two).
    #[test]
    fn report_shows_the_least_confident() {
        let rows: Vec<(String, &str, f64)> = (1..5).map(|c| (format!("/{c}.flac"), "8A", c as f64 / 10.0)).collect();
        let rows: Vec<(&str, &str, f64)> = rows.iter().map(|r| (r.0.as_str(), r.1, r.2)).collect();
        assert_eq!(get(&report(&mut con(&rows), 0).unwrap(), &["least_confident"]), &Json::List(vec![]));
        let Json::List(three) = get(&report(&mut con(&rows), 3).unwrap(), &["least_confident"]).clone() else { panic!() };
        assert_eq!(three.iter().map(|t| get(t, &["track"]).clone()).collect::<Vec<_>>(),
                   ["1.flac", "2.flac", "3.flac"].map(|s| Json::Str(s.into())));
    }
}
