//! librosa.decompose.hpss(S, kernel_size=31, power=2, margin=1): median filters (scipy.ndimage.median_filter,
//! mode "reflect") across time for the harmonic part and across frequency for the percussive part, then soft masks.

/// Median filter of odd `size` along one line read with stride `stride` from `src` (n values), written the same
/// way into `dst`. scipy's "reflect" edges (d c b a | a b c d | d c b a). A sorted window is slid along the line,
/// so each step is one removal and one insertion; the median is an exact element, as scipy's.
fn median_line(src: &[f64], dst: &mut [f64], offset: usize, stride: usize, n: usize, size: usize, win: &mut Vec<f64>) {
    let r = (size / 2) as isize;
    let at = |i: isize| -> f64 {
        let p = 2 * n as isize;
        let mut k = i.rem_euclid(p);
        if k >= n as isize {
            k = p - 1 - k;
        }
        src[offset + k as usize * stride]
    };
    win.clear();
    for i in -r..=r {
        win.push(at(i));
    }
    win.sort_by(|a, b| a.total_cmp(b));
    for t in 0..n {
        dst[offset + t * stride] = win[size / 2];
        if t + 1 == n {
            break;
        }
        let out = at(t as isize - r);
        let inc = at(t as isize + r + 1);
        let pos = win.partition_point(|v| v.total_cmp(&out).is_lt());
        win.remove(pos);
        let ins = win.partition_point(|v| v.total_cmp(&inc).is_lt());
        win.insert(ins, inc);
    }
}

/// librosa.util.softmask(x, other, power=2, split_zeros=True) at one point.
fn softmask(x: f64, other: f64) -> f64 {
    let z = x.max(other);
    if z < f32::MIN_POSITIVE as f64 {
        // librosa compares with the float32 tiny of its float32 spectrogram
        return 0.5;
    }
    let (m, r) = ((x / z).powi(2), (other / z).powi(2));
    m / (m + r)
}

/// (harmonic, percussive) of a magnitude spectrogram stored bin after bin (`bins` rows of `frames`).
pub fn hpss(s: &[f64], bins: usize, frames: usize) -> (Vec<f64>, Vec<f64>) {
    const KERNEL: usize = 31;
    let mut harm = vec![0.0; s.len()];
    let mut perc = vec![0.0; s.len()];
    let mut win = Vec::with_capacity(KERNEL + 1);
    for b in 0..bins {
        median_line(s, &mut harm, b * frames, 1, frames, KERNEL, &mut win);
    }
    for t in 0..frames {
        median_line(s, &mut perc, t, frames, bins, KERNEL, &mut win);
    }
    let h = s.iter().zip(harm.iter().zip(&perc)).map(|(v, (h, p))| v * softmask(*h, *p)).collect();
    let p = s.iter().zip(harm.iter().zip(&perc)).map(|(v, (h, p))| v * softmask(*p, *h)).collect();
    (h, p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn naive(x: &[f64], size: usize) -> Vec<f64> {
        let n = x.len() as isize;
        let r = (size / 2) as isize;
        (0..n)
            .map(|t| {
                let mut w: Vec<f64> = (t - r..=t + r)
                    .map(|i| {
                        let mut k = i.rem_euclid(2 * n);
                        if k >= n {
                            k = 2 * n - 1 - k;
                        }
                        x[k as usize]
                    })
                    .collect();
                w.sort_by(|a, b| a.total_cmp(b));
                w[size / 2]
            })
            .collect()
    }

    #[test]
    fn sliding_median_is_the_plain_one() {
        for n in [1usize, 2, 7, 15, 16, 40, 300] {
            let x: Vec<f64> = (0..n).map(|k| ((k * 7919 + 13) % 101) as f64 - (k % 3) as f64 * 0.5).collect();
            let mut out = vec![0.0; n];
            let mut win = Vec::new();
            median_line(&x, &mut out, 0, 1, n, 31, &mut win);
            assert_eq!(out, naive(&x, 31), "n {n}");
        }
    }

    #[test]
    fn masks_split_silence_and_sum_to_one() {
        assert_eq!(softmask(0.0, 0.0), 0.5);
        let (a, b) = (softmask(3.0, 4.0), softmask(4.0, 3.0));
        assert!((a + b - 1.0).abs() < 1e-15 && (a - 9.0 / 25.0).abs() < 1e-15);
    }
}
