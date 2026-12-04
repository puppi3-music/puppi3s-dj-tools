//! The analysis pipeline's own arithmetic, as `analysis.py` does it (docs/RUST.md stage 4): the main section of a
//! track, the pooled model outputs, the energy arc and curve, the blended style scores, the DJ genre rules, and the
//! small helpers (BPM folding and rounding, Camelot, times). Plain Rust; numpy's and Python's exact steps are in
//! [`np`].

pub mod groove;
pub mod np;
#[cfg(feature = "core")]
pub mod pipeline;

use np::{mean_f32, median_f32, percentile_f32, py_round, py_round_int};
use std::collections::{HashMap, HashSet};

/// Mean power (dB) of each EffNet window (`window_energy_db`): `n` windows of `win` samples every `hop`; windows past
/// the end are -120, the last ones may be partial. Float64 running sums of squares, the result rounded to float32.
pub fn window_energy_db(x: &[f32], n: usize, hop: usize, win: usize) -> Vec<f32> {
    let mut csum = Vec::with_capacity(x.len() + 1);
    csum.push(0f64);
    let mut acc = 0f64;
    for &v in x {
        let v = v as f64;
        acc += v * v;
        csum.push(acc);
    }
    (0..n)
        .map(|k| {
            let start = k * hop;
            let end = (start + win).min(x.len());
            if end > start {
                (10.0 * ((csum[end] - csum[start]) / (end - start) as f64 + 1e-12).log10()) as f32
            } else {
                -120.0
            }
        })
        .collect()
}

/// The windows in the track's main (loud) part (`main_section_mask`): within `db` of the 90th percentile, or the
/// louder half when that keeps under 30%. Under 8 windows: all. (numpy compares a float32 array with a float64
/// threshold in float32.)
pub fn main_section_mask(energy_db: &[f32], db: f64) -> Vec<bool> {
    let n = energy_db.len();
    if n < 8 {
        return vec![true; n];
    }
    let at_least = |thr: f64| -> Vec<bool> {
        let thr = thr as f32;
        energy_db.iter().map(|&e| e >= thr).collect()
    };
    let mask = at_least(percentile_f32(energy_db, 90.0) - db);
    if share(&mask) < 0.3 {
        return at_least(percentile_f32(energy_db, 50.0));
    }
    mask
}

/// The share of true values (`mask.mean()`).
pub fn share(mask: &[bool]) -> f64 {
    mask.iter().filter(|&&m| m).count() as f64 / mask.len() as f64
}

/// The mean of the chosen rows of a (rows × cols) float32 matrix (`emb[mask].mean(axis=0)`).
pub fn masked_rows_mean(m: &[f32], cols: usize, mask: &[bool]) -> Vec<f32> {
    np::mean_rows_f32(m.chunks_exact(cols).zip(mask).filter(|(_, k)| **k).map(|(r, _)| r), cols)
}

/// The float32 mean of the chosen values (`p[mask].mean()`).
pub fn masked_mean(x: &[f32], mask: &[bool]) -> f32 {
    let kept: Vec<f32> = x.iter().zip(mask).filter(|(_, k)| **k).map(|(v, _)| *v).collect();
    mean_f32(&kept)
}

/// The share of values above `thr` (`(v > 0.5).mean()`).
pub fn share_above(x: &[f32], thr: f32) -> f64 {
    x.iter().filter(|&&v| v > thr).count() as f64 / x.len() as f64
}

/// `energy_arc`'s five values: drop_lift_db, intro_sec, breakdown_share, longest_break_sec, dynamics_db. All None
/// for under 50 sounding values (5 s).
pub const ARC_FEATURES: [&str; 5] = ["drop_lift_db", "intro_sec", "breakdown_share", "longest_break_sec", "dynamics_db"];

/// How the energy moves, from the short-term loudness (10 values a second): see `analysis.energy_arc`. Silence
/// (below -70 LUFS) counts as quiet inside the track; silence after the music is left out.
pub fn energy_arc(short: &[f32]) -> [Option<f64>; 5] {
    let sounding = |v: f32| v.is_finite() && v > -70.0;
    let s: Vec<f32> = short.iter().copied().filter(|&v| sounding(v)).collect();
    if s.len() < 50 {
        return [None; 5];
    }
    let end = short.iter().rposition(|&v| sounding(v)).expect("50 sounding values") + 1;
    let s_all = &short[..end];
    let hop = 0.1;
    let p90 = percentile_f32(&s, 90.0);
    let thr = (p90 - 6.0) as f32; // a float32 array against a float64: compared in float32
    let quiet: Vec<bool> = s_all.iter().map(|&v| !sounding(v) || v < thr).collect();
    let (mut longest, mut i) = (0usize, 0usize);
    while i < quiet.len() {
        if quiet[i] {
            let mut j = i;
            while j < quiet.len() && quiet[j] {
                j += 1;
            }
            if i > 0 && j < quiet.len() {
                longest = longest.max(j - i);
            }
            i = j;
        } else {
            i += 1;
        }
    }
    // one float32 value against a Python float: compared in float64
    let intro = s_all.iter().position(|&v| sounding(v) && v as f64 >= p90 - 3.0).unwrap_or(0);
    [
        Some(py_round(percentile_f32(&s, 95.0) - median_f32(&s) as f64, 2)),
        Some(py_round(intro as f64 * hop, 1)),
        Some(py_round(share(&quiet), 3)),
        Some(py_round(longest as f64 * hop, 1)),
        Some(py_round(p90 - percentile_f32(&s, 10.0), 2)),
    ]
}

/// Python's `fmt_time`: "m:ss", or "h:mm:ss" from an hour, of the seconds rounded to even.
pub fn fmt_time(sec: f64) -> String {
    let sec = py_round_int(sec);
    let (h, rem) = (sec.div_euclid(3600), sec.rem_euclid(3600));
    let (m, s) = (rem.div_euclid(60), rem.rem_euclid(60));
    if h != 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// A coarse short-term loudness curve (`energy_curve`): up to `points` (t, mean LUFS of the sounding values) over
/// numpy's `array_split` of the values.
pub fn energy_curve(short: &[f32], duration: f64, points: usize) -> Vec<(String, Option<f64>)> {
    let n = short.len();
    if n == 0 {
        return vec![];
    }
    let k = points.min(n);
    let (base, extra) = (n / k, n % k);
    let step = duration / k as f64;
    let mut start = 0;
    (0..k)
        .map(|i| {
            let len = base + usize::from(i < extra);
            let c: Vec<f32> = short[start..start + len].iter().copied().filter(|v| v.is_finite() && *v > -70.0).collect();
            start += len;
            let lufs = (!c.is_empty()).then(|| py_round(mean_f32(&c) as f64, 1));
            (fmt_time(i as f64 * step), lufs)
        })
        .collect()
}

/// One model's style scores, in the model's class order.
pub struct Scores<'a> {
    pub classes: &'a [String],
    pub values: &'a [f64],
}

/// EffNet's and MAEST's style scores blended into one list (`label_scores`), in a fixed order: EffNet's classes,
/// then the ones only MAEST has. A shared style gets (1 - w)·EffNet + w·MAEST; a MAEST-only one stands in for EffNet
/// at this track's EffNet/MAEST ratio over the shared styles (summed in EffNet's order, one after another, as Python
/// 3.11's `sum`).
pub fn label_scores(effnet: &Scores, maest: Option<&Scores>, maest_weight: f64) -> Vec<(String, f64)> {
    let e: Vec<(String, f64)> = effnet.classes.iter().cloned().zip(effnet.values.iter().copied()).collect();
    let Some(maest) = maest else { return e };
    let mut m: HashMap<&str, f64> = HashMap::new();
    for (c, v) in maest.classes.iter().zip(maest.values) {
        m.insert(c, *v); // dict(zip(...)): a repeated class keeps its last value
    }
    let (mut e_sum, mut m_sum) = (0f64, 0f64);
    let mut e_seen = HashSet::new();
    for (lab, v) in &e {
        e_seen.insert(lab.as_str());
        if let Some(mv) = m.get(lab.as_str()) {
            e_sum += v;
            m_sum += mv;
        }
    }
    let ratio = if m_sum > 0.0 { e_sum / m_sum } else { 1.0 };
    let w = maest_weight;
    let mut out: Vec<(String, f64)> = e
        .iter()
        .map(|(lab, ev)| match m.get(lab.as_str()) {
            Some(mv) => (lab.clone(), (1.0 - w) * ev + w * mv),
            None => (lab.clone(), *ev),
        })
        .collect();
    let mut m_seen = HashSet::new();
    for c in maest.classes {
        if !e_seen.contains(c.as_str()) && m_seen.insert(c.as_str()) {
            let mv = m[c.as_str()];
            out.push((c.clone(), (1.0 - w) * mv * ratio + w * mv));
        }
    }
    out
}

/// Discogs' "Electronic---Hard Trance" as ("Hard Trance", "Electronic").
pub fn split_style(label: &str) -> (&str, &str) {
    match label.split_once("---") {
        Some((parent, style)) => (style, parent),
        None => (label, ""),
    }
}

/// `top_styles`: the `n` highest scores (ties in the given order), from the second one on only those of at least
/// `min_score`: (style, parent genre, score to 3 places).
pub fn top_styles(scores: &[(String, f64)], n: usize, min_score: f64) -> Vec<(String, String, f64)> {
    let mut sorted: Vec<&(String, f64)> = scores.iter().collect();
    sorted.sort_by(|a, b| desc(a.1, b.1));
    let mut out = Vec::new();
    for (label, score) in sorted.into_iter().take(n) {
        if !out.is_empty() && *score < min_score {
            break;
        }
        let (style, parent) = split_style(label);
        out.push((style.to_owned(), parent.to_owned(), py_round(*score, 3)));
    }
    out
}

/// A total order, high to low, with -0.0 equal to 0.0 (so ties keep their order as in Python). A NaN sorts first
/// here, which is not where CPython's sort puts it: callers with NaN scores run Python's code (`has_nan`); this
/// only keeps the sort from panicking (Rust's sort may panic on an order that isn't total, docs/notes/bugs.md).
pub fn desc(a: f64, b: f64) -> std::cmp::Ordering {
    let z = |v: f64| if v == 0.0 { 0.0 } else { v };
    z(b).total_cmp(&z(a))
}

/// Whether a score is NaN (top_styles and dj_genre then run in Python).
pub fn has_nan(scores: &[(String, f64)]) -> bool {
    scores.iter().any(|s| s.1.is_nan())
}

/// One DJ genre rule of dj_genres.json: its groups of Discogs styles (one of each group is needed) and BPM range.
#[derive(Clone, Debug)]
pub struct Rule {
    pub name: String,
    pub needs: Vec<Vec<String>>,
    pub bpm: (f64, f64),
}

pub const BPM_MARGIN: f64 = 3.0;

/// 1.0 inside [lo, hi], falling linearly to 0.6 at `BPM_MARGIN` outside (`bpm_fit`); no BPM (or 0) fits.
pub fn bpm_fit(bpm: Option<f64>, lo: f64, hi: f64) -> f64 {
    let Some(bpm) = bpm.filter(|b| *b != 0.0) else { return 1.0 };
    if lo <= bpm && bpm <= hi {
        return 1.0;
    }
    let off = if bpm < lo { lo - bpm } else { bpm - hi };
    1.0 - 0.4 * (1.0f64).min(off / BPM_MARGIN)
}

/// A DJ genre with its score (3 places), and whether the BPM is outside its usual range.
#[derive(Clone, Debug, PartialEq)]
pub struct Genre {
    pub genre: String,
    pub score: f64,
    pub bpm_outside: bool,
}

/// `dj_genre`: each rule scores the weakest of its groups' strongest styles (×1.35 when different styles fill the
/// groups), times its BPM fit; the best `top` of at least 0.05 and a quarter of the best.
pub fn dj_genre(scores: &[(String, f64)], bpm: Option<f64>, rules: &[Rule], top: usize) -> Vec<Genre> {
    let score_of: HashMap<&str, f64> = scores
        .iter()
        .filter(|(c, _)| c.starts_with("Electronic---"))
        .map(|(c, v)| (split_style(c).0, *v))
        .collect();
    let get = |s: &str| score_of.get(s).copied().unwrap_or(0.0);
    let mut out: Vec<(f64, &str, f64)> = Vec::new();
    for rule in rules {
        let groups: Vec<&Vec<String>> = rule.needs.iter().filter(|g| !g.is_empty()).collect();
        if groups.is_empty() {
            continue;
        }
        // Python's max(): the first of the highest
        let best: Vec<&str> = groups
            .iter()
            .map(|g| g.iter().fold(None, |acc: Option<&str>, s| match acc {
                Some(a) if get(s) <= get(a) => Some(a),
                _ => Some(s.as_str()),
            }).expect("a non-empty group"))
            .collect();
        let mut score = best.iter().map(|s| get(s)).fold(f64::INFINITY, |a, b| if b < a { b } else { a });
        if best.iter().collect::<HashSet<_>>().len() > 1 {
            score *= 1.35;
        }
        let fit = bpm_fit(bpm, rule.bpm.0, rule.bpm.1);
        out.push((score * fit, &rule.name, fit));
    }
    // sort(reverse=True) of (score, name, fit) tuples
    out.sort_by(|a, b| {
        desc(a.0, b.0).then_with(|| b.1.cmp(a.1)).then_with(|| desc(a.2, b.2))
    });
    let best = out.first().map_or(0.0, |o| o.0);
    out.iter()
        .take(top)
        .filter(|(s, _, _)| *s >= 0.05 && *s >= best * 0.25)
        .map(|(s, n, fit)| Genre { genre: (*n).to_owned(), score: py_round(*s, 3), bpm_outside: *fit < 0.85 })
        .collect()
}

/// `fold_bpm`: doubled or halved into [lo, hi); a BPM that isn't finite left as it is (infinity looped forever).
pub fn fold_bpm(mut bpm: f64, lo: f64, hi: f64) -> f64 {
    if bpm <= 0.0 || !bpm.is_finite() {
        return bpm;
    }
    while bpm < lo {
        bpm *= 2.0;
    }
    while bpm >= hi {
        bpm /= 2.0;
    }
    bpm
}

/// `round_bpm`: halves up, as SQLite's ROUND; None for no BPM (or 0).
pub fn round_bpm(bpm: Option<f64>) -> Option<i64> {
    bpm.filter(|b| *b != 0.0).map(|b| (b + 0.5).floor() as i64)
}

/// `camelot`: "8A" for A minor, "8B" for C major; None for a key name it doesn't know.
pub fn camelot(key: &str, scale: &str) -> Option<String> {
    let pc = match key {
        "C" | "B#" => 0, "C#" | "Db" => 1, "D" => 2, "D#" | "Eb" => 3, "E" | "Fb" => 4, "F" | "E#" => 5,
        "F#" | "Gb" => 6, "G" => 7, "G#" | "Ab" => 8, "A" => 9, "A#" | "Bb" => 10, "B" | "Cb" => 11,
        _ => return None,
    };
    const MINOR: [u8; 12] = [5, 12, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10];
    const MAJOR: [u8; 12] = [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1];
    Some(if scale == "minor" { format!("{}A", MINOR[pc]) } else { format!("{}B", MAJOR[pc]) })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// tests/test_groove_rust.py's nan_score_does_not_panic: a NaN score made the sorts panic; `desc` is total, so
    /// they don't (the binary's callers then refuse the NaN by `has_nan`, as CPython's NaN order isn't reproduced).
    #[test]
    fn nan_score_does_not_panic() {
        let mut scores: Vec<(String, f64)> = [("Psy-Trance", 0.56), ("Techno", 0.2), ("Hard Trance", 0.15), ("House", 0.05)]
            .iter().map(|(s, v)| (format!("Electronic---{s}"), *v)).collect();
        scores.push(("Electronic---Trance".into(), f64::NAN));
        assert!(has_nan(&scores) && top_styles(&scores, 5, 0.05).len() == 5);
        let rule = |n: &str, s: &[&str]| Rule { name: n.into(), needs: vec![s.iter().map(|x| x.to_string()).collect()], bpm: (130.0, 150.0) };
        let rules = [rule("Trance", &["Trance"]), rule("Psytrance", &["Psy-Trance"]), rule("Techno", &["Techno", "Trance"])];
        dj_genre(&scores, Some(140.0), &rules, 3);
        dj_genre(&scores, Some(f64::NAN), &rules, 3);
    }

    #[test]
    fn helpers() {
        assert_eq!(fmt_time(59.5), "1:00");
        assert_eq!(fmt_time(3725.0), "1:02:05");
        assert_eq!(fmt_time(0.5), "0:00");
        assert_eq!(camelot("A", "minor").as_deref(), Some("8A"));
        assert_eq!(camelot("C", "major").as_deref(), Some("8B"));
        assert_eq!(camelot("Gb", "minor").as_deref(), Some("11A"));
        assert_eq!(camelot("H", "major"), None);
        assert_eq!(round_bpm(Some(127.5)), Some(128));
        assert_eq!(round_bpm(Some(0.0)), None);
        assert_eq!(fold_bpm(60.0, 85.0, 220.0), 120.0);
        assert_eq!(fold_bpm(240.0, 85.0, 220.0), 120.0);
        assert_eq!(split_style("Electronic---Hard Trance"), ("Hard Trance", "Electronic"));
        assert_eq!(bpm_fit(Some(131.5), 120.0, 130.0), 0.8);
    }

    #[test]
    fn curve_splits_like_numpy() {
        // np.array_split(range(10), 4) -> 3, 3, 2, 2
        let short: Vec<f32> = (0..10).map(|i| -10.0 - i as f32).collect();
        let c = energy_curve(&short, 10.0, 4);
        assert_eq!(c.iter().map(|(_, l)| l.unwrap()).collect::<Vec<_>>(), vec![-11.0, -14.0, -16.5, -18.5]);
        assert_eq!(c[1].0, "0:02");
    }
}
