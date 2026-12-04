//! `clips` and `clips describe` in the binary (docs/RUST.md stage 14-3d): clips.main and clipdesc.main with no Python.
//! ffmpeg and ffprobe run with Python's argv (library::clipcore); the pure parts are mixtools.rs'; a clip's own genre
//! and moods come from the binary's analyze_file (`tf` feature: without it `clips describe` is handed to Python).
//! A hand-off happens only before anything is printed or run. An error Python would leave uncaught (an OSError, an
//! exception from a clip's analysis) ends with its traceback's last line, as `analyze` does.

#![cfg_attr(not(feature = "tf"), allow(dead_code))]

use super::{bad_value, Done, R};
use crate::argparse::{py_repr, Namespace};
use crate::{get, host, py_path, text, truthy};
use library::clipcore::{self as cc, join, PREVIEW_BITRATE, PREVIEW_HEIGHT};
use library::mixes::fmt_time;
use library::mixtools as t;
use library::traktor::Error;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use store::pyjson::{self, Json};

/// How a run stops: a SystemExit, a stored value Python raises on, or an exception
/// Python wouldn't catch (its traceback's last line).
enum Stop {
    Exit(String),
    /// a stored value Python raises on: its message (fail::bad_value's, at the line that found it)
    Bad(String),
    Uncaught(String),
}

/// A case argparse keeps out: fail::internal's message.
#[track_caller]
fn internal_stop() -> Stop {
    match super::internal::<()>() {
        Err(Error::Unsupported(m)) => Stop::Bad(m),
        _ => unreachable!(),
    }
}

#[track_caller]
fn hand() -> Stop {
    match bad_value::<()>() {
        Err(Error::Unsupported(m)) => Stop::Bad(m),
        _ => unreachable!(),
    }
}

type S<T> = Result<T, Stop>;

fn exit<T>(m: impl Into<String>) -> S<T> {
    Err(Stop::Exit(m.into()))
}

fn finish(r: S<()>) -> R {
    match r {
        Ok(()) => Ok(Done::Code(ExitCode::SUCCESS)),
        Err(Stop::Exit(m)) => Err(Error::Py(format!("SystemExit: {m}"))),
        Err(Stop::Bad(m)) => Err(Error::Unsupported(m)),
        Err(Stop::Uncaught(line)) => {
            host::log(&line);
            Ok(Done::Code(ExitCode::from(1)))
        }
    }
}

/// A pure part's error: a SystemExit it words, else something Python reads otherwise (a hand-off where nothing has
/// run yet, else uncaught).
fn pure(e: String) -> Stop {
    match e.strip_prefix("SystemExit: ") {
        Some(m) => Stop::Exit(m.into()),
        None => Stop::Uncaught(format!("TypeError: {e}")),
    }
}

/// os.strerror(errno).
pub(super) fn strerror(no: i32) -> String {
    unsafe { std::ffi::CStr::from_ptr(libc::strerror(no)) }.to_string_lossy().into_owned()
}

/// str(OSError(...)) as open/rename/unlink raise it: "[Errno 2] No such file or directory: 'p'" (-> 'q').
pub(crate) fn os_text(e: &std::io::Error, path: &str, path2: Option<&str>) -> String {
    match e.raw_os_error() {
        Some(no) => {
            let mut s = format!("[Errno {no}] {}: {}", strerror(no), py_repr(path));
            if let Some(p2) = path2 {
                s += &format!(" -> {}", py_repr(p2));
            }
            s
        }
        None => e.to_string(),
    }
}

/// The traceback's last line of an OSError: its subclass by errno, as Python picks it.
fn os_err(e: &std::io::Error, path: &str, path2: Option<&str>) -> Stop {
    let cls = match e.raw_os_error() {
        Some(libc::ENOENT) => "FileNotFoundError",
        Some(libc::EACCES) | Some(libc::EPERM) => "PermissionError",
        Some(libc::EEXIST) => "FileExistsError",
        Some(libc::EISDIR) => "IsADirectoryError",
        Some(libc::ENOTDIR) => "NotADirectoryError",
        _ => "OSError",
    };
    Stop::Uncaught(format!("{cls}: {}", os_text(e, path, path2)))
}

struct Ran {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// subprocess.run(argv, capture_output=True), stdin inherited.
fn run(argv: &[String]) -> S<Ran> {
    match Command::new(&argv[0]).args(&argv[1..]).stdin(Stdio::inherit()).stdout(Stdio::piped()).stderr(Stdio::piped()).output() {
        Ok(o) => Ok(Ran { code: o.status.code(), stdout: o.stdout, stderr: o.stderr }),
        Err(e) => Err(os_err(&e, &argv[0], None)),
    }
}

fn jget<'a>(o: &'a Json, k: &str) -> Option<&'a Json> {
    match o {
        Json::Object(kv) => kv.iter().rev().find(|(a, _)| a == k).map(|(_, v)| v),
        _ => None,
    }
}

fn jset(o: &mut Json, k: &str, v: Json) {
    if let Json::Object(kv) = o {
        match kv.iter_mut().find(|(a, _)| a == k) {
            Some(slot) => slot.1 = v,
            None => kv.push((k.into(), v)),
        }
    }
}

fn num(o: &Json, k: &str) -> f64 {
    match jget(o, k) {
        Some(Json::Float(x)) => *x,
        Some(Json::Int(i)) => *i as f64,
        _ => f64::NAN,
    }
}

fn obj(kv: Vec<(&str, Json)>) -> Json {
    Json::Object(kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn opt_f(x: Option<f64>) -> Json {
    x.map(Json::Float).unwrap_or(Json::Null)
}

fn ft(x: f64) -> S<String> {
    fmt_time(x).map_err(pure)
}

/// Path(p).name, .stem and .parent (as str) of a path already in pathlib's form (this system's).
fn name_of(p: &str) -> &str {
    library::write::path_name(p)
}

fn stem_of(p: &str) -> &str {
    let n = name_of(p);
    let s = cc::suffix(n);
    &n[..n.len() - s.len()]
}

fn parent_of(p: &str) -> String {
    if library::pathpy::WIN {
        return library::pathpy::parent(p, true).unwrap_or_else(|_| ".".into());
    }
    match p.rfind('/') {
        None => ".".into(),
        Some(0) => "/".into(),
        Some(i) if p.starts_with("//") && i == 1 => "//".into(),
        Some(i) => p[..i].into(),
    }
}

/// A file's JSON as Python's json.loads(read_text()) holds it, or None where Python reads it otherwise.
fn read_json(path: &str) -> Result<Option<Json>, std::io::Error> {
    let raw = std::fs::read(path)?;
    let Ok(s) = std::str::from_utf8(&raw) else { return Ok(None) };
    Ok(pyjson::loads(&cc::text(s.as_bytes())).ok())
}

/// json.loads(path.read_text()): the value, or the ValueError's text as Python words it (bytes that aren't UTF-8,
/// JSON that doesn't parse).
fn read_json_why(path: &str) -> Result<Result<Json, String>, std::io::Error> {
    let raw = std::fs::read(path)?;
    if let Some(e) = library::py::utf8_error(&raw) {
        return Ok(Err(e));
    }
    let s = cc::text(&raw);
    Ok(pyjson::loads(&s).map_err(|e| crate::web::json_error(&s, &e)))
}

// ---- clips --------------------------------------------------------------------------------------------------------

/// clips.main.
pub(super) fn clips(ns: &Namespace) -> R {
    finish(clips_main(ns))
}

struct Cut {
    ffmpeg: String,
    video: String,
    encoder: Option<Vec<String>>,
}

impl Cut {
    /// clips._cut: [start, end) of the video to dest; with measure, the movement of the same decode.
    #[allow(clippy::too_many_arguments)]
    fn cut(&mut self, start: f64, end: f64, dest: &str, name: &str, height: i64, bitrate: &str, audio: &str,
           measure: bool) -> S<Option<f64>> {
        if self.encoder.is_none() {
            let out = run(&[self.ffmpeg.clone(), "-hide_banner".into(), "-encoders".into()])?;
            self.encoder = Some(cc::encoder_args(&cc::text(&out.stdout)));
        }
        let cmd = cc::cut_argv(&self.ffmpeg, &self.video, self.encoder.as_ref().unwrap(), start, end, dest, height,
                               bitrate, audio, measure);
        let done = run(&cmd)?;
        if done.code != Some(0) {
            if let Err(e) = std::fs::remove_file(dest) && e.kind() != std::io::ErrorKind::NotFound {
                return Err(os_err(&e, dest, None));
            }
            let err = String::from_utf8_lossy(&done.stderr);
            return exit(format!("ffmpeg failed on {name}:\n{}", library::py::strip(&err)));
        }
        Ok(measure.then(|| cc::movement(&done.stdout)))
    }
}

/// clips.suggestions: the clip suggestions in video time, numbered as in the summary (Hand: a file Python reads
/// otherwise).
fn suggestions(analysis: &str, name: &str) -> S<Vec<Json>> {
    let result = match read_json_why(analysis) {
        Ok(Ok(r)) => r,
        Ok(Err(why)) => return exit(format!("Couldn't read the analysis {analysis}: {why}")),
        Err(e) => return exit(format!("Couldn't read the analysis {analysis}: {}", os_text(&e, analysis, None))),
    };
    let malformed = || Stop::Exit(format!("{analysis} has clip suggestions this version can't read: run analyze again"));
    let hl = match &result {
        Json::Object(_) => match jget(&result, "highlights") {
            Some(h) if h.truthy() => match h {
                Json::List(v) => v.clone(),
                _ => return Err(malformed()),
            },
            _ => vec![],
        },
        _ => vec![],
    };
    if hl.is_empty() {
        return exit(format!("{analysis} has no clip suggestions: run analyze with --highlights 5 --offset M:SS"));
    }
    if hl.iter().any(|h| !matches!(h, Json::Object(_))) {
        return Err(malformed());
    }
    if !hl.iter().all(|h| jget(h, "video").is_some()) {
        return exit(format!("{analysis} has clip times for the recording, not the video: run analyze with --offset"));
    }
    // the items read before the note is printed: a hand-off after it would say it twice
    let mut out = vec![];
    let mut bad: Option<Stop> = None;
    for (i, h) in hl.iter().enumerate() {
        let Some(Json::Str(v)) = jget(h, "video") else { bad = Some(malformed()); break };
        let parts: Vec<&str> = v.split('-').collect();
        let [a, b] = parts[..] else { bad = Some(malformed()); break };
        let sec = |x: &str| match library::mixes::seconds(x) {
            Ok(s) => Ok(s),
            Err(e) if e.starts_with("ValueError") => Err(malformed()),
            Err(_) => Err(hand()),
        };
        let (a, b) = match (sec(a), sec(b)) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(e), _) | (_, Err(e)) => { bad = Some(e); break }
        };
        out.push(Json::Object(vec![
            ("n".into(), Json::Int(i as i64 + 1)),
            ("start".into(), Json::Float(a)),
            ("end".into(), Json::Float(b)),
            ("rank".into(), jget(h, "rank").cloned().unwrap_or(Json::Null)),
            ("track".into(), jget(h, "track").cloned().unwrap_or(Json::Null)),
        ]));
    }
    if let Some(Stop::Bad(m)) = &bad {
        return Err(Stop::Bad(m.clone()));
    }
    if !hl.iter().all(|h| jget(h, "rank").is_some()) {
        host::log(&format!("Note: {name} is from an older analyze without ranked suggestions; run analyze again \
                            with --highlights 5 for five ranked ideas"));
    }
    match bad {
        Some(e) => Err(e),
        None => Ok(out),
    }
}

fn check_fits(clips: &[Json], length: f64) -> S<()> {
    match t::check_fits(&Json::List(clips.to_vec()), length).map_err(pure)? {
        Some(m) => exit(m),
        None => Ok(()),
    }
}

fn clips_main(ns: &Namespace) -> S<()> {
    let dirs = cc::tool_dirs(&host::home());
    let (Some(ffmpeg), Some(ffprobe)) = (cc::find_tool("ffmpeg", &dirs), cc::find_tool("ffprobe", &dirs)) else {
        return exit(format!("clips needs ffmpeg: {}", cc::install_hint("ffmpeg")));
    };
    let video = py_path(text(ns, "video"));
    let analysis = py_path(text(ns, "analysis"));
    if !Path::new(&video).is_file() {
        return exit(format!("No video at {video}"));
    }
    let tmp = if Path::new("/tmp").is_dir() { "/tmp".to_string() } else {
        let d = std::env::temp_dir().to_string_lossy().into_owned();
        py_path(&d)
    };
    let previews = match get(ns, "previews") {
        Json::Str(p) if !p.is_empty() => py_path(p),
        Json::Null | Json::Str(_) => join(&tmp, "clip-previews"),
        _ => return Err(hand()),
    };
    let out = match get(ns, "out") {
        Json::Str(o) if !o.is_empty() => py_path(o),
        Json::Null | Json::Str(_) => parent_of(&video),
        _ => return Err(hand()),
    };
    let pick: Option<Vec<String>> = match get(ns, "pick") {
        Json::Null => None,
        Json::List(l) => Some(l.iter().map(|x| match x { Json::Str(s) => Ok(s.clone()), _ => Err(hand()) }).collect::<S<_>>()?),
        _ => return Err(hand()),
    };
    let height = match get(ns, "height") { Json::Int(h) => *h, _ => return Err(internal_stop()) };
    let bitrate = text(ns, "bitrate").to_string();
    let (force, dry_run) = (truthy(ns, "force"), truthy(ns, "dry_run"));

    let mut clips = suggestions(&analysis, name_of(&analysis))?;
    let probed = run(&cc::duration_argv(&ffprobe, &video))?;
    let length = match cc::duration_of(&probed.stdout) {
        Some(x) => x,
        None => {
            let err = cc::text(&probed.stderr);
            let err = library::py::strip(&err);
            return exit(format!("Couldn't read {video} with ffprobe: {}", if err.is_empty() { "no duration" } else { err }));
        }
    };
    let mut cx = Cut { ffmpeg, video: video.clone(), encoder: None };
    let Some(pick) = pick.filter(|p| !p.is_empty()) else {
        let folder = join(&previews, stem_of(&analysis));
        check_fits(&clips, length)?;
        println!("Previews ({PREVIEW_HEIGHT}p) in {folder}");
        if dry_run {
            for c in &clips {
                println!("  clip-{}: {}", num(c, "n"), t::label(c).map_err(pure)?);
            }
            println!("(dry run: nothing written)");
            return Ok(());
        }
        std::fs::create_dir_all(&folder).map_err(|e| os_err(&e, &folder, None))?;
        let entries = std::fs::read_dir(&folder).map_err(|e| os_err(&e, &folder, None))?;
        for old in entries {
            let old = old.map_err(|e| os_err(&e, &folder, None))?;
            let name = old.file_name().to_string_lossy().into_owned();
            let p = join(&folder, &name);
            if cc::preview_name(&name) && !Path::new(&p).is_dir() {
                std::fs::remove_file(&p).map_err(|e| os_err(&e, &p, None))?; // earlier previews of this analysis
            }
        }
        let mut files = vec![];
        for c in clips.iter_mut() {
            let (start, end) = (num(c, "start"), num(c, "end"));
            let end = if length < end { length } else { end };
            jset(c, "end", Json::Float(end));
            let n = num(c, "n") as i64;
            host::log(&format!("  cutting clip-{n} {}", ft(start)?));
            let name = format!(".clip-{n}.mp4");
            let file = join(&folder, &name);
            let mv = cx.cut(start, end, &file, &name, PREVIEW_HEIGHT, PREVIEW_BITRATE, "160k", true)?;
            jset(c, "movement", Json::Float(mv.unwrap_or(0.0)));
            files.push(file);
        }
        let ranks = t::rank_with_movement(&Json::List(clips.clone())).map_err(pure)?;
        println!("  {:<26} {:<13} {:>5} {:>12} {:>7}  track", "file", "video", "audio", "movement", "overall");
        let mut order: Vec<usize> = (0..clips.len()).collect();
        order.sort_by_key(|&k| ranks[k].1);
        for k in order {
            let (c, (move_rank, overall)) = (&clips[k], ranks[k]);
            let (start, end) = (num(c, "start"), num(c, "end"));
            let name = format!("#{overall} clip-{} {}.mp4", num(c, "n") as i64, t::stamp(start).map_err(pure)?);
            let dest = join(&folder, &name);
            std::fs::rename(&files[k], &dest).map_err(|e| os_err(&e, &files[k], Some(&dest)))?;
            let span = format!("{}-{}", ft(start)?, ft(end)?);
            let shown = |k: &str| -> S<Option<String>> {
                jget(c, k).filter(|r| r.truthy()).map(|r| t::py_str(r).map_err(pure)).transpose()
            };
            let rank = shown("rank")?.unwrap_or_else(|| "-".into());
            let track = shown("track")?.unwrap_or_default();
            println!("  {name:<26} {span:<13} {:>5} {:>6} (#{move_rank}) {:>7}  {track}", format!("#{rank}"),
                     t::fmt_f(num(c, "movement"), 2, false), format!("#{overall}"));
        }
        println!("Watch them, then: clips … --pick N [N] (clip numbers, or own ranges like 7:35-8:15)");
        return Ok(());
    };
    let folder = out;
    let list = Json::List(clips.clone());
    let mut picks = vec![];
    for item in &pick {
        match t::parse_pick(item, &list) {
            Ok(Ok(i)) => picks.push(clips[i].clone()),
            Ok(Err((a, b))) => picks.push(obj(vec![("n", Json::Null), ("start", Json::Float(a)), ("end", Json::Float(b)),
                                                   ("rank", Json::Null), ("track", Json::Null)])),
            Err(e) if e.contains("no such suggestion") => {
                return exit(format!("--pick {item}: there are suggestions 1-{}", clips.len()));
            }
            Err(e) if e.contains("not a range") => {
                return exit(format!("--pick takes suggestion numbers (1 4) or ranges (7:35-8:15), not {}", py_repr(item)));
            }
            Err(e) if e.contains("end must come after") => {
                return exit(format!("--pick {item}: the end must come after the start"));
            }
            Err(e) => return Err(pure(e)),
        }
    }
    let video_stem = stem_of(&video);
    let mut todo = vec![];
    for c in &picks {
        let tag = match jget(c, "n") {
            Some(n) if n.truthy() => format!("{}", num(c, "n") as i64),
            _ => format!("{}-{}", t::stamp(num(c, "start")).map_err(pure)?, t::stamp(num(c, "end")).map_err(pure)?),
        };
        let name = format!("{video_stem}-clip-{tag}.mp4");
        todo.push((c.clone(), join(&folder, &name), name));
    }
    let mut seen = std::collections::HashSet::new();
    if !todo.iter().all(|(_, d, _)| seen.insert(d.clone())) {
        return exit("--pick names the same clip twice");
    }
    println!("Clips ({height}p, {bitrate}) in {folder}");
    check_fits(&picks, length)?;
    let clash: Vec<&str> = todo.iter().filter(|(_, d, _)| Path::new(d).exists()).map(|(_, _, n)| n.as_str()).collect();
    if !clash.is_empty() && !force {
        return exit(format!("Already there (--force to replace): {}", clash.join(", ")));
    }
    for (c, dest, name) in &todo {
        let end = num(c, "end");
        let end = if length < end { length } else { end };
        let mut shown = c.clone();
        jset(&mut shown, "end", Json::Float(end));
        println!("  {name}: {}", t::label(&shown).map_err(pure)?);
        if !dry_run {
            std::fs::create_dir_all(&folder).map_err(|e| os_err(&e, &folder, None))?;
            cx.cut(num(c, "start"), end, dest, name, height, &bitrate, "320k", false)?;
        }
    }
    if dry_run {
        println!("(dry run: nothing written)");
    }
    Ok(())
}

// ---- clips describe -----------------------------------------------------------------------------------------------

/// clipdesc.main.
#[cfg(feature = "tf")]
pub(super) fn describe(ns: &Namespace) -> R {
    finish(describe_main(ns))
}

/// The sound of a file through ffmpeg (clipdesc.decode); a sound it can't read stops the run with a message.
fn decode(ffmpeg: &str, path: &str, name: &str, sr: usize, channels: usize, start: Option<f64>, length: Option<f64>) -> S<Vec<f32>> {
    let done = run(&cc::decode_argv(ffmpeg, path, sr, channels, start, length))?;
    cc::decode_result(name, done.code, &done.stdout, &done.stderr, channels).map_err(|m| Stop::Exit(format!("clips describe: {m}"))) // SoundError: main says it
}

/// per_second(loudness(y, 48000)[0]) on interleaved stereo at 48 kHz.
fn loud_seconds(y: &[f32]) -> S<Vec<f64>> {
    if y.is_empty() {
        return Err(Stop::Uncaught("ValueError: expected a non-empty (n, 2) float32 array".into()));
    }
    let l: Vec<f32> = y.iter().step_by(2).copied().collect();
    let r: Vec<f32> = y.iter().skip(1).step_by(2).copied().collect();
    let x = dsp::loudness::ebur128(&l, &r, 48000.0, dsp::loudness::Contract::FmaBx, true);
    t::per_second(&x.short_term.iter().map(|&v| v as f64).collect::<Vec<_>>(), 0.1).map_err(pure)
}

/// The tracklist's tracks (clipdesc reads only start, artist, title and n).
fn tracks(result: &Json) -> S<Vec<library::mixes::Track>> {
    let tl = match jget(result, "tracklist") {
        Some(v) if v.truthy() => v,
        _ => return Ok(vec![]),
    };
    let Json::Object(_) = tl else { return Err(hand()) };
    let Some(ts) = jget(tl, "tracks") else { return Ok(vec![]) };
    let Json::List(ts) = ts else { return Err(hand()) };
    let s = |t: &Json, k: &str| -> S<Option<String>> {
        match jget(t, k) {
            None | Some(Json::Null) => Ok(None),
            Some(Json::Str(x)) => Ok(Some(x.clone())),
            _ => Err(hand()),
        }
    };
    ts.iter().map(|t| {
        let Json::Object(_) = t else { return Err(hand()) };
        Ok(library::mixes::Track { artist: s(t, "artist")?, title: s(t, "title")?, start: s(t, "start")?.ok_or_else(|| hand())?,
                                   n: match jget(t, "n") { None => None, Some(Json::Int(i)) => Some(*i), Some(_) => return Err(hand()) } })
    }).collect()
}

/// tracklist.anchor: the first track's start, or first_sound_seconds (0.0 when missing).
fn lead(result: &Json, tracks: &[library::mixes::Track]) -> S<f64> {
    if let Some(t) = tracks.first() {
        return library::mixes::seconds(&t.start).map_err(|_| hand());
    }
    match jget(result, "first_sound_seconds") {
        None => Ok(0.0),
        Some(Json::Float(x)) => Ok(*x),
        Some(Json::Int(i)) => Ok(*i as f64),
        Some(_) => Err(hand()),
    }
}

/// clipdesc.video_offset: the --offset worked back from a clip suggestion's video time.
fn video_offset(result: &Json, lead: f64) -> S<Option<f64>> {
    let Some(hs) = jget(result, "highlights") else { return Ok(None) };
    let Json::List(hs) = hs else { return Err(hand()) };
    for h in hs {
        let Json::Object(_) = h else { return Err(hand()) };
        if let Some(v) = jget(h, "video").filter(|v| v.truthy()) {
            let Json::Str(v) = v else { return Err(hand()) };
            let v = library::mixes::seconds(v.split('-').next().unwrap()).map_err(|_| hand())?;
            if v > 0.0 {
                let Some(Json::Str(s)) = jget(h, "start") else { return Err(hand()) };
                return Ok(Some(v - (library::mixes::seconds(s).map_err(|_| hand())? - lead)));
            }
        }
    }
    Ok(None)
}

#[cfg(feature = "tf")]
struct Ctx {
    ffmpeg: String,
    recording: String,
    rec_name: String,
    offset: Option<f64>,
    lead: f64,
    tracks: Vec<library::mixes::Track>,
}

#[cfg(feature = "tf")]
fn describe_main(ns: &Namespace) -> S<()> {
    let analysis = py_path(text(ns, "analysis"));
    if !Path::new(&analysis).is_file() {
        return exit(format!("No analysis at {analysis}"));
    }
    let Json::List(files) = get(ns, "files") else { return Err(internal_stop()) };
    let items = files.iter().map(|f| match f { Json::Str(s) => Ok(py_path(s)), _ => Err(hand()) }).collect::<S<Vec<_>>>()?;
    let clips = cc::clip_files(&items).map_err(|f| match f {
        cc::Fail::Exit(m) => Stop::Exit(m),
        cc::Fail::Other(_) => hand(),
    })?;
    let recording = match get(ns, "recording") {
        Json::Null => None,
        Json::Str(r) => Some(py_path(r)),
        _ => return Err(hand()),
    };
    let plain = |s: &str| s.chars().all(|c| (' '..='~').contains(&c) && c != '\'' && c != '\\'); // reprs we word as Python
    let offset = match get(ns, "offset") {
        Json::Null => None,
        Json::Str(o) => match library::mixes::parse_offset(Some(o)) {
            Ok(v) => Some(v),
            Err(e) if e == "SystemExit" && plain(o) => return exit(format!("--offset takes seconds (14) or m:ss (0:14), not '{o}'")),
            Err(_) => return Err(hand()),
        },
        _ => return Err(hand()),
    };
    let at_items: Vec<String> = match get(ns, "at") {
        Json::Null => vec![],
        Json::List(l) => l.iter().map(|x| match x { Json::Str(s) => Ok(s.clone()), _ => Err(hand()) }).collect::<S<_>>()?,
        _ => return Err(hand()),
    };
    let at = match t::parse_at(&at_items) {
        Ok(v) => v,
        Err(e) if e == "SystemExit: --at" => {
            // the first item that isn't CLIP=TIME
            let bad = at_items.iter().find(|i| t::parse_at(std::slice::from_ref(*i)).is_err_and(|e| e == "SystemExit: --at"));
            match bad {
                Some(b) if plain(b) => return exit(format!("--at wants CLIP=TIME, e.g. 2=41:20, not '{b}'")),
                _ => return Err(hand()),
            }
        }
        Err(e) if e == "SystemExit" => {
            // a TIME float() can't read: parse_offset's own message, on that part
            let bad = at_items.iter().find(|i| t::parse_at(std::slice::from_ref(*i)).is_err());
            let b = bad.and_then(|b| b.split_once('=')).map(|(_, b)| library::py::strip(b).to_string());
            match b {
                Some(b) if plain(&b) => return exit(format!("--offset takes seconds (14) or m:ss (0:14), not '{b}'")),
                _ => return Err(hand()),
            }
        }
        Err(_) => return Err(hand()),
    };
    let dirs = cc::tool_dirs(&host::home());
    // prepare: the analysis read, its type and recording checked (before ffmpeg is looked for, as Python does)
    let result = match read_json(&analysis) {
        Ok(Some(r @ Json::Object(_))) => r,
        Ok(_) => return Err(hand()),
        Err(e) => return Err(os_err(&e, &analysis, None)),
    };
    if !matches!(jget(&result, "type"), Some(Json::Str(t)) if t == "dj_mix") {
        return exit(format!("{} isn't a mix's analysis", name_of(&analysis)));
    }
    let given = match recording {
        Some(r) => r,
        None => match jget(&result, "file") {
            Some(Json::Str(f)) if !f.is_empty() => crate::pure_path(f),
            None | Some(Json::Null) | Some(Json::Str(_)) => ".".into(),
            Some(_) => return Err(hand()),
        },
    };
    if !Path::new(&given).is_file() {
        return exit(format!("No recording at {given} (give it with --recording)"));
    }
    let tracks = tracks(&result)?;
    let lead = lead(&result, &tracks)?;
    let offset = match offset {
        Some(o) => Some(o),
        None => video_offset(&result, lead)?,
    };
    let Some(ffmpeg) = cc::find_tool("ffmpeg", &dirs) else {
        host::log(&format!("reading the sound of {}", name_of(&given))); // said before decode looks for ffmpeg
        return exit(format!("clips describe needs ffmpeg: {}", cc::install_hint("ffmpeg")));
    };
    let cx = Ctx { ffmpeg, rec_name: name_of(&given).to_string(), recording: given, offset, lead, tracks };
    let report = describe_clips(&analysis, &cx, &clips, &at)?;
    if truthy(ns, "save") {
        save_report(&analysis, &report)?;
    }
    if truthy(ns, "json") {
        println!("{}", pyjson::dumps_indent(&report, false));
        return Ok(());
    }
    let where_ = if cx.offset.is_some() { "video" } else { "mix (add --offset for video)" };
    println!("Your clips ({where_} times)");
    let Some(Json::List(cs)) = jget(&report, "clips") else { unreachable!() };
    for c in cs {
        println!("  {}", t::line(c, true).map_err(pure)?.replace('\n', "\n  "));
    }
    Ok(())
}

/// _rise: the clip's first 8 s against the 20 s before it (LU).
#[cfg(feature = "tf")]
fn rise(cx: &Ctx, at: f64) -> S<Option<f64>> {
    if at < 20.0 {
        return Ok(None);
    }
    let sec = loud_seconds(&decode(&cx.ffmpeg, &cx.recording, &cx.rec_name, 48000, 2, Some(at - 20.0), Some(31.0))?)?;
    if sec.len() < 28 {
        return Ok(None);
    }
    Ok(Some(library::mixes::round_to(t::np_mean(&sec[20..28]) - t::np_mean(&sec[..20]), 1)))
}

/// A folder of its own under the system's temp folder (tempfile.TemporaryDirectory), removed when dropped.
#[cfg(feature = "tf")]
struct TempDir(std::path::PathBuf);

#[cfg(feature = "tf")]
impl TempDir {
    fn new() -> std::io::Result<TempDir> {
        let base = std::env::temp_dir();
        for k in 0..100u32 {
            let p = base.join(format!("tmp{}{}", std::process::id(), k));
            match std::fs::create_dir(&p) {
                Ok(()) => return Ok(TempDir(p)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists))
    }
}

#[cfg(feature = "tf")]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// own_sound: the clip's own LUFS, length, energy, genre, moods and BPM; the models on its sound as a WAV.
#[cfg(feature = "tf")]
fn own_sound(a: &mut Option<super::analyze::Analyzer>, cx: &Ctx, path: &str, name: &str) -> S<(Vec<(String, Json)>, f64)> {
    let y = decode(&cx.ffmpeg, path, name, 48000, 2, None, None)?;
    let sec = loud_seconds(&y)?;
    let length = library::mixes::round_to((y.len() / 2) as f64 / 48000.0, 1);
    let mut out: Vec<(String, Json)> = vec![
        ("lufs".into(), if sec.is_empty() { Json::Null } else { Json::Float(library::mixes::round_to(t::np_mean(&sec), 1)) }),
        ("length".into(), Json::Float(length)),
    ];
    let tmp = TempDir::new().map_err(|e| os_err(&e, &std::env::temp_dir().to_string_lossy(), None))?;
    let wav = join(&tmp.0.to_string_lossy(), &format!("{}.wav", stem_of(path)));
    let argv: Vec<String> = vec![cx.ffmpeg.clone(), "-v".into(), "error".into(), "-i".into(), path.into(), "-map".into(),
                                 "0:a:0".into(), "-c:a".into(), "pcm_s16le".into(), wav.clone()];
    let done = run(&argv)?;
    if let Some(c) = done.code.filter(|c| *c != 0) {
        let list = argv.iter().map(|s| py_repr(s)).collect::<Vec<_>>().join(", ");
        return Err(Stop::Uncaught(format!("subprocess.CalledProcessError: Command '[{list}]' returned non-zero exit status {c}.")));
    }
    if a.is_none() {
        *a = Some(super::analyze::Analyzer::new().map_err(|e| Stop::Uncaught(format!("{e:?}")))?);
    }
    let res = match a.as_ref().unwrap().analyze(&wav, None, false, None, false) {
        Ok(Ok(super::analyze::Analysed::Done(r))) => r,
        Ok(Ok(super::analyze::Analysed::Mix(_))) => return Err(Stop::Uncaught("RuntimeError: a clip as long as a mix".into())),
        Ok(Err(super::analyze::Raised(t, m))) => return Err(Stop::Uncaught(format!("{t}: {m}"))),
        Err(Error::Py(m)) => return Err(Stop::Uncaught(m)),
        Err(e) => return Err(Stop::Uncaught(format!("{e:?}"))),
    };
    drop(tmp);
    let truthy = |k: &str| jget(&res, k).filter(|v| v.truthy());
    let f = |v: &Json| match v {
        Json::Float(x) => Ok(*x),
        Json::Int(i) => Ok(*i as f64),
        _ => Err(Stop::Uncaught("TypeError: mood".into())),
    };
    let moods: Vec<(String, Json)> = match truthy("mood") {
        Some(Json::Object(kv)) => kv.clone(),
        Some(_) => return Err(Stop::Uncaught("TypeError: mood".into())),
        None => vec![],
    };
    let mood = |k: &str| moods.iter().find(|(a, _)| a == k).map(|(_, v)| v);
    if let (Some(p), Some(q)) = (mood("party"), mood("aggressive")) {
        out.push(("energy".into(), Json::Float(library::mixes::round_to((f(p)? + f(q)?) / 2.0, 2))));
    }
    let genre = match truthy("dj_genre") {
        Some(Json::List(gs)) => gs.iter().map(|g| jget(g, "genre").cloned().ok_or(Stop::Uncaught("KeyError: 'genre'".into()))).collect::<S<_>>()?,
        Some(_) => return Err(Stop::Uncaught("TypeError: dj_genre".into())),
        None => vec![],
    };
    out.push(("genre".into(), Json::List(genre)));
    // sorted(key=-v): stable, the highest first
    let keys = moods.iter().map(|(_, v)| f(v)).collect::<S<Vec<_>>>()?;
    let mut idx: Vec<usize> = (0..moods.len()).collect();
    idx.sort_by(|&x, &y| (-keys[x]).partial_cmp(&-keys[y]).unwrap_or(std::cmp::Ordering::Equal));
    out.push(("moods".into(), Json::Object(idx.iter().map(|&i| moods[i].clone()).collect())));
    if let Some(b) = truthy("bpm") {
        out.push(("bpm".into(), b.clone()));
    }
    if let Some(e) = truthy("styles_error") {
        out.push(("error".into(), e.clone()));
    }
    Ok((out, length))
}

#[cfg(feature = "tf")]
fn describe_clips(analysis: &str, cx: &Ctx, clips: &[String], at: &[(i64, f64)]) -> S<Json> {
    use library::mixes as m;
    host::log(&format!("reading the sound of {}", cx.rec_name));
    let mut rec = cc::Recording::new(&decode(&cx.ffmpeg, &cx.recording, &cx.rec_name, cc::MATCH_SR, 1, None, None)?);
    let mut an = None;
    let mut out = vec![];
    for (i, path) in clips.iter().enumerate() {
        let n = i as i64 + 1;
        let name = name_of(path);
        host::log(&format!("clip {n}: {name}"));
        let (own, length) = own_sound(&mut an, cx, path, name)?;
        let mut kv: Vec<(String, Json)> = vec![("n".into(), Json::Int(n)), ("file".into(), Json::Str(name.into()))];
        kv.extend(own);
        let mut c = Json::Object(kv);
        let mut start: Option<f64> = None;
        if let Some(&(_, v)) = at.iter().rev().find(|(k, _)| *k == n) {
            let s = match cx.offset { Some(o) => v - o + cx.lead, None => v };
            jset(&mut c, "start_s", Json::Float(s));
            jset(&mut c, "placed", Json::Str("by hand".into()));
            start = Some(s);
        } else {
            let mm = rec.find(&decode(&cx.ffmpeg, path, name, cc::MATCH_SR, 1, None, None)?);
            jset(&mut c, "match", obj(vec![("score", Json::Float(mm.score)), ("next", Json::Float(mm.next))]));
            let mj = obj(vec![("at", opt_f(mm.at)), ("score", Json::Float(mm.score)), ("next", Json::Float(mm.next))]);
            if t::confident(&mj).map_err(pure)? {
                jset(&mut c, "start_s", opt_f(mm.at));
                jset(&mut c, "placed", Json::Str("by sound".into()));
                start = mm.at;
            }
        }
        if let Some(s) = start {
            jset(&mut c, "start", Json::Str(ft(s)?));
            jset(&mut c, "end", Json::Str(ft(s + length)?));
            if let Some(o) = cx.offset {
                let v = format!("{}-{}", ft(m::to_video(s, cx.lead, o))?, ft(m::to_video(s + length, cx.lead, o))?);
                jset(&mut c, "video", Json::Str(v));
            }
            jset(&mut c, "rise_lu", opt_f(rise(cx, s)?));
            let heard = m::tracks_heard(&cx.tracks, s, s + length).map_err(pure)?;
            if let Some(first) = heard.first() {
                jset(&mut c, "track", Json::Str(first.0.clone()));
                let hs = heard.iter().map(|(nm, sec)| obj(vec![("name", Json::Str(nm.clone())), ("seconds", Json::Int(*sec))]));
                jset(&mut c, "tracks", Json::List(hs.collect()));
            }
            jset(&mut c, "start_s", Json::Float(m::round_to(s, 2)));
        }
        out.push(c);
    }
    Ok(obj(vec![("analysis", Json::Str(analysis.into())), ("recording", Json::Str(cx.recording.clone())),
                ("offset", opt_f(cx.offset)), ("clips", Json::List(out))]))
}

/// save: the report in the analysis' JSON ("described_clips"), written to a .tmp and moved over it.
#[cfg(feature = "tf")]
fn save_report(analysis: &str, report: &Json) -> S<()> {
    let mut data = match read_json(analysis) {
        Ok(Some(d)) => d,
        Ok(None) => return Err(Stop::Uncaught("ValueError: the analysis changed while the clips were described".into())),
        Err(e) => return Err(os_err(&e, analysis, None)),
    };
    let Json::Object(kv) = report else { unreachable!() };
    let mut dc: Vec<(String, Json)> = kv.iter().filter(|(k, _)| k != "analysis").cloned().collect();
    let Some(Json::List(cs)) = jget(report, "clips") else { unreachable!() };
    let lines = cs.iter().map(|c| t::line(c, false).map(Json::Str)).collect::<Result<Vec<_>, _>>().map_err(pure)?;
    dc.push(("lines".into(), Json::List(lines)));
    if !matches!(data, Json::Object(_)) {
        return Err(Stop::Uncaught("TypeError: 'list' object does not support item assignment".into()));
    }
    jset(&mut data, "described_clips", Json::Object(dc));
    let tmp = format!("{analysis}.tmp");
    let mut body = pyjson::dumps_indent(&data, false);
    if cfg!(windows) {
        body = body.replace('\n', "\r\n"); // write_text's newline translation
    }
    std::fs::write(&tmp, body).map_err(|e| os_err(&e, &tmp, None))?;
    std::fs::rename(&tmp, analysis).map_err(|e| os_err(&e, &tmp, Some(analysis)))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// test_clipdesc.py's video_offset_from_the_suggestions: the first suggestion is clamped at 0:00, so the second
    /// tells (video 10:14 = mix 10:30 less the 0:30 lead: 14 s); none with a video time, no offset.
    #[test]
    fn video_offset_from_the_suggestions() {
        let off = |t: &str| {
            let r = pyjson::loads(t).unwrap();
            let Ok(ts) = tracks(&r) else { panic!() };
            let Ok(lead) = lead(&r, &ts) else { panic!() };
            match video_offset(&r, lead) { Ok(o) => o, Err(_) => panic!() }
        };
        assert_eq!(off(r#"{"tracklist": {"tracks": [{"start": "0:30"}]}, "highlights": [{"start": "0:40", "video": "0:00-0:30"},
                         {"start": "10:30", "video": "10:14-10:54"}]}"#), Some(14.0));
        assert_eq!(off(r#"{"highlights": [{"start": "1:00"}]}"#), None);
    }
}
