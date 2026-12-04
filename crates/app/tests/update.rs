//! Updating the app through the command line and the page, and the launchers that start it again after an update
//! (tests/test_update.py's update_says_so_when_already_newest, the_page_runs_update_as_a_previewed_writer,
//! the_channel_setting and the launcher tests ported, docs/RUST-tests.md; installing, undoing and the releases are
//! appcmds.rs's and webjobs.rs's unit tests). GitHub is never asked: TRACK_ANALYZER_RELEASES holds its answers and
//! TRACK_ANALYZER_APP is a made-up app folder.

mod common;
use common::*;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// A made-up installed app at version 1.0.1, and GitHub's release list saying 1.0.1 is the newest.
fn installed(lib: &Lib) -> (PathBuf, PathBuf) {
    let app = lib.tmp.0.join("app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("pyproject.toml"), "name = \"x\"\nversion = \"1.0.1\"\n").unwrap();
    let releases = lib.tmp.0.join("releases");
    std::fs::create_dir_all(&releases).unwrap();
    std::fs::write(releases.join("puppi3-music__puppi3s-track-analyzer.json"), r#"[{"tag_name": "v1.0.1", "assets": []}]"#).unwrap();
    (app, releases)
}

fn env<'a>(app: &'a Path, releases: &'a Path) -> [(&'static str, &'a OsStr); 2] {
    [("TRACK_ANALYZER_APP", app.as_os_str()), ("TRACK_ANALYZER_RELEASES", releases.as_os_str())]
}

#[test]
fn update_says_so_when_already_newest() {
    let lib = library();
    let (app, releases) = installed(&lib);
    let r = lib.command(&["update"]).envs(env(&app, &releases)).output().unwrap();
    let out = String::from_utf8(r.stdout).unwrap();
    assert!(r.status.success(), "{out}{}", String::from_utf8_lossy(&r.stderr));
    let res = store::pyjson::loads(&out[out.find('{').unwrap()..]).unwrap();
    assert_eq!(at(&res, "changed"), &Json::Bool(false));
    assert!(str_of(at(&res, "note")).contains("Already the newest"), "{out}");
}

#[test]
fn the_page_runs_update_as_a_previewed_writer() {
    let lib = library();
    let (app, releases) = installed(&lib);
    let web = lib.web_with(&[], &env(&app, &releases));
    let args = |j: &Json| str_of(at(j, "command")).split_once("dj-track-analyzer ").unwrap().1.to_string();
    let empty = Json::Object(vec![]);
    assert_eq!(args(&job(&web, "update", empty.clone(), true)), "update --dry-run"); // previewed: it writes
    assert_eq!(args(&job(&web, "update_undo", empty, false)), "update --undo");
    assert_eq!(str_of(at(at(&web.get("/api/setup"), "undo"), "update")), "update_undo");
}

#[test]
fn the_channel_setting() {
    let lib = library();
    let (app, releases) = installed(&lib);
    let web = lib.web_with(&[], &env(&app, &releases));
    let channel = || str_of(at(&web.get("/api/update"), "channel")).to_string();
    assert_eq!(channel(), "stable");
    let set = |c: &str| web.post("/api/update/settings", &body(vec![("channel", Json::Str(c.into()))]));
    assert_eq!(set("dev").0, 200);
    assert_eq!(channel(), "dev");
    let (st, r) = set("nightly");
    assert!(st >= 400 && store::pyjson::dumps(&r).contains("nightly"), "{st}");
    assert_eq!(channel(), "dev");
    assert_eq!(set("stable").0, 200);
    assert_eq!(channel(), "stable");
}

// ---- the launchers ----

fn launcher(ext: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../Start Puppi3's Track Analyzer.{ext}"))).unwrap()
}

#[test]
fn launchers_run_the_binary_with_its_own_ffmpeg() {
    // FFmpeg's libraries sit beside the binary (docs/RUST.md 15-5c): the .venv's PyAV folders on the library path
    // would be found first by file name, so they stay off it; the binary finds TensorFlow itself (15-5d), so nothing
    // goes on the library path or PATH for it
    let mac = String::from_utf8(launcher("command")).unwrap();
    assert!(mac.contains("bin/$SYS/dj-track-analyzer") && mac.contains("\"$APP\" web $OPEN"));
    // no Python and no uv since 2.0 (stage 15-9): the binary is the app
    assert!(!mac.contains("uv ") && !mac.contains("TRACK_ANALYZER_PYTHON") && !mac.contains(".venv"));
    for no in ["av/.dylibs", "av.libs", "LIBRARY_PATH", "tensorflow"] {
        assert!(!mac.contains(no), "{no}");
    }
    assert!(mac.contains("hw.optional.arm64")); // Intel Macs stay on 1.5, told so
    let win = String::from_utf8(launcher("bat")).unwrap();
    assert!(win.contains("bin\\windows-x86_64\\dj-track-analyzer.exe") && win.contains("%APP% web %OPEN%"));
    assert!(!win.contains("uv ") && !win.contains("TRACK_ANALYZER_PYTHON") && !win.contains(".venv"));
    assert!(!win.contains("av.libs") && !win.contains("tensorflow"));
}

#[test]
fn launchers_restart_after_an_update() {
    let mac = String::from_utf8(launcher("command")).unwrap();
    assert!(mac.contains("TRACK_ANALYZER_LAUNCHER=1") && mac.contains("= 75 ]") && !mac.contains("exec uv run"));
    let win = String::from_utf8(launcher("bat")).unwrap();
    assert!(win.contains("TRACK_ANALYZER_LAUNCHER=1") && win.contains("errorlevel 75"));
    // the page exits with 75 to be started again: webjobs.rs's restart_code_is_the_launchers
}

/// cmd.exe reads a running batch file line by line from its byte offset, also after the file was replaced. The
/// launchers of 1.0.1 and before were still running `uv run … web` when an update replaced them, and read on at byte
/// 1817 (1863 with CRLF) once it ended. A new launcher shorter than that ends there instead of running half a line of
/// itself.
#[test]
fn windows_launcher_stays_short() {
    let win = launcher("bat");
    assert!(win.len() < 1800);
    assert!(String::from_utf8(win).unwrap().replace("\r\n", "\n").len() < 1800);
}

/// An update replaces a running 1.x .bat; once its page exits with 75, its `goto :run` finds this file's `:run`
/// (cmd.exe looks a label up in the file as it is now) and goes on from there with only the variables 1.x set. So
/// every variable the lines below `:run` use is set below it, but OPEN, which every 1.x launcher sets (otherwise
/// `%APP% web` was just `web`, and the window closed).
#[test]
fn windows_launcher_runs_from_its_label() {
    let win = String::from_utf8(launcher("bat")).unwrap().replace("\r\n", "\n");
    let (_, after) = win.split_once("\n:run\n").unwrap();
    let used: std::collections::BTreeSet<&str> = after.split('%').skip(1).step_by(2)
        .filter(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).collect();
    for v in used {
        assert!(v == "OPEN" || after.contains(&format!("set \"{v}=")), "%{v}% isn't set below :run");
    }
    assert!(after.find("set \"APP=bin\\windows-x86_64\\").unwrap() < after.find("%APP% web").unwrap());
    let old = String::from_utf8(std::process::Command::new("git").args(["show", "v1.5.0:track-analyzer/Start Puppi3's Track Analyzer.bat"])
        .current_dir(env!("CARGO_MANIFEST_DIR")).output().map(|o| o.stdout).unwrap_or_default()).unwrap();
    if !old.is_empty() {
        assert!(old.contains("set \"OPEN=\"") && old.contains("goto :run")); // what the test leans on
    }
}

// ---- the 1.x shim (src/dj_track_analyzer/cli.py: a 1.x launcher's `uv run dj-track-analyzer`) ----

/// A Python to run the shim with, as a 1.x install's uv would (None: those tests are skipped).
fn python() -> Option<&'static str> {
    ["python3", "python"].into_iter().find(|p| {
        std::process::Command::new(p).arg("--version").output().is_ok_and(|o| o.status.success())
    })
}

/// The shim in a made-up app folder (`tmp/app/src/dj_track_analyzer/`), with `bin/<system>/` made but empty.
fn shim_app(lib: &Lib) -> (PathBuf, PathBuf) {
    let app = lib.tmp.0.join("app");
    let pkg = app.join("src").join("dj_track_analyzer");
    std::fs::create_dir_all(&pkg).unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src/dj_track_analyzer");
    for f in ["__init__.py", "cli.py"] {
        std::fs::copy(src.join(f), pkg.join(f)).unwrap();
    }
    let system = if cfg!(windows) { "windows-x86_64" } else if cfg!(target_os = "macos") { "macos-arm64" } else { "linux-x86_64" };
    let bin = app.join("bin").join(system);
    std::fs::create_dir_all(&bin).unwrap();
    (app, bin)
}

/// The shim's console script, as `uv run dj-track-analyzer <args>` runs it.
fn shim(py: &str, app: &Path, args: &[&str]) -> std::process::Command {
    let mut c = std::process::Command::new(py);
    c.arg("-c").arg("import sys; sys.path.insert(0, sys.argv.pop(1)); sys.argv[0] = 'dj-track-analyzer'; \
                     from dj_track_analyzer.cli import main; main()")
        .arg(app.join("src")).args(args).stdin(std::process::Stdio::null());
    c
}

#[test]
fn the_shim_runs_the_binary_with_the_same_arguments_and_exit_code() {
    let Some(py) = python() else { return eprintln!("skipped: no python3 here") };
    let lib = library();
    let (app, bin) = shim_app(&lib);
    let out = shim(py, &app, &["web", "--no-open"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("No dj-track-analyzer binary in"));
    if cfg!(windows) {
        // a stand-in binary: cmd.exe, which ends with the code it's given
        let cmd = Path::new(&std::env::var("SystemRoot").unwrap()).join("System32").join("cmd.exe");
        std::fs::copy(cmd, bin.join("dj-track-analyzer.exe")).unwrap();
        for code in ["75", "3"] {
            let out = shim(py, &app, &["/c", &format!("exit {code}")]).output().unwrap();
            assert_eq!(out.status.code().unwrap().to_string(), code);
        }
        return;
    }
    // a stand-in binary that says its arguments and ends with SHIM_CODE (75: the page asks to be started again)
    let exe = bin.join("dj-track-analyzer");
    std::fs::write(&exe, "#!/bin/sh\nprintf '%s\\n' \"$@\"\nexit \"${SHIM_CODE:-0}\"\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    for code in [0, 75] {
        let out = shim(py, &app, &["web", "--no-open", "two words"]).env("SHIM_CODE", code.to_string()).output().unwrap();
        assert_eq!(out.status.code(), Some(code));
        assert_eq!(String::from_utf8_lossy(&out.stdout), "web\n--no-open\ntwo words\n");
    }
}

/// An Intel Mac (no hw.optional.arm64) is told to stay on 1.5, and the arm64 binary isn't started: the 1.x
/// launcher's loop stops on any code but 75.
#[cfg(target_os = "macos")]
#[test]
fn the_shim_tells_an_intel_mac_to_stay_on_1_5() {
    let Some(py) = python() else { return eprintln!("skipped: no python3 here") };
    let lib = library();
    let (app, bin) = shim_app(&lib);
    let exe = bin.join("dj-track-analyzer");
    std::fs::write(&exe, "#!/bin/sh\necho started\n").unwrap();
    let fake = lib.tmp.0.join("intel");
    std::fs::create_dir_all(&fake).unwrap();
    std::fs::write(fake.join("sysctl"), "#!/bin/sh\necho 'sysctl: unknown oid' >&2\nexit 1\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    for f in [&exe, &fake.join("sysctl")] {
        std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!("{}:{}", fake.display(), std::env::var("PATH").unwrap());
    let out = shim(py, &app, &["web", "--no-open"]).env("PATH", path).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("Apple silicon") && err.contains("version 1.5") && err.contains("data/"), "{err}");
}
