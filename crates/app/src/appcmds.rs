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
const RESTART_NOTE: &str = "Updated. The page starts again with the new version.";
/// A clone's pull changes the sources, not the binary the launcher runs (target/release/): it says to build it.
const BUILD_NOTE: &str = "Updated the sources. Build the app again (sh scripts/app-build.sh in its folder), then quit this \
                          page and start it again: until then it runs the build from before the update.";
/// analysis.RUBBERBAND_WINDOWS: Rubber Band's own Windows build, checked by its SHA-256.
const RUBBERBAND_WINDOWS: (&str, &str) = ("https://breakfastquay.com/files/releases/rubberband-4.0.0-gpl-executable-windows.zip",
                                          "f2d47fc64dbb42f6cc62edf7933ac4fa89d8f0ef8b9cf97b6afc263a7fe05644");

/// Every 1.x release's files outside src/ that 2.0 doesn't ship (its Python tests, lock files and DSP tools; the
/// same 41 in every release from 1.0.0 to 1.5.0, and from 1.2.0 on dsp's Rust licence list and its generator, which
/// 2.0's THIRD-PARTY.md replaced in 15-11a). 1.x's update removed only what it found missing under src/, so a
/// zip install updated from 1.x still has them: 2.0's update removes them (docs/RUST.md 15-10), backed up and
/// undone like any other file it removes, unless the new zip has one again.
const LEFT_FROM_1X: [&str; 43] = [
    "dsp/Cargo.lock", "dsp/check.py", "dsp/licenses/THIRD-PARTY-RUST.md", "dsp/pyproject.toml",
    "dsp/tools/gen_bpm_tables.py", "dsp/tools/gen_key_tables.py", "dsp/tools/gen_musicnn_tables.py",
    "dsp/tools/gen_third_party.py", "dsp/uv.lock", "scripts/convert_keynet.py",
    "scripts/make_starter.py", "tests/conftest.py", "tests/groove_genre/puppi3_sets.json",
    "tests/groove_genre/test_groove_genre.py", "tests/groove_genre/test_integration.py", "tests/test_clipdesc.py",
    "tests/test_collection_choice.py", "tests/test_colour_kept.py", "tests/test_dj_genres.py", "tests/test_doing.py",
    "tests/test_history_find.py", "tests/test_jobs.py", "tests/test_model_switches.py", "tests/test_mygenres.py",
    "tests/test_names.py", "tests/test_offset_cache.py", "tests/test_paths.py", "tests/test_ref_index.py",
    "tests/test_rekordbox.py", "tests/test_rekordbox_cues.py", "tests/test_rekordbox_grids.py",
    "tests/test_rekordbox_sets.py", "tests/test_rekordbox_write.py", "tests/test_stamp.py",
    "tests/test_standalone.py", "tests/test_sync.py", "tests/test_sync_page.py", "tests/test_tools.py",
    "tests/test_traktor_write.py", "tests/test_update.py", "tests/test_view_missing.py", "tests/test_warnings.py",
    "uv.lock",
];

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
    fetch_or_unreachable(url, dest) == Fetched::Yes
}

#[derive(PartialEq)]
pub(super) enum Fetched {
    Yes,
    No,
    /// Every try failed to reach the host (model_files::curl_unreachable).
    Unreachable,
}

const CURL: &str = if cfg!(windows) { "curl.exe" } else { "curl" };

/// Every download goes through curl, which a plain Linux system may not have (gate-fresh's Debian container):
/// then a failed download's error says to install it and what to press afterwards, not just "couldn't download".
pub(super) fn no_curl(who: &str, button: &str) -> Option<String> {
    wj::which(CURL).is_none().then(|| {
        format!("curl isn't installed, and {who} downloads with it. Install it (Debian or Ubuntu: sudo apt install curl; \
                 Fedora: sudo dnf install curl), then press {button} again.")
    })
}

/// `fetch`, telling a host that can't be reached apart from other failures.
pub(super) fn fetch_or_unreachable(url: &str, dest: &Path) -> Fetched {
    let tmp = dest.with_file_name(format!("{}.part", dest.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())));
    let Some(curl) = wj::which(CURL) else { return Fetched::No };
    let part_len = || tmp.metadata().map_or(0, |m| m.len());
    let mut unreachable = true;
    for cmd in library::model_files::curl_attempts(&ps(&curl), &ps(&tmp), url) {
        let label = if cmd.iter().any(|a| a == "-4") { "curl -4" } else { "curl" };
        let before = part_len();
        let st = std::process::Command::new(&cmd[0]).args(&cmd[1..]).status();
        let ok = st.as_ref().is_ok_and(|st| st.success());
        if ok && part_len() > 0 && std::fs::rename(&tmp, dest).is_ok() {
            return Fetched::Yes;
        }
        let code = st.ok().and_then(|st| st.code());
        unreachable &= !ok && library::model_files::curl_unreachable(code, part_len() > before);
        host::log(&format!("    {label} failed, trying another way..."));
    }
    if unreachable { Fetched::Unreachable } else { Fetched::No }
}

/// One model file from `url` into `folder`, under a temporary name until its SHA-256 matches the pin
/// (model_files::MODEL_SHA256); a file that doesn't match is deleted, so the next source starts over.
fn fetch_model(url: &str, folder: &Path, name: &str) -> Fetched {
    let tmp = folder.join(format!("{name}.download"));
    let f = fetch_or_unreachable(url, &tmp);
    if f != Fetched::Yes {
        return f;
    }
    let want = library::model_files::model_sha256(name);
    match library::model_files::sha256_file(&tmp) {
        Ok(h) if want.is_none_or(|w| w == h) => {
            if std::fs::rename(&tmp, folder.join(name)).is_ok() {
                return Fetched::Yes;
            }
        }
        Ok(h) => host::log(&format!("    the file from {} isn't the expected one (SHA-256 {h}); deleted",
                                    library::model_files::url_host(url))),
        Err(_) => {}
    }
    let _ = std::fs::remove_file(&tmp);
    Fetched::No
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
        // TensorFlow's library, when none is found (stage 15-5b)
        if let Err(e) = super::tflib::ensure(&|m| host::log(m)) {
            host::log(&format!("\nCouldn't set up TensorFlow: {e}"));
            return Ok(Done::Code(ExitCode::from(1)));
        }
        let mut missing: Vec<String> = vec![];
        let mut down: HashSet<String> = HashSet::new();  // hosts that couldn't be reached: not tried again
        for (what, name, url) in library::model_files::plan(&folder, maest) {
            if what == "ok" {
                host::log(&format!("  ok        {name}"));
                continue;
            }
            let opt = if what == "get" { "" } else { "optional; " };
            let srcs = library::model_files::sources(&name, &url);
            let up: Vec<&String> = srcs.iter().filter(|u| !down.contains(library::model_files::url_host(u))).collect();
            let mut got = false;
            if up.is_empty() {
                let sites: Vec<&str> = srcs.iter().map(|u| library::model_files::url_host(u)).collect();
                host::log(&format!("  skipped   {name} ({opt}{} can't be reached)", sites.join(" and ")));
                if what != "get" {
                    continue;
                }
            }
            for (i, src) in up.iter().enumerate() {
                let site = library::model_files::url_host(src).to_string();
                host::log(&match (i, *src == &srcs[0]) {
                    (0, true) => format!("  download  {name}"),
                    (0, false) => format!("  download  {name} (from {site})"),
                    _ => format!("    trying {site}"),
                });
                match fetch_model(src, &folder, &name) {
                    Fetched::Yes => {
                        got = true;
                        break;
                    }
                    Fetched::Unreachable => {
                        host::log(&format!("    {site} can't be reached; not tried again for the other files"));
                        down.insert(site);
                    }
                    Fetched::No => {}
                }
            }
            if got {
                continue;
            }
            if what == "get" {
                missing.push(srcs[0].clone());
            } else if !up.is_empty() {
                host::log(&format!("    (optional model {name} unavailable; it will be skipped)"));
            }
        }
        if !missing.is_empty() {
            if let Some(m) = no_curl("Setup", "Download on the Setup tab") {
                host::log(&format!("\nCouldn't download the models: {m}"));
                return Ok(Done::Code(ExitCode::from(1)));
            }
            host::log("\nCouldn't download the models from GitHub or essentia.upf.edu. Check that this opens in a browser:");
            host::log(&format!("  https://github.com/puppi3-music/puppi3s-track-analyzer/releases/tag/{}",
                               library::model_files::MIRROR_TAG));
            host::log("If it does, download these files in the browser (essentia.upf.edu/models/ has them too):");
            for url in &missing {
                host::log(&format!("  {url}"));
            }
            host::log(&format!("and move them into this folder:\n  {}\nthen run `dj-track-analyzer setup` again to check.", ps(&folder)));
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
            unpack_rubberband(&z, sha, &dest)
        })();
        let _ = std::fs::remove_dir_all(&tmp);
        res?;
        let exe = super::webmedia::rubberband()?;
        host::log(&format!("Rubber Band installed: {exe}"));
        print_json(&obj(vec![("installed", s(exe))]));
        Ok(Done::Code(ExitCode::SUCCESS))
    })())
}

/// The downloaded Rubber Band zip `z` into `dest`, once its SHA-256 is `sha`; a wrong file leaves `dest` as it was.
fn unpack_rubberband(z: &Path, sha: &str, dest: &Path) -> Result<(), Error> {
    let got = library::model_files::sha256_file(z)?;
    if got != sha {
        return tk::exit(format!("The Rubber Band download isn't the expected file (SHA-256 {got}); nothing installed."));
    }
    let zip = Zip::open(z).map_err(Error::Py)?;
    let _ = std::fs::remove_dir_all(dest);
    std::fs::create_dir_all(dest)?;
    for i in zip.infos.iter().filter(|i| !i.is_dir()) {
        // the zip has one folder: rubberband.exe, its sndfile.dll, the licence
        let name = i.filename.rsplit('/').next().unwrap_or(&i.filename);
        if !name.is_empty() && name != ".." && name != "." {
            std::fs::write(dest.join(name), zip.read(i).map_err(Error::Py)?)?;
        }
    }
    Ok(())
}

// ---- a release zip -----------------------------------------------------------------------------------------------

fn backups_dir() -> PathBuf {
    host::home().join("app-backups")
}

/// update.installed_version(app) for another folder (the clone's top after the move).
pub(crate) fn version_at(app: &Path) -> Result<String, Error> {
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

/// update._download(rel): a release's asset (its zip, or the installer this copy came from) in data/updates/, checked
/// by its SHA-256.
fn download(asset: &Json) -> Result<PathBuf, Error> {
    let z = asset.clone();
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
        return tk::exit(no_curl("the update", "Update now")
            .map_or("Couldn't download the update. Check the internet connection and try again.".into(), |m| format!("Couldn't download the update: {m}")));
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

/// The app's own files the new version doesn't have (update.plan's `removed`, without COMMIT): under src/, and under
/// resources/ (stage 15-6: the page, the starters and dj_genres.json moved there from src/); and 1.x's leftovers.
fn gone(app: &Path, names: &HashSet<&str>) -> Vec<String> {
    let mut out: Vec<String> = ["src", "resources"].iter().flat_map(|d| app_files(app, d)).filter(|r| !names.contains(r.as_str())).collect();
    out.extend(LEFT_FROM_1X.iter().filter(|r| !names.contains(*r) && app.join(r).is_file()).map(|r| r.to_string()));
    out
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
    let mut removed = gone(app, &names);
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

/// update.last_backup(backups): (its folder, its update.json).
fn last_backup(backups: &Path) -> Result<Option<(PathBuf, Json)>, Error> {
    let Some(d) = backup_dirs(backups).pop() else { return Ok(None) };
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

/// update.install_zip(zip, app, backups): the release over the app, every replaced or removed file backed up first.
fn install_zip(zip_path: &Path, app: &Path, backups: &Path) -> Result<Row, Error> {
    install_zip_with(zip_path, app, backups, replace)
}

/// install_zip writing each file with `put` (update._replace).
fn install_zip_with(zip_path: &Path, app: &Path, backups: &Path, put: impl Fn(&Path, &[u8], Option<u32>) -> Result<(), String>)
                    -> Result<Row, Error> {
    let p = plan(zip_path, app)?;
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
            put(&dest, &data, mode_of(zip.infos[i].external_attr))?;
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
    for rel in &p.removed {
        // the folders they leave empty (1.x's tests/): replace() makes them again for an undo
        let mut d = app.join(rel);
        while d.pop() && d.as_path() != app && std::fs::remove_dir(&d).is_ok() {}
    }
    prune(backups);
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
fn git_update(app: &Path, dry: bool, backups: &Path) -> Result<Row, Error> {
    if let Some(why) = wj::git_blocker_at(app) {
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
    std::fs::create_dir_all(backups)?;
    let bdir = backups.join(format!("{before}-git-{}", local_time(true)));
    std::fs::create_dir(&bdir)?;
    let now = version_at(app)?;
    write_record(&bdir, &vec![("kind".into(), s("git")), ("from".into(), s(&before)), ("to".into(), s(&now)),
                              ("from_commit".into(), s(&head)), ("to_commit".into(), s(&theirs)), ("at".into(), s(local_time(false)))])?;
    prune(backups);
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
    let mut note = format!("Updated. The app now lives in {} (one folder up): quit this page, build the app there \
                            (sh scripts/app-build.sh) and start it with Start Puppi3's Track Analyzer there. Your data moved \
                            with it.", ps(root));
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
        "git" => git_update(&app, dry, &backups_dir())?,
        _ => {
            let st = wj::check()?; // asked once: GitHub allows 60 unauthenticated calls an hour
            let installed = field(&st, "installed").cloned().unwrap_or(Json::Null);
            if !field(&st, "newer").is_some_and(Json::truthy) {
                let i = jstr(&st, "installed");
                return Ok(vec![("from".into(), installed.clone()), ("to".into(), installed), ("changed".into(), Json::Bool(false)),
                               ("dry_run".into(), Json::Bool(dry)), ("note".into(), s(format!("Already the newest release ({i}).")))]);
            }
            if !field(&st, "can_update").is_some_and(Json::truthy) {
                let why = jstr(&st, "why_not");
                return tk::exit(if why.is_empty() && kind == "deb" { DEB_NOTE.to_string() } else { why });
            }
            let target = field(&st, "target").cloned().unwrap_or(Json::Null);
            let z = download(field(&target, wj::asset_key(kind)).unwrap_or(&Json::Null))?;
            let (from, to) = (jstr(&st, "installed"), jstr(&target, "version"));
            if kind == "win-installer" {
                setup_update(&z, &from, &to, dry, Some(&backups_dir()))?
            } else if kind == "mac-app" {
                mac_update(&z, &app, &from, &to, dry, &backups_dir())?
            } else if dry {
                let mut r = counts(&plan(&z, &app)?);
                r.push(("dry_run".into(), Json::Bool(true)));
                r.push(("changed".into(), Json::Bool(true)));
                r
            } else {
                install_zip(&z, &app, &backups_dir())?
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
    if !dry && changed && kind == "git" {
        put(&mut res, "note", s(BUILD_NOTE));
    } else if !dry && changed {
        put(&mut res, "restart", Json::Bool(true));
        if kind != "win-installer" {
            put(&mut res, "note", s(RESTART_NOTE));
        }
    }
    if changed {
        let to = if kind == "git" { version_at(&app)? } else { text_k(&res, "to") };
        let steps = after_steps(&text_k(&res, "from"), &to);
        put(&mut res, "after_steps", steps);
    }
    Ok(res)
}

/// A .deb copy's update: apt installs it (it needs sudo), so the job doesn't.
const DEB_NOTE: &str = "This copy was installed from the .deb: download the new one on the Setup tab's update card and \
                        install it as the card shows, then press Restart there.";

/// Stage 15b-4, a copy installed with setup.exe: the release's setup, downloaded and checked, is left for the page's
/// restart (webjobs::run_setup runs it once the server has stopped). The update record has no files: going back runs
/// the earlier release's setup. `backups` None: going back, which records nothing.
fn setup_update(setup: &Path, from: &str, to: &str, dry: bool, backups: Option<&Path>) -> Result<Row, Error> {
    let name = setup.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mut r: Row = vec![("from".into(), s(from)), ("to".into(), s(to)), ("changed".into(), Json::Bool(true)), ("installer".into(), s(&name))];
    let next = format!("the analyzer stops, the setup installs version {to} (a small window shows its progress) and starts the \
                        analyzer again");
    if dry {
        r.push(("dry_run".into(), Json::Bool(true)));
        r.push(("note".into(), s(format!("Downloaded and checked {name}. Next {next}."))));
        return Ok(r);
    }
    if let Some(b) = backups {
        let bdir = b.join(format!("{from}-to-{to}-{}", local_time(true)));
        std::fs::create_dir_all(&bdir)?;
        write_record(&bdir, &vec![("kind".into(), s("win-installer")), ("from".into(), s(from)), ("to".into(), s(to)),
                                  ("at".into(), s(local_time(false)))])?;
        prune(b);
    }
    let mark = vec![("setup".to_string(), s(ps(setup))), ("sha256".into(), s(sha256(setup)?)), ("from".into(), s(from)), ("to".into(), s(to))];
    std::fs::write(wj::setup_marker(), pyjson::dumps_indent_n(&Json::Object(mark), true, 1))?;
    host::log(&format!("{name} is checked and waits for the page's restart."));
    r.push(("note".into(), s(format!("Downloaded and checked. Now {next}."))));
    Ok(r)
}

/// Stage 15b-4, the macOS app: the .dmg's app copied next to this one, this one moved into app-backups (for going
/// back; only the newest such copy is kept, an app is large), the new one moved into its place; then the page's
/// restart runs it (the starter runs the binary by its path).
fn mac_update(dmg: &Path, app: &Path, from: &str, to: &str, dry: bool, backups: &Path) -> Result<Row, Error> {
    let Some(bundle) = wj::mac_app_of(app) else { return tk::exit("Can't find the app this copy runs from.") };
    let name = bundle.file_name().unwrap().to_string_lossy().to_string();
    let mut r: Row = vec![("from".into(), s(from)), ("to".into(), s(to)), ("changed".into(), Json::Bool(true)), ("app".into(), s(ps(&bundle)))];
    if dry {
        r.push(("dry_run".into(), Json::Bool(true)));
        r.push(("note".into(), s(format!("Downloaded and checked {}. Next {name} in {} is replaced by version {to}'s and the page \
            starts again with it. The old app is kept, to go back to.", dmg.file_name().unwrap().to_string_lossy(), ps(bundle.parent().unwrap())))));
        return Ok(r);
    }
    let new = bundle.with_file_name(format!(".{name}.new"));
    app_from_dmg(dmg, &new)?;
    match version_at(&new.join("Contents/Resources")) {
        Ok(v) if v == to => {}
        got => {
            let _ = std::fs::remove_dir_all(&new);
            return tk::exit(format!("The .dmg holds version {}, not {to}: nothing was changed.", got.unwrap_or_else(|_| "?".into())));
        }
    }
    let bdir = backups.join(format!("{from}-to-{to}-{}", local_time(true)));
    if let Err(e) = swap_in(&new, &bundle, &bdir.join(&name)) {
        let _ = std::fs::remove_dir_all(&new);
        let _ = std::fs::remove_dir_all(&bdir);
        return tk::exit(format!("Couldn't replace the app, so nothing was changed: {}", oserr(&e, &bundle)));
    }
    write_record(&bdir, &vec![("kind".into(), s("mac-app")), ("from".into(), s(from)), ("to".into(), s(to)), ("at".into(), s(local_time(false))),
                              ("app".into(), s(ps(&bundle)))])?;
    for d in backup_dirs(backups) {
        // an earlier update's app (a zip's or a setup's records hold no app)
        if d != bdir && read_text(&d.join("update.json")).is_ok_and(|t| t.contains("\"mac-app\"")) {
            let _ = std::fs::remove_dir_all(&d);
        }
    }
    prune(backups);
    host::log(&format!("Updated {from} → {to}: {} swapped. The old app: {}", ps(&bundle), ps(&bdir)));
    r.push(("backup".into(), s(ps(&bdir))));
    Ok(r)
}

/// The app inside a .dmg copied to `dest`: mounted read-only where Finder doesn't show it, copied with ditto (which
/// keeps the signature's attributes), unmounted.
fn app_from_dmg(dmg: &Path, dest: &Path) -> Result<(), Error> {
    let mnt = dmg.with_extension("mount");
    let run = |prog: &str, args: &[&std::ffi::OsStr]| -> Result<(), String> {
        let o = std::process::Command::new(prog).args(args).stdin(std::process::Stdio::null()).output().map_err(|e| format!("{prog}: {e}"))?;
        if o.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&o.stderr).trim().to_string()) }
    };
    let detach = |force: bool| {
        let mut a: Vec<&std::ffi::OsStr> = vec!["detach".as_ref(), mnt.as_os_str(), "-quiet".as_ref()];
        if force {
            a.push("-force".as_ref());
        }
        run("hdiutil", &a)
    };
    if mnt.exists() {
        let _ = detach(true); // an earlier run's, if it stopped halfway
        let _ = std::fs::remove_dir(&mnt);
    }
    std::fs::create_dir_all(&mnt)?;
    let attach: [&std::ffi::OsStr; 8] = ["attach".as_ref(), "-nobrowse".as_ref(), "-readonly".as_ref(), "-noautoopen".as_ref(),
                                         "-noverify".as_ref(), "-mountpoint".as_ref(), mnt.as_os_str(), dmg.as_os_str()];
    if let Err(e) = run("hdiutil", &attach) {
        let _ = std::fs::remove_dir(&mnt);
        return tk::exit(format!("Couldn't open {}: {e}", ps(dmg)));
    }
    let copied = (|| -> Result<(), String> {
        let src = std::fs::read_dir(&mnt).map_err(|e| oserr(&e, &mnt))?.flatten().map(|e| e.path())
            .find(|p| p.extension().is_some_and(|x| x == "app")).ok_or("there's no app in it")?;
        let _ = std::fs::remove_dir_all(dest);
        run("ditto", &[src.as_os_str(), dest.as_os_str()])
    })();
    if detach(false).is_err() {
        let _ = detach(true);
    }
    let _ = std::fs::remove_dir(&mnt);
    copied.or_else(|e| {
        let _ = std::fs::remove_dir_all(dest);
        tk::exit(format!("Couldn't copy the app out of {}: {e}", ps(dmg)))
    })
}

/// `new` into `cur`'s place, `cur` moved to `keep` first; if `new` can't go in, `cur` goes back.
fn swap_in(new: &Path, cur: &Path, keep: &Path) -> std::io::Result<()> {
    if let Some(d) = keep.parent() {
        std::fs::create_dir_all(d)?;
    }
    shmove(cur, keep)?;
    if let Err(e) = std::fs::rename(new, cur) {
        let _ = shmove(keep, cur);
        return Err(e);
    }
    Ok(())
}

/// update.undo(dry_run): back to the version before the last update.
fn do_undo(dry: bool) -> Result<Row, Error> {
    undo_at(dry, &wj::app_dir(), &backups_dir())
}

/// update.undo(dry_run, app, backups)
fn undo_at(dry: bool, app: &Path, backups: &Path) -> Result<Row, Error> {
    let Some((bdir, rec)) = last_backup(backups)? else { return tk::exit("There's no update to undo.") };
    let now = version_at(app)?;
    let f = |k: &str| field(&rec, k).cloned().ok_or_else(|| Error::Py(format!("KeyError: '{k}'")));
    let to = f("to")?;
    if to != s(&now) {
        return tk::exit(format!("This is version {now}, not the {} the last update installed: nothing to undo.", super::webread::py_str(&to)));
    }
    let mut out: Row;
    let kind = f("kind")?;
    if kind == s("mac-app") || kind == s("win-installer") {
        let back = super::webread::py_str(&f("from")?);
        out = vec![("from".into(), s(&now)), ("to".into(), s(&back)), ("changed".into(), Json::Bool(true))];
        if kind == s("mac-app") {
            let cur = PathBuf::from(super::webread::py_str(&f("app")?));
            let name = cur.file_name().map(|n| n.to_os_string()).unwrap_or_default();
            let kept = bdir.join(&name);
            if !kept.is_dir() {
                return tk::exit(format!("The app from version {back} isn't in {} any more: nothing to go back to.", ps(&bdir)));
            }
            out.push(("note".into(), s(format!("Puts back the app of version {back}, kept from before the update."))));
            if !dry {
                let aside = cur.with_file_name(format!(".{}.old", name.to_string_lossy()));
                let _ = std::fs::remove_dir_all(&aside);
                swap_in(&kept, &cur, &aside).map_err(|e| Error::Py(oserr(&e, &cur)))?;
                let _ = std::fs::remove_dir_all(&aside);
            }
        } else {
            // the earlier release's setup, run as an update's is
            let rels = wj::releases(false)?;
            let rel = rels.iter().find(|r| wj::jstr(r, "version") == back);
            let Some(asset) = rel.and_then(|r| field(r, "setup")).filter(|a| a.truthy()) else {
                return tk::exit(format!("Release {back} has no Windows setup on GitHub to go back with."));
            };
            if dry {
                out.push(("note".into(), s(format!("Downloads release {back}'s Windows setup; then the analyzer stops, the setup \
                    puts version {back} back (a small window shows its progress) and starts the analyzer again."))));
            } else {
                let z = download(asset)?;
                let r = setup_update(&z, &now, &back, false, None)?;
                out.push(("note".into(), get_k(&r, "note").cloned().unwrap_or(Json::Null)));
            }
        }
    } else if kind == s("git") {
        if let Some(why) = wj::git_blocker_at(app) {
            return tk::exit(why);
        }
        let to_commit = f("to_commit")?;
        if s(git_out(app, &["rev-parse", "HEAD"])?) != to_commit {
            return tk::exit("The clone moved on since the update: go back with git yourself.");
        }
        let from_commit = super::webread::py_str(&f("from_commit")?);
        out = vec![("from".into(), s(&now)), ("to".into(), f("from")?), ("changed".into(), Json::Bool(true)),
                   ("note".into(), s(format!("Back to commit {}.", from_commit.chars().take(9).collect::<String>())))];
        if !dry {
            git_out(app, &["reset", "--keep", &from_commit])?;
        }
    } else {
        let n = |k: &str| list_of(&rec, k).len() as i64;
        for k in ["changed", "removed", "added"] {
            f(k)?;
        }
        out = vec![("from".into(), s(&now)), ("to".into(), f("from")?), ("changed".into(), Json::Bool(true)),
                   ("files_put_back".into(), Json::Int(n("changed") + n("removed"))), ("files_removed".into(), Json::Int(n("added")))];
        if !dry {
            restore(&rec, &bdir, app, None)?;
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
            host::log("Start the analyzer again (its launcher, or `dj-track-analyzer web`) to use this version.");
        }
        Ok(Done::Code(ExitCode::SUCCESS))
    })())
}

#[cfg(test)]
mod tests {
    /// test_tools.py's rubberband_download_is_checked: a download that isn't the zip installs nothing and leaves a
    /// Rubber Band installed earlier as it was.
    #[test]
    fn rubberband_download_is_checked() {
        let d = std::env::temp_dir().join(format!("djta-rb-{}", std::process::id()));
        let dest = d.join("tools").join("rubberband");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("rubberband.exe"), b"an earlier one").unwrap();
        let z = d.join("rubberband.zip");
        std::fs::write(&z, b"not the zip").unwrap();
        let e = super::unpack_rubberband(&z, super::RUBBERBAND_WINDOWS.1, &dest).unwrap_err();
        assert!(format!("{e:?}").contains("isn't the expected file"), "{e:?}");
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 1);
        assert_eq!(std::fs::read(dest.join("rubberband.exe")).unwrap(), b"an earlier one");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// An update removes what the new version dropped from src/ and resources/, nothing elsewhere.
    #[test]
    fn files_the_new_version_dropped_are_removed() {
        let app = std::env::temp_dir().join(format!("djta-gone-{}", std::process::id()));
        for f in ["src/a.py", "src/b.py", "resources/web/x.js", "resources/web/y.js", "data/mine.json", "README.md"] {
            std::fs::create_dir_all(app.join(f).parent().unwrap()).unwrap();
            std::fs::write(app.join(f), b"x").unwrap();
        }
        let names = ["src/a.py", "resources/web/x.js"].into_iter().collect();
        let mut got = super::gone(&app, &names);
        got.sort();
        assert_eq!(got, ["resources/web/y.js", "src/b.py"]);
        let _ = std::fs::remove_dir_all(&app);
    }

    // ---- test_update.py ----

    use super::*;
    use std::collections::BTreeMap;

    const OLD: [(&str, &str); 9] = [
        ("pyproject.toml", "name = \"x\"\nversion = \"1.0.1\"\n"),
        ("src/dj_track_analyzer/__init__.py", ""),
        ("src/dj_track_analyzer/a.py", "A = 1\n"),
        ("src/dj_track_analyzer/gone.py", "GONE = 1\n"),
        ("README.md", "old readme\n"),
        ("Start.command", "#!/bin/bash\necho old\n"),
        ("data/collection.db", "your scans"),
        ("logs/run.json", "{}"),
        ("notes-of-mine.txt", "mine"), // not the app's, not in the zip: stays
    ];
    const NEW: [(&str, &str); 8] = [
        ("pyproject.toml", "name = \"x\"\nversion = \"1.0.2\"\n"),
        ("src/dj_track_analyzer/__init__.py", ""),
        ("src/dj_track_analyzer/a.py", "A = 2\n"),
        ("src/dj_track_analyzer/b.py", "B = 1\n"),
        ("README.md", "old readme\n"),
        ("Start.command", "#!/bin/bash\necho new\n"),
        ("data/collection.db", "a zip must never write here"),
        ("logs/.gitkeep", ""),
    ];
    const TOP: &str = "puppi3s-track-analyzer-1.0.2/";

    struct Tmp(PathBuf);

    impl Tmp {
        fn new(name: &str) -> Tmp {
            static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let d = std::env::temp_dir().join(format!("djta-update-{name}-{}-{}", std::process::id(),
                                                       N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Tmp(d)
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write_all(root: &Path, files: &[(&str, &str)]) {
        for (rel, text) in files {
            std::fs::create_dir_all(root.join(rel).parent().unwrap()).unwrap();
            std::fs::write(root.join(rel), text).unwrap();
        }
    }

    /// The app folder as 1.0.1 left it, with Python's cache.
    fn make_app(root: &Path) -> PathBuf {
        let app = root.join("app");
        write_all(&app, &OLD);
        write_all(&app, &[("src/dj_track_analyzer/__pycache__/a.cpython-311.pyc", "cache")]);
        app
    }

    /// A release zip (stored, as made on Unix: the launchers executable).
    fn make_zip(root: &Path, files: &[(&str, &str)]) -> PathBuf {
        let (mut out, mut central) = (vec![], vec![]);
        for (rel, text) in files {
            let name = format!("{TOP}{rel}");
            let mut crc = flate2::Crc::new();
            crc.update(text.as_bytes());
            let (crc, n) = (crc.sum(), text.len() as u32);
            let mode: u32 = if rel.ends_with(".command") { 0o100755 } else { 0o100644 };
            let at = out.len() as u32;
            let head = |sig: u32| -> Vec<u8> {
                let mut h = sig.to_le_bytes().to_vec();
                if sig == 0x02014b50 {
                    h.extend((3u16 << 8 | 20).to_le_bytes()); // made by: Unix
                }
                for v in [20u16, 0, 0, 0, 0x21] {
                    h.extend(v.to_le_bytes()); // version, flags, stored, time, date
                }
                for v in [crc, n, n] {
                    h.extend(v.to_le_bytes());
                }
                h.extend((name.len() as u16).to_le_bytes());
                h.extend(0u16.to_le_bytes());
                h
            };
            out.extend(head(0x04034b50));
            out.extend(name.as_bytes());
            out.extend(text.as_bytes());
            let mut c = head(0x02014b50);
            for v in [0u16, 0, 0] {
                c.extend(v.to_le_bytes()); // comment, disk, internal attributes
            }
            c.extend((mode << 16).to_le_bytes());
            c.extend(at.to_le_bytes());
            c.extend(name.as_bytes());
            central.push(c);
        }
        let (cd_at, cd): (u32, Vec<u8>) = (out.len() as u32, central.concat());
        out.extend(&cd);
        out.extend(0x06054b50u32.to_le_bytes());
        for v in [0u16, 0, files.len() as u16, files.len() as u16] {
            out.extend(v.to_le_bytes());
        }
        out.extend((cd.len() as u32).to_le_bytes());
        out.extend(cd_at.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        let z = root.join("release.zip");
        std::fs::write(&z, out).unwrap();
        z
    }

    fn snapshot(app: &Path) -> BTreeMap<String, Vec<u8>> {
        fn walk(d: &Path, out: &mut Vec<PathBuf>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                if e.path().is_dir() { walk(&e.path(), out) } else { out.push(e.path()) }
            }
        }
        let mut files = vec![];
        walk(app, &mut files);
        files.into_iter().map(|p| (p.strip_prefix(app).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read(&p).unwrap())).collect()
    }

    fn message<T: std::fmt::Debug>(r: Result<T, Error>) -> String {
        format!("{:?}", r.unwrap_err())
    }

    fn text(r: &Row, k: &str) -> String {
        match get_k(r, k) {
            Some(Json::Str(t)) => t.clone(),
            other => panic!("{k}: {other:?}"),
        }
    }

    #[cfg(unix)] // Windows' replace moves a folder in the way aside, as it does a running program
    #[test]
    fn a_failed_write_leaves_no_temporary_file() {
        let t = Tmp::new("fail");
        let dest = t.0.join("a.py");
        std::fs::create_dir_all(dest.join("in-the-way")).unwrap(); // the rename fails: a folder that isn't empty
        assert!(replace(&dest, b"x", None).is_err());
        assert_eq!(std::fs::read_dir(&t.0).unwrap().count(), 1);
    }

    /// A model download takes its name only when it matches its pin: a wrong file is deleted with its temporary
    /// name, nothing left behind; a file with no pin is kept (curl's file:// stands in for the hosts).
    #[test]
    fn a_model_download_is_kept_only_when_its_sha256_matches() {
        let t = Tmp::new("model-pin");
        let (src, folder) = (t.0.join("src"), t.0.join("models"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        let p = src.to_string_lossy().replace('\\', "/");  // file:///tmp/x, file:///C:/x
        let url = |n: &str| format!("file://{}{p}/{n}", if p.starts_with('/') { "" } else { "/" });
        let pinned = "mood_sad-discogs-effnet-1.json";
        std::fs::write(src.join(pinned), b"not the model").unwrap();
        assert!(fetch_model(&url(pinned), &folder, pinned) == Fetched::No);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
        std::fs::write(src.join("unpinned.json"), b"{}").unwrap();
        assert!(fetch_model(&url("unpinned.json"), &folder, "unpinned.json") == Fetched::Yes);
        assert_eq!(std::fs::read(folder.join("unpinned.json")).unwrap(), b"{}");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    }

    #[test]
    fn install_writes_only_the_apps_files_and_undo_puts_them_back() {
        let t = Tmp::new("install");
        let (app, backups) = (make_app(&t.0), t.0.join("backups"));
        let before = snapshot(&app);
        let p = plan(&make_zip(&t.0, &NEW), &app).unwrap();
        assert_eq!((p.from.as_str(), p.to.as_str()), ("1.0.1", "1.0.2"));
        assert_eq!(p.added, ["src/dj_track_analyzer/b.py"]);
        let mut changed = p.changed.clone();
        changed.sort();
        assert_eq!(changed, ["Start.command", "pyproject.toml", "src/dj_track_analyzer/a.py"]);
        assert_eq!(p.removed, ["src/dj_track_analyzer/gone.py"]); // in src/ only; the cache isn't the app's

        let res = install_zip(&make_zip(&t.0, &NEW), &app, &backups).unwrap();
        assert!(get_k(&res, "changed").unwrap().truthy() && Path::new(&text(&res, "backup")).is_dir());
        assert_eq!(version_at(&app).unwrap(), "1.0.2");
        assert_eq!(std::fs::read_to_string(app.join("src/dj_track_analyzer/a.py")).unwrap(), "A = 2\n");
        assert!(!app.join("src/dj_track_analyzer/gone.py").exists());
        assert_eq!(std::fs::read_to_string(app.join("data/collection.db")).unwrap(), "your scans"); // protected
        assert!(app.join("logs/run.json").exists() && !app.join("logs/.gitkeep").exists());
        assert_eq!(std::fs::read_to_string(app.join("notes-of-mine.txt")).unwrap(), "mine");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert!(std::fs::metadata(app.join("Start.command")).unwrap().permissions().mode() & 0o100 != 0); // still runnable
        }
        assert!(!snapshot(&app).keys().any(|k| k.ends_with(".update-part")));

        let dry = undo_at(true, &app, &backups).unwrap();
        assert_eq!(text(&dry, "to"), "1.0.1");
        assert_eq!(version_at(&app).unwrap(), "1.0.2"); // a dry run changes nothing
        undo_at(false, &app, &backups).unwrap();
        assert_eq!(snapshot(&app), before);
        assert!(message(undo_at(false, &app, &backups)).contains("no update to undo"));
    }

    /// 1.x's files outside src/ that 2.0 doesn't have go with 2.0's update, and the folders they leave empty; an undo
    /// puts them back; one the new zip has again stays.
    #[test]
    fn a_1x_installs_leftovers_go_and_undo_puts_them_back() {
        let t = Tmp::new("leftovers");
        let (app, backups) = (make_app(&t.0), t.0.join("backups"));
        let left = [("uv.lock", "lock"), ("tests/conftest.py", "x"), ("tests/groove_genre/puppi3_sets.json", "{}"),
                    ("dsp/tools/gen_bpm_tables.py", "x"), ("dsp/tools/mine.txt", "not 1.x's")];
        write_all(&app, &left);
        let before = snapshot(&app);
        let mut with_lock = NEW.to_vec();
        with_lock.push(("uv.lock", "lock"));
        let mut removed = plan(&make_zip(&t.0, &with_lock), &app).unwrap().removed;
        removed.sort();
        assert_eq!(removed, ["dsp/tools/gen_bpm_tables.py", "src/dj_track_analyzer/gone.py", "tests/conftest.py",
                             "tests/groove_genre/puppi3_sets.json"]); // uv.lock is the new zip's too
        install_zip(&make_zip(&t.0, &NEW), &app, &backups).unwrap();
        assert!(!app.join("uv.lock").exists() && !app.join("tests").exists() && !app.join("dsp/tools/gen_bpm_tables.py").exists());
        assert_eq!(std::fs::read_to_string(app.join("dsp/tools/mine.txt")).unwrap(), "not 1.x's");
        assert!(app.join("src/dj_track_analyzer").is_dir());
        undo_at(false, &app, &backups).unwrap();
        assert_eq!(snapshot(&app), before);
    }

    #[test]
    fn installing_the_same_release_again_changes_nothing() {
        let t = Tmp::new("again");
        let (app, backups) = (make_app(&t.0), t.0.join("backups"));
        install_zip(&make_zip(&t.0, &NEW), &app, &backups).unwrap();
        let again = install_zip(&make_zip(&t.0, &NEW), &app, &backups).unwrap();
        assert!(!get_k(&again, "changed").unwrap().truthy());
    }

    #[test]
    fn a_failure_halfway_puts_everything_back() {
        let t = Tmp::new("halfway");
        let (app, backups) = (make_app(&t.0), t.0.join("backups"));
        let before = snapshot(&app);
        let calls = std::cell::Cell::new(0);
        let flaky = |dest: &Path, data: &[u8], mode: Option<u32>| {
            calls.set(calls.get() + 1);
            if calls.get() == 3 {
                return Err("disk full".to_string());
            }
            replace(dest, data, mode)
        };
        let m = message(install_zip_with(&make_zip(&t.0, &NEW), &app, &backups, flaky));
        assert!(m.contains("nothing was changed") && m.contains("disk full"), "{m}");
        assert_eq!(snapshot(&app), before);
        assert!(last_backup(&backups).unwrap().is_none());
    }

    #[test]
    fn a_wrong_zip_is_refused() {
        let with = |extra: (&'static str, &'static str)| { let mut v = NEW.to_vec(); v.push(extra); v };
        for (files, why) in [(with(("../escape.py", "x")), "unsafe path"),
                             (with(("src/a.py:hidden", "x")), "unsafe path"), // an NTFS stream
                             (vec![("pyproject.toml", "x")], "isn't Puppi3")] {
            let t = Tmp::new("wrong");
            let app = make_app(&t.0);
            let before = snapshot(&app);
            let m = message(install_zip(&make_zip(&t.0, &files), &app, &t.0.join("backups")));
            assert!(m.contains(why), "{m}");
            assert_eq!(snapshot(&app), before);
        }
    }

    #[test]
    fn a_dev_zip_brings_its_commit_and_a_release_takes_it_away() {
        let sha = "a".repeat(40);
        let t = Tmp::new("commit");
        let (app, backups) = (make_app(&t.0), t.0.join("backups"));
        assert_eq!(wj::installed_commit_at(&app), None);
        let commit = format!("{sha}\n");
        let mut dev = NEW.to_vec();
        dev.push(("COMMIT", &commit));
        install_zip(&make_zip(&t.0, &dev), &app, &backups).unwrap();
        assert_eq!(wj::installed_commit_at(&app), Some(sha.clone()));
        let mut newer = NEW.to_vec();
        newer[0].1 = "name = \"x\"\nversion = \"1.0.3\"\n";
        assert!(plan(&make_zip(&t.0, &newer), &app).unwrap().removed.contains(&"COMMIT".to_string()));
        install_zip(&make_zip(&t.0, &newer), &app, &backups).unwrap();
        assert!(wj::installed_commit_at(&app).is_none() && !app.join("COMMIT").exists());
        undo_at(false, &app, &backups).unwrap(); // going back puts the dev build's commit back too
        assert_eq!(wj::installed_commit_at(&app), Some(sha));
    }

    fn git(cwd: &Path, args: &[&str]) {
        let st = std::process::Command::new("git").args(args).current_dir(cwd)
            .envs([("GIT_AUTHOR_NAME", "t"), ("GIT_AUTHOR_EMAIL", "t@t"), ("GIT_COMMITTER_NAME", "t"), ("GIT_COMMITTER_EMAIL", "t@t")])
            .env("GIT_CONFIG_GLOBAL", cwd.join("no-gitconfig")).env("GIT_CONFIG_NOSYSTEM", "1")
            .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().unwrap();
        assert!(st.success(), "git {args:?}");
    }

    #[test]
    fn a_pull_that_moves_the_app_to_the_top_takes_your_data_along() {
        if wj::which("git").is_none() {
            eprintln!("skipped: needs git");
            return;
        }
        let t = Tmp::new("move");
        let (origin, clone, backups) = (t.0.join("origin"), t.0.join("clone"), t.0.join("backups"));
        std::fs::create_dir(&origin).unwrap();
        git(&origin, &["init", "-q", "-b", "main"]);
        write_all(&origin, &[("README.md", "index\n"), ("track-analyzer/pyproject.toml", "version = \"1.0.1\"\n"),
                             ("track-analyzer/src/a.py", "A = 1\n"), ("track-analyzer/docs/GUIDE.html", "guide"),
                             ("track-analyzer/.gitignore", "data/\nlogs/\n.venv/\n__pycache__/\n*.local.*\n")]);
        git(&origin, &["add", "-A"]);
        git(&origin, &["commit", "-qm", "one"]);
        git(&t.0, &["clone", "-q", origin.to_str().unwrap(), clone.to_str().unwrap()]);
        let app = clone.join("track-analyzer");
        write_all(&app, &[("data/collection.db", "your scans"), ("logs/run.json", "{}"), ("docs/POSTING.local.html", "mine"),
                          (".venv/bin/python", ""), ("src/__pycache__/a.pyc", ""), ("CLAUDE.local.md", "notes")]);
        std::fs::remove_file(origin.join("README.md")).unwrap();
        let mut moving: Vec<String> = std::fs::read_dir(origin.join("track-analyzer")).unwrap().flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        moving.sort();
        for n in moving {
            git(&origin, &["mv", &format!("track-analyzer/{n}"), &n]); // the move: everything up one folder
        }
        std::fs::write(origin.join("pyproject.toml"), "version = \"1.0.2\"\n").unwrap();
        git(&origin, &["add", "-A"]);
        git(&origin, &["commit", "-qm", "two"]);

        let res = git_update(&app, false, &backups).unwrap();
        assert_eq!(text(&res, "to"), "1.0.2");
        assert_eq!(text(&res, "moved_to"), ps(&clone));
        assert!(get_k(&res, "no_restart").unwrap().truthy() && !get_k(&res, "not_moved").unwrap().truthy());
        assert_eq!(std::fs::read_to_string(clone.join("data/collection.db")).unwrap(), "your scans");
        assert!(clone.join("logs/run.json").exists() && clone.join("CLAUDE.local.md").exists());
        assert_eq!(std::fs::read_to_string(clone.join("docs/POSTING.local.html")).unwrap(), "mine");
        assert!(clone.join("docs/GUIDE.html").exists());
        let left: Vec<String> = std::fs::read_dir(&app).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(left, [".venv"]); // left for the old launcher; the new one makes its own
        assert!(!backups.exists()); // no undo across the move
    }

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

    /// A macOS package's app (stage 15b-4): `<dir>/<name>.app/Contents/Resources` holding version `v`.
    fn make_bundle(dir: &Path, v: &str) -> PathBuf {
        let res = dir.join("Puppi3's Track Analyzer.app/Contents/Resources");
        write_all(&res, &[("pyproject.toml", &format!("version = \"{v}\"\n")), ("INSTALL_KIND", "mac-app\n")]);
        write_all(&dir.join("Puppi3's Track Analyzer.app/Contents/MacOS"), &[("dj-track-analyzer", v)]);
        res
    }

    /// The new app goes in with the old one kept; when the new one can't go in, the old one is back where it was.
    #[test]
    fn an_app_swap_keeps_the_old_one_or_puts_it_back() {
        let t = Tmp::new("swap");
        let (cur, new, keep) = (t.0.join("A.app"), t.0.join(".A.app.new"), t.0.join("backups/x/A.app"));
        write_all(&cur, &[("v", "old")]);
        write_all(&new, &[("v", "new")]);
        swap_in(&new, &cur, &keep).unwrap();
        assert_eq!(std::fs::read_to_string(cur.join("v")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(keep.join("v")).unwrap(), "old");
        assert!(!new.exists());
        // no new app to put in: the current one stays
        let keep2 = t.0.join("backups/y/A.app");
        assert!(swap_in(&t.0.join("missing.app"), &cur, &keep2).is_err());
        assert_eq!(std::fs::read_to_string(cur.join("v")).unwrap(), "new");
        assert!(!keep2.exists());
    }

    /// Going back on the Mac swaps the kept app in again; the newer one is removed, with the backup.
    #[test]
    fn going_back_puts_the_kept_app_back() {
        let t = Tmp::new("app-undo");
        let res = make_bundle(&t.0.join("Applications"), "2.1.0");
        let bundle = res.parent().unwrap().parent().unwrap().to_path_buf();
        let backups = t.0.join("app-backups");
        let bdir = backups.join("2.0.0-to-2.1.0-x");
        make_bundle(&bdir, "2.0.0");
        write_record(&bdir, &vec![("kind".into(), s("mac-app")), ("from".into(), s("2.0.0")), ("to".into(), s("2.1.0")),
                                  ("at".into(), s("x")), ("app".into(), s(ps(&bundle)))]).unwrap();
        let dry = undo_at(true, &res, &backups).unwrap();
        assert_eq!((text(&dry, "to"), version_at(&res).unwrap()), ("2.0.0".into(), "2.1.0".into()));
        let done = undo_at(false, &res, &backups).unwrap();
        assert_eq!(text(&done, "to"), "2.0.0");
        assert_eq!(version_at(&res).unwrap(), "2.0.0");
        assert!(!bdir.exists());
        let left: Vec<String> = std::fs::read_dir(t.0.join("Applications")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(left, ["Puppi3's Track Analyzer.app"]); // the newer one isn't left aside
    }

    /// The whole Mac update from a real .dmg (hdiutil): the old app kept in app-backups, only the newest kept app
    /// stays, and a .dmg of another version changes nothing.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_dmg_update_swaps_the_app() {
        let t = Tmp::new("dmg");
        let res = make_bundle(&t.0.join("Applications"), "2.0.0");
        let backups = t.0.join("app-backups");
        let old_kept = backups.join("1.9.0-to-2.0.0-x");
        make_bundle(&old_kept, "1.9.0");
        write_record(&old_kept, &vec![("kind".into(), s("mac-app")), ("from".into(), s("1.9.0")), ("to".into(), s("2.0.0"))]).unwrap();
        let src = t.0.join("dmg-src");
        make_bundle(&src, "2.1.0");
        let dmg = t.0.join("updates/x-2.1.0-macos-arm64.dmg");
        std::fs::create_dir_all(dmg.parent().unwrap()).unwrap();
        let ok = std::process::Command::new("hdiutil").args(["create", "-quiet", "-fs", "HFS+", "-format", "UDZO", "-srcfolder"])
            .arg(&src).arg(&dmg).status().unwrap().success();
        assert!(ok);
        // the wrong version: nothing changes
        assert!(message(mac_update(&dmg, &res, "2.0.0", "2.2.0", false, &backups)).contains("holds version 2.1.0, not 2.2.0"));
        assert_eq!(version_at(&res).unwrap(), "2.0.0");
        let dry = mac_update(&dmg, &res, "2.0.0", "2.1.0", true, &backups).unwrap();
        assert!(text(&dry, "note").contains("replaced by version 2.1.0's"));
        let r = mac_update(&dmg, &res, "2.0.0", "2.1.0", false, &backups).unwrap();
        assert_eq!(version_at(&res).unwrap(), "2.1.0");
        let kept = PathBuf::from(text(&r, "backup"));
        assert_eq!(version_at(&kept.join("Puppi3's Track Analyzer.app/Contents/Resources")).unwrap(), "2.0.0");
        assert!(!old_kept.exists()); // one kept app is enough
        assert!(!dmg.with_extension("mount").exists());
        assert_eq!(std::fs::read_dir(t.0.join("Applications")).unwrap().count(), 1); // no .new left
        undo_at(false, &res, &backups).unwrap();
        assert_eq!(version_at(&res).unwrap(), "2.0.0");
    }
}
