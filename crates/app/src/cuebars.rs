//! cues.py's numbers (docs/RUST.md stage 14-3a-3): the 10 ms spectra (`_spectra`), the mel filterbank, `_wave`,
//! `_bars_from_spectra`, `features`, `loopability`, `length_features`, `_pick`, `loop_ideas`, `_kind` and `_name`,
//! step for step as numpy 1.26 runs them: float32 where numpy is float32, with numpy's summation orders, its scalar
//! promotions (a float32 scalar with a Python number goes to float64) and its argsort (the introsort that orders
//! ties). Two steps round differently in the last bits of a float64: the FFT (realfft here, pocketfft in numpy) and
//! `pw @ fb.T` (an FMA chain here, OpenBLAS's dgemm there); both are summed in float64 and stored as float32, so the
//! stored bars come out the same (dsp/check_native.py's `cues` group compares the cached bars bit for bit).

#![allow(clippy::needless_range_loop, clippy::too_many_arguments)]

use analysis::np;
use realfft::RealFftPlanner;
use realfft::num_complex::Complex;

pub const SR: usize = 44100;
pub const N: usize = 2048;
pub const HOP: usize = 441;
pub const BANDS: [(f64, f64); 6] = [(30.0, 100.0), (100.0, 250.0), (250.0, 800.0), (800.0, 2500.0), (2500.0, 6000.0), (6000.0, 16000.0)];
pub const N_MELS: usize = 40;
/// F's columns: 6 bands, 40 mels, body, kick, hat.
pub const COLS: usize = 6 + N_MELS + 3;
pub const WAVE_SLICES: f64 = 1500.0;
pub const WS: [usize; 5] = [1, 2, 4, 8, 16];
pub const LOOP_LENGTHS: [usize; 4] = [1, 2, 4, 8];
const KICK_SUB_DB: f32 = 15.0;

// ---- numpy's pieces ----------------------------------------------------------------------------------------------

/// numpy's `Tag::less` for floats: NaN sorts last.
fn less(a: f64, b: f64) -> bool {
    a < b || (b.is_nan() && !a.is_nan())
}

/// np.argsort(v) (kind="quicksort"): numpy 1.26's aquicksort_ (median of 3, insertion sort under 16, heapsort past
/// the depth limit), so equal values come out in numpy's order.
pub fn argsort(v: &[f64]) -> Vec<usize> {
    let num = v.len();
    let mut t: Vec<usize> = (0..num).collect();
    if num < 2 {
        return t;
    }
    let mut stack: Vec<(usize, usize, i32)> = vec![];
    let (mut pl, mut pr) = (0usize, num - 1);
    let mut cdepth = (usize::BITS - 1 - num.leading_zeros()) as i32 * 2;
    loop {
        'part: {
            if cdepth < 0 {
                aheapsort(v, &mut t[pl..=pr]);
                break 'part;
            }
            while pr - pl > 15 {
                let pm = pl + ((pr - pl) >> 1);
                if less(v[t[pm]], v[t[pl]]) {
                    t.swap(pm, pl);
                }
                if less(v[t[pr]], v[t[pm]]) {
                    t.swap(pr, pm);
                }
                if less(v[t[pm]], v[t[pl]]) {
                    t.swap(pm, pl);
                }
                let vp = v[t[pm]];
                let mut pi = pl;
                let mut pj = pr - 1;
                t.swap(pm, pj);
                loop {
                    loop {
                        pi += 1;
                        if !less(v[t[pi]], vp) {
                            break;
                        }
                    }
                    loop {
                        pj -= 1;
                        if !less(vp, v[t[pj]]) {
                            break;
                        }
                    }
                    if pi >= pj {
                        break;
                    }
                    t.swap(pi, pj);
                }
                let pk = pr - 1;
                t.swap(pi, pk);
                cdepth -= 1;
                if pi - pl < pr - pi {
                    stack.push((pi + 1, pr, cdepth));
                    pr = pi - 1;
                } else {
                    stack.push((pl, pi - 1, cdepth));
                    pl = pi + 1;
                }
            }
            for pi in pl + 1..=pr {
                let vi = t[pi];
                let vp = v[vi];
                let mut pj = pi;
                while pj > pl && less(vp, v[t[pj - 1]]) {
                    t[pj] = t[pj - 1];
                    pj -= 1;
                }
                t[pj] = vi;
            }
        }
        let Some((l, r, d)) = stack.pop() else { break };
        (pl, pr, cdepth) = (l, r, d);
    }
    t
}

/// numpy's aheapsort_ on a part of the index array (1-based as numpy's: a[i] is t[i - 1]).
fn aheapsort(v: &[f64], t: &mut [usize]) {
    let mut n = t.len();
    let mut l = n >> 1;
    while l > 0 {
        let tmp = t[l - 1];
        let (mut i, mut j) = (l, l << 1);
        while j <= n {
            if j < n && less(v[t[j - 1]], v[t[j]]) {
                j += 1;
            }
            if less(v[tmp], v[t[j - 1]]) {
                t[i - 1] = t[j - 1];
                i = j;
                j += j;
            } else {
                break;
            }
        }
        t[i - 1] = tmp;
        l -= 1;
    }
    while n > 1 {
        let tmp = t[n - 1];
        t[n - 1] = t[0];
        n -= 1;
        let (mut i, mut j) = (1, 2);
        while j <= n {
            if j < n && less(v[t[j - 1]], v[t[j]]) {
                j += 1;
            }
            if less(v[tmp], v[t[j - 1]]) {
                t[i - 1] = t[j - 1];
                i = j;
                j += j;
            } else {
                break;
            }
        }
        t[i - 1] = tmp;
    }
}

/// np.argmin: the first smallest (the first NaN, if any).
pub fn argmin(v: &[f64]) -> usize {
    let mut best = 0;
    for i in 1..v.len() {
        if v[best].is_nan() {
            return best;
        }
        if v[i] < v[best] || v[i].is_nan() {
            best = i;
        }
    }
    best
}

/// np.argmax: the first largest (the first NaN, if any).
pub fn argmax(v: &[f64]) -> usize {
    let mut best = 0;
    for i in 1..v.len() {
        if v[best].is_nan() {
            return best;
        }
        if v[i] > v[best] || v[i].is_nan() {
            best = i;
        }
    }
    best
}

/// np.percentile(x, q) of a float64 array without NaN (numpy's "linear" method).
pub fn percentile_f64(x: &[f64], q: f64) -> f64 {
    let mut s = x.to_vec();
    s.sort_by(f64::total_cmp);
    let n = s.len();
    if n == 0 {
        return f64::NAN;
    }
    let v = (n - 1) as f64 * (q / 100.0);
    let prev = v.floor();
    let (i, j) = if v >= (n - 1) as f64 { (n - 1, n - 1) } else if v < 0.0 { (0, 0) } else { (prev as usize, prev as usize + 1) };
    let g = v - prev;
    let (a, b) = (s[i], s[j]);
    let d = b - a;
    if g >= 0.5 { b - d * (1.0 - g) } else { a + d * g }
}

/// `x.mean()` of float32 values: numpy's pairwise sum, divided in float64, stored as float32.
pub fn mean32(v: &[f32]) -> f32 {
    np::mean_f32(v)
}

/// `x.std()` of a 1-d float32 array: the mean as a float32 division, the squares summed pairwise, divided and rooted
/// in float32.
fn std32(v: &[f32]) -> f32 {
    let n = v.len() as f32;
    let m = np::sum_f32(v) / n;
    let sq: Vec<f32> = v.iter().map(|x| (x - m) * (x - m)).collect();
    (np::sum_f32(&sq) / n).sqrt()
}

/// The mean of a 2-d block of a row-major float32 matrix (`S[r0:r1, c0:c1].mean()`): numpy copies the strided block
/// into its reduction buffer (8192 elements) and sums each buffer with one pairwise sum, in row-major order; the
/// float32 total divided in float64 and stored as float32 (= numpy's float32 division).
fn block_mean(s: &[f32], nb: usize, r0: usize, r1: usize, c0: usize, c1: usize) -> f32 {
    if r1 <= r0 || c1 <= c0 {
        return f32::NAN;
    }
    let flat: Vec<f32> = (r0..r1).flat_map(|r| s[r * nb + c0..r * nb + c1].iter().copied()).collect();
    let mut acc = 0f32;
    for chunk in flat.chunks(8192) {
        acc += np::pairwise_sum_f32(chunk);
    }
    (acc as f64 / flat.len() as f64) as f32
}

/// `x.mean()` of a bool array (in float64).
pub fn mean_bool(v: &[bool]) -> f64 {
    v.iter().filter(|b| **b).count() as f64 / v.len() as f64
}

/// cues._db on a float32 array: 10·log10(max(x, 1e-10)), in float32.
fn db32(x: f32) -> f32 {
    10f32 * x.max(1e-10f32).log10()
}

/// cues._db on a float32 scalar: numpy takes it to float64.
fn db64(x: f32) -> f64 {
    10.0 * (x as f64).max(1e-10).log10()
}

// ---- the spectra ---------------------------------------------------------------------------------------------

/// The 10 ms frames' band powers and mel powers (float32), the length in seconds and the waveform overview.
pub struct Spectra {
    pub bands: Vec<[f32; 6]>,
    pub mels: Vec<[f32; N_MELS]>,
    pub dur: f64,
    pub wave: Vec<[u8; 5]>,
}

/// np.fft.rfftfreq(N, 1 / SR)
pub fn rfftfreq() -> Vec<f64> {
    let d = 1.0 / SR as f64;
    let val = 1.0 / (N as f64 * d);
    (0..=N / 2).map(|k| k as f64 * val).collect()
}

/// np.linspace(start, stop, num) (num ≥ 2): i·step + start, the last one stop.
fn linspace(start: f64, stop: f64, num: usize) -> Vec<f64> {
    let step = (stop - start) / (num - 1) as f64;
    let mut y: Vec<f64> = (0..num).map(|i| i as f64 * step + start).collect();
    y[num - 1] = stop;
    y
}

/// cues._mel_fb(): 40 triangles over the rfft bins.
fn mel_fb(f: &[f64]) -> Vec<Vec<f64>> {
    let mel = |x: f64| 2595.0 * (1.0 + x / 700.0).log10();
    let hz: Vec<f64> = linspace(mel(30.0), mel(16000.0), N_MELS + 2).iter().map(|m| 700.0 * (10f64.powf(m / 2595.0) - 1.0)).collect();
    (0..N_MELS).map(|i| {
        let (lo, c, hi) = (hz[i], hz[i + 1], hz[i + 2]);
        f.iter().map(|&x| {
            let v = ((x - lo) / (c - lo)).min((hi - x) / (hi - c));
            if v < 0.0 { 0.0 } else { v }
        }).collect()
    }).collect()
}

/// np.hanning(N).astype(float32)
pub fn hanning() -> Vec<f32> {
    let m = N as f64;
    (0..N).map(|k| {
        let n = (1.0 - m) + 2.0 * k as f64;
        (0.5 + 0.5 * (std::f64::consts::PI * n / (m - 1.0)).cos()) as f32
    }).collect()
}

/// cues._spectra on the signal already on Traktor's timeline (`x`, 44.1 kHz).
pub fn spectra(x: &[f32]) -> Result<Spectra, String> {
    if x.len() < N {
        return Err("ValueError: window shape cannot be larger than input array shape".into());
    }
    let nfr = 1 + (x.len() - N) / HOP;
    let win = hanning();
    let f = rfftfreq();
    let fb = mel_fb(&f);
    let runs: Vec<(usize, usize)> = fb.iter().map(|w| {
        let a = w.iter().position(|v| *v != 0.0).unwrap_or(0);
        let b = w.iter().rposition(|v| *v != 0.0).map_or(a, |b| b + 1);
        (a, b)
    }).collect();
    let band_idx: Vec<Vec<usize>> = BANDS.iter().map(|&(lo, hi)| (0..f.len()).filter(|&k| f[k] >= lo && f[k] < hi).collect()).collect();
    let mut planner = RealFftPlanner::<f64>::new();
    let fft = planner.plan_fft_forward(N);
    let mut buf = vec![0f64; N];
    let mut out = vec![Complex::new(0.0, 0.0); N / 2 + 1];
    let mut scratch = fft.make_scratch_vec();
    let mut pw = vec![0f64; N / 2 + 1];
    let mut tmp = vec![0f64; N / 2 + 1];
    let mut bands = vec![[0f32; 6]; nfr];
    let mut mels = vec![[0f32; N_MELS]; nfr];
    for i in 0..nfr {
        let fr = &x[i * HOP..i * HOP + N];
        for j in 0..N {
            buf[j] = (fr[j] * win[j]) as f64;
        }
        fft.process_with_scratch(&mut buf, &mut out, &mut scratch).map_err(|e| format!("RuntimeError: {e}"))?;
        for k in 0..=N / 2 {
            let a = out[k].re.hypot(out[k].im);
            pw[k] = a * a;
        }
        for (b, idx) in band_idx.iter().enumerate() {
            tmp.clear();
            tmp.extend(idx.iter().map(|&k| pw[k]));
            bands[i][b] = np::pairwise_sum_f64(&tmp) as f32;
        }
        for (m, &(a, b)) in runs.iter().enumerate() {
            let w = &fb[m];
            let mut s = 0f64;
            for k in a..b {
                s = pw[k].mul_add(w[k], s);
            }
            mels[i][m] = s as f32;
        }
    }
    let dur = x.len() as f64 / SR as f64;
    let wave = wave(x, &bands);
    Ok(Spectra { bands, mels, dur, wave })
}

/// numpy's add.reduceat over float64: the segment's first value plus the pairwise sum of the rest.
pub fn reduceat_sum(v: &[f64]) -> f64 {
    v[0] + np::pairwise_sum_f64(&v[1..])
}

/// cues._wave(x, bands): slices × [peak, rms, lows, mids, highs] (uint8).
pub fn wave(x: &[f32], bands: &[[f32; 6]]) -> Vec<[u8; 5]> {
    let len = x.len();
    let n = WAVE_SLICES.min((len as f64 / SR as f64 * 10.0).max(10.0)) as usize;
    let edges: Vec<usize> = linspace(0.0, len as f64, n + 1).iter().map(|e| *e as usize).collect();
    let seg = |i: usize| (edges[i], if i + 1 < n { edges[i + 1] } else { len });
    let mut peak = vec![0f32; n];
    let mut rms = vec![0f64; n];
    let sq: Vec<f64> = x.iter().map(|v| {
        let d = *v as f64;
        d * d
    }).collect();
    for i in 0..n {
        let (a, b) = seg(i);
        let b = b.max(a + 1);
        peak[i] = x[a..b].iter().fold(x[a].abs(), |m, v| if v.abs() > m || v.is_nan() { v.abs() } else { m });
        rms[i] = (reduceat_sum(&sq[a..b]) / (edges[i + 1] as f64 - edges[i] as f64)).sqrt();
    }
    let top = (peak.iter().fold(f32::NEG_INFINITY, |m, v| if *v > m { *v } else { m }) as f64).max(1e-9);
    let top32 = top as f32;
    let nfr = bands.len();
    let slot: Vec<usize> = (0..nfr).map(|k| {
        let centre = ((k * HOP) as f64 + N as f64 / 2.0) / len as f64;
        ((centre * n as f64) as usize).min(n - 1)
    }).collect();
    let mut out = vec![[0u8; 5]; n];
    let u8c = |v: f64| if v.is_nan() { 0 } else { v.clamp(0.0, 255.0) as u8 };
    for i in 0..n {
        let p = peak[i] / top32 * 255f32;
        out[i][0] = if p.is_nan() { 0 } else { p.clamp(0.0, 255.0) as u8 };
        out[i][1] = u8c(rms[i] / top * 255.0);
    }
    let mut count = vec![0usize; n];
    for &s in &slot {
        count[s] += 1;
    }
    for (j, cols) in [[0usize, 1], [2, 3], [4, 5]].iter().enumerate() {
        let mut e = vec![0f64; n];
        for k in 0..nfr {
            e[slot[k]] += (bands[k][cols[0]] + bands[k][cols[1]]) as f64;
        }
        for i in 0..n {
            e[i] = (e[i] / count[i].max(1) as f64).sqrt();
        }
        let r = percentile_f64(&e, 95.0).max(1e-12);
        for i in 0..n {
            out[i][2 + j] = u8c(e[i] / r * 255.0);
        }
    }
    out
}

// ---- the bars --------------------------------------------------------------------------------------------------

/// Python's float floor division (x // y).
fn floordiv(vx: f64, wx: f64) -> f64 {
    let m = vx % wx;
    let mut div = (vx - m) / wx;
    if m != 0.0 && ((wx < 0.0) != (m < 0.0)) {
        div -= 1.0;
    }
    if div != 0.0 {
        let fl = div.floor();
        if div - fl > 0.5 { fl + 1.0 } else { fl }
    } else {
        0f64.copysign(vx / wx)
    }
}

/// cues._bars_from_spectra: bar starts (s) and per bar F's 49 float32 columns, row-major.
pub fn bars_from_spectra(sp: &Spectra, bpm: f64, grid_ms: f64) -> (Vec<f64>, Vec<f32>) {
    let (beat, g0) = (60.0 / bpm, grid_ms / 1000.0);
    let bar = 4.0 * beat;
    let k0 = -(floordiv(g0, bar) as i64);
    let k1 = ((sp.dur - g0) / bar).trunc() as i64 + 1;
    let starts: Vec<f64> = (k0..k1.max(k0)).map(|k| g0 + bar * k as f64).filter(|s| *s >= 0.0 && s + bar <= sp.dur).collect();
    let nfr = sp.bands.len() as i64;
    let step = HOP as f64 / SR as f64;
    let fr = |t: f64| -> usize { np::py_round_int(t / step).max(0).min(nfr - 1) as usize };
    let half = N as f64 / 2.0 / SR as f64;
    let fc = |t: f64| fr(t - half);
    let col = |a: usize, b: usize, c: usize| -> f32 {
        let v: Vec<f32> = sp.bands[a..b.max(a)].iter().map(|r| r[c]).collect();
        mean32(&v)
    };
    let mut f = vec![0f32; starts.len() * COLS];
    for (i, &s) in starts.iter().enumerate() {
        let (a, b) = (fr(s), fr(s + bar));
        let (mut on, mut off, mut hon, mut hoff, mut bon, mut boff) = (vec![], vec![], vec![], vec![], vec![], vec![]);
        for j in 0..4 {
            let t = s + j as f64 * beat;
            bon.push(col(fc(t), fc(t + 3.0 / 16.0 * beat), 1));
            boff.push(col(fc(t + 5.0 / 16.0 * beat), fc(t + 15.0 / 16.0 * beat), 1));
            on.push(col(fr(t), fr(t + 0.06), 0));
            off.push(col(fr(t + 0.25 * beat), fr(t + 0.75 * beat), 0));
            hon.push(col(fr(t + 0.45 * beat), fr(t + 0.55 * beat), 5));
            hoff.push(col(fr(t - 0.05 * beat), fr(t + 0.05 * beat), 5));
        }
        let row = &mut f[i * COLS..(i + 1) * COLS];
        let bm = np::mean_rows_f32(sp.bands[a..b.max(a)].iter().map(|r| &r[..]), 6);
        for c in 0..6 {
            row[c] = db32(bm[c]);
        }
        let mm = np::mean_rows_f32(sp.mels[a..b.max(a)].iter().map(|r| &r[..]), N_MELS);
        for c in 0..N_MELS {
            row[6 + c] = db32(mm[c]);
        }
        row[COLS - 3] = (db64(mean32(&bon)) - db64(mean32(&boff))) as f32;
        row[COLS - 2] = (db64(mean32(&on)) - db64(mean32(&off))) as f32;
        row[COLS - 1] = (db64(mean32(&hon)) - db64(mean32(&hoff))) as f32;
    }
    (starts, f)
}

// ---- features --------------------------------------------------------------------------------------------------

/// A bar matrix F: nb rows of `cols` float32.
pub struct Fm<'a> {
    pub f: &'a [f32],
    pub nb: usize,
    pub cols: usize,
}

impl Fm<'_> {
    fn at(&self, i: usize, c: usize) -> f32 {
        self.f[i * self.cols + c]
    }
    pub fn col(&self, c: usize) -> Vec<f32> {
        (0..self.nb).map(|i| self.at(i, c)).collect()
    }
}

/// `_db((10 ** (F[:, :6] / 10)).sum(1))`: each bar's level (float32).
pub fn loudness(fm: &Fm) -> Vec<f32> {
    (0..fm.nb).map(|i| {
        let mut s = 0f32;
        for c in 0..6 {
            s += 10f32.powf(fm.at(i, c) / 10f32);
        }
        db32(s)
    }).collect()
}

/// `x.max()` of a float32 array (NaN wins).
pub fn max32(v: &[f32]) -> f32 {
    v.iter().fold(f32::NEG_INFINITY, |m, x| if *x > m || x.is_nan() || m.is_nan() { if m.is_nan() { m } else { *x } } else { m })
}

/// The timbre self-similarity S = U·Uᵀ (float32, nb × nb) of the mel columns standardised and normalised per bar.
pub fn similarity(fm: &Fm) -> Vec<f32> {
    let nb = fm.nb;
    let m: Vec<Vec<f32>> = (0..nb).map(|i| (0..N_MELS).map(|c| fm.at(i, 6 + c)).collect()).collect();
    let mean = np::mean_rows_f32(m.iter().map(|r| &r[..]), N_MELS);
    let mut sd = [f32::NAN; N_MELS];
    if nb > 0 {
        let mut acc = [0f32; N_MELS];
        for (k, r) in m.iter().enumerate() {
            for c in 0..N_MELS {
                let d = r[c] - mean[c];
                acc[c] = if k == 0 { d * d } else { acc[c] + d * d };
            }
        }
        for c in 0..N_MELS {
            sd[c] = (acc[c] / nb as f32).sqrt();
        }
    }
    let u: Vec<Vec<f32>> = m.iter().map(|r| {
        let z: Vec<f32> = (0..N_MELS).map(|c| (r[c] - mean[c]) / (sd[c] + 1e-6f32)).collect();
        let sq: Vec<f32> = z.iter().map(|v| v * v).collect();
        let norm = np::pairwise_sum_f32(&sq).sqrt() + 1e-9f32;
        z.iter().map(|v| v / norm).collect()
    }).collect();
    let mut s = vec![0f32; nb * nb];
    for i in 0..nb {
        for j in i..nb {
            let mut acc = 0f32;
            for k in 0..N_MELS {
                acc = u[i][k].mul_add(u[j][k], acc);
            }
            s[i * nb + j] = acc;
            s[j * nb + i] = acc;
        }
    }
    s
}

/// What `features` gives besides X: loudness (against the loudest bar), the kick pulse, kick_on, bass_on.
pub struct Info {
    pub loud: Vec<f32>,
    pub kick: Vec<f32>,
    pub kick_on: Vec<bool>,
    pub bass_on: Vec<bool>,
}

/// cues.features(starts, F, grid_ms): X (nb rows of ncol, float32 values as float64, row-major), ncol and the info.
pub fn features(starts: &[f64], fm: &Fm, s: &[f32], grid_ms: f64, kick_on: impl Fn(&[f32], &[f32], &[f32]) -> Vec<bool>)
    -> (Vec<f64>, usize, Info) {
    let nb = fm.nb;
    let cols = fm.cols;
    let body = fm.col(cols - 3);
    let kick = fm.col(cols - 2);
    let hat = fm.col(cols - 1);
    let loud = loudness(fm);
    let lmax = max32(&loud);
    let base: Vec<[f32; 9]> = (0..nb).map(|i| {
        let mut r = [0f32; 9];
        for c in 0..6 {
            r[c] = fm.at(i, c) - lmax;
        }
        r[6] = loud[i] - lmax;
        r[7] = kick[i];
        r[8] = hat[i];
        r
    }).collect();
    let mut nov: Vec<Vec<f64>> = vec![];
    for w in [2usize, 4, 8, 16] {
        let mut n = vec![0f64; nb];
        for i in 1..nb {
            let (a0, b1) = (i.saturating_sub(w), (i + w).min(nb));
            let x = block_mean(s, nb, a0, i, a0, i) + block_mean(s, nb, i, b1, i, b1);
            n[i] = x as f64 - 2.0 * block_mean(s, nb, a0, i, i, b1) as f64;
        }
        nov.push(n);
    }
    let mut cs = vec![[0f64; 9]; nb + 1];
    let mut run = [0f32; 9];
    for i in 0..nb {
        for c in 0..9 {
            run[c] += base[i][c];
            cs[i + 1][c] = run[c] as f64;
        }
    }
    let mut ctx: Vec<Vec<[f64; 9]>> = vec![];
    for w in WS {
        let (mut d, mut aft) = (vec![[0f64; 9]; nb], vec![[0f64; 9]; nb]);
        for i in 0..nb {
            let (hi, lo) = ((i + w).min(nb), i.saturating_sub(w));
            for c in 0..9 {
                let a = (cs[hi][c] - cs[i][c]) / (hi - i).max(1) as f64;
                let b = (cs[i][c] - cs[lo][c]) / (i - lo).max(1) as f64;
                d[i][c] = a - b;
                aft[i][c] = a;
            }
        }
        ctx.push(d);
        ctx.push(aft);
    }
    let mut lp: Vec<Vec<f64>> = vec![];
    for l in [2usize, 4, 8] {
        let (mut sim, mut steady) = (vec![0f64; nb], vec![0f64; nb]);
        for i in 0..nb {
            let j = (i + l).min(nb);
            if j - i > 1 {
                sim[i] = block_mean(s, nb, i, j, i, j) as f64;
                steady[i] = -std32(&loud[i..j]) as f64;
            }
        }
        lp.push(sim);
        lp.push(steady);
    }
    let zero = argmin(&starts.iter().map(|s| (s - grid_ms / 1000.0).abs()).collect::<Vec<_>>());
    let ncol = 9 + 4 + ctx.len() * 9 + lp.len() + 9;
    let mut x = vec![0f64; nb * ncol];
    for i in 0..nb {
        let r = &mut x[i * ncol..(i + 1) * ncol];
        let mut k = 0;
        let mut put = |v: f64| {
            r[k] = v as f32 as f64;
            k += 1;
        };
        for c in 0..9 {
            put(base[i][c] as f64);
        }
        for n in &nov {
            put(n[i]);
        }
        for c in &ctx {
            for v in c[i] {
                put(v);
            }
        }
        for l in &lp {
            put(l[i]);
        }
        let d = i as i64 - zero as i64;
        for m in [2i64, 4, 8, 16, 32] {
            put((d.rem_euclid(m) == 0) as u8 as f64);
        }
        put(i as f64 / nb as f64);
        put(i as f64);
        put((nb - i) as f64);
        put(d as f64);
    }
    let low = fm.col(0);
    let ko = kick_on(&kick, &body, &low);
    let p90 = np::percentile_f32(&low, 90.0) as f32;
    let bass_on = low.iter().map(|l| l - p90 > -KICK_SUB_DB).collect();
    (x, ncol, Info { loud: loud.iter().map(|l| l - lmax).collect(), kick, kick_on: ko, bass_on })
}

/// cues.loopability(F, L): how cleanly L bars loop from each bar; -inf where they don't fit.
pub fn loopability(nb: usize, s: &[f32], loud: &[f32], l: usize) -> Vec<f64> {
    let mut out = vec![f64::NEG_INFINITY; nb];
    if nb >= l {
        for i in 0..nb + 1 - l {
            out[i] = block_mean(s, nb, i, i + l, i, i + l) as f64 - std32(&loud[i..i + l]) as f64 / 6.0;
        }
    }
    out
}

/// cues.length_features(F, starts, bpm): per loop start, 1/2/4/8 bars' loopability and repeat, and the BPM (9 each).
pub fn length_features(nb: usize, s: &[f32], loud: &[f32], starts: &[usize], bpm: f64) -> Vec<f64> {
    let mut rows = vec![];
    for &i in starts {
        for l in LOOP_LENGTHS {
            rows.push(if i + l <= nb { block_mean(s, nb, i, i + l, i, i + l) as f64 - std32(&loud[i..i + l]) as f64 / 6.0 } else { -1.0 });
            rows.push(if i + 2 * l <= nb {
                let v: Vec<f32> = (0..l).map(|j| s[(i + j) * nb + i + l + j]).collect();
                mean32(&v) as f64
            } else {
                -1.0
            });
        }
        rows.push(bpm);
    }
    rows
}

// ---- suggestions -----------------------------------------------------------------------------------------------

fn neg(v: &[f64]) -> Vec<f64> {
    v.iter().map(|x| -x).collect()
}

/// cues._pick(p, k_max, thr, gap=4)
pub fn pick(p: &[f64], k_max: usize, thr: f64) -> Vec<usize> {
    let mut out: Vec<usize> = vec![];
    for i in argsort(&neg(p)) {
        if p[i] < thr || out.len() >= k_max {
            break;
        }
        if out.iter().all(|&j| i.abs_diff(j) >= 4) {
            out.push(i);
        }
    }
    out.sort_unstable();
    out
}

/// cues.loop_ideas(pl, F, on, picks, L, n=n, peak=peak, zero=zero, align=align) with like_yours=2: (bar, why).
/// `loud`: the bars' levels (cues._db of the bands), `lp`: loopability(F, L).
#[allow(clippy::too_many_arguments)]
pub fn loop_ideas(pl: &[f64], lp0: &[f64], loud: &[f32], on: &[bool], picks: &[usize], l: usize, zero: usize, align: i64,
                  n: usize, peak: usize) -> Vec<(usize, &'static str)> {
    let nb = pl.len();
    let mut ok = vec![true; nb];
    for o in ok.iter_mut().skip((nb + 1).saturating_sub(l)) {
        *o = false;
    }
    for &j in picks {
        for o in ok.iter_mut().take(j + 2).skip(j.saturating_sub(1)) {
            *o = false;
        }
    }
    let mut out: Vec<(usize, &'static str)> = vec![];
    let gap = l.max(8);
    let take = |out: &mut Vec<(usize, &'static str)>, order: &[usize], upto: usize, why: &'static str| {
        for &i in order {
            if out.len() >= upto {
                return;
            }
            if ok[i] && out.iter().all(|(k, _)| i.abs_diff(*k) >= gap) {
                out.push((i, why));
            }
        }
    };
    let first: Vec<f64> = (0..nb).map(|i| if ok[i] { pl[i] } else { -1.0 }).collect();
    take(&mut out, &argsort(&neg(&first)), 2, "like your loops");
    let mut lp = lp0.to_vec();
    for i in 0..nb {
        if (i as i64 - zero as i64).rem_euclid(align) != 0 {
            lp[i] = f64::NEG_INFINITY;
        }
    }
    let by_lp = argsort(&neg(&lp));
    if peak == 0 {
        take(&mut out, &by_lp, n, "loops cleanly");
        return out;
    }
    let lmax = max32(loud);
    let (mut level, mut kicks) = (vec![f64::NEG_INFINITY; nb], vec![false; nb]);
    if nb >= l {
        for i in 0..nb + 1 - l {
            level[i] = (mean32(&loud[i..i + l]) - lmax) as f64;
            kicks[i] = mean_bool(&on[i..i + l]) > 0.5;
        }
    }
    let fits: Vec<bool> = lp.iter().map(|v| v.is_finite()).collect();
    let upto = out.len() + peak;
    let mut body = fits.clone();
    for b in body.iter_mut().take((nb as f64 * 0.15) as usize) {
        *b = false;
    }
    for b in body.iter_mut().skip((nb as f64 * 0.85) as usize) {
        *b = false;
    }
    for (where_, kick_needed) in [(&body, true), (&body, false), (&fits, true), (&fits, false)] {
        let order: Vec<usize> = by_lp.iter().copied().filter(|&i| where_[i] && (kicks[i] || !kick_needed) && level[i] > -1.5).collect();
        take(&mut out, &order, upto, "peak energy, loops cleanly");
    }
    let by_level: Vec<usize> = argsort(&neg(&level)).into_iter().filter(|&i| fits[i]).collect();
    take(&mut out, &by_level, upto, "peak energy");
    take(&mut out, &by_lp, n, "loops cleanly");
    out
}

/// cues._kind
pub fn kind(level: f64, kick: bool, steady: bool) -> String {
    let k = if kick { if level > -1.5 { "Peak groove" } else { "Lighter groove" } } else { "No kick: pads / melody" };
    format!("{k}{}", if steady { " · very steady" } else { "" })
}

/// cues._name(i, first, loud, on, nb, bass): what happens at bar i.
pub fn name(i: usize, first: bool, loud: &[f32], on: &[bool], nb: usize, bass: &[bool]) -> &'static str {
    let k_bef = i > 0 && mean_bool(&on[i.saturating_sub(16)..i]) > 0.5;
    let k_aft = mean_bool(&on[i..(i + 8).min(nb)]) > 0.5;
    let b_bef = i > 0 && mean_bool(&bass[i.saturating_sub(16)..i]) > 0.5;
    let b_aft = mean_bool(&bass[i..(i + 8).min(nb)]) > 0.5;
    let l_bef = if i > 0 { mean32(&loud[i.saturating_sub(4)..i]) as f64 } else { -60.0 };
    let l_aft = mean32(&loud[i..(i + 4).min(nb)]) as f64;
    if first && (i as f64) < nb as f64 * 0.15 {
        return if !k_aft || l_aft < -6.0 { "Intro" } else { "Start" };
    }
    if k_bef && !k_aft {
        return "Breakdown";
    }
    if !k_bef && k_aft {
        return if l_aft > -4.0 { "Drop" } else { "Kick in" };
    }
    if k_bef && k_aft && !b_bef && b_aft {
        return "Bass in";
    }
    if i as f64 > nb as f64 * 0.7 && l_aft < l_bef - 2.0 {
        return "Outro";
    }
    if l_aft > l_bef + 2.0 {
        return "Lift";
    }
    "Phrase"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read<T, const B: usize>(p: &str, f: fn([u8; B]) -> T) -> Vec<T> {
        std::fs::read(p).unwrap().as_chunks::<B>().0.iter().map(|b| f(*b)).collect()
    }

    /// S[r0:r1, c0:c1].mean() of float32 blocks as numpy 1.26 gives it (one pairwise sum over the block's buffer).
    #[test]
    fn block_means() {
        let n = 20;
        let s: Vec<f32> = (0..n * n).map(|k| {
            let (i, j) = (k / n, k % n);
            ((((i * 7 + j * 3) % 11) as f64 / 7.0 - 0.6) as f32) * (1.0 + i as f64 * 0.013) as f32
        }).collect();
        for ((r0, r1, c0, c1), want) in [((0, 2, 0, 2), 1039285258u32), ((2, 12, 3, 16), 1039639459), ((4, 20, 0, 9), 1040053228)] {
            assert_eq!(block_mean(&s, n, r0, r1, c0, c1).to_bits(), want, "{r0}:{r1}, {c0}:{c1}");
        }
    }

    /// np.argsort on 60 values with many ties, a NaN and -inf, as numpy 1.26 gives it.
    #[test]
    fn argsort_ties() {
        let mut v: Vec<f64> = (0..60).map(|i| ((i * 7) % 5) as f64 / 4.0).collect();
        v[3] = f64::NAN;
        v[40] = f64::NEG_INFINITY;
        let want = [40, 0, 35, 55, 15, 5, 30, 45, 20, 10, 25, 50, 23, 28, 58, 33, 43, 18, 38, 8, 13, 53, 48, 36, 1, 56, 41,
                    31, 6, 46, 26, 11, 21, 16, 51, 44, 54, 49, 39, 29, 34, 4, 9, 19, 14, 24, 59, 22, 27, 47, 17, 37, 12, 42,
                    52, 7, 32, 2, 57, 3];
        assert_eq!(argsort(&v), want);
    }

    /// CUES_PROBE=dir: numpy's argsort on arrays with ties (ties.bin: 40 rows of 300 float64; ties_idx.bin: int64)
    /// and U @ U.T (u.bin: 300 × 40 float32; s.bin).
    #[test]
    fn numpy_probe() {
        let Ok(d) = std::env::var("CUES_PROBE") else { return };
        let v: Vec<f64> = read(&format!("{d}/ties.bin"), f64::from_le_bytes);
        let want: Vec<i64> = read(&format!("{d}/ties_idx.bin"), i64::from_le_bytes);
        let mut bad = 0;
        for (r, row) in v.chunks(300).enumerate() {
            let got = argsort(row);
            if got.iter().zip(&want[r * 300..(r + 1) * 300]).any(|(a, b)| *a as i64 != *b) {
                bad += 1;
            }
        }
        eprintln!("argsort: {bad} of 40 rows differ");
        let u: Vec<f32> = read(&format!("{d}/u.bin"), f32::from_le_bytes);
        let s: Vec<f32> = read(&format!("{d}/s.bin"), f32::from_le_bytes);
        let nb = 300;
        let mut sbad = 0;
        for i in 0..nb {
            for j in 0..nb {
                let mut acc = 0f32;
                for k in 0..40 {
                    acc = u[i * 40 + k].mul_add(u[j * 40 + k], acc);
                }
                sbad += (acc.to_bits() != s[i * nb + j].to_bits()) as usize;
            }
        }
        eprintln!("gram: {sbad} of {} differ", nb * nb);
        assert_eq!(bad + sbad, 0);
    }
}
