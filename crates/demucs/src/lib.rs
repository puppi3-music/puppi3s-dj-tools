//! Demucs htdemucs (docs/RUST.md stage 8b, 14-3c-3b): cues.demucs_stems in Rust. The network's core runs as ONNX
//! (dsp/demucs_export.py) on ONNX Runtime; around it, what Python's demucs 4.0.1 does:
//! - `spec`: HTDemucs._spec / _ispec (torch.stft / istft, n_fft 4096, hop 1024, periodic Hann, normalized, reflect)
//! - `apply`: apply_model(split=True, overlap=0.25, shifts=0): 7.8 s chunks (TensorChunk.padded, center_trim),
//!   triangle weights
//! - `resample`: julius.resample_frac, for files not at 44.1 kHz
//!
//! Stems come in model.sources order: drums, bass, other, vocals.

pub mod resample;
pub mod spec;

use std::path::Path;
use std::sync::{Mutex, OnceLock};

use ort::session::Session;
use ort::value::Tensor;

pub const SAMPLERATE: u32 = 44100;
/// int(model.segment * samplerate): Fraction(39, 5) s
pub const SEGMENT: usize = 343980;
pub const SOURCES: [&str; 4] = ["drums", "bass", "other", "vocals"];
pub const N_STEMS: usize = 4;

/// Where the core runs. `Auto`: CoreML (fp32, CPU and GPU, never the fp16-only Neural Engine) on macOS, else the CPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Auto,
    Cpu,
    CoreMl,
}

impl Device {
    /// TRACK_ANALYZER_DEMUCS_DEVICE = cpu | coreml (unset or anything else: auto)
    pub fn from_env() -> Device {
        match std::env::var("TRACK_ANALYZER_DEMUCS_DEVICE").as_deref() {
            Ok("cpu") => Device::Cpu,
            Ok("coreml") => Device::CoreMl,
            _ => Device::Auto,
        }
    }
}

/// The loaded core; one chunk at a time (the session is behind a lock, as Python's model is).
pub struct Separator {
    session: Mutex<Session>,
    pub device: &'static str,
}

fn err<E: std::fmt::Display>(e: E) -> String {
    format!("demucs: {e}")
}

/// The session on CoreML, its compiled model cached in temp/track-analyzer-demucs-coreml/<model's SHA-1, 16 hex>.
/// ONNX Runtime names its cache after the model file's path, so every other path (each temp data folder of a test,
/// probe or gate run) compiled the same model again (~45 s) into a new 625 MB folder that nothing removed. Here the
/// folder is named by the model's bytes and the model is loaded from memory (no path, so ONNX Runtime's own name is
/// the same wherever the file is); folders of any other model are removed.
#[cfg(target_os = "macos")]
fn coreml_session(b: ort::session::builder::SessionBuilder, model: &Path) -> Result<Session, String> {
    use ort::ep::coreml::{ComputeUnits, ModelFormat};
    let bytes = std::fs::read(model).map_err(|e| err(format!("{}: {e}", model.display())))?;
    let root = std::env::temp_dir().join("track-analyzer-demucs-coreml");
    let key = &sha1_smol::Sha1::from(&bytes).digest().to_string()[..16];
    for e in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        if e.file_name() != key {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    let ep = ort::ep::CoreML::default()
        .with_model_format(ModelFormat::MLProgram)
        .with_compute_units(ComputeUnits::CPUAndGPU)
        .with_static_input_shapes(true)
        .with_model_cache_dir(root.join(key).display())
        .build()
        .error_on_failure();
    b.with_execution_providers([ep]).map_err(err)?.commit_from_memory(&bytes).map_err(err)
}

#[cfg(not(target_os = "macos"))]
fn coreml_session(_: ort::session::builder::SessionBuilder, _: &Path) -> Result<Session, String> {
    Err("demucs: CoreML is only on macOS".into())
}

impl Separator {
    pub fn open(model: &Path, device: Device) -> Result<Separator, String> {
        // one environment per process, no telemetry
        static ENV: OnceLock<bool> = OnceLock::new();
        ENV.get_or_init(|| ort::init().with_name("demucs").with_telemetry(false).commit());
        let b = Session::builder().map_err(err)?;
        let coreml = match device {
            Device::Cpu => false,
            Device::CoreMl => true,
            Device::Auto => cfg!(target_os = "macos"),
        };
        let session = if coreml { coreml_session(b, model)? } else { b.commit_from_file(model).map_err(err)? };
        Ok(Separator { session: Mutex::new(session), device: if coreml { "coreml" } else { "cpu" } })
    }

    /// HTDemucs.forward on one chunk of SEGMENT samples (already normalized): the stems, [stem][channel][sample].
    fn core(&self, chunk: &[Vec<f32>; 2]) -> Result<Vec<[Vec<f32>; 2]>, String> {
        let (packed, frames) = spec::spec(chunk);
        let mut mix = Vec::with_capacity(2 * SEGMENT);
        mix.extend_from_slice(&chunk[0]);
        mix.extend_from_slice(&chunk[1]);
        let mix = Tensor::from_array(([1usize, 2, SEGMENT], mix.into_boxed_slice())).map_err(err)?;
        let sp = Tensor::from_array(([1usize, 4, spec::BINS, frames], packed.into_boxed_slice())).map_err(err)?;
        let mut s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let out = s.run(ort::inputs!["mix" => mix, "spec" => sp]).map_err(err)?;
        let (fs, freq) = out["freq"].try_extract_tensor::<f32>().map_err(err)?;
        let (ts, time) = out["time"].try_extract_tensor::<f32>().map_err(err)?;
        assert_eq!(&fs[..], &[1, N_STEMS as i64, 4, spec::BINS as i64, frames as i64]);
        assert_eq!(&ts[..], &[1, N_STEMS as i64, 2, SEGMENT as i64]);
        let per = 4 * spec::BINS * frames;
        let mut stems = Vec::with_capacity(N_STEMS);
        for k in 0..N_STEMS {
            let f = spec::ispec(&freq[k * per..(k + 1) * per], frames, SEGMENT);
            let st: [Vec<f32>; 2] = std::array::from_fn(|c| {
                let t = &time[(k * 2 + c) * SEGMENT..(k * 2 + c + 1) * SEGMENT];
                t.iter().zip(&f[c]).map(|(a, b)| a + b).collect()
            });
            stems.push(st);
        }
        Ok(stems)
    }

    /// apply_model(model, mix[None], shifts=0, split=True, overlap=0.25)[0] on a normalized mix at 44.1 kHz.
    pub fn apply(&self, mix: &[Vec<f32>; 2], cancel: &dyn Fn() -> bool) -> Result<Vec<[Vec<f32>; 2]>, String> {
        let n = mix[0].len();
        let stride = (0.75 * SEGMENT as f64) as usize;
        let half = SEGMENT / 2;
        // th.cat([arange(1, seg//2 + 1), arange(seg - seg//2, 0, -1)]) / max, in float32
        let wmax = half.max(SEGMENT - half) as f32;
        let weight: Vec<f32> = (1..=half).chain((1..=SEGMENT - half).rev()).map(|i| i as f32 / wmax).collect();
        let mut out: Vec<[Vec<f32>; 2]> = (0..N_STEMS).map(|_| [vec![0f32; n], vec![0f32; n]]).collect();
        let mut sum_w = vec![0f32; n];
        let mut offset = 0;
        while offset < n {
            if cancel() {
                return Err("cancelled".into());
            }
            // TensorChunk(mix, offset, SEGMENT).padded(SEGMENT)
            let length = (n - offset).min(SEGMENT);
            let delta = SEGMENT - length;
            let start = offset as i64 - (delta / 2) as i64;
            let (cs, ce) = (start.max(0) as usize, ((start + SEGMENT as i64) as usize).min(n));
            let chunk: [Vec<f32>; 2] = std::array::from_fn(|c| {
                let mut v = vec![0f32; SEGMENT];
                let at = (cs as i64 - start) as usize;
                v[at..at + ce - cs].copy_from_slice(&mix[c][cs..ce]);
                v
            });
            let st = self.core(&chunk)?;
            // center_trim(out, length), then the weighted sum
            let lo = delta / 2;
            for (k, s) in st.iter().enumerate() {
                for c in 0..2 {
                    let o = &mut out[k][c][offset..offset + length];
                    for (i, v) in o.iter_mut().enumerate() {
                        *v += weight[i] * s[c][lo + i];
                    }
                }
            }
            for (i, v) in sum_w[offset..offset + length].iter_mut().enumerate() {
                *v += weight[i];
            }
            offset += stride;
        }
        for s in out.iter_mut() {
            for ch in s.iter_mut() {
                for (v, w) in ch.iter_mut().zip(&sum_w) {
                    *v /= w;
                }
            }
        }
        Ok(out)
    }

    /// cues.demucs_stems(x, sr): resampled to 44.1 kHz, normalized by the mono mix's mean and std, separated, the
    /// normalization undone. x is [channel][sample] (two channels).
    pub fn stems(&self, x: &[Vec<f32>; 2], sr: u32, cancel: &dyn Fn() -> bool) -> Result<Vec<[Vec<f32>; 2]>, String> {
        let seg: [Vec<f32>; 2] = if sr != SAMPLERATE {
            let r = resample::ResampleFrac::new(sr, SAMPLERATE);
            [r.apply(&x[0]), r.apply(&x[1])]
        } else {
            [x[0].clone(), x[1].clone()]
        };
        let n = seg[0].len();
        if n == 0 {
            return Err("demucs: no audio".into());
        }
        let r: Vec<f64> = seg[0].iter().zip(&seg[1]).map(|(a, b)| ((a + b) / 2.0) as f64).collect();
        let mean = r.iter().sum::<f64>() / n as f64;
        let var = if n > 1 { r.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / (n - 1) as f64 } else { f64::NAN };
        let (mu, sd) = (mean as f32, var.sqrt() as f32 + 1e-8);
        let norm: [Vec<f32>; 2] = std::array::from_fn(|c| seg[c].iter().map(|v| (v - mu) / sd).collect());
        let mut st = self.apply(&norm, cancel)?;
        for s in st.iter_mut() {
            for ch in s.iter_mut() {
                for v in ch.iter_mut() {
                    *v = *v * sd + mu;
                }
            }
        }
        Ok(st)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// tests/test_demucs.py's same_stems_every_run: the same audio gives the same stems on every run (Python's
    /// shifts=1 moved the input by a random 0-0.5 s each time, docs/notes/bugs.md). On the CPU, where a run is
    /// deterministic; the model isn't in the repo.
    #[test]
    #[ignore = "needs the model: TRACK_ANALYZER_DEMUCS_MODEL=<htdemucs.onnx> cargo test -p demucs -- --ignored"]
    fn same_stems_every_run() {
        let model = std::env::var("TRACK_ANALYZER_DEMUCS_MODEL").expect("TRACK_ANALYZER_DEMUCS_MODEL");
        let sep = Separator::open(Path::new(&model), Device::Cpu).unwrap();
        let n = 3 * 44100;
        let mut seed = 1u64;
        let ch: Vec<f32> = (0..n)
            .map(|i| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let noise = ((seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.1;
                (2.0 * std::f32::consts::PI * 110.0 * i as f32 / 44100.0).sin() * 0.3 + noise
            })
            .collect();
        let x = [ch.clone(), ch];
        let a = sep.stems(&x, 44100, &|| false).unwrap();
        let b = sep.stems(&x, 44100, &|| false).unwrap();
        assert_eq!(a.len(), 4);
        assert!(a.iter().all(|s| s[0].len() == n && s[1].len() == n));
        assert!(a == b);
    }
}
