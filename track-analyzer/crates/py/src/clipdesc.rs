//! clipdesc.py in Rust (docs/RUST.md stage 12b-7): `clip_files`, `decode` (the same ffmpeg argv), `Recording.match`
//! (float64 running sums as numpy's sequential cumsum, the FFT through realfft), `_rise`, `own_sound`, `describe`,
//! `save` and `main`'s lines. ffmpeg is found by Python's `_ffmpeg` (its SystemExit); each clip's own analysis is
//! Python's `analyze_file` (analyze_core on the core build). TypeError is raised only before anything is printed or
//! run: Python then does it all.

use crate::clips::{exit, join, oserr, run, say, te};
use crate::glue::py_to_json;
use library::mixes::{self as m, fmt_time, round_to};
use library::mixtools::{self as t, np_mean};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyDict;
use std::path::Path;
use store::pyjson::{self, Json};

use library::clipcore::{self as cc, Recording, MATCH_SR};

fn get<'a>(o: &'a Json, k: &str) -> Option<&'a Json> {
    match o {
        Json::Object(kv) => kv.iter().find(|(a, _)| a == k).map(|(_, v)| v),
        _ => None,
    }
}

fn set(o: &mut Json, k: &str, v: Json) {
    if let Json::Object(kv) = o {
        match kv.iter_mut().find(|(a, _)| a == k) {
            Some(slot) => slot.1 = v,
            None => kv.push((k.into(), v)),
        }
    }
}

fn obj(kv: Vec<(&str, Json)>) -> Json {
    Json::Object(kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn opt_f(x: Option<f64>) -> Json {
    x.map(Json::Float).unwrap_or(Json::Null)
}

/// clip_files on paths Python has already expanded (`str(Path(item).expanduser())`).
fn clip_files(items: &[String]) -> PyResult<Vec<String>> {
    cc::clip_files(items).map_err(|f| match f {
        cc::Fail::Exit(m) => exit(m),
        cc::Fail::Other(m) => te(m),
    })
}

/// decode: the audio of a file as float32 at `sr`, interleaved when `channels` > 1.
fn decode(py: Python<'_>, path: &str, name: &str, sr: usize, channels: usize, start: Option<f64>, length: Option<f64>)
          -> PyResult<Vec<f32>> {
    let ffmpeg: String = py.import("dj_track_analyzer.clipdesc")?.getattr("_ffmpeg")?.call0()?.extract()?;
    let argv = cc::decode_argv(&ffmpeg, path, sr, channels, start, length);
    let done = run(py, &argv)?;
    // a sound ffmpeg can't read: main's SystemExit (SoundError in Python; docs/notes/bugs.md)
    cc::decode_result(name, done.code, &done.stdout, &done.stderr, channels).map_err(|m| exit(format!("clips describe: {m}")))
}

/// per_second(loudness(y, 48000)[0]) on interleaved stereo at 48 kHz (the binding's ValueError on no sound).
fn loud_seconds(y: &[f32]) -> PyResult<Vec<f64>> {
    if y.is_empty() {
        return Err(PyValueError::new_err("expected a non-empty (n, 2) float32 array"));
    }
    let l: Vec<f32> = y.iter().step_by(2).copied().collect();
    let r: Vec<f32> = y.iter().skip(1).step_by(2).copied().collect();
    let x = dsp::loudness::ebur128(&l, &r, 48000.0, dsp::loudness::Contract::FmaBx, true);
    t::per_second(&x.short_term.iter().map(|&v| v as f64).collect::<Vec<_>>(), 0.1).map_err(te)
}

/// _rise: the clip's first 8 s against the 20 s before it (LU).
fn rise(py: Python<'_>, recording: &str, name: &str, at: f64) -> PyResult<Option<f64>> {
    if at < 20.0 {
        return Ok(None);
    }
    let sec = loud_seconds(&decode(py, recording, name, 48000, 2, Some(at - 20.0), Some(31.0))?)?;
    if sec.len() < 28 {
        return Ok(None);
    }
    Ok(Some(round_to(np_mean(&sec[20..28]) - np_mean(&sec[..20]), 1)))
}

/// own_sound: the clip's own LUFS, length, energy, genre, moods and BPM; the models on its sound as a WAV.
fn own_sound(py: Python<'_>, path: &str, name: &str, stem: &str) -> PyResult<(Vec<(String, Json)>, f64)> {
    let y = decode(py, path, name, 48000, 2, None, None)?;
    let sec = loud_seconds(&y)?;
    let length = round_to((y.len() / 2) as f64 / 48000.0, 1);
    let mut out: Vec<(String, Json)> = vec![
        ("lufs".into(), if sec.is_empty() { Json::Null } else { Json::Float(round_to(np_mean(&sec), 1)) }),
        ("length".into(), Json::Float(length)),
    ];
    let tmp: String = py.import("tempfile")?.getattr("mkdtemp")?.call0()?.extract()?;
    let wav = join(&tmp, &format!("{stem}.wav"));
    let res = (|| -> PyResult<Json> {
        let ffmpeg: String = py.import("dj_track_analyzer.clipdesc")?.getattr("_ffmpeg")?.call0()?.extract()?;
        let argv: Vec<String> = vec![ffmpeg, "-v".into(), "error".into(), "-i".into(), path.into(), "-map".into(),
                                     "0:a:0".into(), "-c:a".into(), "pcm_s16le".into(), wav.clone()];
        let done = run(py, &argv)?;
        if done.code != Some(0) {
            let cpe = py.import("subprocess")?.getattr("CalledProcessError")?;
            let v = cpe.call1((done.code.unwrap_or(-1), argv, pyo3::types::PyBytes::new(py, &done.stdout),
                               pyo3::types::PyBytes::new(py, &done.stderr)))?;
            return Err(PyErr::from_value(v));
        }
        let kw = PyDict::new(py);
        kw.set_item("timeline", false)?;
        let res = py.import("dj_track_analyzer.analysis")?.getattr("analyze_file")?.call((wav.as_str(),), Some(&kw))?;
        let res = res.cast_into::<PyDict>().map_err(te)?;
        // only what's used: the whole result can hold values Json doesn't
        let pick = PyDict::new(py);
        for k in ["mood", "dj_genre", "bpm", "styles_error"] {
            if let Some(v) = res.get_item(k)? {
                pick.set_item(k, v)?;
            }
        }
        py_to_json(pick.as_any()).map_err(te)
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    let res = res?;
    let truthy = |k: &str| get(&res, k).filter(|v| v.truthy());
    let moods: Vec<(String, Json)> = match truthy("mood") {
        Some(Json::Object(kv)) => kv.clone(),
        Some(_) => return Err(te("mood")),
        None => vec![],
    };
    let mood = |k: &str| moods.iter().find(|(a, _)| a == k).map(|(_, v)| v);
    if let (Some(p), Some(a)) = (mood("party"), mood("aggressive")) {
        let f = |v: &Json| match v {
            Json::Float(x) => Ok(*x),
            Json::Int(i) => Ok(*i as f64),
            _ => Err(te("mood")),
        };
        out.push(("energy".into(), Json::Float(round_to((f(p)? + f(a)?) / 2.0, 2))));
    }
    let genre = match truthy("dj_genre") {
        Some(Json::List(gs)) => gs.iter().map(|g| get(g, "genre").cloned().ok_or_else(|| te("genre"))).collect::<PyResult<_>>()?,
        Some(_) => return Err(te("dj_genre")),
        None => vec![],
    };
    out.push(("genre".into(), Json::List(genre)));
    let key = |v: &Json| -> PyResult<f64> {
        match v {
            Json::Float(x) => Ok(*x),
            Json::Int(i) => Ok(*i as f64),
            _ => Err(te("mood")),
        }
    };
    // sorted(key=-v): stable, the highest first
    let keys = moods.iter().map(|(_, v)| key(v)).collect::<PyResult<Vec<_>>>()?;
    let mut idx: Vec<usize> = (0..moods.len()).collect();
    idx.sort_by(|&a, &b| (-keys[a]).partial_cmp(&-keys[b]).unwrap_or(std::cmp::Ordering::Equal));
    let sorted: Vec<(String, Json)> = idx.iter().map(|&i| moods[i].clone()).collect();
    out.push(("moods".into(), Json::Object(sorted)));
    if let Some(b) = truthy("bpm") {
        out.push(("bpm".into(), b.clone()));
    }
    if let Some(e) = truthy("styles_error") {
        out.push(("error".into(), e.clone()));
    }
    Ok((out, length))
}

/// `str(Path(x))` and `Path(x).name`, as pathlib gives them.
fn pypath(py: Python<'_>, x: &str) -> PyResult<(String, String)> {
    let p = py.import("pathlib")?.getattr("Path")?.call1((x,))?;
    Ok((p.str()?.extract()?, p.getattr("name")?.extract()?))
}

fn tracks(result: &Json) -> PyResult<Vec<m::Track>> {
    let tl = match get(result, "tracklist") {
        Some(v) if v.truthy() => v,
        _ => return Ok(vec![]),
    };
    let Json::Object(_) = tl else { return Err(te("tracklist")) };
    let Some(ts) = get(tl, "tracks") else { return Ok(vec![]) };
    let Json::List(ts) = ts else { return Err(te("tracks")) };
    let s = |t: &Json, k: &str| -> PyResult<Option<String>> {
        match get(t, k) {
            None | Some(Json::Null) => Ok(None),
            Some(Json::Str(x)) => Ok(Some(x.clone())),
            _ => Err(te(k.to_string())),
        }
    };
    ts.iter().map(|t| {
        let Json::Object(_) = t else { return Err(te("track")) };
        Ok(m::Track { artist: s(t, "artist")?, title: s(t, "title")?, start: s(t, "start")?.ok_or_else(|| te("start"))?,
                      n: match get(t, "n") { None => None, Some(Json::Int(i)) => Some(*i), Some(_) => return Err(te("n")) } })
    }).collect()
}

/// describe up to the clips: (report without clips filled, the recording, lead, tracks), all checked before any run.
struct Ctx {
    recording: String,
    rec_name: String,
    offset: Option<f64>,
    lead: f64,
    tracks: Vec<m::Track>,
}

fn prepare(py: Python<'_>, analysis: &str, analysis_name: &str, recording: Option<String>, offset: Option<f64>)
           -> PyResult<Ctx> {
    let raw = std::fs::read(analysis).map_err(|e| oserr(py, &e, analysis, None))?;
    let s = std::str::from_utf8(&raw).map_err(te)?;
    let result = pyjson::loads(&crate::clips::text(s.as_bytes())).map_err(te)?;
    let Json::Object(_) = result else { return Err(te("not a dict")) };
    if !matches!(get(&result, "type"), Some(Json::Str(t)) if t == "dj_mix") {
        return Err(exit(format!("{analysis_name} isn't a mix's analysis")));
    }
    let given = match recording {
        Some(r) => r,
        None => match get(&result, "file") {
            Some(Json::Str(f)) if !f.is_empty() => f.clone(),
            None | Some(Json::Null) | Some(Json::Str(_)) => String::new(),
            Some(_) => return Err(te("file")),
        },
    };
    let (rec, rec_name) = pypath(py, &given)?;
    if !Path::new(&rec).is_file() {
        return Err(exit(format!("No recording at {rec} (give it with --recording)")));
    }
    let d = crate::glue::json_to_py(py, &result)?.cast_into::<PyDict>().map_err(te)?;
    let offset = match offset {
        Some(o) => Some(o),
        None => crate::mixtools::mixtools_video_offset(py, d.clone())?,
    };
    let lead = crate::mixes::f64_of(&crate::mixes::lead(py, &d)?)?;
    Ok(Ctx { recording: rec, rec_name, offset, lead, tracks: tracks(&result)? })
}

/// clipdesc.main after the analysis check, clip_files, the offset and --at (all Python's, each Rust's own).
#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (analysis, analysis_name, clips, recording, offset, at, save, json))]
fn clipdesc_main(py: Python<'_>, analysis: String, analysis_name: String, clips: Vec<(String, String, String)>,
                 recording: Option<String>, offset: Option<f64>, at: Vec<(i64, f64)>, save: bool, json: bool)
                 -> PyResult<()> {
    let cx = prepare(py, &analysis, &analysis_name, recording, offset)?;
    // from here on a TypeError (from analyze_file, say) is the run's own error, not a reason for Python to start over
    let started = |e: PyErr| {
        if e.is_instance_of::<pyo3::exceptions::PyTypeError>(py) {
            let _ = e.value(py).setattr("rust_started", true);
        }
        e
    };
    let report = describe(py, &analysis, &cx, &clips, &at).map_err(started)?;
    if save {
        save_report(py, &analysis, &report).map_err(started)?;
    }
    if json {
        return say(py, &pyjson::dumps_indent(&report, false), false);
    }
    let where_ = if cx.offset.is_some() { "video" } else { "mix (add --offset for video)" };
    say(py, &format!("Your clips ({where_} times)"), false)?;
    let Some(Json::List(cs)) = get(&report, "clips") else { unreachable!() };
    for c in cs {
        say(py, &format!("  {}", t::line(c, true).map_err(te)?.replace('\n', "\n  ")), false)?;
    }
    Ok(())
}

fn describe(py: Python<'_>, analysis: &str, cx: &Ctx, clips: &[(String, String, String)], at: &[(i64, f64)])
            -> PyResult<Json> {
    say(py, &format!("reading the sound of {}", cx.rec_name), true)?;
    let mut rec = Recording::new(&decode(py, &cx.recording, &cx.rec_name, MATCH_SR, 1, None, None)?);
    let mut out = vec![];
    for (i, (path, name, stem)) in clips.iter().enumerate() {
        let n = i as i64 + 1;
        say(py, &format!("clip {n}: {name}"), true)?;
        let (own, length) = own_sound(py, path, name, stem)?;
        let mut kv: Vec<(String, Json)> = vec![("n".into(), Json::Int(n)), ("file".into(), Json::Str(name.clone()))];
        kv.extend(own);
        let mut c = Json::Object(kv);
        let mut start: Option<f64> = None;
        if let Some(&(_, v)) = at.iter().rev().find(|(k, _)| *k == n) {
            let s = match cx.offset { Some(o) => v - o + cx.lead, None => v };
            set(&mut c, "start_s", Json::Float(s));
            set(&mut c, "placed", Json::Str("by hand".into()));
            start = Some(s);
        } else {
            let mm = rec.find(&decode(py, path, name, MATCH_SR, 1, None, None)?);
            set(&mut c, "match", obj(vec![("score", Json::Float(mm.score)), ("next", Json::Float(mm.next))]));
            let mj = obj(vec![("at", opt_f(mm.at)), ("score", Json::Float(mm.score)), ("next", Json::Float(mm.next))]);
            if t::confident(&mj).map_err(te)? {
                set(&mut c, "start_s", opt_f(mm.at));
                set(&mut c, "placed", Json::Str("by sound".into()));
                start = mm.at;
            }
        }
        if let Some(s) = start {
            set(&mut c, "start", Json::Str(fmt_time(s).map_err(te)?));
            set(&mut c, "end", Json::Str(fmt_time(s + length).map_err(te)?));
            if let Some(o) = cx.offset {
                let v = format!("{}-{}", fmt_time(m::to_video(s, cx.lead, o)).map_err(te)?,
                                fmt_time(m::to_video(s + length, cx.lead, o)).map_err(te)?);
                set(&mut c, "video", Json::Str(v));
            }
            set(&mut c, "rise_lu", opt_f(rise(py, &cx.recording, &cx.rec_name, s)?));
            let heard = m::tracks_heard(&cx.tracks, s, s + length).map_err(te)?;
            if let Some(first) = heard.first() {
                set(&mut c, "track", Json::Str(first.0.clone()));
                let hs = heard.iter().map(|(nm, sec)| obj(vec![("name", Json::Str(nm.clone())), ("seconds", Json::Int(*sec))]));
                set(&mut c, "tracks", Json::List(hs.collect()));
            }
            set(&mut c, "start_s", Json::Float(round_to(s, 2)));
        }
        out.push(c);
    }
    Ok(obj(vec![("analysis", Json::Str(analysis.into())), ("recording", Json::Str(cx.recording.clone())),
                ("offset", opt_f(cx.offset)), ("clips", Json::List(out))]))
}

/// save: the report in the analysis' JSON ("described_clips"), written to a .tmp and moved over it.
fn save_report(py: Python<'_>, analysis: &str, report: &Json) -> PyResult<()> {
    let raw = std::fs::read(analysis).map_err(|e| oserr(py, &e, analysis, None))?;
    let s = std::str::from_utf8(&raw).map_err(|_| PyValueError::new_err("the analysis isn't UTF-8 any more"))?;
    let mut data = pyjson::loads(&crate::clips::text(s.as_bytes())).map_err(|e| PyValueError::new_err(e))?;
    let Json::Object(kv) = report else { unreachable!() };
    let mut dc: Vec<(String, Json)> = kv.iter().filter(|(k, _)| k != "analysis").cloned().collect();
    let Some(Json::List(cs)) = get(report, "clips") else { unreachable!() };
    let lines = cs.iter().map(|c| t::line(c, false).map(Json::Str)).collect::<Result<Vec<_>, _>>().map_err(te)?;
    dc.push(("lines".into(), Json::List(lines)));
    if !matches!(data, Json::Object(_)) {
        return Err(pyo3::exceptions::PyTypeError::new_err("'list' object does not support item assignment"));
    }
    set(&mut data, "described_clips", Json::Object(dc));
    let tmp = format!("{analysis}.tmp");
    let mut text = pyjson::dumps_indent(&data, false);
    if cfg!(windows) {
        text = text.replace('\n', "\r\n"); // write_text's newline translation
    }
    std::fs::write(&tmp, text).map_err(|e| oserr(py, &e, &tmp, None))?;
    std::fs::rename(&tmp, analysis).map_err(|e| oserr(py, &e, &tmp, Some(analysis)))?;
    Ok(())
}

#[pyfunction]
fn clipdesc_clip_files(items: Vec<String>) -> PyResult<Vec<String>> {
    clip_files(&items)
}

/// Recording.match on float32 sound at MATCH_SR (for tests): (at, score, next).
#[pyfunction]
fn clipdesc_match(recording: Vec<f32>, clip: Vec<f32>) -> (Option<f64>, f64, f64) {
    let r = Recording::new(&recording).find(&clip);
    (r.at, r.score, r.next)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(clipdesc_main, m)?)?;
    m.add_function(wrap_pyfunction!(clipdesc_clip_files, m)?)?;
    m.add_function(wrap_pyfunction!(clipdesc_match, m)?)?;
    Ok(())
}
