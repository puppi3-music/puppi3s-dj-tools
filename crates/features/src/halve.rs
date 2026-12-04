//! The 2:1 downsampling librosa's CQT does between octaves: `librosa.resample(y, orig_sr=2, target_sr=1,
//! res_type="soxr_hq")`, i.e. libsoxr 0.1.3's high-quality mode through python-soxr 1.1.
//!
//! For a 2:1 ratio soxr's HQ mode is one linear-phase FIR filter: output m = Σ_d h[d]·x[2m − d], with zeros
//! outside the signal and ceil(n/2) outputs. Its 389 taps were measured from soxr's impulse responses (every
//! input phase, averaged over 64 positions) and are a Kaiser-windowed sinc: h[d] = sin(π·FC·d)/(π·d) ·
//! I0(β·√(1 − (d/194.5)²)) / I0(β) for |d| ≤ 194. FC and β were fitted to the measured taps; what is left over
//! (2.5e-9 rms, 2.2e-8 at most) is soxr's own float32 rounding. soxr runs the filter as float32 FFT blocks; here it
//! runs as float64 FFT blocks (overlap-save), so the output is the filter's to float64 rounding. On noise it is
//! within 6e-7 of soxr's (edges and odd lengths included), soxr's float32 rounding again.

use realfft::RealFftPlanner;
use std::f64::consts::PI;

/// Cutoff (cycles per input sample, times 2) and Kaiser β of soxr HQ's 2:1 filter, fitted to its taps.
pub const FC: f64 = 0.4784359125793032;
pub const BETA: f64 = 13.040035743160127;
/// Taps on each side of the centre; the window reaches zero at ±(HALF + 0.5).
pub const HALF: usize = 194;

/// The modified Bessel function I0, from its power series (every term positive, so it converges to f64 rounding).
pub fn bessel_i0(x: f64) -> f64 {
    let q = x * x / 4.0;
    let (mut sum, mut term, mut k) = (1.0f64, 1.0f64, 1.0f64);
    loop {
        term *= q / (k * k);
        sum += term;
        if term < sum * 1e-17 {
            return sum;
        }
        k += 1.0;
    }
}

/// The 2·HALF + 1 taps, h[d] for d = −HALF..=HALF.
pub fn taps() -> Vec<f64> {
    let i0b = bessel_i0(BETA);
    let edge = HALF as f64 + 0.5;
    (-(HALF as i64)..=HALF as i64)
        .map(|d| {
            let x = d as f64;
            let sinc = if d == 0 { FC } else { (PI * FC * x).sin() / (PI * x) };
            let r = x / edge;
            sinc * bessel_i0(BETA * (1.0 - r * r).sqrt()) / i0b
        })
        .collect()
}

/// soxr HQ 2:1 of `x` (ceil(n/2) samples), without librosa's √2 scale.
pub fn halve(x: &[f64]) -> Vec<f64> {
    let m_out = x.len().div_ceil(2);
    if m_out == 0 {
        return Vec::new();
    }
    let h = taps();
    let l = h.len();
    let n = 8192;
    let block = n - l + 1;
    let mut planner = RealFftPlanner::<f64>::new();
    let fwd = planner.plan_fft_forward(n);
    let inv = planner.plan_fft_inverse(n);
    let mut hbuf = fwd.make_input_vec();
    hbuf[..l].copy_from_slice(&h);
    let mut hf = fwd.make_output_vec();
    fwd.process(&mut hbuf, &mut hf).expect("sizes");
    let scale = 1.0 / n as f64;
    for v in hf.iter_mut() {
        *v *= scale;
    }
    // z[k] = Σ_t h[t]·x[k − t] (t = d + HALF), so output m = z[2m + HALF]
    let (k_first, k_last) = (HALF, 2 * (m_out - 1) + HALF);
    let mut out = Vec::with_capacity(m_out);
    let mut buf = fwd.make_input_vec();
    let mut spec = fwd.make_output_vec();
    let mut res = inv.make_output_vec();
    let mut s = k_first;
    while s <= k_last {
        // buf[j] = x[s − (l − 1) + j]; circular result j ≥ l − 1 is z[s − (l − 1) + j]
        for (j, v) in buf.iter_mut().enumerate() {
            let i = s as isize - (l as isize - 1) + j as isize;
            *v = if i >= 0 && (i as usize) < x.len() { x[i as usize] } else { 0.0 };
        }
        fwd.process(&mut buf, &mut spec).expect("sizes");
        for (a, b) in spec.iter_mut().zip(&hf) {
            *a *= *b;
        }
        spec[0].im = 0.0;
        spec[n / 2].im = 0.0;
        inv.process(&mut spec, &mut res).expect("sizes");
        // the k in [s, s + block) wanted: k ≡ HALF (mod 2)
        let mut k = s + ((s + HALF) % 2);
        while k < s + block && k <= k_last {
            out.push(res[l - 1 + (k - s)]);
            k += 2;
        }
        s += block;
    }
    debug_assert_eq!(out.len(), m_out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn i0_matches_known_values() {
        assert!((bessel_i0(0.0) - 1.0).abs() < 1e-16);
        assert!((bessel_i0(1.0) - 1.2660658777520084).abs() < 1e-15);
        assert!((bessel_i0(10.0) / 2815.716628466254 - 1.0).abs() < 1e-14);
    }

    #[test]
    fn taps_sum_to_one_and_are_symmetric() {
        let h = taps();
        assert_eq!(h.len(), 389);
        assert!((h.iter().sum::<f64>() - 1.0).abs() < 1e-6);
        assert!((h[HALF] - 0.4784359125793032).abs() < 1e-15 && (h[0] - h[388]).abs() < 1e-18);
    }

    #[test]
    fn halve_is_the_direct_convolution() {
        let x: Vec<f64> = (0..20001).map(|k| ((k * 7919) % 1000) as f64 / 500.0 - 1.0).collect();
        let y = halve(&x);
        assert_eq!(y.len(), 10001);
        let h = taps();
        for &m in &[0usize, 1, 96, 97, 3901, 3902, 3903, 7000, 9999, 10000] {
            let mut z = 0.0;
            for (t, &ht) in h.iter().enumerate() {
                let i = 2 * m as isize - (t as isize - HALF as isize);
                if i >= 0 && (i as usize) < x.len() {
                    z += ht * x[i as usize];
                }
            }
            assert!((z - y[m]).abs() < 1e-12, "m {m}: {z} vs {}", y[m]);
        }
        assert!(halve(&[]).is_empty() && halve(&[1.0]).len() == 1);
    }
}
