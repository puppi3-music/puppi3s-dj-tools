//! Stage 15-8: the CLI's answers pinned to Python's. tests/goldens/cli.json.gz holds cli.py's stdout, stderr and exit
//! code for dsp/check_cli.py's cases (written by its last run with GOLDENS=1): every command's -h at five widths, the
//! parser's cases made from cli.py's own parser (values, abbreviations, errors; the parsed values as JSON with
//! DJTA_PARSE_ONLY=1) and the checks made before any work, in data folders with no tempo view, loaded ones, a path
//! with a trailing slash and one under ~. Each runs here through the binary, which must answer the same.
//! The temp folder was written "{tmp}" and the home folder "{~}"; this test's own are put back.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use store::pyjson::{loads, Json};

/// On Windows the paths under {tmp} and {~} have "\" between parts where the Mac's golden has "/": put "/" back, up to
/// the path's end (a space, quote, bracket or comma), so a Windows path reads as the Mac's did.
fn slashed(s: &str) -> String {
    if !cfg!(windows) {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut in_path = false;
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if rest.starts_with("{tmp}") || rest.starts_with("{~}") {
            in_path = true;
        } else if c.is_whitespace() || "\"'(),".contains(c) {
            in_path = false;
        }
        out.push(if in_path && c == '\\' { '/' } else { c });
        rest = &rest[c.len_utf8()..];
    }
    out
}

fn field<'a>(o: &'a Json, k: &str) -> &'a Json {
    match o {
        Json::Object(v) => &v.iter().find(|e| e.0 == k).unwrap_or_else(|| panic!("no {k}")).1,
        _ => panic!("not an object: {o:?}"),
    }
}

fn text(j: &Json) -> &str {
    match j {
        Json::Str(s) => s,
        _ => panic!("not a text: {j:?}"),
    }
}

/// The data folders dsp/check_cli.py's `_homes` makes, by label.
fn homes(tmp: &Path, user: &Path) -> Vec<(&'static str, String)> {
    let mut out = vec![("parse", tmp.join("home-parse").to_string_lossy().into_owned())];
    for (k, (label, state)) in [("none", None), ("view 145", Some(r#"{"bpm": 145}"#)),
                                ("view 145.5", Some(r#"{"bpm": 145.5, "x": 1}"#)), ("view 1e-7", Some(r#"{"bpm": 1e-7}"#)),
                                ("view 0", Some(r#"{"bpm": 0}"#))].into_iter().enumerate() {
        let d = tmp.join(format!("home-{k}"));
        std::fs::create_dir_all(&d).unwrap();
        if let Some(s) = state {
            std::fs::write(d.join("tempo-loaded.json"), s).unwrap();
        }
        out.push((label, d.to_string_lossy().into_owned()));
    }
    out.push(("trailing slash", format!("{}//", tmp.join("home-1").display())));
    out.push(("under ~", "~/.dj-track-analyzer-check-missing".into()));
    std::fs::create_dir_all(user).unwrap();
    out
}

/// What one case's binary may reach: 14-18 MB measured (macOS, `-h` to `tag`), with room to spare.
const CASE_BYTES: u64 = 64 << 20;

/// One worker's own temp folder, home folder and data folders, so no worker sees another's files.
struct Folders {
    tmp: PathBuf,
    tmp_s: String,
    user: PathBuf,
    homes: Vec<(&'static str, String)>,
}

fn folders(worker: usize) -> Folders {
    let tmp = std::env::temp_dir().join(format!("djta-goldens-cli-{}-{worker}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let user = tmp.join("user");
    let homes = homes(&tmp, &user);
    Folders { tmp_s: tmp.to_string_lossy().into_owned(), tmp, user, homes }
}

/// The case run through the binary in these folders: what differs from Python's answer, if anything.
fn differs(case: &Json, f: &Folders, root: &Path) -> Option<String> {
    let argv: Vec<&str> = match field(case, "argv") {
        Json::List(v) => v.iter().map(text).collect(),
        j => panic!("argv {j:?}"),
    };
    let home = &f.homes.iter().find(|h| h.0 == text(field(case, "home"))).expect("a data folder the test doesn't make").1;
    let mut c = Command::new(env!("CARGO_BIN_EXE_dj-track-analyzer"));
    c.args(&argv).current_dir(root).stdin(Stdio::null());
    for (k, _) in std::env::vars() {
        if k.starts_with("TRACK_ANALYZER_") || k.starts_with("DJTA_") || k == "PYTHONUTF8" {
            c.env_remove(k);
        }
    }
    let columns = match field(case, "columns") { Json::Int(n) => *n, j => panic!("columns {j:?}") };
    c.env("COLUMNS", columns.to_string()).env("TRACK_ANALYZER_HOME", home).env("HOME", &f.user).env("USERPROFILE", &f.user);
    if text(field(case, "mode")) == "parse" {
        c.env("DJTA_PARSE_ONLY", "1");
    }
    let r = c.output().expect("the binary didn't start");
    // Python's text=True: universal newlines; the folders back to the golden's names
    let norm = |b: &[u8]| String::from_utf8_lossy(b).replace("\r\n", "\n").replace('\r', "\n")
        .replace(&*f.user.to_string_lossy(), "{~}").replace(&f.tmp_s, "{tmp}");
    let norm = |b: &[u8]| slashed(&norm(b));
    let got = (r.status.code().unwrap_or(-1) as i64, norm(&r.stdout), norm(&r.stderr));
    let want = (match field(case, "code") { Json::Int(n) => *n, j => panic!("code {j:?}") },
                text(field(case, "out")).to_string(), text(field(case, "err")).to_string());
    (got != want).then(|| format!("{argv:?} at {columns} columns, {}:\n  python {want:?}\n  rust   {got:?}", text(field(case, "home"))))
}

#[test]
fn cli_answers_are_pythons() {
    let gz = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/goldens/cli.json.gz")).unwrap();
    let mut s = String::new();
    flate2::read::GzDecoder::new(&gz[..]).read_to_string(&mut s).unwrap();
    let Json::List(cases) = loads(&s).unwrap() else { panic!("cli.json.gz isn't a list") };
    let root: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // ~4,300 starts of the binary, on a pool of one worker per core (no more than the memory holds, at CASE_BYTES
    // each), each taking the next case when it's free. The cases that run a command (not DJTA_PARSE_ONLY) may write to
    // their data folder, so worker 0 runs them first, in the golden's order; the parse-only ones write nothing and go
    // to any worker.
    let (run, parse): (Vec<&Json>, Vec<&Json>) = cases.iter().partition(|c| text(field(c, "mode")) != "parse");
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let workers = library::memory::fit_workers_of(cores, CASE_BYTES);
    let next = AtomicUsize::new(0);
    let bad: Vec<String> = std::thread::scope(|sc| {
        let pool: Vec<_> = (0..workers).map(|w| {
            let (run, parse, next, root) = (&run, &parse, &next, &root);
            sc.spawn(move || {
                let f = folders(w);
                let mut bad: Vec<String> = if w == 0 { run.iter().filter_map(|c| differs(c, &f, root)).collect() } else { vec![] };
                while let Some(c) = parse.get(next.fetch_add(1, Ordering::Relaxed)) {
                    bad.extend(differs(c, &f, root));
                }
                let _ = std::fs::remove_dir_all(&f.tmp);
                bad
            })
        }).collect();
        pool.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    for b in bad.iter().take(20) {
        eprintln!("{b}");
    }
    assert_eq!(bad.len(), 0, "{} of {} cases differ from Python's", bad.len(), cases.len());
}
