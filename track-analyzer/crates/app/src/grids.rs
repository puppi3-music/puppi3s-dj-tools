//! gridfix.py's `grids check / show / apply` (docs/RUST.md stage 14-3a-2): where the kick's attack lands against
//! Traktor's (or Rekordbox's) beat grid, measured on the audio, cached in cache.db's gridcheck table, checked on
//! worker processes of the binary; `apply` is sync's grids step (crates/library cues::grid_write, rbsync's
//! shift_grids). Numbers as numpy and scipy give them, bit for bit (butter's sections and sosfilt_zi as scipy's
//! doubles: the envelope's rate is always 44.1 kHz), except `_drift`'s line: np.polyfit goes through LAPACK's SVD,
//! this is the closed-form least-squares line (equal to the last bits; thresholded and rounded to 0.1 ms).

use super::*;
use std::collections::HashMap;
use std::sync::Mutex;

const VERSION: &str = "grid-4";
pub(super) const PROPOSE_MS: f64 = 10.0;
const AGREE_MS: f64 = 12.0;
const OUTLIER_MS: f64 = 25.0;
const DRIFT_MS: f64 = 15.0;
const SECTION_BEATS: usize = 32;
const MAX_SECTIONS: usize = 6;
const ATTACK_SHARE: f64 = 0.3;
const SEARCH_MS: (i64, i64) = (-150, 150);
const SR: f64 = 44100.0;
const AAC_PRIMING: i64 = 2112;
/// cues.BARS_VERSION
const BARS_VERSION: &str = "bars-3";
const KICK_BODY_DB: f32 = 4.0;
const KICK_SUB_DB: f32 = 15.0;
const KICK_BARE_DB: f32 = 10.0;
const KICK_BARE_SUB_DB: f32 = 30.0;

type PyErr = String;
/// Cue bars: (bar starts, 30-100 Hz level, 100-250 Hz pulse, kick pulse).
type Bars = (Vec<f64>, Vec<f32>, Vec<f32>, Vec<f32>);

// ---- the envelope: scipy's butter(4, band, "bandpass", fs=44100, output="sos") and sosfiltfilt --------------------

type Sos = [[f64; 6]; 4];
type Zi = [[f64; 2]; 4];

/// butter(4, [100, 400], "bandpass", fs=44100, output="sos") (scipy 1.x), as its doubles.
const LOW: Sos = [
    [1.9739622322682146e-07, 3.9479244645364293e-07, 1.9739622322682146e-07, 1.0, -1.9463171080327408, 0.9479701665492536],
    [1.0, 2.0, 1.0, 1.0, -1.9714708470717088, 0.974489018963133],
    [1.0, -2.0, 1.0, 1.0, -1.9743773104226725, 0.9747608913764109],
    [1.0, -2.0, 1.0, 1.0, -1.9929438240941109, 0.9931586922723843],
];
/// sosfilt_zi(LOW)
const LOW_ZI: Zi = [
    [0.00047745350664559177, -0.00045260140972172845],
    [0.6325557481901646, -0.6164064451501987],
    [-0.6330333990929871, 0.6330333990929875],
    [-0.0, 0.0],
];
/// butter(4, [2000, 8000], "bandpass", fs=44100, output="sos")
const HIGH: Sos = [
    [0.013501284824368336, 0.027002569648736673, 0.013501284824368336, 1.0, -0.8457115633728495, 0.30744770112755493],
    [1.0, 2.0, 1.0, 1.0, -1.4607988800980773, 0.580649237230927],
    [1.0, -2.0, 1.0, 1.0, -0.7235965520130222, 0.6369469706929374],
    [1.0, -2.0, 1.0, 1.0, -1.7867237312412934, 0.8665100966346313],
];
/// sosfilt_zi(HIGH)
const HIGH_ZI: Zi = [
    [0.10345975608545807, -0.022458118324843696],
    [3.7866081668207583, -2.1496434420370716],
    [-3.903569207730588, 3.903569207730587],
    [-0.0, 0.0],
];

/// sosfilt(sos, x, zi=zi0 * x0): scipy's Cython loop, section after section, in float64.
fn sosfilt(sos: &Sos, zi0: &Zi, x0: f64, x: impl Iterator<Item = f64>) -> Vec<f64> {
    let mut zi = [[0.0f64; 2]; 4];
    for (z, z0) in zi.iter_mut().zip(zi0) {
        *z = [z0[0] * x0, z0[1] * x0];
    }
    x.map(|v| {
        let mut cur = v;
        for (s, z) in sos.iter().zip(zi.iter_mut()) {
            let new = s[0] * cur + z[0];
            z[0] = s[1] * cur - s[4] * new + z[1];
            z[1] = s[2] * cur - s[5] * new;
            cur = new;
        }
        cur
    })
    .collect()
}

/// sosfiltfilt(sos, x) of float32 samples (padtype "odd", padlen 27: the odd extension made in float32).
fn sosfiltfilt(sos: &Sos, zi: &Zi, x: &[f32]) -> Result<Vec<f64>, PyErr> {
    const EDGE: usize = 27; // 3 * (2 * sections + 1)
    let n = x.len();
    if n <= EDGE {
        return Err(format!("ValueError: The length of the input vector x must be greater than padlen, which is {EDGE}."));
    }
    let mut ext: Vec<f32> = Vec::with_capacity(n + 2 * EDGE);
    ext.extend((1..=EDGE).rev().map(|i| 2.0f32 * x[0] - x[i]));
    ext.extend_from_slice(x);
    ext.extend((0..EDGE).map(|i| 2.0f32 * x[n - 1] - x[n - 2 - i]));
    let y = sosfilt(sos, zi, ext[0] as f64, ext.iter().map(|&v| v as f64));
    let last = y[y.len() - 1];
    let mut y = sosfilt(sos, zi, last, y.iter().rev().copied());
    y.reverse();
    Ok(y[EDGE..y.len() - EDGE].to_vec())
}

/// gridfix._envelope(x, 44100): the two bands' power in 1 ms bins (np.add.reduceat: the bin's first value plus the
/// pairwise sum of the rest).
fn envelope(x: &[f32]) -> Result<Vec<f64>, PyErr> {
    let lo = sosfiltfilt(&LOW, &LOW_ZI, x)?;
    let hi = sosfiltfilt(&HIGH, &HIGH_ZI, x)?;
    let e: Vec<f64> = lo.iter().zip(&hi).map(|(l, h)| l * l + 4.0 * (h * h)).collect();
    let m = ((e.len() * 1000) as f64 / SR) as usize;
    let edges: Vec<usize> = (0..m).map(|i| ((i * 44100) as f64 / 1000.0).round_ties_even() as usize).collect();
    Ok((0..m).map(|i| {
        let (s, end) = (edges[i], if i + 1 < m { edges[i + 1] } else { e.len() });
        e[s] + analysis::np::pairwise_sum_f64(&e[s + 1..end.max(s + 1)])
    }).collect())
}

/// np.convolve(a, np.ones(5) / 5, "same"): the full windows summed in order; the edges through BLAS's ddot (OpenBLAS
/// on arm64: four values as two lanes, three as a chain of fused multiply-adds), checked against numpy bit for bit.
fn smooth5(a: &[f64]) -> Vec<f64> {
    let k = 0.2f64;
    let n = a.len();
    (0..n).map(|i| {
        let v = &a[i.saturating_sub(2)..(i + 3).min(n)];
        match v.len() {
            5 => v.iter().fold(0.0, |t, x| t + x * k),
            4 => (v[0] * k + v[2] * k) + (v[1] * k + v[3] * k),
            3 => v[2].mul_add(k, v[1].mul_add(k, v[0] * k)),
            _ => v.iter().fold(0.0, |t, x| t + x * k), // under 5 values: not reached (a beat is more than 5 ms)
        }
    }).collect()
}

/// `np.percentile(x, q)` of a float64 array (linear).
fn percentile(x: &[f64], q: f64) -> f64 {
    let mut s = x.to_vec();
    s.sort_by(f64::total_cmp);
    let n = s.len();
    let v = (n - 1) as f64 * (q / 100.0);
    let prev = v.floor();
    let (i, j) = if v >= (n - 1) as f64 { (n - 1, n - 1) } else { (prev as usize, prev as usize + 1) };
    let g = v - prev;
    let d = s[j] - s[i];
    if g >= 0.5 { s[j] - d * (1.0 - g) } else { s[i] + d * g }
}

/// gridfix._attack(env, lines_ms, beat_ms)
fn attack(env: &[f64], lines: &[f64], beat: f64) -> Option<f64> {
    let half = (beat / 2.0) as i64;
    let w = (2 * half).max(0) as usize;
    let mut folded = vec![0.0f64; w];
    let mut n = 0;
    for &t in lines {
        let a = t.round_ties_even() as i64 - half;
        if a < 0 || a as usize + w > env.len() {
            continue;
        }
        for (f, e) in folded.iter_mut().zip(&env[a as usize..a as usize + w]) {
            *f += e;
        }
        n += 1;
    }
    if n < SECTION_BEATS / 2 {
        return None;
    }
    let sm = smooth5(&folded);
    let (lo, hi) = ((half + SEARCH_MS.0).max(1) as usize, (w as i64).min(half + SEARCH_MS.1) as usize);
    let mut pk = lo;
    for i in lo..hi {
        if sm[i] > sm[pk] {
            pk = i;
        }
    }
    let floor = percentile(&sm, 10.0);
    let th = floor + ATTACK_SHARE * (sm[pk] - floor);
    let mut j = pk;
    while j > lo && sm[j - 1] > th {
        j -= 1;
    }
    Some((j as i64 - half) as f64)
}

/// gridfix._whole
fn whole(env: &[f64], lines: &[Vec<f64>], secs: &[Option<f64>], beat: f64) -> Option<f64> {
    let use_: Vec<f64> = lines.iter().zip(secs).filter(|(_, x)| x.is_some()).flat_map(|(l, _)| l.iter().copied()).collect();
    if use_.is_empty() {
        return None;
    }
    let mut w = attack(env, &use_, beat)?;
    let n_use = secs.iter().filter(|x| x.is_some()).count();
    let keep: Vec<&Vec<f64>> = lines.iter().zip(secs).filter(|(_, x)| x.is_some_and(|x| (x - w).abs() <= OUTLIER_MS)).map(|(l, _)| l).collect();
    if keep.len() < n_use && !keep.is_empty() {
        let k: Vec<f64> = keep.iter().flat_map(|l| l.iter().copied()).collect();
        if let Some(w2) = attack(env, &k, beat) {
            w = w2;
        }
    }
    Some(w)
}

// ---- where to measure: the cue bars' kick_on -------------------------------------------------------------------

/// cues.kick_on(kick, body, low): float32 columns, compared in float32 (numpy's casting of a scalar against them).
pub(super) fn kick_on(kick: &[f32], body: &[f32], low: &[f32]) -> Vec<bool> {
    let p80 = analysis::np::percentile_f32(kick, 80.0);
    let thr = (if 2.0 > p80 { 2.0 } else { p80 } * 0.5) as f32;
    let p90 = analysis::np::percentile_f32(low, 90.0) as f32;
    let rel: Vec<f32> = low.iter().map(|l| l - p90).collect();
    let n = kick.len();
    let bare: Vec<bool> = (0..n).map(|i| kick[i] > KICK_BARE_DB && body[i] > KICK_BARE_DB && rel[i] > -KICK_BARE_SUB_DB).collect();
    (0..n).map(|i| {
        let with_sub = (kick[i] > thr || body[i] > KICK_BODY_DB) && rel[i] > -KICK_SUB_DB;
        let near = (i > 0 && bare[i - 1]) as u8 + bare[i] as u8 + (i + 1 < n && bare[i + 1]) as u8;
        with_sub || (bare[i] && near >= 2)
    }).collect()
}

pub(super) fn sha1(s: &str) -> String {
    sha1_smol::Sha1::from(s).digest().to_string()
}

/// The cue bars cached for this file and grid (cues.bars_get): bar starts (s), and per bar the 30-100 Hz level, the
/// 100-250 Hz pulse and the kick pulse (F's first, third-last and second-last columns). Err: what Python raised.
fn bars_get(p: &str, bpm: f64, grid_ms: f64) -> Result<Option<Bars>, PyErr> {
    let k = sha1(&format!("{p}|{BARS_VERSION}|{bpm:.4}|{grid_ms:.3}{}", offset_key(p)?));
    let rows = with_bars_db(|c| c.query("SELECT duration, starts, feats FROM bars WHERE k=?", &[Value::Text(k.clone())]))?;
    let Some(r) = rows.into_iter().next() else { return Ok(None) };
    let dur = match &r[0] { Value::Real(f) => *f, Value::Int(i) => *i as f64, _ => return Err("TypeError: unsupported operand type(s) for -".into()) };
    if let Some(length) = tags::audio_length(Path::new(p))
        && (length - dur).abs() > 0.25
    {
        return Ok(None);
    }
    let (Value::Blob(sb), Value::Blob(fb)) = (&r[1], &r[2]) else { return Err("TypeError: a bytes-like object is required".into()) };
    if sb.len() % 8 != 0 || fb.len() % 4 != 0 {
        return Err("ValueError: buffer size must be a multiple of element size".into());
    }
    let starts: Vec<f64> = sb.as_chunks::<8>().0.iter().map(|b| f64::from_le_bytes(*b)).collect();
    let f: Vec<f32> = fb.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    let nb = starts.len();
    if nb == 0 || !f.len().is_multiple_of(nb) || f.len() / nb < 3 {
        return Err(format!("ValueError: cannot reshape array of size {} into shape ({nb},newaxis)", f.len()));
    }
    let cols = f.len() / nb;
    let col = |c: usize| (0..nb).map(|i| f[i * cols + c]).collect::<Vec<f32>>();
    Ok(Some((starts, col(0), col(cols - 3), col(cols - 2))))
}

/// cache.db as analysis._db() opens it for the bars (its tables made ready on first use).
/// cues._bars_db(): cache.db with its `bars` and `wave` tables made first, as every use of them does (a fresh
/// cache.db has neither; reading one before it exists raised, and the command went to Python).
pub(super) fn with_bars_db<T>(f: impl FnOnce(&mut Con) -> Result<T, store::BoxError>) -> Result<T, PyErr> {
    with_cache_db(|c| {
        c.execute("CREATE TABLE IF NOT EXISTS bars (k TEXT PRIMARY KEY, path TEXT, grid TEXT, duration REAL, starts BLOB, feats BLOB)", &[])?;
        c.execute("CREATE TABLE IF NOT EXISTS wave (k TEXT PRIMARY KEY, path TEXT, duration REAL, data BLOB)", &[])?;
        f(c)
    })
}

pub(super) fn with_cache_db<T>(f: impl FnOnce(&mut Con) -> Result<T, store::BoxError>) -> Result<T, PyErr> {
    static READY: Mutex<bool> = Mutex::new(false);
    let mut c = Con::open(&host::home().join("cache.db")).map_err(|e| format!("OperationalError: {e}"))?;
    let _ = c.0.busy_timeout(std::time::Duration::from_secs(60));
    let mut ready = READY.lock().unwrap();
    if !*ready {
        store::ensure_schema(&mut c, CACHE_VERSION).map_err(|e| format!("OperationalError: {e}"))?;
        *ready = true;
    }
    drop(ready);
    let out = f(&mut c).map_err(|e| format!("OperationalError: {e}"))?;
    c.commit().map_err(|e| format!("OperationalError: {e}"))?;
    Ok(out)
}

/// numpy's linspace(0, stop, num) (num ≥ 2): k * (stop / (num - 1)), the last one stop.
fn linspace(start: f64, stop: f64, num: usize) -> Vec<f64> {
    let step = (stop - start) / (num - 1) as f64;
    let mut y: Vec<f64> = (0..num).map(|k| k as f64 * step + start).collect();
    y[num - 1] = stop;
    y
}

/// gridfix._sections
fn sections(p: &str, bpm: f64, grid_ms: f64, dur_s: f64) -> Result<Vec<f64>, PyErr> {
    let hit = bars_get(p, bpm, grid_ms)?.filter(|h| h.0.len() >= 16);
    let mut on: Vec<bool> = vec![];
    if let Some((starts, low, body, kick)) = &hit {
        let k = kick_on(kick, body, low);
        on = k.clone();
        for i in 1..k.len().saturating_sub(1) {
            on[i] = k[i] || (k[i - 1] && k[i + 1]);
        }
        let mut runs: Vec<usize> = vec![];
        let mut i = 0;
        while i < on.len() {
            if on[i] {
                let mut j = i;
                while j < on.len() && on[j] {
                    j += 1;
                }
                let mut b = i;
                while b + 7 < j {
                    runs.push(b);
                    b += 8;
                }
                i = j;
            } else {
                i += 1;
            }
        }
        if runs.len() >= 3 {
            let mut pick: Vec<usize> = linspace(0.0, (runs.len() - 1) as f64, MAX_SECTIONS.min(runs.len()))
                .into_iter().map(|q| runs[q.round_ties_even() as usize]).collect();
            pick.sort();
            pick.dedup();
            return Ok(pick.into_iter().map(|k| starts[k] * 1000.0).collect());
        }
    }
    let fixed = fixed_sections(bpm, grid_ms, dur_s);
    if let Some((starts, ..)) = &hit {
        let st: Vec<f64> = starts.iter().map(|s| s * 1000.0).collect();
        let kick: Vec<f64> = fixed.iter().copied().filter(|&t| {
            let i = st.partition_point(|&v| v < t - 1.0);
            i + 8 <= on.len() && on[i..i + 8].iter().filter(|&&b| b).count() >= 6
        }).collect();
        if kick.len() >= 3 {
            return Ok(kick);
        }
    }
    Ok(fixed)
}

/// gridfix._fixed_sections
fn fixed_sections(bpm: f64, grid_ms: f64, dur_s: f64) -> Vec<f64> {
    let beat = 60000.0 / bpm;
    let last = grid_ms + ((dur_s * 1000.0 - SECTION_BEATS as f64 * beat - grid_ms) / beat).floor() * beat;
    let mut out: Vec<f64> = vec![];
    for f in linspace(0.2, 0.8, MAX_SECTIONS) {
        let t = grid_ms + ((dur_s * 1000.0 * f - grid_ms) / beat).round_ties_even() * beat;
        let t = if last < t { last } else { t };
        let t = if grid_ms > t { grid_ms } else { t };
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out.sort_by(f64::total_cmp);
    out
}

/// gridfix.measure: the raw readings, as cached.
fn measure(p: &str, bpm: f64, grid_ms: f64) -> Result<Json, PyErr> {
    let (mono, sr) = crate::media::mono_native(Path::new(p))?;
    let mono = crate::media::to44(mono, sr)?;
    let n = ((audio_offset(p)? * 44100) as f64 / sr).round_ties_even() as i64;
    let x: Vec<f32> = if n > 0 {
        let mut v = vec![0f32; n as usize];
        v.extend_from_slice(&mono);
        v
    } else if n < 0 {
        mono.get((-n) as usize..).map(<[f32]>::to_vec).unwrap_or_default()
    } else {
        mono
    };
    let env = envelope(&x)?;
    let beat = 60000.0 / bpm;
    let starts = sections(p, bpm, grid_ms, x.len() as f64 / SR)?;
    let lines: Vec<Vec<f64>> = starts.iter().map(|t0| (0..SECTION_BEATS).map(|k| t0 + k as f64 * beat).collect()).collect();
    let secs: Vec<Option<f64>> = lines.iter().map(|l| attack(&env, l, beat)).collect();
    let w = whole(&env, &lines, &secs, beat);
    let num = |x: Option<f64>| x.map_or(Json::Null, Json::Float);
    Ok(Json::Object(vec![
        ("sections".into(), Json::List(secs.iter().map(|&x| num(x)).collect())),
        ("section_starts_ms".into(), Json::List(starts.iter().map(|&t| Json::Float(analysis::np::py_round(t, 3))).collect())),
        ("whole_ms".into(), num(w)),
        ("beat_ms".into(), Json::Float(beat)),
    ]))
}

// ---- the verdict -----------------------------------------------------------------------------------------------

fn put(o: &mut Vec<(String, Json)>, k: &str, v: Json) {
    match o.iter_mut().find(|(n, _)| n == k) {
        Some(x) => x.1 = v,
        None => o.push((k.into(), v)),
    }
}

pub(super) fn num(v: Option<&Json>) -> Option<f64> {
    match v? {
        Json::Float(f) => Some(*f),
        Json::Int(i) => Some(*i as f64),
        _ => None,
    }
}

/// `r.get(k) or []` of a list of numbers (None where null).
fn nums(r: &Json, k: &str) -> Result<Vec<Option<f64>>, Error> {
    match field(r, k) {
        None | Some(Json::Null) => Ok(vec![]),
        Some(Json::List(l)) => l.iter().map(|v| match v {
            Json::Null => Ok(None),
            v => num(Some(v)).map(Some).map_or_else(bad_value, Ok),
        }).collect(),
        _ => bad_value(),
    }
}

/// gridfix.classify
fn classify(r: &Json) -> Result<Json, Error> {
    let Json::Object(o) = r else { return bad_value() };
    let mut out = o.clone();
    put(&mut out, "state", Json::Str("unclear".into()));
    put(&mut out, "offset_ms", Json::Null);
    put(&mut out, "preview_ms", Json::Null);
    let whole = match field(r, "whole_ms") {
        None | Some(Json::Null) => return Ok(Json::Object(out)),
        v => num(v).map_or_else(bad_value, Ok)?,
    };
    let (secs, starts) = (nums(r, "sections")?, nums(r, "section_starts_ms")?);
    let mut read: Vec<(f64, f64)> = vec![];
    for (t, x) in starts.iter().zip(&secs) {
        if let Some(x) = x {
            read.push((t.map_or_else(bad_value, Ok)?, *x));
        }
    }
    let ok: Vec<(f64, f64)> = read.iter().copied().filter(|(_, x)| (x - whole).abs() <= OUTLIER_MS).collect();
    for pts in [&read, &ok] {
        if pts.len() >= 3 && pts.len() * 2 > secs.len()
            && let Some(change) = drift(pts)
        {
            put(&mut out, "state", Json::Str("drift".into()));
            put(&mut out, "drift_ms", Json::Float(analysis::np::py_round(change, 1)));
            return Ok(Json::Object(out));
        }
    }
    if ok.len() < 3 || ok.len() * 2 <= secs.len() {
        return Ok(Json::Object(out));
    }
    let mut x: Vec<f64> = ok.iter().map(|p| p.1).collect();
    x.sort_by(f64::total_cmp);
    let m = x.len();
    let med = if m % 2 == 1 { x[m / 2] } else { (x[m / 2 - 1] + x[m / 2]) / 2.0 };
    let agree = ok.iter().filter(|(_, v)| (v - med).abs() <= AGREE_MS).count();
    if agree as f64 / m as f64 >= 2.0 / 3.0 {
        put(&mut out, "offset_ms", Json::Float(analysis::np::py_round(whole, 1)));
        put(&mut out, "state", Json::Str(if whole.abs() >= PROPOSE_MS { "off" } else { "on" }.into()));
        let good: Vec<f64> = ok.iter().filter(|(_, v)| (v - med).abs() <= AGREE_MS).map(|p| p.0).collect();
        put(&mut out, "agreeing", Json::Int(good.len() as i64));
        put(&mut out, "preview_ms", Json::Float(analysis::np::py_round(good[good.len() / 2], 3)));
    }
    Ok(Json::Object(out))
}

/// np.var (mean, then the mean of the squared differences; sums in order, as numpy's under 8 values)
fn var(x: &[f64]) -> f64 {
    let n = x.len() as f64;
    let mean = analysis::np::pairwise_sum_f64(x) / n;
    let d: Vec<f64> = x.iter().map(|v| (v - mean) * (v - mean)).collect();
    analysis::np::pairwise_sum_f64(&d) / n
}

/// gridfix._drift: how much the offset changes from the first stretch to the last along a least-squares line.
fn drift(pts: &[(f64, f64)]) -> Option<f64> {
    let (t0, t1) = (pts[0].0, pts[pts.len() - 1].0);
    if t1 <= t0 {
        return None;
    }
    let n = pts.len() as f64;
    let tm = pts.iter().map(|p| p.0).sum::<f64>() / n;
    let xm = pts.iter().map(|p| p.1).sum::<f64>() / n;
    let sxx: f64 = pts.iter().map(|p| (p.0 - tm) * (p.0 - tm)).sum();
    let sxy: f64 = pts.iter().map(|p| (p.0 - tm) * (p.1 - xm)).sum();
    let slope = sxy / sxx;
    let icpt = xm - slope * tm;
    let change = slope * (t1 - t0);
    let x: Vec<f64> = pts.iter().map(|p| p.1).collect();
    let res: Vec<f64> = pts.iter().map(|p| p.1 - (slope * p.0 + icpt)).collect();
    let vx = var(&x);
    let r2 = 1.0 - var(&res) / if 1e-9 > vx { 1e-9 } else { vx };
    (change.abs() >= DRIFT_MS && r2 >= 0.7).then_some(change)
}

// ---- traktor.audio_offset, with cache.db's audio_offset table ---------------------------------------------------

struct Offsets {
    known: HashMap<String, i64>,
    disk: Option<HashMap<String, (i64, i64, i64)>>,
}

static OFFSETS: std::sync::LazyLock<Mutex<Offsets>> = std::sync::LazyLock::new(|| Mutex::new(Offsets { known: HashMap::new(), disk: None }));

fn offset_db() -> Result<Con, store::BoxError> {
    std::fs::create_dir_all(host::home())?;
    let mut c = Con::open(&host::home().join("cache.db"))?;
    let _ = c.0.busy_timeout(std::time::Duration::from_secs(60));
    c.execute("CREATE TABLE IF NOT EXISTS audio_offset (path TEXT PRIMARY KEY, size INTEGER, mtime_ns INTEGER, offset INTEGER)", &[])?;
    Ok(c)
}

fn stamp(p: &str) -> Option<(i64, i64)> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.len() as i64, library::pathpy::st_mtime_ns(&m).ok()?))
}

fn disk_table(o: &mut Offsets) -> &HashMap<String, (i64, i64, i64)> {
    o.disk.get_or_insert_with(|| {
        let read = || -> Result<HashMap<String, (i64, i64, i64)>, store::BoxError> {
            let mut c = offset_db()?;
            let mut m = HashMap::new();
            for r in c.query("SELECT path, size, mtime_ns, offset FROM audio_offset", &[])? {
                if let [Value::Text(p), Value::Int(s), Value::Int(t), Value::Int(n)] = &r[..] {
                    m.insert(p.clone(), (*s, *t, *n));
                }
            }
            Ok(m)
        };
        read().unwrap_or_default()
    })
}

/// traktor._mp3_info_frame
fn mp3_info_frame(p: &str) -> Result<bool, PyErr> {
    use std::io::{Read, Seek, SeekFrom};
    let oserr = |e: std::io::Error| format!("OSError: {e}");
    let mut f = std::fs::File::open(p).map_err(oserr)?;
    let mut h = Vec::new();
    (&mut f).take(10).read_to_end(&mut h).map_err(oserr)?;
    let i = if h.starts_with(b"ID3") {
        if h.len() < 10 {
            return Err("IndexError: index out of range".into());
        }
        10 + ((h[6] as u64) << 21 | (h[7] as u64) << 14 | (h[8] as u64) << 7 | h[9] as u64) + if h[5] & 0x10 != 0 { 10 } else { 0 }
    } else {
        0
    };
    f.seek(SeekFrom::Start(i)).map_err(oserr)?;
    let mut b = Vec::new();
    f.take(4096).read_to_end(&mut b).map_err(oserr)?;
    let Some(j) = (0..b.len().saturating_sub(1)).find(|&k| b[k] == 0xFF && b[k + 1] & 0xE0 == 0xE0) else { return Ok(false) };
    let win = &b[j..(j + 200).min(b.len())];
    Ok(win.windows(4).any(|w| w == b"Xing" || w == b"Info"))
}

fn suffix(p: &str) -> String {
    let name = library::write::path_name(p);
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => name[i..].to_lowercase(),
        _ => String::new(),
    }
}

/// The probe part of traktor.audio_offset (no caches).
fn probe(p: &str) -> Result<i64, PyErr> {
    let sx = suffix(p);
    if sx == ".m4a" || sx == ".mp4" {
        let n = media_probe(p, true).and_then(|(sr, pts)| library::py::float(&pts).map(|v| (v * sr as f64).round_ties_even() as i64));
        return Ok(n.map_or(0, |n| n.min(0)));
    }
    if sx == ".mp3" {
        let (sr, st) = media_probe(p, false)
            .and_then(|(sr, st)| library::py::float(&st).map(|v| (sr, v)))
            .unwrap_or((44100, 0.0));
        return Ok((st * sr as f64).round_ties_even() as i64 + if mp3_info_frame(p)? { 1152 } else { 0 });
    }
    Ok(0)
}

fn media_probe(p: &str, packet: bool) -> Option<(i64, String)> {
    crate::media::probe_offset(Path::new(p), packet)
}

fn offset_save(o: &mut Offsets, p: &str, st: (i64, i64), n: i64) {
    let _ = disk_table(o);
    o.disk.as_mut().unwrap().insert(p.into(), (st.0, st.1, n));
    let save = || -> Result<(), store::BoxError> {
        let mut c = offset_db()?;
        c.execute("INSERT OR REPLACE INTO audio_offset VALUES (?,?,?,?)",
                  &[Value::Text(p.into()), Value::Int(st.0), Value::Int(st.1), Value::Int(n)])?;
        c.commit()
    };
    let _ = save();
}

/// traktor.audio_offset(path)
pub(super) fn audio_offset(p: &str) -> Result<i64, PyErr> {
    let p = crate::py_path(p);
    let mut o = OFFSETS.lock().unwrap();
    if let Some(n) = o.known.get(&p) {
        return Ok(*n);
    }
    let st = stamp(&p);
    if let Some(s) = st
        && let Some(d) = disk_table(&mut o).get(&p)
        && (d.0, d.1) == s
    {
        let n = d.2;
        o.known.insert(p, n);
        return Ok(n);
    }
    let n = probe(&p)?;
    o.known.insert(p.clone(), n);
    if let Some(s) = st {
        offset_save(&mut o, &p, s, n);
    }
    Ok(n)
}

/// traktor.warm_offsets: the files not yet known probed in parallel.
fn warm_offsets(paths: &[&str]) {
    let todo: Vec<String> = {
        let mut o = OFFSETS.lock().unwrap();
        let _ = disk_table(&mut o);
        paths.iter().map(|p| crate::py_path(p))
            .filter(|p| matches!(suffix(p).as_str(), ".mp3" | ".m4a" | ".mp4") && !o.known.contains_key(p))
            .filter(|p| !stamp(p).is_some_and(|s| o.disk.as_ref().unwrap().get(p).is_some_and(|d| (d.0, d.1) == s)))
            .collect()
    };
    if todo.len() < 2 {
        return;
    }
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let got: Vec<(String, Option<i64>)> = std::thread::scope(|s| {
        let chunks: Vec<_> = todo.chunks(todo.len().div_ceil(threads)).map(|c| s.spawn(move || {
            c.iter().map(|p| (p.clone(), probe(p).ok())).collect::<Vec<_>>()
        })).collect();
        chunks.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    let mut o = OFFSETS.lock().unwrap();
    for (p, n) in got {
        let Some(n) = n else { continue }; // raised: probed (and raised) again where it's needed
        o.known.insert(p.clone(), n);
        if let Some(s) = stamp(&p) {
            offset_save(&mut o, &p, s, n);
        }
    }
}

/// traktor.offset_key
pub(super) fn offset_key(p: &str) -> Result<String, PyErr> {
    let n = audio_offset(p)?;
    Ok(if n < 0 { format!("|off{n}") } else { String::new() })
}

// ---- the cache -------------------------------------------------------------------------------------------------

fn cache() -> Result<Con, PyErr> {
    let open = || -> Result<Con, store::BoxError> {
        std::fs::create_dir_all(host::home())?;
        let mut c = Con::open(&host::home().join("cache.db"))?;
        let _ = c.0.busy_timeout(std::time::Duration::from_secs(60));
        c.execute("CREATE TABLE IF NOT EXISTS gridcheck (k TEXT PRIMARY KEY, path TEXT, duration REAL, data TEXT)", &[])?;
        Ok(c)
    };
    open().map_err(|e| format!("OperationalError: {e}"))
}

/// gridfix._key (p as the caller spells it: check's own paths, or str(Path(p)) from check_one)
fn key(p: &str, bpm: f64, grid_ms: f64) -> Result<String, PyErr> {
    Ok(sha1(&format!("{p}|{bpm:.4}|{grid_ms:.3}|{VERSION}{}", offset_key(p)?)))
}

fn real(v: &Value) -> Option<f64> {
    match v {
        Value::Real(f) => Some(*f),
        Value::Int(i) => Some(*i as f64),
        _ => None,
    }
}

/// gridfix.check_one: the measurement for this file and grid, measured now if it isn't cached.
pub(super) fn check_one(p: &str, bpm: f64, grid_ms: f64, rescan: bool) -> Result<Json, PyErr> {
    let p = crate::py_path(p);
    let k = key(&p, bpm, grid_ms)?;
    let cl = |r: &Json| classify(r).map_err(|e| format!("RuntimeError: {e:?}"));
    if !rescan {
        let rows = cache()?.query("SELECT duration, data FROM gridcheck WHERE k=?", &[Value::Text(k.clone())])
            .map_err(|e| format!("OperationalError: {e}"))?;
        if let Some(r) = rows.first() {
            let length = tags::audio_length(Path::new(&p));
            let dur = real(&r[0]).ok_or("TypeError: '>' not supported")?;
            let stale = length.is_some_and(|l| dur > 0.0 && (l - dur).abs() > 0.25);
            if !stale {
                let Value::Text(d) = &r[1] else { return Err("TypeError: the JSON object must be str".into()) };
                return cl(&pyjson::loads(d).map_err(|e| format!("JSONDecodeError: {e}"))?);
            }
        }
    }
    let r = measure(&p, bpm, grid_ms)?;
    let length = tags::audio_length(Path::new(&p)).filter(|&l| l != 0.0).unwrap_or(0.0);
    let mut c = cache()?;
    c.execute("INSERT OR REPLACE INTO gridcheck VALUES (?,?,?,?)",
              &[Value::Text(k), Value::Text(p.clone()), Value::Real(length), Value::Text(pyjson::dumps(&r))])
        .and_then(|_| c.commit())
        .map_err(|e| format!("OperationalError: {e}"))?;
    cl(&r)
}

/// A worker's job (DJTA_WORKER=grids): [path, bpm, grid_ms, rescan] → {path} or {path, error}, as _check_job.
pub fn job(j: &Json) -> Json {
    let Json::List(l) = j else { return Json::Null };
    let p = match l.first() { Some(Json::Str(p)) => p.clone(), _ => String::new() };
    let mut out = vec![("path".to_string(), Json::Str(p.clone()))];
    let (bpm, grid) = (num(l.get(1)), num(l.get(2)));
    let rescan = l.get(3).is_some_and(Json::truthy);
    match (bpm, grid) {
        (Some(b), Some(g)) => {
            if let Err(e) = check_one(&p, b, g, rescan) {
                out.push(("error".into(), Json::Str(e)));
            }
        }
        _ => out.push(("error".into(), Json::Str("TypeError: a number is required".into()))),
    }
    Json::Object(out)
}

// ---- the tracks: cues.grids(nml) and _one_path_each -------------------------------------------------------------

/// cues._one_path_each(cues.grids(nml)): (path, bpm, grid_ms), each track once under the first of its paths that
/// exists. With Rekordbox chosen and no nml, Rekordbox's grids.
fn tracks(nml: Option<&str>) -> Result<Vec<(String, f64, f64)>, Error> {
    let mut out = vec![];
    if nml.is_none() && tk::app()? == "rekordbox" {
        let path = rbsync::find(None)?;
        let g = library::rekordbox::grids(&path, false, rbsync::norm)
            .map_err(|e| Error::Py(format!("ValueError: Couldn't read Rekordbox's grids: {e}")))?;
        for (p, d) in g {
            let Some(gm) = d.grid_ms else { return bad_value() };
            if Path::new(&p).exists() {
                out.push((p, d.bpm, gm));
            }
        }
        return Ok(out);
    }
    let g = rbsync::tk_grids(&tk::find_collection(nml)?)?;
    let mut seen: Vec<*const rbsync::TkTrack> = vec![];
    for (p, d) in g {
        let id = std::rc::Rc::as_ptr(&d);
        if !seen.contains(&id) && Path::new(&p).exists() {
            seen.push(id);
            out.push((p, d.bpm, d.grid_ms));
        }
    }
    Ok(out)
}

fn name(p: &str) -> String {
    library::write::path_name(p).to_string()
}

/// gridfix.results: {path: cached verdict} for the tracks as their grids are now.
pub(super) fn results(nml: Option<&str>) -> Result<Vec<(String, Json)>, Error> {
    let each = tracks(nml)?;
    warm_offsets(&each.iter().map(|t| t.0.as_str()).collect::<Vec<_>>());
    let mut c = cache().map_err(Error::Unsupported)?;
    let mut out = vec![];
    for (p, bpm, g) in &each {
        let k = key(p, *bpm, *g).map_err(Error::Unsupported)?;
        let rows = c.query("SELECT data FROM gridcheck WHERE k=?", &[Value::Text(k)]).map_err(sql)?;
        if let Some(r) = rows.first() {
            let Value::Text(d) = &r[0] else { return bad_value() };
            out.push((p.clone(), classify(&crate::fail::loads(d)?)?));
        }
    }
    Ok(out)
}

/// gridfix.check
fn check(nml: Option<&str>, workers: Option<i64>, rescan: bool) -> Result<Json, Error> {
    let each = tracks(nml)?;
    let have: HashMap<String, Value> = if rescan {
        HashMap::new()
    } else {
        let mut c = cache().map_err(Error::Unsupported)?;
        c.query("SELECT k, duration FROM gridcheck", &[]).map_err(sql)?.into_iter()
            .filter_map(|r| match &r[0] { Value::Text(k) => Some((k.clone(), r[1].clone())), _ => None }).collect()
    };
    let mut todo: Vec<Json> = vec![];
    for (p, bpm, g) in &each {
        let fresh = !rescan && match have.get(&key(p, *bpm, *g).map_err(Error::Unsupported)?) {
            None | Some(Value::Null) => false,
            Some(d) => {
                let d = real(d).map_or_else(bad_value, Ok)?;
                let length = tags::audio_length(Path::new(p));
                length.is_none_or(|l| d <= 0.0 || (l - d).abs() <= 0.25)
            }
        };
        if !fresh {
            todo.push(Json::List(vec![Json::Str(p.clone()), Json::Float(*bpm), Json::Float(*g), Json::Bool(rescan)]));
        }
    }
    let mut errors: Vec<String> = vec![];
    if !todo.is_empty() {
        let n = todo.len();
        let cpus = std::thread::available_parallelism().map_or(4, |c| c.get()) as i64;
        let w = match workers { Some(w) if w != 0 => w, _ => (cpus / 2).clamp(1, 6) };
        let w = w.min(n as i64).max(1) as usize;
        host::log(&format!("Checking beat grids: {n} tracks, {w} workers. Ctrl-C is safe, run again to continue."));
        let t0 = std::time::Instant::now();
        let mut done = 0usize;
        let every = (n / 20).clamp(1, 10);
        crate::workers::catch_ctrl_c();
        let finished = crate::workers::imap_unordered("grids", &todo, w, |r| -> Result<(), Error> {
            done += 1;
            if let Some(Json::Str(e)) = field(&r, "error") {
                let p = match field(&r, "path") { Some(Json::Str(p)) => p.clone(), _ => String::new() };
                errors.push(format!("{}: {e}", name(&crate::py_path(&p))));
            }
            if done.is_multiple_of(every) || done == n {
                let rate = done as f64 / t0.elapsed().as_secs_f64().max(1e-6);
                host::log(&format!("  [{done}/{n}  ~{} left]", analysis::fmt_time((n - done) as f64 / rate)));
            }
            Ok(())
        })?;
        if !finished {
            // Python's KeyboardInterrupt, not caught: what's measured is in the cache
            host::exit_interrupted();
        }
    }
    let res = results(nml)?;
    let mut states: Vec<(String, Json)> = vec![];
    let state = |r: &Json| match field(r, "state") { Some(Json::Str(s)) => s.clone(), _ => String::new() };
    for (_, r) in &res {
        let s = state(r);
        match states.iter_mut().find(|(k, _)| *k == s) {
            Some((_, Json::Int(c))) => *c += 1,
            _ => states.push((s, Json::Int(1))),
        }
    }
    let mut off: Vec<(String, f64)> = vec![];
    for (p, r) in &res {
        if state(r) == "off" {
            off.push((name(p), num(field(r, "offset_ms")).map_or_else(bad_value, Ok)?));
        }
    }
    off.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
    let strs = |v: Vec<String>| Json::List(v.into_iter().map(Json::Str).collect());
    Ok(Json::Object(vec![
        ("tracks".into(), Json::Int(each.len() as i64)),
        ("measured_now".into(), Json::Int(todo.len() as i64)),
        ("errors".into(), strs(errors.into_iter().take(20).collect())),
        ("states".into(), Json::Object(states)),
        ("off".into(), strs(off.iter().map(|(n, o)| format!("{n}: kick {} ms after the grid line", library::cues::fixed(*o, 0, true))).collect())),
        ("drift".into(), strs(res.iter().filter(|(_, r)| state(r) == "drift").map(|(p, _)| name(p)).collect())),
        ("next".into(), Json::Str("Review them on the web page (Tracks → a track → Beat grid), then grids apply.".into())),
    ]))
}

// ---- stems -----------------------------------------------------------------------------------------------------

/// gridfix.stems_dir: Traktor's stem files folder (Browser.Dir.GeneratedStems).
fn stems_dir() -> Result<Option<PathBuf>, Error> {
    let coll = match tk::find_collection(None) {
        Ok(c) => c,
        Err(e) if system_exit(&e).is_some() => return Ok(None),
        Err(e) => return Err(e),
    };
    let Some(v) = library::write::setting(&coll, "Browser.Dir.GeneratedStems").filter(|v| !v.is_empty()) else { return Ok(None) };
    let d = library::find::mac_path(&v)?;
    Ok(d.filter(|d| !d.is_empty() && Path::new(d).is_dir()).map(PathBuf::from))
}

/// gridfix._norm: NFKD, lower case, only a-z and 0-9.
fn norm_name(s: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    s.nfkd().flat_map(char::to_lowercase).filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect()
}

type StemIndex = (String, usize, f64, HashMap<(String, String), PathBuf>);
static STEM_INDEX: Mutex<Option<StemIndex>> = Mutex::new(None);

/// gridfix._stem_names: a stem file's MP4 artist and title.
fn stem_names(f: &Path) -> Option<(String, String)> {
    let t = tags::TagFile::open(f, false).ok()?;
    let Some(t) = t else { return Some((String::new(), String::new())) };
    let a = t.raw_first("\u{a9}ART").ok()?.unwrap_or_default();
    let n = t.raw_first("\u{a9}nam").ok()?.unwrap_or_default();
    Some((a, n))
}

/// gridfix.find_stem: the stem file made from this track, matched by artist and title tags.
pub(super) fn find_stem(p: &str) -> Result<Option<PathBuf>, Error> {
    let Some(root) = stems_dir()? else { return Ok(None) };
    let mut files: Vec<(String, String, PathBuf)> = vec![];
    for d in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        if !d.path().is_dir() {
            continue;
        }
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            let n = f.file_name().to_string_lossy().into_owned();
            if n.ends_with(".stem.mp4") && n.len() > ".stem.mp4".len() - 1 {
                files.push((d.file_name().to_string_lossy().into_owned(), n, f.path()));
            }
        }
    }
    files.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    let mtime = files.iter().filter_map(|f| std::fs::metadata(&f.2).ok()?.modified().ok())
        .map(|t| t.duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())).fold(0.0, f64::max);
    let mut ix = STEM_INDEX.lock().unwrap();
    let sig = (root.display().to_string(), files.len(), mtime);
    if !ix.as_ref().is_some_and(|i| (i.0.as_str(), i.1, i.2) == (sig.0.as_str(), sig.1, sig.2)) {
        let mut idx = HashMap::new();
        for (_, _, f) in &files {
            if let Some((a, t)) = stem_names(f) {
                idx.insert((norm_name(&a), norm_name(&t)), f.clone());
            }
        }
        *ix = Some((sig.0, sig.1, sig.2, idx));
    }
    let idx = &ix.as_ref().unwrap().3;
    let (artist, title) = match tags::TagFile::open(Path::new(p), true) {
        Err(_) => return Ok(None),
        Ok(None) => (None, None),
        Ok(Some(t)) => (t.easy_first("artist"), t.easy_first("title")),
    };
    Ok(idx.get(&(norm_name(&artist.unwrap_or_default()), norm_name(&title.unwrap_or_default()))).cloned())
}

/// analysis.find_tool(name): on PATH, then in analysis.TOOL_DIRS (Homebrew's; winget's links on Windows).
fn find_tool(name: &str) -> Option<PathBuf> {
    library::clipcore::find_tool(name, &library::clipcore::tool_dirs(&host::home())).map(PathBuf::from)
}

/// np.argmax(np.correlate(s, m, "valid")) for len(s) = len(m) + 2w: the lag of the best match (sums in float64).
fn best_lag(s: &[f32], m: &[f32]) -> usize {
    let s: Vec<f64> = s.iter().map(|&v| v as f64).collect();
    let m: Vec<f64> = m.iter().map(|&v| v as f64).collect();
    let lags = s.len() - m.len() + 1;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let dots: Vec<f64> = std::thread::scope(|sc| {
        let per = lags.div_ceil(threads);
        let hs: Vec<_> = (0..threads).map(|t| {
            let (s, m) = (&s, &m);
            sc.spawn(move || (t * per..((t + 1) * per).min(lags)).map(|k| {
                let mut acc = [0.0f64; 8];
                let (a, b) = (&s[k..k + m.len()], &m[..]);
                let (ca, ra) = a.as_chunks::<8>();
                let (cb, rb) = b.as_chunks::<8>();
                for (x, y) in ca.iter().zip(cb) {
                    for i in 0..8 {
                        acc[i] += x[i] * y[i];
                    }
                }
                acc.iter().sum::<f64>() + ra.iter().zip(rb).map(|(x, y)| x * y).sum::<f64>()
            }).collect::<Vec<f64>>())
        }).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    let mut best = 0;
    for (i, d) in dots.iter().enumerate() {
        if *d > dots[best] {
            best = i;
        }
    }
    best
}

/// gridfix.stem_check: how far the stem file's audio sits from the track's on Traktor's timeline.
pub(super) fn stem_check(p: &str) -> Result<Json, Error> {
    let Some(stem) = find_stem(p)? else { return Ok(Json::Null) };
    let st = Json::Str(stem.display().to_string());
    let (m, sr) = crate::media::mono_native(Path::new(p)).map_err(Error::Unsupported)?;
    let obj = |shift: Json, matches: Json, why: Option<String>| {
        let mut o = vec![("stem".to_string(), st.clone()), ("shift_ms".into(), shift), ("matches".into(), matches)];
        if let Some(w) = why {
            o.push(("why".into(), Json::Str(w)));
        }
        Json::Object(o)
    };
    if sr as i64 != 44100 {
        let g = if sr.fract() == 0.0 && sr.abs() < 1e6 { format!("{}", sr as i64) } else { format!("{sr}") };
        return Ok(obj(Json::Null, Json::Null, Some(format!("{g} Hz track: not compared"))));
    }
    let ff = find_tool("ffmpeg").unwrap_or_else(|| "ffmpeg".into());
    let out = std::process::Command::new(ff)
        .args(["-v", "error", "-i"]).arg(&stem).args(["-map", "0:a:0", "-ac", "1", "-ar", "44100", "-f", "f32le", "-"])
        .stdin(std::process::Stdio::null()).stderr(std::process::Stdio::piped()).output()
        .map_err(|e| Error::Unsupported(format!("ffmpeg: {e}")))?;
    if out.stdout.len() % 4 != 0 {
        return shape();
    }
    let s: Vec<f32> = out.stdout.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    let mut lags: Vec<i64> = vec![];
    for a_s in [60.0, 120.0] {
        let (a, n, w) = ((a_s * sr) as usize, (10.0 * sr) as usize, 12000usize);
        if a + n + w > m.len().min(s.len()) {
            continue;
        }
        lags.push(best_lag(&s[a - w..a + n + w], &m[a..a + n]) as i64 - w as i64);
    }
    if lags.is_empty() || lags.iter().max().unwrap() - lags.iter().min().unwrap() > 2 {
        return Ok(obj(Json::Null, Json::Null, Some("couldn't line the stem up with the track".into())));
    }
    let d = lags[0] - AAC_PRIMING - audio_offset(p).map_err(Error::Unsupported)?;
    Ok(obj(Json::Float(analysis::np::py_round((d * 1000) as f64 / sr, 1)), Json::Bool(d.abs() <= 2), None))
}

// ---- the command -----------------------------------------------------------------------------------------------

/// gridfix.plans() as JSON: {bpm, grid_ms, shift_ms, at} of this track's approval, or null.
fn plan_of(p: &str) -> Result<Json, Error> {
    let mut con = Con::open(&db_path()).map_err(sql)?;
    grid_tables(&mut con)?;
    con.commit().map_err(sql)?;
    let rows = con.query("SELECT * FROM grid_plan", &[]).map_err(sql)?;
    let Some(r) = rows.iter().rev().find(|r| r.first() == Some(&Value::Text(p.into()))) else { return Ok(Json::Null) };
    let keys = ["bpm", "grid_ms", "shift_ms", "at"];
    Ok(Json::Object(keys.iter().zip(&r[1..]).map(|(k, v)| (k.to_string(), value_json(v))).collect()))
}

/// gridfix.show
fn show(track: &str, nml: Option<&str>) -> Result<Json, Error> {
    let want = py_lower(track);
    let hits: Vec<(String, f64, f64)> = tracks(nml)?.into_iter().filter(|t| py_lower(&name(&t.0)).contains(&want)).collect();
    if hits.is_empty() {
        return tk::exit(format!("No Traktor track with a beat grid matches {}", crate::argparse::py_repr(track)));
    }
    if hits.len() > 10 {
        return tk::exit(format!("{} tracks match {}: be more specific", hits.len(), crate::argparse::py_repr(track)));
    }
    let mut out = vec![];
    for (p, bpm, g) in &hits {
        let r = check_one(p, *bpm, *g, false).map_err(Error::Unsupported)?;
        let Json::Object(fields) = r else { return bad_value() };
        let off = fields.iter().any(|(k, v)| k == "state" && *v == Json::Str("off".into()));
        let stem = if off { stem_check(&crate::py_path(p))? } else { Json::Null };
        let mut o = vec![("track".to_string(), Json::Str(name(&crate::py_path(p))))];
        for (k, v) in fields {
            put(&mut o, &k, v);
        }
        put(&mut o, "stem", stem);
        put(&mut o, "approved", plan_of(p)?);
        out.push(Json::Object(o));
    }
    Ok(Json::Object(vec![("tracks".into(), Json::List(out))]))
}

/// gridfix.apply: sync's grids step, on the chosen app.
pub(super) fn apply(nml: Option<&str>, dry: bool) -> Result<Json, Error> {
    let rekordbox = tk::app()? == "rekordbox";
    let todo = {
        let mut con = Con::open(&db_path()).map_err(sql)?;
        grid_todo(&mut con)?
    };
    let out = if rekordbox { rbsync::grids_step(nml, dry, &todo)? } else { sync_grids(nml, dry, &todo)? };
    Ok(Json::Object(out))
}

/// cli.py's grids branch: gridfix.main(args).
pub(super) fn grids(ns: &Namespace) -> R {
    if !crate::media::HAS_DECODER {
        return gap("a build without the decoder"); // built without the decoder
    }
    let nml = match get(ns, "nml") { Json::Null => None, Json::Str(s) => Some(s.clone()), _ => return internal() };
    let out = match get(ns, "action") {
        Json::Str(a) if a == "check" => {
            let workers = match get(ns, "workers") { Json::Null => None, Json::Int(i) => Some(*i), _ => return internal() };
            check(nml.as_deref(), workers, truthy(ns, "rescan"))?
        }
        Json::Str(a) if a == "apply" => apply(nml.as_deref(), truthy(ns, "dry_run"))?,
        Json::Str(a) if a == "show" => match get(ns, "track") {
            Json::Str(t) if !t.is_empty() => show(t, nml.as_deref())?,
            Json::Null | Json::Str(_) => return tk::exit("Which track? uv run dj-track-analyzer grids show \"part of the name\""),
            _ => return internal(),
        },
        _ => return bad_value(),
    };
    print_json(&out);
    Ok(Done::Code(ExitCode::SUCCESS))
}

#[cfg(test)]
mod tests {
    //! test_grids_rust.py compared the constants with this scipy's butter and sosfilt_zi (bit for bit on the Mac);
    //! with scipy gone, what makes them butter's: -3 dB at both band edges and 0 dB in the middle (the bilinear
    //! transform prewarps the edges, so these are exact), and zi as the steady state of a step.
    use super::*;

    /// |H(e^jw)| of the cascade at f Hz (fs 44.1 kHz).
    fn gain(sos: &Sos, f: f64) -> f64 {
        let w = 2.0 * std::f64::consts::PI * f / 44100.0;
        let (c1, s1, c2, s2) = (w.cos(), -w.sin(), (2.0 * w).cos(), -(2.0 * w).sin()); // z^-1, z^-2
        sos.iter()
            .map(|s| {
                let (nr, ni) = (s[0] + s[1] * c1 + s[2] * c2, s[1] * s1 + s[2] * s2);
                let (dr, di) = (s[3] + s[4] * c1 + s[5] * c2, s[4] * s1 + s[5] * s2);
                ((nr * nr + ni * ni) / (dr * dr + di * di)).sqrt()
            })
            .product()
    }

    #[test]
    fn envelope_filters_are_butters() {
        let t = |f: f64| (std::f64::consts::PI * f / 44100.0).tan();
        for (sos, lo, hi) in [(&LOW, 100.0, 400.0), (&HIGH, 2000.0, 8000.0)] {
            for f in [lo, hi] {
                assert!((gain(sos, f) - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-9, "{f} Hz");
            }
            let centre = (t(lo) * t(hi)).sqrt().atan() * 44100.0 / std::f64::consts::PI;
            assert!((gain(sos, centre) - 1.0).abs() < 1e-9, "{centre} Hz");
            assert!(gain(sos, lo / 4.0) < 0.01 && gain(sos, (hi * 4.0).min(20000.0)) < 0.01); // 4th order: -48 dB two octaves out
        }
    }

    #[test]
    fn zi_is_the_steady_state_of_a_step() {
        // sosfilt_zi: a constant input from zi * x0 starts settled (a bandpass passes no DC, so 0 throughout)
        for (sos, zi) in [(&LOW, &LOW_ZI), (&HIGH, &HIGH_ZI)] {
            let y = sosfilt(sos, zi, 0.7, std::iter::repeat(0.7).take(200));
            assert!(y.iter().all(|v| v.abs() < 1e-12), "{:?}", &y[..4]);
            let cold = sosfilt(sos, &[[0.0; 2]; 4], 0.0, std::iter::repeat(0.7).take(200));
            assert!(cold.iter().any(|v| v.abs() > 1e-6)); // without zi a step rings
        }
    }
}
