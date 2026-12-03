//! What plays in a loop (cues.py's separate_parts, parts_available) and standalone.separate, on Demucs htdemucs as
//! ONNX (crates/demucs, docs/RUST.md stage 14-3c-3b). The model is loaded once per process (CoreML takes ~11 s to
//! load on macOS), fetched on first use from its pinned release asset (library::model_files::demucs_fetch).
//! Numbers as numpy and scipy give them: the levels' means in float32 (numpy's pairwise sums), the kick band's
//! butter(4, [30, 150]) sosfilt in float64, every value rounded as numpy's float64 round does (rint(x * 10) / 10).
//! A child of native.rs.

use super::*;
use library::model_files::{DEMUCS_FILE, demucs_ok};
use analysis::np;
use std::sync::Mutex;

type PyErr = String;

/// cues.PARTS: model.sources' names on the page
const PARTS: [&str; 4] = ["drums", "bass", "synth", "vocals"];

fn models() -> PathBuf {
    host::home().join("models")
}

/// cues.parts_available(): the Demucs model is in the models folder and is the pinned file (its sha256 read once per
/// process for each size and modification time), in a binary built with the decoder.
pub(super) fn parts_available() -> bool {
    if !cfg!(feature = "ffmpeg") {
        return false;
    }
    type Stamp = (u64, Option<std::time::SystemTime>);
    static SEEN: Mutex<Option<(Stamp, bool)>> = Mutex::new(None);
    let Ok(md) = std::fs::metadata(models().join(DEMUCS_FILE)) else { return false };
    let stamp = (md.len(), md.modified().ok());
    let mut s = SEEN.lock().unwrap();
    match *s {
        Some((st, ok)) if st == stamp => ok,
        _ => {
            let ok = demucs_ok(&models());
            *s = Some((stamp, ok));
            ok
        }
    }
}

/// For --standalone-separate: the model there, fetched now if it isn't (false, said, when that fails).
#[cfg(feature = "ffmpeg")]
pub(super) fn ensure_model(say: &dyn Fn(&str)) -> bool {
    parts_available()
        || match library::model_files::demucs_fetch(&models(), say) {
            Ok(_) => parts_available(),
            Err(e) => {
                say(&format!("standalone pieces: no Demucs model ({e}); tracks without a stem file are measured whole"));
                false
            }
        }
}

/// numpy's round(np.float64, 1): rint(x * 10) / 10
fn round1(x: f64) -> f64 {
    (x * 10.0).round_ties_even() / 10.0
}

/// Python's slice bounds [a:b] of a sequence of length n (negative ones from the end, clipped).
fn pyslice(n: usize, a: i64, b: i64) -> (usize, usize) {
    let fix = |i: i64| if i < 0 { (i + n as i64).max(0) as usize } else { (i as usize).min(n) };
    let (a, b) = (fix(a), fix(b));
    (a, b.max(a))
}

/// np.mean of a float64 array: numpy's pairwise sums of 8192-value buffers, then the division.
fn mean_f64(a: &[f64]) -> f64 {
    let mut chunks = a.chunks(np::NUMPY_BUFSIZE);
    let mut s = chunks.next().map_or(0.0, np::pairwise_sum_f64);
    for c in chunks {
        s += np::pairwise_sum_f64(c);
    }
    s / a.len() as f64
}

/// db(y) of float32 samples: 10 * log10(mean(y ** 2) + 1e-12), the square and the mean in float32.
fn db32(y: &[f32]) -> f64 {
    let sq: Vec<f32> = y.iter().map(|v| v * v).collect();
    10.0 * (np::mean_f32(&sq) as f64 + 1e-12).log10()
}

/// db(y) of float64 samples
fn db64(y: &[f64]) -> f64 {
    let sq: Vec<f64> = y.iter().map(|v| v * v).collect();
    10.0 * (mean_f64(&sq) + 1e-12).log10()
}

/// scipy.signal.butter(4, [30, 150], "bandpass", fs=44100, output="sos") (scipy 1.17.1), as its doubles.
const KICK_SOS: [[f64; 6]; 4] = [
    [5.222889454946034e-09, 1.0445778909892068e-08, 5.222889454946034e-09, 1.0, -1.9770873729259897, 0.9773265994266663],
    [1.0, 2.0, 1.0, 1.0, -1.988833071032621, 0.9892616752096538],
    [1.0, -2.0, 1.0, 1.0, -1.9913450156916865, 0.9913793523193399],
    [1.0, -2.0, 1.0, 1.0, -1.9976945673294533, 0.9977139085756543],
];

/// scipy.signal.sosfilt(KICK_SOS, x) of float32 samples, in float64 (its loop, section after section).
fn sosfilt(x: &[f32]) -> Vec<f64> {
    let mut zi = [[0.0f64; 2]; 4];
    x.iter()
        .map(|&v| {
            let mut cur = v as f64;
            for (s, z) in KICK_SOS.iter().zip(zi.iter_mut()) {
                let new = s[0] * cur + z[0];
                z[0] = s[1] * cur - s[4] * new + z[1];
                z[1] = s[2] * cur - s[5] * new;
                cur = new;
            }
            cur
        })
        .collect()
}

/// The loaded separator, opened once per process; the model fetched first if it isn't there.
#[cfg(feature = "ffmpeg")]
fn separator() -> Result<&'static demucs::Separator, PyErr> {
    static SEP: std::sync::OnceLock<Result<demucs::Separator, String>> = std::sync::OnceLock::new();
    SEP.get_or_init(|| {
        let p = if parts_available() {
            models().join(DEMUCS_FILE)
        } else {
            library::model_files::demucs_fetch(&models(), &|m| eprintln!("{m}"))?
        };
        demucs::Separator::open(&p, demucs::Device::from_env())
    })
    .as_ref()
    .map_err(|e| format!("RuntimeError: {e}"))
}

/// analysis.decode(p): the stereo samples ([left, right]) at the file's own rate.
#[cfg(feature = "ffmpeg")]
fn decode(p: &str) -> Result<([Vec<f32>; 2], u32), PyErr> {
    let d = audio::decode(Path::new(p)).map_err(|e| match e {
        audio::Error::NotFound(s) => format!("FileNotFoundError: {s}"),
        audio::Error::Other(s) => format!("ValueError: {s}"),
    })?;
    let (l, r): (Vec<f32>, Vec<f32>) = d.stereo.as_chunks::<2>().0.iter().map(|c| (c[0], c[1])).unzip();
    Ok(([l, r], d.sample_rate))
}

/// cues.demucs_stems over x[:, int(a0 * sr):int(b0 * sr)], then each stem's mono mix (the channels' mean) over
/// [int(from * 44100):][:int(secs * 44100)] at the model's 44.1 kHz.
#[cfg(feature = "ffmpeg")]
fn stems_cut(x: &[Vec<f32>; 2], sr: u32, a0: f64, b0: f64, from: f64, secs: f64, cancel: &dyn Fn() -> bool) -> Result<Vec<Vec<f32>>, PyErr> {
    let srf = sr as f64;
    let (i, j) = pyslice(x[0].len(), (a0 * srf) as i64, (b0 * srf) as i64);
    let seg = [x[0][i..j].to_vec(), x[1][i..j].to_vec()];
    let st = separator()?.stems(&seg, sr, cancel).map_err(|e| format!("RuntimeError: {e}"))?;
    let msr = demucs::SAMPLERATE as f64;
    let k0 = (from * msr) as i64;
    let k1 = k0 + (secs * msr) as i64;
    Ok(st.iter()
        .map(|s| {
            let (i, j) = pyslice(s[0].len(), k0, k1);
            s[0][i..j].iter().zip(&s[1][i..j]).map(|(l, r)| (l + r) / 2.0).collect()
        })
        .collect())
}

/// cues.separate_parts(p, todo, bpm): each idea's ((ms, len_ms) on Traktor's timeline) per-beat measurements, handed
/// to `done` one idea at a time (so each can be stored as it's done): {db: {part: per beat, the stem's level against
/// the loop's}, kick_db: the drum stem's 30-150 Hz over each beat's first 60 ms against the loop, kick_pulse: that
/// against the middle of the beat}.
#[cfg(feature = "ffmpeg")]
pub(super) fn separate_parts(p: &str, todo: &[(f64, f64)], bpm: f64, cancel: &dyn Fn() -> bool,
                             done: &mut dyn FnMut(usize, Json) -> Result<(), Error>) -> Result<(), Error> {
    if todo.is_empty() {
        return Ok(());
    }
    check_cancel(cancel)?;
    separator().map_err(Error::Py)?;
    let (x, sr) = decode(p).map_err(Error::Py)?;
    let off = super::grids::audio_offset(p).map_err(Error::Py)? as f64 / sr as f64; // Traktor time = decoded time + off
    let msr = demucs::SAMPLERATE as f64;
    for (n, &(ms, len_ms)) in todo.iter().enumerate() {
        check_cancel(cancel)?;
        let a = ms / 1000.0 - off;
        let b = a + len_ms / 1000.0;
        let (a0, b0) = ((a - 4.0).max(0.0), (x[0].len() as f64 / sr as f64).min(b + 4.0)); // 4 s of context either side
        let st = match stems_cut(&x, sr, a0, b0, a - a0, b - a, cancel) {
            Err(_) if cancel() => return Err(Error::Py(crate::web::CANCELLED.into())),
            r => r.map_err(Error::Py)?,
        };
        let len = st[0].len();
        let mut mix = st[0].clone();
        for s in &st[1..] {
            for (m, v) in mix.iter_mut().zip(s) {
                *m += v;
            }
        }
        let nb = np::py_round_int((b - a) * bpm / 60.0).max(1) as usize;
        let hop = len / nb;
        let mixb: Vec<f64> = (0..nb).map(|k| db32(&mix[k * hop..(k + 1) * hop])).collect();
        let mut dbs = vec![];
        for (j, s) in st.iter().enumerate() {
            let v = (0..nb).map(|k| Json::Float(round1(db32(&s[k * hop..(k + 1) * hop]) - mixb[k]))).collect();
            dbs.push((PARTS[j].to_string(), Json::List(v)));
        }
        let low = sosfilt(&st[0]);
        let hit = (0.06 * msr) as usize; // the kick's first 60 ms, against the middle of the beat
        let cut = |i: usize, j: usize| &low[i.min(len)..j.min(len).max(i.min(len))];
        let kick_db = (0..nb).map(|k| Json::Float(round1(db64(cut(k * hop, k * hop + hit)) - mixb[k]))).collect();
        let pulse = (0..nb)
            .map(|k| {
                let mid = cut(k * hop + (0.3 * hop as f64) as usize, k * hop + (0.75 * hop as f64) as usize);
                Json::Float(round1(db64(cut(k * hop, k * hop + hit)) - db64(mid)))
            })
            .collect();
        let m = Json::Object(vec![
            ("db".into(), Json::Object(dbs)),
            ("kick_db".into(), Json::List(kick_db)),
            ("kick_pulse".into(), Json::List(pulse)),
        ]);
        done(n, m)?;
    }
    Ok(())
}

#[cfg(not(feature = "ffmpeg"))]
pub(super) fn separate_parts(_p: &str, todo: &[(f64, f64)], _bpm: f64, _cancel: &dyn Fn() -> bool,
                             _done: &mut dyn FnMut(usize, Json) -> Result<(), Error>) -> Result<(), Error> {
    if todo.is_empty() { Ok(()) } else { Err(Error::Py("RuntimeError: built without the decoder".into())) }
}

/// standalone.separate(path, t0, t1): the stems (drums, bass, other, vocals) of the original over its seconds t0..t1,
/// mono 44.1 kHz from max(0, t0), with 4 s of context each side as the loop parts use.
#[cfg(feature = "ffmpeg")]
pub(super) fn separate(path: &str, t0: f64, t1: f64) -> Result<Vec<Vec<f32>>, PyErr> {
    separator()?;
    let (x, sr) = decode(path)?;
    let a = t0.max(0.0);
    let (a0, b0) = ((t0 - 4.0).max(0.0), (x[0].len() as f64 / sr as f64).min(t1 + 4.0));
    stems_cut(&x, sr, a0, b0, a - a0, t1 - a, &|| false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numpy_round_and_slices() {
        assert_eq!(round1(0.25), 0.2); // rint: ties to even
        assert_eq!(round1(0.35), 0.4); // 0.35 * 10 is 3.5 in float64: numpy 0.4, Python's round(0.35, 1) 0.3
        assert_eq!(pyslice(10, 2, 5), (2, 5));
        assert_eq!(pyslice(10, -3, 20), (7, 10));
        assert_eq!(pyslice(10, 6, 3), (6, 6));
    }

    #[test]
    fn kick_band_matches_scipy() {
        // scipy.signal.sosfilt(butter(4, [30, 150], "bandpass", fs=44100, output="sos"), impulse)[:4]
        let mut x = vec![0f32; 4];
        x[0] = 1.0;
        let y = sosfilt(&x);
        assert_eq!(y[0], 5.222889454946034e-09);
    }
}

/// analysis.check_cancel(cancel): Cancelled once the page no longer wants the answer.
fn check_cancel(cancel: &dyn Fn() -> bool) -> Result<(), Error> {
    if cancel() { Err(Error::Py(crate::web::CANCELLED.into())) } else { Ok(()) }
}
