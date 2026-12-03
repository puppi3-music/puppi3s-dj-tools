//! `dj-track-analyzer`, the Rust shell (docs/RUST.md stage 14). Part 14-1: the CLI surface as cli.py has it
//! (parsing, help, argparse's errors, the checks before any work starts); each command's body is handed, with
//! the same arguments, to the Python app until its own part of stage 14 moves it here.

mod argparse;
mod cuebars;
mod fail;
mod host;
mod media;
mod native;
mod spec;
mod tk;
mod web;
mod workers;

use argparse::{Exit, Namespace};
use library::py;
use std::path::Path;
use std::process::ExitCode;
use store::pyjson::{self, Json};

/// Commands that follow the tempo view loaded in Traktor (cli.py's VIEW_CMDS); --native forces the normal library.
const VIEW_CMDS: &[&str] = &["hype", "stats", "export"];
/// Commands that always use the normal analysis (cli.py's NATIVE_CMDS).
const NATIVE_CMDS: &[&str] = &["analyze", "scan", "tag", "untag", "names", "traktor", "colors", "regenre", "keys"];

pub(crate) fn get<'a>(ns: &'a Namespace, k: &str) -> &'a Json {
    ns.iter().find(|(n, _)| n == k).map_or(&Json::Null, |(_, v)| v)
}

pub(crate) fn truthy(ns: &Namespace, k: &str) -> bool {
    get(ns, k).truthy()
}

pub(crate) fn text<'a>(ns: &'a Namespace, k: &str) -> &'a str {
    match get(ns, k) {
        Json::Str(s) => s,
        _ => "",
    }
}

/// How the run goes on after the checks.
enum Next {
    HandOff,
    /// raise SystemExit(msg): msg on stderr, exit 1
    Stop(String),
}

/// str(Path(p).expanduser()): ~ expanded, repeated and trailing slashes and "." parts dropped; on Windows pathlib's
/// Windows rules ("/" read as "\\", a drive kept, ~ through os.path.expanduser's USERPROFILE / HOMEDRIVE).
pub(crate) fn py_path(p: &str) -> String {
    if cfg!(windows) {
        let s = pure_path(p);
        if !s.starts_with('~') {
            return s;
        }
        return library::pathpy::expanduser(&s, true).map(|e| pure_path(&e)).unwrap_or(s);
    }
    let mut p = p.to_string();
    if p == "~" || p.starts_with("~/") {
        if let Ok(h) = std::env::var("HOME") {
            p = format!("{}{}", h.trim_end_matches('/'), &p[1..]);
        }
    }
    pure_path(&p)
}

/// str(Path(p)) of this system: no "~" expansion (Path() keeps it).
pub(crate) fn pure_path(p: &str) -> String {
    if cfg!(windows) {
        return library::mixtools::path_key(p);
    }
    if p.is_empty() {
        return ".".into();
    }
    let lead = if p.starts_with("//") && !p.starts_with("///") { "//" } else if p.starts_with('/') { "/" } else { "" };
    let parts: Vec<&str> = p.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    let body = parts.join("/");
    if body.is_empty() && lead.is_empty() { ".".into() } else { format!("{lead}{body}") }
}

/// analysis.HOME: TRACK_ANALYZER_HOME, else the app folder's data/ (host::project: the zip's or the checkout's)
pub(crate) fn home() -> String {
    match std::env::var("TRACK_ANALYZER_HOME") {
        Ok(h) => py_path(&h),
        Err(_) => sub_path(&host::project().display().to_string(), "data"),
    }
}

/// str(Path(dir) / name) for a str(Path) folder and a plain name: "\\" between them on Windows.
pub(crate) fn sub_path(dir: &str, name: &str) -> String {
    library::pathpy::path_join(dir, name, library::pathpy::WIN).unwrap_or_else(|_| format!("{dir}/{name}"))
}

/// format(x, "g") for a JSON number
fn fmt_g(v: &Json) -> Option<String> {
    let x = match v {
        Json::Int(i) => return Some(i.to_string()),
        Json::Float(f) => *f,
        _ => return None,
    };
    if !x.is_finite() {
        return Some(if x.is_nan() { "nan".into() } else if x > 0.0 { "inf".into() } else { "-inf".into() });
    }
    if x == 0.0 {
        return Some(if x.is_sign_negative() { "-0".into() } else { "0".into() });
    }
    let e = format!("{x:.5e}");
    let (mant, exp) = e.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    if (-4..6).contains(&exp) {
        let s = format!("{:.*}", (5 - exp).max(0) as usize, x);
        let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
        Some(s)
    } else {
        let m = if mant.contains('.') { mant.trim_end_matches('0').trim_end_matches('.') } else { mant };
        Some(format!("{m}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs()))
    }
}

/// cli.pick_library: its note, and for hype/stats/export with a tempo view loaded (no --native) the view's BPM, which
/// the command then reads as tempo.view_db switches it. A state file that can't be read is an error, said as Python's
/// traceback ended (fail.rs); a `bpm` there that isn't a finite number (Python went on with a view folder named after
/// it, `at-1` for true, `at-inf`) is one too.
fn library_note(cmd: &str, ns: &Namespace) -> Result<(String, Option<f64>), library::traktor::Error> {
    note_in(&home(), VIEW_CMDS.contains(&cmd) && !truthy(ns, "native"))
}

/// library_note for the data folder `home`; `view`: a command that follows a loaded view.
fn note_in(home: &str, view: bool) -> Result<(String, Option<f64>), library::traktor::Error> {
    use library::traktor::Error;
    let state = sub_path(home, "tempo-loaded.json");
    let bpm = match std::fs::read(&state) {
        Ok(b) => {
            let t = match String::from_utf8(b) {
                Ok(t) => t,
                Err(e) => {
                    let off = e.utf8_error().valid_up_to();
                    return Err(Error::Decode(e.into_bytes(), off));
                }
            };
            match fail::loads(&t)? {
                Json::Object(o) => o.into_iter().find(|(k, _)| k == "bpm").map(|(_, v)| v).unwrap_or(Json::Null),
                v => return Err(Error::Py(format!("AttributeError: '{}' object has no attribute 'get'", py_type(&v)))),
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Json::Null,
        Err(e) => return Err(Error::Py(format!("{}: {}", web::io_type(&e), native::clips::os_text(&e, &state, None)))),
    };
    let x = match bpm {
        _ if !bpm.truthy() => None,
        Json::Int(i) => Some(i as f64),
        Json::Float(f) if f.is_finite() => Some(f),
        _ => return Err(Error::Py(format!("ValueError: {state} says a tempo view of {} BPM is loaded, which isn't a tempo: \
                                           load the view again on the Tempo view tab", pyjson::dumps_utf8(&bpm)))),
    };
    let Some(x) = x else {
        return Ok((format!("Library: normal, each track at its own tempo ({})", sub_path(home, "collection.db")), None));
    };
    let b = fmt_g(&bpm).unwrap_or_default();
    if view {
        let note = format!("Library: {b} BPM tempo view, loaded in Traktor ({}). Add --native for each track at its own tempo",
                           sub_path(home, &format!("at-{b}")));
        return Ok((note, Some(x)));
    }
    Ok((format!("Library: normal, each track at its own tempo ({})\n  Note: Traktor has the {b} BPM view loaded, so its \
                 Genre/Colour/Comment show {b} BPM values, not these", sub_path(home, "collection.db")), None))
}

/// type(v).__name__ of a JSON value as json.loads gives it.
fn py_type(v: &Json) -> &'static str {
    match v {
        Json::Null => "NoneType",
        Json::Bool(_) => "bool",
        Json::Int(_) => "int",
        Json::Float(_) => "float",
        Json::Str(_) => "str",
        Json::List(_) => "list",
        Json::Object(_) => "dict",
    }
}

/// The checks cli.main makes before a command starts any work, in its order.
fn checks(cmd: &str, ns: &Namespace) -> Next {
    let stop = |m: &str| Next::Stop(m.into());
    match cmd {
        "analyze" => {
            if truthy(ns, "chapters") && !truthy(ns, "tracklist") {
                return stop("--chapters needs --tracklist (the chapters are the tracks you played)");
            }
            if truthy(ns, "chapters") && *get(ns, "offset") == Json::Null {
                return stop("--chapters needs --offset: how many seconds into the finished video the first track starts (check it in your video editor), e.g. --offset 0:14");
            }
        }
        "train" => {
            let sources = ["folder", "traktor_playlist", "traktor_genre"].iter().filter(|k| truthy(ns, k)).count();
            if sources > 1 {
                return stop("Give one of: a folder, --traktor-playlist or --traktor-genre.");
            }
            if sources == 0 && !truthy(ns, "use") {
                return stop("Give the folder with your example tracks (or --traktor-playlist / --traktor-genre), or --use starter|both|mine.");
            }
        }
        "tag" => {
            let fields: Vec<String> = text(ns, "fields").split(',').map(|f| py::strip(f).to_lowercase()).filter(|f| !f.is_empty()).collect();
            let bad = fields.iter().any(|f| !["genre", "bpm", "key", "camelot"].contains(&f.as_str()));
            if bad || (fields.iter().any(|f| f == "key") && fields.iter().any(|f| f == "camelot")) {
                return stop("--fields takes genre,bpm,key,camelot (key OR camelot, not both)");
            }
        }
        "colors" => {
            let action = text(ns, "action");
            if action == "explain" {
                return Next::HandOff;
            }
            if truthy(ns, "use") && !["train", "switch"].contains(&action) {
                return stop("--use goes with switch or train: uv run dj-track-analyzer colors switch --use starter|both|mine|auto");
            }
            if ["switch", "train", "guessed"].contains(&action) {
                return Next::HandOff;
            }
            if truthy(ns, "accept") {
                return stop("--accept goes with guessed: uv run dj-track-analyzer colors guessed --accept \"<name>\"");
            }
            if action == "apply" {
                return Next::HandOff;
            }
            if truthy(ns, "planned") && !truthy(ns, "apply") {
                return stop("--planned goes with --apply: uv run dj-track-analyzer colors review --apply --planned");
            }
            if (truthy(ns, "forget") || truthy(ns, "keep")) && !truthy(ns, "kept") {
                return stop("--keep and --forget go with --kept: uv run dj-track-analyzer colors review --kept --keep \"<name>\"");
            }
        }
        "hold" => {
            if truthy(ns, "genre") && truthy(ns, "colour") {
                return stop("One at a time: --genre TEXT or --colour TEXT");
            }
            if !(truthy(ns, "genre") || truthy(ns, "colour")) && truthy(ns, "release") {
                return stop("--release goes with --genre TEXT or --colour TEXT");
            }
        }
        "edit" => {
            let changes = ["colour", "key", "genre", "hype", "bpm"].iter().any(|k| *get(ns, k) != Json::Null);
            if !truthy(ns, "track") && (changes || truthy(ns, "clear")) {
                return stop("Name the track: uv run dj-track-analyzer edit TEXT --colour Red");
            }
        }
        _ => {}
    }
    Next::HandOff
}

/// Run the Python app's cli.main on the same arguments, with the same prog in its messages.
fn hand_off(prog: &str, args: &[String]) -> ExitCode {
    let python = std::env::var("TRACK_ANALYZER_PYTHON").unwrap_or_else(|_| {
        let venv = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.venv");
        let exe = if cfg!(windows) { venv.join("Scripts/python.exe") } else { venv.join("bin/python") };
        exe.to_string_lossy().into_owned()
    });
    let code = "import sys; sys.argv[0] = sys.argv.pop(1); from dj_track_analyzer.cli import main; main()";
    let mut cmd = std::process::Command::new(&python);
    if native::NOTE_SAID.load(std::sync::atomic::Ordering::Relaxed) {
        cmd.env("DJTA_NOTE_SAID", "1");  // the native run said the `Library:` note before handing off
    }
    if host::job_mode() {  // a job of the web page: jobs.py's own entry, which marks its message for the page
        cmd.arg("-m").arg("dj_track_analyzer.jobs").args(args);
        return exec(cmd, &python);
    }
    cmd.arg("-c").arg(code).arg(prog).args(args);
    exec(cmd, &python)
}

fn exec(mut cmd: std::process::Command, python: &str) -> ExitCode {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let e = cmd.exec();
        eprintln!("couldn't start the Python app ({python}): {e}");
        ExitCode::from(1)
    }
    #[cfg(not(unix))]
    match cmd.status() {
        // the child's whole code (an NTSTATUS such as 0xC0000005 is 32 bits): `as u8` made a crash look like exit 5
        Ok(s) => std::process::exit(s.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("couldn't start the Python app ({python}): {e}");
            ExitCode::from(1)
        }
    }
}

fn dump(ns: &Namespace) -> String {
    let mut v = ns.clone();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    pyjson::dumps_utf8(&Json::Object(v))
}

/// The commands and options as doc_drift.py's `surface` lists cli.py's: {command: [[option strings], choices,
/// default, help]}, for DJTA_DUMP_SPEC=1
fn dump_spec(ap: &argparse::Parser) -> String {
    let mut cmds = vec![];
    for s in &ap.subs {
        let name = if s.name.contains('-') && s.parser.prog.contains(' ') {
            s.parser.prog.split_once(' ').unwrap().1.to_string()
        } else {
            s.name.clone()
        };
        let opts = s.parser.args.iter().filter(|a| a.kind != argparse::Kind::Help).map(|a| {
            let strings = if a.opts.is_empty() { vec![a.dest.clone()] } else { a.opts.clone() };
            Json::List(vec![
                Json::List(strings.into_iter().map(Json::Str).collect()),
                a.choices.as_ref().map_or(Json::Null, |c| Json::List(c.iter().cloned().map(Json::Str).collect())),
                a.default.clone(),
                Json::Str(a.help.clone().unwrap_or_default()),
            ])
        }).collect();
        cmds.push((name, Json::List(opts)));
    }
    pyjson::dumps_utf8(&Json::Object(cmds))
}

/// The arguments as text; the first one that isn't valid text comes back (lossily shown) instead of a mangled path.
fn text_args(args: impl Iterator<Item = std::ffi::OsString>) -> Result<Vec<String>, String> {
    args.map(|a| a.into_string().map_err(|a| a.to_string_lossy().into_owned())).collect()
}

fn main() -> ExitCode {
    if let Ok(kind) = std::env::var(workers::ENV) {
        return workers::serve(&kind);
    }
    host::job_signals();
    let argv0 = std::env::args_os().next().map(|a| a.to_string_lossy().into_owned()).unwrap_or_default();
    let prog = Path::new(&argv0).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or(argv0.clone());
    let args = match text_args(std::env::args_os().skip(1)) {
        Ok(a) => a,
        Err(bad) => {
            eprintln!("{prog}: error: argument {bad:?} is not valid text (UTF-8); rename that file or folder, or pick it on the web page");
            return ExitCode::from(2);
        }
    };
    let mut parsed_args = args.clone();
    if parsed_args.len() >= 2 && parsed_args[0] == "clips" && parsed_args[1] == "describe" {
        parsed_args.splice(..2, ["clips-describe".to_string()]);
    }
    let ap = spec::parser(&prog);
    if std::env::var("DJTA_DUMP_SPEC").is_ok_and(|v| v == "1") {
        println!("{}", dump_spec(&ap));
        return ExitCode::SUCCESS;
    }
    let ns = match ap.parse_args(&parsed_args) {
        Ok(ns) => ns,
        Err(Exit::Help(h)) => {
            print!("{h}");
            return ExitCode::SUCCESS;
        }
        Err(Exit::Error(e)) => {
            eprint!("{e}");
            return ExitCode::from(2);
        }
    };
    if std::env::var("DJTA_PARSE_ONLY").is_ok_and(|v| v == "1") {
        println!("{}", dump(&ns));
        return ExitCode::SUCCESS;
    }
    let cmd = text(&ns, "cmd").to_string();
    if cmd.is_empty() {
        print!("{}", ap.format_help()); // cli.main's ap.print_help(): no command given
        return ExitCode::SUCCESS;
    }
    #[cfg(windows)]
    if !cmd.is_empty() && cmd != "web" {
        host::lower_priority();
    }
    if let Next::Stop(msg) = checks(&cmd, &ns) {
        if VIEW_CMDS.contains(&cmd.as_str()) || NATIVE_CMDS.contains(&cmd.as_str()) {
            match library_note(&cmd, &ns) {
                Ok((n, _)) => eprintln!("{n}"),
                Err(e) => return native::said_exit(&e).unwrap_or(ExitCode::from(1)),
            }
        }
        host::exit_message(&msg);
        return ExitCode::from(1);
    }
    if cmd == "web"
        && let Some(code) = web::run(&ns)
    {
        return code;
    }
    if std::env::var("DJTA_NATIVE").map_or(true, |v| v != "0") {
        let with_note = VIEW_CMDS.contains(&cmd.as_str()) || NATIVE_CMDS.contains(&cmd.as_str());
        let note = match with_note.then(|| library_note(&cmd, &ns)).transpose() {
            Ok(n) => n,
            Err(e) => return native::said_exit(&e).unwrap_or(ExitCode::from(1)),
        };
        if let Some(bpm) = note.as_ref().and_then(|n| n.1) {
            native::use_view(bpm);
        }
        if let Some(code) = native::run(&cmd, &ns, note.as_ref().map(|n| n.0.as_str())) {
            return code;
        }
    }
    hand_off(&prog, &args)
}

#[cfg(test)]
mod tests {
    use super::{note_in, sub_path};

    #[test]
    fn non_utf8_argument_refused_not_mangled() {
        use std::ffi::OsString;
        #[cfg(unix)]
        let bad = <OsString as std::os::unix::ffi::OsStringExt>::from_vec(b"/music/caf\xe9.mp3".to_vec());
        #[cfg(windows)]
        let bad = <OsString as std::os::windows::ffi::OsStringExt>::from_wide(&[0x61, 0xD800, 0x62]);
        let ok = vec![OsString::from("scan"), OsString::from("/music/café.mp3")];
        assert_eq!(super::text_args(ok.clone().into_iter()).unwrap(), ["scan", "/music/café.mp3"]);
        let got = super::text_args(ok.into_iter().chain([bad])).unwrap_err();
        assert!(got.contains('\u{FFFD}'), "{got}");
    }

    /// P4 of stage 15-9: a tempo-loaded.json that can't be read is said, never handed to Python.
    #[test]
    fn library_note_of_each_state_file() {
        let dir = std::env::temp_dir().join(format!("djta-note-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let home = dir.to_string_lossy().into_owned();
        let state = sub_path(&home, "tempo-loaded.json");
        let db = sub_path(&home, "collection.db");
        let said = |view: bool| match note_in(&home, view) {
            Ok((n, b)) => format!("{n} | {b:?}"),
            Err(e) => match crate::fail::said(&e) {
                crate::fail::Said::Line(l) | crate::fail::Said::Exit(l) => l,
                x => panic!("{x:?}"),
            },
        };
        let normal = format!("Library: normal, each track at its own tempo ({db})");
        assert_eq!(said(true), format!("{normal} | None")); // no file
        let cases: &[(&[u8], &str)] = &[
            (b"{}", "normal"),
            (br#"{"bpm": 0}"#, "normal"),
            (br#"{"bpm": null}"#, "normal"),
            (b"\xff{}", "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xff in position 0: invalid start byte"),
            (b"", "json.decoder.JSONDecodeError: Expecting value: line 1 column 1 (char 0)"),
            (b"{\"bpm\": 145,}", "json.decoder.JSONDecodeError: Expecting property name enclosed in double quotes: line 1 column 13 (char 12)"),
            (b"[145]", "AttributeError: 'list' object has no attribute 'get'"),
            (b"null", "AttributeError: 'NoneType' object has no attribute 'get'"),
        ];
        for (bytes, want) in cases {
            std::fs::write(&state, bytes).unwrap();
            let want = if *want == "normal" { format!("{normal} | None") } else { want.to_string() };
            assert_eq!(said(true), want, "{}", String::from_utf8_lossy(bytes));
        }
        for bad in [r#""145""#, "true", "Infinity", "NaN", "[1]", r#"{"a": 1}"#] {
            std::fs::write(&state, format!(r#"{{"bpm": {bad}}}"#)).unwrap();
            let l = said(false);
            assert!(l.starts_with(&format!("ValueError: {state} says a tempo view of ")) && l.ends_with("on the Tempo view tab"), "{l}");
        }
        std::fs::write(&state, r#"{"bpm": 145.0}"#).unwrap();
        let view = sub_path(&home, "at-145");
        assert_eq!(said(true), format!("Library: 145 BPM tempo view, loaded in Traktor ({view}). Add --native for each track at its own tempo | Some(145.0)"));
        assert_eq!(said(false), format!("{normal}\n  Note: Traktor has the 145 BPM view loaded, so its Genre/Colour/Comment show 145 BPM values, not these | None"));
        std::fs::remove_file(&state).unwrap();
        std::fs::create_dir(&state).unwrap(); // a folder where the file goes: open()'s error
        let r = crate::argparse::py_repr(&state);
        assert!(said(true) == format!("IsADirectoryError: [Errno 21] Is a directory: {r}") || cfg!(windows), "{}", said(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hidden_clips_describe_is_not_listed() {
        // cli.py's help=argparse.SUPPRESS printed "==SUPPRESS==" under -h (docs/notes/bugs.md)
        let h = crate::spec::parser("dj-track-analyzer").format_help();
        assert!(!h.contains("SUPPRESS") && !h.contains("\n    clips-describe"));
        assert!(crate::spec::parser("x").sub("clips-describe").unwrap().format_help().starts_with("usage: dj-track-analyzer clips describe"));
    }
}
