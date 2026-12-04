//! The page's jobs: the Stop button, a job that can't start, a scan's Ctrl-C, Windows' lower priority and the
//! clips-describe job's arguments (tests/test_jobs.py, test_scanloop_rust.py's Ctrl-C and test_clipdesc.py's
//! page_job_arguments ported, docs/RUST-tests.md). The log reader's line handling is webjobs.rs's unit tests.

mod common;
use common::*;
use std::time::{Duration, Instant};

fn jobs(web: &Web) -> Json {
    web.get("/api/jobs")
}

fn lines(j: &Json) -> String {
    list(at(j, "lines")).iter().map(|l| format!("{}\n", str_of(l))).collect()
}

fn wait_for(seconds: u64, mut cond: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(seconds) {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// The Stop button: the running job gets Ctrl-C (Ctrl-Break on Windows) and stops by its own handling, well before
/// the hard stop after 20 s, saying so (pytest's stood-in job exited 130 as an uncaught KeyboardInterrupt does; a
/// real scan catches it). Several workers are stopped with their tracks unsaved; one worker scans in the scan's own
/// process and finishes the track it's on first (scanhost.rs next_row), so a 2-core machine (CI's macOS) saves one.
#[test]
fn stop_button_stops_a_job_cleanly() {
    let lib = library();
    // each track 5 s: still on the first when Stop comes, even on a slow runner (3 s was too short on CI's macOS);
    // several workers stop at once, one stops after it (well before 15 s)
    lib.stand_in(Some(5.0));
    let web = lib.web();
    let music = Json::List(vec![Json::Str(lib.music.display().to_string())]);
    let (st, r) = web.post("/api/jobs/start", &body(vec![("action", Json::Str("scan".into())),
                                                         ("options", Json::Object(vec![("folders".into(), music)]))]));
    assert_eq!(st, 200, "{}", store::pyjson::dumps(&r));
    let job = || at(&jobs(&web), "job").clone();
    // the workers have started ("Using N workers. Ctrl-C stops safely…", N by the machine's cores), not just the
    // scan's first line, which comes before the files are counted
    assert!(wait_for(60, || lines(&job()).contains("Ctrl-C stops safely")), "the scan didn't start: {}", lines(&job()));
    std::thread::sleep(Duration::from_millis(500));
    let t0 = Instant::now();
    let (st, _) = web.post("/api/jobs/stop", "{}");
    assert_eq!(st, 200);
    assert!(wait_for(15, || !at(&job(), "running").truthy()), "the job didn't stop");
    assert!(t0.elapsed() < Duration::from_secs(15)); // by its own Ctrl-C handling, not the hard stop after 20 s
    // a scan catches its Ctrl-C, saves what it has and ends as usual (collection.scan's `except KeyboardInterrupt`):
    // exit 0, no error; several workers were stopped with their tracks unsaved, one worker saved the track it was on
    let j = job();
    assert_eq!(int(at(&j, "returncode")), 0, "{}", lines(&j));
    let saved = if lines(&j).contains("Using 1 worker.") { 1 } else { 0 };
    assert!(lines(&j).contains(&format!("\nStopped. {saved} tracks saved; run the same command to continue.\n")), "{}", lines(&j));
    assert!(!at(&j, "error").truthy());
}

/// A program that can't start (gone since the page looked) leaves no job behind: the page isn't busy until restarted,
/// and the next job starts.
#[cfg(unix)]
#[test]
fn a_job_that_wont_start_leaves_the_page_free() {
    use std::os::unix::fs::PermissionsExt;
    let lib = library();
    let bin = lib.tmp.0.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    // found on PATH, but its interpreter is gone: starting it fails
    std::fs::write(bin.join("brew"), "#!/nowhere/no-such-program\n").unwrap();
    std::fs::set_permissions(bin.join("brew"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::ffi::OsString::from(format!("{}:/usr/bin:/bin", bin.display()));
    let web = lib.web_with(&[], &[("PATH", &path)]);
    let tool = Json::Object(vec![("tool".into(), Json::Str("ffmpeg".into()))]);
    let (st, r) = web.post("/api/jobs/start", &body(vec![("action", Json::Str("install".into())), ("options", tool)]));
    assert_ne!(st, 200, "{}", store::pyjson::dumps(&r));
    assert_eq!(store::pyjson::dumps(&jobs(&web)), r#"{"job": null}"#);
    assert!(!at(&web.get("/api/setup"), "busy").truthy());
    let (mix, clips) = clips_folder(&lib);
    let j = job(&web, "clips_describe", clips_options(&mix, &clips), false);
    assert!(at(&j, "command").truthy());
}

fn clips_folder(lib: &Lib) -> (String, String) {
    let mix = lib.tmp.0.join("mix.json");
    std::fs::write(&mix, "{}").unwrap();
    let clips = lib.tmp.0.join("clips");
    std::fs::create_dir_all(&clips).unwrap();
    (mix.display().to_string(), clips.display().to_string())
}

fn clips_options(mix: &str, clips: &str) -> Json {
    Json::Object(vec![("analysis".into(), Json::Str(mix.into())), ("clips".into(), Json::Str(format!(" \"{clips}\" \n\n"))),
                      ("offset".into(), Json::Str("0:14".into())),
                      ("at".into(), Json::Object(vec![("2".into(), Json::Str("41:20".into())), ("3".into(), Json::Str("".into()))]))])
}

/// clips describe from the page: the pasted folder (quotes, blank lines) and the offsets as arguments; a bad one is
/// the page's error, no job.
#[test]
fn clips_describe_page_job_arguments() {
    let lib = library();
    let web = lib.web();
    let (mix, clips) = clips_folder(&lib);
    let j = job(&web, "clips_describe", clips_options(&mix, &clips), false);
    let c = str_of(at(&j, "command"));
    let args = c.split_once("dj-track-analyzer ").unwrap_or_else(|| panic!("{c}")).1;
    let q = library::jobs::shlex_quote; // Windows' C:\… is quoted, as shlex.quote did
    assert_eq!(args, format!("clips describe {} {} --save --offset 0:14 --at 2=41:20", q(&mix), q(&clips)));
    let o = |a: &str, c: &str, off: &str| Json::Object(vec![("analysis".into(), Json::Str(a.into())), ("clips".into(), Json::Str(c.into())),
                                                            ("offset".into(), Json::Str(off.into()))]);
    let folder = lib.tmp.0.display().to_string();
    for bad in [o(&mix, "", ""), o(&mix, "clips", ""), o(&mix, &folder, "soon"), o("mix.json", &folder, "")] {
        let (st, r) = web.post("/api/jobs/start", &body(vec![("action", Json::Str("clips_describe".into())), ("options", bad)]));
        assert_eq!(st, 400, "{}", store::pyjson::dumps(&r));
        assert!(at(&r, "error").truthy());
    }
}

/// A scan's Ctrl-C (test_scanloop_rust.py's scan_stops_on_ctrl_c_as_python): what's done is saved and the command
/// says how many. Rust checks the stop between tracks, so the track being analysed when Ctrl-C came is saved too
/// (Python's KeyboardInterrupt, raised inside it, lost it): Ctrl-C after the first track leaves two.
#[cfg(unix)]
#[test]
fn scan_stops_on_ctrl_c() {
    use std::io::Read;
    use std::sync::{Arc, Mutex};
    let lib = library();
    lib.stand_in(Some(1.5));
    let mut child = lib.command(&["scan", lib.music.to_str().unwrap(), "--workers", "1", "--nml", lib.nml.to_str().unwrap()])
        .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    let err = Arc::new(Mutex::new(String::new()));
    let mut stderr = child.stderr.take().unwrap();
    let e2 = err.clone();
    let reader = std::thread::spawn(move || {
        let mut b = [0u8; 4096];
        while let Ok(n) = stderr.read(&mut b) {
            if n == 0 {
                break;
            }
            e2.lock().unwrap().push_str(&String::from_utf8_lossy(&b[..n]));
        }
    });
    assert!(wait_for(60, || err.lock().unwrap().contains("[1/")), "{}", err.lock().unwrap());
    let kill = std::process::Command::new("kill").args(["-INT", &child.id().to_string()]).status().unwrap();
    assert!(kill.success());
    let st = child.wait().unwrap();
    reader.join().unwrap();
    let err = err.lock().unwrap().clone();
    assert_eq!(st.code(), Some(0), "{err}"); // the scan ends as usual after the stop, as Python's did
    assert!(err.contains("\nStopped. 2 tracks saved; run the same command to continue."), "{err}");
    let n: i64 = lib.db().query_row("SELECT COUNT(*) FROM tracks WHERE error IS NULL", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 2);
}

/// Windows: a command (and the workers it starts, which inherit it) runs below normal priority, so a scan using
/// every core leaves the computer usable; the page itself keeps normal priority.
#[cfg(windows)]
#[test]
fn commands_run_below_normal_priority() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
        fn GetPriorityClass(process: *mut std::ffi::c_void) -> u32;
        fn CloseHandle(h: *mut std::ffi::c_void) -> i32;
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn SetPriorityClass(process: *mut std::ffi::c_void, class: u32) -> i32;
    }
    // A child started by a below-normal process is below normal too (CI's test runs were), so this test's own
    // process is normal first: what's measured is the binary's own choice.
    assert_ne!(unsafe { SetPriorityClass(GetCurrentProcess(), 0x20) }, 0);
    let class = |pid: u32| unsafe {
        let h = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
        assert!(!h.is_null());
        let c = GetPriorityClass(h);
        CloseHandle(h);
        c
    };
    let lib = library();
    lib.stand_in(Some(5.0));
    let mut child = lib.command(&["scan", lib.music.to_str().unwrap(), "--workers", "1", "--nml", lib.nml.to_str().unwrap()])
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
    std::thread::sleep(Duration::from_secs(2));
    let scan = class(child.id());
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(scan, 0x4000); // BELOW_NORMAL_PRIORITY_CLASS
    let web = lib.web();
    assert_eq!(class(web.pid()), 0x20); // NORMAL_PRIORITY_CLASS
}
