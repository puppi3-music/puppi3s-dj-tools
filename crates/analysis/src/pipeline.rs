//! `analyze_core`: the track part of `analysis.analyze_file` in Rust (docs/RUST.md stage 4b): decoding, loudness,
//! BPM and key, KeyCNN, EffNet and its heads, MAEST, the cache rows, the style scores and DJ genres, and a mix's
//! timeline with its segments measured on threads. What later stages port (colour and my-genre prediction, the tempo
//! stretch, the mix steps after the timeline) stays in Python, reached through [`Hooks`]. Every step does what the
//! Python code does, in its order and its arithmetic, so the result is the same to the bit.

use crate::np::{mean_f32, mean_rows_f32, py_round};
use crate::{
    camelot, dj_genre, energy_arc, energy_curve, fmt_time, fold_bpm, label_scores, main_section_mask, masked_mean,
    masked_rows_mean, round_bpm, share, share_above, top_styles, window_energy_db, Rule, Scores,
    ARC_FEATURES,
};
use std::path::Path;

// ---- the result ------------------------------------------------------------------------------------------------

/// A value of the result, in Python's types: dicts keep their insertion order; `Obj` is what a hook returned, put in
/// the result as it is.
pub enum Out<O> {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<Out<O>>),
    Map(Vec<(String, Out<O>)>),
    Obj(O),
}

impl<O> Out<O> {
    fn map() -> Self {
        Out::Map(Vec::new())
    }

    /// `d[k] = v`: a key already there keeps its place.
    pub fn set(&mut self, k: &str, v: Out<O>) {
        if let Out::Map(m) = self {
            match m.iter_mut().find(|(key, _)| key == k) {
                Some(e) => e.1 = v,
                None => m.push((k.to_owned(), v)),
            }
        }
    }

    pub fn get(&self, k: &str) -> Option<&Out<O>> {
        match self {
            Out::Map(m) => m.iter().find(|(key, _)| key == k).map(|(_, v)| v),
            _ => None,
        }
    }

    fn get_mut(&mut self, k: &str) -> Option<&mut Out<O>> {
        match self {
            Out::Map(m) => m.iter_mut().find(|(key, _)| key == k).map(|(_, v)| v),
            _ => None,
        }
    }

    fn is_empty_map(&self) -> bool {
        matches!(self, Out::Map(m) if m.is_empty())
    }

    /// As the store's JSON (numbers, text and None only: the moods, instruments and extras).
    pub fn to_json(&self) -> store::pyjson::Json {
        use store::pyjson::Json;
        match self {
            Out::Null | Out::Obj(_) => Json::Null,
            Out::Bool(b) => Json::Bool(*b),
            Out::Int(i) => Json::Int(*i),
            Out::Float(x) => Json::Float(*x),
            Out::Str(s) => Json::Str(s.clone()),
            Out::List(v) => Json::List(v.iter().map(Out::to_json).collect()),
            Out::Map(m) => Json::Object(m.iter().map(|(k, v)| (k.clone(), v.to_json())).collect()),
        }
    }
}

fn float<O>(x: f64) -> Out<O> {
    Out::Float(x)
}

fn opt_int<O>(x: Option<i64>) -> Out<O> {
    x.map_or(Out::Null, Out::Int)
}

fn opt_float<O>(x: Option<f64>) -> Out<O> {
    x.map_or(Out::Null, Out::Float)
}

fn text<O>(s: impl Into<String>) -> Out<O> {
    Out::Str(s.into())
}

// ---- errors and hooks ------------------------------------------------------------------------------------------

/// Why the analysis stopped. Inside the style-model step, an error that is Python's RuntimeError (see
/// [`Hooks::runtime_message`]) becomes `styles_error` instead, as `except RuntimeError` there does.
#[derive(Debug)]
pub enum CoreError<E> {
    /// RuntimeError(text)
    Runtime(String),
    /// ValueError(text)
    Value(String),
    Audio(audio::Error),
    Nets(nets::Error),
    Store(store::Error),
    /// raised by a hook
    Hook(E),
}

impl<E> From<nets::Error> for CoreError<E> {
    fn from(e: nets::Error) -> Self {
        CoreError::Nets(e)
    }
}

/// The Python side: progress lines, the cache's SQL connection, the lazily loaded MAEST, and the steps that are
/// still Python's.
pub trait Hooks {
    /// What a hook returns into the result (a Python object).
    type Obj;
    /// A hook's error (a Python exception).
    type Error;

    /// `str(err)` when `err` is a RuntimeError (Python's `except RuntimeError` around the style model), else None.
    fn runtime_message(&self, err: &CoreError<Self::Error>) -> Option<String>;
    /// analyze_file's `say`: a progress line (shown with `progress`).
    fn say(&self, msg: &str) -> Result<(), Self::Error>;
    /// analysis.log: a line on stderr.
    fn log(&self, msg: &str) -> Result<(), Self::Error>;
    /// AudioPool.measure's meter: `line` kept updated in place on stderr; `last` ends it.
    fn meter(&self, line: &str, last: bool) -> Result<(), Self::Error>;
    /// analysis.stretch (Rubber Band): interleaved stereo at `sr`, from `src` BPM to `dst`.
    fn stretch(&self, stereo: Vec<f32>, sr: f64, src: f64, dst: f64) -> Result<Vec<f32>, Self::Error>;
    /// `with _db() as con: f(con)`: the cache's connection, committed when `f` succeeds. `length` gives the audio
    /// length for key recovery.
    fn sql<R, F>(&self, f: F) -> Result<R, CoreError<Self::Error>>
    where
        F: FnOnce(&mut dyn store::Sql, store::Length) -> store::Result<R>;
    /// maest_model(): loaded on first use, or None (off, not downloaded, failed to load).
    fn maest(&self) -> Result<Option<Maest<'_>>, Self::Error>;
    /// maest_classes()
    fn maest_classes(&self) -> Result<Vec<String>, Self::Error>;
    /// `_maest.get("why")`
    fn maest_why(&self) -> Result<Option<String>, Self::Error>;
    /// run_maest's failure on this track: `_maest["why"]` and its log line.
    fn maest_failed(&self, err: &str) -> Result<(), Self::Error>;
    /// keycnn.logits(python=True): for audio the Rust net refuses (under ~2 s).
    fn key_logits(&self, mono44: &[f32]) -> Result<Vec<f64>, Self::Error>;
    /// (predict_my_genre(emb_mean) if truthy, predict_my_genre(emb_mean, top=1, nearest=True)[0] if truthy).
    fn my_genre(&self, emb_mean: &[f32]) -> Result<(Option<Self::Obj>, Option<Self::Obj>), Self::Error>;
    /// A timeline segment's "my_genre": "<genre> <confidence:.2f>" of predict_my_genre(emb_mean, top=1), or None.
    fn segment_my_genre(&self, emb_mean: &[f32]) -> Result<Option<String>, Self::Error>;
    /// predict_color(...) if truthy.
    #[allow(clippy::too_many_arguments)]
    fn color(&self, emb_mean: &[f32], acts_mean: &[f32], info: &Out<Self::Obj>, maest_emb: Option<&[f32]>,
             instruments: Option<&Out<Self::Obj>>, extra: &Out<Self::Obj>) -> Result<Option<Self::Obj>, Self::Error>;
}

// ---- the models ------------------------------------------------------------------------------------------------

/// A model graph and the tensors to feed and fetch.
pub struct Net<'a> {
    pub sess: &'a nets::Session,
    pub input: String,
    pub output: String,
}

impl Net<'_> {
    /// Head.__call__ (TensorFlow­Predict2D): `rows × cols` in batches of 64 rows, the last one shorter. Returns the
    /// outputs, rows after rows, and their width.
    fn head(&self, x: &[f32], cols: usize) -> Result<(Vec<f32>, usize), CoreError<()>> {
        let rows = if cols == 0 { 0 } else { x.len() / cols };
        if rows == 0 {
            return Err(CoreError::Runtime("empty input".into()));
        }
        let mut out = Vec::new();
        for b in (0..rows).step_by(64) {
            let n = 64.min(rows - b);
            let got = self.sess.run(&[(&self.input, &[n as i64, cols as i64], &x[b * cols..(b + n) * cols])], &[&self.output])?;
            out.extend_from_slice(&got[0].data);
        }
        let width = out.len() / rows;
        Ok((out, width))
    }
}

/// discogs-effnet-bs64 (the graph alone) and the 400-style head.
pub struct Styles<'a> {
    pub embed: Net<'a>,
    pub head: Net<'a>,
    pub classes: Vec<String>,
}

/// MAEST-519 as one graph giving the style predictions and the layer-7 embeddings.
pub struct Maest<'a> {
    pub sess: &'a nets::Session,
    pub input: String,
    pub pred: String,
    pub emb: String,
}

/// What the Python side has loaded (style_models, mood_models, the instrument, voice and extra heads, KeyNet).
pub struct Models<'a> {
    /// Err: style_models()'s RuntimeError (not downloaded)
    pub styles: Result<Styles<'a>, String>,
    /// (mood, head, index of the positive class)
    pub moods: Vec<(String, Net<'a>, usize)>,
    /// (head, instrument_classes())
    pub instruments: Option<(Net<'a>, Vec<String>)>,
    /// (head, index of "voice")
    pub voice: Option<(Net<'a>, usize)>,
    pub extras: Vec<(String, Net<'a>)>,
    pub keynet: Option<&'a features::keycnn::KeyNet>,
    /// keycnn.key_name(i), keycnn.camelot_of(i) for the 24 classes
    pub keys: Vec<(String, String)>,
    pub rules: &'a [Rule],
}

/// analyze_file's arguments and the settings it reads.
pub struct Opts {
    /// str(resolve_audio(path))
    pub path: String,
    pub segment_seconds: Option<f64>,
    pub timeline: bool,
    pub genre_bpm: Option<f64>,
    pub tempo: Option<(f64, f64)>,
    pub own_bpm: Option<f64>,
    pub bpm_min: f64,
    pub bpm_max: f64,
    /// f"{BPM_MIN:g}-{BPM_MAX:g}"
    pub bpm_range: String,
    pub mix_threshold: f64,
    pub use_maest: bool,
    pub maest_blocks: usize,
    pub maest_weight: f64,
    pub main_section_db: f64,
    /// tracklist.SILENCE
    pub silence: f64,
    pub cache_version: String,
    /// AudioPool's process count, here the timeline's threads
    pub workers: usize,
    /// my_genre_model() is not None
    pub my_genre_model: bool,
}

/// What the mix steps after the timeline need (Python's locals there).
pub struct MixState {
    pub mono44: Vec<f32>,
    pub short: Vec<f32>,
    /// EffNet's style activations (rows × 400), None after a styles_error
    pub acts: Option<(Vec<f32>, usize)>,
    pub scores: Option<Vec<(String, f64)>>,
    /// mood_patches(emb), None when the style step didn't get that far
    pub mood_patches: Option<Vec<(String, Vec<f32>)>>,
    pub duration: f64,
    /// genre_bpm after `round_bpm(fold_bpm(...))`, when that ran
    pub genre_bpm: Option<i64>,
}

pub struct Output<O> {
    /// the result up to the timeline (highlights, timeline and the mix steps come after it)
    pub result: Out<O>,
    pub timeline: Option<Out<O>>,
    /// for a mix
    pub mix: Option<MixState>,
}

// ---- small steps -----------------------------------------------------------------------------------------------

const EFFNET_PATCH: usize = 128;
const EFFNET_PATCH_HOP: usize = 62;
const EFFNET_BATCH: usize = 64;
const EFFNET_HOP: usize = 62 * 256;
const EFFNET_WIN: usize = 128 * 256;
const MAEST_MEL_MEAN: f64 = 2.06755686098554;
const MAEST_MEL_STD: f64 = 1.268292820667291;
const MAEST_PATCH: usize = 1876;
const MAEST_PATCH_HOP: usize = 1875;
const LOUDNESS_MAX_SR: f64 = 88200.0;
const VOICE_FEATURES: [&str; 2] = ["vocals", "vocal_share"];

fn resample_medium<E>(x: &[f32], sr: f64, out_sr: f64) -> Result<Vec<f32>, CoreError<E>> {
    let mut out = vec![0f32; dsp::resample::max_output_len(x.len(), sr, out_sr)];
    let n = dsp::resample::sinc_medium(x, &mut out, sr, out_sr, dsp::resample::Fused { icoeff: false, acc: false })
        .map_err(CoreError::Value)?;
    out.truncate(n);
    Ok(out)
}

fn resample_linear<E>(x: &[f32], sr: f64, out_sr: f64) -> Result<Vec<f32>, CoreError<E>> {
    let mut out = vec![0f32; dsp::resample::max_output_len(x.len(), sr, out_sr)];
    let n = dsp::resample::linear(x, &mut out, sr, out_sr, true).map_err(CoreError::Value)?;
    out.truncate(n);
    Ok(out)
}

/// mono_mix: (L+R)*0.5 in float32, or the left channel of a mono file.
fn mono_mix(stereo: &[f32], nch: usize) -> Vec<f32> {
    if nch == 1 {
        stereo.iter().step_by(2).copied().collect()
    } else {
        stereo.chunks_exact(2).map(|lr| (lr[0] + lr[1]) * 0.5f32).collect()
    }
}

fn split_channels(stereo: &[f32]) -> (Vec<f32>, Vec<f32>) {
    (stereo.iter().step_by(2).copied().collect(), stereo.iter().skip(1).step_by(2).copied().collect())
}

/// loudness(stereo, sr): (short-term LUFS, integrated, range); over 88.2 kHz measured at 48 kHz.
fn loudness<E>(stereo: &[f32], sr: f64) -> Result<(Vec<f32>, f32, f32), CoreError<E>> {
    if stereo.is_empty() || stereo.len() % 2 != 0 {
        return Err(CoreError::Value("expected a non-empty (n, 2) float32 array".into()));
    }
    let (mut l, mut r) = split_channels(stereo);
    let mut sr = sr;
    if sr > LOUDNESS_MAX_SR {
        l = resample_medium(&l, sr, 48000.0)?;
        r = resample_medium(&r, sr, 48000.0)?;
        sr = 48000.0;
    }
    let x = dsp::loudness::ebur128(&l, &r, sr, dsp::loudness::Contract::FmaBx, true);
    Ok((x.short_term, x.integrated, x.range))
}

/// key_of: (key, scale, strength).
fn key_of<E>(mono44: &[f32]) -> Result<(&'static str, &'static str, f64), CoreError<E>> {
    if mono44.is_empty() {
        return Err(CoreError::Value("KeyExtractor: empty input signal".into()));
    }
    let (k, minor, strength) = dsp::key::key_of(&dsp::key::hpcps(mono44));
    Ok((dsp::key::KEYS[k], if minor { "minor" } else { "major" }, strength as f64))
}

/// rhythm()'s tempo window.
fn tempo_window(o: &Opts) -> (i32, i32) {
    let lo = (o.bpm_min as i64).clamp(i64::MIN, 180).max(40);
    let hi = (o.bpm_max as i64).clamp(i64::MIN, 250).max(60);
    (lo as i32, hi as i32)
}

/// key_cnn(mono44): cnn_key, cnn_camelot, cnn_confidence (the winner's softmax, 3 places).
fn key_cnn<H: Hooks>(h: &H, m: &Models, mono44: &[f32], result: &mut Out<H::Obj>) -> Result<(), CoreError<H::Error>> {
    let z = match m.keynet.map(|net| net.logits(mono44)) {
        Some(Ok(z)) => z,
        _ => h.key_logits(mono44).map_err(CoreError::Hook)?,
    };
    let top = z.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let probs: Vec<f64> = z.iter().map(|v| (v - top).exp()).collect();
    let sum = crate::np::pairwise_sum_f64(&probs);
    // np.argmax: the first of the highest
    let i = z.iter().enumerate().fold(0, |best, (k, v)| if *v > z[best] { k } else { best });
    let (name, cam) = &m.keys[i];
    result.set("cnn_key", text(name.clone()));
    result.set("cnn_camelot", text(cam.clone()));
    result.set("cnn_confidence", float(py_round(probs[i] / sum, 3)));
    Ok(())
}

/// tracklist.first_sound: seconds before the first sample above SILENCE (compared in float32).
fn first_sound(mono: &[f32], silence: f64) -> f64 {
    let thr = silence as f32;
    mono.iter().position(|v| v.abs() > thr).map_or(0.0, |i| i as f64 / 44100.0)
}

fn bytes(x: &[f32]) -> Vec<u8> {
    x.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn floats(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

fn as_f64(x: &[f32]) -> Vec<f64> {
    x.iter().map(|&v| v as f64).collect()
}

/// A head's error as Python's `str(err)`.
fn err_text<E>(e: &CoreError<E>) -> String {
    match e {
        CoreError::Runtime(s) | CoreError::Value(s) => s.clone(),
        CoreError::Nets(e) => e.to_string(),
        CoreError::Audio(e) => e.to_string(),
        CoreError::Store(e) => e.to_string(),
        CoreError::Hook(_) => "error".into(),
    }
}

fn lift<E>(e: CoreError<()>) -> CoreError<E> {
    match e {
        CoreError::Runtime(s) => CoreError::Runtime(s),
        CoreError::Value(s) => CoreError::Value(s),
        CoreError::Audio(e) => CoreError::Audio(e),
        CoreError::Nets(e) => CoreError::Nets(e),
        CoreError::Store(e) => CoreError::Store(e),
        CoreError::Hook(()) => CoreError::Runtime("hook".into()),
    }
}

/// Column `idx` of a (rows × width) matrix, or numpy's IndexError text.
fn column(p: &[f32], width: usize, idx: usize) -> Result<Vec<f32>, CoreError<()>> {
    if idx >= width {
        return Err(CoreError::Value(format!("index {idx} is out of bounds for axis 1 with size {width}")));
    }
    Ok(p.chunks_exact(width).map(|r| r[idx]).collect())
}

// ---- EffNet and MAEST ------------------------------------------------------------------------------------------

/// effnet_embeddings(mono16): (patches × width, width), as TensorflowPredictEffnetDiscogs gives them: the patch
/// count's float32 arithmetic copied, the audio zero-padded to whole batches, the padding's patches dropped.
fn effnet_embeddings(mono16: &[f32], net: &Net) -> Result<(Vec<f32>, usize), CoreError<()>> {
    let f32_ = |v: f64| v as f32;
    let hops = f32_(((mono16.len() as f32) as f64 - 512.0 / 2.0) / (256f32 as f64));
    let n_frames = 1 + (hops as f64).ceil() as i64;
    let patch_hops = (n_frames as f32 - EFFNET_PATCH as f32) / EFFNET_PATCH_HOP as f32;
    let n_patches = 1 + (patch_hops as f64).floor() as i64;
    let n_batches = ((n_patches as f32 / EFFNET_BATCH as f32) as f64).ceil() as i64;
    let padding = n_batches * EFFNET_BATCH as i64 - n_patches;
    let padded;
    let x: &[f32] = if padding != 0 {
        if padding < 0 {
            return Err(CoreError::Value("negative dimensions are not allowed".into()));
        }
        let mut v = mono16.to_vec();
        v.resize(mono16.len() + padding as usize * EFFNET_PATCH_HOP * 256, 0.0);
        padded = v;
        &padded
    } else {
        mono16
    };
    let nf = dsp::musicnn::frame_starts(x.len()).len();
    let mut frames = vec![0f32; nf * dsp::musicnn::BANDS];
    dsp::musicnn::mels(x, &mut frames, true);
    let bands = dsp::musicnn::BANDS;
    let n_starts = if nf >= EFFNET_PATCH { (nf - EFFNET_PATCH) / EFFNET_PATCH_HOP + 1 } else { 0 };
    let mut out = Vec::new();
    let mut width = 0;
    let mut feed = Vec::with_capacity(EFFNET_BATCH * EFFNET_PATCH * bands);
    let mut b = 0;
    while b + EFFNET_BATCH <= n_starts {
        feed.clear();
        for j in 0..EFFNET_BATCH {
            let s = (b + j) * EFFNET_PATCH_HOP;
            feed.extend_from_slice(&frames[s * bands..(s + EFFNET_PATCH) * bands]);
        }
        let shape = [EFFNET_BATCH as i64, EFFNET_PATCH as i64, bands as i64];
        let got = net.sess.run(&[(&net.input, &shape, &feed)], &[&net.output])?;
        let t = &got[0];
        width = *t.shape.last().unwrap_or(&1) as usize;
        out.extend_from_slice(&t.data);
        b += EFFNET_BATCH;
    }
    if out.is_empty() {
        return Ok((Vec::new(), 0));
    }
    let rows = out.len() / width;
    if padding > 0 {
        out.truncate(rows.saturating_sub(padding as usize) * width);
    }
    Ok((out, width))
}

/// _maest_audio: the `blocks` most energetic 30 s blocks of the track, joined (a short track looped to 30 s).
fn maest_audio(mono16: &[f32], blocks: usize) -> Result<Vec<f32>, CoreError<()>> {
    const BLOCK: usize = 30 * 16000;
    let looped;
    let x: &[f32] = if mono16.len() < BLOCK {
        let reps = BLOCK.div_ceil(mono16.len().max(1));
        let mut v = Vec::with_capacity(BLOCK);
        for _ in 0..reps {
            v.extend_from_slice(mono16);
        }
        v.truncate(BLOCK);
        looped = v;
        &looped
    } else {
        mono16
    };
    let n = x.len() / BLOCK;
    let energy: Vec<f64> = (0..n)
        .map(|i| {
            let sq: Vec<f32> = x[i * BLOCK..(i + 1) * BLOCK].iter().map(|v| v * v).collect();
            mean_f32(&sq) as f64
        })
        .collect();
    // np.argsort(energy)[::-1][:k], sorted. Exact ties (silent blocks) keep numpy's order for up to 16 blocks, where
    // its sort is an insertion sort (stable).
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| energy[a].partial_cmp(&energy[b]).unwrap_or(std::cmp::Ordering::Equal));
    order.reverse();
    let mut chosen: Vec<usize> = order.into_iter().take(blocks.max(1)).collect();
    chosen.sort_unstable();
    if chosen.is_empty() {
        return Err(CoreError::Value("need at least one array to concatenate".into()));
    }
    Ok(chosen.iter().flat_map(|&i| x[i * BLOCK..(i + 1) * BLOCK].iter().copied()).collect())
}

/// run_maest's work: (style scores, embedding), each the mean over the patches.
fn maest_run(mono16: &[f32], m: &Maest, blocks: usize) -> Result<(Vec<f32>, Vec<f32>), CoreError<()>> {
    let audio = maest_audio(mono16, blocks)?;
    let bands = dsp::musicnn::BANDS;
    let nf = dsp::musicnn::frame_starts(audio.len()).len();
    let mut frames = vec![0f32; nf * bands];
    dsp::musicnn::mels(&audio, &mut frames, false);
    // (frames - MEAN) / (2 * STD): a float32 array and Python floats, computed in float32
    let (mean, scale) = (MAEST_MEL_MEAN as f32, (2.0 * MAEST_MEL_STD) as f32);
    frames.iter_mut().for_each(|v| *v = (*v - mean) / scale);
    let n = ((nf as i64 - MAEST_PATCH as i64).div_euclid(MAEST_PATCH_HOP as i64) + 1).max(0) as usize;
    let (mut preds, mut embs) = (Vec::with_capacity(n), Vec::with_capacity(n));
    for i in 0..n {
        let s = i * MAEST_PATCH_HOP;
        let patch = &frames[s * bands..(s + MAEST_PATCH) * bands];
        let got = m.sess.run(&[(&m.input, &[1, MAEST_PATCH as i64, bands as i64], patch)], &[&m.pred, &m.emb])?;
        preds.push(got[0].data.clone());
        let w = *got[1].shape.last().unwrap_or(&1) as usize;
        embs.push(mean_rows_f32(got[1].data.chunks_exact(w), w));
    }
    if preds.is_empty() {
        return Err(CoreError::Runtime("audio too short for a MAEST patch".into()));
    }
    let pw = preds[0].len();
    let ew = embs[0].len();
    Ok((mean_rows_f32(preds.iter().map(Vec::as_slice), pw), mean_rows_f32(embs.iter().map(Vec::as_slice), ew)))
}

// ---- the track part --------------------------------------------------------------------------------------------

/// What the style step leaves for the timeline and the mix steps (None after a styles_error).
#[derive(Default)]
struct Style {
    emb: Option<(Vec<f32>, usize)>,
    acts: Option<(Vec<f32>, usize)>,
    scores: Option<Vec<(String, f64)>>,
    mood_patches: Option<Vec<(String, Vec<f32>)>>,
    genre_bpm: Option<i64>,
}

fn genres_out<O>(g: Vec<crate::Genre>) -> Out<O> {
    Out::List(g.into_iter().map(|g| {
        let mut d = Out::map();
        d.set("genre", text(g.genre));
        d.set("score", float(g.score));
        if g.bpm_outside {
            d.set("note", text("BPM outside usual range"));
        }
        d
    }).collect())
}

fn styles_out<O>(s: Vec<(String, String, f64)>) -> Out<O> {
    Out::List(s.into_iter().map(|(style, parent, score)| {
        let mut d = Out::map();
        d.set("style", text(style));
        d.set("parent_genre", text(parent));
        d.set("score", float(score));
        d
    }).collect())
}

fn num<O>(v: Option<&Out<O>>) -> Option<f64> {
    match v {
        Some(Out::Int(i)) if *i != 0 => Some(*i as f64),
        Some(Out::Float(x)) if *x != 0.0 => Some(*x),
        _ => None,
    }
}

/// analysis.track_embedding's work on a cache miss: load_audio's mono 16 kHz signal, then pooled_effnet's means.
/// (seconds at 16 kHz, emb_mean, acts_mean) for cache_put, or the error as Python's `str(err)`.
pub fn track_embedding(path: &Path, styles: &Result<Styles, String>, main_section_db: f64) -> Result<(f64, Vec<f32>, Vec<f32>), String> {
    let d = audio::decode(path).map_err(|e| e.to_string())?;
    let sr = d.sample_rate as f64;
    let mono = mono_mix(&d.stereo, d.channels);
    drop(d);
    let mono16 = resample_linear::<()>(&mono, sr, 16000.0).map_err(|e| err_text(&e))?;
    drop(mono);
    let styles = styles.as_ref().map_err(Clone::clone)?;
    let (emb, ew) = effnet_embeddings(&mono16, &styles.embed).map_err(|e| err_text(&e))?;
    let (acts, aw) = styles.head.head(&emb, ew).map_err(|e| err_text(&e))?;
    let rows = acts.len() / aw;
    let mut mask = main_section_mask(&window_energy_db(&mono16, rows, EFFNET_HOP, EFFNET_WIN), main_section_db);
    if !mask.iter().any(|&k| k) {
        mask.iter_mut().for_each(|k| *k = true);
    }
    Ok((mono16.len() as f64 / 16000.0, masked_rows_mean(&emb, ew, &mask), masked_rows_mean(&acts, aw, &mask)))
}

/// What the heads on EffNet's embeddings give: (mood_patches, run_moods, run_instruments, run_extras).
type HeadsOut<O> = (Vec<(String, Vec<f32>)>, Out<O>, Option<Out<O>>, Out<O>);

/// mood_patches + run_moods, run_instruments and run_extras on EffNet's embeddings (`short`: the short-term loudness
/// for the energy arc), in Python's order; a head that fails on this track is logged and left out, as its `except`.
fn run_heads<O, E>(m: &Models, emb: &[f32], ew: usize, mask: &[bool], short: &[f32], log: &dyn Fn(&str) -> Result<(), E>)
    -> Result<HeadsOut<O>, E> {
    let mut patches = Vec::new();
    for (name, net, idx) in &m.moods {
        match net.head(emb, ew).and_then(|(p, w)| column(&p, w, *idx)) {
            Ok(p) => patches.push((name.clone(), p)),
            Err(e) => log(&format!("mood model {name} failed on this track ({})", err_text(&e)))?,
        }
    }
    let mut moods = Out::map();
    for (name, p) in &patches {
        moods.set(name, float(py_round(masked_mean(p, mask) as f64, 3)));
    }
    let mut inst = Out::map();
    if let Some((net, classes)) = &m.instruments {
        match net.head(emb, ew) {
            Ok((p, w)) => {
                let means = masked_rows_mean(&p, w, mask);
                for (c, v) in classes.iter().zip(means) {
                    inst.set(c, float(py_round(v as f64, 3)));
                }
            }
            Err(e) => log(&format!("instrument model failed on this track ({})", err_text(&e)))?,
        }
    }
    if let Some((net, idx)) = &m.voice {
        match net.head(emb, ew).and_then(|(p, w)| column(&p, w, *idx)) {
            Ok(v) => {
                inst.set("vocals", float(py_round(mean_f32(&v) as f64, 3)));
                inst.set("vocal_share", float(py_round(share_above(&v, 0.5), 3)));
            }
            Err(e) => log(&format!("vocals model failed on this track ({})", err_text(&e)))?,
        }
    }
    let instruments = (!inst.is_empty_map()).then_some(inst);
    let mut extra = Out::map();
    for (k, v) in ARC_FEATURES.iter().zip(energy_arc(short)) {
        extra.set(k, opt_float(v));
    }
    for (name, net) in &m.extras {
        match net.head(emb, ew).and_then(|(p, w)| column(&p, w, 0)) {
            Ok(v) => extra.set(name, float(py_round(mean_f32(&v) as f64, 3))),
            Err(e) => log(&format!("{name} model failed on this track ({})", err_text(&e)))?,
        }
    }
    Ok((patches, moods, instruments, extra))
}

/// What analysis.deep_features measures on a cache miss: the moods, instruments and extras (as stored), and MAEST's
/// (style scores, embedding) when it was asked for: None when not, Err(str(err)) when it failed on this track.
pub struct Deep {
    pub moods: store::pyjson::Json,
    pub instruments: Option<store::pyjson::Json>,
    pub extra: store::pyjson::Json,
    pub maest: Option<Result<(Vec<f32>, Vec<f32>), String>>,
}

/// analysis.deep_features after its cache lookup: load_audio, pooled_effnet, cache_put (`put_emb`: seconds at
/// 16 kHz, emb_mean, acts_mean), run_moods, run_instruments, run_extras on the short-term loudness and, with
/// `maest` given (maest_model(), asked for when run_maest runs, and TRACK_ANALYZER_MAEST_BLOCKS), run_maest; None
/// from maest_model() is run_maest's (None, None). The caller writes deep_put.
#[allow(clippy::type_complexity)]
pub fn deep_features<'m, E>(path: &Path, m: &Models, maest: Option<(&dyn Fn() -> Option<Maest<'m>>, usize)>, main_section_db: f64,
                        put_emb: &mut dyn FnMut(f64, &[f32], &[f32]) -> Result<(), E>,
                        log: &dyn Fn(&str) -> Result<(), E>) -> Result<Deep, CoreError<E>> {
    let d = audio::decode(path).map_err(CoreError::Audio)?;
    let sr = d.sample_rate as f64;
    let mono16 = {
        let mono = mono_mix(&d.stereo, d.channels);
        resample_linear(&mono, sr, 16000.0)?
    };
    let styles = m.styles.as_ref().map_err(|e| CoreError::Runtime(e.clone()))?;
    let (emb, ew) = effnet_embeddings(&mono16, &styles.embed).map_err(lift)?;
    let (acts, aw) = styles.head.head(&emb, ew).map_err(lift)?;
    let rows = acts.len() / aw;
    let mut mask = main_section_mask(&window_energy_db(&mono16, rows, EFFNET_HOP, EFFNET_WIN), main_section_db);
    if !mask.iter().any(|&k| k) {
        mask.iter_mut().for_each(|k| *k = true);
    }
    put_emb(mono16.len() as f64 / 16000.0, &masked_rows_mean(&emb, ew, &mask), &masked_rows_mean(&acts, aw, &mask))
        .map_err(CoreError::Hook)?;
    let (short, _, _) = loudness::<E>(&d.stereo, sr)?;
    drop(d);
    let (_, moods, instruments, extra) = run_heads::<(), E>(m, &emb, ew, &mask, &short, log).map_err(CoreError::Hook)?;
    let maest = match maest {
        Some((model, blocks)) => model().map(|model| maest_run(&mono16, &model, blocks).map_err(|e| err_text(&e))),
        None => None,
    };
    Ok(Deep { moods: moods.to_json(), instruments: instruments.as_ref().map(Out::to_json), extra: extra.to_json(), maest })
}

/// The `try:` block of analyze_file: EffNet, MAEST, styles, genres, moods, instruments, extras, the cache rows and
/// the colour.
#[allow(clippy::too_many_arguments)]
fn style_step<H: Hooks>(h: &H, o: &Opts, m: &Models, mono16: &[f32], short: &[f32], is_mix: bool,
                        result: &mut Out<H::Obj>, st: &mut Style) -> Result<(), CoreError<H::Error>> {
    let hook = CoreError::Hook;
    h.say("running the style model (EffNet)").map_err(hook)?;
    let styles = m.styles.as_ref().map_err(|e| CoreError::Runtime(e.clone()))?;
    let (emb, ew) = effnet_embeddings(mono16, &styles.embed).map_err(lift)?;
    let (acts, aw) = styles.head.head(&emb, ew).map_err(lift)?;
    let rows = acts.len() / aw;
    let mut mask = main_section_mask(&window_energy_db(mono16, rows, EFFNET_HOP, EFFNET_WIN), o.main_section_db);
    if !mask.iter().any(|&k| k) {
        mask.iter_mut().for_each(|k| *k = true);
    }
    let emb_mean = masked_rows_mean(&emb, ew, &mask);
    let acts_mean = masked_rows_mean(&acts, aw, &mask);
    let coverage = share(&mask);
    st.emb = Some((emb, ew));
    st.acts = Some((acts, aw));
    let duration16 = mono16.len() as f64 / 16000.0;
    let (eb, sb) = (bytes(&emb_mean), bytes(&acts_mean));
    h.sql(|sql, _| store::emb_put(sql, &o.path, &o.cache_version, duration16, &eb, &sb))?;

    let (mut maest_mean, mut maest_emb) = (None, None);
    if !is_mix {
        let cached = if o.use_maest {
            h.sql(|sql, len| store::maest_get(sql, &o.path, &o.cache_version, len))?
        } else {
            None
        };
        match cached {
            Some((s, e)) => (maest_mean, maest_emb) = (Some(floats(&s)), Some(floats(&e))),
            None => {
                if o.use_maest {
                    h.say("running MAEST (the slowest step)").map_err(hook)?;
                }
                if let Some(model) = h.maest().map_err(hook)? {
                    match maest_run(mono16, &model, o.maest_blocks) {
                        Ok((s, e)) => (maest_mean, maest_emb) = (Some(s), Some(e)),
                        Err(e) => h.maest_failed(&err_text(&e)).map_err(hook)?,
                    }
                }
            }
        }
    }
    let maest_classes = if maest_mean.is_some() { h.maest_classes().map_err(hook)? } else { Vec::new() };
    let ev = as_f64(&acts_mean);
    let mv = maest_mean.as_deref().map(as_f64);
    let e = Scores { classes: &styles.classes, values: &ev };
    let mscores = mv.as_ref().map(|v| Scores { classes: &maest_classes, values: v });
    if let Some(ms) = &mscores {
        if ms.values.len() != ms.classes.len() {
            return Err(CoreError::Value("MAEST classes and scores differ in length".into()));
        }
    }
    let scores = label_scores(&e, mscores.as_ref(), o.maest_weight);
    st.scores = Some(scores);
    let scores = st.scores.as_ref().expect("just set");
    if let Some(g) = o.genre_bpm.filter(|g| *g != 0.0) {
        let g = round_bpm(Some(fold_bpm(g, o.bpm_min, o.bpm_max))).expect("a folded BPM");
        st.genre_bpm = Some(g);
        if let Some(b) = num(result.get("bpm")) {
            if (g as f64 - b).abs() > 0.5 {
                result.set("genre_bpm", Out::Int(g));
            }
        }
    }
    let bpm = st.genre_bpm.map(|g| g as f64).filter(|g| *g != 0.0).or_else(|| num(result.get("bpm")));
    result.set("dj_genre", genres_out(dj_genre(scores, bpm, m.rules, 3)));
    result.set("discogs_styles", styles_out(top_styles(scores, 5, 0.05)));
    let mut basis = Out::map();
    basis.set("models", text(if maest_mean.is_some() { "EffNet + MAEST" } else { "EffNet" }));
    basis.set("main_section_share", float(py_round(coverage, 2)));
    if maest_mean.is_none() && !is_mix {
        if let Some(why) = h.maest_why().map_err(hook)?.filter(|w| !w.is_empty()) {
            basis.set("maest", text(why));
        }
    }
    result.set("genre_basis", basis);

    h.say("moods, instruments and colour").map_err(hook)?;
    let (mine, nearest) = h.my_genre(&emb_mean).map_err(hook)?;
    if let Some(v) = mine {
        result.set("my_genre", Out::Obj(v));
    }
    if let Some(v) = nearest {
        result.set("my_genre_nearest", Out::Obj(v));
    }
    let (emb, ew) = st.emb.as_ref().expect("set above");
    let (patches, moods, instruments, extra) = run_heads(m, emb, *ew, &mask, short, &|s: &str| h.log(s)).map_err(hook)?;
    st.mood_patches = Some(patches);
    if !moods.is_empty_map() {
        result.set("mood", moods_copy(&moods));
    }
    if let Some(inst) = &instruments {
        result.set("instruments", top_instruments(inst));
        if let Some(Out::Float(v)) = inst.get("vocal_share") {
            result.set("vocal_share", float(*v));
        }
    }
    if let Some(Out::Float(v)) = extra.get("approachability") {
        result.set("approachability", float(*v));
    }
    if !is_mix {
        let mut info = Out::map();
        let bpm = match o.tempo {
            Some((src, _)) => opt_int(round_bpm(Some(o.own_bpm.filter(|b| *b != 0.0).unwrap_or(src)))),
            None => num_out(result.get("bpm")),
        };
        info.set("bpm", bpm);
        let loud = result.get("loudness").expect("set first");
        info.set("lufs", num_out(loud.get("integrated_lufs")));
        info.set("loudness_range", num_out(loud.get("loudness_range_lu")));
        info.set("key", match result.get("key") { Some(Out::Str(s)) => text(s.clone()), _ => Out::Null });
        info.set("key_strength", num_out(result.get("key_strength")));
        if let Out::Map(ms) = &moods {
            for (k, v) in ms {
                if let Out::Float(x) = v {
                    info.set(&format!("mood_{k}"), float(*x));
                }
            }
        }
        let (mj, ij, xj) = (moods.to_json(), instruments.as_ref().map(Out::to_json), extra.to_json());
        let (me, ms) = (maest_emb.as_deref().map(bytes), maest_mean.as_deref().map(bytes));
        h.sql(|sql, _| store::deep_put(sql, &o.path, &o.cache_version, me.as_deref(), &mj, ij.as_ref(), Some(&xj), ms.as_deref()))?;
        if let Some(col) = h.color(&emb_mean, &acts_mean, &info, maest_emb.as_deref(), instruments.as_ref(), &extra).map_err(hook)? {
            result.set("color", Out::Obj(col));
        }
    }
    Ok(())
}

/// A number of the result again (int or float), or None.
fn num_out<O>(v: Option<&Out<O>>) -> Out<O> {
    match v {
        Some(Out::Int(i)) => Out::Int(*i),
        Some(Out::Float(x)) => Out::Float(*x),
        _ => Out::Null,
    }
}

fn moods_copy<O>(m: &Out<O>) -> Out<O> {
    match m {
        Out::Map(v) => Out::Map(v.iter().map(|(k, x)| (k.clone(), num_out(Some(x)))).collect()),
        _ => Out::Null,
    }
}

/// top_instruments: the 5 strongest of at least 0.1, vocals left out (ties in the classes' order).
fn top_instruments<O>(inst: &Out<O>) -> Out<O> {
    let Out::Map(items) = inst else { return Out::map() };
    let mut kept: Vec<(&str, f64)> = items
        .iter()
        .filter_map(|(k, v)| match v {
            Out::Float(x) if !VOICE_FEATURES.contains(&k.as_str()) && *x >= 0.1 => Some((k.as_str(), *x)),
            _ => None,
        })
        .collect();
    kept.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    Out::Map(kept.into_iter().take(5).map(|(k, v)| (k.to_owned(), Out::Float(v))).collect())
}

/// analyze_file up to the highlights: the result, the timeline (for a mix, or with segment_seconds) and, for a mix,
/// what the steps after it need.
pub fn analyze<H: Hooks>(h: &H, o: &Opts, m: &Models) -> Result<Output<H::Obj>, CoreError<H::Error>> {
    let hook = CoreError::Hook;
    let d = audio::decode(Path::new(&o.path)).map_err(CoreError::Audio)?;
    let sr = d.sample_rate as f64;
    let mut stereo = d.stereo;
    if let Some((src, dst)) = o.tempo {
        stereo = h.stretch(stereo, sr, src, dst).map_err(hook)?;
    }
    let mono44;
    let mono16;
    {
        let mono = mono_mix(&stereo, d.channels);
        mono16 = resample_linear(&mono, sr, 16000.0)?;
        mono44 = if sr == 44100.0 { mono } else { resample_medium(&mono, sr, 44100.0)? };
    }
    let duration = mono44.len() as f64 / 44100.0;
    let is_mix = duration >= o.mix_threshold;
    let seg_sec = match o.segment_seconds {
        None if is_mix && o.timeline => Some(120.0),
        s => s,
    }
    .filter(|s| *s != 0.0);

    let mut result = Out::map();
    result.set("file", text(o.path.clone()));
    result.set("duration", text(fmt_time(duration)));
    result.set("type", text(if is_mix { "dj_mix" } else { "track" }));

    h.say("measuring loudness").map_err(hook)?;
    let (short, lufs, lra) = loudness(&stereo, sr)?;
    drop(stereo);
    let mut loud = Out::map();
    loud.set("integrated_lufs", float(py_round(lufs as f64, 1)));
    loud.set("loudness_range_lu", float(py_round(lra as f64, 1)));
    result.set("loudness", loud);
    if is_mix {
        result.set("first_sound_seconds", float(py_round(first_sound(&mono44, o.silence), 2)));
    }

    if !is_mix {
        if let Some((_, dst)) = o.tempo {
            result.set("bpm", opt_int(round_bpm(Some(dst))));
        } else {
            h.say("detecting BPM and key").map_err(hook)?;
            let (lo, hi) = tempo_window(o);
            let (bpm, _ticks, conf) = dsp::bpm::rhythm(&mono44, lo, hi, [4, 3, 2, 0, 1]);
            let raw = bpm as f64;
            let folded = fold_bpm(raw, o.bpm_min, o.bpm_max);
            result.set("bpm", opt_int(round_bpm(Some(folded))));
            if (folded - raw).abs() > 0.5 {
                result.set("bpm_note", text(format!("detected {raw:.1}, folded into {} range", o.bpm_range)));
            }
            result.set("bpm_confidence", float(py_round(conf as f64, 2)));
        }
        let (k, s, strength) = key_of(&mono44)?;
        result.set("key", text(format!("{k} {s}")));
        result.set("camelot", camelot(k, s).map_or(Out::Null, Out::Str));
        result.set("key_strength", float(py_round(strength, 2)));
        key_cnn(h, m, &mono44, &mut result)?;
        result.set("energy_curve", Out::List(energy_curve(&short, duration, 16).into_iter().map(|(t, l)| {
            let mut d = Out::map();
            d.set("t", text(t));
            d.set("lufs", opt_float(l));
            d
        }).collect()));
    }

    let mut st = Style::default();
    if let Err(e) = style_step(h, o, m, &mono16, &short, is_mix, &mut result, &mut st) {
        match h.runtime_message(&e) {
            Some(msg) => {
                st.emb = None;
                st.acts = None;
                st.scores = None;
                result.set("styles_error", text(msg));
            }
            None => return Err(e),
        }
    }
    drop(mono16);

    let mut timeline = None;
    if let Some(seg) = seg_sec {
        h.say(&format!("building the timeline ({} threads)", o.workers.max(1))).map_err(hook)?;
        let t = segment_timeline(h, o, m, &mono44, &short, &st, duration, seg)?;
        let mix_bpm = timeline_bpm(&t);
        let genre_bpm_given = o.genre_bpm.is_some_and(|g| g != 0.0);
        if let (true, Some(scores), false, Some(b)) = (is_mix, st.scores.as_ref(), genre_bpm_given, mix_bpm) {
            if !scores.is_empty() {
                result.set("dj_genre", genres_out(dj_genre(scores, Some(b as f64), m.rules, 3)));
                if let Some(basis) = result.get_mut("genre_basis") {
                    basis.set("bpm", Out::Int(b));
                }
            }
        }
        timeline = Some(t);
    }
    let mix = is_mix.then(|| MixState {
        mono44,
        short,
        acts: st.acts,
        scores: st.scores,
        mood_patches: st.mood_patches,
        duration,
        genre_bpm: st.genre_bpm,
    });
    Ok(Output { result, timeline, mix })
}

// ---- the timeline ----------------------------------------------------------------------------------------------

/// timeline_bpm: the median of the segments' BPMs (np.median), rounded.
fn timeline_bpm<O>(timeline: &Out<O>) -> Option<i64> {
    let Out::List(segs) = timeline else { return None };
    let mut bpms: Vec<i64> = segs.iter().filter_map(|s| match s.get("bpm") {
        Some(Out::Int(b)) if *b != 0 => Some(*b),
        _ => None,
    }).collect();
    if bpms.is_empty() {
        return None;
    }
    bpms.sort_unstable();
    let n = bpms.len();
    let med = if n % 2 == 1 { bpms[n / 2] as f64 } else { (bpms[n / 2 - 1] as f64 + bpms[n / 2] as f64) / 2.0 };
    round_bpm(Some(med))
}

/// `x[int(a * n): int(b * n)]` with Python's slice clamping.
fn slice_at(x: &[f32], a: f64, b: f64) -> &[f32] {
    let (i, j) = ((a as usize).min(x.len()), (b as usize).min(x.len()));
    if i < j { &x[i..j] } else { &[] }
}

/// segment_timeline: each segment's BPM and key (measured on `workers` threads), loudness, styles, DJ genre, my
/// genre and moods.
#[allow(clippy::too_many_arguments)]
fn segment_timeline<H: Hooks>(h: &H, o: &Opts, m: &Models, mono44: &[f32], short: &[f32], st: &Style, duration: f64,
                              seg_sec: f64) -> Result<Out<H::Obj>, CoreError<H::Error>> {
    let hook = CoreError::Hook;
    let n_seg = ((duration / seg_sec).ceil() as i64).max(1);
    let spans: Vec<(f64, f64)> = (0..n_seg)
        .map(|i| (i as f64 * seg_sec, duration.min((i + 1) as f64 * seg_sec)))
        .filter(|(a, b)| b - a >= 20.0)
        .collect();
    let (lo, hi) = tempo_window(o);
    let total = spans.len();
    let meter = |k: usize| format!("  segments measured: {k}/{total}");
    h.meter(&meter(0), false).map_err(hook)?;
    let measured = measure_spans(h, mono44, &spans, lo, hi, o.workers.max(1), &meter)?;
    h.meter(&meter(total), true).map_err(hook)?;

    let have_model = st.emb.as_ref().is_some_and(|(e, _)| !e.is_empty());
    let use_mine = have_model && o.my_genre_model;
    let mut out = Vec::with_capacity(total);
    for (&(start, end), (bpm, (k, s))) in spans.iter().zip(measured) {
        let mut seg = Out::map();
        seg.set("start", text(fmt_time(start)));
        seg.set("end", text(fmt_time(end)));
        let bpm = round_bpm(Some(fold_bpm(bpm as f64, o.bpm_min, o.bpm_max)));
        seg.set("bpm", opt_int(bpm));
        seg.set("key", text(format!("{k} {s}")));
        seg.set("camelot", camelot(k, s).map_or(Out::Null, Out::Str));
        if !short.is_empty() {
            let n = short.len() as f64;
            let sl: Vec<f32> = slice_at(short, start / duration * n, end / duration * n)
                .iter().copied().filter(|v| v.is_finite() && *v > -70.0).collect();
            if !sl.is_empty() {
                seg.set("lufs", float(py_round(mean_f32(&sl) as f64, 1)));
            }
        }
        if let (true, Some((acts, aw)), Some((emb, ew))) = (have_model, st.acts.as_ref(), st.emb.as_ref()) {
            let rows = acts.len() / aw;
            let i0 = (start / duration * rows as f64) as usize;
            let i1 = (i0 + 1).max((end / duration * rows as f64) as usize);
            let (r0, r1) = (i0.min(rows), i1.min(rows));
            let means = mean_rows_f32(acts[r0 * aw..r1 * aw].chunks_exact(*aw), *aw);
            let styles = m.styles.as_ref().map_err(|e| CoreError::Runtime(e.clone()))?;
            let ev = as_f64(&means);
            let seg_scores = label_scores(&Scores { classes: &styles.classes, values: &ev }, None, o.maest_weight);
            let bpm_f = bpm.map(|b| b as f64);
            if let Some(g) = dj_genre(&seg_scores, bpm_f, m.rules, 1).into_iter().next() {
                seg.set("dj_genre", text(g.genre));
            }
            seg.set("styles", Out::List(top_styles(&seg_scores, 3, 0.08).into_iter()
                .map(|(style, _, score)| text(format!("{style} {score:.2}"))).collect()));
            if use_mine {
                let e = mean_rows_f32(emb[r0 * ew..r1 * ew].chunks_exact(*ew), *ew);
                if let Some(g) = h.segment_my_genre(&e).map_err(hook)? {
                    seg.set("my_genre", text(g));
                }
            }
            if let Some(patches) = st.mood_patches.as_ref().filter(|p| !p.is_empty()) {
                let mut md = Out::map();
                for (name, p) in patches {
                    let (a, b) = (i0.min(p.len()), i1.min(p.len()));
                    let x = if a < b { &p[a..b] } else { &p[..0] };
                    md.set(name, float(py_round(mean_f32(x) as f64, 3)));
                }
                seg.set("mood", md);
            }
        }
        out.push(seg);
    }
    Ok(Out::List(out))
}

/// _measure on every span, `workers` at a time, the meter updated as each one finishes: (raw BPM, (key, scale)).
#[allow(clippy::type_complexity)]
fn measure_spans<H: Hooks>(h: &H, mono44: &[f32], spans: &[(f64, f64)], lo: i32, hi: i32, workers: usize,
                           meter: &dyn Fn(usize) -> String)
    -> Result<Vec<(f32, (&'static str, &'static str))>, CoreError<H::Error>> {
    use rayon::prelude::*;
    use std::sync::mpsc;

    let pool = rayon::ThreadPoolBuilder::new().num_threads(workers).build()
        .map_err(|e| CoreError::Runtime(format!("thread pool: {e}")))?;
    let (tx, rx) = mpsc::channel::<()>();
    let total = spans.len();
    std::thread::scope(|scope| {
        let work = scope.spawn(move || {
            pool.install(|| {
                spans.par_iter().map_with(tx, |tx, &(a, b)| {
                    let x = slice_at(mono44, a * 44100.0, b * 44100.0);
                    let (bpm, _, _) = dsp::bpm::rhythm(x, lo, hi, [4, 3, 2, 0, 1]);
                    let key = if x.is_empty() {
                        None
                    } else {
                        let (k, minor, _) = dsp::key::key_of(&dsp::key::hpcps(x));
                        Some((dsp::key::KEYS[k], if minor { "minor" } else { "major" }))
                    };
                    let _ = tx.send(());
                    (bpm, key)
                }).collect::<Vec<_>>()
            })
        });
        let mut done = 0;
        let mut first_err = None;
        while done < total && rx.recv().is_ok() {
            done += 1;
            if done < total && first_err.is_none() {
                if let Err(e) = h.meter(&meter(done), false) {
                    first_err = Some(e);
                }
            }
        }
        let got = work.join().expect("timeline threads");
        if let Some(e) = first_err {
            return Err(CoreError::Hook(e));
        }
        got.into_iter()
            .map(|(bpm, key)| key.map(|k| (bpm, k)).ok_or_else(|| CoreError::Value("KeyExtractor: empty input signal".into())))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairwise_f64_like_numpy() {
        let x: Vec<f64> = (0..24).map(|i| (i as f64 * 0.7).exp() * 1e-3).collect();
        let r: Vec<f64> = (0..8).map(|j| x[j] + x[j + 8] + x[j + 16]).collect();
        assert_eq!(crate::np::pairwise_sum_f64(&x), ((r[0] + r[1]) + (r[2] + r[3])) + ((r[4] + r[5]) + (r[6] + r[7])));
    }

    #[test]
    fn small_steps() {
        assert_eq!(mono_mix(&[1.0, 0.0, 0.5, 0.5], 2), vec![0.5, 0.5]);
        assert_eq!(mono_mix(&[1.0, 0.0, 0.5, 0.0], 1), vec![1.0, 0.5]);
        assert_eq!(first_sound(&[0.0, 0.0005, 0.002], 10f64.powf(-3.0)), 2.0 / 44100.0);
        let t: Out<()> = Out::List(vec![126, 128, 130, 131].into_iter().map(|b| {
            let mut s = Out::map();
            s.set("bpm", Out::Int(b));
            s
        }).collect());
        assert_eq!(timeline_bpm(&t), Some(129));
        assert_eq!(slice_at(&[1.0, 2.0, 3.0], 1.0, 9.0), &[2.0, 3.0]);
    }
}
