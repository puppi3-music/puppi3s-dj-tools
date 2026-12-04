//! The host layer the crates' hooks need when the binary runs a command itself (docs/RUST.md stage 14-2): store's
//! [`Sql`] on rusqlite with Python sqlite3's transactions, the data folder and its files, logging as `analysis.log`
//! does it.

use rusqlite::types::{ToSqlOutput, ValueRef};
use std::path::{Path, PathBuf};
use store::{BoxError, Sql, Value};

/// A connection opened as `sqlite3.connect(path)` opens one (Python 3.11, isolation_level ""): an implicit BEGIN
/// before INSERT/UPDATE/DELETE/REPLACE, kept until `commit`. Dropped without `commit`, the open transaction is rolled
/// back, as when Python's process ends without one.
pub struct Con(pub rusqlite::Connection);

impl Con {
    pub fn open(path: &Path) -> Result<Con, BoxError> {
        Ok(Con(rusqlite::Connection::open(path)?))
    }

    fn begin_if_dml(&mut self, sql: &str) -> Result<(), BoxError> {
        let head: String = sql.trim_start().chars().take(7).collect::<String>().to_ascii_uppercase();
        let dml = ["INSERT", "UPDATE", "DELETE", "REPLACE"].iter().any(|k| head.starts_with(k));
        if dml && self.0.is_autocommit() {
            self.0.execute_batch("BEGIN")?;
        }
        Ok(())
    }
}

struct P<'a>(&'a Value);

impl rusqlite::ToSql for P<'_> {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(match self.0 {
            Value::Null => ToSqlOutput::Borrowed(ValueRef::Null),
            Value::Int(i) => ToSqlOutput::Borrowed(ValueRef::Integer(*i)),
            Value::Real(x) => ToSqlOutput::Borrowed(ValueRef::Real(*x)),
            Value::Text(s) => ToSqlOutput::Borrowed(ValueRef::Text(s.as_bytes())),
            Value::Blob(b) => ToSqlOutput::Borrowed(ValueRef::Blob(b)),
        })
    }
}

fn value(v: ValueRef<'_>) -> Result<Value, BoxError> {
    Ok(match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::Int(i),
        ValueRef::Real(x) => Value::Real(x),
        // Python's sqlite3 decodes TEXT as UTF-8 and raises on bad bytes
        ValueRef::Text(t) => Value::Text(String::from_utf8(t.to_vec())?),
        ValueRef::Blob(b) => Value::Blob(b.to_vec()),
    })
}

impl Sql for Con {
    fn execute(&mut self, sql: &str, params: &[Value]) -> Result<(), BoxError> {
        self.begin_if_dml(sql)?;
        let mut st = self.0.prepare(sql)?;
        let ps: Vec<P> = params.iter().map(P).collect();
        let mut rows = st.query(rusqlite::params_from_iter(ps.iter()))?;
        while rows.next()?.is_some() {}
        Ok(())
    }

    fn query(&mut self, sql: &str, params: &[Value]) -> Result<Vec<Vec<Value>>, BoxError> {
        self.begin_if_dml(sql)?;
        let mut st = self.0.prepare(sql)?;
        let n = st.column_count();
        let ps: Vec<P> = params.iter().map(P).collect();
        let mut rows = st.query(rusqlite::params_from_iter(ps.iter()))?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            out.push((0..n).map(|i| value(r.get_ref(i)?)).collect::<Result<_, BoxError>>()?);
        }
        Ok(out)
    }

    fn commit(&mut self) -> Result<(), BoxError> {
        if !self.0.is_autocommit() {
            self.0.execute_batch("COMMIT")?;
        }
        Ok(())
    }
}

/// The app folder (the Python package's `parents[2]`): the one holding `resources/` (docs/RUST.md stage 15-6), found
/// from the binary: `bin/<system>/..` in the release zip, `target/<profile>/..` in a checkout. Else (a test binary in
/// `target/<profile>/deps/`, another `CARGO_TARGET_DIR`) the checkout it was built from.
pub fn project() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        std::env::current_exe().ok().and_then(|e| app_of(&e)).unwrap_or_else(|| {
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            library::pathpy::canonical(&root).unwrap_or(root)
        })
    })
    .clone()
}

/// The app folder of a binary at `exe` (its links followed): the nearest of its 3 parent folders with
/// resources/dj_genres.json.
fn app_of(exe: &Path) -> Option<PathBuf> {
    let exe = library::pathpy::canonical(exe)?;
    exe.ancestors().skip(1).take(3).find(|d| d.join("resources").join("dj_genres.json").is_file()).map(Path::to_path_buf)
}

/// The app's shipped files: the page (web/), dj_genres.json, the starter models and the key model's weights (starter/).
pub fn resources() -> PathBuf {
    project().join("resources")
}

/// analysis.HOME as Python spells it.
pub fn home() -> PathBuf {
    PathBuf::from(crate::home())
}

/// analysis.log: a line on stderr.
pub fn log(m: &str) {
    eprintln!("{m}");
}

/// The environment variable the web server's jobs run the binary with (jobs.py's `python -m dj_track_analyzer.jobs`).
pub const JOB_ENV: &str = "DJTA_JOB";
/// jobs.ERROR_MARK: a job's last line when it stops with a message.
pub const ERROR_MARK: &str = "\x1eTRACK-ANALYZER-ERROR ";

/// This run is a job of the web page.
pub fn job_mode() -> bool {
    std::env::var(JOB_ENV).as_deref() == Ok("1")
}

/// SystemExit(msg) at the end of a run: the message on stderr, in a job as jobs.py's marked line.
pub fn exit_message(m: &str) {
    if job_mode() {
        eprintln!("{ERROR_MARK}{}", store::pyjson::dumps(&store::pyjson::Json::Str(m.into())));
    } else {
        log(m);
    }
}

/// cli.lower_priority(): Windows, below-normal priority for this command and the workers it starts (they inherit it),
/// so a scan using every core leaves the computer usable. Only the order Windows hands out CPU time changes, not
/// results. The web page keeps normal priority (main calls this for every command but `web`).
#[cfg(windows)]
pub fn lower_priority() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn SetPriorityClass(process: *mut std::ffi::c_void, class: u32) -> i32;
    }
    const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x4000;
    // SAFETY: the current process's pseudo-handle, never closed
    if unsafe { SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS) } == 0 {
        let e = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        log(&format!("(couldn't lower this command's priority: Windows error {e})"));
    }
}

/// Python's KeyboardInterrupt left uncaught (Ctrl-C, or Stop on the page): what's done is saved, exit 130. In a job,
/// jobs.py's "Stopped." line.
pub fn exit_interrupted() -> ! {
    if job_mode() {
        eprintln!("{ERROR_MARK}\"Stopped.\"");
    } else {
        log("KeyboardInterrupt");
    }
    std::process::exit(130)
}

/// In a job, a Ctrl-C the command doesn't catch ends it as jobs.py's does: the "Stopped." line, exit 130 (a command
/// that saves what it has on Ctrl-C sets its own handler later, `workers::catch_ctrl_c`).
pub fn job_signals() {
    #[cfg(unix)]
    if job_mode() {
        extern "C" fn stopped(_: libc::c_int) {
            const LINE: &[u8] = b"\x1eTRACK-ANALYZER-ERROR \"Stopped.\"\n";
            unsafe {
                libc::write(2, LINE.as_ptr() as *const libc::c_void, LINE.len());
                libc::_exit(130);
            }
        }
        unsafe {
            libc::signal(libc::SIGINT, stopped as *const () as libc::sighandler_t);
        }
    }
    // Windows: Ctrl-C or the page's Ctrl-Break (jobs.child_signals) the same way
    #[cfg(windows)]
    if job_mode() {
        unsafe extern "system" fn stopped(event: u32) -> i32 {
            use crate::workers::console;
            if event != console::CTRL_C && event != console::CTRL_BREAK {
                return 0;
            }
            use std::io::Write;
            let mut e = std::io::stderr().lock();
            let _ = e.write_all(b"\x1eTRACK-ANALYZER-ERROR \"Stopped.\"\n");
            let _ = e.flush();
            unsafe { libc::_exit(130) }
        }
        // SAFETY: registers a handler; it writes one line and ends the process
        unsafe {
            crate::workers::console::SetConsoleCtrlHandler(Some(stopped), 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The app folder of a binary: the zip's bin/<system>/ and a checkout's target/<profile>/, not a folder without
    /// resources/ (stage 15-6).
    #[test]
    fn the_app_folder_is_found_from_the_binary() {
        let root = std::env::temp_dir().join(format!("djta-appdir-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let root = library::pathpy::canonical(&root).unwrap(); // macOS' temp folder is behind a link
        for (app, exe) in [("zip", "bin/macos-arm64/dj-track-analyzer"), ("checkout", "target/release/dj-track-analyzer")] {
            let a = root.join(app);
            std::fs::create_dir_all(a.join("resources")).unwrap();
            std::fs::write(a.join("resources/dj_genres.json"), b"{}").unwrap();
            std::fs::create_dir_all(a.join(exe).parent().unwrap()).unwrap();
            std::fs::write(a.join(exe), b"").unwrap();
            assert_eq!(app_of(&a.join(exe)), Some(a.clone()), "{exe}");
        }
        let lone = root.join("elsewhere/bin/x/dj-track-analyzer");
        std::fs::create_dir_all(lone.parent().unwrap()).unwrap();
        std::fs::write(&lone, b"").unwrap();
        assert_eq!(app_of(&lone), None);
        assert_eq!(app_of(&root.join("missing/dj-track-analyzer")), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn writes_wait_for_commit_as_in_python_sqlite3() {
        let dir = std::env::temp_dir().join(format!("djta-host-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.db");
        let _ = std::fs::remove_file(&p);
        let mut c = Con::open(&p).unwrap();
        c.execute("CREATE TABLE t (a TEXT)", &[]).unwrap(); // DDL: no implicit transaction
        c.execute("INSERT INTO t VALUES (?)", &[Value::Text("x".into())]).unwrap();
        drop(c); // no commit: rolled back
        let mut c = Con::open(&p).unwrap();
        assert_eq!(c.query("SELECT COUNT(*) FROM t", &[]).unwrap(), vec![vec![Value::Int(0)]]);
        c.execute("  insert INTO t VALUES (?)", &[Value::Blob(vec![1, 2])]).unwrap();
        c.commit().unwrap();
        drop(c);
        let mut c = Con::open(&p).unwrap();
        assert_eq!(c.query("SELECT a FROM t", &[]).unwrap(), vec![vec![Value::Blob(vec![1, 2])]]);
        drop(c); // Windows doesn't delete an open file
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// Whether Python's stdout writes a lone surrogate (a name that isn't UTF-8) as its byte instead of raising
/// UnicodeEncodeError: CPython 3.11 picks surrogateescape for stdout in UTF-8 mode (PYTHONUTF8=1) or when LC_CTYPE is
/// C, POSIX or a C.UTF-8 coercion target, as setlocale(LC_CTYPE, "") gives it (a locale that isn't installed is C).
pub fn py_stdout_escapes() -> bool {
    if let Ok(v) = std::env::var("PYTHONIOENCODING")
        && let Some((_, errors)) = v.split_once(':')
        && !errors.is_empty()
    {
        return errors == "surrogateescape";
    }
    match std::env::var("PYTHONUTF8").as_deref() {
        Ok("1") => return true,
        Ok("0") => {}
        _ => {}
    }
    #[cfg(unix)]
    {
        // SAFETY: setlocale with a NUL-terminated name; the result read before any other locale call
        let name = unsafe {
            let p = libc::setlocale(libc::LC_CTYPE, c"".as_ptr());
            let n = if p.is_null() { "C".to_string() } else { std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned() };
            libc::setlocale(libc::LC_CTYPE, c"C".as_ptr());
            n
        };
        matches!(name.as_str(), "C" | "POSIX" | "C.UTF-8" | "C.utf8" | "UTF-8")
    }
    #[cfg(not(unix))]
    false
}
