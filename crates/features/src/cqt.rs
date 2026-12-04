//! librosa 0.10.2's `cqt` (through `vqt` with gamma 0): defaults window "hann", filter_scale 1, norm 1,
//! sparsity 0.01, scale True, pad_mode "constant", res_type "soxr_hq", tuning 0.
//!
//! The filter bank is built as librosa builds it, rounded where librosa rounds it (each wavelet to complex64, its
//! FFT's kept entries to complex64), so the filters are the ones KeyCNN was trained on. The signal path (each
//! octave's STFT, the filter products, the 2:1 downsampling between octaves, `halve`) runs in f64 where librosa
//! runs complex64.

use crate::halve::halve;
use crate::spectral::{C64, hann, stft};
use rustfft::FftPlanner;
use std::f64::consts::PI;

/// librosa.filters.WINDOW_BANDWIDTHS["hann"]
const HANN_BANDWIDTH: f64 = 1.50018310546875;

fn c32(v: C64) -> C64 {
    C64::new(v.re as f32 as f64, v.im as f32 as f64)
}

/// librosa.interval_frequencies(n_bins, fmin, "equal", bins_per_octave): fmin · 2^octave · 2^(j / bpo).
pub fn frequencies(fmin: f64, n_bins: usize, bpo: usize) -> Vec<f64> {
    let ratios: Vec<f64> = (0..bpo).map(|j| 2f64.powf((0.0 + j as f64) / bpo as f64)).collect();
    (0..n_bins).map(|k| (2f64.powi((k / bpo) as i32) * ratios[k % bpo]) * fmin).collect()
}

/// librosa.filters._relative_bandwidth
pub fn relative_bandwidth(freqs: &[f64]) -> Vec<f64> {
    let n = freqs.len();
    let logf: Vec<f64> = freqs.iter().map(|f| f.log2()).collect();
    let mut bpo = vec![0.0; n];
    bpo[0] = 1.0 / (logf[1] - logf[0]);
    bpo[n - 1] = 1.0 / (logf[n - 1] - logf[n - 2]);
    for k in 1..n - 1 {
        bpo[k] = 2.0 / (logf[k + 1] - logf[k - 1]);
    }
    bpo.iter().map(|b| (2f64.powf(2.0 / b) - 1.0) / (2f64.powf(2.0 / b) + 1.0)).collect()
}

/// librosa.filters.wavelet_lengths (gamma 0, filter_scale 1): Q·sr / f with Q = 1 / alpha.
fn lengths(freqs: &[f64], alpha: &[f64], sr: f64) -> Vec<f64> {
    freqs.iter().zip(alpha).map(|(f, a)| (1.0 / a) * sr / (f + 0.0 / a)).collect()
}

/// One octave's filters in the frequency domain (librosa's __vqt_filter_fft, then sparsify_rows): n_fft and,
/// per filter, its kept (bin, value) entries.
pub fn filter_fft(sr: f64, freqs: &[f64], alpha: &[f64]) -> (usize, Vec<Vec<(usize, C64)>>) {
    let lens = lengths(freqs, alpha, sr);
    let max_len = lens.iter().cloned().fold(f64::MIN, f64::max);
    let n_fft = 2f64.powf(max_len.log2().ceil()) as usize;
    let fft = FftPlanner::<f64>::new().plan_fft_forward(n_fft);
    let mut rows = Vec::with_capacity(freqs.len());
    for (&ilen, &freq) in lens.iter().zip(freqs) {
        // librosa.filters.wavelet: np.arange(-ilen // 2, ilen // 2) · 2π·f / sr, hann window, unit L1 norm
        let (start, stop) = ((-ilen / 2.0).floor(), (ilen / 2.0).floor());
        let count = (stop - start) as usize;
        let w = hann(count);
        let mut sig: Vec<C64> = (0..count)
            .map(|j| {
                let a = (start + j as f64) * 2.0 * PI * freq / sr;
                C64::new(a.cos() * w[j], a.sin() * w[j])
            })
            .collect();
        let norm: f64 = sig.iter().map(|z| z.re.hypot(z.im)).sum();
        if norm >= f64::MIN_POSITIVE {
            let inv = 1.0 / norm; // numpy's complex / real: times the reciprocal
            for z in sig.iter_mut() {
                *z = C64::new(z.re * inv, z.im * inv);
            }
        }
        // pad_center into n_fft, complex64, then basis *= length / n_fft (rounded to complex64 again)
        let lpad = (n_fft - count) / 2;
        let f = ilen / n_fft as f64;
        let mut buf = vec![C64::new(0.0, 0.0); n_fft];
        for (j, z) in sig.iter().enumerate() {
            let z = c32(*z);
            buf[lpad + j] = c32(C64::new(z.re * f, z.im * f));
        }
        fft.process(&mut buf);
        // util.sparsify_rows(quantile=0.01): drop the smallest entries holding 1% of the row's magnitude
        let half = &buf[..n_fft / 2 + 1];
        let mags: Vec<f64> = half.iter().map(|z| z.re.hypot(z.im)).collect();
        let total: f64 = mags.iter().sum();
        let mut sorted = mags.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let mut cum = 0.0;
        let mut j = 0;
        for (i, m) in sorted.iter().enumerate() {
            cum += m / total;
            if cum >= 0.01 {
                j = i;
                break;
            }
        }
        let threshold = sorted[j];
        rows.push(
            half.iter().zip(&mags).enumerate().filter(|(_, (_, m))| **m >= threshold).map(|(b, (z, _))| (b, c32(*z))).collect(),
        );
    }
    (n_fft, rows)
}

/// The number of times 2 divides x (librosa's __num_two_factors).
fn two_factors(mut x: usize) -> i64 {
    if x == 0 {
        return 0;
    }
    let mut n = 0;
    while x % 2 == 0 {
        n += 1;
        x /= 2;
    }
    n
}

/// |librosa.cqt(y, sr, hop_length, fmin, n_bins, bins_per_octave)|: (n_bins, frames, magnitudes bin after bin).
pub fn cqt_magnitude(y: &[f32], sr: f64, hop: usize, fmin: f64, n_bins: usize, bpo: usize)
    -> Result<(usize, usize, Vec<f64>), String> {
    if n_bins < 2 || bpo == 0 || hop == 0 {
        return Err("cqt: n_bins >= 2, bins_per_octave and hop_length > 0 needed".into());
    }
    let n_octaves = n_bins.div_ceil(bpo);
    let n_filters = bpo.min(n_bins);
    let freqs = frequencies(fmin, n_bins, bpo);
    let alpha = relative_bandwidth(&freqs);
    let cutoff = freqs.iter().zip(&alpha).map(|(f, a)| f * (1.0 + 0.5 * HANN_BANDWIDTH / (1.0 / a)) + 0.5 * 0.0)
        .fold(f64::MIN, f64::max);
    let nyquist = sr / 2.0;
    if cutoff > nyquist {
        return Err(format!("cqt: filters up to {cutoff} Hz exceed the Nyquist frequency {nyquist}"));
    }
    // librosa's early downsampling: not needed (and not ported) for KeyCNN's settings
    let early1 = ((nyquist / cutoff).log2().ceil() as i64 - 1 - 1).max(0);
    let early2 = (two_factors(hop) - n_octaves as i64 + 1).max(0);
    if early1.min(early2) > 0 {
        return Err("cqt: settings that need librosa's early downsampling are not ported".into());
    }
    let mut my_y: Vec<f64> = y.iter().map(|&v| v as f64).collect();
    let (mut my_sr, mut my_hop) = (sr, hop);
    let mut resp: Vec<(usize, usize, Vec<C64>)> = Vec::new(); // (rows, frames, row after row)
    for i in 0..n_octaves {
        let hi = n_bins as isize - (n_filters * i) as isize;
        let lo = (n_bins as isize - (n_filters * (i + 1)) as isize).max(0);
        let (lo, hi) = (lo as usize, hi as usize);
        let (n_fft, basis) = filter_fft(my_sr, &freqs[lo..hi], &alpha[lo..hi]);
        let scale = (sr / my_sr).sqrt();
        let (frames, bins, d) = stft(&my_y, n_fft, my_hop, &vec![1.0; n_fft]);
        let mut out = vec![C64::new(0.0, 0.0); basis.len() * frames];
        for t in 0..frames {
            let col = &d[t * bins..(t + 1) * bins]; // frame by frame, so each stays in cache for every filter
            for (r, row) in basis.iter().enumerate() {
                let mut acc = C64::new(0.0, 0.0);
                for &(b, v) in row {
                    acc += v * col[b];
                }
                out[r * frames + t] = acc * scale;
            }
        }
        resp.push((basis.len(), frames, out));
        if i + 1 < n_octaves && my_hop % 2 == 0 {
            my_hop /= 2;
            my_sr /= 2.0;
            let s2 = 1.0 / 0.5f64.sqrt(); // resample(..., scale=True): / sqrt(1/2)
            my_y = halve(&my_y).into_iter().map(|v| v * s2).collect();
        }
    }
    // __trim_stack: octaves from the top down, cut to the shortest; then / sqrt(length at sr) (scale=True)
    let max_col = resp.iter().map(|r| r.1).min().unwrap_or(0);
    let lens = lengths(&freqs, &alpha, sr);
    let mut mag = vec![0.0; n_bins * max_col];
    let mut end = n_bins;
    for (rows, frames, out) in &resp {
        let take = (*rows).min(end);
        for r in 0..take {
            let src = rows - take + r;
            let dst = end - take + r;
            let s = 1.0 / lens[dst].sqrt();
            for t in 0..max_col {
                let z = out[src * frames + t];
                mag[dst * max_col + t] = z.re.hypot(z.im) * s;
            }
        }
        end -= take;
    }
    Ok((n_bins, max_col, mag))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keycnn_frequencies() {
        let f = frequencies(65.0, 105, 24);
        assert_eq!(f[0], 65.0);
        assert_eq!(f[24], 130.0);
        assert!((f[104] / (65.0 * 2f64.powf(104.0 / 24.0)) - 1.0).abs() < 1e-15);
    }

    #[test]
    fn a_tone_peaks_in_its_bin() {
        let sr = 44100.0;
        let f0 = 65.0 * 2f64.powf(50.0 / 24.0); // bin 50
        let y: Vec<f32> = (0..(sr as usize * 6)).map(|k| (2.0 * PI * f0 * k as f64 / sr).sin() as f32).collect();
        let (bins, frames, m) = cqt_magnitude(&y, sr, 8820, 65.0, 105, 24).unwrap();
        assert_eq!((bins, frames), (105, 31));
        let t = 15;
        let col: Vec<f64> = (0..bins).map(|b| m[b * frames + t]).collect();
        let peak = crate::spectral::argmax(&col);
        assert_eq!(peak, 50);
    }
}
