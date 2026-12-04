//! MusicalKeyCNN (keycnn.py): KeyNet on log1p |CQT| of the whole track at 44.1 kHz.
//!
//! Model, weights and input pipeline: Copyright (c) 2025 Alexander Sommer, MIT License (starter/keynet.LICENSE).
//! The layers are those of keycnn.forward: nine "same" convolutions without bias, each followed by its folded
//! batch norm (x·scale + shift) and ELU, 2×2 max pooling after conv2, conv4 and conv6, then the mean over
//! frequency and time. Run in f64 (keycnn.py runs float32).

use crate::cqt::cqt_magnitude;

/// The repo's preprocess_audio(): what the checkpoint was trained on.
pub const SR: f64 = 44100.0;
pub const HOP: usize = 8820;
pub const N_BINS: usize = 105;
pub const BINS_PER_OCTAVE: usize = 24;
pub const FMIN: f64 = 65.0;
pub const KEYS: usize = 24;

/// (105, frames) log1p |CQT| stored bin after bin, the last two frames dropped as in training.
pub fn spectrogram(mono44: &[f32]) -> Result<(usize, usize, Vec<f64>), String> {
    let (bins, frames, mag) = cqt_magnitude(mono44, SR, HOP, FMIN, N_BINS, BINS_PER_OCTAVE)?;
    let keep = frames.saturating_sub(2);
    let mut out = Vec::with_capacity(bins * keep);
    for b in 0..bins {
        out.extend(mag[b * frames..b * frames + keep].iter().map(|v| v.ln_1p()));
    }
    Ok((bins, keep, out))
}

/// One convolution layer: weights (out, in, k, k), folded batch norm.
pub struct Layer {
    pub out: usize,
    pub inp: usize,
    pub k: usize,
    pub w: Vec<f64>,
    pub scale: Vec<f64>,
    pub shift: Vec<f64>,
}

pub struct KeyNet {
    layers: Vec<Layer>,
}

/// Layers after which keycnn.forward pools (conv2, conv4, conv6).
const POOL_AFTER: [usize; 3] = [1, 3, 5];

impl KeyNet {
    /// From keynet.npz's conv1..conv9 (w, scale, shift), as float32 arrays.
    pub fn new(layers: Vec<(Vec<usize>, Vec<f32>, Vec<f32>, Vec<f32>)>) -> Result<Self, String> {
        if layers.len() != 9 {
            return Err(format!("KeyNet has 9 layers, got {}", layers.len()));
        }
        let mut out = Vec::new();
        let mut channels = 1;
        for (i, (shape, w, scale, shift)) in layers.into_iter().enumerate() {
            let ok = shape.len() == 4 && shape[1] == channels && shape[2] == shape[3] && shape[2] % 2 == 1
                && w.len() == shape.iter().product::<usize>() && scale.len() == shape[0] && shift.len() == shape[0];
            if !ok {
                return Err(format!("KeyNet layer conv{}: weights of shape {shape:?} don't fit", i + 1));
            }
            channels = shape[0];
            let f = |v: Vec<f32>| v.into_iter().map(|x| x as f64).collect::<Vec<f64>>();
            out.push(Layer { out: shape[0], inp: shape[1], k: shape[2], w: f(w), scale: f(scale), shift: f(shift) });
        }
        if channels != KEYS {
            return Err(format!("KeyNet's last layer gives {channels} values, not {KEYS}"));
        }
        Ok(KeyNet { layers: out })
    }

    /// Logits for the 24 keys (index 0-11 = 1A-12A, 12-23 = 1B-12B) from a (h = 105, w = frames) spectrogram.
    pub fn forward(&self, spec: &[f64], h: usize, w: usize) -> Result<Vec<f64>, String> {
        if h < 8 || w < 8 {
            return Err(format!("KeyCNN: a {h} x {w} spectrogram is too small (8 x 8 at least: 1.8 s of audio)"));
        }
        let (mut x, mut h, mut w) = (spec.to_vec(), h, w);
        for (i, l) in self.layers.iter().enumerate() {
            x = conv(&x, h, w, l);
            for (c, plane) in x.chunks_exact_mut(h * w).enumerate() {
                let (s, b) = (l.scale[c], l.shift[c]);
                for v in plane.iter_mut() {
                    let y = *v * s + b;
                    *v = if y > 0.0 { y } else { y.min(0.0).exp_m1() };
                }
            }
            if POOL_AFTER.contains(&i) {
                (x, h, w) = pool(&x, l.out, h, w);
            }
        }
        Ok(x.chunks_exact(h * w).map(|p| p.iter().sum::<f64>() / (h * w) as f64).collect())
    }

    /// Logits for mono 44.1 kHz audio.
    pub fn logits(&self, mono44: &[f32]) -> Result<Vec<f64>, String> {
        let (h, w, spec) = spectrogram(mono44)?;
        self.forward(&spec, h, w)
    }
}

/// "same" 2-D cross-correlation, x (inp, h, w) -> (out, h, w): the k×k patches of a block of positions (im2col)
/// times the weights, one matrix product per block.
fn conv(x: &[f64], h: usize, w: usize, l: &Layer) -> Vec<f64> {
    const BLOCK: usize = 2048;
    let (k, p) = (l.k, (l.k / 2) as isize);
    let rows = l.inp * k * k;
    let n = h * w;
    let mut out = vec![0.0; l.out * n];
    let mut cols = vec![0.0; rows * BLOCK];
    let mut p0 = 0;
    while p0 < n {
        let nb = BLOCK.min(n - p0);
        for c in 0..l.inp {
            let plane = &x[c * n..(c + 1) * n];
            for ki in 0..k {
                for kj in 0..k {
                    let row = &mut cols[((c * k + ki) * k + kj) * nb..][..nb];
                    let (mut y, mut x0) = (p0 / w, p0 % w);
                    let mut j = 0;
                    while j < nb {
                        // the rest of image row y from column x0, shifted by (ki, kj)
                        let run = (w - x0).min(nb - j);
                        let yy = y as isize + ki as isize - p;
                        let dst = &mut row[j..j + run];
                        if yy < 0 || yy as usize >= h {
                            dst.fill(0.0);
                        } else {
                            let src = &plane[yy as usize * w..(yy as usize + 1) * w];
                            for (i, v) in dst.iter_mut().enumerate() {
                                let xx = (x0 + i) as isize + kj as isize - p;
                                *v = if xx >= 0 && (xx as usize) < w { src[xx as usize] } else { 0.0 };
                            }
                        }
                        j += run;
                        y += 1;
                        x0 = 0;
                    }
                }
            }
        }
        unsafe {
            matrixmultiply::dgemm(
                l.out, rows, nb, 1.0,
                l.w.as_ptr(), rows as isize, 1,
                cols.as_ptr(), nb as isize, 1,
                0.0, out.as_mut_ptr().add(p0), n as isize, 1,
            );
        }
        p0 += nb;
    }
    out
}

/// nn.MaxPool2d(2): odd last rows and columns dropped.
fn pool(x: &[f64], c: usize, h: usize, w: usize) -> (Vec<f64>, usize, usize) {
    let (h2, w2) = (h / 2, w / 2);
    let mut out = Vec::with_capacity(c * h2 * w2);
    for ch in 0..c {
        let p = &x[ch * h * w..];
        for i in 0..h2 {
            for j in 0..w2 {
                let a = p[2 * i * w + 2 * j].max(p[2 * i * w + 2 * j + 1]);
                let b = p[(2 * i + 1) * w + 2 * j].max(p[(2 * i + 1) * w + 2 * j + 1]);
                out.push(a.max(b));
            }
        }
    }
    (out, h2, w2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn direct(x: &[f64], h: usize, w: usize, l: &Layer) -> Vec<f64> {
        let p = (l.k / 2) as isize;
        let mut out = vec![0.0; l.out * h * w];
        for o in 0..l.out {
            for y in 0..h {
                for xx in 0..w {
                    let mut s = 0.0;
                    for c in 0..l.inp {
                        for ki in 0..l.k {
                            for kj in 0..l.k {
                                let (yy, xj) = (y as isize + ki as isize - p, xx as isize + kj as isize - p);
                                if yy >= 0 && xj >= 0 && (yy as usize) < h && (xj as usize) < w {
                                    s += l.w[((o * l.inp + c) * l.k + ki) * l.k + kj] * x[(c * h + yy as usize) * w + xj as usize];
                                }
                            }
                        }
                    }
                    out[(o * h + y) * w + xx] = s;
                }
            }
        }
        out
    }

    #[test]
    fn im2col_is_the_direct_convolution() {
        let (inp, out, k, h, w) = (3, 4, 3, 7, 1000); // 7000 positions: several blocks
        let wts: Vec<f64> = (0..out * inp * k * k).map(|i| ((i * 37 % 17) as f64 - 8.0) / 10.0).collect();
        let l = Layer { out, inp, k, w: wts, scale: vec![1.0; out], shift: vec![0.0; out] };
        let x: Vec<f64> = (0..inp * h * w).map(|i| ((i * 7919 % 1001) as f64) / 1000.0).collect();
        let (a, b) = (conv(&x, h, w, &l), direct(&x, h, w, &l));
        assert!(a.iter().zip(&b).all(|(u, v)| (u - v).abs() < 1e-12));
    }

    /// A net of 1x1 convolutions with KeyNet's shapes (channels 1 -> 2 -> ... -> 24).
    fn small_layers() -> Vec<(Vec<usize>, Vec<f32>, Vec<f32>, Vec<f32>)> {
        let ch = [1, 2, 2, 2, 2, 2, 2, 2, 2, KEYS];
        (0..9).map(|i| (vec![ch[i + 1], ch[i], 1, 1], vec![0.5; ch[i + 1] * ch[i]], vec![1.0; ch[i + 1]], vec![0.0; ch[i + 1]])).collect()
    }

    /// tests/test_features.py's keycnn_too_short: under 8 frames (1.8 s, the last two dropped) the pooling runs out
    /// of frames, where numpy raised: refused at the same length.
    #[test]
    fn too_short_is_refused() {
        let net = KeyNet::new(small_layers()).unwrap();
        for (seconds, frames) in [(1.7, 7), (1.81, 8)] {
            let y: Vec<f32> = (0..(seconds * SR) as usize).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
            assert_eq!(spectrogram(&y).unwrap().1, frames);
            assert_eq!(net.logits(&y).is_ok(), frames == 8, "{seconds} s");
        }
    }

    /// tests/test_features.py's keynet_rejects_wrong_weights: a layer short, or a layer in the wrong place.
    #[test]
    fn keynet_rejects_wrong_weights() {
        let l = small_layers();
        assert!(KeyNet::new(l[..8].to_vec()).is_err());
        let mut moved = vec![l[1].clone()];
        moved.extend(l[1..].iter().cloned());
        assert!(KeyNet::new(moved).is_err());
    }

    #[test]
    fn pools_drop_the_odd_edge() {
        let x: Vec<f64> = (0..15).map(|i| i as f64).collect(); // 1 x 3 x 5
        let (p, h, w) = pool(&x, 1, 3, 5);
        assert_eq!((h, w, p), (1, 2, vec![6.0, 8.0]));
    }
}
