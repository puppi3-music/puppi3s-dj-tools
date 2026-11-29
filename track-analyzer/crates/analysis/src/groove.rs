//! groove_genre's mix side (docs/RUST.md stage 12b-3): `summarize` (with `_tempo_sections` and `find_breakdowns`),
//! `genre_evidence` (`_range_fit`, `_ramp`, the GENRES table, ALIASES) and `why`, step for step as numpy, scipy and
//! Python run them. One value differs in the last bits: `gallop_profile`'s 48-point FFT (pocketfft's rounding is
//! not reproduced; a direct DFT with exact twiddles, within 1e-12, the same after `_rounded`'s 3 places).

use crate::split_style;

pub const SR: f64 = 22050.0;

/// One analyze_window result, as summarize reads it.
#[derive(Debug, Clone)]
pub struct Win {
    pub bpm: f64,
    pub kick_contrast: f64,
    pub kick_level: f64,
    pub kick_ms: f64,
    pub rumble: f64,
    pub gallop: f64,
    pub bass_swell: f64,
    pub hat_offbeat: f64,
    pub hat_16ths: f64,
    pub pump: f64,
    pub chord_change: f64,
    pub chroma_dist: f64,
    /// `w["minor"]` as a number (True = 1.0).
    pub minor: f64,
    pub melodic_ratio: f64,
    pub bass: Vec<f64>,
    pub t: f64,
}

/// A summary value, in the order Python builds the dict.
#[derive(Debug, Clone, PartialEq)]
pub enum V {
    F(f64),
    I(i64),
    None,
    List(Vec<f64>),
    /// tempo sections: (start, end, bpm)
    Sections(Vec<(f64, f64, f64)>),
}

// ---- numpy's arithmetic ----------------------------------------------------------------------------------------

const BUFSIZE: usize = 8192;

fn pairwise(a: &[f64]) -> f64 {
    let n = a.len();
    if n < 8 {
        let mut r = 0.0;
        for &v in a {
            r += v;
        }
        r
    } else if n <= 128 {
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
    } else {
        let mut n2 = n / 2;
        n2 -= n2 % 8;
        pairwise(&a[..n2]) + pairwise(&a[n2..])
    }
}

/// `np.add.reduce` of a 1-D float64 array.
pub fn sum(a: &[f64]) -> f64 {
    let mut chunks = a.chunks(BUFSIZE);
    let mut res = chunks.next().map_or(0.0, pairwise);
    for c in chunks {
        res += pairwise(c);
    }
    res
}

pub fn mean(a: &[f64]) -> f64 {
    sum(a) / a.len() as f64
}

/// `np.median` of float64 values (NaN if one is NaN).
pub fn median(v: &[f64]) -> f64 {
    if v.is_empty() || v.iter().any(|x| x.is_nan()) {
        return f64::NAN;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let n = s.len();
    if n % 2 == 1 { s[n / 2] } else { mean(&s[n / 2 - 1..n / 2 + 1]) }
}

/// `np.percentile(v, q)`, numpy's "linear" method.
pub fn percentile(v: &[f64], q: f64) -> f64 {
    if v.is_empty() || v.iter().any(|x| x.is_nan()) {
        return f64::NAN;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let n = s.len();
    let qq = q / 100.0;
    let vi = (n as f64 * qq + (1.0 + qq * (1.0 - 1.0 - 1.0))) - 1.0;
    let prev = vi.floor();
    let (i, j) = if vi >= (n - 1) as f64 { (n - 1, n - 1) } else if vi < 0.0 { (0, 0) } else { (prev as usize, prev as usize + 1) };
    let g = vi - prev;
    let (a, b) = (s[i], s[j]);
    let d = b - a;
    if g >= 0.5 { b - d * (1.0 - g) } else { a + d * g }
}

/// Python's round(x, nd).
pub fn py_round(x: f64, nd: usize) -> f64 {
    crate::np::py_round(x, nd)
}

/// `format(x, ".{p}f")`.
pub fn fmt_f(x: f64, p: usize) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return (if x > 0.0 { "inf" } else { "-inf" }).into();
    }
    format!("{x:.p$}")
}

/// `format(x, ".0%")`.
fn pct(x: f64) -> String {
    fmt_f(x * 100.0, 0) + "%"
}

/// Python's max(a, b): a unless b > a.
fn pmax(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}

/// CPython 3.11's list.sort by a key under `<` (count_run, then binary insertion; NaN keys sort as CPython sorts
/// them). Lists of 64 and more with a NaN key are refused (merges not reproduced): Err.
pub fn py_sort<T>(v: &mut [T], lt: impl Fn(&T, &T) -> bool, has_nan: bool) -> Result<(), String> {
    let n = v.len();
    if !has_nan {
        // with no NaN `<` is a strict weak order: a stable sort gives timsort's order
        v.sort_by(|a, b| if lt(a, b) { std::cmp::Ordering::Less } else if lt(b, a) { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Equal });
        return Ok(());
    }
    if n >= 64 {
        return Err("a NaN key in a long list".into());
    }
    if n < 2 {
        return Ok(());
    }
    let mut run = 2;
    if lt(&v[1], &v[0]) {
        while run < n && lt(&v[run], &v[run - 1]) {
            run += 1;
        }
        v[..run].reverse();
    } else {
        while run < n && !lt(&v[run], &v[run - 1]) {
            run += 1;
        }
    }
    for i in run..n {
        let (mut l, mut r) = (0, i);
        while l < r {
            let p = l + ((r - l) >> 1);
            if lt(&v[i], &v[p]) { r = p } else { l = p + 1 }
        }
        v[l..=i].rotate_right(1);
    }
    Ok(())
}

// ---- summarize -------------------------------------------------------------------------------------------------

/// scipy.signal.butter(4, [40, 110], btype="band", fs=11025, output="sos") (scipy 1.17.1), as its doubles.
const SOS: [[f64; 6]; 4] = [
    [1.503381374477807e-07, 3.006762748955614e-07, 1.503381374477807e-07, 1.0, -1.9536919989421853, 0.9558947991585642],
    [1.0, 2.0, 1.0, 1.0, -1.9708923103851352, 0.971786150211146],
    [1.0, -2.0, 1.0, 1.0, -1.9745309183043698, 0.9782018357718809],
    [1.0, -2.0, 1.0, 1.0, -1.9910001711805332, 0.9915479389247471],
];

/// scipy.signal.sosfilt(SOS, x) of float32 samples (in float64; its Cython loop, section after section).
pub fn sosfilt(x: impl Iterator<Item = f64>) -> Vec<f64> {
    let mut zi = [[0.0f64; 2]; 4];
    x.map(|v| {
        let mut cur = v;
        for (s, z) in SOS.iter().zip(zi.iter_mut()) {
            let new = s[0] * cur + z[0];
            z[0] = s[1] * cur - s[4] * new + z[1];
            z[1] = s[2] * cur - s[5] * new;
            cur = new;
        }
        cur
    })
    .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Breakdowns {
    pub bars: i64,
    /// None when no bar was measured (Python leaves the key out)
    pub bar_seconds: Option<f64>,
    pub runs: Vec<(f64, i64)>,
}

/// find_breakdowns(y, bpm, min_bars, thresh).
pub fn find_breakdowns(y: &[f32], bpm: f64, min_bars: i64, thresh: f64) -> Result<Breakdowns, String> {
    let sr = 11025i64;
    if y.is_empty() {
        return Err("ValueError: sosfilt of no samples".into()); // scipy raises; Python then runs and says it
    }
    let e: Vec<f64> = sosfilt(y.iter().step_by(2).map(|&v| v as f64)).into_iter().map(f64::abs).collect();
    if bpm == 0.0 {
        return Err("ZeroDivisionError: float division by zero".into());
    }
    let bar = 4.0 * 60.0 / bpm;
    let fb = bar * sr as f64;
    if !fb.is_finite() {
        return Err("cannot convert float to integer".into());
    }
    let f = fb.trunc() as i64;
    if f == 0 {
        return Err("ValueError: range() arg 3 must not be zero".into());
    }
    let mut kb = Vec::new();
    if f > 0 {
        let fu = f as usize;
        let mut i = 0usize;
        while (i as i64) < e.len() as i64 - f {
            let sq: Vec<f64> = e[i..(i + fu).min(e.len())].iter().map(|v| v * v).collect();
            kb.push(mean(&sq).sqrt());
            i += fu;
        }
    }
    if kb.is_empty() {
        return Ok(Breakdowns { bars: 0, bar_seconds: None, runs: vec![] });
    }
    let lim = thresh * median(&kb);
    let out: Vec<bool> = kb.iter().map(|v| *v < lim).collect();
    let (mut runs, mut i) = (Vec::new(), 0usize);
    while i < out.len() {
        if out[i] {
            let mut j = i;
            while j < out.len() && out[j] {
                j += 1;
            }
            if (j - i) as i64 >= min_bars && i as f64 * bar > 20.0 {
                runs.push((py_round(i as f64 * bar, 1), (j - i) as i64));
            }
            i = j;
        } else {
            i += 1;
        }
    }
    Ok(Breakdowns { bars: kb.len() as i64, bar_seconds: Some(bar), runs })
}

/// groove_genre.gallop_index of a 64-bin profile: |rfft| of bins 16..64 minus their mean, X[3] / (X[1]+X[2]+X[3]+1e-9).
pub fn gallop_index(p: &[f64]) -> f64 {
    let seg = &p[16..64];
    let m = mean(seg);
    let n = seg.len();
    let x = |k: usize| -> f64 {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (i, v) in seg.iter().enumerate() {
            // the angle from the exact residue k*i mod n, so each twiddle is the nearest double
            let a = -2.0 * std::f64::consts::PI * ((k * i) % n) as f64 / n as f64;
            re += (v - m) * a.cos();
            im += (v - m) * a.sin();
        }
        re.hypot(im)
    };
    x(3) / (x(1) + x(2) + x(3) + 1e-9)
}

/// _tempo_sections(wins): (start, end, bpm).
pub fn tempo_sections(wins: &[Win]) -> Vec<(f64, f64, f64)> {
    let mut secs: Vec<(f64, f64, f64, Vec<f64>)> = Vec::new();
    for w in wins {
        if w.kick_contrast <= 2.0 {
            continue;
        }
        match secs.last_mut() {
            Some(s) if (s.2 - w.bpm).abs() <= 1.0 => {
                s.1 = w.t + 30.0;
                s.3.push(w.bpm);
                s.2 = median(&s.3);
            }
            _ => secs.push((w.t, w.t + 30.0, w.bpm, vec![w.bpm])),
        }
    }
    secs.into_iter().filter(|s| s.1 - s.0 >= 60.0).map(|s| (s.0, s.1, s.2)).collect()
}

/// summarize(wins, y): the summary's (key, value) pairs in Python's order.
pub fn summarize(wins: &[Win], y: Option<&[f32]>) -> Result<Vec<(&'static str, V)>, String> {
    if wins.is_empty() {
        return Err("no windows".into());
    }
    let kl = median(&wins.iter().map(|w| w.kick_level).collect::<Vec<_>>());
    let mut g: Vec<&Win> = wins.iter().filter(|w| w.kick_level > 0.5 * kl && w.kick_contrast > 2.0).collect();
    if g.is_empty() {
        g = wins.iter().collect();
    }
    let med = |f: fn(&Win) -> f64, all: bool| -> f64 {
        if all { median(&wins.iter().map(f).collect::<Vec<_>>()) } else { median(&g.iter().map(|w| f(w)).collect::<Vec<_>>()) }
    };
    let bpm = med(|w| w.bpm, false);
    let nb = g[0].bass.len();
    if g.iter().any(|w| w.bass.len() != nb) || nb < 64 {
        return Err("bass profiles of unequal or short length".into());
    }
    let mut pb = g[0].bass.clone();
    for w in &g[1..] {
        for (a, v) in pb.iter_mut().zip(&w.bass) {
            *a += *v;
        }
    }
    let ng = g.len() as f64;
    pb.iter_mut().for_each(|a| *a /= ng);
    let mx = pb.iter().copied().fold(f64::NEG_INFINITY, |a, b| if a.is_nan() || b.is_nan() { f64::NAN } else { a.max(b) });
    let norm: Vec<f64> = pb.iter().map(|v| v / mx).collect();
    let gb: Vec<f64> = g.iter().map(|w| w.bpm).collect();
    let share = |n: usize, d: usize| n as f64 / d as f64;
    let mut out: Vec<(&'static str, V)> = vec![
        ("duration_s", y.map_or(V::None, |y| V::F(y.len() as f64 / SR))),
        ("windows", V::I(wins.len() as i64)),
        ("groove_windows", V::I(g.len() as i64)),
        ("bpm", V::F(bpm)),
        ("bpm_iqr", V::List(vec![percentile(&gb, 25.0), percentile(&gb, 75.0)])),
        ("tempo_sections", V::Sections(tempo_sections(wins))),
        ("kick_ms", V::F(med(|w| w.kick_ms, false))),
        ("rumble", V::F(med(|w| w.rumble, false))),
        ("gallop", V::F(med(|w| w.gallop, false))),
        ("gallop_profile", V::F(gallop_index(&norm))),
        ("psy_windows", V::F(share(g.iter().filter(|w| w.gallop > 0.5).count(), g.len()))),
        ("bass_swell", V::F(med(|w| w.bass_swell, false))),
        ("hat_offbeat", V::F(med(|w| w.hat_offbeat, false))),
        ("hat_16ths", V::F(med(|w| w.hat_16ths, false))),
        ("pump", V::F(med(|w| w.pump, false))),
        ("chord_change", V::F(med(|w| w.chord_change, true))),
        ("chroma_dist", V::F(med(|w| w.chroma_dist, true))),
        ("minor_share", V::F(mean(&wins.iter().map(|w| w.minor).collect::<Vec<_>>()))),
        ("melodic_ratio", V::F(med(|w| w.melodic_ratio, true))),
    ];
    if let Some(y) = y {
        let br = find_breakdowns(y, bpm, 4, 0.3)?;
        let l: Vec<i64> = br.runs.iter().map(|r| r.1).collect();
        let lf: Vec<f64> = l.iter().map(|&v| v as f64).collect();
        let n32 = l.iter().filter(|&&v| v >= 32).count();
        out.extend([
            ("breakdowns", V::I(l.len() as i64)),
            ("breakdown_median_bars", V::F(if l.is_empty() { 0.0 } else { median(&lf) })),
            ("breakdowns_32plus", V::I(n32 as i64)),
            ("breakdown_longest_bars", V::I(l.iter().copied().max().unwrap_or(0))),
            ("breakdown_share", V::F(l.iter().sum::<i64>() as f64 / br.bars.max(1) as f64)),
            ("long_breakdown_share", V::F(if l.is_empty() { 0.0 } else { share(n32, l.len()) })),
        ]);
    }
    Ok(out)
}

/// window_starts(n_samples, window, stride).
pub fn window_starts(n_samples: usize, window: f64, stride: usize) -> Vec<usize> {
    let n = (window * SR).trunc() as usize;
    let last = n_samples.saturating_sub(n);
    let v: Vec<usize> = (0..=last).step_by(n.max(1)).step_by(stride.max(1)).collect();
    if v.is_empty() { vec![0] } else { v }
}

// ---- genre_evidence and why ------------------------------------------------------------------------------------

/// The summary values genre_evidence reads (`f.get(..., 0)` ones default to 0).
#[derive(Debug, Clone)]
pub struct Feats {
    pub bpm: f64,
    pub gallop: f64,
    pub hat_16ths: f64,
    pub hat_offbeat: f64,
    pub bass_swell: f64,
    pub chord_change: f64,
    pub minor_share: f64,
    pub rumble: f64,
    pub melodic_ratio: f64,
    pub psy_windows: f64,
    pub long_breakdown_share: f64,
}

fn range_fit(x: f64, lo: f64, hi: f64, soft: f64) -> f64 {
    if lo <= x && x <= hi {
        return 1.0;
    }
    let d = if x < lo { lo - x } else { x - hi };
    pmax(0.0, 1.0 - d / soft)
}

/// _ramp: np.clip((x - a) / (b - a), 0, 1).
fn ramp(x: f64, a: f64, b: f64) -> f64 {
    let v = (x - a) / (b - a);
    if v.is_nan() {
        return v;
    }
    let m = if v > 0.0 { v } else { 0.0 };
    if m < 1.0 { m } else { 1.0 }
}

type Check = fn(&Feats) -> (f64, String);

struct Genre {
    name: &'static str,
    bpm: (f64, f64),
    gate: Option<fn(&Feats) -> f64>,
    checks: Vec<Check>,
}

fn psy_gate(f: &Feats) -> f64 {
    pmax(ramp(f.gallop, 0.30, 0.55), ramp(f.psy_windows, 0.15, 0.50))
}

fn gallop_plain(f: &Feats) -> (f64, String) {
    (ramp(f.gallop, 0.30, 0.55), format!("16th-note bass gallop {}", fmt_f(f.gallop, 2)))
}

fn no_gallop(f: &Feats) -> (f64, String) {
    (1.0 - ramp(f.gallop, 0.40, 0.60), (if f.gallop < 0.4 { "no psytrance gallop" } else { "psy-style gallop present" }).into())
}

fn genres() -> Vec<Genre> {
    let g = |name, lo, hi, gate, checks| Genre { name, bpm: (lo, hi), gate, checks };
    vec![
        g("Psytrance", 136.0, 150.0, Some(psy_gate as fn(&Feats) -> f64), vec![
            |f: &Feats| (ramp(f.gallop, 0.30, 0.55), format!("16th-note bass gallop {} (psy needs about 0.5+)", fmt_f(f.gallop, 2))),
            |f: &Feats| (ramp(f.hat_16ths, 0.15, 0.40), format!("16th hats at {} of the offbeat hat", pct(f.hat_16ths))),
        ] as Vec<Check>),
        g("Goa Trance", 135.0, 150.0, Some(psy_gate), vec![gallop_plain as Check]),
        g("Darkpsy", 145.0, 165.0, Some(psy_gate), vec![gallop_plain as Check]),
        g("Hi-Tech", 165.0, 200.0, Some(psy_gate), vec![gallop_plain as Check]),
        g("Tech Trance", 136.0, 147.0, None, vec![
            |f: &Feats| (ramp(f.hat_offbeat, 1.5, 3.0), format!("offbeat open hat {}x the other 16ths", fmt_f(f.hat_offbeat, 1))),
            no_gallop,
            |f: &Feats| (1.0 - ramp(f.long_breakdown_share, 0.25, 0.50), format!("{} of breakdowns are 32+ bars", pct(f.long_breakdown_share))),
        ]),
        g("Uplifting Trance", 134.0, 142.0, None, vec![
            |f: &Feats| (ramp(f.long_breakdown_share, 0.10, 0.35), format!("{} of breakdowns are 32+ bars (uplifting needs long ones)", pct(f.long_breakdown_share))),
            |f: &Feats| (ramp(f.chord_change, 0.10, 0.40), format!("chords change in {} of bars", pct(f.chord_change))),
            no_gallop,
        ]),
        g("Progressive Trance", 126.0, 138.0, None, vec![
            |f: &Feats| (ramp(f.hat_offbeat, 1.5, 3.0), format!("offbeat open hat {}x", fmt_f(f.hat_offbeat, 1))),
        ]),
        g("Hard Trance", 140.0, 155.0, None, vec![
            |f: &Feats| (ramp(f.bass_swell, 1.1, 1.6), format!("offbeat bass swell {}x", fmt_f(f.bass_swell, 2))),
            |f: &Feats| (ramp(f.long_breakdown_share, 0.05, 0.25), format!("{} of breakdowns are 32+ bars (hard trance builds to long euphoric breaks)", pct(f.long_breakdown_share))),
            |f: &Feats| (ramp(f.hat_offbeat, 1.5, 3.0), format!("offbeat open hat {}x", fmt_f(f.hat_offbeat, 1))),
        ]),
        g("Melodic Techno", 118.0, 128.0, None, vec![
            |f: &Feats| (ramp(f.minor_share, 0.3, 0.6), format!("{} of windows in minor keys", pct(f.minor_share))),
            |f: &Feats| (1.0 - ramp(f.chord_change, 0.30, 0.60), format!("chords change in {} of bars", pct(f.chord_change))),
        ]),
        g("Hard Techno", 145.0, 165.0, Some(|f: &Feats| pmax(ramp(f.rumble, 0.10, 0.30), 1.0 - ramp(f.melodic_ratio, 0.35, 0.50))), vec![
            |f: &Feats| (ramp(f.rumble, 0.10, 0.30), format!("kick energy between kicks {} (rumble kick needs about 0.3)", fmt_f(f.rumble, 2))),
            |f: &Feats| (1.0 - ramp(f.melodic_ratio, 0.45, 0.70), format!("melodic share {}", fmt_f(f.melodic_ratio, 2))),
        ]),
        g("Techno", 125.0, 142.0, None, vec![
            |f: &Feats| (1.0 - ramp(f.melodic_ratio, 0.50, 0.75), format!("melodic share {}", fmt_f(f.melodic_ratio, 2))),
        ]),
    ]
}

/// ALIASES.get(label): a style-model label's genre in the table.
pub fn alias(label: &str) -> Option<&'static str> {
    let key = py_strip(&split_style(label).0.to_lowercase()).to_owned();
    Some(match key.as_str() {
        "psy-trance" | "psytrance" => "Psytrance",
        "goa trance" => "Goa Trance",
        "dark psy" | "darkpsy" => "Darkpsy",
        "hi-tech" | "hitech" => "Hi-Tech",
        "tech trance" | "trance" => "Tech Trance",
        "uplifting trance" => "Uplifting Trance",
        "progressive trance" => "Progressive Trance",
        "hard trance" => "Hard Trance",
        "melodic techno" | "melodic house & techno" => "Melodic Techno",
        "hard techno" => "Hard Techno",
        "techno" => "Techno",
        _ => return None,
    })
}

/// str.strip(): Python's whitespace (Rust's plus U+001C..U+001F).
fn py_strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fit {
    pub genre: String,
    pub fit: f64,
    pub tempo_fit: f64,
    /// (rounded fit, reason), the tempo first
    pub checks: Vec<(f64, String)>,
    /// unrounded reasons (the same text)
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Evidence {
    pub fits: Vec<Fit>,
    pub ranking: Vec<String>,
    pub category: String,
    pub descriptor: String,
    pub secondary: Vec<String>,
    pub adjusted: Option<Vec<(String, f64)>>,
}

impl Evidence {
    pub fn fit(&self, g: &str) -> Option<&Fit> {
        self.fits.iter().find(|f| f.genre == g)
    }
}

/// genre_evidence(f, model_scores, floor). `model_scores` empty counts as none (Python's `if model_scores`).
pub fn genre_evidence(f: &Feats, model_scores: Option<&[(String, f64)]>, floor: f64) -> Result<Evidence, String> {
    let mut fits = Vec::new();
    for spec in genres() {
        let (lo, hi) = spec.bpm;
        let tf = range_fit(f.bpm, lo, hi, 4.0);
        let parts: Vec<(f64, String)> = spec.checks.iter().map(|c| c(f)).collect();
        let tr = if parts.is_empty() { 1.0 } else { mean(&parts.iter().map(|p| p.0).collect::<Vec<_>>()) };
        let gate = spec.gate.map_or(1.0, |g| g(f));
        let fit = tf * (0.1 + 0.9 * gate) * (0.35 + 0.65 * tr);
        let tempo_reason = format!("tempo {} BPM vs {}-{}", fmt_f(f.bpm, 1), lo as i64, hi as i64);
        let mut checks = vec![(py_round(tf, 3), tempo_reason.clone())];
        checks.extend(parts.iter().map(|p| (py_round(p.0, 3), p.1.clone())));
        let mut reasons = vec![tempo_reason];
        reasons.extend(parts.into_iter().map(|p| p.1));
        fits.push(Fit { genre: spec.name.into(), fit: py_round(fit, 3), tempo_fit: py_round(tf, 3), checks, reasons });
    }
    let mut order: Vec<usize> = (0..fits.len()).collect();
    let nan = fits.iter().any(|x| x.fit.is_nan());
    py_sort(&mut order, |a, b| -fits[*a].fit < -fits[*b].fit, nan)?;
    let ranking: Vec<String> = order.iter().map(|&i| fits[i].genre.clone()).collect();
    let top = ranking[0].clone();
    let mut descriptor = top.clone();
    if (top == "Tech Trance" || top == "Hard Trance") && f.minor_share >= 0.5 && f.chord_change < 0.3 && f.melodic_ratio >= 0.56 {
        descriptor = format!("Melodic {top}");
    }
    let fit_of = |g: &str| fits.iter().find(|x| x.genre == g).unwrap().fit;
    let mut tags: Vec<String> = ranking[1..4].iter().filter(|g| fit_of(g) >= 0.6).cloned().collect();
    if f.psy_windows >= 0.1 && !tags.iter().any(|t| t == "Psytrance") && top != "Psytrance" {
        tags.push("Psytrance (moments)".into());
    }
    let adjusted = match model_scores {
        Some(ms) if !ms.is_empty() => {
            let mut adj: Vec<(String, f64)> = ms.iter().map(|(name, s)| {
                let factor = alias(name).map_or(1.0, |g| floor + (1.0 - floor) * fit_of(g));
                (name.clone(), py_round(s * factor, 4))
            }).collect();
            let nan = adj.iter().any(|a| a.1.is_nan());
            py_sort(&mut adj, |a, b| -a.1 < -b.1, nan)?;
            Some(adj)
        }
        _ => None,
    };
    Ok(Evidence { fits, ranking, category: top, descriptor, secondary: tags, adjusted })
}

pub const WHY_REASONS: usize = 3;
pub const WHY_DEMOTED: f64 = 0.5;
pub const WHY_MIN_SCORE: f64 = 0.1;

/// why(ev, model_scores).
pub fn why(ev: &Evidence, model_scores: Option<&[(String, f64)]>) -> Result<Vec<String>, String> {
    let top = ev.fit(&ev.category).ok_or("KeyError: the label's genre")?;
    let mut best = top.checks.clone();
    let nan = best.iter().any(|c| c.0.is_nan());
    py_sort(&mut best, |a, b| -a.0 < -b.0, nan)?;
    let reasons: Vec<&str> = best.iter().take(WHY_REASONS).map(|c| c.1.as_str()).collect();
    let mut out = vec![format!("{}: {}", ev.descriptor, reasons.join("; "))];
    let adj: &[(String, f64)] = ev.adjusted.as_deref().unwrap_or(&[]);
    let mut ms: Vec<(String, f64)> = model_scores.unwrap_or(&[]).to_vec();
    let nan = ms.iter().any(|a| a.1.is_nan());
    py_sort(&mut ms, |a, b| -a.1 < -b.1, nan)?;
    for (name, s) in &ms {
        let Some(g) = alias(name) else { continue };
        let a = adj.iter().find(|x| &x.0 == name).map(|x| x.1);
        if *s < WHY_MIN_SCORE || a.unwrap_or(*s) >= WHY_DEMOTED * s {
            continue;
        }
        let a = a.ok_or_else(|| format!("KeyError: '{name}'"))?;
        let fit = ev.fit(g).ok_or("KeyError: a genre")?;
        let mut failed = fit.checks.clone();
        let nan = failed.iter().any(|c| c.0.is_nan());
        py_sort(&mut failed, |x, y| x.0 < y.0, nan)?;
        let mut worst: Vec<&(f64, String)> = failed.iter().filter(|c| c.0 < 1.0).take(WHY_REASONS).collect();
        if worst.is_empty() {
            worst = failed.iter().take(1).collect();
        }
        let r: Vec<&str> = worst.iter().map(|c| c.1.as_str()).collect();
        out.push(format!("{} demoted {} -> {}: {}", split_style(name).0, fmt_f(*s, 2), fmt_f(a, 2), r.join("; ")));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ramp_clips_like_numpy() {
        assert_eq!(ramp(0.0, 0.0, 1.0).to_bits(), 0f64.to_bits());
        assert_eq!(ramp(-1.0, 0.0, 1.0), 0.0);
        assert_eq!(ramp(5.0, 0.0, 1.0), 1.0);
        assert!(ramp(f64::NAN, 0.0, 1.0).is_nan());
        assert_eq!(range_fit(f64::NAN, 1.0, 2.0, 4.0), 0.0);
    }

    #[test]
    fn sort_keeps_python_order() {
        let mut v = vec![(1, 0.5), (2, f64::NAN), (3, 0.7), (4, 0.5)];
        py_sort(&mut v, |a, b| -a.1 < -b.1, true).unwrap();
        // as CPython 3.11 sorts it: NaN stops every `<`, so the list stays a single run
        assert_eq!(v.iter().map(|x| x.0).collect::<Vec<_>>(), vec![1, 2, 3, 4]);
    }

    #[test]
    fn starts() {
        assert_eq!(window_starts(10, 30.0, 1), vec![0]);
        assert_eq!(window_starts(661500 * 3, 30.0, 2), vec![0, 1323000]);
    }
}
