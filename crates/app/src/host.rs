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
/// resources/dj_genres.json, or in the macOS app (stage 15b-3: the binaries in `Contents/MacOS/`) `Contents/Resources/`.
fn app_of(exe: &Path) -> Option<PathBuf> {
    let exe = library::pathpy::canonical(exe)?;
    let has = |d: &Path| d.join("resources").join("dj_genres.json").is_file();
    let bundle = exe.parent().filter(|d| d.file_name().is_some_and(|n| n == "MacOS"))
        .and_then(Path::parent).map(|c| c.join("Resources")).filter(|r| has(r));
    bundle.or_else(|| exe.ancestors().skip(1).take(3).find(|d| has(d)).map(Path::to_path_buf))
}

/// The app's shipped files: the page (web/), dj_genres.json, the starter models and the key model's weights (starter/).
pub fn resources() -> PathBuf {
    project().join("resources")
}

/// analysis.HOME as Python spells it.
pub fn home() -> PathBuf {
    PathBuf::from(crate::home())
}

/// A git checkout (`.git` in the app folder or its parent): it keeps its own `data/` and `logs/` for development
/// (docs/RUST.md stage 15b). A zip or an installed copy keeps them in the per-user folder.
pub fn checkout() -> bool {
    let app = project();
    [Some(app.as_path()), app.parent()].into_iter().flatten().any(|d| d.join(".git").exists())
}

/// The per-user data folder (docs/RUST.md stage 15b): `%LOCALAPPDATA%\Puppi3's Track Analyzer` on Windows,
/// `~/Library/Application Support/Puppi3's Track Analyzer` on macOS, `$XDG_DATA_HOME/puppi3s-track-analyzer` (else
/// `~/.local/share/…`) on Linux. None without the variables that place it.
pub fn user_home() -> Option<PathBuf> {
    user_home_from(std::env::consts::OS, |k| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from))
}

fn user_home_from(os: &str, var: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    match os {
        "windows" => var("LOCALAPPDATA").or_else(|| var("USERPROFILE").map(|h| h.join("AppData").join("Local")))
            .map(|d| d.join("Puppi3's Track Analyzer")),
        "macos" => var("HOME").map(|h| h.join("Library").join("Application Support").join("Puppi3's Track Analyzer")),
        // has_root: the spec's absolute path, also where the unit test runs on Windows (no drive letter)
        _ => var("XDG_DATA_HOME").filter(|d| d.has_root()).or_else(|| var("HOME").map(|h| h.join(".local").join("share")))
            .map(|d| d.join("puppi3s-track-analyzer")),
    }
}

/// The data folder when TRACK_ANALYZER_HOME isn't set: a checkout's `data/`; else the per-user folder, but the app
/// folder's `data/` while that hasn't moved yet (`settle_home` couldn't move it: a file in use, a full disk), so a
/// failed move never shows an empty app.
pub fn default_home() -> PathBuf {
    let old = project().join("data");
    if checkout() {
        return old;
    }
    match user_home() {
        Some(user) if !(old.is_dir() && !has_entries(&user)) => user,
        _ => old,
    }
}

/// Saved run output (the `--logs` default): a checkout's own `logs/`, else `logs/` in the data folder.
pub fn logs() -> PathBuf {
    if checkout() { project().join("logs") } else { home().join("logs") }
}

fn has_entries(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut r| r.next().is_some())
}

/// The one-time move (docs/RUST.md stage 15b): a zip's `data/` (1.x kept it in the app folder) goes to the per-user
/// folder, and the zip's `logs/` into its `logs/`, with a line on stderr. Not for a checkout, nor with
/// TRACK_ANALYZER_HOME set.
pub fn settle_home() {
    if std::env::var_os("TRACK_ANALYZER_HOME").is_some() || checkout() {
        return;
    }
    if let Some(user) = user_home()
        && let Some(note) = settle_at(&project(), &user)
    {
        eprintln!("{note}");
    }
}

/// `settle_home` for the app folder `app` and the per-user folder `user`: what it did, or None when there was nothing
/// to do. `data/` moves only into a missing or empty `user`; otherwise both are left as they are (the note says
/// which one is used). Each file of `logs/` (but `.gitkeep`) moves into `user/logs` unless one of that name is there.
fn settle_at(app: &Path, user: &Path) -> Option<String> {
    let old = app.join("data");
    let mut notes = Vec::new();
    // what an earlier move copied whole but couldn't remove (a file in use) goes now, quietly if it still can't
    let marker = user.join(MOVED_FROM);
    if old.is_dir() && std::fs::read_to_string(&marker).is_ok_and(|m| m.trim_end() == old.to_string_lossy()) {
        if retry_in_use(|| std::fs::remove_dir_all(&old)).is_ok() {
            let _ = std::fs::remove_file(&marker);
            notes.push(format!("Removed what was left of {} (its data was moved to {} before).", old.display(), user.display()));
        }
    } else if old.is_dir() {
        if has_entries(user) {
            notes.push(format!("{} isn't used: the data folder is {} (move what you need from it by hand).",
                               old.display(), user.display()));
        } else {
            match move_dir(&old, user) {
                Ok(()) if old.exists() => {
                    // copied whole, but a file of the old folder is in use: the next start removes the rest
                    let _ = std::fs::write(&marker, old.to_string_lossy().as_bytes());
                    notes.push(format!("Moved the data folder from {} to {} (the app keeps its data per user now). Some \
                                        files of the old one are in use: the next start removes them.", old.display(), user.display()));
                }
                Ok(()) => notes.push(format!("Moved the data folder from {} to {} (the app keeps its data per user now).",
                                             old.display(), user.display())),
                Err(e) => notes.push(format!("Couldn't move the data folder from {} to {} ({e}): it stays where it is \
                                              for now, and the next start tries again.", old.display(), user.display())),
            }
        }
    }
    let logs = app.join("logs");
    if user.is_dir() && !old.is_dir() && logs.is_dir() {
        let to = user.join("logs");
        let mut moved = 0;
        for e in std::fs::read_dir(&logs).into_iter().flatten().flatten() {
            let name = e.file_name();
            if name == ".gitkeep" || to.join(&name).exists() {
                continue;
            }
            if std::fs::create_dir_all(&to).is_ok() && move_any(&e.path(), &to.join(&name)).is_ok() {
                moved += 1;
            }
        }
        if moved > 0 {
            notes.push(format!("Moved {moved} saved run file{} from {} to {}.", if moved == 1 { "" } else { "s" },
                               logs.display(), to.display()));
        }
    }
    (!notes.is_empty()).then(|| notes.join("\n"))
}

/// Moves the folder `from` to `to` (missing or empty): a rename, else (another drive) a copy into `to`'s
/// `.moving` sibling, renamed to `to` when whole, then `from` removed. A failed copy leaves `from` as it was.
fn move_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(p) = to.parent() {
        std::fs::create_dir_all(p)?;
    }
    if to.is_dir() {
        std::fs::remove_dir(to)?; // empty (checked by the caller)
    }
    if retry_in_use(|| std::fs::rename(from, to)).is_ok() {
        return Ok(());
    }
    let tmp = to.with_file_name(format!("{}.moving", to.file_name().unwrap_or_default().to_string_lossy()));
    let _ = std::fs::remove_dir_all(&tmp);
    if let Err(e) = copy_tree(from, &tmp).and_then(|()| retry_in_use(|| std::fs::rename(&tmp, to))) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    // the copy is whole: a file of the old folder that can't be removed (in use) only leaves it behind (settle_at
    // notes it, and the next start removes the rest)
    let _ = retry_in_use(|| std::fs::remove_dir_all(from));
    Ok(())
}

/// The file in the per-user folder naming an app folder's `data/` that was copied there whole but couldn't be
/// removed: the next start removes it (gate-fresh run 47542157331, Windows).
const MOVED_FROM: &str = ".moved-from";

/// `f` again while it fails because a file is in use, for up to about 5 s, on Windows: an antivirus scan or the
/// search indexer holds a file it just saw for a moment, which fails a rename or removal (Access denied, sharing or
/// lock violation). Elsewhere, or for another error (another drive), once.
fn retry_in_use<T>(mut f: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let mut tries = 0;
    loop {
        match f() {
            Err(e) if cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33)) && tries < 25 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            r => return r,
        }
    }
}

/// A file or folder moved to `to` (missing): a rename, else a copy and removal.
fn move_any(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    if from.is_dir() {
        return move_dir(from, to);
    }
    std::fs::copy(from, to)?;
    std::fs::remove_file(from)
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        let t = e.file_type()?;
        if t.is_dir() {
            copy_tree(&src, &dst)?;
        } else if t.is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(std::fs::read_link(&src)?, &dst)?;
            #[cfg(not(unix))]
            std::fs::copy(&src, &dst).map(|_| ())?;
        } else {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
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

    /// The per-user folder on each system (stage 15b), from the variables that place it.
    #[test]
    fn the_per_user_folder_follows_each_system() {
        let vars = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| PathBuf::from(v))
        };
        const WIN: &[(&str, &str)] = &[("LOCALAPPDATA", r"C:\Users\dj\AppData\Local"), ("USERPROFILE", r"C:\Users\dj")];
        assert_eq!(user_home_from("windows", vars(WIN)), Some(PathBuf::from(r"C:\Users\dj\AppData\Local").join("Puppi3's Track Analyzer")));
        assert_eq!(user_home_from("windows", vars(&[("USERPROFILE", r"C:\Users\dj")])),
                   Some(PathBuf::from(r"C:\Users\dj").join("AppData").join("Local").join("Puppi3's Track Analyzer")));
        assert_eq!(user_home_from("macos", vars(&[("HOME", "/Users/dj")])),
                   Some(PathBuf::from("/Users/dj/Library/Application Support/Puppi3's Track Analyzer")));
        assert_eq!(user_home_from("linux", vars(&[("HOME", "/home/dj")])), Some(PathBuf::from("/home/dj/.local/share/puppi3s-track-analyzer")));
        assert_eq!(user_home_from("linux", vars(&[("HOME", "/home/dj"), ("XDG_DATA_HOME", "/data/xdg")])),
                   Some(PathBuf::from("/data/xdg/puppi3s-track-analyzer")));
        // a relative XDG_DATA_HOME is ignored, as the spec says
        assert_eq!(user_home_from("linux", vars(&[("HOME", "/home/dj"), ("XDG_DATA_HOME", "xdg")])),
                   Some(PathBuf::from("/home/dj/.local/share/puppi3s-track-analyzer")));
        assert_eq!(user_home_from("linux", vars(&[])), None);
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("djta-settle-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn put(root: &Path, files: &[(&str, &str)]) {
        for (rel, text) in files {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
    }

    /// A zip's data/ moves to the missing (or empty) per-user folder whole, and its logs/ files follow into logs/
    /// (but .gitkeep); a second start has nothing to do (stage 15b).
    #[test]
    fn a_zips_data_folder_moves_to_the_per_user_folder_once() {
        for empty_user in [false, true] {
            let root = scratch(if empty_user { "empty" } else { "missing" });
            let (app, user) = (root.join("app"), root.join("Support").join("Puppi3's Track Analyzer"));
            put(&app, &[("data/settings.json", "{}"), ("data/models/m.pb", "net"), ("data/app-backups/1.5.0/update.json", "{}"),
                        ("logs/.gitkeep", ""), ("logs/mix.json", "{}"), ("logs/sets/a.json", "[]")]);
            if empty_user {
                std::fs::create_dir_all(&user).unwrap();
            }
            let note = settle_at(&app, &user).unwrap();
            assert!(note.contains("Moved the data folder from") && note.contains("Moved 2 saved run files"), "{note}");
            assert!(!app.join("data").exists() && app.join("logs/.gitkeep").exists());
            for rel in ["settings.json", "models/m.pb", "app-backups/1.5.0/update.json", "logs/mix.json", "logs/sets/a.json"] {
                assert!(user.join(rel).is_file(), "{rel}");
            }
            assert!(!user.join("logs/.gitkeep").exists());
            assert_eq!(settle_at(&app, &user), None);
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    /// A per-user folder already in use is never overwritten: the app folder's data/ stays and the note says which
    /// one is used; a logs/ file of a name already there stays too.
    #[test]
    fn a_used_per_user_folder_is_left_alone() {
        let root = scratch("used");
        let (app, user) = (root.join("app"), root.join("user"));
        put(&app, &[("data/settings.json", "old"), ("logs/mix.json", "old")]);
        put(&user, &[("settings.json", "new")]);
        let note = settle_at(&app, &user).unwrap();
        assert!(note.contains("isn't used: the data folder is"), "{note}");
        assert_eq!(std::fs::read_to_string(user.join("settings.json")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(app.join("data/settings.json")).unwrap(), "old");
        assert!(!user.join("logs").exists(), "logs/ waits while data/ hasn't moved");
        std::fs::remove_dir_all(app.join("data")).unwrap();
        put(&user, &[("logs/mix.json", "new")]);
        assert_eq!(settle_at(&app, &user), None);
        assert_eq!(std::fs::read_to_string(user.join("logs/mix.json")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(app.join("logs/mix.json")).unwrap(), "old");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A data/ copied whole whose removal failed (a file in use: gate-fresh run 47542157331 on Windows): the marker
    /// names it, so a later start removes it instead of saying "isn't used", and says nothing while it still can't.
    /// A marker naming another folder changes nothing.
    #[test]
    fn a_data_folder_left_after_its_copy_goes_at_the_next_start() {
        let root = scratch("leftover");
        let (app, user) = (root.join("app"), root.join("user"));
        put(&app, &[("data/models/m.pb", "net"), ("logs/mix.json", "{}")]);
        put(&user, &[("settings.json", "{}"), ("models/m.pb", "net")]);
        std::fs::write(user.join(MOVED_FROM), root.join("elsewhere/data").to_string_lossy().as_bytes()).unwrap();
        assert!(settle_at(&app, &user).unwrap().contains("isn't used"));
        std::fs::write(user.join(MOVED_FROM), app.join("data").to_string_lossy().as_bytes()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let ro = |m| std::fs::set_permissions(app.join("data/models"), std::fs::Permissions::from_mode(m)).unwrap();
            ro(0o555);
            let note = settle_at(&app, &user);
            ro(0o755);
            if unsafe { libc::geteuid() } != 0 {
                assert_eq!(note, None);
                assert!(user.join(MOVED_FROM).is_file() && app.join("data/models/m.pb").is_file());
            }
            put(&app, &[("data/models/m.pb", "net")]);
        }
        let note = settle_at(&app, &user).unwrap();
        assert!(note.contains("Removed what was left of") && note.contains("Moved 1 saved run file"), "{note}");
        assert!(!app.join("data").exists() && !user.join(MOVED_FROM).exists() && user.join("logs/mix.json").is_file());
        assert_eq!(settle_at(&app, &user), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The copy a move to another drive falls back to: the whole tree, links kept as links.
    #[test]
    fn the_cross_drive_copy_takes_the_whole_tree() {
        let root = scratch("copy");
        put(&root.join("from"), &[("a.txt", "a"), ("sub/deeper/b.db", "b")]);
        #[cfg(unix)]
        std::os::unix::fs::symlink("a.txt", root.join("from/link")).unwrap();
        copy_tree(&root.join("from"), &root.join("to")).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("to/sub/deeper/b.db")).unwrap(), "b");
        #[cfg(unix)]
        assert_eq!(std::fs::read_link(root.join("to/link")).unwrap(), PathBuf::from("a.txt"));
        std::fs::remove_dir_all(&root).unwrap();
    }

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
        // the macOS app (15b-3): the binaries in Contents/MacOS/, the app folder in Contents/Resources/
        let res = root.join("X.app/Contents/Resources");
        std::fs::create_dir_all(res.join("resources")).unwrap();
        std::fs::write(res.join("resources/dj_genres.json"), b"{}").unwrap();
        let mac = root.join("X.app/Contents/MacOS/dj-track-analyzer");
        std::fs::create_dir_all(mac.parent().unwrap()).unwrap();
        std::fs::write(&mac, b"").unwrap();
        assert_eq!(app_of(&mac), Some(res));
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
