//! web.py's media routes (docs/RUST.md stage 14-4c), each as web.py does it: the page's player (the track on Traktor's
//! timeline, or stretched to a tempo view's BPM by Rubber Band R3 in parallel pieces), a loop cut as float WAV, the
//! detailed waveform for zooming, the loop ideas' parts (Demucs), a saved mix's recording and a standalone piece cut
//! from it, a dropped mix's upload. A child of native.rs next to webread.rs and webwrite.rs; the file answers
//! (Starlette's FileResponse, Range requests) and the upload's streaming are web.rs's.

use crate::cuebars as cb;
use super::webread::{self as wr, body, obj, py_int_of, s};
use super::webwrite::{self as ww, pystr, value_err};
use super::*;
use crate::web::{CANCELLED, Ctx, Query, py_float, py_int};
use std::sync::atomic::Ordering;
use std::sync::{Arc, LazyLock, Mutex};

type J = Result<Json, Error>;
type Body = [(String, Json)];

fn check_cancel(c: &Ctx) -> Result<(), Error> {
    if c.cancel.load(Ordering::Relaxed) { Err(Error::Py(CANCELLED.into())) } else { Ok(()) }
}

/// os.stat's st_mtime as Python's float.
fn mtime(m: &std::fs::Metadata) -> f64 {
    library::pathpy::st_mtime(m).unwrap_or(0.0)
}

/// str(Path(p)).
fn path_str(p: &str) -> Result<String, Error> {
    library::pathpy::path_str(p, cfg!(windows))
}

/// subprocess's stderr.decode(errors="replace")[:200].
fn err200(e: &[u8]) -> String {
    ww::chars(&String::from_utf8_lossy(e), 200)
}

// ---- the loop ideas' parts ------------------------------------------------------------------------------------------

/// GET /api/cues/parts: web.loop_parts(path, cancel): the loop ideas with what plays in each, separated now where not
/// cached; a cancel keeps the ideas done so far.
pub fn loop_parts(c: &Ctx, q: &Query) -> J {
    let path = q.need("path")?.to_string();
    let g = cues::cue_grids(None)?;
    let Some(d) = g.iter().find(|(p, _)| *p == path).map(|x| x.1.clone()) else {
        let n = wr::dj_name()?;
        return tk::exit(format!("{n} has no beat grid for this track: load it in {n} once so it gets analysed."));
    };
    let Some(a) = cues::active()? else { return tk::exit("No cue model yet. Run: uv run dj-track-analyzer cues train") };
    let cancel = c.cancel.clone();
    cues::loop_parts(&a, &path, d.bpm, d.grid_ms, &move || cancel.load(Ordering::Relaxed))
}

// ---- the detailed waveform ------------------------------------------------------------------------------------------

const WAVE_KEEP: usize = 2; // ≈65 MB each for a 6-minute track

/// cues.WaveSource: a track's decoded audio on Traktor's timeline and its 10 ms band powers (lows, mids, highs) summed
/// up, so any stretch can be cut into a waveform as fine as the zoom needs. Peaks are scaled against the whole track's
/// loudest, band strengths against the whole track's loud level, so every zoom level matches.
struct WaveSource {
    x: Vec<f32>,
    cum: Vec<[f64; 3]>,
    dur: f64,
    top: f64,
    loud: [f64; 3],
}

/// The decoded tracks, most recently used last (web._wave_src), one decode at a time (web._wave_lock).
static WAVES: Mutex<Vec<(String, Arc<WaveSource>)>> = Mutex::new(vec![]);

/// web._wave_src.clear(): after a job, which may have changed the grids or the files.
pub fn forget_waves() {
    WAVES.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// np.linspace(start, stop, num) in float64.
fn linspace(start: f64, stop: f64, num: usize) -> Vec<f64> {
    if num == 0 {
        return vec![];
    }
    if num == 1 {
        return vec![start];
    }
    let step = (stop - start) / (num - 1) as f64;
    let mut y: Vec<f64> = (0..num).map(|i| i as f64 * step + start).collect();
    y[num - 1] = stop;
    y
}

/// np.clip(v, lo, hi).astype(int) of a float.
fn clip_int(v: f64, lo: usize, hi: usize) -> usize {
    v.max(lo as f64).min(hi as f64) as usize
}

impl WaveSource {
    fn new(p: &str) -> Result<WaveSource, Error> {
        let x = cues::traktor_time(p).map_err(Error::Py)?;
        let bands = band_powers(&x).map_err(Error::Py)?;
        let mut cum = vec![[0f64; 3]; bands.len() + 1];
        for (i, b) in bands.iter().enumerate() {
            for (j, c) in [[0usize, 1], [2, 3], [4, 5]].iter().enumerate() {
                cum[i + 1][j] = cum[i][j] + (b[c[0]] + b[c[1]]) as f64;
            }
        }
        let dur = x.len() as f64 / cb::SR as f64;
        let top = x.iter().fold(f32::NEG_INFINITY, |m, v| if v.abs() > m || v.is_nan() { v.abs() } else { m }) as f64;
        let mut w = WaveSource { x, cum, dur, top: if top > 1e-9 || top.is_nan() { top } else { 1e-9 }, loud: [0.0; 3] };
        let (e, _) = w.edges(0.0, dur, ((dur * 100.0) as i64).max(10));
        let lv = w.levels(&e);
        for j in 0..3 {
            let col: Vec<f64> = lv.iter().map(|r| r[j]).collect();
            let p = cb::percentile_f64(&col, 95.0);
            w.loud[j] = if p.is_nan() { p } else { p.max(1e-12) };
        }
        Ok(w)
    }

    /// _edges(t0, t1, n): the slices' sample edges (never finer than a sample a slice).
    fn edges(&self, t0: f64, t1: f64, n: i64) -> (Vec<i64>, (usize, usize)) {
        let sr = cb::SR as f64;
        let a = (t0 * sr) as i64;
        let s0 = a.max(0);
        let s1 = (self.x.len() as i64).min((a + 1).max((t1 * sr).ceil() as i64));
        let n = n.min(s1 - s0).max(1);
        let e = linspace(s0 as f64, s1 as f64, n as usize + 1).iter().map(|v| *v as i64).collect();
        (e, (s0.max(0) as usize, s1.max(s0).max(0) as usize))
    }

    /// _levels(edges): per slice, each band's strength (the frames centred in it, or the nearest one when slices are
    /// finer than the 10 ms hop), as amplitude.
    fn levels(&self, edges: &[i64]) -> Vec<[f64; 3]> {
        let nfr = self.cum.len() - 1;
        let (n2, hop) = (cb::N as f64 / 2.0, cb::HOP as f64);
        (0..edges.len() - 1).map(|i| {
            let (e0, e1) = (edges[i] as f64, edges[i + 1] as f64);
            let mut a = clip_int(((e0 - n2) / hop).ceil(), 0, nfr);
            let mut z = clip_int(((e1 - n2) / hop).ceil(), 0, nfr);
            let near = clip_int((((edges[i] + edges[i + 1]) as f64 / 2.0 - n2) / hop).round_ties_even(), 0, nfr.saturating_sub(1));
            if z <= a {
                a = near;
                z = (near + 1).min(nfr);
            }
            let k = (z as i64 - a as i64).max(1) as f64;
            let mut r = [0f64; 3];
            for (j, v) in r.iter_mut().enumerate() {
                *v = ((self.cum[z][j] - self.cum[a][j]) / k).sqrt();
            }
            r
        }).collect()
    }

    /// cut(t0, t1, n): slices × [peak, rms, low, mid, high] (uint8) for [t0, t1).
    fn cut(&self, t0: f64, t1: f64, n: i64) -> Vec<[u8; 5]> {
        let (edges, (s0, s1)) = self.edges(t0, t1, n);
        let seg = &self.x[s0..s1];
        let m = edges.len() - 1;
        let rel: Vec<usize> = edges[..m].iter().map(|e| (e - edges[0]) as usize).collect();
        let span = |i: usize| -> (usize, usize) {
            let a = rel[i];
            let b = if i + 1 < m { rel[i + 1] } else { seg.len() };
            if a < b { (a, b) } else { (a, a + 1) } // reduceat: a single value where the next index isn't larger
        };
        let lv = self.levels(&edges);
        let top32 = self.top as f32;
        let u8c = |v: f64| if v.is_nan() { 0 } else { v.clamp(0.0, 255.0) as u8 };
        (0..m).map(|i| {
            let (a, b) = span(i);
            // np.maximum.reduceat: NaN carries through
            let peak = seg[a..b].iter().fold(seg[a].abs(), |m, v| if m.is_nan() { m } else if v.is_nan() || v.abs() > m { v.abs() } else { m });
            let sq: Vec<f64> = seg[a..b].iter().map(|v| (*v as f64) * (*v as f64)).collect();
            let rms = (cb::reduceat_sum(&sq) / (edges[i + 1] - edges[i]) as f64).sqrt();
            let p = peak / top32 * 255f32;
            [if p.is_nan() { 0 } else { p.clamp(0.0, 255.0) as u8 }, u8c(rms / self.top * 255.0), u8c(lv[i][0] / self.loud[0] * 255.0),
             u8c(lv[i][1] / self.loud[1] * 255.0), u8c(lv[i][2] / self.loud[2] * 255.0)]
        }).collect()
    }
}

/// WaveSource's band powers: each 10 ms frame's power in the six bands (cuebars::spectra's, without the mel bands).
fn band_powers(x: &[f32]) -> Result<Vec<[f32; 6]>, String> {
    use realfft::RealFftPlanner;
    use realfft::num_complex::Complex;
    let (n, hop) = (cb::N, cb::HOP);
    if x.len() < n {
        return Err("ValueError: window shape cannot be larger than input array shape".into());
    }
    let nfr = 1 + (x.len() - n) / hop;
    let win = cb::hanning();
    let f = cb::rfftfreq();
    let band_idx: Vec<Vec<usize>> = cb::BANDS.iter().map(|&(lo, hi)| (0..f.len()).filter(|&k| f[k] >= lo && f[k] < hi).collect()).collect();
    let mut planner = RealFftPlanner::<f64>::new();
    let fft = planner.plan_fft_forward(n);
    let mut buf = vec![0f64; n];
    let mut out = vec![Complex::new(0.0, 0.0); n / 2 + 1];
    let mut scratch = fft.make_scratch_vec();
    let mut pw = vec![0f64; n / 2 + 1];
    let mut tmp = vec![0f64; n / 2 + 1];
    let mut bands = vec![[0f32; 6]; nfr];
    for (i, row) in bands.iter_mut().enumerate() {
        let fr = &x[i * hop..i * hop + n];
        for j in 0..n {
            buf[j] = (fr[j] * win[j]) as f64;
        }
        fft.process_with_scratch(&mut buf, &mut out, &mut scratch).map_err(|e| format!("RuntimeError: {e}"))?;
        for k in 0..=n / 2 {
            let a = out[k].re.hypot(out[k].im);
            pw[k] = a * a;
        }
        for (b, idx) in band_idx.iter().enumerate() {
            tmp.clear();
            tmp.extend(idx.iter().map(|&k| pw[k]));
            row[b] = analysis::np::pairwise_sum_f64(&tmp) as f32;
        }
    }
    Ok(bands)
}

/// GET /api/wave: web.wave_detail(path, t0, t1, n): the whole track at 100 slices a second, or with t0/t1 just that
/// stretch in n slices (10..20000), cut from audio decoded once per server run.
pub fn wave(_: &Ctx, q: &Query) -> J {
    let path = q.need("path")?.to_string();
    let t0 = q.num("t0", None)?;
    let t1 = q.num("t1", None)?;
    let n = py_int(q.num("n", Some(1000.0))?.unwrap_or(1000.0))?;
    if !cues::cue_grids(None)?.iter().any(|(p, _)| *p == path) {
        return value_err(format!("not a track in {}'s collection", wr::dj_name()?));
    }
    let src = {
        let mut w = WAVES.lock().unwrap_or_else(|e| e.into_inner());
        let src = match w.iter().position(|(p, _)| *p == path) {
            Some(i) => w.remove(i).1,
            None => {
                while w.len() >= WAVE_KEEP {
                    w.remove(0);
                }
                Arc::new(WaveSource::new(&path)?)
            }
        };
        w.push((path.clone(), src.clone())); // most recently used last
        src
    };
    let (t0, t1, n) = match (t0, t1) {
        (Some(a), Some(b)) => (a, b, (if n == 0 { 1000 } else { n }).clamp(10, 20000)),
        _ => (0.0, src.dur, ((src.dur * 100.0) as i64).max(10)),
    };
    let t0 = if t0 > 0.0 { t0 } else { 0.0 }; // max(0.0, t0)
    let t1 = if t1 < src.dur { t1 } else { src.dur }; // min(src.dur, t1)
    if t1 <= t0 {
        return value_err("empty stretch");
    }
    let w = src.cut(t0, t1, n);
    let bytes: Vec<u8> = w.iter().flatten().copied().collect();
    Ok(obj(vec![("slices", Json::Int(w.len() as i64)), ("t0", Json::Float(library::tempo::py_round(t0, 6))),
                ("seconds", Json::Float(library::tempo::py_round(t1 - t0, 6))), ("data", s(cues::b64(&bytes)))]))
}

// ---- the player's audio ---------------------------------------------------------------------------------------------

const DECK_KEEP: usize = 6;
const STRETCH_CHUNK: f64 = 15.0;
const STRETCH_PRE: f64 = 4.0;
const STRETCH_POST: f64 = 1.0;
const STRETCH_FADE: f64 = 0.03;
const STRETCH_WORKERS: usize = 8;

/// web.DECK_AUDIO: the page's player's files, the last DECK_KEEP played.
fn deck_dir() -> PathBuf {
    host::home().join("deck-audio")
}

/// web._deck_locks: one per file being made.
static DECK_LOCKS: LazyLock<Mutex<std::collections::HashMap<String, Arc<Mutex<()>>>>> = LazyLock::new(Default::default);

fn deck_lock(name: &str) -> Arc<Mutex<()>> {
    DECK_LOCKS.lock().unwrap_or_else(|e| e.into_inner()).entry(name.to_string()).or_default().clone()
}

/// web._prune_deck_audio: keep the DECK_KEEP newest finished files (a *.tmp.flac is another request's, still being written).
fn prune_deck_audio() {
    let mut done = vec![];
    if let Ok(rd) = std::fs::read_dir(deck_dir()) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.ends_with(".flac") && !n.ends_with(".tmp.flac")
                && let Ok(m) = std::fs::metadata(e.path())
            {
                done.push((mtime(&m), e.path()));
            }
        }
    }
    done.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, old) in done.into_iter().skip(DECK_KEEP) {
        let _ = std::fs::remove_file(old);
    }
}

/// Path.touch() of a file that's there: its time now.
fn touch(p: &Path) {
    if let Ok(f) = std::fs::File::options().write(true).open(p) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
}

/// Runs ffmpeg writing `tmp`, then moves it to `out`; `what` names the failure.
fn ffmpeg_to(args: &[std::ffi::OsString], input: Option<&[u8]>, tmp: &Path, out: &Path, what: &str) -> Result<(), Error> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    std::fs::create_dir_all(deck_dir())?;
    let mut cmd = Command::new(ww::ffmpeg()?);
    cmd.args(args).stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    if let Some(data) = input {
        let mut sin = child.stdin.take().unwrap();
        let data = data.to_vec();
        std::thread::spawn(move || {
            let _ = sin.write_all(&data);
        });
    }
    let res = child.wait_with_output()?;
    if !res.status.success() || !tmp.exists() {
        return value_err(format!("ffmpeg couldn't {what}: {}", err200(&res.stderr)));
    }
    std::fs::rename(tmp, out)?;
    prune_deck_audio();
    Ok(())
}

/// web.deck_audio(path): the file the page's player plays: the track itself, or for one Traktor times differently than
/// decoders do (traktor.audio_offset), a lossless copy with that offset in front (cut from the front when negative).
fn deck_audio(path: &str) -> Result<PathBuf, Error> {
    let p = ww::playable(path)?;
    let ps = path_str(path)?;
    let off = grids::audio_offset(&ps).map_err(Error::Py)?;
    if off == 0 {
        return Ok(p);
    }
    let st = std::fs::metadata(&p)?;
    let key = format!("{ps}|{}|{}|{off}", st.len(), pyjson::float_repr(mtime(&st)));
    let name = format!("{}.flac", grids::sha1(&key));
    let out = deck_dir().join(&name);
    let lock = deck_lock(&name);
    let _g = lock.lock().unwrap_or_else(|e| e.into_inner());
    if !out.exists() {
        let tmp = deck_dir().join(name.replace(".flac", ".tmp.flac"));
        let af = if off > 0 { format!("adelay=delays={off}S:all=1") } else { format!("atrim=start_sample={},asetpts=PTS-STARTPTS", -off) };
        let args: Vec<std::ffi::OsString> = vec!["-v".into(), "error".into(), "-y".into(), "-i".into(), ps.into(), "-map".into(), "0:a:0".into(),
            "-af".into(), af.into(), "-c:a".into(), "flac".into(), "-compression_level".into(), "0".into(), "-sample_fmt".into(), "s32".into(),
            tmp.as_os_str().into()];
        ffmpeg_to(&args, None, &tmp, &out, "prepare the audio")?;
    } else {
        touch(&out);
    }
    Ok(out)
}

/// web.source_bpm(path, bpm): the tempo a tempo view stretches this track from: what its scan used, or for a track
/// the view hasn't scanned, the same rule (Traktor's BPM, else ours, whole).
fn source_bpm(path: &str, bpm: f64) -> Result<f64, Error> {
    let real = |v: &Value| match v {
        Value::Real(x) => Some(*x),
        Value::Int(i) => Some(*i as f64),
        _ => None,
    };
    let db = host::home().join(format!("at-{}", library::mixes::fmt_g(bpm))).join("collection.db");
    if db.exists() {
        let mut con = Con::open(&db).map_err(sql)?;
        let r = con.query("SELECT source_bpm FROM tracks WHERE path=? AND source_bpm > 0", &[Value::Text(path.into())]).map_err(sql)?;
        if let Some(v) = r.first().and_then(|r| real(&r[0])) {
            return Ok(v);
        }
    }
    let mut con = Con::open(&db_path()).map_err(sql)?;
    let r = con.query("SELECT COALESCE(traktor_bpm, bpm) FROM tracks WHERE path=?", &[Value::Text(path.into())]).map_err(sql)?;
    match r.first().and_then(|r| real(&r[0])).filter(|b| *b != 0.0) {
        Some(b) => Ok(analysis::round_bpm(Some(b)).unwrap_or(0) as f64),
        None => value_err("this track has no BPM to stretch from"),
    }
}

/// analysis.rubberband(): the Rubber Band command, version 3 or newer (the R3 engine).
pub(crate) fn rubberband() -> Result<String, Error> {
    static EXE: Mutex<Option<String>> = Mutex::new(None);
    if let Some(e) = EXE.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return Ok(e);
    }
    let Some(exe) = library::clipcore::find_tool("rubberband", &library::clipcore::tool_dirs(&host::home())) else {
        return tk::exit(format!("Rubber Band isn't installed: {}", library::clipcore::install_hint("rubberband")));
    };
    let v = std::process::Command::new(&exe).arg("--version").output()?;
    let out = String::from_utf8_lossy(if v.stdout.is_empty() { &v.stderr } else { &v.stdout }).trim().to_string();
    if let Some(m) = regex::Regex::new(r"^(\d+)\.[\d.]*").unwrap().captures(&out)
        && m[1].parse::<u64>().unwrap_or(u64::MAX) < 3
    {
        return tk::exit(format!("Rubber Band {} is too old: the tempo view needs 3.0 or newer (its R3 engine). \
                                 Newer distributions have it, or get it from breakfastquay.com/rubberband.", &m[0]));
    }
    *EXE.lock().unwrap_or_else(|e| e.into_inner()) = Some(exe.clone());
    Ok(exe)
}

/// analysis.decode(p): interleaved stereo at the file's own rate.
#[cfg(feature = "ffmpeg")]
fn decode(p: &Path) -> Result<(Vec<f32>, u32), Error> {
    let d = audio::decode(p).map_err(|e| Error::Py(match e {
        audio::Error::NotFound(s) => format!("FileNotFoundError: {s}"),
        audio::Error::Other(s) => format!("ValueError: {s}"),
    }))?;
    Ok((d.stereo, d.sample_rate))
}

#[cfg(not(feature = "ffmpeg"))]
fn decode(_p: &Path) -> Result<(Vec<f32>, u32), Error> {
    Err(Error::Py("RuntimeError: built without the decoder".into()))
}

/// analysis._write_float_wav: 32-bit float WAV (format 3) of interleaved stereo.
fn write_float_wav(path: &Path, x: &[f32], sr: u32) -> Result<(), Error> {
    let nbytes = (x.len() * 4) as u32;
    let mut b = Vec::with_capacity(x.len() * 4 + 58);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(4 + 26 + 12 + 8 + nbytes).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&18u32.to_le_bytes());
    b.extend_from_slice(&3u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&sr.to_le_bytes());
    b.extend_from_slice(&(sr * 8).to_le_bytes());
    b.extend_from_slice(&8u16.to_le_bytes());
    b.extend_from_slice(&32u16.to_le_bytes());
    b.extend_from_slice(&0u16.to_le_bytes());
    b.extend_from_slice(b"fact");
    b.extend_from_slice(&4u32.to_le_bytes());
    b.extend_from_slice(&((x.len() / 2) as u32).to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&nbytes.to_le_bytes());
    for v in x {
        b.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, b)?;
    Ok(())
}

/// A temporary folder (tempfile.TemporaryDirectory(prefix="track-analyzer-")), removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<TempDir, Error> {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        loop {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            let d = std::env::temp_dir().join(format!("track-analyzer-{:x}{:x}{:x}", std::process::id(), t,
                                                      N.fetch_add(1, Ordering::Relaxed)));
            match std::fs::create_dir(&d) {
                Ok(()) => return Ok(TempDir(d)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// analysis.stretch(stereo, sr, src, target, cancel, listen=True): Rubber Band R3 from src to target BPM keeping the
/// pitch; the audio as it is at the same BPM. Stopped (Cancelled) once the page no longer wants it.
fn rb_stretch(c: &Ctx, x: &[f32], sr: u32, src: f64, target: f64) -> Result<Vec<f32>, Error> {
    if src == target {
        return Ok(x.to_vec());
    }
    rb_run(&["-3"], x, sr, src, target, Some(&*c.cancel))
}

/// analysis.stretch(stereo, sr, src, target) for the analysis (`tempo scan`): Rubber Band's R2 engine with
/// STRETCH_ANALYSIS, run to the end; the audio as it is at the same BPM.
#[cfg_attr(not(feature = "tf"), allow(dead_code))]
pub(crate) fn stretch_analysis(x: &[f32], sr: u32, src: f64, target: f64) -> Result<Vec<f32>, Error> {
    if src == target {
        return Ok(x.to_vec());
    }
    rb_run(&["-2", "-c", "6", "--centre-focus"], x, sr, src, target, None)
}

/// Rubber Band with these engine options from src to target BPM on a float WAV of `x`, its output decoded; with
/// `cancel`, stopped (Cancelled) once it is set.
fn rb_run(engine: &[&str], x: &[f32], sr: u32, src: f64, target: f64, cancel: Option<&std::sync::atomic::AtomicBool>)
          -> Result<Vec<f32>, Error> {
    let exe = rubberband()?;
    let tmp = TempDir::new()?;
    let (inp, out) = (tmp.0.join("in.wav"), tmp.0.join("out.wav"));
    write_float_wav(&inp, x, sr)?;
    let mut args: Vec<String> = vec![exe.clone()];
    args.extend(engine.iter().map(|a| a.to_string()));
    args.extend(["-q".into(), "--tempo".into(), format!("{src:.4}:{target:.4}"), inp.display().to_string(), out.display().to_string()]);
    let mut child = std::process::Command::new(&exe).args(&args[1..]).stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn()?;
    let status = loop {
        if cancel.is_none() {
            break child.wait()?;
        }
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Py(CANCELLED.into()));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    if !status.success() {
        let cmd = args.iter().map(|a| crate::web::py_repr(a)).collect::<Vec<_>>().join(", ");
        return Err(Error::Py(format!("CalledProcessError: Command '[{cmd}]' returned non-zero exit status {}.", status.code().unwrap_or(-1))));
    }
    Ok(decode(&out)?.0)
}

/// Python's round(x) of a float: to the nearest whole number, ties to even.
fn pyround(x: f64) -> i64 {
    x.round_ties_even() as i64
}

/// web.stretch_parallel(stereo, sr, src, bpm, cancel): Rubber Band in STRETCH_CHUNK pieces, STRETCH_WORKERS at once,
/// each starting STRETCH_PRE early and running STRETCH_POST past its end for a STRETCH_FADE equal-power crossfade into
/// the next (numpy's float32 sin and cos for the weights).
fn stretch_parallel(c: &Ctx, x: &[f32], sr: u32, src: f64, bpm: f64) -> Result<Vec<f32>, Error> {
    let k = src / bpm;
    let n = x.len() / 2;
    let srf = sr as f64;
    let workers = STRETCH_WORKERS.min(std::thread::available_parallelism().map_or(1, |n| n.get()));
    let (pre, post, fade) = ((STRETCH_PRE * srf) as usize, (STRETCH_POST * srf) as usize, (STRETCH_FADE * srf) as usize);
    let step = ((STRETCH_CHUNK * srf) as usize).max(1);
    let starts: Vec<usize> = (0..n).step_by(step).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    type Slot = Mutex<Option<Result<Vec<f32>, Error>>>;
    let parts: Vec<Slot> = starts.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|sc| {
        for _ in 0..workers {
            sc.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(&s) = starts.get(i) else { break };
                let r = check_cancel(c).and_then(|_| {
                    let a = s.saturating_sub(pre);
                    let y = rb_stretch(c, &x[a * 2..(s + step + post).min(n) * 2], sr, src, bpm)?;
                    let cut = (pyround((s - a) as f64 * k).max(0) as usize * 2).min(y.len());
                    Ok(y[cut..].to_vec())
                });
                *parts[i].lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
            });
        }
    });
    let len_out = pyround(n as f64 * k).max(0) as usize;
    let mut out = vec![0f32; len_out * 2];
    let xs: Vec<f32> = linspace(0.0, std::f64::consts::FRAC_PI_2, fade).iter().map(|v| *v as f32).collect();
    let fade_in: Vec<f32> = xs.iter().map(|v| ww::np_sin_f32(*v)).collect();
    let fade_out: Vec<f32> = xs.iter().map(|v| ww::np_cos_f32(*v)).collect();
    for (i, (s, part)) in starts.iter().zip(parts).enumerate() {
        let mut y = part.into_inner().unwrap_or_else(|e| e.into_inner()).unwrap_or_else(|| Err(Error::Py(CANCELLED.into())))?;
        let t = pyround(*s as f64 * k);
        let lim = (len_out as i64).min(pyround((s + step) as f64 * k) + fade as i64) - t;
        y.truncate((lim.max(0) as usize * 2).min(y.len()));
        let frames = y.len() / 2;
        if frames == 0 {
            continue;
        }
        let t = t as usize;
        if i > 0 {
            let m = fade.min(frames);
            for j in 0..m {
                for ch in 0..2 {
                    out[(t + j) * 2 + ch] *= fade_out[j];
                    y[j * 2 + ch] *= fade_in[j];
                }
            }
        }
        for (o, v) in out[t * 2..t * 2 + y.len()].iter_mut().zip(&y) {
            *o += v;
        }
    }
    Ok(out)
}

/// web.deck_stretched(path, bpm, cancel): the player's audio at a tempo view's BPM, (the file, its time / Traktor's
/// time): Rubber Band R3 on the decoded audio in parallel pieces, with Traktor's offset in front (scaled). Made once,
/// kept like deck_audio; a cancel saves nothing.
fn deck_stretched(c: &Ctx, path: &str, bpm: f64) -> Result<(PathBuf, f64), Error> {
    let p = ww::playable(path)?;
    if !(60.0..=250.0).contains(&bpm) {
        return value_err("BPM out of range");
    }
    let src = source_bpm(path, bpm)?;
    let ratio = src / bpm;
    let ps = path_str(path)?;
    let off = grids::audio_offset(&ps).map_err(Error::Py)?;
    let st = std::fs::metadata(&p)?;
    let key = format!("{ps}|{}|{}|{off}|{}>{}|rb3-par{}-ep", st.len(), pyjson::float_repr(mtime(&st)), library::mixes::fmt_g(src),
                      library::mixes::fmt_g(bpm), library::mixes::fmt_g(STRETCH_CHUNK));
    let name = format!("{}.flac", grids::sha1(&key));
    let out = deck_dir().join(&name);
    let lock = deck_lock(&name);
    let _g = lock.lock().unwrap_or_else(|e| e.into_inner());
    if !out.exists() {
        rubberband()?; // installed and new enough, with how to install it if not
        check_cancel(c)?; // given up while another request was making it
        let (x, sr) = decode(&p)?;
        let mut y = stretch_parallel(c, &x, sr, src, bpm)?;
        if off > 0 {
            let mut z = vec![0f32; pyround(off as f64 * ratio).max(0) as usize * 2];
            z.extend_from_slice(&y);
            y = z;
        } else if off < 0 {
            y.drain(..(pyround(-off as f64 * ratio).max(0) as usize * 2).min(y.len()));
        }
        let tmp = deck_dir().join(name.replace(".flac", ".tmp.flac"));
        let args: Vec<std::ffi::OsString> = ["-v", "error", "-y", "-f", "f32le", "-ar", &sr.to_string(), "-ac", "2", "-i", "pipe:0", "-c:a", "flac",
            "-compression_level", "0", "-sample_fmt", "s32"].iter().map(Into::into).chain([tmp.as_os_str().into()]).collect();
        let bytes: Vec<u8> = y.iter().flat_map(|v| v.to_le_bytes()).collect();
        ffmpeg_to(&args, Some(&bytes), &tmp, &out, "save the stretched audio")?;
    } else {
        touch(&out);
    }
    Ok((out, ratio))
}

/// GET /api/audio: the player's file (web.audio): deck_stretched at ?bpm, else deck_audio.
pub fn audio(c: &Ctx, q: &Query) -> Result<PathBuf, Error> {
    if q.get("bpm").is_some_and(|b| !b.is_empty()) {
        let path = q.need("path")?.to_string();
        let bpm = py_float(q.need("bpm")?)?;
        return Ok(deck_stretched(c, &path, bpm)?.0);
    }
    deck_audio(q.get("path").unwrap_or(""))
}

/// GET /api/deck/stretch: {ratio} of deck_stretched (the file made for the player's next ask).
pub fn stretch(c: &Ctx, q: &Query) -> J {
    let path = q.need("path")?.to_string();
    let bpm = py_float(q.need("bpm")?)?;
    Ok(obj(vec![("ratio", Json::Float(deck_stretched(c, &path, bpm)?.1))]))
}

/// GET /api/loop: web.loop_clip: just the loop, cut sample-accurately by ffmpeg as float WAV; with ?bpm from the track
/// stretched to that tempo view (start and length stay in Traktor's time).
pub fn loop_wav(c: &Ctx, q: &Query) -> Result<Vec<u8>, Error> {
    let path = q.get("path").unwrap_or("").to_string();
    let mut start = py_float(q.get("start").unwrap_or("nan"))?;
    let mut length = py_float(q.get("len").unwrap_or("nan"))?;
    let smooth = q.get("smooth") == Some("1");
    let bpm = match q.get("bpm") {
        Some(b) if !b.is_empty() => Some(py_float(b)?),
        _ => None,
    };
    let mut p = ww::playable(&path)?;
    if !((0.0..3600.0).contains(&start) && length > 0.0 && length <= 120.0) {
        return value_err("start / length out of range");
    }
    if let Some(b) = bpm.filter(|b| *b != 0.0) {
        let (f, ratio) = deck_stretched(c, &path, b)?; // Traktor's offset is already in front
        p = f;
        start *= ratio;
        length *= ratio;
    }
    let args: Vec<std::ffi::OsString> = ["-f", "wav", "-acodec", "pcm_f32le", "-"].iter().map(Into::into).collect();
    let (ok, out, err) = ww::render_loop(&p, start, length, smooth, &args)?;
    if !ok || out.is_empty() {
        return value_err(format!("ffmpeg couldn't cut the loop: {}", err200(&err)));
    }
    Ok(out)
}

// ---- mixes: the recording, a standalone piece, an upload ------------------------------------------------------------

/// GET /api/mix-audio: web.mix_audio(dirs, id): the recording a saved mix analysis names.
pub fn mix_audio(c: &Ctx, q: &Query) -> Result<PathBuf, Error> {
    Ok(PathBuf::from(ww::mix_audio_of(&c.dirs, q.get("id").unwrap_or(""))?))
}

/// web.UPLOADS: a dropped mix that isn't one of Traktor's recordings, while it's analysed.
fn uploads() -> PathBuf {
    host::home().join("uploads")
}

/// web.upload_name(name): where a dropped file goes (the folder emptied first); not while a job runs.
pub fn upload_name(name: &str) -> Result<PathBuf, Error> {
    let name = library::pathpy::name(name, cfg!(windows))?;
    let suf = wr::path_suffix(&name).to_lowercase();
    if name.is_empty() || name.starts_with('.') || !crate::media::AUDIO_EXTS.contains(&suf.as_str()) {
        return value_err(format!("{} isn't an audio file this tool reads", if name.is_empty() { "That" } else { &name }));
    }
    super::webjobs::refuse_busy("Wait for it or stop it first.")?;
    clear_uploads();
    std::fs::create_dir_all(uploads())?;
    Ok(uploads().join(name))
}

/// web.clear_uploads().
pub fn clear_uploads() {
    let _ = std::fs::remove_dir_all(uploads());
}

/// standalone.clock(t): m:ss, or h:mm:ss from an hour.
fn clock(t: f64) -> String {
    let t = pyround(t).max(0);
    if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) }
}

/// A number the arithmetic works on (int, float, bool), else Python's TypeError for `op`.
fn num(v: &Json, op: &str) -> Result<f64, Error> {
    match v {
        Json::Int(i) => Ok(*i as f64),
        Json::Float(f) => Ok(*f),
        Json::Bool(b) => Ok(*b as i64 as f64),
        o => Err(Error::Py(format!("TypeError: unsupported operand type(s) for {op}: '{}' and 'float'", ww::type_name(o)))),
    }
}

/// bars[i][0] of a piece's measured bars.
fn bar0(bars: &[Json], i: usize) -> Result<f64, Error> {
    match &bars[i] {
        Json::List(l) => num(l.first().ok_or_else(|| Error::Py("IndexError: list index out of range".into()))?, "-"),
        Json::Object(_) => Err(Error::Py("KeyError: 0".into())),
        Json::Str(_) => Err(Error::Py("TypeError: unsupported operand type(s) for -: 'str' and 'float'".into())),
        o => Err(Error::Py(format!("TypeError: '{}' object is not subscriptable", ww::type_name(o)))),
    }
}

/// web.piece_bounds(c, lead, tail): (start, end, bar length) in mix seconds of a standalone piece: the measured run,
/// `lead` bars earlier and `tail` bars later; the run's first bar the measured bar nearest its clock time.
fn piece_bounds(c: &Json, lead: i64, tail: i64) -> Result<(f64, f64, f64), Error> {
    let (empty_l, empty_d, zero) = (Json::List(vec![]), Json::Object(vec![]), Json::Int(0));
    let bars = ww::dget(c, "bars")?.filter(|v| v.truthy()).unwrap_or(&empty_l);
    let run = ww::dget(c, "run")?.filter(|v| v.truthy()).unwrap_or(&empty_d);
    let n = py_int_of(ww::dget(run, "bars")?.filter(|v| v.truthy()).unwrap_or(&zero))?;
    if n == 0 || ww::py_len(Some(bars))? < 2 {
        return value_err("this change has no run to export");
    }
    let Json::List(bars) = bars else { return Err(Error::Unsupported("a piece's bars that aren't a list".into())) };
    let from = pystr(ww::get(match run { Json::Object(o) => o, _ => &[] }, "from").ok_or_else(|| Error::Py("KeyError: 'from'".into()))?);
    let mut t = 0.0;
    for (k, x) in from.split(':').rev().enumerate() {
        t += py_float(x)? * 60f64.powi(k as i32);
    }
    let mut i0 = 0;
    let mut best = (bar0(bars, 0)? - t).abs();
    for i in 1..bars.len() {
        let d = (bar0(bars, i)? - t).abs();
        if d < best {
            (i0, best) = (i, d);
        }
    }
    let l = match ww::dget(c, "bar")?.filter(|v| v.truthy()) {
        Some(v) => num(v, "*")?,
        None => (bar0(bars, bars.len() - 1)? - bar0(bars, 0)?) / (bars.len() - 1) as f64,
    };
    if n + lead + tail < 8 {
        return value_err("a piece needs at least 8 bars");
    }
    let b = bar0(bars, i0)?;
    let start = b - lead as f64 * l;
    Ok((if start > 0.0 { start } else { 0.0 }, b + (n + tail) as f64 * l, l))
}

/// POST /api/standalone/export: web.export_piece(dirs, id, at, lead, tail, fade, title, credits): one standalone piece
/// cut out of the mix recording as a WAV in '<recording> pieces/' beside it, the title and credits as tags; fades 1
/// bar in, 2 bars out. The same title again replaces the file.
pub fn export_piece(c: &Ctx, b: &Body) -> J {
    let ident = pystr(body(b, "id")?);
    let at = pystr(body(b, "at")?);
    let int_or0 = |k: &str| ww::get(b, k).filter(|v| v.truthy()).map(py_int_of).transpose().map(|v| v.unwrap_or(0));
    let lead = int_or0("lead")?;
    let tail = int_or0("tail")?;
    let fade = ww::get(b, "fade").is_none_or(|v| v.truthy());
    let title = ww::get(b, "title").filter(|v| v.truthy()).map(pystr).unwrap_or_default();
    let credits = ww::get(b, "credits").filter(|v| v.truthy()).map(pystr).unwrap_or_default();
    let rec = ww::mix_audio_of(&c.dirs, &ident)?;
    let data = wr::json_in(&wr::saved_path(&c.dirs, &ident)?)?;
    let (empty_d, empty_l) = (Json::Object(vec![]), Json::List(vec![]));
    let d = data.as_ref().filter(|v| v.truthy()).unwrap_or(&empty_d);
    let sa = ww::dget(d, "standalone")?.filter(|v| v.truthy()).unwrap_or(&empty_d);
    let changes = ww::dget(sa, "changes")?.filter(|v| v.truthy()).unwrap_or(&empty_l);
    let solos = ww::dget(sa, "solos")?.filter(|v| v.truthy()).unwrap_or(&empty_l);
    let all: Vec<&Json> = match (changes, solos) {
        (Json::List(x), Json::List(y)) => x.iter().chain(y).collect(),
        (Json::List(_), o) => return Err(Error::Py(format!("TypeError: can only concatenate list (not \"{}\") to list", ww::type_name(o)))),
        (Json::Str(_), o) => return Err(Error::Py(format!("TypeError: can only concatenate str (not \"{}\") to str", ww::type_name(o)))),
        (o, p) => return Err(Error::Py(format!("TypeError: unsupported operand type(s) for +: '{}' and '{}'", ww::type_name(o), ww::type_name(p)))),
    };
    let mut piece = None;
    for x in all {
        if ww::dget(x, "at")? == Some(&Json::Str(at.clone())) {
            piece = Some(x);
            break;
        }
    }
    let Some(piece) = piece else { return value_err("no such piece in this analysis") };
    let (start, end, l) = piece_bounds(piece, lead, tail)?;
    let dur = end - start;
    let py_space = |ch: char| ch.is_whitespace() || ('\x1c'..='\x1f').contains(&ch);
    let title: String = title.split(py_space).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ").chars().take(200).collect();
    let rec_name = wr::path_name(&rec).to_string();
    let stem = wr::path_stem(&rec_name).to_string();
    let title = if title.is_empty() { format!("{stem} {at}") } else { title };
    let bad = |ch: char| matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || (ch as u32) < 0x20;
    let name: String = title.chars().map(|ch| if bad(ch) { '_' } else { ch }).collect();
    let name = name.trim_matches([' ', '.']);
    let name = if name.is_empty() { "piece" } else { name };
    let folder = PathBuf::from(library::pathpy::parent(&rec, cfg!(windows))?).join(format!("{stem} pieces"));
    let out = folder.join(format!("{name}.wav"));
    match std::fs::create_dir(&folder) {
        Err(e) if !(e.kind() == std::io::ErrorKind::AlreadyExists && folder.is_dir()) => return Err(e.into()),
        _ => {}
    }
    let mut args: Vec<std::ffi::OsString> = ["-v", "error", "-y", "-ss"].iter().map(Into::into).collect();
    args.extend([format!("{start:.3}").into(), "-t".into(), format!("{dur:.3}").into(), "-i".into(), rec.clone().into(), "-map".into(), "0:a:0".into()]);
    if fade {
        let st = dur - 2.0 * l;
        args.extend(["-af".into(), format!("afade=t=in:st=0:d={l:.3},afade=t=out:st={:.3}:d={:.3}", if st > 0.0 { st } else { 0.0 }, 2.0 * l).into()]);
    }
    args.extend(["-c:a".into(), ww::wav_codec(Path::new(&rec))?.into()]);
    let credits = ww::chars(&credits, 4000);
    for (k, v) in [("title", &title), ("comment", &credits)] {
        if !v.is_empty() {
            args.extend(["-metadata".into(), format!("{k}={v}").into()]);
        }
    }
    args.push(out.as_os_str().into());
    let res = std::process::Command::new(ww::ffmpeg()?).args(&args).stdin(std::process::Stdio::null()).output()?;
    if !res.status.success() || !out.is_file() {
        return value_err(format!("ffmpeg couldn't write the piece: {}", err200(&res.stderr)));
    }
    Ok(obj(vec![("saved", s(out.display().to_string())), ("folder", s(folder.display().to_string())), ("from", s(clock(start))),
                ("to", s(clock(end))), ("bars", Json::Int(pyround(dur / l))), ("file_manager", s(wr::file_manager()))]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fnv(b: &[u8]) -> u64 {
        b.iter().fold(0xcbf29ce484222325u64, |h, x| (h ^ *x as u64).wrapping_mul(0x100000001b3))
    }

    #[test]
    fn crossfade_weights_as_numpy() {
        // np.sin / np.cos of np.linspace(0, np.pi / 2, n, dtype=np.float32) from numpy 1.26 (its SIMD loops), FNV-1a of
        // the float32 bytes: the stretch's crossfade at 44.1 and 48 kHz
        for (n, want_x, want_sin, want_cos) in [(1323, 0xb108b0f2760f5fc7u64, 0xd137159827c7ee1au64, 0xe8470c8b601d728bu64),
                                                (1440, 0xe4e73803b67a5752, 0xded7ecee8a61ef8d, 0xeff19e08b1178bd6)] {
            let xs: Vec<f32> = linspace(0.0, std::f64::consts::FRAC_PI_2, n).iter().map(|v| *v as f32).collect();
            let b = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
            assert_eq!(fnv(&b(&xs)), want_x);
            assert_eq!(fnv(&b(&xs.iter().map(|v| ww::np_sin_f32(*v)).collect::<Vec<_>>())), want_sin, "sin at {n}");
            assert_eq!(fnv(&b(&xs.iter().map(|v| ww::np_cos_f32(*v)).collect::<Vec<_>>())), want_cos, "cos at {n}");
        }
    }

    #[test]
    fn clock_as_standalone() {
        assert_eq!(clock(0.4), "0:00");
        assert_eq!(clock(2.5), "0:02");
        assert_eq!(clock(3.5), "0:04");
        assert_eq!(clock(-3.0), "0:00");
        assert_eq!(clock(3725.0), "1:02:05");
    }
}
