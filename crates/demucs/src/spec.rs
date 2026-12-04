//! HTDemucs._spec and _ispec (demucs 4.0.1, cac=True) as torch.stft / torch.istft compute them (center, reflect,
//! normalized, periodic Hann of n_fft), in f64 then f32 for the network.

use std::f64::consts::PI;
use std::sync::OnceLock;

use realfft::RealFftPlanner;

pub const NFFT: usize = 4096;
pub const HOP: usize = 1024;
/// n_fft / 2 + 1 bins, the last dropped
pub const BINS: usize = NFFT / 2;

fn window() -> &'static [f64] {
    static W: OnceLock<Vec<f64>> = OnceLock::new();
    W.get_or_init(|| (0..NFFT).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / NFFT as f64).cos()).collect())
}

/// F.pad(x, (l, r), mode="reflect") (the edge sample not repeated); both pads shorter than x.
fn reflect(x: &[f64], l: usize, r: usize) -> Vec<f64> {
    let n = x.len();
    assert!(l < n && r < n, "reflect pad longer than the signal");
    let mut v = Vec::with_capacity(n + l + r);
    v.extend((1..=l).rev().map(|i| x[i]));
    v.extend_from_slice(x);
    v.extend((0..r).map(|i| x[n - 2 - i]));
    v
}

/// _spec(x) packed as _magnitude does: [L.re, L.im, R.re, R.im] x BINS x frames (flat), and the frame count
/// ceil(len / hop).
pub fn spec(x: &[Vec<f32>; 2]) -> (Vec<f32>, usize) {
    let n = x[0].len();
    let le = n.div_ceil(HOP);
    let pad = HOP / 2 * 3;
    let w = window();
    let mut planner = RealFftPlanner::<f64>::new();
    let fft = planner.plan_fft_forward(NFFT);
    let mut buf = fft.make_input_vec();
    let mut z = fft.make_output_vec();
    let norm = 1.0 / (NFFT as f64).sqrt();
    let mut out = vec![0f32; 4 * BINS * le];
    for (c, ch) in x.iter().enumerate() {
        let xd: Vec<f64> = ch.iter().map(|&v| v as f64).collect();
        // pad1d(x, (pad, pad + le*hl - n), reflect), then torch.stft's center pad of n_fft/2
        let p = reflect(&reflect(&xd, pad, pad + le * HOP - n), NFFT / 2, NFFT / 2);
        // frames 2 .. 2 + le of the stft
        for t in 0..le {
            let s = (t + 2) * HOP;
            for (i, b) in buf.iter_mut().enumerate() {
                *b = p[s + i] * w[i];
            }
            fft.process(&mut buf, &mut z).expect("fft");
            for f in 0..BINS {
                out[((2 * c) * BINS + f) * le + t] = (z[f].re * norm) as f32;
                out[((2 * c + 1) * BINS + f) * le + t] = (z[f].im * norm) as f32;
            }
        }
    }
    (out, le)
}

/// _mask (cac) then _ispec(z, length) on one stem's packed output [4][BINS][frames]: the two channels.
pub fn ispec(m: &[f32], frames: usize, length: usize) -> [Vec<f32>; 2] {
    let pad = HOP / 2 * 3;
    let le = HOP * length.div_ceil(HOP) + 2 * pad;
    let nf = frames + 4; // F.pad(z, (2, 2)) in time
    let w = window();
    let mut planner = RealFftPlanner::<f64>::new();
    let ifft = planner.plan_fft_inverse(NFFT);
    let mut spec = ifft.make_input_vec();
    let mut buf = ifft.make_output_vec();
    // torch.istft(normalized): frames * sqrt(n_fft), irfft's 1/n_fft
    let scale = (NFFT as f64).sqrt() / NFFT as f64;
    let total = NFFT + HOP * (nf - 1);
    let mut env = vec![0f64; total];
    for t in 0..nf {
        for i in 0..NFFT {
            env[t * HOP + i] += w[i] * w[i];
        }
    }
    std::array::from_fn(|c| {
        let mut y = vec![0f64; total];
        for t in 0..nf {
            for s in spec.iter_mut() {
                *s = realfft::num_complex::Complex::new(0.0, 0.0);
            }
            if (2..2 + frames).contains(&t) {
                let tt = t - 2;
                for f in 0..BINS {
                    let re = m[((2 * c) * BINS + f) * frames + tt] as f64;
                    let im = m[((2 * c + 1) * BINS + f) * frames + tt] as f64;
                    spec[f] = realfft::num_complex::Complex::new(re, im);
                }
                // irfft ignores the imaginary parts of the DC and Nyquist bins, as torch's does
                spec[0].im = 0.0;
                ifft.process(&mut spec, &mut buf).expect("ifft");
                for i in 0..NFFT {
                    y[t * HOP + i] += buf[i] * scale * w[i];
                }
            }
        }
        // center: drop n_fft/2; istft(length=le); then [pad : pad + length]
        let off = NFFT / 2;
        (0..length)
            .map(|i| {
                let k = off + pad + i;
                debug_assert!(pad + i < le);
                let e = env[k];
                (if e > 1e-11 { y[k] / e } else { y[k] }) as f32
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// _ispec(_spec(x)) gives x back away from the ends (the mask an identity): the pads, frames and window envelope
    /// line up. _ispec zero-pads the two frames at each end, so the first and last pad (1536) samples can't.
    #[test]
    fn spec_round_trip() {
        for n in [5000usize, 343980, 44100 * 3 + 7] {
            let x: [Vec<f32>; 2] = std::array::from_fn(|c| (0..n).map(|i| ((i * (c + 3)) as f32 * 0.013).sin() * 0.5).collect());
            let (m, frames) = spec(&x);
            assert_eq!(frames, n.div_ceil(HOP));
            let y = ispec(&m, frames, n);
            let edge = 2048;
            for c in 0..2 {
                let err = x[c][edge..n - edge].iter().zip(&y[c][edge..n - edge]).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
                assert!(err < 1e-5, "n {n} channel {c}: max error {err}");
            }
        }
    }

    #[test]
    fn reflect_pad_as_torch() {
        assert_eq!(reflect(&[1.0, 2.0, 3.0, 4.0], 2, 3), vec![3.0, 2.0, 1.0, 2.0, 3.0, 4.0, 3.0, 2.0, 1.0]);
    }
}
