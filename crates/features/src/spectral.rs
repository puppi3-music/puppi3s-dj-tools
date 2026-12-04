//! Windows and librosa's STFT.

use realfft::RealFftPlanner;
pub use realfft::num_complex::Complex;
use std::f64::consts::PI;

pub type C64 = Complex<f64>;

/// scipy.signal.get_window("hann", n), the periodic window librosa asks for: 0.5 + 0.5·cos(angle) with the angles
/// of numpy's linspace(-π, π, n + 1) (k·step + start), the last one left out.
pub fn hann(n: usize) -> Vec<f64> {
    let step = (PI - -PI) / n as f64;
    (0..n).map(|k| 0.5 + 0.5 * (k as f64 * step + -PI).cos()).collect()
}

/// Number of frames of librosa.stft(center=True) for `n` samples.
pub fn stft_frames(n: usize, n_fft: usize, hop: usize) -> usize {
    1 + (n + 2 * (n_fft / 2) - n_fft) / hop
}

/// librosa.stft(y, n_fft, hop_length, window, center=True, pad_mode="constant"): frame t is
/// y[t·hop − n_fft/2 ..][..n_fft] (zeros outside the signal) times the window, through a real FFT.
/// Returns (frames, bins = n_fft/2 + 1, the spectrum frame after frame).
pub fn stft(y: &[f64], n_fft: usize, hop: usize, window: &[f64]) -> (usize, usize, Vec<C64>) {
    assert_eq!(window.len(), n_fft);
    let frames = stft_frames(y.len(), n_fft, hop);
    let bins = n_fft / 2 + 1;
    let r2c = RealFftPlanner::<f64>::new().plan_fft_forward(n_fft);
    let mut input = r2c.make_input_vec();
    let mut scratch = r2c.make_scratch_vec();
    let mut out = vec![C64::new(0.0, 0.0); frames * bins];
    let pad = (n_fft / 2) as isize;
    for t in 0..frames {
        let start = (t * hop) as isize - pad;
        for (j, v) in input.iter_mut().enumerate() {
            let i = start + j as isize;
            *v = if i >= 0 && (i as usize) < y.len() { y[i as usize] * window[j] } else { 0.0 };
        }
        r2c.process_with_scratch(&mut input, &mut out[t * bins..(t + 1) * bins], &mut scratch)
            .expect("buffer sizes");
    }
    (frames, bins, out)
}

/// numpy.fft.rfftfreq(n_fft, 1 / sr), as librosa.fft_frequencies makes them.
pub fn fft_frequencies(sr: f64, n_fft: usize) -> Vec<f64> {
    let val = 1.0 / (n_fft as f64 * (1.0 / sr));
    (0..n_fft / 2 + 1).map(|k| k as f64 * val).collect()
}

/// numpy.round / Python round: halves to even.
pub fn round_half_even(x: f64) -> f64 {
    x.round_ties_even()
}

/// Mean of a slice (numpy's mean; NaN for an empty one, as numpy gives with a warning).
pub fn mean(x: &[f64]) -> f64 {
    x.iter().sum::<f64>() / x.len() as f64
}

/// Index of the first largest value (numpy.argmax).
pub fn argmax(x: &[f64]) -> usize {
    let mut best = 0;
    for (i, &v) in x.iter().enumerate() {
        if v > x[best] {
            best = i;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hann_is_periodic() {
        let w = hann(8);
        assert!((w[0]).abs() < 1e-15 && (w[4] - 1.0).abs() < 1e-15 && (w[2] - 0.5).abs() < 1e-15);
        assert!((w[1] - w[7]).abs() < 1e-15);
    }

    #[test]
    fn stft_of_a_tone() {
        let n_fft = 64;
        let y: Vec<f64> = (0..640).map(|k| (2.0 * PI * 8.0 * k as f64 / 64.0).cos()).collect();
        let (frames, bins, s) = stft(&y, n_fft, 16, &vec![1.0; n_fft]);
        assert_eq!((frames, bins), (41, 33));
        let mid = &s[20 * bins..21 * bins];
        assert!((mid[8].norm() - 32.0).abs() < 1e-9 && mid[3].norm() < 1e-9);
    }

    #[test]
    fn rounds_half_to_even() {
        assert_eq!((round_half_even(2.5), round_half_even(3.5), round_half_even(-0.5)), (2.0, 4.0, -0.0));
    }
}
