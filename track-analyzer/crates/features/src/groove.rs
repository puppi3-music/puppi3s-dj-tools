//! groove_genre.analyze_window: the structural features of one window (ideally 20-60 s of groove) of mono
//! 22.05 kHz audio. Operation for operation as the numpy code, in f64 where that runs float32.

use crate::chroma::chroma;
use crate::hpss::hpss;
use crate::spectral::{argmax, fft_frequencies, hann, mean, round_half_even, stft};
use std::f64::consts::PI;

pub const SR: f64 = 22050.0;
pub const HOP: usize = 256;
pub const NFFT: usize = 2048;
/// Feature frames per second.
pub const FR: f64 = SR / HOP as f64;

/// What analyze_window returns.
#[derive(Debug, Clone)]
pub struct Window {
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
    pub minor: bool,
    pub key_conf: f64,
    pub melodic_ratio: f64,
    pub kick: Vec<f64>,
    pub bass: Vec<f64>,
    pub hats: Vec<f64>,
}

/// The spectra analyze_window works on: |STFT|, its harmonic and percussive parts (bin after bin) and the chroma
/// of the harmonic power. (bins, frames, S, H, P, chroma)
pub fn spectra(y: &[f32]) -> (usize, usize, Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
    let yd: Vec<f64> = y.iter().map(|&v| v as f64).collect();
    let (frames, bins, d) = stft(&yd, NFFT, HOP, &hann(NFFT));
    let mut s = vec![0.0; bins * frames];
    for t in 0..frames {
        for b in 0..bins {
            let z = d[t * bins + b];
            s[b * frames + t] = z.re.hypot(z.im);
        }
    }
    let (h, p) = hpss(&s, bins, frames);
    let h2: Vec<f64> = h.iter().map(|v| v * v).collect();
    let c = chroma(&h2, bins, frames, SR);
    (bins, frames, s, h, p, c)
}

/// Σ over the bins with lo <= f < hi of a power spectrogram, per frame (groove_genre._band).
fn band(x2: &[f64], freqs: &[f64], frames: usize, lo: f64, hi: f64) -> Vec<f64> {
    let mut out = vec![0.0; frames];
    for (b, &f) in freqs.iter().enumerate() {
        if f >= lo && f < hi {
            for (o, v) in out.iter_mut().zip(&x2[b * frames..(b + 1) * frames]) {
                *o += v;
            }
        }
    }
    out
}

/// Mean of `env` per `nb` bins of its position within each period (groove_genre._fold).
fn fold(env: &[f64], period: f64, phase: f64, nb: usize) -> Vec<f64> {
    let mut sum = vec![0.0; nb];
    let mut cnt = vec![0usize; nb];
    for (i, &v) in env.iter().enumerate() {
        let t = (i as f64 - phase).rem_euclid(period) / period;
        let idx = ((t * nb as f64) as usize).min(nb - 1);
        sum[idx] += v;
        cnt[idx] += 1;
    }
    sum.iter().zip(&cnt).map(|(s, &c)| s / c.max(1) as f64).collect()
}

fn onsets(env: &[f64]) -> Vec<f64> {
    let mut prev = 0.0;
    env.iter()
        .map(|&v| {
            let l = (v * 1e3).ln_1p();
            let d = (l - prev).max(0.0);
            prev = l;
            d
        })
        .collect()
}

/// numpy.arange(start, stop, step) for floats: start + i·(second − first).
fn arange(start: f64, stop: f64, step: f64) -> Vec<f64> {
    let len = ((stop - start) / step).ceil().max(0.0) as usize;
    let delta = (start + step) - start;
    (0..len).map(|i| if i == 0 { start } else { start + i as f64 * delta }).collect()
}

/// groove_genre.estimate_tempo: (bpm, contrast). A coarse autocorrelation estimate, refined by beat-fold contrast.
pub fn estimate_tempo(env: &[f64], hint: Option<f64>) -> (f64, f64) {
    let (mut lo, mut hi) = (60.0, 200.0);
    let prefer = (110.0, 180.0);
    let n = env.len();
    let m = mean(env);
    let o: Vec<f64> = env.iter().map(|v| v - m).collect();
    if let Some(h) = hint.filter(|&h| h != 0.0) {
        (lo, hi) = (h * 0.97, h * 1.03);
    }
    let mut best_w = f64::NEG_INFINITY;
    let mut coarse = None;
    for lag in 1..n {
        let bpm = 60.0 * FR / lag as f64;
        if !(bpm >= lo && bpm <= hi) {
            continue;
        }
        let ac: f64 = o[lag..].iter().zip(&o).map(|(a, b)| a * b).sum();
        let w = ac * if bpm >= prefer.0 && bpm <= prefer.1 { 1.0 } else { 0.8 };
        if w > best_w || coarse.is_none() {
            best_w = w;
            coarse = Some(bpm);
        }
    }
    let Some(coarse) = coarse else {
        return (hint.unwrap_or(0.0), 0.0);
    };
    let mut best = (-1.0, coarse);
    for b in arange(coarse - 1.5, coarse + 1.5001, 0.05) {
        let f = fold(env, 60.0 * FR / b, 0.0, 32);
        let c = f.iter().cloned().fold(f64::NEG_INFINITY, f64::max) / (mean(&f) + 1e-9);
        if c > best.0 {
            best = (c, b);
        }
    }
    (best.1, best.0)
}

/// groove_genre.gallop_index: share of between-kick bass movement at the 16th-note rate.
pub fn gallop_index(bass: &[f64]) -> f64 {
    let seg = &bass[16..64];
    let m = mean(seg);
    let x = |k: usize| -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, v) in seg.iter().enumerate() {
            let a = -2.0 * PI * (k * i) as f64 / seg.len() as f64;
            re += (v - m) * a.cos();
            im += (v - m) * a.sin();
        }
        re.hypot(im)
    };
    x(3) / (x(1) + x(2) + x(3) + 1e-9)
}

const MAJ: [f64; 12] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88];
const MIN: [f64; 12] = [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17];

/// numpy.corrcoef(a, b)[0, 1], clipped to [-1, 1].
fn corrcoef(a: &[f64], b: &[f64]) -> f64 {
    let (ma, mb) = (mean(a), mean(b));
    let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        sab += (x - ma) * (y - mb);
        saa += (x - ma) * (x - ma);
        sbb += (y - mb) * (y - mb);
    }
    (sab / saa.sqrt() / sbb.sqrt()).clamp(-1.0, 1.0)
}

/// groove_genre._key_mode: (minor, correlation) of the best Krumhansl-Kessler profile.
fn key_mode(chroma_mean: &[f64]) -> (bool, f64) {
    let m = mean(chroma_mean);
    let c: Vec<f64> = chroma_mean.iter().map(|v| v - m).collect();
    let mut best = (-9.0, false);
    for (minor, prof) in [(false, &MAJ), (true, &MIN)] {
        let pm = mean(prof);
        let p: Vec<f64> = prof.iter().map(|v| v - pm).collect();
        for r in 0..12 {
            let rolled: Vec<f64> = (0..12).map(|i| p[(i + 12 - r) % 12]).collect();
            let v = corrcoef(&c, &rolled);
            if v > best.0 {
                best = (v, minor);
            }
        }
    }
    (best.1, best.0)
}

/// analyze_window(y, bpm_hint)
pub fn analyze_window(y: &[f32], bpm_hint: Option<f64>) -> Window {
    let (bins, frames, s, h, p, c) = spectra(y);
    let sq = |x: &[f64]| x.iter().map(|v| v * v).collect::<Vec<f64>>();
    let (s2, h2, p2) = (sq(&s), sq(&h), sq(&p));
    let freqs = fft_frequencies(SR, NFFT);
    debug_assert_eq!(freqs.len(), bins);

    let kick = band(&p2, &freqs, frames, 40.0, 110.0);
    let kon = onsets(&kick);
    let (bpm, contrast) = estimate_tempo(&kon, bpm_hint);
    let per = 60.0 * FR / bpm.max(1e-6);
    let phase = argmax(&fold(&kon, per, 0.0, 64)) as f64 / 64.0 * per;
    let prof = |env: &[f64]| {
        let p = fold(env, per, phase, 64);
        let mx = p.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        p.iter().map(|v| v / (mx + 1e-12)).collect::<Vec<f64>>()
    };
    let pk = prof(&kick);
    let pb = prof(&band(&s2, &freqs, frames, 60.0, 200.0));
    let ph = prof(&band(&p2, &freqs, frames, 7000.0, 11000.0));
    let mid_h = band(&h2, &freqs, frames, 300.0, 3000.0);
    let pm = prof(&mid_h);

    let st = argmax(&pk);
    let after = pk[st..].iter().position(|&v| v < 0.05);
    let kick_ms = (st + after.unwrap_or(64 - st)) as f64 / 64.0 * per / FR * 1000.0;
    let rumble = mean(&pk[24..56]);

    let (b2, b3, b4) = (mean(&pb[18..28]), mean(&pb[36..46]), mean(&pb[50..60]));
    let bass_swell = b3 / ((b2 + b4) / 2.0 + 1e-9);
    let (hoff, hh2, hh4) = (mean(&ph[32..39]), mean(&ph[16..23]), mean(&ph[48..55]));
    let hat_offbeat = hoff / ((hh2 + hh4) / 2.0 + 1e-9);
    let hat_16ths = hh2.min(hh4) / (hoff + 1e-9);
    let pump = 1.0 - mean(&pm[2..12]) / (mean(&pm[26..40]) + 1e-9);

    // chroma changes per 4 beats
    let blk = (round_half_even(4.0 * per) as i64).max(1) as usize;
    let col_mean = |i: usize| -> Vec<f64> {
        (0..12).map(|ch| mean(&c[ch * frames + i..ch * frames + i + blk])).collect()
    };
    let cb: Vec<Vec<f64>> = if frames >= blk { (0..=frames - blk).step_by(blk).map(col_mean).collect() } else { vec![] };
    let norm = |v: &[f64]| v.iter().map(|x| x * x).sum::<f64>().sqrt();
    let dists: Vec<f64> = cb.windows(2)
        .map(|w| 1.0 - w[0].iter().zip(&w[1]).map(|(a, b)| a * b).sum::<f64>() / (norm(&w[0]) * norm(&w[1]) + 1e-9))
        .collect();
    let chroma_mean: Vec<f64> = (0..12).map(|ch| mean(&c[ch * frames..(ch + 1) * frames])).collect();
    let (minor, key_conf) = key_mode(&chroma_mean);

    let mid_p = band(&p2, &freqs, frames, 300.0, 3000.0);
    let melodic = mean(&mid_h) / (mean(&mid_h) + mean(&mid_p) + 1e-12);

    let (chord_change, chroma_dist) = if dists.is_empty() {
        (0.0, 0.0)
    } else {
        (dists.iter().filter(|&&d| d > 0.15).count() as f64 / dists.len() as f64, mean(&dists))
    };
    Window {
        bpm,
        kick_contrast: contrast,
        kick_level: mean(&kick),
        kick_ms,
        rumble,
        gallop: gallop_index(&pb),
        bass_swell,
        hat_offbeat,
        hat_16ths,
        pump,
        chord_change,
        chroma_dist,
        minor,
        key_conf,
        melodic_ratio: melodic,
        kick: pk,
        bass: pb,
        hats: ph,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arange_like_numpy() {
        let a = arange(126.5 - 1.5, 126.5 + 1.5001, 0.05);
        assert_eq!(a.len(), 61);
        assert_eq!(a[0], 125.0);
        assert!((a[60] - 128.0).abs() < 1e-9);
    }

    #[test]
    fn finds_the_tempo_of_a_click_track() {
        // a kick-band onset every 0.5 s (120 BPM) at 86.13 frames per second
        let n = (30.0 * FR) as usize;
        let env: Vec<f64> = (0..n).map(|i| if ((i as f64 / FR) * 2.0).fract() < 1.0 / FR * 2.0 { 1.0 } else { 0.0 }).collect();
        let (bpm, contrast) = estimate_tempo(&env, None);
        assert!((bpm - 120.0).abs() < 0.5, "{bpm}");
        assert!(contrast > 2.0);
    }

    /// tests/test_features.py's groove_short_and_silent, Python's answers written in (its tolerance: 1e-5, relative
    /// above 1): silence of any length, and a 55 Hz tone pulsing every 0.25 s cut to 100, 2048 and 5 s of samples.
    /// The odd values (kick_ms 937500000) are Python's on windows too short to hold a beat.
    #[test]
    fn short_and_silent_as_python() {
        let sig = |n: usize| -> Vec<f32> {
            (0..n).map(|i| ((2.0 * PI * 55.0 * i as f64 / 22050.0).sin() * if i % 5512 < 600 { 0.8 } else { 0.1 }) as f32).collect()
        };
        let silent = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -9.0, 0.0];
        let cases: [(Vec<f32>, [f64; 14], bool, [f64; 3]); 7] = [
            (vec![0.0; 1], silent, false, [0.0; 3]),
            (vec![0.0; 100], silent, false, [0.0; 3]),
            (vec![0.0; 2048], silent, false, [0.0; 3]),
            (vec![0.0; 110250], [197.26802884615384, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, -9.0, 0.0], false, [0.0; 3]),
            (sig(100), [0.0, 0.0, 3097.598876953125, 937500000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.2757817018034869,
                        0.5058841311518824], true, [1.0, 1.0, 1.0]),
            (sig(2048), [0.0, 0.0, 16760.0859375, 937500000.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.2564493596744284,
                         0.24725688850746272], true, [1.0, 1.0, 1.0]),
            (sig(110250), [119.83531976744179, 9.158400556989635, 8128.560546875, 336.39915242211043, 0.1722065026507016,
                           0.28877263708644574, 25.529570018804677, 6461624.952180198, 8.266388710273483e-30, 0.9999999667935294,
                           0.0, 3.6957120930214415e-07, 0.25235325567683187, 8.97715698505495e-08], true,
             [9.910495255495254, 9.318517770957701, 7.007040464599642]),
        ];
        for (y, want, minor, sums) in &cases {
            let w = analyze_window(y, None);
            let got = [w.bpm, w.kick_contrast, w.kick_level, w.kick_ms, w.rumble, w.gallop, w.bass_swell, w.hat_offbeat,
                       w.hat_16ths, w.pump, w.chord_change, w.chroma_dist, w.key_conf, w.melodic_ratio];
            for (i, (g, v)) in got.iter().zip(want).enumerate() {
                assert!((g - v).abs() <= 1e-5 * v.abs().max(1.0), "{} samples, value {i}: {g} vs {v}", y.len());
            }
            assert_eq!(w.minor, *minor, "{} samples", y.len());
            for (p, s) in [&w.kick, &w.bass, &w.hats].iter().zip(sums) {
                assert!(p.len() == 64 && (p.iter().sum::<f64>() - s).abs() < 1e-5, "{} samples", y.len());
            }
        }
    }

    #[test]
    fn gallop_of_a_16th_bass_is_high() {
        let bass: Vec<f64> = (0..64).map(|i| if i % 16 < 4 { 1.0 } else { 0.0 }).collect();
        assert!(gallop_index(&bass) > 0.9);
    }
}
