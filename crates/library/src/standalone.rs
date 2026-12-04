//! standalone.py's numeric core (docs/RUST.md stage 12a-2b-1): `bands`, `_stretch`, the `Mix` class (logz, locate,
//! line_up, _frames, gains) and scipy 1.17.1's `nnls` (Lawson-Hanson, its C translation in scipy/optimize/__nnls.c
//! with reference LAPACK's dlarfgp/dlarf/dlartgp).
//!
//! Exactness: numpy 1.26 runs every FFT in float64 (pocketfft), so does this (realfft); the float32 steps are float32
//! here too, with numpy's summation orders (pairwise along a row, in turn down a column). The FFT algorithms and BLAS'
//! dot products still round differently, so values agree to float rounding, not bit for bit; dsp/check_standalone.py
//! gates them with tolerances and the decisions (offsets, speeds, ok) on equality.

use realfft::RealFftPlanner;
use realfft::num_complex::Complex;

pub const SR: f64 = 44100.0;
pub const HOP: usize = 2048;
pub const NFFT: usize = 4096;
pub const FPS: f64 = SR / HOP as f64;
pub const NB: usize = 96;
pub const PROBE: f64 = 24.0;
pub const AGREE: f64 = 1.0;
pub const AGREE_SHARE: f64 = 0.6;
pub const STEP: f64 = 12.0;
pub const SPEED_SPAN: f64 = 0.015;
pub const SPEED_STEPS: usize = 13;
pub const BLOCKS: usize = 8;

/// A row-major (rows, cols) float32 array.
#[derive(Clone, Debug, PartialEq)]
pub struct Frames {
    pub rows: usize,
    pub cols: usize,
    pub data: Vec<f32>,
}

impl Frames {
    pub fn new(rows: usize, cols: usize, data: Vec<f32>) -> Result<Frames, String> {
        if data.len() != rows * cols {
            return Err(format!("{} values for a ({rows}, {cols}) array", data.len()));
        }
        Ok(Frames { rows, cols, data })
    }
    pub fn row(&self, i: usize) -> &[f32] {
        &self.data[i * self.cols..(i + 1) * self.cols]
    }
    fn rows_slice(&self, a: usize, b: usize) -> Frames {
        Frames { rows: b - a, cols: self.cols, data: self.data[a * self.cols..b * self.cols].to_vec() }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// numpy's own rules
// ---------------------------------------------------------------------------------------------------------------

/// numpy's pairwise float32 sum (a reduction along a contiguous row).
pub fn pw32(a: &[f32]) -> f32 {
    let n = a.len();
    if n < 8 {
        let mut r = -0.0f32;
        for &x in a {
            r += x;
        }
        r
    } else if n <= 128 {
        let mut r = [0f32; 8];
        r.copy_from_slice(&a[..8]);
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
        pw32(&a[..n2]) + pw32(&a[n2..])
    }
}

/// numpy's pairwise float64 sum.
pub fn pw64(a: &[f64]) -> f64 {
    let n = a.len();
    if n < 8 {
        let mut r = -0.0f64;
        for &x in a {
            r += x;
        }
        r
    } else if n <= 128 {
        let mut r = [0f64; 8];
        r.copy_from_slice(&a[..8]);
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
        pw64(&a[..n2]) + pw64(&a[n2..])
    }
}

/// numpy's pairwise complex128 sum (CDOUBLE_pairwise_sum: n counts the reals).
fn pwc(a: &[Complex<f64>]) -> Complex<f64> {
    let n = a.len() * 2;
    let at = |i: usize| if i % 2 == 0 { a[i / 2].re } else { a[i / 2].im };
    if n < 8 {
        let (mut rr, mut ri) = (-0.0f64, -0.0f64);
        for c in a {
            rr += c.re;
            ri += c.im;
        }
        Complex::new(rr, ri)
    } else if n <= 128 {
        let mut r = [0f64; 8];
        for (j, v) in r.iter_mut().enumerate() {
            *v = at(j);
        }
        let mut i = 8;
        while i < n - n % 8 {
            for j in 0..8 {
                r[j] += at(i + j);
            }
            i += 8;
        }
        let (mut rr, mut ri) = ((r[0] + r[2]) + (r[4] + r[6]), (r[1] + r[3]) + (r[5] + r[7]));
        while i < n {
            rr += at(i);
            ri += at(i + 1);
            i += 2;
        }
        Complex::new(rr, ri)
    } else {
        let mut n2 = n / 2;
        n2 -= n2 % 8;
        let (x, y) = (pwc(&a[..n2 / 2]), pwc(&a[n2 / 2..]));
        Complex::new(x.re + y.re, x.im + y.im)
    }
}

/// np.arange(start, stop, step) for floats: first two values, then start + i * (second - first).
pub fn arange(start: f64, stop: f64, step: f64) -> Vec<f64> {
    let len = ((stop - start) / step).ceil();
    if !(len > 0.0) {
        return vec![];
    }
    let n = len as usize;
    let delta = (start + step) - start;
    (0..n).map(|i| if i == 0 { start } else { start + i as f64 * delta }).collect()
}

/// np.linspace(a, b, num) (endpoint).
pub fn linspace(a: f64, b: f64, num: usize) -> Vec<f64> {
    if num == 1 {
        return vec![a];
    }
    let step = (b - a) / (num - 1) as f64;
    let mut y: Vec<f64> = (0..num).map(|i| i as f64 * step + a).collect();
    if let Some(l) = y.last_mut() {
        *l = b;
    }
    y
}

/// np.median of float64 values (NaN-free).
pub fn median(v: &[f64]) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    let n = s.len();
    if n == 0 {
        return f64::NAN;
    }
    if n % 2 == 1 { s[n / 2] } else { (s[n / 2 - 1] + s[n / 2]) / 2.0 }
}

/// A Python slice [a:b] of a length-n sequence (negative indices count from the end), as start..end.
fn py_slice(a: i64, b: i64, n: usize) -> (usize, usize) {
    let n = n as i64;
    let fix = |x: i64| if x < 0 { (x + n).max(0) } else { x.min(n) };
    let (s, e) = (fix(a), fix(b));
    (s as usize, e.max(s) as usize)
}

/// Python's int() of a float (toward zero).
fn trunc(x: f64) -> i64 {
    x.trunc() as i64
}

// ---------------------------------------------------------------------------------------------------------------
// bands
// ---------------------------------------------------------------------------------------------------------------

/// The 96 log bands each rfft bin falls in (np.digitize(rfftfreq, geomspace(40, 16000, 97)) - 1), -1 outside.
pub fn band_of_bin() -> Vec<i64> {
    let (ls, le) = (40f64.log10(), 16000f64.log10());
    let mut edges: Vec<f64> = linspace(ls, le, NB + 1).into_iter().map(|y| 10f64.powf(y)).collect();
    edges[0] = 40.0;
    edges[NB] = 16000.0;
    let val = 1.0 / (NFFT as f64 * (1.0 / SR));
    (0..NFFT / 2 + 1)
        .map(|i| {
            let f = i as f64 * val;
            let k = edges.partition_point(|&e| e <= f) as i64; // searchsorted side='right'
            let b = k - 1;
            if (0..NB as i64).contains(&b) { b } else { -1 }
        })
        .collect()
}

/// standalone.bands: (frames, 96) mean power per log band, hop 2048 at 44.1 kHz.
pub fn bands(mono: &[f32]) -> Frames {
    let band = band_of_bin();
    let mut counts = [0f32; NB];
    for &b in &band {
        if b >= 0 {
            counts[b as usize] += 1.0;
        }
    }
    let win: Vec<f32> = (0..NFFT)
        .map(|i| {
            let n = (1 - NFFT as i64 + 2 * i as i64) as f64;
            (0.5 + 0.5 * (std::f64::consts::PI * n / (NFFT - 1) as f64).cos()) as f32
        })
        .collect();
    let n = if mono.len() < NFFT { 0 } else { (mono.len() - NFFT) / HOP + 1 };
    let mut out = vec![0f32; n * NB];
    let threads = std::thread::available_parallelism().map_or(4, |x| x.get()).min(8);
    let per = n.div_ceil(threads.max(1)).max(1);
    std::thread::scope(|sc| {
        for (c, chunk) in out.chunks_mut(per * NB).enumerate() {
            let (band, win) = (&band, &win);
            sc.spawn(move || {
                let mut planner = RealFftPlanner::<f64>::new();
                let fft = planner.plan_fft_forward(NFFT);
                let mut buf = fft.make_input_vec();
                let mut spec = fft.make_output_vec();
                for (r, row) in chunk.chunks_mut(NB).enumerate() {
                    let start = (c * per + r) * HOP;
                    for (k, b) in buf.iter_mut().enumerate() {
                        *b = (mono[start + k] * win[k]) as f64;
                    }
                    fft.process(&mut buf, &mut spec).expect("fft");
                    let mut summed = [0f32; NB];
                    for (k, &b) in band.iter().enumerate() {
                        if b >= 0 {
                            let a = spec[k].re.hypot(spec[k].im);
                            let s = &mut summed[b as usize];
                            *s = (*s as f64 + a * a) as f32;
                        }
                    }
                    for (j, v) in row.iter_mut().enumerate() {
                        *v = summed[j] / counts[j].max(1.0);
                    }
                }
            });
        }
    });
    Frames { rows: n, cols: NB, data: out }
}

/// standalone._stretch: an original played at `speed`, as frames at the mix's rate (nearest frame).
pub fn stretch(o: &Frames, speed: f64) -> Frames {
    let idx = arange(0.0, o.rows as f64 / speed, 1.0);
    if o.rows == 0 {
        return Frames { rows: 0, cols: o.cols, data: vec![] };
    }
    let mut data = Vec::with_capacity(idx.len() * o.cols);
    for x in &idx {
        let i = ((x * speed).round_ties_even() as i64).clamp(i64::MIN, o.rows as i64 - 1);
        let i = if i < 0 { (i + o.rows as i64).max(0) as usize } else { i as usize }; // numpy: negative counts back
        data.extend_from_slice(o.row(i));
    }
    Frames { rows: idx.len(), cols: o.cols, data }
}

/// Mean down the rows of a (rows, cols) float32 array (numpy: float32, row by row), per column.
fn mean0(x: &Frames) -> Vec<f32> {
    let mut s = vec![0f32; x.cols];
    for i in 0..x.rows {
        for (a, &v) in s.iter_mut().zip(x.row(i)) {
            *a += v;
        }
    }
    let n = x.rows as f32;
    s.into_iter().map(|v| v / n).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// Mix
// ---------------------------------------------------------------------------------------------------------------

pub struct Mix {
    pub keep: Vec<bool>,
    pub m: Frames,
    pub w: Vec<f32>,
}

#[derive(Clone, Debug)]
pub struct LineUp {
    pub score: (f64, f64),
    pub speed: f64,
    pub offset: f64,
    pub agree: f64,
    pub span: f64,
    pub need_span: f64,
    pub ok: bool,
    pub s: Frames,
}

impl Mix {
    /// Mix(mono44) from its bands (all 96).
    pub fn new(full: &Frames) -> Mix {
        let keep: Vec<bool> = mean0(full).into_iter().map(|v| v > 0.0).collect();
        let cols: Vec<usize> = (0..full.cols).filter(|&j| keep[j]).collect();
        let mut data = Vec::with_capacity(full.rows * cols.len());
        for i in 0..full.rows {
            let r = full.row(i);
            data.extend(cols.iter().map(|&j| r[j]));
        }
        let m = Frames { rows: full.rows, cols: cols.len(), data };
        let w = mean0(&m).into_iter().map(|v| 1.0 / v).collect();
        Mix { keep, m, w }
    }

    /// Only the kept bands of a (frames, 96) array (bands(x)[:, mix.keep]).
    pub fn kept(&self, full: &Frames) -> Frames {
        let mut data = Vec::with_capacity(full.rows * self.m.cols);
        for i in 0..full.rows {
            data.extend(full.row(i).iter().zip(&self.keep).filter(|(_, k)| **k).map(|(v, _)| *v));
        }
        Frames { rows: full.rows, cols: self.m.cols, data }
    }

    fn check(&self, x: &Frames) -> Result<(), String> {
        if x.cols != self.m.cols {
            return Err(format!("{} bands, the mix has {}", x.cols, self.m.cols));
        }
        Ok(())
    }

    /// Mix.logz: log of the whitened spectrum, minus each frame's mean.
    pub fn logz(&self, x: &Frames) -> Result<Frames, String> {
        self.check(x)?;
        let eps = 1e-9f64 as f32;
        let mut data = Vec::with_capacity(x.data.len());
        let mut row = vec![0f32; x.cols];
        for i in 0..x.rows {
            for ((r, &v), &w) in row.iter_mut().zip(x.row(i)).zip(&self.w) {
                *r = (v * w + eps).ln();
            }
            let mean = pw32(&row) / x.cols as f32;
            data.extend(row.iter().map(|v| v - mean));
        }
        Ok(Frames { rows: x.rows, cols: x.cols, data })
    }

    /// Mix.locate: [(offset s, match 0-1)] per point.
    pub fn locate(&self, s: &Frames, points: &[f64]) -> Result<Vec<(f64, f64)>, String> {
        let mut planner = RealFftPlanner::<f64>::new();
        self.locate_with(&mut planner, s, points)
    }

    fn locate_with(&self, planner: &mut RealFftPlanner<f64>, s: &Frames, points: &[f64]) -> Result<Vec<(f64, f64)>, String> {
        let o = self.logz(s)?;
        let l = trunc(PROBE * FPS) as usize;
        if o.rows < l {
            return Ok(vec![(0.0, 0.0); points.len()]);
        }
        let k = o.cols;
        let n = 1usize << ((o.rows + l) as f64).log2().ceil() as u32;
        let fwd = planner.plan_fft_forward(n);
        let inv = planner.plan_fft_inverse(n);
        let nf = n / 2 + 1;
        // Fo[f][c]: the spectrum of each band's column
        let mut fo = vec![Complex::new(0.0, 0.0); nf * k];
        let mut buf = fwd.make_input_vec();
        let mut spec = fwd.make_output_vec();
        for c in 0..k {
            buf.iter_mut().for_each(|v| *v = 0.0);
            for i in 0..o.rows {
                buf[i] = o.data[i * k + c] as f64;
            }
            fwd.process(&mut buf, &mut spec).map_err(|e| e.to_string())?;
            for f in 0..nf {
                fo[f * k + c] = spec[f];
            }
        }
        let sq: Vec<f64> = (0..o.rows)
            .map(|i| pw32(&o.row(i).iter().map(|v| v * v).collect::<Vec<f32>>()) as f64)
            .collect();
        let energy: Vec<f64> = (0..=o.rows - l).map(|j| sq[j..j + l].iter().sum::<f64>().max(0.0).sqrt()).collect();
        let mut out = Vec::with_capacity(points.len());
        let mut fq = vec![Complex::new(0.0, 0.0); nf * k];
        let mut row = vec![Complex::new(0.0, 0.0); k];
        let mut prod = inv.make_input_vec();
        let mut time = inv.make_output_vec();
        for &t in points {
            let a = trunc(t * FPS);
            let (s0, s1) = py_slice(a, a + l as i64, self.m.rows);
            if s1 - s0 < l {
                out.push((0.0, 0.0));
                continue;
            }
            let mut q = self.logz(&self.m.rows_slice(s0, s1))?;
            let mq = mean0(&q);
            for i in 0..q.rows {
                for (v, m) in q.data[i * k..(i + 1) * k].iter_mut().zip(&mq) {
                    *v -= m;
                }
            }
            for c in 0..k {
                buf.iter_mut().for_each(|v| *v = 0.0);
                for i in 0..l {
                    buf[i] = q.data[(l - 1 - i) * k + c] as f64;
                }
                fwd.process(&mut buf, &mut spec).map_err(|e| e.to_string())?;
                for f in 0..nf {
                    fq[f * k + c] = spec[f];
                }
            }
            for f in 0..nf {
                for c in 0..k {
                    let (x, y) = (fo[f * k + c], fq[f * k + c]);
                    row[c] = Complex::new(x.re * y.re - x.im * y.im, x.re * y.im + x.im * y.re);
                }
                prod[f] = pwc(&row);
            }
            // a real signal's spectrum: numpy's irfft ignores the imaginary parts of the first and last bins
            prod[0].im = 0.0;
            prod[nf - 1].im = 0.0;
            inv.process(&mut prod, &mut time).map_err(|e| e.to_string())?;
            let norm = (q.data.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() as f32).sqrt() as f64;
            let (mut best, mut bi) = (f64::NEG_INFINITY, 0usize);
            for (j, e) in energy.iter().enumerate() {
                let v = (time[l - 1 + j] / n as f64) / (norm * e + 1e-9);
                if v > best || (v.is_nan() && !best.is_nan()) {
                    best = v;
                    bi = j;
                    if v.is_nan() {
                        break;
                    }
                }
            }
            out.push((bi as f64 / FPS - t, best));
        }
        Ok(out)
    }

    /// Mix.line_up: the speed search.
    pub fn line_up(&self, o: &Frames, own_bpm: f64, played_bpm: f64, window: (f64, f64)) -> Result<LineUp, String> {
        self.check(o)?;
        let (a, b) = window;
        let points = arange(a, (a + 1.0).max(b - PROBE), STEP);
        let ratio = played_bpm / own_bpm;
        let mut planner = RealFftPlanner::<f64>::new();
        let mut best: Option<LineUp> = None;
        for f in linspace(1.0 - SPEED_SPAN, 1.0 + SPEED_SPAN, SPEED_STEPS) {
            let sp = ratio * f;
            let s = stretch(o, sp);
            let found = self.locate_with(&mut planner, &s, &points)?;
            let offs: Vec<f64> = found.iter().map(|f| f.0).collect();
            let med = median(&offs);
            let good: Vec<bool> = offs.iter().map(|x| (x - med).abs() < AGREE).collect();
            let gp: Vec<f64> = points.iter().zip(&good).filter(|g| *g.1).map(|g| *g.0).collect();
            let span = if gp.is_empty() {
                0.0
            } else {
                gp.iter().cloned().fold(f64::NEG_INFINITY, f64::max) - gp.iter().cloned().fold(f64::INFINITY, f64::min)
            };
            let share = good.iter().filter(|g| **g).count() as f64 / good.len() as f64;
            let gm: Vec<f64> = found.iter().zip(&good).filter(|g| *g.1).map(|g| g.0.1).collect();
            let mean = if gm.is_empty() { 0.0 } else { pw64(&gm) / gm.len() as f64 };
            let score = (share, mean);
            let better = match &best {
                None => true,
                Some(b) => score.0 > b.score.0 || (score.0 == b.score.0 && score.1 > b.score.1),
            };
            if better {
                let go: Vec<f64> = offs.iter().zip(&good).filter(|g| *g.1).map(|g| *g.0).collect();
                best = Some(LineUp {
                    score, speed: sp, offset: if go.is_empty() { med } else { median(&go) },
                    agree: share, span, need_span: 0.0, ok: false, s,
                });
            }
        }
        let mut best = best.expect("13 speeds");
        best.need_span = (0.5 * (b - a - PROBE)).min(60.0);
        best.ok = best.agree >= AGREE_SHARE && best.span >= best.need_span;
        Ok(best)
    }

    /// Mix._frames: S lined up at `off`, as the mix frames x0..x1 (zeros where the original isn't there).
    pub fn frames(&self, s: &Frames, off: f64, x0: f64, x1: f64) -> Frames {
        let (i0, i1) = (trunc(x0 * FPS), trunc(x1 * FPS));
        let sh = (off * FPS).round_ties_even() as i64;
        let rows = (i1 - i0).max(0) as usize;
        let mut data = vec![0f32; rows * s.cols];
        for r in 0..rows {
            let j = i0 + r as i64 + sh;
            if j >= 0 && (j as usize) < s.rows {
                data[r * s.cols..(r + 1) * s.cols].copy_from_slice(s.row(j as usize));
            }
        }
        Frames { rows, cols: s.cols, data }
    }

    /// The mix frames x0..x1 (self.M[int(x0 * FPS):int(x1 * FPS)]).
    pub fn mix_frames(&self, x0: f64, x1: f64) -> Frames {
        let (a, b) = py_slice(trunc(x0 * FPS), trunc(x1 * FPS), self.m.rows);
        self.m.rows_slice(a, b)
    }

    /// blk: the first n // k * k frames in blocks of k, each block's mean, whitened, flattened (as float64).
    pub fn blocks(&self, x: &Frames, n: usize, k: usize) -> Vec<f64> {
        let g = n / k;
        let mut out = Vec::with_capacity(g * x.cols);
        for b in 0..g {
            let mut s = vec![0f32; x.cols];
            for i in 0..k {
                for (a, &v) in s.iter_mut().zip(x.row(b * k + i)) {
                    *a += v;
                }
            }
            out.extend(s.iter().zip(&self.w).map(|(v, w)| ((v / k as f32) * w) as f64));
        }
        out
    }

    /// Mix.gains: NNLS gains of the lined-up originals that best rebuild the mix over x0..x1.
    pub fn gains(&self, x0: f64, x1: f64, parts: &[(&Frames, f64)]) -> Result<Vec<f64>, String> {
        let m = self.mix_frames(x0, x1);
        let n = m.rows;
        if n == 0 || parts.is_empty() {
            return Err("an empty fit".into());
        }
        let k = (n / BLOCKS).max(1);
        let mut cols = Vec::with_capacity(parts.len());
        for (s, off) in parts {
            self.check(s)?;
            let mut x = self.frames(s, *off, x0, x1);
            if x.rows > n {
                x = x.rows_slice(0, n);
            }
            if x.rows < n {
                return Err("fewer original frames than mix frames".into());
            }
            cols.push(self.blocks(&x, n, k));
        }
        let b = self.blocks(&m, n, k);
        Ok(nnls_cols(&cols, &b)?.0)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// NNLS
// ---------------------------------------------------------------------------------------------------------------

const SAFMIN: f64 = f64::MIN_POSITIVE; // dlamch('S')
const EPS: f64 = f64::EPSILON * 0.5; // dlamch('E'): relative machine precision (rounding)

fn dnrm2(x: &[f64]) -> f64 {
    let scale = x.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    if scale == 0.0 || !scale.is_finite() {
        return scale;
    }
    scale * x.iter().map(|v| (v / scale) * (v / scale)).sum::<f64>().sqrt()
}

fn dlapy2(x: f64, y: f64) -> f64 {
    let (xa, ya) = (x.abs(), y.abs());
    let (w, z) = (xa.max(ya), xa.min(ya));
    if z == 0.0 || w > f64::MAX { w } else { w * (1.0 + (z / w) * (z / w)).sqrt() }
}

/// LAPACK dlarfgp: the elementary reflector H with beta >= 0; x (the rest of the vector) becomes v[1..].
fn dlarfgp(alpha: &mut f64, x: &mut [f64]) -> f64 {
    let n = x.len() + 1;
    if n <= 0 {
        return 0.0;
    }
    let mut xnorm = dnrm2(x);
    if xnorm == 0.0 {
        if *alpha >= 0.0 {
            return 0.0;
        }
        x.iter_mut().for_each(|v| *v = 0.0);
        *alpha = -*alpha;
        return 2.0;
    }
    let mut beta = dlapy2(*alpha, xnorm).copysign(*alpha);
    let smlnum = SAFMIN / EPS;
    let mut knt = 0;
    if beta.abs() < smlnum {
        let bignum = 1.0 / smlnum;
        loop {
            knt += 1;
            x.iter_mut().for_each(|v| *v *= bignum);
            beta *= bignum;
            *alpha *= bignum;
            if !(beta.abs() < smlnum && knt < 20) {
                break;
            }
        }
        xnorm = dnrm2(x);
        beta = dlapy2(*alpha, xnorm).copysign(*alpha);
    }
    let savealpha = *alpha;
    *alpha += beta;
    let mut tau;
    if beta < 0.0 {
        beta = -beta;
        tau = -*alpha / beta;
    } else {
        *alpha = xnorm * (xnorm / *alpha);
        tau = *alpha / beta;
        *alpha = -*alpha;
    }
    if tau.abs() <= smlnum {
        if savealpha >= 0.0 {
            tau = 0.0;
        } else {
            tau = 2.0;
            x.iter_mut().for_each(|v| *v = 0.0);
            beta = -savealpha;
        }
    } else {
        let s = 1.0 / *alpha;
        x.iter_mut().for_each(|v| *v *= s);
    }
    for _ in 0..knt {
        beta *= smlnum;
    }
    *alpha = beta;
    tau
}

/// LAPACK dlarf('L', m, 1): c := (I - tau v v') c.
fn dlarf(v: &[f64], tau: f64, c: &mut [f64]) {
    if tau == 0.0 {
        return;
    }
    let w: f64 = v.iter().zip(c.iter()).map(|(a, b)| a * b).sum();
    let t = -tau * w;
    for (ci, vi) in c.iter_mut().zip(v) {
        *ci += vi * t;
    }
}

/// LAPACK dlartgp: a plane rotation with r >= 0.
fn dlartgp(f: f64, g: f64) -> (f64, f64, f64) {
    if g == 0.0 {
        return (1f64.copysign(f), 0.0, f.abs());
    }
    if f == 0.0 {
        return (0.0, 1f64.copysign(g), g.abs());
    }
    let safmn2 = 2f64.powi(((SAFMIN / EPS).ln() / 2f64.ln() / 2.0) as i32);
    let safmx2 = 1.0 / safmn2;
    let (mut f1, mut g1) = (f, g);
    let mut scale = f1.abs().max(g1.abs());
    let (mut cs, mut sn, mut r);
    if scale >= safmx2 {
        let mut count = 0;
        loop {
            count += 1;
            f1 *= safmn2;
            g1 *= safmn2;
            scale = f1.abs().max(g1.abs());
            if !(scale >= safmx2 && count < 20) {
                break;
            }
        }
        r = (f1 * f1 + g1 * g1).sqrt();
        cs = f1 / r;
        sn = g1 / r;
        for _ in 0..count {
            r *= safmx2;
        }
    } else if scale <= safmn2 {
        let mut count = 0;
        loop {
            count += 1;
            f1 *= safmx2;
            g1 *= safmx2;
            scale = f1.abs().max(g1.abs());
            if !(scale <= safmn2) {
                break;
            }
        }
        r = (f1 * f1 + g1 * g1).sqrt();
        cs = f1 / r;
        sn = g1 / r;
        for _ in 0..count {
            r *= safmn2;
        }
    } else {
        r = (f1 * f1 + g1 * g1).sqrt();
        cs = f1 / r;
        sn = g1 / r;
    }
    if r < 0.0 {
        cs = -cs;
        sn = -sn;
        r = -r;
    }
    (cs, sn, r)
}

/// scipy.optimize.nnls(A, b) with A given as its columns: (x, rnorm). Err on too many iterations (scipy raises).
pub fn nnls_cols(cols: &[Vec<f64>], b: &[f64]) -> Result<(Vec<f64>, f64), String> {
    let (m, n) = (b.len(), cols.len());
    if cols.iter().any(|c| c.len() != m) {
        return Err("columns of different lengths".into());
    }
    if cols.iter().flatten().chain(b).any(|v| !v.is_finite()) {
        return Err("array must not contain infs or NaNs".into());
    }
    let mut a: Vec<f64> = cols.iter().flatten().copied().collect(); // column-major, a[i + j*m]
    let mut b = b.to_vec();
    let mut x = vec![0.0; n];
    if m == 0 || n == 0 {
        return Ok((x, 0.0));
    }
    let maxiter = 3 * n;
    let mut w = vec![0.0; n];
    let mut zz = vec![0.0; m];
    let mut idx: Vec<usize> = (0..n).collect();
    let (mut indz, mut iteration, mut izmax, mut jj) = (0usize, 0usize, 0usize, 0usize);
    let mut iz;
    let mut j;
    let mut tau;
    let mut pivot;
    let mut too_many = false;
    'outer: while indz < m.min(n) {
        for i in indz..n {
            let j = idx[i];
            w[j] = (indz..m).map(|r| a[r + j * m] * b[r]).sum();
        }
        loop {
            let mut wmax = 0.0;
            for k in indz..n {
                let j = idx[k];
                if w[j] > wmax {
                    wmax = w[j];
                    izmax = k;
                }
            }
            if wmax <= 0.0 {
                break 'outer;
            }
            iz = izmax;
            j = idx[iz];
            pivot = a[indz + j * m];
            tau = dlarfgp(&mut pivot, &mut a[indz + 1 + j * m..(j + 1) * m]);
            let unorm = if indz > 0 { dnrm2(&a[j * m..j * m + indz]) } else { 0.0 };
            let spacing = if unorm > 0.0 { next_up(unorm) - unorm } else { 0.0 };
            if pivot.abs() > 100.0 * spacing {
                zz.copy_from_slice(&b);
                let pivot2 = a[indz + j * m];
                a[indz + j * m] = 1.0;
                dlarf(&a[indz + j * m..(j + 1) * m], tau, &mut zz[indz..]);
                let ztest = zz[indz] / pivot;
                if ztest > 0.0 {
                    break;
                }
                a[indz + j * m] = pivot2;
            }
            w[j] = 0.0;
        }
        b.copy_from_slice(&zz);
        idx[iz] = idx[indz];
        idx[indz] = j;
        indz += 1;
        if indz < n {
            let v: Vec<f64> = a[indz - 1 + j * m..(j + 1) * m].to_vec();
            for k in indz..n {
                let c = idx[k];
                dlarf(&v, tau, &mut a[indz - 1 + c * m..(c + 1) * m]);
            }
        }
        a[indz - 1 + j * m] = pivot;
        for i in indz..m {
            a[j * m + i] = 0.0;
        }
        w[j] = 0.0;
        solve(&a, m, indz, &idx, &mut zz, &mut jj);
        loop {
            iteration += 1;
            if iteration >= maxiter {
                too_many = true;
                break 'outer;
            }
            let mut alpha = 2.0;
            for ip in 0..indz {
                let k = idx[ip];
                if zz[ip] <= 0.0 {
                    let t = -x[k] / (zz[ip] - x[k]);
                    if alpha > t {
                        alpha = t;
                        jj = ip;
                    }
                }
            }
            if alpha == 2.0 {
                break;
            }
            for ip in 0..indz {
                let k = idx[ip];
                x[k] += alpha * (zz[ip] - x[k]);
            }
            let mut i = idx[jj];
            loop {
                x[i] = 0.0;
                if jj != indz - 1 {
                    jj += 1;
                    for jx in jj..indz {
                        let ii = idx[jx];
                        idx[jx - 1] = ii;
                        let (cc, ss, r) = dlartgp(a[jx - 1 + ii * m], a[jx + ii * m]);
                        a[jx - 1 + ii * m] = r;
                        a[jx + ii * m] = 0.0;
                        for k in 0..n {
                            if k != ii {
                                let t = a[jx - 1 + k * m];
                                a[jx - 1 + k * m] = cc * t + ss * a[jx + k * m];
                                a[jx + k * m] = -ss * t + cc * a[jx + k * m];
                            }
                        }
                        let t = b[jx - 1];
                        b[jx - 1] = cc * t + ss * b[jx];
                        b[jx] = -ss * t + cc * b[jx];
                    }
                }
                indz -= 1;
                idx[indz] = i;
                let mut nobreak = false;
                jj = 0;
                while jj < indz {
                    i = idx[jj];
                    if x[i] <= 0.0 {
                        break;
                    }
                    if jj == indz - 1 {
                        nobreak = true;
                    }
                    jj += 1;
                }
                if nobreak {
                    break;
                }
            }
            zz.copy_from_slice(&b);
            solve(&a, m, indz, &idx, &mut zz, &mut jj);
        }
        for k in 0..indz {
            x[idx[k]] = zz[k];
        }
    }
    if too_many {
        return Err("Maximum number of iterations reached.".into());
    }
    let rnorm = if indz < m { dnrm2(&b[indz..]) } else { 0.0 };
    Ok((x, rnorm))
}

/// The back substitution of __nnls.c (jj is shared with the caller, as in C).
fn solve(a: &[f64], m: usize, indz: usize, idx: &[usize], zz: &mut [f64], jj: &mut usize) {
    for k in 0..indz {
        let ip = indz - 1 - k;
        if k != 0 {
            for i in 0..=ip {
                zz[i] -= a[i + *jj * m] * zz[ip + 1];
            }
        }
        *jj = idx[ip];
        zz[ip] /= a[ip + *jj * m];
    }
}

fn next_up(x: f64) -> f64 {
    f64::from_bits(x.to_bits() + 1) // x > 0, finite
}
