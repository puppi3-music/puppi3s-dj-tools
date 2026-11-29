//! clips.py's `main` in Rust (docs/RUST.md stage 12b-6): `suggestions`, `_tool`, `_encoder`, `_duration`, `_cut`
//! and the preview and pick flows. ffmpeg and ffprobe run with the same argv as Python's; the lines go through
//! Python's `print` (stdout, or `sys.stderr` where Python writes there), errors are the same SystemExit messages
//! and OSErrors. A file Rust's JSON can't hold raises TypeError before anything is printed: Python then runs.

use crate::glue::json_to_py;
use library::mixes::{fmt_time, seconds};
use library::mixtools as t;
use library::py as pyrules;
use pyo3::exceptions::{PySystemExit, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyString};
use std::collections::HashMap;
use std::path::{Path, MAIN_SEPARATOR};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use store::pyjson::{self, Json};

const PREVIEW_HEIGHT: i64 = 720;
const PREVIEW_BITRATE: &str = "4M";
const MOTION_W: usize = 64;
const MOTION_H: usize = 36;
const MOTION_FPS: i64 = 2;

pub(crate) fn te<E: std::fmt::Display>(e: E) -> PyErr {
    PyTypeError::new_err(e.to_string())
}

pub(crate) fn exit(msg: impl Into<String>) -> PyErr {
    PySystemExit::new_err(msg.into())
}

/// Python's `OSError(errno, os.strerror(errno), path[, None, path2])`: the subclass and the message Python gives.
pub(crate) fn oserr(py: Python<'_>, e: &std::io::Error, path: &str, path2: Option<&str>) -> PyErr {
    let Some(no) = e.raw_os_error() else { return te(e) };
    let made = (|| -> PyResult<PyErr> {
        let msg: String = py.import("os")?.call_method1("strerror", (no,))?.extract()?;
        let cls = py.import("builtins")?.getattr("OSError")?;
        let v = match path2 {
            Some(p2) => cls.call1((no, msg, path, py.None(), p2))?,
            None => cls.call1((no, msg, path))?,
        };
        Ok(PyErr::from_value(v))
    })();
    made.unwrap_or_else(|e| e)
}

pub(crate) fn say(py: Python<'_>, line: &str, err: bool) -> PyResult<()> {
    let print = py.import("builtins")?.getattr("print")?;
    if err {
        let kw = PyDict::new(py);
        kw.set_item("file", py.import("sys")?.getattr("stderr")?)?;
        print.call((line,), Some(&kw))?;
    } else {
        print.call1((line,))?;
    }
    Ok(())
}

/// `Path(dir) / name` as pathlib prints it.
pub(crate) fn join(dir: &str, name: &str) -> String {
    if dir == "." {
        name.to_string()
    } else if dir.ends_with(MAIN_SEPARATOR) || dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}{MAIN_SEPARATOR}{name}")
    }
}

fn executable(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        p.metadata().map(|m| !m.is_dir() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        p.metadata().map(|m| !m.is_dir()).unwrap_or(false)
    }
}

/// shutil.which over one search path (os.pathsep-separated).
fn which_in(name: &str, path: &str) -> Option<String> {
    let sep = if cfg!(windows) { ';' } else { ':' };
    if name.contains('/') || (cfg!(windows) && name.contains('\\')) {
        return executable(Path::new(name)).then(|| name.to_string());
    }
    let mut dirs: Vec<String> = vec![];
    if cfg!(windows) {
        dirs.push(".".into());
    }
    for d in path.split(sep) {
        if !dirs.iter().any(|x| x == d) {
            dirs.push(d.to_string());
        }
    }
    let names: Vec<String> = if cfg!(windows) {
        let exts = std::env::var("PATHEXT").unwrap_or(".COM;.EXE;.BAT;.CMD;.VBS;.JS;.WS;.MSC".into());
        let exts: Vec<String> = exts.split(';').filter(|e| !e.is_empty()).map(|e| e.to_lowercase()).collect();
        if exts.iter().any(|e| name.to_lowercase().ends_with(e.as_str())) {
            vec![name.to_string()]
        } else {
            exts.iter().map(|e| format!("{name}{e}")).collect()
        }
    } else {
        vec![name.to_string()]
    };
    for d in &dirs {
        for n in &names {
            let f = if d.is_empty() { n.clone() } else { join(d, n) };
            if executable(Path::new(&f)) {
                return Some(f);
            }
        }
    }
    None
}

/// clips._tool: analysis.find_tool (PATH, then analysis.TOOL_DIRS), else the bare name.
fn tool(py: Python<'_>, name: &str, tool_dirs: &[String]) -> PyResult<String> {
    let environ = py.import("os")?.getattr("environ")?;
    let path: String = match environ.call_method1("get", ("PATH",))?.extract::<Option<String>>()? {
        Some(p) => p,
        None => py.import("os")?.getattr("defpath")?.extract()?,
    };
    let sep = if cfg!(windows) { ";" } else { ":" };
    Ok(which_in(name, &path).or_else(|| which_in(name, &tool_dirs.join(sep))).unwrap_or_else(|| name.to_string()))
}

pub(crate) struct Done {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// subprocess.run(argv, capture_output=True): stdin inherited, the GIL let go while it runs.
pub(crate) fn run(py: Python<'_>, argv: &[String]) -> PyResult<Done> {
    let res = py.detach(|| {
        Command::new(&argv[0]).args(&argv[1..]).stdin(Stdio::inherit()).stdout(Stdio::piped())
            .stderr(Stdio::piped()).output()
    });
    match res {
        Ok(o) => Ok(Done { code: o.status.code(), stdout: o.stdout, stderr: o.stderr }),
        Err(e) => Err(oserr(py, &e, &argv[0], None)),
    }
}

/// text=True's universal newlines (errors="replace", see docs/notes/bugs.md).
pub(crate) fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).replace("\r\n", "\n").replace('\r', "\n")
}

static ENCODERS: Mutex<Option<HashMap<String, Vec<String>>>> = Mutex::new(None);

/// clips._encoder: hardware H.264 (VideoToolbox) when this ffmpeg has it, else software x264; once per ffmpeg.
fn encoder(py: Python<'_>, ffmpeg: &str) -> PyResult<Vec<String>> {
    if let Some(v) = ENCODERS.lock().unwrap().as_ref().and_then(|m| m.get(ffmpeg)) {
        return Ok(v.clone());
    }
    let out = run(py, &[ffmpeg.into(), "-hide_banner".into(), "-encoders".into()])?;
    let v: Vec<String> = if text(&out.stdout).contains("h264_videotoolbox") {
        vec!["-c:v".into(), "h264_videotoolbox".into()]
    } else {
        vec!["-c:v".into(), "libx264".into(), "-preset".into(), "fast".into()]
    };
    ENCODERS.lock().unwrap().get_or_insert_with(HashMap::new).insert(ffmpeg.into(), v.clone());
    Ok(v)
}

/// clips._duration (a duration that isn't a finite number is "no duration", see docs/notes/bugs.md).
fn duration(py: Python<'_>, video: &str, ffprobe: &str) -> PyResult<f64> {
    let argv: Vec<String> = [ffprobe, "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", video]
        .iter().map(|s| s.to_string()).collect();
    let out = run(py, &argv)?;
    match pyrules::float(pyrules::strip(&text(&out.stdout))) {
        Some(x) if x.is_finite() => Ok(x),
        _ => {
            let err = text(&out.stderr);
            let err = pyrules::strip(&err);
            Err(exit(format!("Couldn't read {video} with ffprobe: {}", if err.is_empty() { "no duration" } else { err })))
        }
    }
}

/// clips._movement: numpy's `np.abs(np.diff(frames, axis=0)).mean()` over float32 frames (whole frames only):
/// the first difference plus the pairwise sum of the rest in float32, divided in float64, rounded to float32.
pub fn movement(raw: &[u8]) -> f64 {
    let fs = MOTION_W * MOTION_H;
    let n = raw.len() / fs;
    if n < 2 {
        return 0.0;
    }
    let d: Vec<f32> = (fs..n * fs).map(|i| (raw[i] as f32 - raw[i - fs] as f32).abs()).collect();
    // numpy's reduction runs in buffers of 8192: the first starts from its element 0, the rest are added in turn
    let mut s = d[0] + pairwise(&d[1..d.len().min(8192)]);
    for c in d[d.len().min(8192)..].chunks(8192) {
        s += pairwise(c);
    }
    ((s as f64) / (d.len() as f64)) as f32 as f64
}

/// numpy's pairwise_sum for float32 (blocks of 128, eight accumulators).
fn pairwise(a: &[f32]) -> f32 {
    let n = a.len();
    if n < 8 {
        let mut r = -0.0f32;
        for &x in a {
            r += x;
        }
        r
    } else if n <= 128 {
        let mut r = [0f32; 8];
        r.copy_from_slice(&a[..8]);
        let mut i = 8;
        while i < n - n % 8 {
            for k in 0..8 {
                r[k] += a[i + k];
            }
            i += 8;
        }
        let mut res = ((r[0] + r[1]) + (r[2] + r[3])) + ((r[4] + r[5]) + (r[6] + r[7]));
        for &x in &a[i..] {
            res += x;
        }
        res
    } else {
        let mut n2 = n / 2;
        n2 -= n2 % 8;
        pairwise(&a[..n2]) + pairwise(&a[n2..])
    }
}

struct Ctx {
    video: String,
    ffmpeg: String,
}

/// clips._cut: [start, end) of the video to dest; with measure, the movement of the same decode.
#[allow(clippy::too_many_arguments)]
fn cut(py: Python<'_>, cx: &Ctx, start: f64, end: f64, dest: &str, name: &str, height: i64, bitrate: &str,
       audio: &str, measure: bool) -> PyResult<Option<f64>> {
    let mut clip: Vec<String> = vec!["-c:a".into(), "aac".into(), "-b:a".into(), audio.into()];
    clip.extend(encoder(py, &cx.ffmpeg)?);
    clip.extend(["-b:v".into(), bitrate.into(), "-movflags".into(), "+faststart".into(), dest.into()]);
    let mut cmd: Vec<String> = vec![cx.ffmpeg.clone(), "-v".into(), "error".into(), "-y".into(), "-ss".into(),
        t::fmt_f(start, 3, false), "-t".into(), t::fmt_f(end - start, 3, false)];
    if cfg!(target_os = "macos") {
        cmd.extend(["-hwaccel".into(), "videotoolbox".into()]);
    }
    cmd.extend(["-i".into(), cx.video.clone()]);
    if measure {
        let graph = format!("[0:v]split[a][b];[a]scale=-2:{height},fps=30[v];\
                             [b]fps={MOTION_FPS},scale={MOTION_W}:{MOTION_H}:flags=area,format=gray[m]");
        cmd.extend(["-filter_complex".into(), graph, "-map".into(), "[v]".into(), "-map".into(), "0:a?".into()]);
        cmd.extend(clip);
        cmd.extend(["-map".into(), "[m]".into(), "-f".into(), "rawvideo".into(), "pipe:1".into()]);
    } else {
        cmd.extend(["-vf".into(), format!("scale=-2:{height},fps=30")]);
        cmd.extend(clip);
    }
    let done = run(py, &cmd)?;
    if done.code != Some(0) {
        if let Err(e) = std::fs::remove_file(dest) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err(oserr(py, &e, dest, None));
            }
        }
        let err = String::from_utf8_lossy(&done.stderr);
        return Err(exit(format!("ffmpeg failed on {name}:\n{}", pyrules::strip(&err))));
    }
    Ok(measure.then(|| movement(&done.stdout)))
}

fn get<'a>(o: &'a Json, k: &str) -> Option<&'a Json> {
    match o {
        Json::Object(kv) => kv.iter().rev().find(|(a, _)| a == k).map(|(_, v)| v),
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

fn num(o: &Json, k: &str) -> f64 {
    match get(o, k) {
        Some(Json::Float(x)) => *x,
        Some(Json::Int(i)) => *i as f64,
        _ => f64::NAN,
    }
}

/// clips.suggestions: the clip suggestions in video time, numbered as in the summary.
fn suggestions(py: Python<'_>, analysis: &str, name: &str) -> PyResult<Vec<Json>> {
    let raw = match std::fs::read(analysis) {
        Ok(b) => b,
        Err(e) => {
            let e = oserr(py, &e, analysis, None);
            return Err(exit(format!("Couldn't read the analysis {analysis}: {}", e.value(py).str()?)));
        }
    };
    // Not UTF-8 or not JSON Rust holds: Python reads it (and words its own message).
    let s = std::str::from_utf8(&raw).map_err(te)?;
    let result = pyjson::loads(&text(s.as_bytes())).map_err(te)?;
    let malformed = || exit(format!("{analysis} has clip suggestions this version can't read: run analyze again"));
    let hl = match &result {
        Json::Object(_) => match get(&result, "highlights") {
            Some(h) if h.truthy() => match h {
                Json::List(v) => v.clone(),
                _ => return Err(malformed()),
            },
            _ => vec![],
        },
        _ => vec![],
    };
    if hl.is_empty() {
        return Err(exit(format!("{analysis} has no clip suggestions: run analyze with --highlights 5 --offset M:SS")));
    }
    if hl.iter().any(|h| !matches!(h, Json::Object(_))) {
        return Err(malformed());
    }
    if !hl.iter().all(|h| get(h, "video").is_some()) {
        return Err(exit(format!("{analysis} has clip times for the recording, not the video: run analyze with --offset")));
    }
    if !hl.iter().all(|h| get(h, "rank").is_some()) {
        say(py, &format!("Note: {name} is from an older analyze without ranked suggestions; run analyze again \
                          with --highlights 5 for five ranked ideas"), true)?;
    }
    let mut out = vec![];
    for (i, h) in hl.iter().enumerate() {
        let Some(Json::Str(v)) = get(h, "video") else { return Err(malformed()) };
        let parts: Vec<&str> = v.split('-').collect();
        let [a, b] = parts[..] else { return Err(malformed()) };
        let sec = |x: &str| match seconds(x) {
            Ok(s) => Ok(s),
            Err(e) if e.starts_with("ValueError") => Err(malformed()),
            Err(e) => Err(te(e)),
        };
        let (a, b) = (sec(a)?, sec(b)?);
        out.push(Json::Object(vec![
            ("n".into(), Json::Int(i as i64 + 1)),
            ("start".into(), Json::Float(a)),
            ("end".into(), Json::Float(b)),
            ("rank".into(), get(h, "rank").cloned().unwrap_or(Json::Null)),
            ("track".into(), get(h, "track").cloned().unwrap_or(Json::Null)),
        ]));
    }
    Ok(out)
}

fn label(c: &Json) -> PyResult<String> {
    t::label(c).map_err(te)
}

fn stamp(x: f64) -> PyResult<String> {
    t::stamp(x).map_err(te)
}

fn ft(x: f64) -> PyResult<String> {
    fmt_time(x).map_err(te)
}

fn check_fits(clips: &[Json], length: f64) -> PyResult<()> {
    match t::check_fits(&Json::List(clips.to_vec()), length).map_err(te)? {
        Some(m) => Err(exit(m)),
        None => Ok(()),
    }
}

/// clips.PREVIEW_NAME.fullmatch: `(#\d+ )?\.?clip-\d+.*\.mp4`.
pub fn preview_name(s: &str) -> bool {
    let dig = |c: char| pyrules::decimal(c).is_some();
    let mut r = s;
    if let Some(x) = r.strip_prefix('#') {
        let k = x.find(|c: char| !dig(c)).unwrap_or(x.len());
        if k > 0 && x[k..].starts_with(' ') {
            r = &x[k + 1..];
        }
    }
    let r = r.strip_prefix('.').unwrap_or(r);
    let Some(r) = r.strip_prefix("clip-") else { return false };
    let mut ch = r.chars();
    match ch.next() {
        Some(c) if dig(c) => {}
        _ => return false,
    }
    let rest = ch.as_str();
    rest.ends_with(".mp4") && !rest.contains('\n')
}

fn is_dir(p: &str) -> bool {
    Path::new(p).is_dir()
}

/// clips.main after the tool check and the video check (both Python's): previews, or the picks.
#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (video, analysis, video_stem, analysis_stem, analysis_name, pick, previews, out, height, bitrate,
                    force, dry_run, tool_dirs))]
fn clips_main(py: Python<'_>, video: String, analysis: String, video_stem: String, analysis_stem: String,
              analysis_name: String, pick: Option<Vec<String>>, previews: String, out: String, height: i64,
              bitrate: String, force: bool, dry_run: bool, tool_dirs: Vec<String>) -> PyResult<()> {
    let mut clips = suggestions(py, &analysis, &analysis_name)?;
    let ffprobe = tool(py, "ffprobe", &tool_dirs)?;
    let length = duration(py, &video, &ffprobe)?;
    let cx = Ctx { video: video.clone(), ffmpeg: tool(py, "ffmpeg", &tool_dirs)? };
    let pick = pick.filter(|p| !p.is_empty());
    let Some(pick) = pick else {
        let folder = join(&previews, &analysis_stem);
        check_fits(&clips, length)?;
        say(py, &format!("Previews ({PREVIEW_HEIGHT}p) in {folder}"), false)?;
        if dry_run {
            for c in &clips {
                say(py, &format!("  clip-{}: {}", num(c, "n"), label(c)?), false)?;
            }
            return say(py, "(dry run: nothing written)", false);
        }
        std::fs::create_dir_all(&folder).map_err(|e| oserr(py, &e, &folder, None))?;
        let entries = std::fs::read_dir(&folder).map_err(|e| oserr(py, &e, &folder, None))?;
        for old in entries {
            let old = old.map_err(|e| oserr(py, &e, &folder, None))?;
            let name = old.file_name().to_string_lossy().into_owned();
            let p = join(&folder, &name);
            if preview_name(&name) && !is_dir(&p) {
                std::fs::remove_file(&p).map_err(|e| oserr(py, &e, &p, None))?; // earlier previews of this analysis
            }
        }
        let mut files = vec![];
        for c in clips.iter_mut() {
            let (start, end) = (num(c, "start"), num(c, "end"));
            let end = if length < end { length } else { end };
            set(c, "end", Json::Float(end));
            let n = num(c, "n") as i64;
            say(py, &format!("  cutting clip-{n} {}", ft(start)?), true)?;
            let name = format!(".clip-{n}.mp4");
            let file = join(&folder, &name);
            let mv = cut(py, &cx, start, end, &file, &name, PREVIEW_HEIGHT, PREVIEW_BITRATE, "160k", true)?;
            set(c, "movement", Json::Float(mv.unwrap_or(0.0)));
            files.push(file);
        }
        let ranks = t::rank_with_movement(&Json::List(clips.clone())).map_err(te)?;
        say(py, &format!("  {:<26} {:<13} {:>5} {:>12} {:>7}  track", "file", "video", "audio", "movement", "overall"),
            false)?;
        let mut order: Vec<usize> = (0..clips.len()).collect();
        order.sort_by_key(|&k| ranks[k].1);
        for k in order {
            let (c, (move_rank, overall)) = (&clips[k], ranks[k]);
            let (start, end) = (num(c, "start"), num(c, "end"));
            let name = format!("#{overall} clip-{} {}.mp4", num(c, "n") as i64, stamp(start)?);
            let dest = join(&folder, &name);
            std::fs::rename(&files[k], &dest).map_err(|e| oserr(py, &e, &files[k], Some(&dest)))?;
            let span = format!("{}-{}", ft(start)?, ft(end)?);
            let rank = match get(c, "rank").filter(|r| r.truthy()) {
                Some(r) => t::py_str(r).map_err(te)?,
                None => "-".into(),
            };
            let track = match get(c, "track").filter(|r| r.truthy()) {
                Some(r) => t::py_str(r).map_err(te)?,
                None => String::new(),
            };
            say(py, &format!("  {name:<26} {span:<13} {:>5} {:>6} (#{move_rank}) {:>7}  {track}", format!("#{rank}"),
                             t::fmt_f(num(c, "movement"), 2, false), format!("#{overall}")), false)?;
        }
        return say(py, "Watch them, then: clips … --pick N [N] (clip numbers, or own ranges like 7:35-8:15)", false);
    };
    let folder = out;
    let list = Json::List(clips.clone());
    let mut picks = vec![];
    for item in &pick {
        match t::parse_pick(item, &list) {
            Ok(Ok(i)) => picks.push(clips[i].clone()),
            Ok(Err((a, b))) => picks.push(Json::Object(vec![
                ("n".into(), Json::Null), ("start".into(), Json::Float(a)), ("end".into(), Json::Float(b)),
                ("rank".into(), Json::Null), ("track".into(), Json::Null)])),
            Err(e) if e.contains("no such suggestion") => {
                return Err(exit(format!("--pick {item}: there are suggestions 1-{}", clips.len())));
            }
            Err(e) if e.contains("not a range") => {
                let r = PyString::new(py, item).repr()?;
                return Err(exit(format!("--pick takes suggestion numbers (1 4) or ranges (7:35-8:15), not {r}")));
            }
            Err(e) if e.contains("end must come after") => {
                return Err(exit(format!("--pick {item}: the end must come after the start")));
            }
            Err(e) => return Err(te(e)),
        }
    }
    let mut todo = vec![];
    for c in &picks {
        let tag = match get(c, "n") {
            Some(n) if n.truthy() => format!("{}", num(c, "n") as i64),
            _ => format!("{}-{}", stamp(num(c, "start"))?, stamp(num(c, "end"))?),
        };
        let name = format!("{video_stem}-clip-{tag}.mp4");
        todo.push((c.clone(), join(&folder, &name), name));
    }
    let mut seen = std::collections::HashSet::new();
    if !todo.iter().all(|(_, d, _)| seen.insert(d.clone())) {
        return Err(exit("--pick names the same clip twice"));
    }
    say(py, &format!("Clips ({height}p, {bitrate}) in {folder}"), false)?;
    check_fits(&picks, length)?;
    let clash: Vec<&str> = todo.iter().filter(|(_, d, _)| Path::new(d).exists()).map(|(_, _, n)| n.as_str()).collect();
    if !clash.is_empty() && !force {
        return Err(exit(format!("Already there (--force to replace): {}", clash.join(", "))));
    }
    for (c, dest, name) in &todo {
        let end = num(c, "end");
        let end = if length < end { length } else { end };
        let mut shown = c.clone();
        set(&mut shown, "end", Json::Float(end));
        say(py, &format!("  {name}: {}", label(&shown)?), false)?;
        if !dry_run {
            std::fs::create_dir_all(&folder).map_err(|e| oserr(py, &e, &folder, None))?;
            cut(py, &cx, num(c, "start"), end, dest, name, height, &bitrate, "320k", false)?;
        }
    }
    if dry_run {
        say(py, "(dry run: nothing written)", false)?;
    }
    Ok(())
}

/// clips._movement on ffmpeg's raw greyscale frames (64×36 bytes each).
#[pyfunction]
fn clips_movement(raw: Bound<'_, PyBytes>) -> f64 {
    movement(raw.as_bytes())
}

#[pyfunction]
fn clips_suggestions<'py>(py: Python<'py>, analysis: String, name: String) -> PyResult<Bound<'py, PyAny>> {
    json_to_py(py, &Json::List(suggestions(py, &analysis, &name)?))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(clips_main, m)?)?;
    m.add_function(wrap_pyfunction!(clips_movement, m)?)?;
    m.add_function(wrap_pyfunction!(clips_suggestions, m)?)?;
    Ok(())
}
