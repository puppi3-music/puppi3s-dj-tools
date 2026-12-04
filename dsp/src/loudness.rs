//! EBU R128 loudness: Essentia's LoudnessEBUR128 (streaming/loudnessebur128.cpp, loudnessebur128filter.cpp)
//! with its defaults (hopSize 0.1 s, startAtZero false = frames start at sample 0).

use rayon::prelude::*;

/// How the float maths is contracted into fused multiply-adds. A C++ compiler may fuse `a*b + c` into
/// one FMA (one rounding instead of two) depending on the platform and flags, which changes the last bit.
/// `Plain` is two roundings; the `Fma*` variants are the fusions a compiler can choose.
#[derive(Clone, Copy, PartialEq)]
pub enum Contract {
    Plain,
    FmaBx,  // b*x - a*y  ->  fma(b, x, -(a*y))
    FmaAy,  // b*x - a*y  ->  fma(-a, y, b*x)
}

/// K-weighting: Essentia's two biquads (shelf, then RLB high-pass) multiplied into one 4th-order IIR,
/// in float, as LoudnessEBUR128Filter::configure does.
fn k_weighting(sr: f64, fma_coeffs: bool) -> ([f32; 5], [f32; 5]) {
    use std::f64::consts::PI;
    let f0 = 1681.974450955533;
    let g = 3.999843853973347;
    let q = 0.7071752369554196;
    let k = (PI * f0 / sr).tan();
    let vh = 10f64.powf(g / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let b1 = [((vh + vb * k / q + k * k) / a0) as f32, (2.0 * (k * k - vh) / a0) as f32, ((vh - vb * k / q + k * k) / a0) as f32];
    let a1 = [1f32, (2.0 * (k * k - 1.0) / a0) as f32, ((1.0 - k / q + k * k) / a0) as f32];
    let f0 = 38.13547087602444;
    let q = 0.5003270373238773;
    let k = (PI * f0 / sr).tan();
    let b2 = [1f32, -2.0, 1.0];
    let a2 = [1f32, (2.0 * (k * k - 1.0) / (1.0 + k / q + k * k)) as f32, ((1.0 - k / q + k * k) / (1.0 + k / q + k * k)) as f32];

    // sum of two / three float products, left to right; with fma_coeffs the later product is fused
    let s2 = |p: f32, x: f32, y: f32| if fma_coeffs { x.mul_add(y, p) } else { p + x * y };
    let mul2 = |a: [f32; 3], b: [f32; 3]| -> [f32; 5] {
        [
            a[0] * b[0],
            s2(a[0] * b[1], a[1], b[0]),
            s2(s2(a[0] * b[2], a[1], b[1]), a[2], b[0]),
            s2(a[1] * b[2], a[2], b[1]),
            a[2] * b[2],
        ]
    };
    let b = mul2(b1, b2);
    let a = mul2(a1, a2);
    // IIR::configure normalises by a[0] (= 1, so exact)
    let n = a[0];
    (b.map(|v| v / n), a.map(|v| v / n))
}

#[inline(always)]
fn flush_subnormal(x: f32) -> f32 {
    if x.is_subnormal() { 0.0 } else { x }
}

/// Essentia's IIR (Direct Form II transposed, state line of 5, subnormals flushed), one channel.
fn iir(x: impl Iterator<Item = f32>, b: &[f32; 5], a: &[f32; 5], c: Contract, out: &mut Vec<f32>) {
    let mut s = [0f32; 5];
    for xn in x {
        let y = match c {
            Contract::Plain => b[0] * xn + s[0],
            _ => b[0].mul_add(xn, s[0]),
        };
        for k in 1..5 {
            let t = match c {
                Contract::Plain => b[k] * xn - a[k] * y,
                Contract::FmaBx => b[k].mul_add(xn, -(a[k] * y)),
                Contract::FmaAy => (-a[k]).mul_add(y, b[k] * xn),
            };
            s[k - 1] = t + s[k];
        }
        for k in 1..5 {
            s[k - 1] = flush_subnormal(s[k - 1]);
        }
        out.push(y);
    }
}

/// Start positions of FrameCutter's frames (startFromZero = true, lastFrameToEndOfFile = false): full
/// frames while one fits with room to spare, then one last zero-padded frame.
fn frame_starts(n: usize, frame: usize, hop: usize) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut s = 0usize;
    loop {
        starts.push(s);
        if frame >= n - s {
            break; // acquireSize >= available: this is the last frame
        }
        s += hop;
        if s >= n {
            break;
        }
    }
    starts
}

/// Essentia's mean(): a float sum in order (the 8-way unroll still adds one value at a time), divided
/// by the full frame size; zero padding adds nothing.
fn frame_means(p: &[f32], frame: usize, hop: usize) -> Vec<f32> {
    frame_starts(p.len(), frame, hop)
        .into_par_iter()
        .map(|s| {
            let end = (s + frame).min(p.len());
            let mut sum = 0f32;
            for &v in &p[s..end] {
                sum += v;
            }
            sum / frame as f32
        })
        .collect()
}

fn power_to_lufs(p: f32) -> f32 {
    // Real power2loudness(Real power) { return 10 * log10(power) - 0.691; }  (the subtraction is double)
    ((10.0f32 * p.log10()) as f64 - 0.691) as f32
}

fn gated_mean(p: &[f32], threshold: f32) -> (f32, usize) {
    let (mut sum, mut n) = (0f32, 0usize);
    for &v in p {
        if v >= threshold {
            sum += v;
            n += 1;
        }
    }
    (sum, n)
}

pub struct Loudness {
    pub short_term: Vec<f32>,
    pub integrated: f32,
    pub range: f32,
}

pub fn ebur128(left: &[f32], right: &[f32], sr: f64, c: Contract, fma_coeffs: bool) -> Loudness {
    let (b, a) = k_weighting(sr, fma_coeffs);
    let (mut yl, mut yr) = (Vec::with_capacity(left.len()), Vec::with_capacity(right.len()));
    rayon::join(
        || iir(left.iter().copied(), &b, &a, c, &mut yl),
        || iir(right.iter().copied(), &b, &a, c, &mut yr),
    );
    // UnaryOperatorStream "square" on each channel, then BinaryOperatorStream "add"
    let power: Vec<f32> = yl.par_iter().zip(yr.par_iter()).map(|(&l, &r)| l * l + r * r).collect();
    drop((yl, yr));

    let hop = (0.1 * sr).round() as usize;
    let short_frame = (3.0 * sr) as usize; // int(3 * sampleRate): truncated, not rounded
    let block = (0.4 * sr).round() as usize;
    let (short_p, block_p) = rayon::join(|| frame_means(&power, short_frame, hop), || frame_means(&power, block, hop));

    // loudness2power(-70.): pow in double, returned as float
    let abs_thr = 10f64.powf((-70.0f32 as f64 + 0.691) / 10.0) as f32;

    // integrated: absolute gate, then relative gate 10 LU below
    let (sum, n) = gated_mean(&block_p, abs_thr);
    let thr = if n > 0 { (sum / n as f32 / 10.0).max(abs_thr) } else { abs_thr };
    let (sum, n) = gated_mean(&block_p, thr);
    let integrated = power_to_lufs(if n > 0 { sum / n as f32 } else { abs_thr });

    // loudness range from the short-term powers: absolute gate, relative gate 20 LU below, 10th-95th pct
    let (sum, n) = gated_mean(&short_p, abs_thr);
    let thr = if n > 0 { (sum / n as f32 / 100.0).max(abs_thr) } else { abs_thr };
    let mut gated: Vec<f32> = short_p.iter().copied().filter(|&v| v >= thr).collect();
    let range = if gated.is_empty() {
        0.0
    } else {
        gated.sort_by(|x, y| x.partial_cmp(y).unwrap());
        let hi = (0.95 * (gated.len() - 1) as f64).round() as usize;
        let lo = (0.1 * (gated.len() - 1) as f64).round() as usize;
        power_to_lufs(gated[hi]) - power_to_lufs(gated[lo])
    };

    // short-term loudness: log10 with Essentia's 1e-30 cutoff, *10, then + (-0.691) in float
    let cutoff = 1e-30f32;
    let short_term = short_p
        .iter()
        .map(|&p| {
            let l = if p < cutoff { cutoff.log10() } else { p.log10() };
            l * 10.0 + (-0.691f32)
        })
        .collect();
    Loudness { short_term, integrated, range }
}
