//! librosa.feature.chroma_stft(S=power spectrogram, sr, tuning=0): the chroma filter bank (librosa.filters.chroma,
//! n_chroma 12, ctroct 5, octwidth 2, norm 2, base_c) times the spectrogram, each frame divided by its largest value.

/// librosa.filters.chroma(sr, n_fft): 12 rows of n_fft/2 + 1, row after row. Kept in f64 (librosa rounds it to
/// float32: 3e-8 relative).
pub fn filter_bank(sr: f64, n_fft: usize) -> Vec<f64> {
    let nc = 12usize;
    let ncf = nc as f64;
    // frequencies = linspace(0, sr, n_fft, endpoint=False)[1:]; frqbins = 12·log2(f / (440 / 16))
    let step = sr / n_fft as f64;
    let a440 = 440.0 * 2f64.powf(0.0 / ncf);
    let mut frq: Vec<f64> = (1..n_fft).map(|k| ncf * ((k as f64 * step) / (a440 / 16.0)).log2()).collect();
    frq.insert(0, frq[0] - 1.5 * ncf);
    let mut width: Vec<f64> = frq.windows(2).map(|w| (w[1] - w[0]).max(1.0)).collect();
    width.push(1.0);
    let half = (ncf / 2.0).round_ties_even();
    let mut wts = vec![0.0; nc * n_fft];
    for f in 0..n_fft {
        let mut col = [0.0f64; 12];
        for (c, v) in col.iter_mut().enumerate() {
            let d = frq[f] - c as f64;
            let d = (d + half + 10.0 * ncf).rem_euclid(ncf) - half;
            *v = (-0.5) * ((2.0 * d) / width[f]).powi(2);
            *v = v.exp();
        }
        let norm = col.iter().map(|v| v * v).sum::<f64>().sqrt();
        let oct = (-0.5 * ((frq[f] / ncf - 5.0) / 2.0).powi(2)).exp();
        for c in 0..nc {
            let v = if norm >= f64::MIN_POSITIVE { col[c] / norm } else { col[c] };
            // base_c: np.roll(wts, -3, axis=0)
            wts[((c + nc - 3) % nc) * n_fft + f] = v * oct;
        }
    }
    let bins = n_fft / 2 + 1;
    (0..nc).flat_map(|c| wts[c * n_fft..c * n_fft + bins].to_vec()).collect()
}

/// Chroma (12 rows of `frames`) of a power spectrogram stored bin after bin.
pub fn chroma(power: &[f64], bins: usize, frames: usize, sr: f64) -> Vec<f64> {
    let n_fft = 2 * (bins - 1);
    let fb = filter_bank(sr, n_fft);
    let mut out = vec![0.0; 12 * frames];
    for c in 0..12 {
        let w = &fb[c * bins..(c + 1) * bins];
        let o = &mut out[c * frames..(c + 1) * frames];
        for (b, &wb) in w.iter().enumerate() {
            let row = &power[b * frames..(b + 1) * frames];
            for (acc, v) in o.iter_mut().zip(row) {
                *acc += wb * v;
            }
        }
    }
    // util.normalize(norm=inf, axis=0): / the frame's largest |value|; frames below float32's tiny stay as they are
    for t in 0..frames {
        let m = (0..12).map(|c| out[c * frames + t].abs()).fold(0.0, f64::max);
        if m >= f32::MIN_POSITIVE as f64 {
            for c in 0..12 {
                out[c * frames + t] /= m;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_a_lands_on_a() {
        let (sr, n_fft) = (22050.0, 2048);
        let fb = filter_bank(sr, n_fft);
        let bins = n_fft / 2 + 1;
        let bin_440 = (440.0 / (sr / n_fft as f64)).round() as usize;
        let col: Vec<f64> = (0..12).map(|c| fb[c * bins + bin_440]).collect();
        assert_eq!(crate::spectral::argmax(&col), 9); // C = 0, ..., A = 9
    }
}
