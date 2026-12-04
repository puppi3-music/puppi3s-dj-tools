//! The tests' made-up music library and Traktor collection in a temporary home folder, never yours (tests/conftest.py
//! ported, docs/RUST.md stage 15-7; the map of what moved where: docs/RUST-tests.md).
//!
//! Each test gets its own folder with `home/`, `data/` (TRACK_ANALYZER_HOME) and `music/`, and runs the binary built
//! with this package (`CARGO_BIN_EXE_dj-track-analyzer`) the way you'd type it. The style analysis is stood in for
//! (the `stand-in` feature: DJTA_STAND_IN, native.rs `stand_in`): it needs 358 MB of models, and the gates check it
//! against Essentia. Everything around it is real: finding files, the database, tags, Traktor's paths, the write, the
//! backup, the undo and the Traktor-running check. Python isn't there to hand anything to.
//!
//!   FFMPEG_DIR=$PWD/target/ffmpeg-8.1 cargo test --release -p app --features tf,stand-in
#![allow(dead_code)]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};

pub use store::pyjson::Json;

mod rekordbox;
pub use rekordbox::*;

pub const WINDOWS: bool = cfg!(windows);

/// (folder, file name, genres the stand-in gives ("; ": runner-ups close to the top one), colour); accents and
/// non-Latin names on purpose.
pub const TRACKS: [(&str, &str, &str, &str); 3] = [
    ("Música/House", "Café del Mar - Été (Extended Mix).flac", "Deep House; Progressive House", "Blue"),
    ("Música/House", "東京 Night - ナイト.flac", "Tech House", "Green"),
    ("Música/Trance", "Plain Track.flac", "Trance", "Violet"),
];
/// Traktor's own mix recording: scans leave it out.
pub const RECORDING: (&str, &str) = ("Recordings", "2026-11-02 Mix.flac");
pub const COLOR_NAMES: [&str; 7] = ["Red", "Orange", "Yellow", "Green", "Blue", "Violet", "Magenta"];
pub const BACKUP_PREFIX: &str = "collection.nml.before-track-analyzer-";

pub fn app() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_dj-track-analyzer"))
}

/// The stand-in Traktor is a real process every test can see: while a test runs one (`alone`), no other test runs,
/// or its write would be refused with "Traktor is running". Cargo runs the test binaries one at a time.
static ONE_TRAKTOR: RwLock<()> = RwLock::new(());

enum Guard {
    Shared(RwLockReadGuard<'static, ()>),
    Alone(RwLockWriteGuard<'static, ()>),
}

static N: AtomicUsize = AtomicUsize::new(0);

/// A fresh, empty temporary folder (removed with the value).
pub struct Tmp(pub PathBuf);

impl Tmp {
    pub fn new() -> Tmp {
        let d = std::env::temp_dir().join(format!("track-analyzer-tests-{}-{}", std::process::id(),
                                                   N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        // macOS: /var is a link to /private/var, and Traktor's paths are the real ones; Windows: the long names (not
        // RUNNER~1) without std's verbatim \\?\ prefix, as the binary shows them
        Tmp(library::pathpy::canonical(&d).unwrap())
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The binary's result: exit code, stdout and stderr (UTF-8).
pub struct Out {
    pub code: i32,
    pub out: String,
    pub err: String,
}

impl Out {
    pub fn both(&self) -> String {
        format!("{}{}", self.out, self.err)
    }
    pub fn json(&self) -> Json {
        store::pyjson::loads(&self.out).unwrap_or_else(|e| panic!("not JSON ({e}):\n{}\n{}", self.out, self.err))
    }
}

/// A made-up library: the music folder, Traktor's collection.nml and Settings.tsi, the analyzer's data folder.
pub struct Lib {
    pub tmp: Tmp,
    pub home: PathBuf,
    pub data: PathBuf,
    pub music: PathBuf,
    pub files: Vec<PathBuf>,
    pub recording: PathBuf,
    pub nml: PathBuf,
    _guard: Guard,
}

/// The made-up library, for a test that doesn't run the stand-in Traktor.
pub fn library() -> Lib {
    build(Guard::Shared(ONE_TRAKTOR.read().unwrap_or_else(|e| e.into_inner())))
}

/// The made-up library for a test that starts the stand-in Traktor: no other test runs meanwhile.
pub fn library_alone() -> Lib {
    build(Guard::Alone(ONE_TRAKTOR.write().unwrap_or_else(|e| e.into_inner())))
}

fn build(guard: Guard) -> Lib {
    let tmp = Tmp::new();
    let home = tmp.0.join("home");
    let data = tmp.0.join("data");
    let music = tmp.0.join("music");
    let mut files = vec![];
    for (i, (folder, name, _, _)) in TRACKS.iter().enumerate() {
        // "Música/House" as two parts: one join would keep the "/" inside a Windows path, which no scan writes
        let f = folder.split('/').fold(music.clone(), |p, part| p.join(part)).join(name);
        write_flac(&f, 220.0 * (i + 2) as f64, 3.0);
        files.push(f);
    }
    let recording = music.join(RECORDING.0).join(RECORDING.1);
    write_flac(&recording, 110.0, 3.0);
    let tk = traktor_dir(&home);
    std::fs::create_dir_all(&tk).unwrap();
    let nml = tk.join("collection.nml");
    let mut all = files.clone();
    all.push(recording.clone());
    std::fs::write(&nml, collection_nml(&all, &files[..2])).unwrap();
    std::fs::write(tk.join("Traktor Settings.tsi"), settings_tsi(recording.parent().unwrap(), &music.join("Samples")))
        .unwrap();
    let lib = Lib { tmp, home, data, music, files, recording, nml, _guard: guard };
    lib.stand_in(None);
    lib
}

pub fn traktor_dir(home: &Path) -> PathBuf {
    home.join("Documents").join("Native Instruments").join("Traktor 4.4.2")
}

impl Lib {
    /// The command line as you'd type it, in this library's home; panics with the output on a non-zero exit.
    pub fn cli(&self, args: &[&str]) -> Out {
        let r = self.run(args);
        assert_eq!(r.code, 0, "{} failed ({}):\n{}\n{}", args.join(" "), r.code, r.out, r.err);
        r
    }

    /// The same, whatever the exit code.
    pub fn run(&self, args: &[&str]) -> Out {
        let r = self.command(args).output().expect("the binary didn't start");
        Out { code: r.status.code().unwrap_or(-1), out: String::from_utf8(r.stdout).expect("stdout not UTF-8"),
              err: String::from_utf8(r.stderr).expect("stderr not UTF-8") }
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(app());
        c.args(args).stdin(Stdio::null());
        // nothing from your own setup (your TensorFlow too: the tests never load one)
        for k in ["TRACK_ANALYZER_CONTAINER", "TRACK_ANALYZER_TRAKTOR_CLOSED", "TRACK_ANALYZER_TENSORFLOW",
                  "PYTHONUTF8"] {
            c.env_remove(k);
        }
        c.env("HOME", &self.home).env("USERPROFILE", &self.home).env("TRACK_ANALYZER_HOME", &self.data)
            .env("DJTA_STAND_IN", self.tmp.0.join("stand-in.json"));
        if cfg!(target_os = "macos") {
            // FFmpeg's dylibs beside the binary (scripts/dsp-rust-mac.sh copies them there; a cargo build keeps
            // the wheel's install names)
            c.env("DYLD_LIBRARY_PATH", app().parent().unwrap());
        }
        c
    }

    /// `scan` of the music folder as the tests ran collection.scan: one worker, this collection.
    pub fn scan(&self) -> Out {
        self.cli(&["scan", self.music.to_str().unwrap(), "--workers", "1", "--nml", self.nml.to_str().unwrap()])
    }

    /// The analyzer's collection.db, read-only.
    pub fn db(&self) -> rusqlite::Connection {
        rusqlite::Connection::open_with_flags(self.data.join("collection.db"), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap()
    }

    /// {track's path: its INFO attributes} from collection.nml.
    pub fn entries(&self) -> Vec<(String, Vec<(String, String)>)> {
        entries(&self.nml)
    }

    /// The stand-in analysis's table (conftest's fake_analysis): each track's genre and colour; with `seconds`,
    /// each track (the recording too) takes that long, for a scan still running when the test stops it.
    pub fn stand_in(&self, seconds: Option<f64>) {
        let mut table: Vec<(String, Json)> = TRACKS.iter().map(|(_, n, g, c)| (n.to_string(), g.to_string(), c.to_string()))
            .chain([(RECORDING.1.to_string(), "House".to_string(), "Red".to_string())])
            .map(|(n, g, c)| {
                let mut v = vec![Json::Str(g), Json::Str(c)];
                v.extend(seconds.map(Json::Float));
                (n, Json::List(v))
            })
            .collect();
        if seconds.is_none() {
            table.pop(); // the recording as a name not listed, as before
        }
        std::fs::write(self.tmp.0.join("stand-in.json"), store::pyjson::dumps(&Json::Object(table))).unwrap();
    }

    /// The page, served from this library's home.
    pub fn web(&self) -> Web {
        self.web_with(&[], &[])
    }

    /// The page with these arguments and environment variables added. It counts as up once its port answers HTTP
    /// while its process still runs. A bare TCP connect wasn't enough: CI's Ubuntu once had it succeed and the next
    /// request refused 20 ms later (2026-12-04, page_jobs). A page that ends first (its port taken in between) starts
    /// again on another port. What it writes goes to web-<port>.log in the test's folder, shown when it fails.
    pub fn web_with(&self, args: &[&str], env: &[(&str, &std::ffi::OsStr)]) -> Web {
        let mut ended = vec![];
        for _ in 0..3 {
            let port = free_port();
            let port_s = port.to_string();
            let mut c = self.command(&[&["web", "--no-open", "--port", &port_s][..], args].concat());
            for (k, v) in env {
                c.env(k, v);
            }
            let log = self.tmp.0.join(format!("web-{port}.log"));
            let out = std::fs::File::create(&log).unwrap();
            let child = c.stdout(out.try_clone().unwrap()).stderr(out).spawn().unwrap();
            let w = Web { port, child: Mutex::new(child), log };
            let t = Instant::now();
            loop {
                if let Some(why) = w.ended() {
                    ended.push(why);
                    break;
                }
                if w.answers() && w.ended().is_none() {
                    return w;
                }
                assert!(t.elapsed() < Duration::from_secs(30), "the page didn't answer in 30 s{}", w.said());
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        panic!("the page ended before answering, three times:\n{}", ended.join("\n"));
    }
}

/// {track's path: its INFO attributes} from a collection.nml.
pub fn entries(nml: &Path) -> Vec<(String, Vec<(String, String)>)> {
    let doc = library::xml::parse(&std::fs::read(nml).unwrap()).unwrap();
    let coll = doc.find(doc.root, "COLLECTION").unwrap();
    doc.iter(coll, "ENTRY").into_iter().map(|e| {
        let loc = doc.find(e, "LOCATION").unwrap();
        let info = doc.find(e, "INFO").map(|i| doc.els[i].attrs.clone()).unwrap_or_default();
        (library::traktor::location_paths(&doc.els[loc].attrs)[0].clone(), info)
    }).collect()
}

/// An attribute of the ENTRY (not its INFO) of `path` in a collection.nml.
pub fn entry_attr(nml: &Path, path: &Path, attr: &str) -> Option<String> {
    let doc = library::xml::parse(&std::fs::read(nml).unwrap()).unwrap();
    let coll = doc.find(doc.root, "COLLECTION").unwrap();
    let want = path.to_str().unwrap();
    doc.iter(coll, "ENTRY").into_iter()
        .find(|&e| library::traktor::location_paths(&doc.els[doc.find(e, "LOCATION").unwrap()].attrs).iter().any(|p| p == want))
        .and_then(|e| doc.els[e].get(attr).map(str::to_string))
}

pub fn attr<'a>(attrs: &'a [(String, String)], k: &str) -> Option<&'a str> {
    attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
}

pub fn info_of<'a>(entries: &'a [(String, Vec<(String, String)>)], path: &Path) -> &'a [(String, String)] {
    let p = path.to_str().unwrap();
    &entries.iter().find(|(k, _)| k == p).unwrap_or_else(|| panic!("{p} not in the collection")).1
}

/// Traktor's colour number for a colour name.
pub fn traktor_colour(name: &str) -> usize {
    COLOR_NAMES.iter().position(|c| *c == name).unwrap() + 1
}

/// Whether a real Traktor is running here (the tests that write then skip, as pytest did).
pub fn traktor_running() -> bool {
    if WINDOWS {
        let o = Command::new("tasklist").args(["/FO", "CSV", "/NH"]).output().unwrap();
        return String::from_utf8_lossy(&o.stdout).to_lowercase().contains("\"traktor");
    }
    Command::new("pgrep").args(["-i", "-x", "traktor.*"]).output().map(|o| o.status.success()).unwrap_or(false)
}

// ---- JSON ----

/// `j[key]` of an object (panics when it isn't there).
pub fn at<'a>(j: &'a Json, key: &str) -> &'a Json {
    get(j, key).unwrap_or_else(|| panic!("no {key:?} in {}", store::pyjson::dumps(j)))
}

pub fn get<'a>(j: &'a Json, key: &str) -> Option<&'a Json> {
    match j {
        Json::Object(o) => o.iter().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    }
}

pub fn int(j: &Json) -> i64 {
    match j {
        Json::Int(i) => *i,
        Json::Bool(b) => *b as i64,
        _ => panic!("not an int: {}", store::pyjson::dumps(j)),
    }
}

pub fn str_of(j: &Json) -> &str {
    match j {
        Json::Str(s) => s,
        _ => panic!("not a string: {}", store::pyjson::dumps(j)),
    }
}

/// A number as f64 (an int or a float).
pub fn num(j: &Json) -> f64 {
    match j {
        Json::Int(i) => *i as f64,
        Json::Float(f) => *f,
        _ => panic!("not a number: {}", store::pyjson::dumps(j)),
    }
}

/// A value for a query string, percent-encoded (UTF-8).
pub fn qs(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// A JSON body from (key, value) pairs.
pub fn body(pairs: Vec<(&str, Json)>) -> String {
    store::pyjson::dumps(&Json::Object(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()))
}

pub fn list(j: &Json) -> &[Json] {
    match j {
        Json::List(l) => l,
        _ => panic!("not a list: {}", store::pyjson::dumps(j)),
    }
}

// ---- tags ----

/// The first value of an easy tag key, as `mutagen.File(path)[key][0]`.
pub fn tag(path: &Path, key: &str) -> Option<String> {
    tags::TagFile::open(path, true).unwrap().unwrap().get(key)
}

pub fn set_tag(path: &Path, key: &str, value: &str) {
    let mut f = tags::TagFile::open(path, true).unwrap().unwrap();
    if !f.has_tags() {
        f.add_tags();
    }
    f.set(key, Some(value)).unwrap();
    f.save(path).unwrap();
}

// ---- the page ----

/// A free port, never the same one twice in a test binary: two pages started at once could otherwise both be given
/// a port released by its check and not yet bound by the page.
fn free_port() -> u16 {
    static GIVEN: Mutex<Vec<u16>> = Mutex::new(Vec::new());
    loop {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut given = GIVEN.lock().unwrap_or_else(PoisonError::into_inner);
        if !given.contains(&port) {
            given.push(port);
            return port;
        }
    }
}

/// The page's server on a free port, stopped with the value.
pub struct Web {
    pub port: u16,
    child: Mutex<Child>,
    log: PathBuf,
}

impl Drop for Web {
    fn drop(&mut self) {
        let child = self.child.get_mut().unwrap_or_else(PoisonError::into_inner);
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Web {
    /// The page's process.
    pub fn pid(&self) -> u32 {
        self.child.lock().unwrap_or_else(PoisonError::into_inner).id()
    }

    /// How the page's process ended, with what it wrote; None while it runs.
    fn ended(&self) -> Option<String> {
        let status = self.child.lock().unwrap_or_else(PoisonError::into_inner).try_wait().ok().flatten()?;
        Some(format!("the page on port {} ended ({status}){}", self.port, self.said()))
    }

    /// The last lines the page wrote, for a failure's message.
    fn said(&self) -> String {
        let text = std::fs::read_to_string(&self.log).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        if lines.is_empty() {
            return String::new();
        }
        format!("; it wrote:\n{}", lines[lines.len().saturating_sub(20)..].join("\n"))
    }

    /// Whether the port answers HTTP (any status). A connection that reached no page reads no status line: on Linux
    /// one to a free local port can even reach itself and read back its own request.
    fn answers(&self) -> bool {
        let Ok(mut s) = std::net::TcpStream::connect(("127.0.0.1", self.port)) else {
            return false;
        };
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let req = format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n", self.port);
        let mut head = [0u8; 9];
        s.write_all(req.as_bytes()).is_ok() && s.read_exact(&mut head).is_ok() && &head == b"HTTP/1.1 "
    }

    /// (status, body) of a request.
    pub fn request(&self, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
        self.request_from(&format!("http://127.0.0.1:{}", self.port), method, path, body)
    }

    /// The same, sent as if from the page at `origin`.
    pub fn request_from(&self, origin: &str, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", self.port)).unwrap_or_else(|e| {
            panic!("{method} {path}: the page on port {} refused it ({e}){}", self.port, self.ended().unwrap_or_else(|| self.said()))
        });
        s.set_read_timeout(Some(Duration::from_secs(600))).unwrap();
        let host = format!("127.0.0.1:{}", self.port);
        let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nConnection: close\r\n");
        if let Some(b) = body {
            req += &format!("Content-Type: application/json\r\nContent-Length: {}\r\n", b.len());
        }
        req += "\r\n";
        req += body.unwrap_or("");
        s.write_all(req.as_bytes()).unwrap();
        let mut raw = vec![];
        s.read_to_end(&mut raw).unwrap();
        let split = raw.windows(4).position(|w| w == b"\r\n\r\n").expect("no end of headers");
        let head = String::from_utf8_lossy(&raw[..split]).to_string();
        let mut rest = raw[split + 4..].to_vec();
        let status: u16 = head.split(' ').nth(1).unwrap().parse().unwrap();
        if head.to_lowercase().contains("transfer-encoding: chunked") {
            let mut out = vec![];
            loop {
                let nl = rest.windows(2).position(|w| w == b"\r\n").unwrap();
                let n = usize::from_str_radix(std::str::from_utf8(&rest[..nl]).unwrap().trim(), 16).unwrap();
                if n == 0 {
                    break;
                }
                out.extend_from_slice(&rest[nl + 2..nl + 2 + n]);
                rest = rest[nl + 2 + n + 2..].to_vec();
            }
            rest = out;
        }
        (status, String::from_utf8(rest).unwrap())
    }

    /// The JSON of a GET that answers 200.
    pub fn get(&self, path: &str) -> Json {
        let (st, body) = self.request("GET", path, None);
        assert_eq!(st, 200, "GET {path}: {body}");
        store::pyjson::loads(&body).unwrap()
    }

    pub fn post(&self, path: &str, body: &str) -> (u16, Json) {
        let (st, b) = self.request("POST", path, Some(body));
        (st, store::pyjson::loads(&b).unwrap_or(Json::Str(b)))
    }
}

/// A job started on the page, run to its end: the job as /api/jobs shows it then.
pub fn job(web: &Web, action: &str, options: Json, dry_run: bool) -> Json {
    let (st, r) = web.post("/api/jobs/start", &body(vec![("action", Json::Str(action.into())), ("options", options),
                                                          ("dry_run", Json::Bool(dry_run))]));
    assert_eq!(st, 200, "{action}: {}", store::pyjson::dumps(&r));
    let t = Instant::now();
    loop {
        let j = at(&web.get("/api/jobs"), "job").clone();
        if !at(&j, "running").truthy() {
            return j;
        }
        assert!(t.elapsed() < Duration::from_secs(60), "{action} still running");
        std::thread::sleep(Duration::from_millis(50));
    }
}

// ---- the stand-in Traktor ----

/// A running program named like Traktor ("Traktor Pro 4.exe" on Windows, as Task Manager shows it); stopped with
/// the value. Only in a test that holds `library_alone()`.
pub struct FakeTraktor {
    folder: PathBuf,
    procs: Vec<Child>,
    name: &'static str,
    running: fn() -> bool,
}

impl FakeTraktor {
    pub fn new(folder: &Path) -> FakeTraktor {
        FakeTraktor { folder: folder.to_path_buf(), procs: vec![], name: "Traktor Pro 4", running: traktor_running }
    }

    /// The same, named like Rekordbox ("rekordbox", "rekordbox.exe" on Windows).
    pub fn rekordbox(folder: &Path) -> FakeTraktor {
        let folder = folder.join("stand-in-app"); // beside the tests' rekordbox/ folder, not over it
        std::fs::create_dir_all(&folder).unwrap();
        FakeTraktor { folder, procs: vec![], name: "rekordbox", running: rekordbox_running }
    }

    pub fn start(&mut self) {
        let mut cmd = if WINDOWS {
            let exe = self.folder.join(format!("{}.exe", self.name));
            let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
            std::fs::copy(Path::new(&root).join("System32").join("ping.exe"), &exe).unwrap();
            let mut c = Command::new(exe);
            c.args(["-n", "300", "127.0.0.1"]);
            c
        } else {
            let exe = self.folder.join(self.name);
            if !exe.exists() {
                // a link: a copied system binary is killed on macOS (its signature)
                #[cfg(unix)]
                {
                    let sleep = ["/bin/sleep", "/usr/bin/sleep"].into_iter().find(|p| Path::new(p).exists()).unwrap();
                    std::os::unix::fs::symlink(std::fs::canonicalize(sleep).unwrap(), &exe).unwrap();
                }
            }
            let mut c = Command::new(exe);
            c.arg("300");
            c
        };
        self.procs.push(cmd.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
        wait_running(self.running, true);
    }

    pub fn stop(&mut self) {
        for p in &mut self.procs {
            let _ = p.kill();
            let _ = p.wait();
        }
        self.procs.clear();
        wait_running(self.running, false);
    }
}

impl Drop for FakeTraktor {
    fn drop(&mut self) {
        if !self.procs.is_empty() {
            self.stop();
        }
    }
}

fn wait_running(check: fn() -> bool, running: bool) {
    for _ in 0..100 {
        if check() == running {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("the stand-in app {} the process list", if running { "never showed up in" } else { "stayed in" });
}

// ---- Traktor's files ----

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The parts of a path after its root ("C:\\" or "/").
fn parts(p: &Path) -> Vec<String> {
    p.components().filter_map(|c| match c {
        std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
        _ => None,
    }).collect()
}

/// The LOCATION Traktor writes for a file: on Windows VOLUME is the drive letter (seen in a Traktor Pro 4
/// collection), on a Mac the disk's name; DIR is "/:"-separated either way.
pub fn location(path: &Path) -> Vec<(&'static str, String)> {
    let dir: String = parts(path.parent().unwrap()).iter().map(|p| format!("/:{p}")).collect::<String>() + "/:";
    let volume = if WINDOWS {
        path.to_str().unwrap().trim_start_matches(r"\\?\")[..2].to_string()
    } else {
        "Macintosh HD".to_string()
    };
    let id = if WINDOWS { "f21b7ddb".to_string() } else { "Macintosh HD".to_string() };
    vec![("DIR", dir), ("FILE", path.file_name().unwrap().to_string_lossy().into_owned()), ("VOLUME", volume),
         ("VOLUMEID", id)]
}

/// A folder as Traktor Settings.tsi writes it: plain on Windows (with the last "\\"), colons on a Mac.
pub fn settings_path(folder: &Path) -> String {
    if WINDOWS {
        return format!("{}\\", folder.to_str().unwrap());
    }
    format!("Macintosh HD:{}:", parts(folder).join(":"))
}

pub fn collection_nml(files: &[PathBuf], playlist: &[PathBuf]) -> String {
    let mut entries = String::new();
    for f in files {
        let loc: String = location(f).iter().map(|(k, v)| format!("{k}=\"{}\"", esc(v))).collect::<Vec<_>>().join(" ");
        let stem = f.file_stem().unwrap().to_string_lossy();
        entries += &format!(
            "<ENTRY MODIFIED_DATE=\"2026/11/2\" MODIFIED_TIME=\"40000\" LOCK=\"0\" TITLE=\"{}\" ARTIST=\"Test\">\
             <LOCATION {loc}></LOCATION>\n<MODIFICATION_INFO AUTHOR_TYPE=\"user\"></MODIFICATION_INFO>\n\
             <INFO BITRATE=\"1411000\" PLAYTIME=\"3\" PLAYTIME_FLOAT=\"3.000000\" IMPORT_DATE=\"2026/11/2\" FLAGS=\"12\" \
             FILESIZE=\"200\"></INFO>\n<TEMPO BPM=\"124.000000\" BPM_QUALITY=\"100.000000\"></TEMPO>\n</ENTRY>\n",
            esc(&stem));
    }
    let mut keys = String::new();
    for f in playlist {
        let loc = location(f);
        keys += &format!("<ENTRY><PRIMARYKEY TYPE=\"TRACK\" KEY=\"{}\"></PRIMARYKEY>\n</ENTRY>\n",
                         esc(&format!("{}{}{}", loc[2].1, loc[0].1, loc[1].1)));
    }
    let uuid = format!("{:032x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\" ?>\n\
             <NML VERSION=\"20\"><HEAD COMPANY=\"www.native-instruments.com\" PROGRAM=\"Traktor Pro 4\"></HEAD>\n\
             <COLLECTION ENTRIES=\"{}\">{entries}</COLLECTION>\n<SETS ENTRIES=\"0\"></SETS>\n\
             <PLAYLISTS><NODE TYPE=\"FOLDER\" NAME=\"$ROOT\"><SUBNODES COUNT=\"1\">\
             <NODE TYPE=\"PLAYLIST\" NAME=\"Chill\"><PLAYLIST ENTRIES=\"{}\" TYPE=\"LIST\" UUID=\"{uuid}\">{keys}</PLAYLIST>\n\
             </NODE>\n</SUBNODES>\n</NODE>\n</PLAYLISTS>\n<INDEXING></INDEXING>\n</NML>\n", files.len(), playlist.len())
}

pub fn settings_tsi(recordings: &Path, samples: &Path) -> String {
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\" ?>\n<NIXML><TraktorSettings>\
             <Entry Name=\"Browser.Dir.Loops\" Type=\"3\" Value=\"{}\"></Entry>\
             <Entry Name=\"Browser.Dir.Recordings\" Type=\"3\" Value=\"{}\"></Entry>\
             </TraktorSettings></NIXML>\n", esc(&settings_path(samples)), esc(&settings_path(recordings)))
}

// ---- audio ----

/// A few seconds of a 16-bit stereo tone at 44.1 kHz as FLAC: uncompressed (VERBATIM) subframes, which every FLAC
/// reader takes; no MD5 (all zero: "not computed"). Enough for the decoder, the tags and Traktor's paths.
pub fn write_flac(path: &Path, freq: f64, seconds: f64) {
    const RATE: u32 = 44100;
    const BLOCK: usize = 4096;
    let n = (RATE as f64 * seconds) as usize;
    let tone: Vec<i16> = (0..n)
        .map(|i| ((2.0 * std::f64::consts::PI * freq * i as f64 / RATE as f64).sin() * 12000.0) as i16).collect();
    let mut out = b"fLaC".to_vec();
    out.push(0x80); // the last metadata block, STREAMINFO
    out.extend_from_slice(&[0, 0, 34]);
    let mut si = Bits::default();
    si.put(BLOCK as u64, 16);
    si.put(BLOCK as u64, 16);
    si.put(0, 24); // frame sizes unknown
    si.put(0, 24);
    si.put(RATE as u64, 20);
    si.put(1, 3); // two channels
    si.put(15, 5); // 16 bits
    si.put(n as u64, 36);
    si.put(0, 64); // MD5 not computed
    si.put(0, 64);
    out.extend_from_slice(&si.bytes);
    for (k, chunk) in tone.chunks(BLOCK).enumerate() {
        assert!(k < 128, "frame numbers past 127 need longer UTF-8 codes");
        let mut f = vec![0xFF, 0xF8, 0x79, 0x18, k as u8]; // sync; block size from the header end, 44.1 kHz; L/R, 16 bit
        f.extend_from_slice(&((chunk.len() - 1) as u16).to_be_bytes());
        f.push(crc8(&f));
        for _channel in 0..2 {
            f.push(0x02); // VERBATIM
            for s in chunk {
                f.extend_from_slice(&s.to_be_bytes());
            }
        }
        let crc = crc16(&f);
        f.extend_from_slice(&crc.to_be_bytes());
        out.extend_from_slice(&f);
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, out).unwrap();
}

#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    n: u32,
}

impl Bits {
    fn put(&mut self, v: u64, width: u32) {
        for i in (0..width).rev() {
            if self.n % 8 == 0 {
                self.bytes.push(0);
            }
            if (v >> i) & 1 == 1 {
                *self.bytes.last_mut().unwrap() |= 0x80 >> (self.n % 8);
            }
            self.n += 1;
        }
    }
}

fn crc8(b: &[u8]) -> u8 {
    let mut c = 0u8;
    for &x in b {
        c ^= x;
        for _ in 0..8 {
            c = if c & 0x80 != 0 { (c << 1) ^ 0x07 } else { c << 1 };
        }
    }
    c
}

fn crc16(b: &[u8]) -> u16 {
    let mut c = 0u16;
    for &x in b {
        c ^= (x as u16) << 8;
        for _ in 0..8 {
            c = if c & 0x8000 != 0 { (c << 1) ^ 0x8005 } else { c << 1 };
        }
    }
    c
}

// ---- the analysis cache ----

/// store's SQL connection on a test's own SQLite file (host::Con's way: a transaction from the first write to commit).
pub struct Sqlite(pub rusqlite::Connection);

impl Sqlite {
    pub fn open(path: &Path) -> Sqlite {
        Sqlite(rusqlite::Connection::open(path).unwrap())
    }
}

fn sql_value(v: rusqlite::types::ValueRef<'_>) -> store::Value {
    use rusqlite::types::ValueRef;
    match v {
        ValueRef::Null => store::Value::Null,
        ValueRef::Integer(i) => store::Value::Int(i),
        ValueRef::Real(x) => store::Value::Real(x),
        ValueRef::Text(t) => store::Value::Text(String::from_utf8(t.to_vec()).unwrap()),
        ValueRef::Blob(b) => store::Value::Blob(b.to_vec()),
    }
}

fn sql_param(v: &store::Value) -> rusqlite::types::Value {
    use rusqlite::types::Value as V;
    match v {
        store::Value::Null => V::Null,
        store::Value::Int(i) => V::Integer(*i),
        store::Value::Real(x) => V::Real(*x),
        store::Value::Text(s) => V::Text(s.clone()),
        store::Value::Blob(b) => V::Blob(b.clone()),
    }
}

impl store::Sql for Sqlite {
    fn execute(&mut self, sql: &str, params: &[store::Value]) -> Result<(), store::BoxError> {
        self.query(sql, params).map(|_| ())
    }

    fn query(&mut self, sql: &str, params: &[store::Value]) -> Result<Vec<Vec<store::Value>>, store::BoxError> {
        let head = sql.trim_start().get(..7).unwrap_or("").to_ascii_uppercase();
        if ["INSERT", "UPDATE", "DELETE", "REPLACE"].iter().any(|k| head.starts_with(k)) && self.0.is_autocommit() {
            self.0.execute_batch("BEGIN")?;
        }
        let mut st = self.0.prepare(sql)?;
        let n = st.column_count();
        let mut rows = st.query(rusqlite::params_from_iter(params.iter().map(sql_param)))?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            out.push((0..n).map(|i| r.get_ref(i).map(sql_value)).collect::<Result<_, _>>()?);
        }
        Ok(out)
    }

    fn commit(&mut self) -> Result<(), store::BoxError> {
        if !self.0.is_autocommit() {
            self.0.execute_batch("COMMIT")?;
        }
        Ok(())
    }
}

/// The analysis cache's version (native.rs CACHE_VERSION).
pub const CACHE_VERSION: &str = "effnet-bs64-1/v2-main";

/// An embedding in the data folder's cache.db for a file, as a scan leaves it (analysis.cache_put): the file's key
/// is its path, size and time, so the file must be there.
pub fn cache_put(data: &Path, path: &Path, emb: &[f32]) {
    std::fs::create_dir_all(data).unwrap();
    let mut c = Sqlite::open(&data.join("cache.db"));
    store::ensure_schema(&mut c, CACHE_VERSION).unwrap();
    let b = |x: &[f32]| x.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
    store::emb_put(&mut c, path.to_str().unwrap(), CACHE_VERSION, 180.0, &b(emb), &b(&[0.0; 4])).unwrap();
    store::Sql::commit(&mut c).unwrap();
}

/// Normal random numbers from a seed (a 64-bit LCG, Box-Muller): the same made-up "sounds" every run.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407))
    }

    fn uniform(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }

    pub fn normal(&mut self, mean: f64, sd: f64) -> f64 {
        let (u, v) = (self.uniform(), self.uniform());
        mean + sd * (-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos()
    }
}
