//! hype.py's score (docs/RUST.md stage 14-2): hype 1-10 for every scanned track, ranked within the collection.
//! Half "rave sound" (style activations from the cache), half energy (loudness and three moods), each part ranked
//! with scipy's rankdata (average ties), then the sum ranked again. Unsupported wherever Python would raise
//! something other than its SystemExit, or read the numbers differently.

use crate::colledit;
use crate::py;
use crate::traktor::{Error, Result};
use std::collections::{HashMap, HashSet};
use store::{Sql, Value};

pub const RAVE: [&str; 5] = ["Trance", "Hard Trance", "Hands Up", "Hardstyle", "Tech Trance"];
pub const DEEP: [&str; 4] = ["Deep Techno", "Tech House", "Deep House", "Downtempo"];
pub const TOO_FEW: &str = "Need at least 20 scanned tracks: uv run dj-track-analyzer scan --traktor";

fn unsup<T>(m: &str) -> Result<T> {
    Err(Error::Unsupported(m.into()))
}

fn q(sql: &mut dyn Sql, s: &str, p: &[Value]) -> Result<Vec<Vec<Value>>> {
    sql.query(s, p).map_err(Error::Raised)
}

fn x(sql: &mut dyn Sql, s: &str, p: &[Value]) -> Result<()> {
    sql.execute(s, p).map_err(Error::Raised)
}

fn num(v: &Value) -> Result<f64> {
    match v {
        Value::Real(f) => Ok(*f),
        Value::Int(i) => Ok(*i as f64),
        _ => unsup("a number that isn't a number"),
    }
}

/// `rankdata(v)`: ranks from 1, ties get their average.
pub fn rankdata(v: &[f64]) -> Vec<f64> {
    let mut idx: Vec<usize> = (0..v.len()).collect();
    idx.sort_by(|a, b| v[*a].partial_cmp(&v[*b]).unwrap());
    let mut out = vec![0.0; v.len()];
    let mut i = 0;
    while i < idx.len() {
        let mut j = i + 1;
        while j < idx.len() && v[idx[j]] == v[idx[i]] {
            j += 1;
        }
        let r = 0.5 * ((i + 1) as f64 + j as f64);
        for &k in &idx[i..j] {
            out[k] = r;
        }
        i = j;
    }
    out
}

fn rank(v: &[f64]) -> Vec<f64> {
    let n = v.len() as f64;
    rankdata(v).into_iter().map(|r| r / n - 0.5).collect()
}

/// The score from the six columns (rave sum, deep sum, lufs, party, aggressive, relaxed) per track.
pub fn score(vals: &[[f64; 6]]) -> Result<Vec<i64>> {
    if vals.iter().flatten().any(|v| !v.is_finite()) {
        return unsup("a NaN or infinite value (scipy's ranks)");
    }
    let col = |c: usize| rank(&vals.iter().map(|r| r[c]).collect::<Vec<_>>());
    let r: Vec<Vec<f64>> = (0..6).map(col).collect();
    let n = vals.len();
    let total: Vec<f64> = (0..n).map(|i| {
        let rave = (r[0][i] - r[1][i]) / 2.0;
        let energy = (r[2][i] + r[3][i] + r[4][i] - r[5][i]) / 4.0;
        rave + energy
    }).collect();
    Ok(rankdata(&total).into_iter().map(|p| ((p / n as f64 * 10.0).ceil() as i64).clamp(1, 10)).collect())
}

/// `acts[idx].sum()` on float32: numpy's loop from 0 for so few values.
fn sum32(acts: &[f32], idx: &[usize]) -> f64 {
    let mut s = 0f32;
    for &i in idx {
        s += acts[i];
    }
    s as f64
}

/// What compute needs from outside: the style labels and the cache.
pub trait HypeHooks {
    /// analysis.style_classes().
    fn classes(&mut self) -> Result<Vec<String>>;
    /// The style activations analysis.cache_get gives, None for no hit.
    fn acts(&mut self, path: &str) -> Result<Option<Vec<f32>>>;
    fn log(&mut self, m: &str);
}

fn too_few<T>() -> Result<T> {
    Err(Error::Py(format!("SystemExit: {TOO_FEW}")))
}

/// compute(con): {path: hype} in Python's dict order, saved in the `hype` column; hand values win.
pub fn compute(sql: &mut dyn Sql, h: &mut dyn HypeHooks, native_db: &str) -> Result<Vec<(String, i64)>> {
    let rows = q(sql, "SELECT path, lufs, mood_party, mood_aggressive, mood_relaxed FROM tracks WHERE type='track' \
        AND (error IS NULL OR error LIKE 'tags:%') AND lufs IS NOT NULL AND mood_party IS NOT NULL \
        AND mood_aggressive IS NOT NULL AND mood_relaxed IS NOT NULL", &[])?;
    if rows.len() < 20 {
        return too_few();
    }
    let names: Vec<String> = h.classes()?.iter().map(|c| c.split_once("---").map_or(c.as_str(), |(_, s)| s).to_string()).collect();
    let at = |s: &str| names.iter().position(|n| n == s).map_or_else(|| unsup("a style the labels miss"), Ok);
    let rave_i = RAVE.iter().map(|s| at(s)).collect::<Result<Vec<_>>>()?;
    let deep_i = DEEP.iter().map(|s| at(s)).collect::<Result<Vec<_>>>()?;
    let (mut paths, mut vals) = (vec![], vec![]);
    for r in &rows {
        let Value::Text(p) = &r[0] else { return unsup("a path that isn't text") };
        let Some(acts) = h.acts(p)? else { continue };
        if rave_i.iter().chain(&deep_i).any(|&i| i >= acts.len()) {
            return unsup("style activations shorter than the labels");
        }
        vals.push([sum32(&acts, &rave_i), sum32(&acts, &deep_i), num(&r[1])?, num(&r[2])?, num(&r[3])?, num(&r[4])?]);
        paths.push(p.clone());
    }
    if paths.len() < 20 {
        return too_few();
    }
    let scores = score(&vals)?;
    // the dict: a path twice keeps its first place and its last score
    let mut hype: Vec<(String, i64)> = vec![];
    let mut pos: HashMap<String, usize> = HashMap::new();
    let mut put = |hype: &mut Vec<(String, i64)>, p: &str, v: i64| match pos.get(p) {
        Some(&i) => hype[i].1 = v,
        None => {
            pos.insert(p.to_string(), hype.len());
            hype.push((p.to_string(), v));
        }
    };
    for (p, s) in paths.iter().zip(scores) {
        put(&mut hype, p, s);
    }
    // the manual overrides are read before writing: a value Python can't take hands off with nothing written
    let native = colledit::is_native(sql, native_db)?;
    let mut manual = vec![];
    if native {
        let known: HashSet<String> = q(sql, "SELECT path FROM tracks", &[])?.into_iter()
            .filter_map(|r| match &r[0] { Value::Text(p) => Some(p.clone()), _ => None }).collect();
        for r in colledit::manual_rows(sql)? {
            if r[1] != Value::Text("hype".into()) {
                continue;
            }
            let Value::Text(p) = &r[0] else { return unsup("a manual path that isn't text") };
            let v = match &r[2] {
                Value::Text(s) => py::int(s).filter(|v| v.abs() < 1 << 62).map_or_else(|| unsup("a hand hype int() refuses"), |v| Ok(v as i64))?,
                Value::Int(i) => *i,
                _ => return unsup("a hand hype that isn't text"),
            };
            if known.contains(p) {
                manual.push((p.clone(), v));
            }
        }
    }
    x(sql, "UPDATE tracks SET hype = NULL", &[])?;
    for (p, v) in &hype {
        x(sql, "UPDATE tracks SET hype=? WHERE path=?", &[Value::Int(*v), Value::Text(p.clone())])?;
    }
    sql.commit().map_err(Error::Raised)?;
    colledit::apply_manual(sql, native_db)?;
    for (p, v) in manual {
        put(&mut hype, &p, v);
    }
    h.log(&format!("Hype scored for {} tracks", hype.len()));
    Ok(hype)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_average_ties() {
        assert_eq!(rankdata(&[3.0, 1.0, 3.0, 2.0]), vec![3.5, 1.0, 3.5, 2.0]);
        assert_eq!(rankdata(&[]), Vec::<f64>::new());
    }

    #[test]
    fn scores_one_to_ten() {
        let vals: Vec<[f64; 6]> = (0..20).map(|i| { let f = i as f64; [f, -f, f, f, f, -f] }).collect();
        let s = score(&vals).unwrap();
        assert_eq!(s[0], 1);
        assert_eq!(s[19], 10);
        assert_eq!(s[10], 6);
        assert!(score(&[[f64::NAN; 6]]).is_err());
    }
}

#[cfg(test)]
mod tests_e2 {
    //! tests/test_traktor_write.py's hype_hand_value_for_a_gone_track (docs/RUST-tests.md, 15-7e2).
    use super::*;
    use crate::testsql::Mem;

    struct H(Vec<String>);

    impl HypeHooks for H {
        fn classes(&mut self) -> Result<Vec<String>> {
            Ok(self.0.clone())
        }
        fn acts(&mut self, path: &str) -> Result<Option<Vec<f32>>> {
            let stem: f32 = path.trim_start_matches("/m/").trim_end_matches(".mp3").parse().unwrap();
            Ok(Some(vec![stem / 25.0; self.0.len()]))
        }
        fn log(&mut self, _: &str) {}
    }

    /// A hand hype left for a path no longer in the library is skipped (Python's find raised KeyError on it).
    #[test]
    fn hand_value_for_a_gone_track() {
        let d = std::env::temp_dir().join(format!("djta-hype-gone-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let db = d.join("collection.db");
        let mut con = Mem(rusqlite::Connection::open(&db).unwrap());
        con.0.execute_batch("CREATE TABLE tracks (path TEXT PRIMARY KEY, type TEXT, error TEXT, filename TEXT, lufs REAL, \
                             mood_party REAL, mood_aggressive REAL, mood_relaxed REAL, hype INTEGER)").unwrap();
        for i in 0..25 {
            let f = i as f64;
            con.0.execute("INSERT INTO tracks (path, type, filename, lufs, mood_party, mood_aggressive, mood_relaxed) \
                           VALUES (?, 'track', ?, ?, ?, ?, ?)",
                          rusqlite::params![format!("/m/{i}.mp3"), format!("{i}.mp3"), -10.0 + f / 10.0, f / 25.0, f / 50.0, 1.0 - f / 25.0]).unwrap();
        }
        colledit::manual_rows(&mut con).unwrap(); // makes the table
        con.0.execute_batch("INSERT INTO manual (path, field, value, was) VALUES ('/m/0.mp3', 'hype', '9', '[null]'), \
                             ('/gone.mp3', 'hype', '3', '[null]')").unwrap();
        let names = RAVE.iter().chain(&DEEP).map(|n| format!("Electronic---{n}")).collect();
        let hype = compute(&mut con, &mut H(names), db.to_str().unwrap()).unwrap();
        assert_eq!(hype.len(), 25);
        assert_eq!(hype.iter().find(|x| x.0 == "/m/0.mp3").unwrap().1, 9);
        assert!(!hype.iter().any(|x| x.0 == "/gone.mp3"));
        let stored: i64 = con.0.query_row("SELECT hype FROM tracks WHERE path='/m/0.mp3'", [], |r| r.get(0)).unwrap();
        assert_eq!(stored, 9);
        drop(con);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
