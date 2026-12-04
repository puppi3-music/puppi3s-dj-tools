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
