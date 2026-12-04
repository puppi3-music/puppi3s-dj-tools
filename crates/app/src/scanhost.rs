//! collection.scan's hooks (crates/library's scan loop, docs/RUST.md stages 13 and 14-3c) answered in Rust: the DJ
//! apps' tracks, Traktor's BPM and key, the recordings folders and the cache pruning (all read before the scan starts,
//! so any case Rust doesn't cover goes to Python before anything is written), hype, the spreadsheet, and the worker
//! pool analysing the files (processes of this binary, DJTA_WORKER=scan; the `tf` feature). `colors apply` and
//! `scan` share it. A child of native.rs.

use super::*;
use library::scanloop::{self, Next, ScanHooks};
use std::collections::HashSet;

/// library.all_collection_tracks' answer: (apps, files on disk, listed but missing).
pub(super) type DjTracks = (Vec<String>, Vec<String>, i64, Vec<String>);
/// load_traktor_info's (path, BPM, Camelot).
pub(super) type TkInfo = Vec<(String, Value, Value)>;

/// Python's KeyboardInterrupt in the scan loop (Ctrl-C, a stop from the page).
#[derive(Debug)]
pub(crate) struct Interrupted;

impl std::fmt::Display for Interrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KeyboardInterrupt")
    }
}

impl std::error::Error for Interrupted {}

/// The pool's state.
enum Pool {
    /// Not started, or no analysis here (`colors apply` runs only when there's nothing to analyse).
    Off,
    /// One worker: the jobs run here one by one, each when its result is asked for (Python's plain `map`).
    #[cfg(feature = "tf")]
    Here { jobs: Vec<Json>, next: usize },
    /// Worker processes on a thread, their results through a channel in the order they finish.
    #[cfg(feature = "tf")]
    Threads { rx: std::sync::mpsc::Receiver<Json>, thread: Option<std::thread::JoinHandle<bool>> },
}

/// The scan's hooks, answered from what was read before it started (in Python's order of their log lines).
pub(super) struct Hooks {
    pub con: *mut Con,
    cache: Option<Con>,
    /// library.all_collection_tracks: its answer, or the SystemExit finding Traktor's collection raised
    pub dj: Option<Result<DjTracks, Error>>,
    /// "Scan: <the other app> left out (...)"
    pub left_out: Option<String>,
    pub rec: Vec<String>,
    pub info: TkInfo,
    /// "(<the chosen app>'s BPM/key not used: ...)"
    pub info_log: Option<String>,
    /// the spreadsheet's path (None: --csv "" leaves it out)
    pub csv: Option<PathBuf>,
    /// whether files may be analysed (`scan`) or the scan must find nothing to do (`colors apply`)
    pub analyse: bool,
    pool: Pool,
}

impl Hooks {
    pub(super) fn new(con: *mut Con, read: Reads, csv: Option<PathBuf>, analyse: bool) -> Hooks {
        Hooks { con, cache: None, dj: Some(read.dj), left_out: read.left_out, rec: read.rec, info: read.info,
                info_log: read.info_log, csv, analyse, pool: Pool::Off }
    }
}

/// A case checked before the scan started (an internal error if reached).
#[track_caller]
fn not_here<T>(what: &str) -> Result<T, Error> {
    let at = std::panic::Location::caller();
    Err(Error::Unsupported(format!("internal error at {}:{}: scan: {what}, checked before the scan started (a bug: please \
                                    report it)", at.file(), at.line())))
}

impl ScanHooks for Hooks {
    fn log(&mut self, m: &str) -> Result<(), Error> {
        host::log(m);
        Ok(())
    }

    fn dj_tracks(&mut self) -> Result<DjTracks, Error> {
        let dj = self.dj.take().unwrap_or_else(|| not_here("the DJ apps read twice"));
        if let Some(m) = self.left_out.take() {
            host::log(&m);
        }
        dj
    }

    fn recording_dirs(&mut self) -> Result<Vec<String>, Error> {
        Ok(self.rec.clone())
    }

    fn traktor_info(&mut self) -> Result<(TkInfo, bool), Error> {
        if let Some(m) = self.info_log.take() {
            host::log(&m);
        }
        Ok((self.info.clone(), true))
    }

    fn store_py(&mut self) -> Result<(), Error> {
        not_here("store_traktor_info")
    }

    /// analysis.prune_cache(_missing_for_good, sync_conflict), committed
    fn prune(&mut self) -> Result<i64, Error> {
        let platform = library::collection::sys_platform().to_string();
        let mut gone = |p: &str| library::collection::missing_for_good(p, &platform).map_err(|e| format!("{e:?}").into());
        let mut conflict = |p: &str| library::collection::sync_conflict(p, cfg!(windows)).map_err(|e| format!("{e:?}").into());
        if self.cache.is_none() {
            let mut c = Con::open(&host::home().join("cache.db")).map_err(sql)?;
            store::ensure_schema(&mut c, CACHE_VERSION).map_err(un)?;
            self.cache = Some(c);
        }
        let c = self.cache.as_mut().unwrap();
        let n = store::prune(c, CACHE_VERSION, &mut gone, &mut conflict).map_err(un)?;
        c.commit().map_err(sql)?;
        self.cache = None; // the workers write to the cache from here on
        Ok(n as i64)
    }

    fn start(&mut self, jobs: &[(String, Value)], workers: usize) -> Result<(), Error> {
        if !self.analyse {
            return not_here("tracks to analyse");
        }
        start_pool(self, jobs, workers)
    }

    fn next(&mut self, _done: usize, _total: usize, _t0: f64) -> Result<Next, Error> {
        next_row(self)
    }

    fn stop(&mut self) -> Result<(), Error> {
        self.close()
    }

    fn close(&mut self) -> Result<(), Error> {
        #[cfg(feature = "tf")]
        if let Pool::Threads { thread, .. } = &mut self.pool
            && let Some(t) = thread.take()
        {
            let _ = t.join();
        }
        self.pool = Pool::Off;
        Ok(())
    }

    fn is_interrupt(&self, e: &Error) -> bool {
        matches!(e, Error::Raised(b) if b.downcast_ref::<Interrupted>().is_some())
    }

    /// held("genre"): the paths whose genre is held
    fn held_genre(&mut self) -> Result<HashSet<String>, Error> {
        if !db_path().exists() {
            return Ok(HashSet::new());
        }
        let mut c = hold_db()?; // _hold_db: the tables made if not there yet (a library only the binary has scanned)
        let held = colledit::held(&mut c, "genre")?.into_iter().filter_map(|v| match v { Value::Text(s) => Some(s), _ => None }).collect();
        c.commit().map_err(sql)?;
        Ok(held)
    }

    fn write_tags_py(&mut self, _row: &colledit::Row, _fields: &[String], _held: &HashSet<String>) -> Result<Value, Error> {
        not_here("tags crates/tags can't write")
    }

    /// Path(p).stat()'s error
    fn stat_py(&mut self, p: &str) -> Result<(i64, i64), Error> {
        Err(Error::Py(format!("FileNotFoundError: [Errno 2] No such file or directory: {}", crate::argparse::py_repr(p))))
    }

    fn multi_genre_py(&mut self, _row: &colledit::Row) -> Result<Value, Error> {
        not_here("multi_genre")
    }

    /// hype.compute(con), a SystemExit logged
    fn hype(&mut self) -> Result<(), Error> {
        match hype_compute(unsafe { &mut *self.con }) {
            Ok(_) => Ok(()),
            Err(e) => match system_exit(&e) {
                Some(m) => {
                    host::log(&format!("(hype not scored: {m})"));
                    Ok(())
                }
                None => Err(e),
            },
        }
    }

    fn export_csv(&mut self) -> Result<(), Error> {
        let Some(path) = &self.csv else { return Ok(()) };
        let csv = library::collection::export_csv_text(unsafe { &mut *self.con })?;
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(path, csv)?;
        host::log(&format!("Spreadsheet: {}", path.display()));
        Ok(())
    }

    fn summary_py(&mut self) -> Result<Json, Error> {
        not_here("summary")
    }

    fn apply_manual_py(&mut self) -> Result<(), Error> {
        not_here("apply_manual")
    }
}

#[cfg(not(feature = "tf"))]
fn start_pool(_h: &mut Hooks, _jobs: &[(String, Value)], _workers: usize) -> Result<(), Error> {
    super::not_built("TensorFlow")
}

#[cfg(not(feature = "tf"))]
fn next_row(_h: &mut Hooks) -> Result<Next, Error> {
    not_here("tracks to analyse")
}

#[cfg(feature = "tf")]
fn job_json(j: &(String, Value)) -> Json {
    Json::List(vec![Json::Str(j.0.clone()), match &j.1 {
        Value::Int(i) => Json::Int(*i),
        Value::Real(f) => Json::Float(*f),
        _ => Json::Null,
    }])
}

#[cfg(feature = "tf")]
fn start_pool(h: &mut Hooks, jobs: &[(String, Value)], workers: usize) -> Result<(), Error> {
    let jobs: Vec<Json> = jobs.iter().map(job_json).collect();
    h.pool = if workers <= 1 {
        Pool::Here { jobs, next: 0 }
    } else {
        let (tx, rx) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            crate::workers::imap_unordered("scan", &jobs, workers, |r| tx.send(r)).unwrap_or(false)
        });
        Pool::Threads { rx, thread: Some(thread) }
    };
    Ok(())
}

fn interrupted<T>() -> Result<T, Error> {
    Err(Error::Raised(Box::new(Interrupted)))
}

#[cfg(feature = "tf")]
fn next_row(h: &mut Hooks) -> Result<Next, Error> {
    use std::sync::mpsc::RecvTimeoutError;
    let r = match &mut h.pool {
        Pool::Off => return not_here("the pool not started"),
        Pool::Here { jobs, next } => {
            if crate::workers::stopped() {
                return interrupted();
            }
            if *next >= jobs.len() {
                return Ok(Next::End);
            }
            *next += 1;
            scan_job(&jobs[*next - 1])
        }
        Pool::Threads { rx, .. } => loop {
            if crate::workers::stopped() {
                return interrupted();
            }
            match rx.recv_timeout(std::time::Duration::from_millis(100)) {
                Ok(r) => break r,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    return if crate::workers::stopped() { interrupted() } else { Ok(Next::End) };
                }
            }
        },
    };
    Ok(Next::Row(row_of(&r)?))
}

/// A result row (JSON) as the scan loop's Row.
pub(super) fn row_of(j: &Json) -> Result<colledit::Row, Error> {
    let Json::Object(o) = j else { return not_here("a result that isn't a row") };
    let mut v = vec![];
    for (k, x) in o {
        v.push((k.clone(), match x {
            Json::Null => Value::Null,
            Json::Bool(b) => Value::Int(*b as i64),
            Json::Int(i) => Value::Int(*i),
            Json::Float(f) => Value::Real(*f),
            Json::Str(s) => Value::Text(s.clone()),
            _ => return not_here("a row value that isn't plain"),
        }));
    }
    Ok(colledit::Row(v))
}

#[cfg(feature = "tf")]
thread_local! {
    static ANALYZER: std::cell::RefCell<Option<Result<super::analyze::Analyzer, String>>> = const { std::cell::RefCell::new(None) };
}

/// collection._scan_one(job), the worker's job: [path, Traktor's BPM or None] → the row (to_row), or its error row.
#[cfg(feature = "tf")]
pub fn scan_job(j: &Json) -> Json {
    let (path, bpm) = match j {
        Json::List(l) if l.len() == 2 => (match &l[0] { Json::Str(s) => s.clone(), _ => String::new() }, jnum(&l[1])),
        _ => (String::new(), None),
    };
    let got = analysed(&path, bpm, None);
    job_row(&path, &got)
}

/// analyze_file(path, timeline=False, genre_bpm=...) in this process's Analyzer (a tempo view's with `view`; a mix with
/// its groove and headline): the result, or the error as f"{type(err).__name__}: {err}".
#[cfg(feature = "tf")]
pub(super) fn analysed(path: &str, genre_bpm: Option<f64>, view: Option<&super::analyze::View>) -> Result<Json, String> {
    if let Some(r) = super::stand_in(path) {
        return Ok(r);
    }
    ANALYZER.with(|a| {
        let mut a = a.borrow_mut();
        if a.is_none() {
            *a = Some(super::analyze::Analyzer::new().map_err(|e| err_text(&e)));
        }
        let an = a.as_ref().unwrap().as_ref().map_err(Clone::clone)?;
        let r = match view {
            None => an.analyze(path, None, false, genre_bpm, false),
            Some(v) => an.analyze_view(path, v),
        };
        match r {
            Ok(Ok(super::analyze::Analysed::Done(r))) => Ok(r),
            Ok(Ok(super::analyze::Analysed::Mix(mx))) => {
                // analyze_file(path, timeline=False, genre_bpm=...) of a mix: the groove and its headline
                let args = super::mix::Args { tracklist: None, highlights: 0, clip_seconds: 40.0, clip_mood: 0.0,
                                              standalone: true, separate: false, multi: true, solo: true, near_db: 12.0 };
                super::mix::steps(an, *mx, &args, &|_: &str| {}).map_err(|e| err_text(&e))
            }
            Ok(Err(super::analyze::Raised(t, m))) => Err(format!("{t}: {m}")),
            Err(e) => Err(err_text(&e)),
        }
    })
}

/// to_row(path, result, None), or to_row(path, None, error), as a job's row; {path, error} when even that fails.
#[cfg(feature = "tf")]
pub(super) fn job_row(path: &str, got: &Result<Json, String>) -> Json {
    let moods: Vec<String> = ["aggressive", "happy", "party", "relaxed", "sad"].iter().map(|s| s.to_string()).collect();
    let voice: Vec<String> = ["vocals", "vocal_share"].iter().map(|s| s.to_string()).collect();
    let row = match got {
        Ok(r) => {
            let mode = super::analyze::scan_mode();
            library::collection::to_row(path, Some(r), None, &mode, &moods, &voice, cfg!(windows))
        }
        Err(e) => library::collection::to_row(path, None, Some(e), "starter", &moods, &voice, cfg!(windows)),
    };
    match row {
        Ok(cols) => Json::Object(cols),
        Err(e) => Json::Object(vec![("path".into(), Json::Str(path.into())),
                                    ("error".into(), Json::Str(match got { Err(m) => m.clone(), Ok(_) => err_text(&e) }))]),
    }
}

/// `f"{type(err).__name__}: {err}"` as near as Rust's errors tell it.
#[cfg(feature = "tf")]
pub(super) fn err_text(e: &Error) -> String {
    match e {
        Error::Py(m) => m.clone(),
        Error::Io(e) => format!("OSError: {e}"),
        e => format!("RuntimeError: {e:?}"),
    }
}

/// What the scan reads before it starts.
pub(super) struct Reads {
    pub dj: Result<DjTracks, Error>,
    pub left_out: Option<String>,
    pub rec: Vec<String>,
    pub info: TkInfo,
    pub info_log: Option<String>,
}

/// A read before the scan: Ok, a SystemExit kept for when Python would raise it, or any other error said now
/// (fail.rs; before stage 15-4b every other error was the stored-value ValueError, which hid e.g. a Traktor folder
/// whose name isn't UTF-8).
pub(super) fn kept<T>(r: Result<T, Error>) -> Result<Result<T, Error>, Error> {
    match r {
        Ok(v) => Ok(Ok(v)),
        Err(e) if system_exit(&e).is_some() => Ok(Err(e)),
        Err(e) => Err(e),
    }
}

/// What library.dj_app_tracks catches for the app that isn't the chosen one (SystemExit, OSError, ValueError), as
/// str(err) says it; any other error passes through.
fn left_out_why(e: &Error) -> Option<String> {
    match e {
        Error::Py(m) => ["SystemExit: ", "ValueError: ", "OSError: "].iter().find_map(|p| m.strip_prefix(p)).map(str::to_string),
        Error::Io(e) => Some(crate::fail::os_text(e)),
        _ => None,
    }
}

/// library.dj_app_tracks(nml): Traktor's tracks and Rekordbox's, and the apps that are here (given, chosen in Setup or
/// found) but couldn't be read (their tracks unknown, so scan forgets nothing for not being listed); the chosen app's
/// SystemExit raised (kept for the hook), the other one left out with a line ("Scan: <app> left out (...)"). A
/// Rekordbox found but unreadable is left out too, as in Python (it failed the whole scan before 2.0's 15-10).
pub(super) fn dj_tracks(nml: Option<&str>) -> Result<(Result<DjTracks, Error>, Option<String>), Error> {
    let rb_chosen = tk::app()? == "rekordbox";
    let exts: Vec<String> = crate::media::AUDIO_EXTS.iter().map(|s| s.to_string()).collect();
    let mut apps = vec![];
    let mut all: HashSet<String> = HashSet::new();
    let mut missing = 0i64;
    let mut left_out = None;
    let mut unread = vec![];
    let found = tk::find_collection(nml);
    let tk_found = found.is_ok();
    match found.and_then(|p| library::traktor::collection_tracks(&p, &exts).map(|v| (p, v))) {
        Ok((path, (files, m))) => {
            apps.push(format!("Traktor {}", path.display()));
            for f in &files {
                all.insert(library::pathpy::path_str(f, library::pathpy::WIN)?);
            }
            missing += m as i64;
        }
        Err(e) if !rb_chosen => return if system_exit(&e).is_some() { Ok((Err(e), None)) } else { Err(e) },
        Err(e) => {
            let Some(why) = left_out_why(&e) else { return Err(e) };
            left_out = Some(format!("Scan: Traktor left out ({why})"));
            // traktor's _here: the collection given, chosen in Setup, or found (only its reading failed)
            if tk_found || nml.is_some_and(|s| !s.is_empty())
                || matches!(library::find::chosen_collection(&tk::settings()), Ok(Some(_))) {
                unread.push("Traktor".to_string());
            }
        }
    }
    match rb_source(None) {
        Ok(Ok(src)) => {
            apps.push(format!("Rekordbox {}", src.path.display()));
            let smp = rbsync::sampler()?;
            let live: HashSet<&str> = src.live.iter().map(|l| l.0.as_str()).collect();
            for (_, p, _) in &src.live {
                if !rbsync::in_sampler(p, &smp) {
                    all.insert(library::pathpy::path_str(p, library::pathpy::WIN)?);
                }
            }
            for t in &src.rows.tracks {
                let id = rb_text(rb_val(t, "id"))?;
                missing += (!live.contains(id.as_str()) && rb_val(t, "path").truthy()) as i64;
            }
        }
        Ok(Err(m)) if rb_chosen => return Ok((Err(Error::Py(format!("SystemExit: {m}"))), left_out)),
        Err(e) if rb_chosen => return Err(e),
        Ok(Err(m)) => {
            // not found: here only when chosen in Setup (and gone from there)
            left_out = Some(format!("Scan: Rekordbox left out ({m})"));
            if matches!(library::find::chosen_database(&tk::settings()), Ok(Some(_))) {
                unread.push("Rekordbox".to_string());
            }
        }
        Err(e) => {
            // found, but its master.db couldn't be read
            let Some(why) = left_out_why(&e) else { return Err(e) };
            left_out = Some(format!("Scan: Rekordbox left out ({why})"));
            unread.push("Rekordbox".to_string());
        }
    }
    Ok((Ok((apps, all.into_iter().collect(), missing, unread)), left_out))
}

/// load_traktor_info(nml): the chosen app's BPM (folded) and key per path (library.track_info: Traktor's, or
/// Rekordbox's from master.db), the hand BPMs over them; or the line said when it can't be read.
pub(super) fn traktor_info(con: &mut Con, nml: Option<&str>) -> Result<(TkInfo, Option<String>), Error> {
    let got = if tk::app()? == "rekordbox" {
        match rb_source(None)? {
            Ok(src) => Ok(library::rekordbox::track_info(&src.rows, cfg!(windows)).or_else(|_| bad_value())?),
            Err(m) => return Ok((vec![], Some(format!("(Rekordbox's BPM/key not used: {m})")))),
        }
    } else {
        kept(tk::find_collection(nml).and_then(|n| library::traktor::track_info(&n)))?
    };
    let info = match got {
        Ok(i) => i,
        Err(e) => return Ok((vec![], system_exit(&e).map(|m| format!("(Traktor's BPM/key not used: {m})")))),
    };
    let info: TkInfo = info.into_iter()
        .map(|(p, (b, c))| (p, b.map_or(Value::Null, Value::Real), c.map_or(Value::Null, Value::Text))).collect();
    let mut hand: Vec<(String, String)> = vec![];
    for (p, f) in edit_manual(con)? {
        match f.into_iter().find(|x| x.0 == "bpm").map(|x| x.1) {
            None => {}
            Some(Json::Str(s)) => hand.push((p, s)),
            Some(_) => return bad_value(), // a hand BPM that isn't text: the binding's own error
        }
    }
    let out = scanloop::traktor_info(&info, &hand, bpm_env("TRACK_ANALYZER_BPM_MIN", 85.0)?, bpm_env("TRACK_ANALYZER_BPM_MAX", 220.0)?);
    Ok((out.or_else(|_| bad_value())?, None))
}

/// Everything the scan reads, before it starts: the DJ apps' tracks (with `use_traktor`), the recordings folders,
/// Traktor's BPM and key.
pub(super) fn reads(con: &mut Con, nml: Option<&str>, use_traktor: bool, include_recordings: bool) -> Result<Reads, Error> {
    let (dj, left_out) = if use_traktor { dj_tracks(nml)? } else { (not_here("the DJ apps"), None) };
    let rec = if include_recordings {
        vec![]
    } else {
        let r = kept(library::find::recording_dirs(&tk::settings(), nml, &["Browser.Dir.Recordings".into(), "Browser.Dir.Loops".into()]))?;
        let Ok(r) = r else { return bad_value() };
        r
    };
    let (info, info_log) = traktor_info(con, nml)?;
    Ok(Reads { dj, left_out, rec, info, info_log })
}
