//! The Python module `track_analyzer_dsp`: thin bindings over the workspace's Rust code (the DSP in dsp/ for now;
//! docs/RUST.md). Arrays come in as float32 buffers and are read without copying where possible; the work runs with
//! the GIL released.

mod glue;
mod tags;
mod traktor;
mod rekordbox;
mod colledit;
mod scanloop;
mod collection;
mod find;
mod jobs;
mod edits;
mod smalls;
mod plans;
mod tempo;
mod mixes;
mod mixpool;
mod mixtools;
mod clips;
mod clipdesc;
mod groove;
mod check;
mod summary;
mod standalone;
mod ml;
#[cfg(feature = "core")]
mod pipeline;

use dsp::loudness::{self, Contract};
use dsp::{bpm, fft4096, fftw, key, musicnn, resample};
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

fn read_f32(obj: &Bound<'_, PyAny>) -> PyResult<Vec<f32>> {
    let buf = PyBuffer::<f32>::get(obj)?;
    if !buf.is_c_contiguous() {
        return Err(PyValueError::new_err("expected a C-contiguous float32 array"));
    }
    buf.to_vec(obj.py())
}

/// (short-term LUFS as float32 bytes, integrated LUFS, loudness range LU) for a stereo signal.
/// `stereo`: float32 array of shape (n, 2), as Essentia's AudioLoader returns. `contract` / `fma_coeffs`
/// pick the float contraction (see Contract); the defaults are the ones that match Essentia here.
#[pyfunction]
#[pyo3(signature = (stereo, sample_rate, contract = 1, fma_coeffs = true))]
fn loudness_ebur128(py: Python<'_>, stereo: &Bound<'_, PyAny>, sample_rate: f64, contract: u8, fma_coeffs: bool)
    -> PyResult<(Py<PyAny>, f32, f32)> {
    let x = read_f32(stereo)?;
    if x.is_empty() || x.len() % 2 != 0 {
        return Err(PyValueError::new_err("expected a non-empty (n, 2) float32 array"));
    }
    let c = match contract {
        0 => Contract::Plain,
        1 => Contract::FmaBx,
        2 => Contract::FmaAy,
        _ => return Err(PyValueError::new_err("contract must be 0, 1 or 2")),
    };
    let r = py.detach(|| {
        let left: Vec<f32> = x.iter().step_by(2).copied().collect();
        let right: Vec<f32> = x.iter().skip(1).step_by(2).copied().collect();
        loudness::ebur128(&left, &right, sample_rate, c, fma_coeffs)
    });
    let bytes: Vec<u8> = r.short_term.iter().flat_map(|v| v.to_le_bytes()).collect();
    Ok((pyo3::types::PyBytes::new(py, &bytes).into_any().unbind(), r.integrated, r.range))
}

// ---------------------------------------------------------------------------------------------------
// Resampling: Essentia's standard Resample (libsamplerate 0.2.2 src_simple), quality 1 = sinc medium.
// ---------------------------------------------------------------------------------------------------

/// Output length to allocate for resample_sinc_medium (Essentia's own allowance).
#[pyfunction]
fn resample_max_len(n: usize, in_rate: f64, out_rate: f64) -> usize {
    resample::max_output_len(n, in_rate, out_rate)
}

/// Run `f` on `signal` and `out` (float32, C-contiguous, `out` writable, not overlapping) without copying
/// either, with the GIL released.
fn with_buffers<F>(py: Python<'_>, signal: &Bound<'_, PyAny>, out: &Bound<'_, PyAny>, f: F) -> PyResult<usize>
where
    F: FnOnce(&[f32], &mut [f32]) -> Result<usize, String> + Send,
{
    let ib = PyBuffer::<f32>::get(signal)?;
    let ob = PyBuffer::<f32>::get(out)?;
    if !ib.is_c_contiguous() || !ob.is_c_contiguous() || ob.readonly() {
        return Err(PyValueError::new_err("expected C-contiguous float32 arrays, `out` writable"));
    }
    let (ip, il) = (ib.buf_ptr() as usize, ib.item_count());
    let (op, ol) = (ob.buf_ptr() as usize, ob.item_count());
    if ip < op + ol * 4 && op < ip + il * 4 && il > 0 && ol > 0 {
        return Err(PyValueError::new_err("signal and out overlap"));
    }
    // SAFETY: both buffers stay alive (we hold the PyBuffers) and don't overlap; nothing else touches them
    // while the GIL is released for the duration of this call.
    let r = py.detach(|| {
        let x = unsafe { std::slice::from_raw_parts(ip as *const f32, il) };
        let o = unsafe { std::slice::from_raw_parts_mut(op as *mut f32, ol) };
        f(x, o)
    });
    drop((ib, ob));
    r.map_err(PyValueError::new_err)
}

/// Resample mono float32 `signal` into the float32 array `out` (at least resample_max_len long, C-contiguous,
/// writable); returns how many samples were written. Neither array is copied.
#[pyfunction]
#[pyo3(signature = (signal, out, in_rate, out_rate, icoeff_fma = false, acc_fma = false))]
fn resample_sinc_medium(py: Python<'_>, signal: &Bound<'_, PyAny>, out: &Bound<'_, PyAny>, in_rate: f64,
                        out_rate: f64, icoeff_fma: bool, acc_fma: bool) -> PyResult<usize> {
    let f = resample::Fused { icoeff: icoeff_fma, acc: acc_fma };
    with_buffers(py, signal, out, |x, o| resample::sinc_medium(x, o, in_rate, out_rate, f))
}

/// Essentia's Resample(quality=4) (libsamplerate's linear converter), like resample_sinc_medium. The arm64 build
/// fuses `x0 + t*(x1 - x0)`: the plain form was 1 sample off in 62.9 million on a 65-minute 48 kHz mix.
#[pyfunction]
#[pyo3(signature = (signal, out, in_rate, out_rate, fma = true))]
fn resample_linear(py: Python<'_>, signal: &Bound<'_, PyAny>, out: &Bound<'_, PyAny>, in_rate: f64,
                   out_rate: f64, fma: bool) -> PyResult<usize> {
    with_buffers(py, signal, out, |x, o| resample::linear(x, o, in_rate, out_rate, fma))
}

/// Number of mel frames musicnn_mels gives for a signal of n samples (FrameCutter 512/256, startFromZero=False).
#[pyfunction]
fn musicnn_frame_count(n: usize) -> usize {
    musicnn::frame_starts(n).len()
}

/// Essentia's TensorflowInputMusiCNN on every frame of a 16 kHz float32 `signal` (frames as FrameGenerator /
/// FrameCutter with frameSize 512, hopSize 256, startFromZero False), within a float step (more exact log10: math.rs),
/// into the float32 array `out` (at least musicnn_frame_count(len) * 96 long, C-contiguous, writable; row = frame);
/// returns the frame count.
/// streaming=True: frames as the streaming FrameCutter makes them (TensorflowPredictEffnetDiscogs; see musicnn::mels).
#[pyfunction]
#[pyo3(signature = (signal, out, streaming = false))]
fn musicnn_mels(py: Python<'_>, signal: &Bound<'_, PyAny>, out: &Bound<'_, PyAny>, streaming: bool) -> PyResult<usize> {
    with_buffers(py, signal, out, |x, o| {
        let n = musicnn::frame_starts(x.len()).len();
        if o.len() < n * musicnn::BANDS {
            return Err(format!("out holds {} values, {} needed", o.len(), n * musicnn::BANDS));
        }
        musicnn::mels(x, o, streaming);
        Ok(n)
    })
}

/// The 4096-point FFT of `signal` (4096 float32) into `out` (4098 float32: 2049 interleaved complex values), for
/// dsp/check.py to compare against FFTW itself.
#[pyfunction]
fn _rfft4096(py: Python<'_>, signal: &Bound<'_, PyAny>, out: &Bound<'_, PyAny>) -> PyResult<usize> {
    with_buffers(py, signal, out, |x, o| {
        let x: &[f32; 4096] = x.try_into().map_err(|_| "signal must hold 4096 values".to_string())?;
        let o: &mut [f32; 4098] = o.try_into().map_err(|_| "out must hold 4098 values".to_string())?;
        fft4096::rfft4096(x, o);
        Ok(4098)
    })
}

/// Essentia's KeyExtractor(profileType="edma", sampleRate=44100) on a 44.1 kHz mono float32 `signal` (more exact
/// libm: math.rs):
/// (key, "major" or "minor", strength). See key.rs.
#[pyfunction]
fn key_edma(py: Python<'_>, signal: &Bound<'_, PyAny>) -> PyResult<(&'static str, &'static str, f32)> {
    let buf = PyBuffer::<f32>::get(signal)?;
    if !buf.is_c_contiguous() {
        return Err(PyValueError::new_err("expected a C-contiguous float32 array"));
    }
    if buf.item_count() == 0 {
        return Err(PyValueError::new_err("KeyExtractor: empty input signal"));
    }
    let (p, n) = (buf.buf_ptr() as usize, buf.item_count());
    // SAFETY: the buffer stays alive (we hold it) and is only read while the GIL is released.
    let (k, minor, strength) = py.detach(|| {
        let x = unsafe { std::slice::from_raw_parts(p as *const f32, n) };
        key::key_of(&key::hpcps(x))
    });
    drop(buf);
    Ok((key::KEYS[k], if minor { "minor" } else { "major" }, strength))
}

/// Every frame's HPCP of key_edma into `out` (at least frames * 12 float32), for dsp/check.py; returns the frame count.
#[pyfunction]
fn _key_hpcps(py: Python<'_>, signal: &Bound<'_, PyAny>, out: &Bound<'_, PyAny>) -> PyResult<usize> {
    with_buffers(py, signal, out, |x, o| {
        let h = key::hpcps(x);
        if o.len() < h.len() * 12 {
            return Err(format!("out holds {} values, {} needed", o.len(), h.len() * 12));
        }
        for (k, f) in h.iter().enumerate() {
            o[12 * k..12 * k + 12].copy_from_slice(f);
        }
        Ok(h.len())
    })
}

/// key_edma's steps on one 4096-sample frame: (spectrum, peak frequencies, peak magnitudes, whitened, HPCP).
#[pyfunction]
fn _key_frame_steps(frame: &Bound<'_, PyAny>) -> PyResult<(Vec<f32>, Vec<f32>, Vec<f32>, Vec<f32>, Vec<f32>)> {
    let x = read_f32(frame)?;
    if x.len() != 4096 {
        return Err(PyValueError::new_err("expected 4096 samples"));
    }
    Ok(key::frame_steps(&x))
}

/// fftw.rs's FFTs for dsp/check.py to compare against FFTW: `kind` "r2c" (n samples -> n + 2 floats) or "c2r"
/// (n + 2 floats -> n samples), n a power of two up to 2^fftw::MAX_P. Returns the output length.
#[pyfunction]
fn _rfft(py: Python<'_>, kind: String, signal: &Bound<'_, PyAny>, out: &Bound<'_, PyAny>) -> PyResult<usize> {
    with_buffers(py, signal, out, |x, o| {
        let n = if kind == "r2c" { x.len() } else { o.len() };
        let fits = if kind == "r2c" { o.len() == n + 2 } else { x.len() == n + 2 };
        if !(fits && n.is_power_of_two() && n >= 2 && n.trailing_zeros() <= fftw::MAX_P) {
            return Err(format!("wrong sizes for {kind}"));
        }
        match kind.as_str() {
            "r2c" => fftw::r2c(x, o),
            "c2r" => fftw::c2r(&mut x.to_vec(), o),
            _ => return Err(format!("unknown kind {kind}")),
        }
        Ok(o.len())
    })
}

/// fftw::MAX_P, for dsp/check.py.
#[pyfunction]
fn _rfft_max_p() -> u32 {
    fftw::MAX_P
}

/// BeatTrackerMultiFeature's five onset detection functions (rms, complex, melflux, beat_emphasis, infogain), for
/// dsp/check.py.
#[pyfunction]
fn _bpm_odfs(py: Python<'_>, signal: &Bound<'_, PyAny>) -> PyResult<Vec<Vec<f32>>> {
    let x = read_f32(signal)?;
    let o = py.detach(|| bpm::onsets(&x));
    Ok(vec![o.rms, o.complex, o.melflux, o.beat_emphasis, o.infogain])
}

/// Essentia's RhythmExtractor2013(method="multifeature", minTempo, maxTempo) on a 44.1 kHz mono float32 signal:
/// (bpm, ticks in seconds, confidence). See bpm.rs; `order`: the order the five beat trackers draw rand() numbers in
/// (Essentia's: infogain, beat_emphasis, melflux, rms, complex).
#[pyfunction]
#[pyo3(signature = (signal, min_tempo = 40, max_tempo = 208, order = [4, 3, 2, 0, 1]))]
fn rhythm_multifeature(py: Python<'_>, signal: &Bound<'_, PyAny>, min_tempo: i32, max_tempo: i32, order: [usize; 5])
    -> PyResult<(f32, Vec<f32>, f32)> {
    let x = read_f32(signal)?;
    Ok(py.detach(|| bpm::rhythm(&x, min_tempo, max_tempo, order)))
}

/// One TempoTapDegara (resample 1 or 2) on an onset detection function, rand() from `seed` (as after srand(seed)),
/// for dsp/check.py: (ticks, the rand state after).
#[pyfunction]
fn _degara(odf: &Bound<'_, PyAny>, resample: usize, min_tempo: i32, max_tempo: i32, seed: u32) -> PyResult<(Vec<f32>, u32)> {
    let x = read_f32(odf)?;
    let mut r = bpm::Rand::seeded(seed);
    let t = bpm::Degara::new(resample, min_tempo, max_tempo).ticks(&x, &mut r);
    Ok((t, r.state()))
}

/// TempoTapMaxAgreement on candidate tick lists, for dsp/check.py: (ticks, confidence).
#[pyfunction]
fn _max_agreement(candidates: Vec<Vec<f32>>) -> (Vec<f32>, f32) {
    bpm::max_agreement(&candidates)
}

// ---------------------------------------------------------------------------------------------------
// KeyCNN and groove_genre's window features (crates/features: librosa's CQT, STFT, HPSS and chroma; docs/RUST.md
// stage 3). Plain Rust, so in every build.
// ---------------------------------------------------------------------------------------------------

/// Float64 values as a new bytearray (numpy.frombuffer(..., dtype=float64)).
fn f64_bytearray(py: Python<'_>, x: &[f64]) -> PyResult<Py<PyAny>> {
    let b = pyo3::types::PyByteArray::new_with(py, x.len() * 8, |dst: &mut [u8]| {
        for (d, v) in dst.chunks_exact_mut(8).zip(x) {
            d.copy_from_slice(&v.to_le_bytes());
        }
        Ok(())
    })?;
    Ok(b.into_any().unbind())
}

/// A float32 array's shape and values (C-contiguous).
fn read_f32_shaped(obj: &Bound<'_, PyAny>) -> PyResult<(Vec<usize>, Vec<f32>)> {
    let buf = PyBuffer::<f32>::get(obj)?;
    if !buf.is_c_contiguous() {
        return Err(PyValueError::new_err("expected a C-contiguous float32 array"));
    }
    Ok((buf.shape().to_vec(), buf.to_vec(obj.py())?))
}

/// MusicalKeyCNN's KeyNet: `KeyNet([(w, scale, shift)] for conv1..conv9)` with keynet.npz's float32 arrays.
#[pyclass(frozen)]
struct KeyNet(features::keycnn::KeyNet);

#[pymethods]
impl KeyNet {
    #[new]
    fn new(layers: Vec<(Bound<'_, PyAny>, Bound<'_, PyAny>, Bound<'_, PyAny>)>) -> PyResult<Self> {
        let mut ls = Vec::with_capacity(layers.len());
        for (w, scale, shift) in &layers {
            let (shape, w) = read_f32_shaped(w)?;
            ls.push((shape, w, read_f32(scale)?, read_f32(shift)?));
        }
        features::keycnn::KeyNet::new(ls).map(KeyNet).map_err(PyValueError::new_err)
    }

    /// The 24 logits for mono 44.1 kHz float32 audio (CQT and net in Rust). ValueError when it is too short.
    fn logits(&self, py: Python<'_>, mono44: &Bound<'_, PyAny>) -> PyResult<Vec<f64>> {
        let x = read_f32(mono44)?;
        py.detach(|| self.0.logits(&x)).map_err(PyValueError::new_err)
    }

    /// The 24 logits for a (105, frames) float32 spectrogram (the net alone).
    fn forward(&self, py: Python<'_>, spec: &Bound<'_, PyAny>) -> PyResult<Vec<f64>> {
        let (shape, x) = read_f32_shaped(spec)?;
        if shape.len() != 2 {
            return Err(PyValueError::new_err("expected a (bins, frames) array"));
        }
        let xd: Vec<f64> = x.iter().map(|&v| v as f64).collect();
        py.detach(|| self.0.forward(&xd, shape[0], shape[1])).map_err(PyValueError::new_err)
    }
}

/// KeyCNN's input, log1p |CQT| of mono 44.1 kHz audio: (float64 bytes, (105, frames)).
#[pyfunction]
fn keycnn_spectrogram(py: Python<'_>, mono44: &Bound<'_, PyAny>) -> PyResult<(Py<PyAny>, (usize, usize))> {
    let x = read_f32(mono44)?;
    let (h, w, s) = py.detach(|| features::keycnn::spectrogram(&x)).map_err(PyValueError::new_err)?;
    Ok((f64_bytearray(py, &s)?, (h, w)))
}

/// groove_genre.analyze_window(y, bpm_hint) for mono 22.05 kHz float32 audio: the same dict.
#[pyfunction]
#[pyo3(signature = (y, bpm_hint=None))]
fn groove_window<'py>(py: Python<'py>, y: &Bound<'py, PyAny>, bpm_hint: Option<f64>)
    -> PyResult<Bound<'py, pyo3::types::PyDict>> {
    use pyo3::types::PyDict;
    let x = read_f32(y)?;
    let w = py.detach(|| features::groove::analyze_window(&x, bpm_hint));
    let d = PyDict::new(py);
    d.set_item("bpm", w.bpm)?;
    d.set_item("kick_contrast", w.kick_contrast)?;
    d.set_item("kick_level", w.kick_level)?;
    d.set_item("kick_ms", w.kick_ms)?;
    d.set_item("rumble", w.rumble)?;
    d.set_item("gallop", w.gallop)?;
    d.set_item("bass_swell", w.bass_swell)?;
    d.set_item("hat_offbeat", w.hat_offbeat)?;
    d.set_item("hat_16ths", w.hat_16ths)?;
    d.set_item("pump", w.pump)?;
    d.set_item("chord_change", w.chord_change)?;
    d.set_item("chroma_dist", w.chroma_dist)?;
    d.set_item("minor", w.minor)?;
    d.set_item("key_conf", w.key_conf)?;
    d.set_item("melodic_ratio", w.melodic_ratio)?;
    let profiles = PyDict::new(py);
    profiles.set_item("kick", w.kick)?;
    profiles.set_item("bass", w.bass)?;
    profiles.set_item("hats", w.hats)?;
    d.set_item("profiles", profiles)?;
    Ok(d)
}

/// groove_genre's spectra of a window, for checks: (|STFT|, harmonic, percussive, chroma) as float64 bytes, bins,
/// frames (each bin after bin; chroma 12 rows).
#[pyfunction]
fn _groove_spectra(py: Python<'_>, y: &Bound<'_, PyAny>) -> PyResult<(Py<PyAny>, Py<PyAny>, Py<PyAny>, Py<PyAny>, usize, usize)> {
    let x = read_f32(y)?;
    let (bins, frames, s, h, p, c) = py.detach(|| features::groove::spectra(&x));
    Ok((f64_bytearray(py, &s)?, f64_bytearray(py, &h)?, f64_bytearray(py, &p)?, f64_bytearray(py, &c)?, bins, frames))
}

/// The CQT's 2:1 downsampling (soxr HQ's filter, without librosa's sqrt(2) scale), for checks: float64 bytes.
#[pyfunction]
fn _halve(py: Python<'_>, x: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let v: Vec<f64> = read_f32(x)?.into_iter().map(f64::from).collect();
    let out = py.detach(|| features::halve::halve(&v));
    f64_bytearray(py, &out)
}

// ---------------------------------------------------------------------------------------------------
// Decoding (crates/audio, FFmpeg): only in a module built with the `ffmpeg` feature (docs/RUST.md stage 1).
// ---------------------------------------------------------------------------------------------------

/// Float32 samples as a new (writable) bytearray, the Vec freed before numpy wraps it.
fn f32_bytearray(py: Python<'_>, x: Vec<f32>) -> PyResult<Py<PyAny>> {
    let b = pyo3::types::PyByteArray::new_with(py, x.len() * 4, |dst: &mut [u8]| {
        for (d, v) in dst.chunks_exact_mut(4).zip(&x) {
            d.copy_from_slice(&v.to_le_bytes());
        }
        Ok(())
    })?;
    Ok(b.into_any().unbind())
}

#[cfg(feature = "ffmpeg")]
fn audio_err(e: audio::Error) -> PyErr {
    match e {
        audio::Error::NotFound(s) => pyo3::exceptions::PyFileNotFoundError::new_err(s),
        audio::Error::Other(s) => PyValueError::new_err(s),
    }
}

/// `analysis._av_decode` in Rust: (interleaved stereo float32 as a bytearray, rate, channels at most 2, packets
/// skipped as damaged).
#[cfg(feature = "ffmpeg")]
#[pyfunction]
fn decode_audio(py: Python<'_>, path: std::path::PathBuf) -> PyResult<(Py<PyAny>, f64, usize, usize)> {
    let d = py.detach(|| audio::decode(&path)).map_err(audio_err)?;
    Ok((f32_bytearray(py, d.stereo)?, d.sample_rate as f64, d.channels, d.skipped))
}

/// `standalone.decode_stems` in Rust: the 4 stems (streams 1-4) as mono float32 bytearrays at `rate`, or None.
#[cfg(feature = "ffmpeg")]
#[pyfunction]
fn decode_stems(py: Python<'_>, path: std::path::PathBuf, rate: u32) -> PyResult<Option<Vec<Py<PyAny>>>> {
    let s = py.detach(|| audio::decode_stems(&path, rate)).map_err(audio_err)?;
    s.map(|v| v.into_iter().map(|x| f32_bytearray(py, x)).collect()).transpose()
}

/// `traktor.audio_offset`'s ffprobe call in Rust: (sample rate, start_time or the first packet's pts_time, as ffprobe
/// prints them), or None where ffprobe prints nothing.
#[cfg(feature = "ffmpeg")]
#[pyfunction]
fn probe_offset(py: Python<'_>, path: std::path::PathBuf, packet: bool) -> Option<(i64, String)> {
    py.detach(|| audio::probe_offset(&path, packet))
}

/// The FFmpeg version the decoder runs on.
#[cfg(feature = "ffmpeg")]
#[pyfunction]
fn ffmpeg_version() -> String {
    audio::ffmpeg_version()
}

// The model graphs (crates/nets, TensorFlow 2.15 C): only in a module built with the `tf` feature (docs/RUST.md
// stage 2).
// ---------------------------------------------------------------------------------------------------

#[cfg(feature = "tf")]
fn nets_err(e: nets::Error) -> PyErr {
    match e {
        nets::Error::NotFound(s) => pyo3::exceptions::PyFileNotFoundError::new_err(s),
        nets::Error::NotLoaded(s) | nets::Error::Other(s) => pyo3::exceptions::PyRuntimeError::new_err(s),
    }
}

/// The TensorFlow library opened once (stage 15-5a): TRACK_ANALYZER_TENSORFLOW (the file) when set, else the one in
/// the installed tensorflow package's folder, the file Python TensorFlow loads too.
#[cfg(feature = "tf")]
fn tensorflow(py: Python<'_>) -> PyResult<()> {
    if nets::loaded().is_some() {
        return Ok(());
    }
    let lib = match std::env::var_os("TRACK_ANALYZER_TENSORFLOW") {
        Some(p) => std::path::PathBuf::from(p),
        None => {
            let spec = py.import("importlib.util")?.call_method1("find_spec", ("tensorflow",))?;
            if spec.is_none() {
                return Err(pyo3::exceptions::PyRuntimeError::new_err("no tensorflow package to take its library from"));
            }
            let init: std::path::PathBuf = spec.getattr("origin")?.extract()?;
            let dir = init.parent().unwrap_or(std::path::Path::new("")).to_path_buf();
            if cfg!(windows) { dir.join("python").join(nets::LIBRARY) } else { dir.join(nets::LIBRARY) }
        }
    };
    py.detach(|| nets::load(&lib)).map_err(nets_err)
}

/// A frozen graph (.pb) in a TensorFlow 2.15 C session, as `analysis._session` makes one on Python TensorFlow.
#[cfg(feature = "tf")]
#[pyclass(frozen)]
struct TfSession(nets::Session);

#[cfg(feature = "tf")]
#[pymethods]
impl TfSession {
    #[new]
    fn new(py: Python<'_>, pb: std::path::PathBuf) -> PyResult<Self> {
        tensorflow(py)?;
        py.detach(|| nets::Session::load(&pb)).map(TfSession).map_err(nets_err)
    }

    /// One session run. feeds: (tensor name, C-contiguous float32 array) pairs; outputs: tensor names ("op" or
    /// "op:i"). Returns (float32 bytearray, shape) per output.
    fn run(&self, py: Python<'_>, feeds: Vec<(String, Bound<'_, PyAny>)>, outputs: Vec<String>)
        -> PyResult<Vec<(Py<PyAny>, Vec<i64>)>> {
        let mut data = Vec::with_capacity(feeds.len());
        for (name, arr) in &feeds {
            let buf = PyBuffer::<f32>::get(arr)?;
            if !buf.is_c_contiguous() {
                return Err(PyValueError::new_err(format!("feed {name}: expected a C-contiguous float32 array")));
            }
            let shape: Vec<i64> = buf.shape().iter().map(|&d| d as i64).collect();
            data.push((name.as_str(), shape, buf.to_vec(py)?));
        }
        let got = py.detach(|| {
            let f: Vec<(&str, &[i64], &[f32])> = data.iter().map(|(n, s, d)| (*n, s.as_slice(), d.as_slice())).collect();
            let o: Vec<&str> = outputs.iter().map(String::as_str).collect();
            self.0.run(&f, &o)
        }).map_err(nets_err)?;
        got.into_iter().map(|t| Ok((f32_bytearray(py, t.data)?, t.shape))).collect()
    }
}

/// The TensorFlow C library's version.
#[cfg(feature = "tf")]
#[pyfunction]
fn tf_version(py: Python<'_>) -> PyResult<String> {
    tensorflow(py)?;
    nets::version().map_err(nets_err)
}

#[pymodule]
fn track_analyzer_dsp(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(loudness_ebur128, m)?)?;
    m.add_function(wrap_pyfunction!(resample_max_len, m)?)?;
    m.add_function(wrap_pyfunction!(resample_sinc_medium, m)?)?;
    m.add_function(wrap_pyfunction!(resample_linear, m)?)?;
    m.add_function(wrap_pyfunction!(musicnn_frame_count, m)?)?;
    m.add_function(wrap_pyfunction!(musicnn_mels, m)?)?;
    m.add_function(wrap_pyfunction!(_rfft4096, m)?)?;
    m.add_function(wrap_pyfunction!(key_edma, m)?)?;
    m.add_function(wrap_pyfunction!(_rfft, m)?)?;
    m.add_function(wrap_pyfunction!(_rfft_max_p, m)?)?;
    m.add_function(wrap_pyfunction!(_bpm_odfs, m)?)?;
    m.add_function(wrap_pyfunction!(rhythm_multifeature, m)?)?;
    m.add_function(wrap_pyfunction!(_degara, m)?)?;
    m.add_function(wrap_pyfunction!(_max_agreement, m)?)?;
    m.add_function(wrap_pyfunction!(_key_hpcps, m)?)?;
    m.add_function(wrap_pyfunction!(_key_frame_steps, m)?)?;
    m.add_class::<KeyNet>()?;
    m.add_class::<mixpool::MixPool>()?;
    m.add_function(wrap_pyfunction!(keycnn_spectrogram, m)?)?;
    m.add_function(wrap_pyfunction!(groove_window, m)?)?;
    m.add_function(wrap_pyfunction!(_groove_spectra, m)?)?;
    m.add_function(wrap_pyfunction!(_halve, m)?)?;
    glue::register(m)?;
    tags::register(m)?;
    ml::register(m)?;
    traktor::register(m)?;
    rekordbox::register(m)?;
    collection::register(m)?;
    colledit::register(m)?;
    scanloop::register(m)?;
    find::register(m)?;
    jobs::register(m)?;
    edits::register(m)?;
    smalls::register(m)?;
    plans::register(m)?;
    tempo::register(m)?;
    mixes::register(m)?;
    mixtools::register(m)?;
    clips::register(m)?;
    clipdesc::register(m)?;
    groove::register(m)?;
    check::register(m)?;
    standalone::register(m)?;
    #[cfg(feature = "ffmpeg")]
    {
        m.add_function(wrap_pyfunction!(decode_audio, m)?)?;
        m.add_function(wrap_pyfunction!(decode_stems, m)?)?;
        m.add_function(wrap_pyfunction!(ffmpeg_version, m)?)?;
        m.add_function(wrap_pyfunction!(probe_offset, m)?)?;
    }
    #[cfg(feature = "tf")]
    {
        m.add_class::<TfSession>()?;
        m.add_function(wrap_pyfunction!(tf_version, m)?)?;
    }
    #[cfg(feature = "core")]
    m.add_function(wrap_pyfunction!(pipeline::analyze_core, m)?)?;
    Ok(())
}
