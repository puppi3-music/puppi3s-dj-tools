//! traktor.py's and library.py's glue the native commands share (docs/RUST.md stage 14-2): the DJ app, finding the
//! collection, the Traktor-running check, the tempo-view refusal and `_save` with its log lines. Every case it doesn't
//! cover (an unclear running state with nobody's answer) hands off to Python,
//! which asks or checks; callers do these steps before writing anything.

use crate::host;
use library::traktor::{self as tr, Error};
use std::path::{Path, PathBuf};
use store::pyjson::Json;

pub type Result<T> = std::result::Result<T, Error>;

pub const BACKUP_PREFIX: &str = "collection.nml.before-track-analyzer-";
pub const TEMPO_STATE: &str = "tempo-loaded.json";
const CLOSED_ENV: &str = "TRACK_ANALYZER_TRAKTOR_CLOSED";

pub fn exit<T>(m: impl std::fmt::Display) -> Result<T> {
    Err(Error::Py(format!("SystemExit: {m}")))
}

/// A stored value of another type or shape: its ValueError, worded by `why`.
fn bad_value<T>(why: &str) -> Result<T> {
    Err(Error::Unsupported(why.into()))
}


pub fn settings() -> PathBuf {
    host::home().join("settings.json")
}

/// library.app().
pub fn app() -> Result<String> {
    library::find::app(&settings())
}


/// traktor.find_collection(nml).
pub fn find_collection(nml: Option<&str>) -> Result<PathBuf> {
    library::find::find_collection(&settings(), nml).map(PathBuf::from)
}

/// traktor.running_state(): Some(true/false), or None where this process can't tell.
pub fn running_state() -> Option<bool> {
    if std::env::var("TRACK_ANALYZER_CONTAINER").as_deref() == Ok("1") {
        return None;
    }
    if cfg!(windows) {
        let out = std::process::Command::new("tasklist").args(["/FO", "CSV", "/NH"]).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
        return library::write::running_from(true, out.status.code().unwrap_or(-1) as i64, &text);
    }
    let out = std::process::Command::new("pgrep").args(["-i", "-x", "traktor.*"]).output().ok()?;
    library::write::running_from(false, out.status.code().unwrap_or(-1) as i64, &String::from_utf8_lossy(&out.stdout))
}

/// traktor.check_closed(dry_run, what). Where the state is unclear and nobody said Traktor is closed: asks in a
/// terminal, else ConfirmClosed.
pub fn check_closed(dry_run: bool, what: &str) -> Result<()> {
    check_closed_with(dry_run, what, running_state)
}

/// check_closed with the running check given (`running_state` in the binary).
pub fn check_closed_with(dry_run: bool, what: &str, state: impl FnOnce() -> Option<bool>) -> Result<()> {
    if dry_run {
        return Ok(());
    }
    match state() {
        Some(true) => exit(format!("Traktor is running. Quit Traktor first: it rewrites collection.nml when it closes \
            and would undo {what}.")),
        Some(false) => Ok(()),
        None if closed_confirmed() => Ok(()),
        None => confirm_closed("Traktor", true),
    }
}

thread_local! {
    /// traktor._page_closed: the web page's answer to "Is Traktor closed?" while this thread handles its request.
    static PAGE_CLOSED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// traktor.page_answer(closed): f with the page's answer set for this thread.
pub fn page_answer<T>(closed: bool, f: impl FnOnce() -> T) -> T {
    let was = PAGE_CLOSED.with(|c| c.replace(Some(closed)));
    let out = f();
    PAGE_CLOSED.with(|c| c.set(was));
    out
}

/// check_closed's `os.environ[CLOSED_ENV] = "1"` after a yes in the terminal (once per run). A flag rather than the
/// environment: set_var isn't safe while other threads may read it, and no child of the binary asks again.
static ANSWERED_CLOSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// traktor.closed_confirmed()
pub fn closed_confirmed() -> bool {
    std::env::var(CLOSED_ENV).as_deref() == Ok("1") || ANSWERED_CLOSED.load(std::sync::atomic::Ordering::Relaxed)
        || PAGE_CLOSED.with(|c| c.get()) == Some(true)
}

/// The prefix web.rs's failed() reads ConfirmClosed by: "ConfirmClosed: {why}\u{1}{message}".
pub const CONFIRM: &str = "ConfirmClosed: ";

/// Where nobody said `app` is closed and it can't be seen: traktor.ConfirmClosed (the page asks and sends the
/// request again; the CLI prints its message and exits 1). `ask` (Traktor's check_closed): first, outside a page
/// request with a terminal on stdin, ask there; a yes holds for the rest of the run.
pub fn confirm_closed(app: &str, ask: bool) -> Result<()> {
    use std::io::{BufRead, IsTerminal, Write};
    let container = std::env::var("TRACK_ANALYZER_CONTAINER").as_deref() == Ok("1");
    let why = if container {
        format!("This runs in a container, which can't see whether {app} is open.")
    } else {
        format!("Couldn't check whether {app} is open ({} failed).", if cfg!(windows) { "tasklist" } else { "pgrep" })
    };
    if ask && PAGE_CLOSED.with(|c| c.get()).is_none() && std::io::stdin().is_terminal() {
        let mut err = std::io::stderr();
        let _ = write!(err, "{why} Is {app} closed? [y/N] ");
        let _ = err.flush();
        let mut line = vec![];
        let _ = std::io::stdin().lock().read_until(b'\n', &mut line);
        if said_yes(&line) {
            ANSWERED_CLOSED.store(true, std::sync::atomic::Ordering::Relaxed);
            return Ok(());
        }
    }
    let where_ = if container { "a terminal (docker compose run)" } else { "a terminal" };
    Err(Error::Py(format!("{CONFIRM}{why}\u{1}{why} Quit {app}, then answer y when asked in {where_}, or set {CLOSED_ENV}=1.")))
}

/// check_closed's `sys.stdin.readline().strip().lower() in ("y", "yes")`; end of input is "". An answer that isn't
/// UTF-8 is a no (Python raised UnicodeDecodeError: docs/notes/bugs.md).
fn said_yes(line: &[u8]) -> bool {
    std::str::from_utf8(line).is_ok_and(|l| matches!(library::py::lower(library::py::strip(l)).as_str(), "y" | "yes"))
}

/// `f"{x:g}"` for the numbers a tempo state holds (whole, or with few digits).
pub fn g(v: &Json) -> Result<String> {
    match v {
        Json::Int(i) => Ok(i.to_string()),
        Json::Float(f) if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e15 => Ok(format!("{}", *f as i64)),
        Json::Float(f) if f.is_finite() && f.abs() >= 1e-4 && f.abs() < 1e6 => {
            // %g: 6 significant digits, trailing zeros dropped
            let digits = 6 - 1 - f.abs().log10().floor() as i32;
            let s = format!("{:.*}", digits.max(0) as usize, f);
            Ok(if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s })
        }
        _ => bad_value("a tempo state's bpm that isn't a plain number"),
    }
}

fn field<'a>(v: &'a Json, k: &str) -> Option<&'a Json> {
    match v {
        Json::Object(o) => o.iter().find(|(n, _)| n == k).map(|(_, v)| v),
        _ => None,
    }
}

/// The tempo state file, None when there is none.
pub fn tempo_state() -> Result<Option<Json>> {
    let p = host::home().join(TEMPO_STATE);
    if !p.exists() {
        return Ok(None);
    }
    let t = std::fs::read_to_string(&p)?;
    crate::fail::loads(&t).map(Some)
}

/// tempo.folder_name(bpm), from the state's bpm.
pub fn view_folder(st: &Json) -> Result<String> {
    Ok(format!("Genres @{} (Track Analyzer)", g(field(st, "bpm").unwrap_or(&Json::Null))?))
}

/// traktor.tempo_view_in(path): the loaded view's record if the view is in this collection: the one it was loaded
/// into, or, when that file is gone (the collection was moved or copied elsewhere), a collection holding the view's
/// folder.
pub fn tempo_view_in(path: &Path) -> Result<Option<Json>> {
    let Some(st) = tempo_state()? else { return Ok(None) };
    if !matches!(st, Json::Object(_)) {
        return bad_value("a tempo state that isn't an object");
    }
    match field(&st, "app") {
        None => {}
        Some(Json::Str(a)) if a == "traktor" => {}
        Some(_) => return Ok(None), // st.get("app", "traktor") != "traktor", whatever it holds
    }
    let coll = match field(&st, "collection") {
        Some(Json::Str(c)) if !c.is_empty() => c.clone(),
        Some(v) if !v.truthy() => return Ok(None),
        None => return Ok(None),
        Some(_) => return bad_value("a tempo state's collection that isn't text"),
    };
    if path.to_str() == Some(coll.as_str()) {
        return Ok(Some(st));
    }
    if library::pathpy::exists(&coll)? {
        return Ok(None);
    }
    // moved: is the view's folder in this one? (read_text(errors="replace"); an OSError is "no")
    let needle = format!("NAME=\"{}\"", tr::esc(&view_folder(&st)?));
    Ok(match std::fs::read(path) {
        Ok(b) if String::from_utf8_lossy(&b).contains(&needle) => Some(st),
        _ => None,
    })
}

/// traktor.refuse_if_tempo_view(path).
pub fn refuse_if_tempo_view(path: &Path) -> Result<()> {
    let Some(st) = tempo_view_in(path)? else { return Ok(()) };
    let bpm = g(field(&st, "bpm").unwrap_or(&Json::Null))?;
    exit(format!("The {bpm} BPM view is loaded in this Traktor collection. Switch back first (Switch Traktor back to \
        normal on the page, or: uv run dj-track-analyzer tempo native)"))
}

/// traktor.untested_note(path).
pub fn untested_note(path: &Path) -> Option<String> {
    let v = tr::collection_version(path);
    match v.untested {
        Some("format") => Some(format!("Note: this collection's file format (NML version {}) is newer than the analyzer \
            has been tested with (20). Check the changes in Traktor; the backup and undo work as always.",
            v.format.as_deref().unwrap_or("None"))),
        Some("newer") => Some(format!("Note: Traktor {} isn't verified with the analyzer yet (tested up to 4.5.0). Its \
            collection format is the same, so it should work; if anything looks wrong, undo and report it.",
            v.traktor.as_deref().unwrap_or("None"))),
        _ => None,
    }
}

/// `d[k] = v` on a JSON object kept in insertion order.
pub fn put(o: &mut Vec<(String, Json)>, k: &str, v: Json) {
    match o.iter_mut().find(|(n, _)| n == k) {
        Some(e) => e.1 = v,
        None => o.push((k.into(), v)),
    }
}

/// traktor._save: note, XML check, backup and write (or only the report, for a dry run).
pub fn save(path: &Path, text: &str, new_text: &str, stats: &mut Vec<(String, Json)>, dry_run: bool, prefix: &str) -> Result<()> {
    put(stats, "dry_run", Json::Bool(dry_run));
    if let Some(n) = untested_note(path) {
        put(stats, "untested", Json::Str(n.clone()));
        host::log(&n);
    }
    if new_text == text {
        put(stats, "changed", Json::Bool(false));
        return Ok(());
    }
    match library::write::check_xml(new_text) {
        Ok(()) => {}
        Err(Error::Xml(m)) => return exit(format!("Aborted, the edited collection would not be valid XML ({m}). Nothing was changed.")),
        Err(e) => return Err(e),
    }
    put(stats, "changed", Json::Bool(true));
    if dry_run {
        return Ok(());
    }
    let backup = library::write::save(path, new_text, prefix)?;
    put(stats, "backup", Json::Str(backup.display().to_string()));
    host::log(&format!("Updated {}\nBackup: {}", path.display(), backup.display()));
    Ok(())
}

#[cfg(test)]
mod tests {
    /// check_closed's answer as Python reads it (str.strip / str.lower: Unicode spaces, "YES"), and an answer that
    /// isn't UTF-8 a no where Python raised UnicodeDecodeError (docs/notes/bugs.md)
    #[test]
    fn closed_answer_like_python() {
        for (a, yes) in [(&b"y\n"[..], true), (b"  YES \r\n", true), ("\u{3000}Yes\u{85}".as_bytes(), true), (b"", false),
                         (b"n\n", false), (b"ye\n", false), (b"y es\n", false), (b"yes\xff\n", false), (b"\xffy\n", false)] {
            assert_eq!(super::said_yes(a), yes, "{a:?}");
        }
    }

    use store::pyjson::Json;

    #[test]
    fn g_formats_as_python() {
        for (v, s) in [(Json::Int(145), "145"), (Json::Float(145.0), "145"), (Json::Float(126.5), "126.5"),
                       (Json::Float(126.71), "126.71"), (Json::Float(0.125), "0.125")] {
            assert_eq!(super::g(&v).unwrap(), s);
        }
    }

    /// test_collection_choice.py's untested_traktor_versions_are_flagged: a newer Traktor folder is "newer" (should
    /// work), a newer NML format is "format", and a write's preview says so too.
    #[test]
    fn untested_traktor_versions_are_flagged() {
        let root = std::env::temp_dir().join(format!("untested-{}", std::process::id()));
        let nml = r#"<?xml version="1.0" encoding="UTF-8" standalone="no" ?><NML VERSION="20"><COLLECTION ENTRIES="0"></COLLECTION></NML>"#;
        let at = |sub: &str, version: &str, text: &str| {
            let d = root.join(sub).join("Native Instruments").join(format!("Traktor {version}"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("collection.nml"), text).unwrap();
            d.join("collection.nml")
        };
        let tested = library::traktor::TESTED_TRAKTOR.map(|x| x.to_string()).join(".");
        assert_eq!(library::traktor::collection_version(&at("a", &tested, nml)).untested, None);
        assert_eq!(library::traktor::collection_version(&at("b", "4.4.2", nml)).untested, None);
        let newer = at("c", "9.0.0", nml);
        assert_eq!(library::traktor::collection_version(&newer).untested, Some("newer"));
        assert!(super::untested_note(&newer).unwrap().contains("should work"));
        let fmt = at("d", &tested, &nml.replace("VERSION=\"20\"", "VERSION=\"99\""));
        assert_eq!(library::traktor::collection_version(&fmt).untested, Some("format"));
        let mut stats = vec![];
        super::save(&fmt, nml, &format!("{nml}\n"), &mut stats, true, "collection_").unwrap();
        let Some((_, Json::Str(note))) = stats.iter().find(|x| x.0 == "untested") else { panic!("{stats:?}") };
        assert!(note.contains("NML version 99"), "{note}");
        std::fs::remove_dir_all(&root).unwrap();
    }

}

#[cfg(test)]
mod tests_closed {
    //! tests/test_paths.py's cant_tell_means_ask_not_write and running_refuses_even_when_told_closed
    //! (docs/RUST-tests.md, 15-7e2): the running check given, as Python's monkeypatched running_state.
    use super::*;

    fn said(r: Result<()>) -> String {
        match r {
            Err(Error::Py(m)) => m,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn cant_tell_means_ask_not_write() {
        use std::io::IsTerminal;
        if std::env::var(CLOSED_ENV).is_err() && !std::io::stdin().is_terminal() {
            assert!(said(check_closed_with(false, "x", || None)).starts_with(CONFIRM));
        }
        page_answer(true, || check_closed_with(false, "x", || None)).unwrap(); // the page's "yes, it's closed"
        check_closed_with(true, "x", || None).unwrap();
    }

    #[test]
    fn running_refuses_even_when_told_closed() {
        let m = said(page_answer(true, || check_closed_with(false, "x", || Some(true))));
        assert!(m.starts_with("SystemExit: Traktor is running"), "{m}");
    }
}
