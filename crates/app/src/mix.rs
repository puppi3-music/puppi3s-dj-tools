//! A DJ mix in the binary (docs/RUST.md stage 14-3c-3): tracklist.prepare (Traktor's history found or given, the
//! recording's start), analysis.analyze_file's steps after the timeline (the highlights, _mix_steps: the groove on
//! threads, its headline, tracklist.check with its measuring on threads; _standalone_steps on Rust hooks), and cli's
//! chapters, describe_highlights and tracklist.summary. Over Json, as the Python bindings' check.rs, summary.rs, groove.rs,
//! mixpool.rs and standalone.rs did over Python's dicts (crates/py, gone in stage 15-9). A child of native.rs.

use super::analyze::{Analyzer, MixOut};
use super::*;
use analysis::groove::{self as g, Feats, Win};
use library::mixes as m;
use library::standalone_find as sf;
use std::collections::HashMap;
use std::io::Write as _;
use std::sync::Mutex;

type Obj = Vec<(String, Json)>;

const MIN_MAIN: f64 = 30.0; // tracklist.MIN_MAIN
const LAGS: [i64; 6] = [0, 30, 60, 90, 120, 150];
const SPEED_GENRE: f64 = 0.04;
const HISTORY_DAYS_AFTER: i64 = 7;
const HISTORY_GLOB: &str = "Documents/Native Instruments/Traktor*/History/history_*.nml";
const DAY_US: i64 = 86_400_000_000;
const PSY_STYLES: [&str; 2] = ["Electronic---Psy-Trance", "Electronic---Goa Trance"];
const JUKE_STYLES: [&str; 2] = ["Electronic---Juke", "Electronic---Footwork"];
const PSY_GATE: f64 = 1.5;
const MOODS: [&str; 5] = ["aggressive", "happy", "party", "relaxed", "sad"];
const GROOVE_SR: f64 = 22050.0;
/// standalone.MIN_BARS, MIN_SECONDS
const MIN_BARS: i64 = 64;
const MIN_SECONDS: f64 = 150.0;

fn oget<'a>(o: &'a Obj, k: &str) -> Option<&'a Json> {
    o.iter().find(|(x, _)| x == k).map(|(_, v)| v)
}

/// d[k] = v: an existing key keeps its place.
fn oset(o: &mut Obj, k: &str, v: Json) {
    match o.iter_mut().find(|(x, _)| x == k) {
        Some(e) => e.1 = v,
        None => o.push((k.to_string(), v)),
    }
}

fn jg<'a>(j: &'a Json, k: &str) -> Option<&'a Json> {
    match j {
        Json::Object(o) => oget(o, k),
        _ => None,
    }
}

fn rt(e: impl std::fmt::Display) -> Error {
    Error::Py(format!("RuntimeError: {e}"))
}

fn exit(msg: String) -> Error {
    Error::Py(format!("SystemExit: {msg}"))
}

fn num(j: &Json) -> Option<f64> {
    match j {
        Json::Int(i) => Some(*i as f64),
        Json::Float(f) => Some(*f),
        _ => None,
    }
}

fn s(x: impl Into<String>) -> Json {
    Json::Str(x.into())
}

fn strs(v: &[String]) -> Json {
    Json::List(v.iter().map(|x| s(x.clone())).collect())
}

/// "%Y-%m-%d %H:%M:%S" of a datetime in crates/library's micros
fn ymd_hms(us: i64) -> String {
    let c = m::civil(us);
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", c[0], c[1], c[2], c[3], c[4], c[5])
}

fn hms(us: i64) -> String {
    let c = m::civil(us);
    format!("{:02}:{:02}:{:02}", c[3], c[4], c[5])
}

fn micros(v: [u32; 6]) -> Option<i64> {
    Some(m::ordinal(v[0] as i128, v[1] as i128, v[2] as i128)? * DAY_US
         + ((v[3] as i64 * 60 + v[4] as i64) * 60 + v[5] as i64) * 1_000_000)
}

/// date.today(): the local date.
fn today() -> (u32, u32, u32) {
    let [y, m, d, ..] = library::localtime::local_now();
    (y as u32, m as u32, d as u32)
}

fn say_progress(line: &str, end: &str) {
    let mut e = std::io::stderr();
    let _ = write!(e, "\r{line}{end}");
    let _ = e.flush();
}

// ---- tracklist.prepare -------------------------------------------------------------------------------------------

/// What `analyze --tracklist` read before decoding: the plays, the history file (as text) and the start (micros).
pub(super) struct Tl {
    plays: Vec<m::HPlay>,
    history: String,
    start: i64,
}

/// tracklist.NoHistory: the message, its kind ("start" or "history") and the start when known.
pub(super) struct NoHistory {
    pub msg: String,
    pub kind: &'static str,
    pub start: Option<i64>,
}

impl NoHistory {
    /// cli's `skipped`: tracklist_skipped, tracklist_skipped_kind and recording_start when known.
    pub(super) fn skipped(&self) -> Obj {
        let mut o = vec![("tracklist_skipped".into(), s(self.msg.clone())), ("tracklist_skipped_kind".into(), s(self.kind))];
        if let Some(st) = self.start {
            o.push(("recording_start".into(), s(ymd_hms(st))));
        }
        o
    }
}

/// _tracks_index(): this computer's collection files by their place below Traktor/Tracks (read once per run).
fn tracks_index(cache: &mut Option<HashMap<String, String>>) -> Result<HashMap<String, String>, Error> {
    if let Some(c) = cache {
        return Ok(c.clone());
    }
    let ix = match tk::find_collection(None) {
        Err(Error::Unsupported(m)) => return Err(Error::Unsupported(m)),
        Err(_) => HashMap::new(), // (OSError, SystemExit, ValueError): an empty index
        Ok(nml) => match m::tracks_index(&nml) {
            Ok(ix) => ix,
            Err(_) => return bad_value(),
        },
    };
    *cache = Some(ix.clone());
    Ok(ix)
}

/// Python's repr() of a str.
fn repr(t: &str) -> Result<String, Error> {
    Ok(crate::web::py_repr(t))
}

/// tracklist.prepare(recording, history, start_text): Err(NoHistory) inside Ok where Python raises NoHistory.
/// A history file the reader doesn't take, or a start text it doesn't: Python's.
pub(super) fn prepare(rec: &Path, history: &str, start_text: Option<&str>) -> Result<Result<Tl, NoHistory>, Error> {
    let name = rec.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
    let named = m::recording_start(&name);
    let start = match start_text.filter(|t| !t.is_empty()) {
        Some(text) => {
            let day = match named {
                Some(n) => {
                    let c = m::civil(n);
                    (c[0], c[1], c[2])
                }
                None => today(),
            };
            match m::parse_start(text, day) {
                Err(_) => return bad_value(),
                Ok(None) => return Err(exit(format!("--start takes HH:MM:SS or 'YYYY-MM-DD HH:MM:SS', not {}", repr(text)?))),
                Ok(Some(v)) => match micros(v) {
                    Some(us) => us,
                    None => return bad_value(),
                },
            }
        }
        None => match named {
            Some(n) => n,
            None => return Ok(Err(NoHistory {
                msg: format!("Can't tell when {name} started: its name isn't a Traktor recording name \
                              (Recording_YYYY-MM-DD_HHhMMmSSs). Add --start HH:MM:SS (or 'YYYY-MM-DD HH:MM:SS'): \
                              the time of day the recording began."),
                kind: "start", start: None,
            })),
        },
    };
    if history == "auto" && tk::app()? == "rekordbox" {
        return rb_prepare(rec, start);
    }
    let mut index = None;
    let path = if history == "auto" {
        let files = library::find::traktor_glob("History/history_*.nml")?;
        let length = tags::audio_length(rec).filter(|l| *l != 0.0).unwrap_or(6.0 * 3600.0);
        let mut failed = None;
        let mut ix = || match tracks_index(&mut index) {
            Ok(i) => i,
            Err(e) => {
                failed.get_or_insert(e);
                HashMap::new()
            }
        };
        let found = m::find_history(&files, start, length, HISTORY_DAYS_AFTER, &mut ix);
        if let Some(e) = failed {
            return Err(e);
        }
        match found {
            Err(_) => return bad_value(),
            Ok(Some(f)) => crate::py_path(&f),
            Ok(None) => return Ok(Err(NoHistory {
                msg: format!("No Traktor history file covers a recording starting {} (looked in {HISTORY_GLOB}). Traktor \
                              saves one per session when it closes: quit Traktor once after the set, or pass the file: \
                              --tracklist /path/to/history_….nml", ymd_hms(start)),
                kind: "history", start: Some(start),
            })),
        }
    } else {
        let p = crate::py_path(history);
        if !Path::new(&p).exists() {
            return Err(exit(format!("{p} does not exist")));
        }
        p
    };
    let plays = match m::read_history(Path::new(&path), None) {
        Ok(Some(p)) => p,
        Ok(None) => match m::read_history(Path::new(&path), Some(&tracks_index(&mut index)?)) {
            Ok(Some(p)) => p,
            _ => return bad_value(),
        },
        Err(_) => return bad_value(), // ParseError / OSError: Python words them
    };
    if plays.is_empty() {
        return Err(exit(format!("{path} has no played tracks with start times. Export the session's history from \
                                 Traktor (Explorer > History > right-click > Export) and pass that file.")));
    }
    let missing = plays.iter().filter(|p| p.key.is_none() || !p.bpm.is_some_and(|b| b != 0.0)).count();
    if missing > 0 {
        host::log(&format!("  {missing} track(s) have no key or BPM in the history file; analyse them in Traktor \
                            (right-click > Analyze) and save the history again to check those too"));
    }
    host::log(&format!("Tracklist: {path} ({} plays, recording taken to start {})", plays.len(), hms(start)));
    Ok(Ok(Tl { plays, history: path, start }))
}

/// prepare's Rekordbox branch: the History playlist covering most of the recording (rekordbox.histories, _overlap).
fn rb_prepare(rec: &Path, start: i64) -> Result<Result<Tl, NoHistory>, Error> {
    let db = rbsync::find(None)?;
    let Ok(rows) = library::rekordbox::history_rows(&db) else { return bad_value() };
    let Ok(hs) = m::rb_histories(&rows, cfg!(windows)) else { return bad_value() };
    let length = tags::audio_length(rec).filter(|l| *l != 0.0).unwrap_or(6.0 * 3600.0);
    let mut best: (f64, Option<(String, Vec<m::HPlay>)>) = (0.0, None);
    for (name, plays) in hs {
        let spans: Vec<(i64, f64)> = plays.iter().map(|p| (p.start, p.seconds)).collect();
        let Ok(o) = m::overlap(&spans, start, length) else { return bad_value() };
        if best.1.is_none() || o > best.0 {
            best = (o, Some((name, plays)));
        }
    }
    let (true, Some((name, plays))) = (best.0 != 0.0, best.1) else {
        return Ok(Err(NoHistory {
            msg: format!("No Rekordbox History playlist covers a recording starting {}. Rekordbox writes one per \
                          session as you play: check the History folder in Rekordbox.", ymd_hms(start)),
            kind: "history", start: Some(start),
        }));
    };
    host::log(&format!("Tracklist: Rekordbox History '{name}' ({} plays; Rekordbox keeps no play lengths, so each runs \
                        to the next track's load), recording taken to start {})", plays.len(), hms(start)));
    let history = library::pathpy::path_str(&format!("rekordbox-history/{name}"), cfg!(windows))?;
    Ok(Ok(Tl { plays, history, start }))
}

// ---- the steps after the timeline ----------------------------------------------------------------------------------

pub(super) struct Args {
    pub tracklist: Option<Tl>,
    pub highlights: i64,
    pub clip_seconds: f64,
    pub clip_mood: f64,
    pub standalone: bool,
    /// --standalone-separate: Demucs for the tracks without a stem file
    pub separate: bool,
    pub multi: bool,
    pub solo: bool,
    pub near_db: f64,
}

/// mood_energy(moods, duration): per second, the mean of the party and aggressive heads (float32 sums, as numpy).
fn mood_energy(moods: Option<&Vec<(String, Vec<f32>)>>, duration: f64) -> Result<Option<Vec<f64>>, Error> {
    let Some(md) = moods else { return Ok(None) };
    let get = |k: &str| md.iter().find(|(n, _)| n == k).map(|(_, v)| v);
    let (Some(p), Some(a)) = (get("party"), get("aggressive")) else { return Ok(None) };
    let e: Vec<f64> = p.iter().zip(a).map(|(x, y)| ((x + y) / 2.0) as f64).collect();
    m::mood_energy(&e, duration).map(Some).map_err(rt)
}

fn resample(x: &[f32], sr: f64, out_sr: f64) -> Result<Vec<f32>, Error> {
    let mut out = vec![0f32; dsp::resample::max_output_len(x.len(), sr, out_sr)];
    let n = dsp::resample::sinc_medium(x, &mut out, sr, out_sr, dsp::resample::Fused { icoeff: false, acc: false })
        .map_err(|e| Error::Py(format!("ValueError: {e}")))?;
    out.truncate(n);
    Ok(out)
}

/// analyze_file's mix branch from the highlights on: `mx` is analyze_core's result, timeline and mix state.
pub(super) fn steps(a: &Analyzer, mx: MixOut, args: &Args, say: &(dyn Fn(&str) + Sync)) -> Result<Json, Error> {
    let MixOut { result, timeline, st, t0 } = mx;
    let Json::Object(mut r) = result else { return Err(rt("the result isn't a dict")) };
    let duration = st.duration;
    if args.highlights != 0 {
        let short: Vec<f64> = st.short.iter().map(|&v| v as f64).collect();
        let energy = mood_energy(st.mood_patches.as_ref(), duration)?;
        let clips = m::highlights(&short, duration, args.highlights, args.clip_seconds, 0.1, energy.as_deref(), args.clip_mood)
            .map_err(rt)?;
        oset(&mut r, "highlights", Json::List(clips.into_iter().map(|c| {
            let mut o = vec![("start".into(), s(c.start)), ("end".into(), s(c.end)), ("lufs".into(), Json::Float(c.lufs)),
                             ("rise_lu".into(), Json::Float(c.rise))];
            if let Some(e) = c.energy {
                o.push(("energy".into(), Json::Float(e)));
            }
            o.push(("rank".into(), Json::Int(c.rank as i64)));
            Json::Object(o)
        }).collect()));
    }
    if let Some(t) = timeline {
        oset(&mut r, "timeline", t);
    }
    // _mix_steps
    let workers = super::analyze::pool_workers();
    {
        let mono22 = resample(&st.mono44, 44100.0, GROOVE_SR)?;
        say(&format!("measuring the groove ({workers} threads)"));
        let groove = groove_measure(&mono22)?;
        oset(&mut r, "groove", groove);
    }
    let bpm = match st.genre_bpm.filter(|b| *b != 0) {
        Some(b) => Some(b as f64),
        None => jg(oget(&r, "genre_basis").unwrap_or(&Json::Null), "bpm").and_then(num),
    };
    let scores = st.scores.as_deref().filter(|s| !s.is_empty());
    headline(&mut r, scores, bpm, a.rules())?;
    if let Some(tl) = &args.tracklist {
        say("checking against the tracklist");
        check(&mut r, a, tl, &st, scores, workers)?;
    }
    standalone_steps(&mut r, &st.mono44, args, say)?;
    r.push(("analysis_seconds".into(), Json::Float(analysis::np::py_round(library::scanloop::now() - t0, 1))));
    r.push(("analysed_at".into(), s(super::analyze::utc_now())));
    Ok(Json::Object(r))
}

// ---- the groove ----------------------------------------------------------------------------------------------------

/// _rounded(summary): floats to 3 places, the rest as it is.
fn summary_json(sm: &[(&str, g::V)]) -> Json {
    let r = |x: f64| Json::Float(analysis::np::py_round(x, 3));
    Json::Object(sm.iter().map(|(k, v)| (k.to_string(), match v {
        g::V::F(x) => r(*x),
        g::V::I(i) => Json::Int(*i),
        g::V::None => Json::Null,
        g::V::List(xs) => Json::List(xs.iter().map(|&x| r(x)).collect()),
        g::V::Sections(ss) => Json::List(ss.iter().map(|&(a, b, bpm)| Json::Object(vec![
            ("start".into(), r(a)), ("end".into(), r(b)), ("bpm".into(), r(bpm))])).collect()),
    })).collect())
}

/// groove_measure: groove_genre.analyze's windows on threads (a batch per thread count, the meter after each), then
/// summarize -> result["groove"].
fn groove_measure(x: &[f32]) -> Result<Json, Error> {
    use rayon::prelude::*;
    let n = (30.0 * g::SR).trunc() as usize;
    let starts = g::window_starts(x.len(), 30.0, 1);
    let batch = rayon::current_num_threads().max(1);
    let mut wins: Vec<features::groove::Window> = Vec::with_capacity(starts.len());
    for chunk in starts.chunks(batch) {
        let got: Vec<_> = chunk.par_iter().map(|&w0| features::groove::analyze_window(&x[w0..(w0 + n).min(x.len())], None)).collect();
        wins.extend(got);
        let (k, total) = (wins.len(), starts.len());
        say_progress(&format!("  groove windows measured: {k}/{total}"), if k == total { "\n" } else { "" });
    }
    let ws: Vec<Win> = wins.iter().zip(&starts).map(|(w, &w0)| Win {
        bpm: w.bpm, kick_contrast: w.kick_contrast, kick_level: w.kick_level, kick_ms: w.kick_ms, rumble: w.rumble,
        gallop: w.gallop, bass_swell: w.bass_swell, hat_offbeat: w.hat_offbeat, hat_16ths: w.hat_16ths, pump: w.pump,
        chord_change: w.chord_change, chroma_dist: w.chroma_dist, minor: if w.minor { 1.0 } else { 0.0 },
        melodic_ratio: w.melodic_ratio, bass: w.bass.clone(), t: w0 as f64 / g::SR,
    }).collect();
    let sm = g::summarize(&ws, Some(x)).map_err(rt)?;
    Ok(summary_json(&sm))
}

fn genre_list(gs: Vec<analysis::Genre>) -> Json {
    Json::List(gs.into_iter().map(|x| {
        let mut o = vec![("genre".into(), s(x.genre)), ("score".into(), Json::Float(x.score))];
        if x.bpm_outside {
            o.push(("note".into(), s("BPM outside usual range")));
        }
        Json::Object(o)
    }).collect())
}

fn styles_list(top: Vec<(String, String, f64)>) -> Json {
    Json::List(top.into_iter().map(|(st, p, v)| Json::Object(vec![
        ("style".into(), s(st)), ("parent_genre".into(), s(p)), ("score".into(), Json::Float(v))])).collect())
}

/// analysis.groove_headline(result, scores, bpm): groove_label, groove_why, groove["fits"] and, with scores,
/// discogs_styles_adjusted and dj_genre.
fn headline(r: &mut Obj, scores: Option<&[(String, f64)]>, bpm: Option<f64>, rules: &[analysis::Rule]) -> Result<(), Error> {
    let Some(Json::Object(groove)) = oget(r, "groove").filter(|v| v.truthy()) else { return Ok(()) };
    let need = |k: &str| oget(groove, k).and_then(num).ok_or_else(|| rt(format!("groove {k}")));
    let opt = |k: &str| -> Result<f64, Error> { match oget(groove, k) { Some(v) => num(v).ok_or_else(|| rt(k.to_string())), None => Ok(0.0) } };
    let f = Feats {
        bpm: need("bpm")?, gallop: need("gallop")?, hat_16ths: need("hat_16ths")?, hat_offbeat: need("hat_offbeat")?,
        bass_swell: need("bass_swell")?, chord_change: need("chord_change")?, minor_share: need("minor_share")?,
        rumble: need("rumble")?, melodic_ratio: need("melodic_ratio")?, psy_windows: opt("psy_windows")?,
        long_breakdown_share: opt("long_breakdown_share")?,
    };
    let ms = scores.filter(|m| !m.is_empty());
    let ev = g::genre_evidence(&f, ms, 0.15).map_err(rt)?;
    let why = g::why(&ev, ms).map_err(rt)?;
    let label = Json::Object(vec![("category".into(), s(ev.category.clone())), ("descriptor".into(), s(ev.descriptor.clone())),
                                  ("secondary".into(), strs(&ev.secondary))]);
    let fits = Json::Object(ev.ranking.iter().map(|g| (g.clone(), Json::Float(ev.fit(g).unwrap().fit))).collect());
    let mut extra = None;
    if let Some(ms) = ms {
        let adj = ev.adjusted.as_ref().unwrap();
        let merged: Vec<(String, f64)> = ms.iter().map(|(k, v)| (k.clone(), adj.iter().find(|a| &a.0 == k).map_or(*v, |a| a.1))).collect();
        let bpm = match bpm {
            Some(b) if b != 0.0 => Some(b),
            _ => match oget(groove, "bpm") {
                Some(Json::Null) | None => None,
                Some(b) => Some(num(b).ok_or_else(|| rt("groove bpm"))?),
            },
        };
        if analysis::has_nan(&merged) {
            return Err(rt("a NaN score"));
        }
        extra = Some((analysis::top_styles(&merged, 5, 0.05), analysis::dj_genre(&merged, bpm, rules, 3)));
    }
    oset(r, "groove_label", label);
    oset(r, "groove_why", strs(&why));
    if let Some(Json::Object(gr)) = r.iter_mut().find(|(k, _)| k == "groove").map(|(_, v)| v) {
        oset(gr, "fits", fits);
    }
    if let Some((top, dj)) = extra {
        oset(r, "discogs_styles_adjusted", styles_list(top));
        oset(r, "dj_genre", genre_list(dj));
    }
    Ok(())
}

// ---- measuring (MixPool.measure) -----------------------------------------------------------------------------------

/// x[int(a * 44100): int(b * 44100)] on n samples, Python's slice rules.
fn py_slice(n: usize, a: f64, b: f64) -> Result<(usize, usize), Error> {
    let idx = |v: f64| -> Result<usize, Error> {
        let t = v * 44100.0;
        if !t.is_finite() {
            return Err(Error::Py(if t.is_nan() { "ValueError: cannot convert float NaN to integer".into() }
                                 else { "OverflowError: cannot convert float infinity to integer".into() }));
        }
        let t = t.trunc();
        let n = n as f64;
        Ok(if t < 0.0 { (t + n).max(0.0) } else { t.min(n) } as usize)
    };
    let (i, j) = (idx(a)?, idx(b)?);
    Ok((i, j.max(i)))
}

/// np.argmax: the first NaN, else the first of the highest.
fn argmax(z: &[f64]) -> usize {
    if let Some(k) = z.iter().position(|v| v.is_nan()) {
        return k;
    }
    z.iter().enumerate().fold(0, |best, (k, v)| if *v > z[best] { k } else { best })
}

/// One job's BPM and camelot.
type Measured = (Option<f32>, Option<String>);

/// analysis._measure's jobs (start s, end s, want BPM, want KeyCNN's camelot) on `workers` threads, the meter on
/// stderr as AudioPool.measure writes it: (BPM, camelot) per job in the jobs' order.
fn measure(x: &[f32], jobs: &[(f64, f64, bool, bool)], workers: usize, meter: &dyn Fn(usize) -> String)
           -> Result<Vec<Measured>, Error> {
    use rayon::prelude::*;
    use std::sync::mpsc;
    let lo = 40.max(180.min(env_f("TRACK_ANALYZER_BPM_MIN", 85.0) as i32));
    let hi = 60.max(250.min(env_f("TRACK_ANALYZER_BPM_MAX", 220.0) as i32));
    let parsed = jobs.iter().map(|&(a, b, bpm, cnn)| Ok((py_slice(x.len(), a, b)?, bpm, cnn))).collect::<Result<Vec<_>, Error>>()?;
    let net = if jobs.iter().any(|j| j.3) { Some(crate::media::keynet().map_err(|e| Error::Py(format!("ValueError: {e}")))?) } else { None };
    say_progress(&meter(0), "");
    let (tx, rx) = mpsc::channel::<()>();
    let total = parsed.len();
    let outs = std::thread::scope(|scope| {
        let work = scope.spawn(move || {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(workers.max(1)).build().expect("thread pool");
            pool.install(|| parsed.par_iter().map_with(tx, |tx, &((i, j), bpm, cnn)| {
                let seg = &x[i..j];
                let b = bpm.then(|| dsp::bpm::rhythm(seg, lo, hi, [4, 3, 2, 0, 1]).0);
                let k = cnn.then(|| match net.map(|n| n.logits(seg)) {
                    Some(Ok(z)) => Ok(crate::media::camelot_of(argmax(&z))),
                    _ => Err("ValueError: window shape cannot be larger than input array shape".to_string()),
                });
                let _ = tx.send(());
                (b, k)
            }).collect::<Vec<_>>())
        });
        let mut done = 0;
        while done < total && rx.recv().is_ok() {
            done += 1;
            if done < total {
                say_progress(&meter(done), "");
            }
        }
        work.join().expect("measure threads")
    });
    say_progress(&meter(total), "\n");
    outs.into_iter().map(|(b, k)| Ok((b, k.transpose().map_err(Error::Py)?))).collect()
}

fn env_f(k: &str, default: f64) -> f64 {
    std::env::var(k).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(default)
}

// ---- tracklist.check -----------------------------------------------------------------------------------------------

/// A library row: genre, camelot, {mood: value} (values as the database has them).
#[derive(Clone)]
struct Row {
    genre: Json,
    camelot: Json,
    mood: Vec<(String, Json)>,
}

fn value(v: m::Value) -> Result<Json, Error> {
    use m::Value as V;
    Ok(match v {
        V::Null => Json::Null,
        V::Integer(i) => Json::Int(i),
        V::Real(f) => Json::Float(f),
        V::Text(t) => Json::Str(t),
        V::Blob(_) => return Err(rt("a blob in the library")),
    })
}

fn library_rows(db: &Path, moods: &[String], paths: &[String]) -> Result<HashMap<String, Row>, Error> {
    let rows = m::library_at(db, moods, paths).map_err(rt)?;
    let mut out = HashMap::new();
    for (p, r) in paths.iter().zip(rows) {
        let Some(vals) = r else { continue };
        let mut it = vals.into_iter();
        let genre = value(it.next().unwrap())?;
        let camelot = value(it.next().unwrap())?;
        let mut mood = vec![];
        for (mn, v) in moods.iter().zip(it) {
            if !matches!(v, m::Value::Null) {
                mood.push((mn.clone(), value(v)?));
            }
        }
        out.insert(p.clone(), Row { genre, camelot, mood });
    }
    Ok(out)
}

/// A placed play.
struct P {
    rec_start: f64,
    rec_end: f64,
    next_start: f64,
    deck: String,
    artist: Option<String>,
    title: Option<String>,
    bpm: Option<f64>,
    key: Option<(String, String)>,
    path: Option<String>,
    played_bpm: Option<i64>,
    speed: Option<f64>,
    camelot: Option<String>,
    off_key: Option<String>,
    own: Option<Row>,
    view: Option<Row>,
    view_bpm: Option<f64>,
    native_acts: Option<Vec<f32>>,
    view_acts: Option<Vec<f32>>,
    heard: Option<String>,
}

impl P {
    fn window(&self, lag: f64) -> (f64, f64) {
        m::window(self.rec_start, self.rec_end, self.next_start, lag)
    }
    fn slot(&self, lag: f64) -> (f64, f64) {
        m::slot(self.rec_start, self.rec_end, self.next_start, lag)
    }
}

fn opt_s(x: &Option<String>) -> Json {
    x.as_ref().map_or(Json::Null, |v| s(v.clone()))
}

/// int(x) toward zero.
fn trunc(x: f64) -> Result<i64, Error> {
    if !x.is_finite() {
        return Err(rt("int() of a non-finite float"));
    }
    Ok(x.trunc() as i64)
}

/// seq[i0:i1] bounds with Python's slice rules.
fn slice(n: usize, i0: i64, i1: i64) -> (usize, usize) {
    let n = n as i64;
    let fix = |i: i64| if i < 0 { (i + n).max(0) } else { i.min(n) };
    let (a, b) = (fix(i0), fix(i1));
    (a as usize, b.max(a) as usize)
}

struct Acts<'a> {
    rows: usize,
    cols: usize,
    data: &'a [f32],
}

impl Acts<'_> {
    /// tracklist._acts.
    fn mean(&self, duration: f64, a: f64, b: f64) -> Result<Vec<f32>, Error> {
        let n = self.rows as f64;
        let i0 = trunc(a / duration * n)?;
        let i1 = trunc(b / duration * n)?.max(i0 + 1);
        let (lo, hi) = slice(self.rows, i0, i1);
        Ok(analysis::np::mean_rows_f32((lo..hi).map(|r| &self.data[r * self.cols..(r + 1) * self.cols]), self.cols))
    }
}

/// _patch_mean's value for one mood head (float32 patches).
fn patch_mean(v: &[f32], duration: f64, a: f64, b: f64) -> Result<f64, Error> {
    let n = v.len();
    let i0 = trunc(a / duration * n as f64)?;
    let i1 = trunc(b / duration * n as f64)?.max(i0 + 1);
    let (lo, hi) = slice(n, i0, i1);
    Ok(analysis::np::py_round(analysis::np::mean_f32(&v[lo..hi]) as f64, 3))
}

/// The styles' indexes for the psy and juke holds (tracklist.corrected).
struct Hold {
    classes: Vec<String>,
    groups: Vec<Vec<usize>>,
    names: Vec<String>,
}

impl Hold {
    fn new(classes: &[String]) -> Self {
        let groups = [&PSY_STYLES[..], &JUKE_STYLES[..]].iter()
            .map(|g| g.iter().filter_map(|s| classes.iter().position(|c| c == s)).collect()).collect();
        let names = classes.iter().map(|c| c.split_once("---").map_or(c.as_str(), |x| x.1).to_string()).collect();
        Hold { classes: classes.to_vec(), groups, names }
    }

    /// corrected(heard, p)[0].
    fn fixed(&self, heard: Vec<f32>, native: Option<&Vec<f32>>) -> Result<Vec<f32>, Error> {
        let Some(native) = native else { return Ok(heard) };
        if native.len() != heard.len() || heard.len() != self.classes.len() {
            return Err(rt("acts and the style classes differ in length"));
        }
        Ok(m::hold(&heard, native, &self.groups, PSY_GATE))
    }

    /// label_scores(x) of EffNet's means alone: {class: score} in the classes' order.
    fn scores(&self, x: impl Iterator<Item = f64>) -> Result<Vec<(String, f64)>, Error> {
        let mut out: Vec<(String, f64)> = vec![];
        for (c, v) in self.classes.iter().zip(x) {
            match out.iter_mut().find(|(k, _)| k == c) {
                Some(e) => e.1 = v,
                None => out.push((c.clone(), v)),
            }
        }
        if analysis::has_nan(&out) {
            return Err(rt("a NaN score"));
        }
        Ok(out)
    }
}

fn basis(corrected: bool) -> &'static str {
    if corrected { "as heard, psy and juke held to 1.5x the track's own-tempo level" }
    else { "as heard; scan the track to hold back the models' psy-at-speed habit" }
}

fn mixing_json((up, down): (Vec<String>, Vec<String>)) -> Json {
    let mut o = vec![];
    if !up.is_empty() {
        o.push(("up".into(), strs(&up)));
    }
    if !down.is_empty() {
        o.push(("down".into(), strs(&down)));
    }
    Json::Object(o)
}

/// mixing_effect of a float64 difference (numpy's stable argsort, NaN last).
fn mixing_f64(diff: &[f64], names: &[String], n: usize, min_change: f64) -> (Vec<String>, Vec<String>) {
    let mut order: Vec<usize> = (0..diff.len()).collect();
    order.sort_by(|&i, &j| match (diff[i].is_nan(), diff[j].is_nan()) {
        (true, true) => std::cmp::Ordering::Equal,
        (true, false) => std::cmp::Ordering::Greater,
        (false, true) => std::cmp::Ordering::Less,
        _ => diff[i].partial_cmp(&diff[j]).unwrap(),
    });
    let up = order.iter().rev().take(n).filter(|&&i| diff[i] >= min_change)
        .map(|&i| format!("{} +{:.2}", names[i], diff[i])).collect();
    let down = order.iter().take(n).filter(|&&i| diff[i] <= -min_change)
        .map(|&i| format!("{} {:.2}", names[i], diff[i])).collect();
    (up, down)
}

/// np.average(rows, axis=0, weights=w) of float32 rows.
fn average_rows(rows: &[Vec<f32>], w: &[f64]) -> Vec<f64> {
    let mut acc: Vec<f64> = rows[0].iter().map(|&v| v as f64 * w[0]).collect();
    for (r, &wi) in rows.iter().zip(w).skip(1) {
        for (a, &v) in acc.iter_mut().zip(r) {
            *a += v as f64 * wi;
        }
    }
    let scl = m::np_sum(w);
    acc.iter_mut().for_each(|a| *a /= scl);
    acc
}

fn average(v: &[f64], w: &[f64]) -> f64 {
    let p: Vec<f64> = v.iter().zip(w).map(|(a, b)| a * b).collect();
    m::np_sum(&p) / m::np_sum(w)
}

fn py_min(a: f64, b: f64) -> f64 {
    if b < a { b } else { a }
}

fn py_max(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}

/// Path(p).stem.
fn stem(p: &str) -> String {
    let name = library::mixtools::path_name(p);
    let name = name.as_str();
    match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => name[..i].to_owned(),
        _ => name.to_owned(),
    }
}

/// _sound_references: native_acts from the normal cache; with a tempo view near the mix's tempo, the view's rows
/// and its cache's acts.
fn sound_references(ps: &mut [P]) -> Result<(), Error> {
    let mut cache = super::colors::Cache::normal();
    for p in ps.iter_mut() {
        let Some(path) = p.path.clone().filter(|p| Path::new(p).exists()) else { continue };
        if let Some((_, st)) = cache.emb(&library::mixtools::path_key(&path))? {
            p.native_acts = Some(st);
        }
    }
    drop(cache);
    let played: Vec<f64> = ps.iter().filter_map(|p| p.played_bpm.map(|b| b as f64)).collect();
    if played.is_empty() {
        return Ok(());
    }
    let bpm = g::median(&played);
    let home = host::home();
    let near: Vec<f64> = m::views(&home).into_iter().filter(|v| (v - bpm).abs() <= 3.0).collect();
    let Some(&first) = near.first() else { return Ok(()) };
    let view = near.iter().copied().fold(first, |best, v| if (v - bpm).abs() < (best - bpm).abs() { v } else { best });
    let vh = home.join(format!("at-{}", m::fmt_g(view)));
    let moods: Vec<String> = MOODS.iter().map(|s| s.to_string()).collect();
    let paths: Vec<String> = ps.iter().filter_map(|p| p.path.clone()).collect();
    let rows = library_rows(&vh.join("collection.db"), &moods, &paths)?;
    let near_view = |p: &P| (p.played_bpm.map_or(bpm, |b| b as f64) - view).abs() <= 3.0;
    for p in ps.iter_mut() {
        if let Some(r) = p.path.as_ref().and_then(|path| rows.get(path)) && near_view(p) {
            p.view = Some(r.clone());
            p.view_bpm = Some(view);
        }
    }
    let wanted: Vec<usize> = (0..ps.len()).filter(|&i| ps[i].native_acts.is_some() && near_view(&ps[i])).collect();
    if wanted.is_empty() {
        return Ok(());
    }
    let stretch = m::view_stretch(&vh.join("collection.db"), view);
    let mut vc = super::colors::Cache::view(view, stretch);
    for i in wanted {
        let key = library::mixtools::path_key(ps[i].path.as_ref().unwrap());
        if let Some((_, st)) = vc.emb(&key)? {
            ps[i].view_acts = Some(st);
            ps[i].view_bpm = Some(view);
        }
    }
    Ok(())
}

/// tracklist.check(result, pool, acts, scores, duration, plays, history, start, moods).
fn check(r: &mut Obj, a: &Analyzer, tl: &Tl, st: &analysis::pipeline::MixState, scores: Option<&[(String, f64)]>, workers: usize)
         -> Result<(), Error> {
    let duration = st.duration;
    let rules = a.rules();
    let mplays: Vec<m::Play> = tl.plays.iter().map(|p| m::Play { start_us: p.start - tl.start, seconds: p.seconds, public: p.public }).collect();
    let placed = m::place(&mplays, duration);
    let start_text = ymd_hms(tl.start);
    if placed.is_empty() {
        return Err(exit(format!("None of the tracks in {} play during this recording (taken to start at {start_text}; \
                                 set it with --start)", tl.history)));
    }
    let mut ps: Vec<P> = placed.iter().map(|&(i, a0, b0, n0)| {
        let h = &tl.plays[i];
        P { rec_start: a0, rec_end: b0, next_start: n0, deck: h.deck.to_string(), artist: h.artist.clone(), title: h.title.clone(),
            bpm: h.bpm.filter(|b| *b != 0.0), key: h.key.map(|(k, sc)| (k.to_string(), sc.to_string())),
            path: h.path.clone().filter(|p| !p.is_empty()), played_bpm: None, speed: None, camelot: None, off_key: None,
            own: None, view: None, view_bpm: None, native_acts: None, view_acts: None, heard: None }
    }).collect();
    let acts = st.acts.as_ref().map(|(d, cols)| Acts { rows: if *cols == 0 { 0 } else { d.len() / cols }, cols: *cols, data: d });
    let (bpm_lo, bpm_hi) = (env_f("TRACK_ANALYZER_BPM_MIN", 85.0), env_f("TRACK_ANALYZER_BPM_MAX", 220.0));
    let mood_names: Vec<String> = MOODS.iter().map(|s| s.to_string()).collect();
    let paths: Vec<String> = ps.iter().filter_map(|p| p.path.clone()).collect();
    let db = host::home().join("collection.db");
    let lib = if db.exists() { library_rows(&db, &mood_names, &paths)? } else { HashMap::new() };

    // the tempo each was played at
    let timed: Vec<usize> = (0..ps.len()).filter(|&i| ps[i].bpm.is_some() && {
        let (a, b) = ps[i].window(0.0);
        b - a >= MIN_MAIN
    }).collect();
    let jobs: Vec<(f64, f64, bool, bool)> = timed.iter().map(|&i| { let (a, b) = ps[i].window(0.0); (a, b, true, false) }).collect();
    let nt = timed.len();
    let got = measure(&st.mono44, &jobs, workers, &|n| format!("  tempo played: {n}/{nt} tracks"))?;
    for (&i, (b, _)) in timed.iter().zip(&got) {
        if let Some(b) = b {
            let b = *b as f64;
            if b.is_nan() {
                return Err(rt("a NaN BPM"));
            }
            let p = &mut ps[i];
            p.played_bpm = analysis::round_bpm(Some(analysis::fold_bpm(b, bpm_lo, bpm_hi)));
            p.speed = m::speed(p.played_bpm.map(|b| b as f64), p.bpm);
        }
    }
    for p in ps.iter_mut() {
        p.camelot = p.key.as_ref().and_then(|(k, sc)| m::camelot(k, sc));
        p.off_key = m::off_key(p.key.as_ref().map(|(a, b)| (a.as_str(), b.as_str())), p.speed.filter(|s| *s != 0.0)).map_err(rt)?;
        if let Some(r) = p.path.as_ref().and_then(|path| lib.get(path)) {
            p.own = Some(r.clone());
        }
    }
    sound_references(&mut ps)?;

    // _fit_keys
    let cells: Vec<(usize, i64)> = ps.iter().enumerate().flat_map(|(i, p)| LAGS.iter().map(move |&l| (i, l)).filter(move |_| p.key.is_some()))
        .filter(|&(i, l)| { let (a, b) = ps[i].window(l as f64); b - a >= MIN_MAIN }).collect();
    let mut last: Vec<(usize, usize)> = vec![];
    for (k, &(i, _)) in cells.iter().enumerate() {
        match last.iter_mut().find(|(t, _)| *t == i) { Some(e) => e.1 = k, None => last.push((i, k)) }
    }
    let lasts: Vec<usize> = last.iter().map(|e| e.1).collect();
    let (n_tracks, n_cells) = (lasts.len(), cells.len());
    let jobs: Vec<(f64, f64, bool, bool)> = cells.iter().map(|&(i, l)| { let (a, b) = ps[i].window(l as f64); (a, b, false, true) }).collect();
    let got = measure(&st.mono44, &jobs, workers, &|n| format!("  matching keys: {}/{n_tracks} tracks ({n}/{n_cells} stretches)",
                                                               lasts.iter().filter(|&&k| k < n).count()))?;
    let mut heard: Vec<((usize, i64), Option<String>)> = vec![];
    for (&cell, (_, v)) in cells.iter().zip(got) {
        match heard.iter_mut().find(|(c, _)| *c == cell) { Some(e) => e.1 = v, None => heard.push((cell, v)) }
    }
    let kl = m::pick_keylock(&ps.iter().map(|p| (p.camelot.clone(), p.off_key.clone())).collect::<Vec<_>>(), &heard);
    let lag = kl.lag;
    for (i, p) in ps.iter_mut().enumerate() {
        if let Some((_, v)) = heard.iter().find(|(c, _)| *c == (i, lag)) {
            p.heard = v.clone();
        }
    }
    let classes = a.style_classes();
    let hold = match (&acts, classes) { (Some(ac), Some(c)) if ac.rows > 0 => Some(Hold::new(c)), _ => None };

    // the per-track rows
    let mut tracks: Vec<Obj> = vec![];
    let mut kinput = vec![];
    for (n, p) in ps.iter().enumerate() {
        let (a, b) = p.window(lag as f64);
        let mut t: Obj = vec![
            ("n".into(), Json::Int(n as i64 + 1)), ("start".into(), s(m::fmt_time(p.rec_start).map_err(rt)?)),
            ("deck".into(), s(p.deck.clone())), ("artist".into(), opt_s(&p.artist)), ("title".into(), opt_s(&p.title)),
            ("judged_on".into(), s(format!("{}-{}", m::fmt_time(a).map_err(rt)?, m::fmt_time(b).map_err(rt)?))),
        ];
        let own = analysis::round_bpm(p.bpm);
        if let Some(o) = own.filter(|o| *o != 0) {
            t.push(("bpm".into(), Json::Int(o)));
        }
        if let Some(pb) = p.played_bpm.filter(|b| *b != 0) {
            t.push(("played_bpm".into(), Json::Int(pb)));
        }
        if let Some(sp) = p.speed.filter(|s| *s != 0.0) {
            t.push(("speed".into(), s(format!("{:+.0}%", (sp - 1.0) * 100.0))));
        }
        if let Some((k, sc)) = &p.key {
            t.push(("key".into(), s(format!("{k} {sc}"))));
            t.push(("camelot".into(), opt_s(&p.camelot)));
        }
        let mut chk = None;
        if let Some(h) = p.heard.as_ref().filter(|h| !h.is_empty()) {
            t.push(("heard_camelot".into(), s(h.clone())));
            let (expected, c) = m::key_check(kl.verdict, p.camelot.as_deref(), p.off_key.as_deref(), h).map_err(rt)?;
            if let Some(expected) = expected {
                t.push(("expected_camelot".into(), opt_s(&expected)));
            }
            t.push(("key_check".into(), s(c.clone())));
            chk = Some(c);
        }
        kinput.push((p.heard.clone().filter(|h| !h.is_empty()), chk));
        if let Some(o) = &p.own {
            if o.genre.truthy() {
                t.push(("library_genre".into(), o.genre.clone()));
            }
            if o.camelot.truthy() {
                t.push(("library_camelot".into(), o.camelot.clone()));
            }
        }
        if let Some(md) = st.mood_patches.as_ref().filter(|d| !d.is_empty()) && b - a >= MIN_MAIN {
            let hm = md.iter().map(|(k, patch)| Ok((k.clone(), Json::Float(patch_mean(patch, duration, a, b)?))))
                .collect::<Result<Obj, Error>>()?;
            t.push(("heard_mood".into(), Json::Object(hm)));
        }
        if let Some(o) = p.own.as_ref().filter(|o| !o.mood.is_empty()) {
            t.push(("own_mood".into(), Json::Object(o.mood.clone())));
        }
        if let Some(v) = &p.view {
            t.push(("view_bpm".into(), p.view_bpm.map_or(Json::Null, Json::Float)));
            if !v.mood.is_empty() {
                t.push(("view_mood".into(), Json::Object(v.mood.clone())));
            }
            if v.genre.truthy() {
                t.push(("view_genre".into(), v.genre.clone()));
            }
        }
        if let Some(path) = &p.path {
            t.push(("path".into(), s(path.clone())));
        }
        if let (Some(h), Some(acts)) = (&hold, &acts) && b - a >= MIN_MAIN {
            let heard = acts.mean(duration, a, b)?;
            let bpm = p.played_bpm.filter(|b| *b != 0).or(own.filter(|o| *o != 0)).map(|b| b as f64);
            let gs = analysis::dj_genre(&h.scores(heard.iter().map(|&v| v as f64))?, bpm, rules, 1);
            if let Some(x) = gs.first() {
                t.push(("genre_uncorrected".into(), s(x.genre.clone())));
            }
            let fixed = h.fixed(heard.clone(), p.native_acts.as_ref())?;
            let gs = analysis::dj_genre(&h.scores(fixed.iter().map(|&v| v as f64))?, bpm, rules, 1);
            if let Some(x) = gs.first() {
                t.push(("genre".into(), s(x.genre.clone())));
                t.push(("genre_basis".into(), s(basis(p.native_acts.is_some()))));
            }
            if let Some(va) = &p.view_acts {
                if va.len() != heard.len() || heard.len() != h.names.len() {
                    return Err(rt("view acts and the style names differ in length"));
                }
                let diff: Vec<f32> = heard.iter().zip(va).map(|(x, y)| x - y).collect();
                t.push(("mixing".into(), mixing_json(m::mixing_effect(&diff, &h.names, 3, 0.05))));
            }
        }
        tracks.push(t);
    }
    let ks = m::key_summary(&kinput, kl.verdict).map_err(rt)?;
    for (t, step) in tracks.iter_mut().zip(&ks.transitions) {
        if let Some(step) = step {
            t.push(("transition".into(), s(*step)));
        }
    }
    let keylock = Json::Object(vec![
        ("verdict".into(), s(kl.verdict)), ("matches_with_keylock_on".into(), Json::Int(kl.on)),
        ("matches_with_keylock_off".into(), Json::Int(kl.off)), ("blend_lag_seconds".into(), Json::Int(kl.lag)),
        ("matches_per_lag".into(), Json::Object(kl.per_lag.iter().map(|(l, n)| (l.to_string(), Json::Int(*n))).collect())),
        ("basis".into(), s(ks.basis)), ("summary".into(), s(ks.summary.clone())),
    ]);
    let transitions = Json::Object(ks.counts.iter().map(|(k, n)| (k.to_string(), Json::Int(*n as i64))).collect());
    // _overlap_share
    let cells_n = trunc(duration)? + 1;
    if cells_n <= 0 {
        return Err(rt("a negative duration"));
    }
    let mut grid = vec![0i8; cells_n as usize];
    for p in &ps {
        let (lo, hi) = slice(grid.len(), trunc(p.rec_start)?, trunc(p.rec_end)?);
        grid[lo..hi].iter_mut().for_each(|g| *g = g.wrapping_add(1));
    }
    let share = grid.iter().filter(|&&g| g >= 2).count() as f64 / grid.len() as f64;
    let report = Json::Object(vec![
        ("history".into(), s(tl.history.clone())), ("recording_start".into(), s(start_text)), ("keylock".into(), keylock),
        ("overlap_share".into(), Json::Float(analysis::np::py_round(share, 2))), ("key_model".into(), s("cnn")),
        ("tracks".into(), Json::List(tracks.into_iter().map(Json::Object).collect())), ("transitions".into(), transitions),
    ]);
    oset(r, "tracklist", report);
    if let (Some(acts), Some(h)) = (&acts, &hold) {
        rejudge(r, &ps, acts, h, rules, scores, duration, lag as f64)?;
    }
    Ok(())
}

/// genre_basis' dj_genre after _rejudge_genres; with no BPM played no "at None BPM" (docs/notes/bugs.md).
fn rejudged_basis(played_bpm: Option<i64>, gated: f64) -> String {
    let at = played_bpm.map_or(String::new(), |b| format!(" at {b} BPM"));
    format!("the mix as heard{at}, psy and juke held to 1.5x each track's own-tempo level ({:.0}% of the mix; the rest \
             has no scan)", gated * 100.0)
}

/// _rejudge_genres: with the tempo changed, the mix's genre judged at the tracks' own BPMs, psy and juke held.
#[allow(clippy::too_many_arguments)]
fn rejudge(r: &mut Obj, ps: &[P], acts: &Acts, h: &Hold, rules: &[analysis::Rule], scores: Option<&[(String, f64)]>,
           duration: f64, lag: f64) -> Result<(), Error> {
    let speeds: Vec<f64> = ps.iter().filter_map(|p| p.speed.filter(|s| *s != 0.0)).collect();
    if speeds.is_empty() || (g::median(&speeds) - 1.0).abs() <= SPEED_GENRE {
        return Ok(());
    }
    let (mut fixed, mut diffs, mut dw, mut weights, mut bv, mut bw, mut scanned) = (vec![], vec![], vec![], vec![], vec![], vec![], 0.0);
    for p in ps {
        let (a, b) = p.slot(lag);
        if b - a < MIN_MAIN {
            continue;
        }
        let span = b - a;
        let heard = acts.mean(duration, a, b)?;
        fixed.push(h.fixed(heard.clone(), p.native_acts.as_ref())?);
        weights.push(span);
        scanned += if p.native_acts.is_some() { span } else { 0.0 };
        if let Some(v) = p.played_bpm.filter(|b| *b != 0).map(|b| b as f64).or(p.bpm) {
            bv.push(v);
            bw.push(span);
        }
        if let Some(va) = &p.view_acts {
            if va.len() != heard.len() {
                return Err(rt("view acts differ in length"));
            }
            diffs.push(heard.iter().zip(va).map(|(x, y)| x - y).collect::<Vec<f32>>());
            dw.push(span);
        }
    }
    if fixed.is_empty() {
        return Ok(());
    }
    let played_bpm = if bv.is_empty() { None } else { analysis::round_bpm(Some(average(&bv, &bw))) };
    let pb = played_bpm.map(|b| b as f64);
    let uncorrected = match scores {
        Some(sc) => {
            if analysis::has_nan(sc) {
                return Err(rt("a NaN score"));
            }
            let gb = jg(oget(r, "genre_basis").unwrap_or(&Json::Null), "bpm").filter(|b| **b != Json::Null).and_then(num);
            genre_list(analysis::dj_genre(sc, gb, rules, 3))
        }
        None => oget(r, "dj_genre").cloned().unwrap_or(Json::Null),
    };
    let capped = h.scores(average_rows(&fixed, &weights).into_iter())?;
    let dj = analysis::dj_genre(&capped, pb, rules, 3);
    let gated = scanned / weights.iter().sum::<f64>();
    let mixing = if diffs.is_empty() { None } else {
        if diffs[0].len() != h.names.len() {
            return Err(rt("view acts and the style names differ in length"));
        }
        let rows: Vec<Vec<f32>> = diffs;
        Some(mixing_f64(&average_rows(&rows, &dw), &h.names, 5, 0.03))
    };
    // the timeline's segments: the tracks heard in each, and its genre judged as the track's
    let mut segs = vec![];
    if let Some(Json::List(tl)) = oget(r, "timeline") {
        for (si, seg) in tl.iter().enumerate() {
            let sget = |k: &str| match jg(seg, k) { Some(Json::Str(v)) => m::seconds(v).map_err(rt), _ => Err(rt(k.to_string())) };
            let (a, b) = (sget("start")?, sget("end")?);
            let mut here: Vec<(f64, &P)> = ps.iter().map(|p| {
                let (s0, s1) = p.slot(lag);
                (py_min(b, s1) - py_max(a, s0), p)
            }).filter(|(t, _)| *t > 0.0).collect();
            if here.is_empty() {
                continue;
            }
            here.sort_by(|x, y| y.0.partial_cmp(&x.0).unwrap());
            let names: Vec<Json> = here.iter().map(|(_, p)| match &p.title {
                Some(t) if !t.is_empty() => s(t.clone()),
                _ => s(stem(p.path.as_deref().unwrap_or(""))),
            }).collect();
            let main = here[0].1;
            let bpm = match jg(seg, "bpm").filter(|b| b.truthy()) {
                Some(b) => Some(num(b).ok_or_else(|| rt("segment bpm"))?),
                None => main.played_bpm.filter(|b| *b != 0).map(|b| b as f64),
            };
            let fx = h.fixed(acts.mean(duration, a, b)?, main.native_acts.as_ref())?;
            let gs = analysis::dj_genre(&h.scores(fx.iter().map(|&v| v as f64))?, bpm, rules, 1);
            let new = match (gs.first(), jg(seg, "dj_genre").filter(|c| **c != Json::Null)) {
                (Some(x), Some(Json::Str(c))) if *c == x.genre => None,
                (Some(x), _) => Some(x.genre.clone()),
                (None, _) => None,
            };
            segs.push((si, names, new));
        }
    }
    // the writes
    oset(r, "dj_genre_uncorrected", uncorrected);
    oset(r, "dj_genre", genre_list(dj));
    // then the measured groove checks what the cap left
    headline(r, Some(&capped), pb, rules)?;
    let limited = match oget(r, "discogs_styles_adjusted").filter(|v| v.truthy()) {
        Some(v) => v.clone(),
        None => {
            if analysis::has_nan(&capped) {
                return Err(rt("a NaN score"));
            }
            styles_list(analysis::top_styles(&capped, 5, 0.05))
        }
    };
    oset(r, "discogs_styles_limited", limited);
    let mut gb = match oget(r, "genre_basis") { Some(Json::Object(o)) => o.clone(), _ => vec![] };
    oset(&mut gb, "dj_genre", s(rejudged_basis(played_bpm, gated)));
    oset(r, "genre_basis", Json::Object(gb));
    if let Some(mx) = mixing {
        oset(r, "mixing", mixing_json(mx));
    }
    if let Some(Json::List(tl)) = r.iter_mut().find(|(k, _)| k == "timeline").map(|(_, v)| v) {
        for (si, names, new) in segs {
            let Json::Object(seg) = &mut tl[si] else { continue };
            oset(seg, "tracks", Json::List(names));
            if let Some(gn) = new {
                let old = oget(seg, "dj_genre").cloned().unwrap_or(Json::Null);
                oset(seg, "dj_genre_uncorrected", old);
                oset(seg, "dj_genre", s(gn));
            }
        }
    }
    Ok(())
}

// ---- standalone.find ------------------------------------------------------------------------------------------------

struct FindHooks<'a> {
    say: &'a (dyn Fn(&str) + Sync),
    grids: Mutex<Option<HashMap<String, (f64, f64)>>>,
}

/// str(err) of an "Type: message" error.
fn message(e: &str) -> String {
    match e.split_once(": ") {
        Some((t, m)) if !t.contains(' ') => m.to_string(),
        _ => e.to_string(),
    }
}

impl sf::Hooks for FindHooks<'_> {
    type Error = String;
    fn load(&self, path: &str) -> Result<Vec<f32>, String> {
        crate::media::mono44(Path::new(path))
    }
    fn load_stems(&self, path: &str) -> Result<Option<Vec<Vec<f32>>>, String> {
        let f = super::grids::find_stem(path).map_err(|e| super::scanhost::err_text(&e))?;
        match f {
            None => Ok(None),
            Some(f) => audio::decode_stems(&f, 44100).map_err(|e| format!("RuntimeError: {e}")),
        }
    }
    fn split(&self, path: &str, t0: f64, t1: f64) -> Result<Vec<Vec<f32>>, String> {
        super::parts::separate(path, t0, t1)
    }
    fn grid(&self, path: &str) -> Result<Option<(f64, f64)>, String> {
        let mut g = self.grids.lock().unwrap();
        if g.is_none() {
            let read = super::cues::cue_grids(None).map(|v| v.into_iter().map(|(p, t)| (p, (t.bpm, t.grid_ms))).collect::<HashMap<_, _>>());
            *g = Some(match read {
                Ok(m) => m,
                Err(e) => {
                    let why = system_exit(&e).unwrap_or_else(|| message(&super::scanhost::err_text(&e)));
                    (self.say)(&format!("standalone pieces: no beat grids ({why}); bars won't sit on the downbeats"));
                    HashMap::new()
                }
            });
        }
        Ok(g.as_ref().unwrap().get(path).copied().filter(|&(bpm, _)| bpm != 0.0))
    }
    fn say(&self, msg: &str) -> Result<(), String> {
        (self.say)(msg);
        Ok(())
    }
    fn caught(&self, e: &String) -> Option<String> {
        (!e.starts_with("KeyboardInterrupt") && !e.starts_with("SystemExit")).then(|| message(e))
    }
    fn dup(&self, e: &String) -> String {
        e.clone()
    }
}

/// _standalone_steps: the standalone pieces into the result, with the chapters when anything was picked. A report
/// with under 2 tracks gives None (Python's .get on it crashed after the whole analysis, docs/notes/bugs.md).
fn standalone_steps(r: &mut Obj, mono44: &[f32], args: &Args, say: &(dyn Fn(&str) + Sync)) -> Result<(), Error> {
    if !(args.standalone && args.tracklist.is_some() && oget(r, "tracklist").is_some_and(Json::truthy)) {
        return Ok(());
    }
    let found = standalone(r, mono44, args, say)?;
    let picked = jg(&found, "picks").is_some_and(Json::truthy) || jg(&found, "shorts").is_some_and(Json::truthy)
        || jg(&found, "solo_picks").is_some_and(Json::truthy) || jg(&found, "solo_shorts").is_some_and(Json::truthy);
    oset(r, "standalone", found);
    if picked {
        let ts = chapters(r, 0.0)?;
        if let Some(Json::Object(o)) = r.iter_mut().find(|(k, _)| k == "standalone").map(|(_, v)| v) {
            o.push(("timestamps".into(), strs(&ts)));
        }
    }
    Ok(())
}

/// standalone.find(result, mono44, ...): None (Json null) for a report with under 2 tracks.
fn standalone(r: &Obj, mono44: &[f32], args: &Args, say: &(dyn Fn(&str) + Sync)) -> Result<Json, Error> {
    let report = oget(r, "tracklist").cloned().unwrap_or(Json::Null);
    match jg(&report, "tracks") {
        Some(Json::List(t)) if t.len() >= 2 => {}
        _ => return Ok(Json::Null),
    }
    let cpus = super::analyze::pool_workers();
    let o = sf::FindOpts { separate_missing: args.separate && super::parts::ensure_model(say), multi: args.multi, solo: args.solo, near_db: args.near_db,
                           near_db_json: Json::Float(args.near_db), min_bars: MIN_BARS, min_seconds: MIN_SECONDS,
                           readers: cpus, workers: cpus };
    let h = FindHooks { say, grids: Mutex::new(None) };
    match sf::find(&report, mono44, &h, &o) {
        Ok(Some(j)) => Ok(j),
        Ok(None) => Err(rt("standalone pieces: a mix too short for one band frame")),
        Err(sf::FindErr::Hook(e)) => Err(Error::Py(e)),
        Err(sf::FindErr::Rust(e)) => Err(rt(format!("standalone pieces: {e}"))),
        Err(sf::FindErr::Cancelled) => Err(rt("standalone pieces: cancelled")),
    }
}

// ---- after the analysis: chapters, describe_highlights, the summary -----------------------------------------------

fn tracks_of(r: &Obj) -> Result<Vec<m::Track>, Error> {
    let Some(rep) = oget(r, "tracklist").filter(|v| v.truthy()) else { return Ok(vec![]) };
    let Some(Json::List(ts)) = jg(rep, "tracks") else { return Ok(vec![]) };
    ts.iter().map(|t| {
        let st = |k: &str| match jg(t, k) { Some(Json::Str(v)) => Some(v.clone()), _ => None };
        Ok(m::Track { artist: st("artist"), title: st("title"), start: st("start").ok_or_else(|| rt("start"))?,
                      n: match jg(t, "n") { Some(Json::Int(n)) => Some(*n), _ => None } })
    }).collect()
}

/// tracklist.chapters(result, offset).
pub(super) fn chapters(r: &Obj, offset: f64) -> Result<Vec<String>, Error> {
    m::chapters(&tracks_of(r)?, offset).map_err(rt)
}

/// anchor(result): the first track's start, or first_sound_seconds (0.0 when missing).
fn anchor(r: &Obj, tracks: &[m::Track]) -> Result<f64, Error> {
    if let Some(t) = tracks.first() {
        return m::seconds(&t.start).map_err(rt);
    }
    Ok(oget(r, "first_sound_seconds").and_then(num).unwrap_or(0.0))
}

/// tracklist.describe_highlights(result, offset): video times and the tracks playing, in place.
pub(super) fn describe_highlights(r: &mut Obj, offset: Option<f64>) -> Result<(), Error> {
    let tracks = tracks_of(r)?;
    let lead = anchor(r, &tracks)?;
    let Some(Json::List(hs)) = r.iter_mut().find(|(k, _)| k == "highlights").map(|(_, v)| v) else { return Ok(()) };
    for h in hs.iter_mut() {
        let Json::Object(h) = h else { continue };
        let sec = |k: &str| match oget(h, k) { Some(Json::Str(v)) => m::seconds(v).map_err(rt), _ => Err(rt(k.to_string())) };
        let (a, b) = (sec("start")?, sec("end")?);
        if let Some(o) = offset {
            let v = format!("{}-{}", m::fmt_time(m::to_video(a, lead, o)).map_err(rt)?, m::fmt_time(m::to_video(b, lead, o)).map_err(rt)?);
            h.push(("video".into(), s(v)));
        }
        let heard = m::tracks_heard(&tracks, a, b).map_err(rt)?;
        if let Some((first, _)) = heard.first() {
            let first = first.clone();
            h.push(("track".into(), s(first)));
            h.push(("tracks".into(), Json::List(heard.into_iter().map(|(n, sec)| Json::Object(vec![
                ("name".into(), s(n)), ("seconds".into(), Json::Int(sec))])).collect())));
        }
    }
    Ok(())
}

fn st(j: &Json) -> Result<String, Error> {
    library::mixtools::py_str(j).map_err(rt)
}

fn f(j: &Json) -> Result<f64, Error> {
    match j {
        Json::Int(i) => Ok(*i as f64),
        Json::Float(x) => Ok(*x),
        _ => Err(rt("not a number")),
    }
}

fn pct(x: f64) -> String {
    format!("{:.0}%", x * 100.0)
}

fn rpad(t: &str, w: usize) -> String {
    let n = t.chars().count();
    if n >= w { t.to_owned() } else { format!("{t}{}", " ".repeat(w - n)) }
}

fn lpad(t: &str, w: usize) -> String {
    let n = t.chars().count();
    if n >= w { t.to_owned() } else { format!("{}{t}", " ".repeat(w - n)) }
}

/// format(x, ">w") of a str or int.
fn lfmt(j: &Json, w: usize) -> Result<String, Error> {
    match j {
        Json::Str(v) => Ok(lpad(v, w)),
        Json::Int(i) => Ok(lpad(&i.to_string(), w)),
        _ => Err(rt("not a str")),
    }
}

/// tracklist._cut.
fn cut(j: Option<&Json>, n: usize) -> Result<String, Error> {
    let text = match j.filter(|v| v.truthy()) {
        Some(Json::Str(v)) => v.clone(),
        Some(_) => return Err(rt("not a str")),
        None => String::new(),
    };
    Ok(if text.chars().count() <= n { text } else { format!("{}…", text.chars().take(n - 1).collect::<String>()) })
}

fn file_name(p: &str) -> String {
    library::mixtools::path_name(p)
}

fn genres(gs: Option<&Json>) -> Result<String, Error> {
    let mut out = vec![];
    if let Some(Json::List(v)) = gs.filter(|v| v.truthy()) {
        for x in v {
            match jg(x, "genre") {
                Some(Json::Str(g)) => out.push(g.clone()),
                _ => return Err(rt("genre")),
            }
        }
    }
    Ok(if out.is_empty() { "?".into() } else { out.join(" / ") })
}

fn top4(xs: Option<&Json>) -> Result<String, Error> {
    let mut out = vec![];
    if let Some(Json::List(v)) = xs.filter(|v| v.truthy()) {
        for x in v.iter().take(4) {
            out.push(format!("{} {:.2}", st(jg(x, "style").ok_or_else(|| rt("style"))?)?, f(jg(x, "score").ok_or_else(|| rt("score"))?)?));
        }
    }
    Ok(out.join(", "))
}

fn str_list(j: &Json) -> Result<Vec<String>, Error> {
    match j {
        Json::List(v) => v.iter().map(|x| match x { Json::Str(t) => Ok(t.clone()), _ => Err(rt("not a str")) }).collect(),
        _ => Err(rt("not a list")),
    }
}

fn need<'a>(j: &'a Json, k: &str) -> Result<&'a Json, Error> {
    jg(j, k).ok_or_else(|| Error::Py(format!("KeyError: '{k}'")))
}

/// tracklist._runs over the timeline's segments for one field.
fn runs(tl: &[Json], field: &str) -> Result<Vec<String>, Error> {
    let segs = tl.iter().map(|seg| {
        let v = match jg(seg, field) { Some(Json::Str(v)) => Some(v.clone()), Some(Json::Null) | None => None, _ => return Err(rt(field.to_string())) };
        let t = |k: &str| match jg(seg, k) { Some(Json::Str(v)) => Ok(v.clone()), _ => Err(rt(k.to_string())) };
        Ok((t("start")?, t("end")?, v))
    }).collect::<Result<Vec<_>, Error>>()?;
    Ok(m::runs(&segs))
}

/// tracklist.summary(result): the readable report of an analysed mix, for the terminal.
pub(super) fn summary(r: &Obj) -> Result<String, Error> {
    let get = |k: &str| oget(r, k);
    let truthy = |k: &str| oget(r, k).filter(|v| v.truthy());
    let file = match get("file") { Some(Json::Str(v)) => v.clone(), _ => return Err(rt("file")) };
    let mut lines = vec![format!("DJ mix: {} ({})", file_name(&file), st(get("duration").ok_or_else(|| rt("duration"))?)?), String::new()];
    if let Some(sk) = truthy("tracklist_skipped") {
        lines.push(format!("  No tracklist check: {}", st(sk)?));
        lines.push(String::new());
    }
    let raw = top4(get("discogs_styles"))?;
    if truthy("dj_genre_uncorrected").is_some() {
        lines.push(format!("  Genre      {}  (DJ genres, psy limited)", genres(get("dj_genre"))?));
        let limited = top4(get("discogs_styles_limited"))?;
        if !limited.is_empty() {
            lines.push(format!("  Styles     {limited}  (Discogs styles, psy limited)"));
        }
        lines.push(format!("  As heard   {}  (no limit: sped up, the models hear psy in most music)", genres(get("dj_genre_uncorrected"))?));
        if !raw.is_empty() {
            lines.push(format!("             {raw}"));
        }
    } else {
        lines.push(format!("  Genre      {}  (DJ genres)", genres(get("dj_genre"))?));
        if !raw.is_empty() {
            lines.push(format!("  Styles     {raw}  (Discogs styles)"));
        }
    }
    let tl: &[Json] = match get("timeline") { Some(Json::List(v)) => v, Some(_) => return Err(rt("timeline")), None => &[] };
    let bpms: Vec<&Json> = tl.iter().filter_map(|seg| jg(seg, "bpm").filter(|b| b.truthy())).collect();
    if !bpms.is_empty() {
        let vals = bpms.iter().map(|b| f(b)).collect::<Result<Vec<f64>, Error>>()?;
        if vals.iter().any(|v| v.is_nan()) {
            return Err(rt("a NaN BPM"));
        }
        let (mut lo, mut hi) = (0, 0);
        for (i, v) in vals.iter().enumerate() {
            if *v < vals[lo] { lo = i }
            if *v > vals[hi] { hi = i }
        }
        let med = g::median(&vals);
        let mut line = format!("  Tempo      {} BPM", trunc(med)?);
        if vals[hi] - vals[lo] > 1.0 {
            line += &format!(" (segments {}-{})", st(bpms[lo])?, st(bpms[hi])?);
        }
        lines.push(line);
    }
    if let Some(loud) = truthy("loudness") {
        lines.push(format!("  Loudness   {} LUFS, range {} LU", st(need(loud, "integrated_lufs")?)?, st(need(loud, "loudness_range_lu")?)?));
    }
    if let Some(Json::Object(md)) = get("mood") {
        let mut moods = md.iter().map(|(k, v)| Ok((k.clone(), f(v)?))).collect::<Result<Vec<(String, f64)>, Error>>()?;
        if moods.iter().any(|m| m.1.is_nan()) {
            return Err(rt("a NaN mood"));
        }
        moods.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        if !moods.is_empty() {
            let mut line = format!("  Mood       {}", moods.iter().take(3).map(|(m, v)| format!("{m} {v:.2}")).collect::<Vec<_>>().join(", "));
            if let Some(vs) = get("vocal_share") {
                line += &format!("; vocals in {}", pct(f(vs)?));
            }
            lines.push(line);
        }
    }
    if let Some(Json::Object(mx)) = truthy("mixing") {
        let parts = mx.iter().map(|(k, v)| Ok(format!("{k}: {}", str_list(v)?.join(", ")))).collect::<Result<Vec<_>, Error>>()?;
        lines.push(format!("  Mixing     {}  (vs the tracks alone at that tempo)", parts.join("; ")));
    }
    let report = truthy("tracklist");
    if let Some(report) = report {
        let k = need(report, "keylock")?;
        let tracks: &[Json] = match need(report, "tracks")? { Json::List(v) => v, _ => return Err(rt("tracks")) };
        let history = match need(report, "history")? { Json::Str(v) => v.clone(), _ => return Err(rt("history")) };
        lines.push(String::new());
        lines.push(format!("  Tracklist  {} tracks from {}", tracks.len(), file_name(&history)));
        lines.push(format!("             recording started {}; two or more decks playing {} of the time",
                           st(need(report, "recording_start")?)?, pct(f(need(report, "overlap_share")?)?)));
        let mut line = format!("  Key lock   {} ({} keys fit on, {} off); blends take ~{} s", st(need(k, "verdict")?)?,
                               st(need(k, "matches_with_keylock_on")?)?, st(need(k, "matches_with_keylock_off")?)?,
                               st(need(k, "blend_lag_seconds")?)?);
        if let Some(Json::Object(per)) = jg(k, "matches_per_lag").filter(|v| v.truthy()) {
            let parts = per.iter().map(|(l, n)| Ok(format!("{l} s {}", st(n)?))).collect::<Result<Vec<_>, Error>>()?;
            line += &format!(" (keys matching per lag: {})", parts.join(", "));
        }
        lines.push(line);
        lines.push(format!("  Keys       {}", st(need(k, "summary")?)?));
        if let Some(Json::Object(tr)) = jg(report, "transitions").filter(|v| v.truthy()) {
            let parts = tr.iter().map(|(k, n)| Ok(format!("{} {k}", st(n)?))).collect::<Result<Vec<_>, Error>>()?;
            lines.push(format!("  Changes    {}  (key to key as heard, on the Camelot wheel)", parts.join(", ")));
        }
        lines.push(String::new());
        lines.push(format!("  {}  {}  {} {}  {} {}  {} genre in the mix", lpad("#", 2), lpad("start", 7), rpad("track", 34),
                           lpad("bpm", 9), lpad("key", 3), lpad("heard", 5), rpad("library genre", 22)));
        let empty = s("");
        for t in tracks {
            let mut parts = vec![];
            for key in ["artist", "title"] {
                match jg(t, key).filter(|v| v.truthy()) {
                    Some(Json::Str(x)) => parts.push(x.clone()),
                    Some(_) => return Err(rt(key.to_string())),
                    None => {}
                }
            }
            let nm = parts.join(" - ");
            let bpm_of = || -> Result<String, Error> { jg(t, "bpm").map_or(Ok("?".into()), st) };
            let bpm = match jg(t, "played_bpm").filter(|v| v.truthy()) {
                Some(pb) => format!("{}>{}", bpm_of()?, st(pb)?),
                None => bpm_of()?,
            };
            let check = match jg(t, "key_check") { Some(Json::Str(c)) => c.clone(), Some(_) => return Err(rt("key_check")), None => String::new() };
            let sign = [("match", "✓"), ("neighbour", "~"), ("relative major/minor", "~")].iter()
                .find(|(c, _)| check.starts_with(c)).map_or(if check.is_empty() { " " } else { "✗" }, |(_, v)| v);
            let or_empty = |k: &str| jg(t, k).unwrap_or(&empty);
            lines.push(format!("  {}  {}  {} {}  {} {}{} {} {}", lfmt(need(t, "n")?, 2)?, lfmt(need(t, "start")?, 7)?,
                               rpad(&cut(Some(&s(nm)), 34)?, 34), lpad(&bpm, 9), lfmt(or_empty("camelot"), 3)?,
                               lfmt(or_empty("heard_camelot"), 5)?, sign, rpad(&cut(jg(t, "library_genre"), 22)?, 22),
                               st(or_empty("genre"))?));
        }
        lines.push("  key: ✓ match, ~ one step on the Camelot wheel, ✗ different (may be the other deck)".into());
    }
    if let Some(ch) = truthy("chapters") {
        lines.push(String::new());
        lines.push("  YouTube chapters (paste into the description; Intro = the video before the music)".into());
        for c in str_list(ch)? {
            lines.push(format!("    {c}"));
        }
    }
    if let Some(Json::List(hs)) = truthy("highlights") {
        let video = hs.iter().any(|h| jg(h, "video").is_some());
        let where_ = if video { "video" } else { "recording (add --offset for video)" };
        lines.push(String::new());
        lines.push(format!("  Clip suggestions ({where_} times; nudge to the nearest bar in your editor)"));
        for (i, h) in hs.iter().enumerate() {
            let span = match jg(h, "video").filter(|v| v.truthy()) {
                Some(v) => st(v)?,
                None => format!("{}-{}", st(need(h, "start")?)?, st(need(h, "end")?)?),
            };
            let rise = f(need(h, "rise_lu")?)?;
            let rise = if rise > 1.0 { format!(", rises {rise:+.1} LU") } else { String::new() };
            let best = match jg(h, "rank").filter(|v| v.truthy()) {
                Some(rk) if hs.len() > 1 => format!("  #{} best", st(rk)?),
                _ => String::new(),
            };
            let energy = match jg(h, "energy").filter(|e| **e != Json::Null) {
                Some(e) => format!(", energy {:.2}", f(e)?),
                None => String::new(),
            };
            let track = match jg(h, "track").filter(|v| v.truthy()) {
                Some(t) => format!("  ({})", st(t)?),
                None => String::new(),
            };
            lines.push(format!("    Clip {}: {span}{best}  {} LUFS{rise}{energy}{track}", i + 1, st(need(h, "lufs")?)?));
        }
    }
    if truthy("standalone").is_some() {
        let ch = chapters(r, 0.0)?;
        lines.extend(library::mixtools::summary_lines(&Json::Object(r.clone()), Some(&ch)).map_err(rt)?);
    }
    if !tl.is_empty() {
        lines.push(String::new());
        lines.push("  Timeline (genre)".into());
        lines.extend(runs(tl, "dj_genre")?.into_iter().map(|x| format!("    {x}")));
        if report.is_none() {
            lines.push(String::new());
            lines.push("  Timeline (key)".into());
            lines.extend(runs(tl, "camelot")?.into_iter().map(|x| format!("    {x}")));
            if truthy("tracklist_skipped").is_none() {
                lines.push(String::new());
                lines.push("  Add --tracklist to check this against Traktor's history of the session.".into());
            }
        }
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    //! tests/test_tracklist_clips_rs.py's chapters, describe_highlights and _runs over the saved result, and
    //! test_tracklist_check.py's check_odd_view_folder_no_title_no_bpm in its parts (docs/RUST-tests.md, 15-7e2):
    //! Python's answers written in. `check` itself measures real audio (the gates' `mix` group).
    use super::*;
    use store::pyjson::loads;

    fn obj(t: &str) -> Obj {
        match loads(t).unwrap() {
            Json::Object(o) => o,
            _ => panic!(),
        }
    }

    const RESULT: &str = r#"{"duration": "6:00", "first_sound_seconds": 2.0, "highlights": [{"start": "1:00", "end": "1:40"}],
        "tracklist": {"tracks": [{"n": 1, "artist": "A", "title": "One", "start": "0:30"}, {"n": 2, "title": "Two", "start": "0:35"},
                                 {"n": 3, "start": "1:20"}, {"n": 4, "artist": "D", "start": "3:00"}]}}"#;

    #[test]
    fn chapters_fold_short_plays() {
        assert_eq!(chapters(&obj(RESULT), 14.0).unwrap(), ["0:00 Intro", "0:14 A - One / Two", "1:04 ?", "2:44 D"]);
        assert!(chapters(&obj(r#"{"tracklist": null}"#), 0.0).unwrap().is_empty());
    }

    #[test]
    fn describe_highlights_as_python() {
        let mut r = obj(RESULT);
        describe_highlights(&mut r, Some(14.0)).unwrap();
        let Some(Json::List(hs)) = oget(&r, "highlights") else { panic!() };
        assert_eq!(hs[0], loads(r#"{"start": "1:00", "end": "1:40", "video": "0:44-1:24", "track": "Two",
                                   "tracks": [{"name": "Two", "seconds": 20}, {"name": "track 3", "seconds": 20}]}"#).unwrap());
    }

    /// test_clipdesc.py's tracks_heard_longest_first: a suggestion names the track heard longest in it.
    #[test]
    fn highlight_names_the_track_heard_longest() {
        let mut r = obj(r#"{"type": "dj_mix", "first_sound_seconds": 0.0, "highlights": [{"start": "1:00", "end": "1:40"}],
            "tracklist": {"tracks": [{"start": "0:00", "artist": "A", "title": "a"}, {"start": "1:05", "artist": "B", "title": "b"},
                                     {"start": "1:30", "title": "c"}]}}"#);
        describe_highlights(&mut r, None).unwrap();
        let Some(Json::List(hs)) = oget(&r, "highlights") else { panic!() };
        let Json::Object(h) = &hs[0] else { panic!() };
        assert_eq!(oget(h, "track"), Some(&Json::Str("B - b".into())));
        assert!(matches!(oget(h, "tracks"), Some(Json::List(t)) if t.len() == 3));
    }

    /// test_cli.py's one_track_mix_keeps_going: a tracklist with one track heard has no standalone pieces (None),
    /// and the analysis goes on.
    #[test]
    fn one_track_mix_keeps_going() {
        let mut r = obj(r#"{"tracklist": {"tracks": [{"n": 1, "start": "0:00", "artist": "A", "title": "T"}]}}"#);
        let args = Args { tracklist: Some(Tl { plays: vec![], history: "h.nml".into(), start: 0 }), highlights: 0, clip_seconds: 0.0,
                          clip_mood: 0.0, standalone: true, separate: false, multi: true, solo: true, near_db: 12.0 };
        standalone_steps(&mut r, &vec![0f32; 44100], &args, &|_| {}).unwrap();
        assert_eq!(oget(&r, "standalone"), Some(&Json::Null));
    }

    #[test]
    fn runs_merge_neighbours() {
        let segs = loads(r#"[{"start": "0:00", "end": "2:00", "g": "Trance"}, {"start": "2:00", "end": "4:00", "g": "Trance"},
                             {"start": "4:00", "end": "6:00"}]"#).unwrap();
        let Json::List(segs) = segs else { panic!() };
        assert_eq!(runs(&segs, "g").unwrap(), ["0:00-4:00 Trance"]);
    }

    /// tests/test_groove_rust.py's nan_score_does_not_panic: a groove with a NaN BPM (Rust's sort panicked on the
    /// NaN scores it once made) gives Python's headline: every fit 0, "tempo nan BPM", the scores still finite.
    #[test]
    fn nan_groove_bpm_headline_as_python() {
        let rules = crate::native::rules_of(include_str!("../../../resources/dj_genres.json")).unwrap();
        let mut r = obj(r#"{"groove": {"bpm": NaN, "gallop": 0.24, "hat_16ths": 0.3, "hat_offbeat": 2.2, "bass_swell": 1.3,
            "chord_change": 0.2, "minor_share": 0.7, "rumble": 0.12, "melodic_ratio": 0.6, "psy_windows": 0.12,
            "long_breakdown_share": 0.3}}"#);
        let scores: Vec<(String, f64)> = [("Psy-Trance", 0.56), ("Techno", 0.2), ("Hard Trance", 0.15), ("House", 0.05)]
            .iter().map(|(s, v)| (format!("Electronic---{s}"), *v)).collect();
        headline(&mut r, Some(&scores), None, &rules).unwrap();
        let want = obj(r#"{"groove_label": {"category": "Psytrance", "descriptor": "Psytrance", "secondary": []}, "groove_why": ["Psytrance: 16th hats at 30% of the offbeat hat; tempo nan BPM vs 136-150; 16th-note bass gallop 0.24 (psy needs about 0.5+)", "Psy-Trance demoted 0.56 -> 0.08: tempo nan BPM vs 136-150; 16th-note bass gallop 0.24 (psy needs about 0.5+); 16th hats at 30% of the offbeat hat", "Techno demoted 0.20 -> 0.03: tempo nan BPM vs 125-142; melodic share 0.60", "Hard Trance demoted 0.15 -> 0.02: tempo nan BPM vs 140-155; offbeat bass swell 1.30x; offbeat open hat 2.2x"], "discogs_styles_adjusted": [{"style": "Psy-Trance", "parent_genre": "Electronic", "score": 0.084}, {"style": "House", "parent_genre": "Electronic", "score": 0.05}], "dj_genre": [{"genre": "Psytrance", "score": 0.05, "note": "BPM outside usual range"}, {"genre": "Hi-Tech", "score": 0.05, "note": "BPM outside usual range"}, {"genre": "Darkpsy", "score": 0.05, "note": "BPM outside usual range"}]}"#);
        for (k, v) in &want {
            assert_eq!(oget(&r, k), Some(v), "{k}");
        }
        let Some(Json::Object(gr)) = oget(&r, "groove") else { panic!() };
        assert_eq!(oget(gr, "fits"), Some(&loads(r#"{"Psytrance": 0.0, "Goa Trance": 0.0, "Darkpsy": 0.0, "Hi-Tech": 0.0, "Tech Trance": 0.0, "Uplifting Trance": 0.0, "Progressive Trance": 0.0, "Hard Trance": 0.0, "Melodic Techno": 0.0, "Hard Techno": 0.0, "Techno": 0.0}"#).unwrap()));
        // a NaN among the scores themselves is refused with a message (Python's NaN order isn't reproduced)
        let nan: Vec<(String, f64)> = vec![("Electronic---Trance".into(), f64::NAN)];
        assert!(headline(&mut obj(r#"{"groove": {"bpm": 140.0, "gallop": 0.24, "hat_16ths": 0.3, "hat_offbeat": 2.2, "bass_swell": 1.3,
            "chord_change": 0.2, "minor_share": 0.7, "rumble": 0.12, "melodic_ratio": 0.6}}"#), Some(&nan), None, &rules).is_err());
    }

    /// A play with no title and no path is named "" in the timeline (Python's Path(None) crashed), a rejudged mix
    /// with no BPM doesn't say "at None BPM", and the summary counts the tracks from the history file.
    #[test]
    fn check_odd_view_folder_no_title_no_bpm() {
        assert_eq!(stem(""), "");
        assert_eq!(stem("/m/a.b.mp3"), "a.b");
        let none = rejudged_basis(None, 0.5);
        assert!(none.starts_with("the mix as heard, psy and juke held") && !none.contains("None"), "{none}");
        assert!(rejudged_basis(Some(145), 0.5).starts_with("the mix as heard at 145 BPM, psy"));
        let r = obj(r#"{"file": "/x/mix.wav", "duration": "16:40", "timeline": [{"start": "0:00", "end": "16:40", "dj_genre": "House", "tracks": [""]}],
            "tracklist": {"history": "/h/history.nml", "recording_start": "2026-11-03 21:00:00", "overlap_share": 0.1,
                          "keylock": {"verdict": "on", "matches_with_keylock_on": 1, "matches_with_keylock_off": 0,
                                      "blend_lag_seconds": 150, "summary": "s"},
                          "tracks": [{"n": 1, "start": "0:00", "artist": "A", "title": "First", "bpm": 126, "played_bpm": 145},
                                     {"n": 2, "start": "1:40", "bpm": null}]}}"#);
        let text = summary(&r).unwrap();
        assert!(text.contains("Tracklist  2 tracks from history.nml"), "{text}");
    }
}
