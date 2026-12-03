//! `setup`, `install` and `update` (docs/RUST.md stage 14-5): analysis.download_models with check_rules, analysis's
//! install_rubberband, and update.py's update and undo (a release zip with its backup, a git clone's pull, the move
//! to the top of the clone, going back). The release list, the channel and the checks are webjobs.rs' (the update card).
//!
//! One difference from Python: model_files._fetch and update._download try Python's own urllib after curl fails; the
//! binary has no HTTP client and stops after curl's two tries (curl ships with macOS, Windows 10 and later, and the
//! Linux systems the app supports).

use super::webjobs::{self as wj, field, jstr};
use super::webread::{obj, s};
use super::zipread::Zip;
use super::*;
use std::collections::HashSet;

type Row = Vec<(String, Json)>;

/// update.PROTECTED: never written or removed by an update, whatever a zip holds.
const PROTECTED: [&str; 5] = ["data", "data-docker", "logs", ".venv", ".git"];
/// update.CACHES / LEFT_BEHIND: not moved when the app moves out of track-analyzer/.
const CACHES: [&str; 4] = ["__pycache__", ".pytest_cache", ".ruff_cache", ".mypy_cache"];
const RESTART_NOTE: &str = "Updated. The page starts again with the new version (it installs new packages first).";
/// analysis.RUBBERBAND_WINDOWS: Rubber Band's own Windows build, checked by its SHA-256.
const RUBBERBAND_WINDOWS: (&str, &str) = ("https://breakfastquay.com/files/releases/rubberband-4.0.0-gpl-executable-windows.zip",
                                          "f2d47fc64dbb42f6cc62edf7933ac4fa89d8f0ef8b9cf97b6afc263a7fe05644");

fn left_behind(n: &str) -> bool {
    CACHES.contains(&n) || n == ".venv"
}

fn put(r: &mut Row, k: &str, v: Json) {
    match r.iter_mut().find(|x| x.0 == k) {
        Some(x) => x.1 = v,
        None => r.push((k.to_string(), v)),
    }
}

fn get_k<'a>(r: &'a Row, k: &str) -> Option<&'a Json> {
    r.iter().find(|x| x.0 == k).map(|x| &x.1)
}

fn strs(v: &[String]) -> Json {
    Json::List(v.iter().map(s).collect())
}

fn ps(p: &Path) -> String {
    p.display().to_string()
}

/// time.strftime(fmt) for update.py's two formats: "%Y%m%d-%H%M%S" (stamp) and "%Y-%m-%d %H:%M:%S".
fn local_time(stamp: bool) -> String {
    let [y, mo, d, h, mi, se] = library::localtime::local_now();
    if stamp {
        format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{se:02}")
    } else {
        format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{se:02}")
    }
}

/// str(OSError) as Python words it for a call on `path`.
fn oserr(e: &std::io::Error, path: &Path) -> String {
    super::clips::os_text(e, &ps(path), None)
}

/// An exception Python leaves uncaught: its traceback's last line, exit code 1.
fn uncaught(line: &str) -> R {
    host::log(line);
    Ok(Done::Code(ExitCode::from(1)))
}

/// The command's errors: SystemExit as run() shows it, anything else as Python's uncaught traceback's last line
/// (never a hand-off: something may already be written).
fn finish(r: R) -> R {
    match r {
        Err(Error::Py(m)) if m.starts_with("SystemExit: ") => Err(Error::Py(m)),
        Err(Error::Py(m)) => uncaught(&m),
        Err(Error::Io(e)) => uncaught(&crate::web::py_os_error(&e)),
        Err(Error::Unsupported(m)) => uncaught(&format!("RuntimeError: {m}")),
        other => other,
    }
}

// ---- downloads ---------------------------------------------------------------------------------------------------

/// model_files._fetch(url, dest): curl, then curl over IPv4, resuming a `.part` (see the module's note on urllib).
pub(super) fn fetch(url: &str, dest: &Path) -> bool {
    let tmp = dest.with_file_name(format!("{}.part", dest.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())));
    let Some(curl) = wj::which(if cfg!(windows) { "curl.exe" } else { "curl" }) else { return false };
    for cmd in library::model_files::curl_attempts(&ps(&curl), &ps(&tmp), url) {
        let label = if cmd.iter().any(|a| a == "-4") { "curl -4" } else { "curl" };
        let ok = std::process::Command::new(&cmd[0]).args(&cmd[1..]).status().is_ok_and(|st| st.success());
        if ok && tmp.metadata().is_ok_and(|m| m.len() > 0) && std::fs::rename(&tmp, dest).is_ok() {
            return true;
        }
        host::log(&format!("    {label} failed, trying another way..."));
    }
    false
}

// ---- setup -------------------------------------------------------------------------------------------------------

/// cli.main's `setup`: analysis.download_models(maest), then check_rules.
pub(super) fn setup(ns: &Namespace) -> R {
    finish((|| {
        let maest = *get(ns, "no_maest") != Json::Bool(true);
        let folder = host::home().join("models");
        std::fs::create_dir_all(&folder)?;
        if maest {
            host::log("(includes the larger MAEST genre model, a few hundred MB; skip it with --no-maest)");
        }
        // TensorFlow's library, when none is found (stage 15-5b; a checkout has the .venv's, so nothing is said)
        if let Err(e) = super::tflib::ensure(&|m| host::log(m)) {
            host::log(&format!("\nCouldn't set up TensorFlow: {e}"));
            return Ok(Done::Code(ExitCode::from(1)));
        }
        let mut missing: Vec<(String, String)> = vec![];
        for (what, name, url) in library::model_files::plan(&folder, maest) {
            if what == "ok" {
                host::log(&format!("  ok        {name}"));
                continue;
            }
            host::log(&format!("  download  {name}"));
            if fetch(&url, &folder.join(&name)) {
                continue;
            }
            if what == "get" {
                missing.push((name, url));
            } else {
                host::log(&format!("    (optional model {name} unavailable; it will be skipped)"));
            }
        }
        if !missing.is_empty() {
            host::log("\nCouldn't reach essentia.upf.edu. Check that this opens in a browser:");
            host::log("  https://essentia.upf.edu/models/");
            host::log("If it does, download these files in the browser:");
            for (_, url) in &missing {
                host::log(&format!("  {url}"));
            }
            host::log(&format!("and move them into this folder:\n  {}\nthen run `uv run dj-track-analyzer setup` again to check.", ps(&folder)));
            return Ok(Done::Code(ExitCode::from(1)));
        }
        host::log(&format!("Models ready in {}", ps(&folder)));
        if let Some(l) = check_rules()? {
            host::log(&l);
        }
        Ok(Done::Code(ExitCode::SUCCESS))
    })())
}

// ---- install -----------------------------------------------------------------------------------------------------

/// cli.main's `install`: analysis.install_rubberband() (Windows: Rubber Band's own build into data/tools/rubberband;
/// elsewhere the package manager has it).
pub(super) fn install(_ns: &Namespace) -> R {
    finish((|| {
        if !cfg!(windows) {
            return tk::exit(format!("Install Rubber Band with: {}", library::clipcore::install_hint("rubberband")));
        }
        let (url, sha) = RUBBERBAND_WINDOWS;
        let dest = host::home().join("tools").join("rubberband");
        let tmp = std::env::temp_dir().join(format!("djta-rubberband-{}", std::process::id()));
        std::fs::create_dir_all(&tmp)?;
        let res = (|| -> Result<(), Error> {
            let z = tmp.join(url.rsplit('/').next().unwrap_or("rubberband.zip"));
            host::log(&format!("Downloading {url}"));
            if !fetch(url, &z) {
                return tk::exit("Couldn't download Rubber Band. Check the internet connection and try again.");
            }
            let got = library::model_files::sha256_file(&z)?;
            if got != sha {
                return tk::exit(format!("The Rubber Band download isn't the expected file (SHA-256 {got}); nothing installed."));
            }
            let zip = Zip::open(&z).map_err(Error::Py)?;
            let _ = std::fs::remove_dir_all(&dest);
            std::fs::create_dir_all(&dest)?;
            for i in zip.infos.iter().filter(|i| !i.is_dir()) {
                // the zip has one folder: rubberband.exe, its sndfile.dll, the licence
                let name = i.filename.rsplit('/').next().unwrap_or(&i.filename);
                if !name.is_empty() && name != ".." && name != "." {
                    std::fs::write(dest.join(name), zip.read(i).map_err(Error::Py)?)?;
                }
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&tmp);
        res?;
        let exe = super::webmedia::rubberband()?;
        host::log(&format!("Rubber Band installed: {exe}"));
        print_json(&obj(vec![("installed", s(exe))]));
        Ok(Done::Code(ExitCode::SUCCESS))
    })())
}

// ---- a release zip -----------------------------------------------------------------------------------------------

fn backups_dir() -> PathBuf {
    host::home().join("app-backups")
}

/// update.installed_version(app) for another folder (the clone's top after the move).
fn version_at(app: &Path) -> Result<String, Error> {
    static V: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"(?m)^version\s*=\s*"([^"]+)""#).unwrap());
    let text = read_text(&app.join("pyproject.toml"))?;
    match V.captures(&text) {
        Some(m) => Ok(m[1].to_string()),
        None => tk::exit("Can't tell which version this is: pyproject.toml has no version."),
    }
}

/// update._sha256(p)
fn sha256(p: &Path) -> Result<String, Error> {
    Ok(library::model_files::sha256_file(p)?)
}

/// update._download(rel): the release's zip in data/updates/, checked by its SHA-256.
fn download(rel: &Json) -> Result<PathBuf, Error> {
    let z = field(rel, "zip").cloned().unwrap_or(Json::Null);
    let (name, url) = (jstr(&z, "name"), jstr(&z, "url"));
    let want = match field(&z, "sha256") { Some(Json::Str(x)) if !x.is_empty() => Some(x.clone()), _ => None };
    let downloads = host::home().join("updates");
    std::fs::create_dir_all(&downloads)?;
    let dest = downloads.join(&name);
    if dest.exists() && want.as_ref().is_some_and(|w| sha256(&dest).is_ok_and(|g| &g == w)) {
        host::log(&format!("Already downloaded: {name}"));
        return Ok(dest);
    }
    let _ = std::fs::remove_file(&dest);
    host::log(&format!("Downloading {url}"));
    if !fetch(&url, &dest) {
        return tk::exit("Couldn't download the update. Check the internet connection and try again.");
    }
    if let Some(w) = want {
        let got = sha256(&dest)?;
        if got != w {
            let _ = std::fs::remove_file(&dest);
            return tk::exit(format!("The download isn't the file GitHub lists (SHA-256 {got}); nothing was changed."));
        }
        host::log("Download checked (SHA-256 matches).");
    }
    for old in std::fs::read_dir(&downloads)?.flatten() {
        // earlier releases' zips (and their unfinished .part files) aren't needed again
        if old.path().is_file() && old.file_name().to_string_lossy() != name {
            let _ = std::fs::remove_file(old.path());
        }
    }
    Ok(dest)
}

/// update.read_zip(path): the release's files {path inside the app folder: entry}, in a dict's order (a name given
/// twice keeps its first place, its last entry). Refuses a zip that isn't one app folder, or would write outside it.
fn read_zip(path: &Path) -> Result<(Zip, Vec<(String, usize)>), Error> {
    let zip = Zip::open(path).map_err(Error::Py)?;
    let infos: Vec<usize> = (0..zip.infos.len()).filter(|&i| !zip.infos[i].is_dir()).collect();
    let tops: HashSet<&str> = infos.iter().map(|&i| zip.infos[i].filename.split('/').next().unwrap_or("")).collect();
    if tops.len() != 1 {
        return tk::exit("The update zip isn't one app folder; nothing was changed.");
    }
    let top_n = tops.iter().next().unwrap().chars().count() + 1;
    let mut files: Vec<(String, usize)> = vec![];
    for &i in &infos {
        let f = &zip.infos[i].filename;
        let rel: String = f.chars().skip(top_n).collect();
        if rel.is_empty() || rel.starts_with('/') || rel.contains('\\') || rel.split('/').any(|p| p == "..") || rel.contains(':') {
            return tk::exit(format!("The update zip has an unsafe path ({f}); nothing was changed."));
        }
        match files.iter_mut().find(|x| x.0 == rel) {
            Some(x) => x.1 = i,
            None => files.push((rel, i)),
        }
    }
    if !files.iter().any(|x| x.0 == "pyproject.toml") || !files.iter().any(|x| x.0.starts_with("src/dj_track_analyzer/")) {
        return tk::exit("The update zip isn't Puppi3's Track Analyzer; nothing was changed.");
    }
    Ok((zip, files))
}

/// update._mode(info)
fn mode_of(attr: u32) -> Option<u32> {
    Some((attr >> 16) & 0o777).filter(|m| *m != 0)
}

/// Path.suffix
fn py_suffix(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => &name[i..],
        _ => "",
    }
}

/// update._app_files(app, under): the app's own files under a folder (relative, '/'), without Python's caches.
fn app_files(app: &Path, under: &str) -> Vec<String> {
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                walk(&p, out);
            } else if p.is_file() {
                out.push(p);
            }
        }
    }
    let mut found = vec![];
    walk(&app.join(under), &mut found);
    let mut out: Vec<String> = found.iter().filter_map(|p| {
        let rel = p.strip_prefix(app).ok()?;
        let posix = rel.to_string_lossy().replace('\\', "/");
        let name = p.file_name()?.to_string_lossy().into_owned();
        (!rel.components().any(|c| c.as_os_str() == "__pycache__") && py_suffix(&name) != ".pyc" && !posix.contains(".egg-info"))
            .then_some(posix)
    }).collect();
    out.sort();
    out
}

/// update.plan(zip, app): what installing this zip would do.
struct Plan {
    from: String,
    to: String,
    added: Vec<String>,
    changed: Vec<String>,
    removed: Vec<String>,
}

fn plan(zip_path: &Path, app: &Path) -> Result<Plan, Error> {
    static V: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"(?m)^version\s*=\s*"([^"]+)""#).unwrap());
    let (zip, mut files) = read_zip(zip_path)?;
    let py = zip.read(&zip.infos[files.iter().find(|x| x.0 == "pyproject.toml").unwrap().1]).map_err(Error::Py)?;
    let py = String::from_utf8(py).map_err(|e| Error::Py(format!("UnicodeDecodeError: 'utf-8' codec can't decode: {e}")))?;
    let new_version = V.captures(&py).map(|m| m[1].to_string());
    let (mut added, mut changed) = (vec![], vec![]);
    files.sort_by(|a, b| a.0.cmp(&b.0));
    for (rel, i) in &files {
        if PROTECTED.contains(&rel.split('/').next().unwrap_or("")) {
            continue;
        }
        let dest = app.join(rel);
        if !dest.exists() {
            added.push(rel.clone());
        } else if std::fs::read(&dest)? != zip.read(&zip.infos[*i]).map_err(Error::Py)? {
            changed.push(rel.clone());
        }
    }
    let names: HashSet<&str> = files.iter().map(|x| x.0.as_str()).collect();
    let mut removed: Vec<String> = app_files(app, "src").into_iter().filter(|r| !names.contains(r.as_str())).collect();
    if app.join("COMMIT").is_file() && !names.contains("COMMIT") {
        removed.push("COMMIT".into()); // a release over a dev build: it's no dev build now
    }
    Ok(Plan { from: version_at(app)?, to: new_version.unwrap_or_else(|| "?".into()), added, changed, removed })
}

/// update._replace(dest, data, mode): through a temporary file and a rename (a running launcher keeps its old copy).
/// Err: str(OSError) as Python's call that failed words it.
fn replace(dest: &Path, data: &[u8], mode: Option<u32>) -> Result<(), String> {
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d).map_err(|e| oserr(&e, d))?;
    }
    let tmp = dest.with_file_name(format!("{}.update-part", dest.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())));
    let r = (|| {
        std::fs::write(&tmp, data).map_err(|e| oserr(&e, &tmp))?;
        #[cfg(unix)]
        if let Some(m) = mode {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(m)).map_err(|e| oserr(&e, &tmp))?;
        }
        #[cfg(not(unix))]
        let _ = mode;
        let moved = match std::fs::rename(&tmp, dest) {
            // Windows can't replace a running program (the web page's own binary) but can rename it: move it aside
            Err(e) if cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied && dest.exists() => {
                let old = dest.with_file_name(format!("{}.old", dest.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())));
                let _ = std::fs::remove_file(&old);
                std::fs::rename(dest, &old).and_then(|_| std::fs::rename(&tmp, dest))
            }
            r => r,
        };
        moved.map_err(|e| super::clips::os_text(&e, &ps(&tmp), Some(&ps(dest))))
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp); // else a later update would list it in src/ as a file to remove
    }
    r
}

/// A text file read as Python's open() fails: "FileNotFoundError: [Errno 2] No such file or directory: 'p'".
pub(crate) fn read_text(p: &Path) -> Result<String, Error> {
    std::fs::read_to_string(p).map_err(|e| Error::Py(format!("{}: {}", crate::web::io_type(&e), oserr(&e, p))))
}

/// shutil.copy2(src, dest): the bytes, the mode and the times.
fn copy2(src: &Path, dest: &Path) -> std::io::Result<()> {
    std::fs::copy(src, dest)?;
    let m = std::fs::metadata(src)?;
    let t = std::fs::FileTimes::new().set_accessed(m.accessed()?).set_modified(m.modified()?);
    std::fs::File::options().write(true).open(dest)?.set_times(t)
}

fn counts(p: &Plan) -> Row {
    let mut ex: Vec<String> = p.changed.iter().chain(&p.added).cloned().collect();
    ex.extend(p.removed.iter().map(|r| format!("{r} (removed)")));
    ex.truncate(15);
    vec![("from".into(), s(&p.from)), ("to".into(), s(&p.to)), ("new_files".into(), Json::Int(p.added.len() as i64)),
         ("changed_files".into(), Json::Int(p.changed.len() as i64)), ("removed_files".into(), Json::Int(p.removed.len() as i64)),
         ("examples".into(), strs(&ex))]
}

fn list_of(rec: &Json, k: &str) -> Vec<String> {
    match field(rec, k) {
        Some(Json::List(l)) => l.iter().map(|x| match x { Json::Str(t) => t.clone(), o => pyjson::dumps(o) }).collect(),
        _ => vec![],
    }
}

/// update._restore(record, bdir, app, only): a zip update's files put back as they were.
fn restore(rec: &Json, bdir: &Path, app: &Path, only: Option<&HashSet<String>>) -> std::io::Result<()> {
    let want = |r: &String| only.is_none_or(|o| o.contains(r));
    for rel in list_of(rec, "added").iter().filter(|r| want(r)) {
        match std::fs::remove_file(app.join(rel)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    for rel in list_of(rec, "changed").iter().chain(&list_of(rec, "removed")).filter(|r| want(r)) {
        let src = bdir.join("files").join(rel);
        #[cfg(unix)]
        let mode = {
            use std::os::unix::fs::PermissionsExt;
            Some(std::fs::metadata(&src)?.permissions().mode() & 0o7777)
        };
        #[cfg(not(unix))]
        let mode = None;
        replace(&app.join(rel), &std::fs::read(&src)?, mode).map_err(std::io::Error::other)?;
    }
    Ok(())
}

/// The backups (folders with an update.json), oldest first by their mtime.
fn backup_dirs(backups: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(backups) else { return vec![] };
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = rd.flatten().map(|e| e.path()).filter(|d| d.join("update.json").exists())
        .filter_map(|d| Some((d.metadata().ok()?.modified().ok()?, d))).collect();
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}

/// update._prune(backups, keep=3)
fn prune(backups: &Path) {
    let olds = backup_dirs(backups);
    for d in &olds[..olds.len().saturating_sub(3)] {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// update.last_backup(): (its folder, its update.json).
fn last_backup() -> Result<Option<(PathBuf, Json)>, Error> {
    let Some(d) = backup_dirs(&backups_dir()).pop() else { return Ok(None) };
    let t = read_text(&d.join("update.json"))?;
    Ok(Some((d, pyjson::loads(&t).map_err(|m| Error::Py(format!("json.decoder.JSONDecodeError: {m}")))?)))
}

fn write_record(bdir: &Path, rec: &Row) -> Result<(), Error> {
    std::fs::write(bdir.join("update.json"), pyjson::dumps_indent_n(&Json::Object(rec.clone()), true, 1))?;
    Ok(())
}

/// Ctrl-C (Stop on the page) while files are written: caught, so the update is put back first (Python's
/// `except BaseException`); the job's own handler again after.
struct CatchStop;

impl CatchStop {
    fn new() -> CatchStop {
        crate::workers::STOP.store(false, std::sync::atomic::Ordering::SeqCst);
        crate::workers::catch_ctrl_c();
        CatchStop
    }

    fn check(&self) -> Result<(), String> {
        if crate::workers::stopped() { Err(String::new()) } else { Ok(()) } // str(KeyboardInterrupt()) is ""
    }
}

impl Drop for CatchStop {
    fn drop(&mut self) {
        #[cfg(unix)]
        unsafe {
            libc::signal(libc::SIGINT, libc::SIG_DFL);
        }
        host::job_signals();
        if crate::workers::stopped() {
            host::exit_interrupted();
        }
    }
}

/// update.install_zip(zip, app): the release over the app, every replaced or removed file backed up first.
fn install_zip(zip_path: &Path, app: &Path) -> Result<Row, Error> {
    let p = plan(zip_path, app)?;
    let backups = backups_dir();
    if p.added.is_empty() && p.changed.is_empty() && p.removed.is_empty() {
        let mut r = counts(&p);
        r.push(("changed".into(), Json::Bool(false)));
        r.push(("note".into(), s("Every file is already the new release's.")));
        return Ok(r);
    }
    let bdir = backups.join(format!("{}-to-{}-{}", p.from, p.to, local_time(true)));
    let stop = CatchStop::new();
    let saved = (|| -> Result<(), String> {
        for rel in p.changed.iter().chain(&p.removed) {
            // the old copies first: nothing is changed before they're all saved
            let to = bdir.join("files").join(rel);
            if let Some(d) = to.parent() {
                std::fs::create_dir_all(d).map_err(|e| oserr(&e, d))?;
            }
            copy2(&app.join(rel), &to).map_err(|e| oserr(&e, &app.join(rel)))?;
            stop.check()?;
        }
        Ok(())
    })();
    if let Err(err) = saved {
        let _ = std::fs::remove_dir_all(&bdir); // no half backup left behind (_prune only sees whole ones)
        crate::workers::STOP.store(false, std::sync::atomic::Ordering::SeqCst); // the stop is this SystemExit now
        drop(stop);
        return tk::exit(format!("Couldn't back up the app's files, so nothing was changed: {err}"));
    }
    let rec: Row = vec![("kind".into(), s("zip")), ("from".into(), s(&p.from)), ("to".into(), s(&p.to)), ("at".into(), s(local_time(false))),
                        ("added".into(), strs(&p.added)), ("changed".into(), strs(&p.changed)), ("removed".into(), strs(&p.removed))];
    std::fs::create_dir_all(&bdir)?;
    write_record(&bdir, &rec)?;
    let (zip, files) = read_zip(zip_path)?;
    let mut done: HashSet<String> = HashSet::new();
    let wrote = (|| -> Result<(), String> {
        for rel in p.added.iter().chain(&p.changed) {
            let i = files.iter().find(|x| &x.0 == rel).unwrap().1;
            let data = zip.read(&zip.infos[i]).map_err(|m| m.split_once(": ").map_or(m.clone(), |x| x.1.to_string()))?;
            let dest = app.join(rel);
            replace(&dest, &data, mode_of(zip.infos[i].external_attr))?;
            done.insert(rel.clone());
            stop.check()?;
        }
        for rel in &p.removed {
            std::fs::remove_file(app.join(rel)).map_err(|e| oserr(&e, &app.join(rel)))?;
            done.insert(rel.clone());
            stop.check()?;
        }
        Ok(())
    })();
    if let Err(err) = wrote {
        // Ctrl-C too: never leave half an update
        host::log(&format!("Update failed ({err}); putting the old version back."));
        restore(&Json::Object(rec), &bdir, app, Some(&done))?;
        let _ = std::fs::remove_dir_all(&bdir);
        crate::workers::STOP.store(false, std::sync::atomic::Ordering::SeqCst); // the stop is this SystemExit now
        drop(stop);
        return tk::exit(format!("The update failed and nothing was changed: {err}"));
    }
    drop(stop);
    prune(&backups);
    host::log(&format!("Updated {} → {}: {} new, {} changed, {} removed files. Backup: {}", p.from, p.to, p.added.len(),
                       p.changed.len(), p.removed.len(), ps(&bdir)));
    let mut r = counts(&p);
    r.push(("changed".into(), Json::Bool(true)));
    r.push(("backup".into(), s(ps(&bdir))));
    Ok(r)
}

// ---- a git clone -------------------------------------------------------------------------------------------------

/// update._git(app, *args, check=True): the output, stripped; never asking for a password.
fn git_out(app: &Path, args: &[&str]) -> Result<String, Error> {
    let o = std::process::Command::new("git").arg("-C").arg(app).args(args)
        .env("GIT_TERMINAL_PROMPT", "0").env("GIT_ASKPASS", "").env("SSH_ASKPASS", "")
        .env("GIT_SSH_COMMAND", std::env::var("GIT_SSH_COMMAND").unwrap_or_else(|_| "ssh -o BatchMode=yes".into()))
        .stdin(std::process::Stdio::null()).output()?;
    let (out, err) = (String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned());
    if !o.status.success() {
        return tk::exit(format!("git {} failed: {}", args.join(" "), if err.is_empty() { out.trim() } else { err.trim() }));
    }
    Ok(out.trim().to_string())
}

/// str.splitlines() of git's output.
fn lines(t: &str) -> Vec<String> {
    if t.is_empty() { vec![] } else { t.lines().map(String::from).collect() }
}

/// update._git_update(app, dry_run): `git pull --ff-only` on main, only without local changes.
fn git_update(app: &Path, dry: bool) -> Result<Row, Error> {
    if let Some(why) = wj::git_blocker() {
        return tk::exit(why);
    }
    let before = version_at(app)?;
    host::log("Fetching from GitHub (git fetch)…");
    git_out(app, &["fetch", "--tags", "origin", "main"])?;
    let (head, theirs) = (git_out(app, &["rev-parse", "HEAD"])?, git_out(app, &["rev-parse", "FETCH_HEAD"])?);
    let st = std::process::Command::new("git").arg("-C").arg(app).args(["merge-base", "--is-ancestor", &head, &theirs])
        .stdin(std::process::Stdio::null()).status()?;
    if !st.success() {
        return tk::exit("This clone has commits GitHub's main doesn't: update it yourself (git pull).");
    }
    let commits = lines(&git_out(app, &["log", "--format=%h %s", &format!("{head}..{theirs}")])?);
    let files = lines(&git_out(app, &["diff", "--name-only", &head, &theirs])?);
    let mut out: Row = vec![("from".into(), s(&before)), ("to".into(), s("main")), ("commits".into(), Json::Int(commits.len() as i64)),
        ("changed_files".into(), Json::Int(files.len() as i64)), ("examples".into(), strs(&commits[..commits.len().min(15)])),
        ("dry_run".into(), Json::Bool(dry)), ("changed".into(), Json::Bool(!commits.is_empty()))];
    if commits.is_empty() {
        out.push(("note".into(), s("Already up to date with GitHub's main.")));
        return Ok(out);
    }
    if dry {
        return Ok(out);
    }
    git_out(app, &["merge", "--ff-only", &theirs])?;
    if let Some(root) = app.parent()
        && !app.join("pyproject.toml").exists()
        && root.join("pyproject.toml").exists()
    {
        for (k, v) in moved_to_root(app, root)? {
            put(&mut out, &k, v);
        }
        return Ok(out);
    }
    let backups = backups_dir();
    std::fs::create_dir_all(&backups)?;
    let bdir = backups.join(format!("{before}-git-{}", local_time(true)));
    std::fs::create_dir(&bdir)?;
    let now = version_at(app)?;
    write_record(&bdir, &vec![("kind".into(), s("git")), ("from".into(), s(&before)), ("to".into(), s(&now)),
                              ("from_commit".into(), s(&head)), ("to_commit".into(), s(&theirs)), ("at".into(), s(local_time(false)))])?;
    prune(&backups);
    put(&mut out, "to", s(now));
    out.push(("backup".into(), s(ps(&bdir))));
    Ok(out)
}

/// shutil.move(src, dest) within one file system, else copy and delete.
fn shmove(src: &Path, dest: &Path) -> std::io::Result<()> {
    match std::fs::rename(src, dest) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            fn cp(a: &Path, b: &Path) -> std::io::Result<()> {
                if a.is_dir() {
                    std::fs::create_dir(b)?;
                    for e in std::fs::read_dir(a)?.flatten() {
                        cp(&e.path(), &b.join(e.file_name()))?;
                    }
                    Ok(())
                } else {
                    copy2(a, b)
                }
            }
            cp(src, dest)?;
            if src.is_dir() { std::fs::remove_dir_all(src) } else { std::fs::remove_file(src) }
        }
        Err(e) => Err(e),
    }
}

/// update._move_untracked(src, dest, moved, kept)
fn move_untracked(src: &Path, dest: &Path, moved: &mut Vec<String>, kept: &mut Vec<String>) -> std::io::Result<()> {
    let mut items: Vec<PathBuf> = std::fs::read_dir(src)?.flatten().map(|e| e.path()).collect();
    items.sort();
    for p in items {
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let to = dest.join(&name);
        if left_behind(&name) {
            continue;
        }
        if !to.exists() && to.symlink_metadata().is_err() {
            match shmove(&p, &to) {
                Ok(()) => moved.push(ps(&to)),
                Err(_) => kept.push(ps(&p)), // Windows: a file the page still has open
            }
        } else if p.is_dir() && to.is_dir() {
            move_untracked(&p, &to, moved, kept)?;
        } else {
            kept.push(ps(&p));
        }
    }
    Ok(())
}

/// update._moved_to_root(app): the pull moved the app to the top of the clone; what git doesn't track moves after it.
fn moved_to_root(app: &Path, root: &Path) -> Result<Row, Error> {
    let (mut moved, mut kept) = (vec![], vec![]);
    move_untracked(app, root, &mut moved, &mut kept)?;
    // os.walk's folders top-down, never into .venv or a cache (caches deleted), then emptied ones removed deepest first
    fn walk(d: &Path, dirs: &mut Vec<PathBuf>) {
        dirs.push(d.to_path_buf());
        let Ok(rd) = std::fs::read_dir(d) else { return };
        let mut subs: Vec<PathBuf> = vec![];
        for e in rd.flatten() {
            if !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if left_behind(&name) {
                if CACHES.contains(&name.as_str()) {
                    let _ = std::fs::remove_dir_all(e.path());
                }
                continue;
            }
            subs.push(e.path());
        }
        for s in subs {
            walk(&s, dirs);
        }
    }
    let mut dirs = vec![];
    if app.is_dir() {
        walk(app, &mut dirs);
    }
    for d in dirs.iter().rev() {
        let _ = std::fs::remove_dir(d);
    }
    host::log(&format!("The app moved to {}: moved {} of your own files and folders after it.", ps(root), moved.len()));
    let mut note = format!("Updated. The app now lives in {} (one folder up): quit this page and start it again with \
                            Start Puppi3's Track Analyzer there. Your data moved with it.", ps(root));
    if !kept.is_empty() {
        note += &format!(" Move these into {} yourself (they were open, or a file with that name is there already): {}{}", ps(root),
                         kept[..kept.len().min(10)].join(", "), if kept.len() > 10 { " …" } else { "" });
    }
    Ok(vec![("to".into(), s(version_at(root)?)), ("moved_to".into(), s(ps(root))), ("moved".into(), Json::Int(moved.len() as i64)),
            ("not_moved".into(), strs(&kept)), ("no_restart".into(), Json::Bool(true)), ("note".into(), s(note))])
}

// ---- the command -------------------------------------------------------------------------------------------------

fn after_steps(from: &str, to: &str) -> Json {
    Json::List(wj::steps_between(from, to).iter().map(|k| s(wj::STEPS.iter().find(|x| x.0 == *k).unwrap().1)).collect())
}

fn text_k(r: &Row, k: &str) -> String {
    match get_k(r, k) {
        Some(Json::Str(t)) => t.clone(),
        _ => String::new(),
    }
}

/// update.update(dry_run): the newest release installed (a clone: main pulled).
fn do_update(dry: bool) -> Result<Row, Error> {
    let app = wj::app_dir();
    let kind = wj::install_kind();
    let mut res = match kind {
        "git" => git_update(&app, dry)?,
        _ => {
            let st = wj::check()?; // asked once: GitHub allows 60 unauthenticated calls an hour
            let installed = field(&st, "installed").cloned().unwrap_or(Json::Null);
            if !field(&st, "newer").is_some_and(Json::truthy) {
                let i = jstr(&st, "installed");
                return Ok(vec![("from".into(), installed.clone()), ("to".into(), installed), ("changed".into(), Json::Bool(false)),
                               ("dry_run".into(), Json::Bool(dry)), ("note".into(), s(format!("Already the newest release ({i}).")))]);
            }
            if !field(&st, "can_update").is_some_and(Json::truthy) {
                return tk::exit(jstr(&st, "why_not"));
            }
            let z = download(field(&st, "target").unwrap_or(&Json::Null))?;
            if dry {
                let mut r = counts(&plan(&z, &app)?);
                r.push(("dry_run".into(), Json::Bool(true)));
                r.push(("changed".into(), Json::Bool(true)));
                r
            } else {
                install_zip(&z, &app)?
            }
        }
    };
    if let Some(i) = res.iter().position(|x| x.0 == "no_restart") {
        let v = res.remove(i).1;
        if v.truthy() {
            // the app moved: its launcher here is gone, so it can't start itself again
            let steps = after_steps(&text_k(&res, "from"), &text_k(&res, "to"));
            put(&mut res, "after_steps", steps);
            return Ok(res);
        }
    }
    let changed = get_k(&res, "changed").is_some_and(Json::truthy);
    if !dry && changed {
        put(&mut res, "restart", Json::Bool(true));
        put(&mut res, "note", s(RESTART_NOTE));
    }
    if changed {
        let to = if kind == "zip" { text_k(&res, "to") } else { version_at(&app)? };
        let steps = after_steps(&text_k(&res, "from"), &to);
        put(&mut res, "after_steps", steps);
    }
    Ok(res)
}

/// update.undo(dry_run): back to the version before the last update.
fn do_undo(dry: bool) -> Result<Row, Error> {
    let app = wj::app_dir();
    let Some((bdir, rec)) = last_backup()? else { return tk::exit("There's no update to undo.") };
    let now = version_at(&app)?;
    let f = |k: &str| field(&rec, k).cloned().ok_or_else(|| Error::Py(format!("KeyError: '{k}'")));
    let to = f("to")?;
    if to != s(&now) {
        return tk::exit(format!("This is version {now}, not the {} the last update installed: nothing to undo.", super::webread::py_str(&to)));
    }
    let mut out: Row;
    if f("kind")? == s("git") {
        if let Some(why) = wj::git_blocker() {
            return tk::exit(why);
        }
        let to_commit = f("to_commit")?;
        if s(git_out(&app, &["rev-parse", "HEAD"])?) != to_commit {
            return tk::exit("The clone moved on since the update: go back with git yourself.");
        }
        let from_commit = super::webread::py_str(&f("from_commit")?);
        out = vec![("from".into(), s(&now)), ("to".into(), f("from")?), ("changed".into(), Json::Bool(true)),
                   ("note".into(), s(format!("Back to commit {}.", from_commit.chars().take(9).collect::<String>())))];
        if !dry {
            git_out(&app, &["reset", "--keep", &from_commit])?;
        }
    } else {
        let n = |k: &str| list_of(&rec, k).len() as i64;
        for k in ["changed", "removed", "added"] {
            f(k)?;
        }
        out = vec![("from".into(), s(&now)), ("to".into(), f("from")?), ("changed".into(), Json::Bool(true)),
                   ("files_put_back".into(), Json::Int(n("changed") + n("removed"))), ("files_removed".into(), Json::Int(n("added")))];
        if !dry {
            restore(&rec, &bdir, &app, None)?;
        }
    }
    if !dry {
        let _ = std::fs::remove_dir_all(&bdir);
        out.push(("restart".into(), Json::Bool(true)));
        host::log(&format!("Back to version {}.", super::webread::py_str(&f("from")?)));
    }
    out.push(("dry_run".into(), Json::Bool(dry)));
    Ok(out)
}

/// cli.main's `update`: --check, --undo, or the update; the JSON, then how to start the new version.
pub(super) fn update(ns: &Namespace) -> R {
    let flag = |k: &str| *get(ns, k) == Json::Bool(true);
    let (check, undo, dry) = (flag("check"), flag("undo"), flag("dry_run"));
    finish((|| {
        let res = if check { wj::check()? } else if undo { Json::Object(do_undo(dry)?) } else { Json::Object(do_update(dry)?) };
        print_json(&res);
        if !check && !dry && field(&res, "restart").is_some_and(Json::truthy) {
            host::log("Start the analyzer again (its launcher, or `uv run dj-track-analyzer web`) to use this version.");
        }
        Ok(Done::Code(ExitCode::SUCCESS))
    })())
}

#[cfg(test)]
mod tests {
    /// Windows refuses to replace a running .exe (the page's own binary on an update) but lets it be renamed (bugs.md).
    #[cfg(windows)]
    #[test]
    fn a_running_program_is_moved_aside() {
        let dir = std::env::temp_dir().join(format!("djta-replace-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("ping.exe");
        std::fs::copy(r"C:\Windows\System32\PING.EXE", &exe).unwrap();
        let mut child = std::process::Command::new(&exe).args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null()).spawn().unwrap();
        let r = super::replace(&exe, b"new", None);
        let _ = child.kill();
        let _ = child.wait();
        r.unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert!(dir.join("ping.exe.old").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
