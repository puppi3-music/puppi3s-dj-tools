//! The page's jobs and the update card (docs/RUST.md stage 14-4d): jobs.py's runner (the CLI's own commands in the
//! background, one at a time, mixes queued; `start` / `stop` / `state`; the log read as it comes, its progress and
//! stage lines, the marked message a job stops with) and web.py's update routes on update.py's check (the releases
//! GitHub lists, the channel, the steps after an update, the version to go back to) and restart. A job is this binary
//! with the same arguments (`DJTA_JOB=1`: its message marked as jobs.py's `__main__` marks it; a command still
//! Python's goes through `python -m dj_track_analyzer.jobs`), in its own session so Stop (Ctrl-C to the group) reaches
//! its workers and never the page. Windows: its own process group, sent Ctrl-Break (jobs._interrupt); the hard way
//! only with no console to send it through.
//! TRACK_ANALYZER_RELEASES (the gate): a folder with each repo's release list, as update._releases_json reads it.
//! A child of native.rs, next to webread.rs.

use super::webread::{self as wr, obj, s};
use super::webwrite::{get, pystr, type_name, value_err};
use super::*;
use crate::web::{Ctx, Query, py_repr};
use std::collections::VecDeque;
use std::io::{BufRead, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

type J = Result<Json, Error>;
type Body = [(String, Json)];

const KEEP_LINES: usize = 3000;
const ENDED_KEEP: usize = 10;
/// traktor --undo has no preview; the page asks first
const NO_DRY_RUN: [&str; 4] = ["traktor_undo", "sync_undo", "copy_undo", "install"];
/// jobs.TOUCHES_TRAKTOR (= EITHER_APP: each writes to the chosen DJ app): in a container these need "closed" first
const TOUCHES_TRAKTOR: [&str; 15] = ["names", "names_undo", "sync", "sync_undo", "copy", "copy_undo", "traktor", "traktor_undo",
    "hype_traktor", "hype_remove", "colors_apply", "colors_recolour", "colors_write_marked", "tempo_load", "tempo_native"];
/// jobs.STEPS["analyze_mix"]: a mix analysis' stages stand in for [n/total] lines
const MIX_STEPS: [&str; 6] = ["decoding", "measuring loudness", "running the style model", "moods, instruments",
    "building the timeline", "checking against the tracklist"];

static PROGRESS: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^\s*\[(\d+)/(\d+)(?:\s+~(.+?) left)?\]\s*(.*)").unwrap());
static STAGE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^\[\s*[\d.]+s\] (.+)").unwrap());

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn opt_s(v: Option<String>) -> Json {
    v.map_or(Json::Null, Json::Str)
}

/// str(e) of an error (what jobs.py logs): the message without Python's type name.
fn message(e: &Error) -> String {
    match e {
        Error::Py(m) => m.strip_prefix(tk::CONFIRM).and_then(|x| x.split_once('\u{1}')).map(|x| x.1.to_string())
            .unwrap_or_else(|| m.split_once(": ").map_or(m.clone(), |x| x.1.to_string())),
        e => format!("{e:?}"),
    }
}

// ---- the job table ---------------------------------------------------------------------------------------------------

struct Job {
    id: i64,
    action: String,
    label: String,
    command: String,
    dry_run: bool,
    writes: bool,
    undo: Option<&'static str>,
    started: f64,
    ended: Option<f64>,
    running: bool,
    returncode: Option<i64>,
    lines: VecDeque<String>,
    dropped: i64,
    progress: Json,
    live: Option<String>,
    result: Json,
    error: Json,
    stopping: bool,
    stage: Option<String>,
    steps: Vec<String>,
    /// set when it ends (a key added then, so last in the job's fields)
    traktor_running: Option<bool>,
}

impl Job {
    fn add(&mut self, line: String) {
        self.lines.push_back(line);
        if self.lines.len() > KEEP_LINES {
            self.lines.pop_front();
            self.dropped += 1;
        }
    }

    /// The job's fields in jobs.py's order, without its lines; `ended` as given (state() puts the ended jobs there).
    fn fields(&self, ended: Json) -> Vec<(String, Json)> {
        let mut o: Vec<(String, Json)> = vec![
            ("id".into(), Json::Int(self.id)),
            ("action".into(), s(&self.action)),
            ("label".into(), s(&self.label)),
            ("command".into(), s(&self.command)),
            ("dry_run".into(), Json::Bool(self.dry_run)),
            ("writes".into(), Json::Bool(self.writes)),
            ("undo".into(), self.undo.map_or(Json::Null, s)),
            ("started".into(), Json::Float(self.started)),
            ("ended".into(), ended),
            ("running".into(), Json::Bool(self.running)),
            ("returncode".into(), self.returncode.map_or(Json::Null, Json::Int)),
            ("dropped".into(), Json::Int(self.dropped)),
            ("progress".into(), self.progress.clone()),
            ("live".into(), opt_s(self.live.clone())),
            ("result".into(), self.result.clone()),
            ("error".into(), self.error.clone()),
            ("stopping".into(), Json::Bool(self.stopping)),
            ("stage".into(), opt_s(self.stage.clone())),
            ("steps".into(), Json::List(self.steps.iter().map(s).collect())),
        ];
        if let Some(t) = self.traktor_running {
            o.push(("traktor_running".into(), Json::Bool(t)));
        }
        o
    }
}

struct Proc {
    pid: u32,
    exited: Arc<AtomicBool>,
}

#[derive(Default)]
struct Runner {
    job: Option<Arc<Mutex<Job>>>,
    proc: Option<Proc>,
    seq: i64,
    /// mixes to analyse after the running one: (action, label, args)
    queue: VecDeque<(String, String, Vec<String>)>,
    /// the last jobs that ended, without their log (a queued mix starts at once: the page may never see the one before)
    ended: Vec<Json>,
}

static RUN: LazyLock<Mutex<Runner>> = LazyLock::new(Default::default);

fn run() -> std::sync::MutexGuard<'static, Runner> {
    RUN.lock().unwrap_or_else(|e| e.into_inner())
}

fn lock(j: &Mutex<Job>) -> std::sync::MutexGuard<'_, Job> {
    j.lock().unwrap_or_else(|e| e.into_inner())
}

fn is_busy(r: &Runner) -> bool {
    r.job.as_ref().is_some_and(|j| lock(j).running) || !r.queue.is_empty()
}

/// jobs.busy().
pub fn busy() -> bool {
    is_busy(&run())
}

/// web.py's `if jobs.busy(): raise ValueError(f"Busy with: {label}. {tail}")`.
pub fn refuse_busy(tail: &str) -> Result<(), Error> {
    let r = run();
    if !is_busy(&r) {
        return Ok(());
    }
    let label = r.job.as_ref().map(|j| lock(j).label.clone()).unwrap_or_default();
    value_err(format!("Busy with: {label}. {tail}"))
}

/// web.py's `if jobs.busy(): raise SystemExit(f"A job is running: wait for it (or stop it) before {what}.")`.
pub fn refuse_busy_exit(what: &str) -> Result<(), Error> {
    if busy() {
        return tk::exit(format!("A job is running: wait for it (or stop it) before {what}."));
    }
    Ok(())
}

/// jobs.state(since): the running or last job, with its log lines from line number `since` on.
fn state(since: i64) -> Json {
    let r = run();
    let Some(j) = r.job.clone() else { return obj(vec![("job", Json::Null)]) };
    let j = lock(&j);
    let first = j.dropped;
    let from = (since - first).max(0) as usize;
    let mut o = j.fields(Json::List(r.ended.clone()));
    let at = o.iter().position(|(k, _)| k == "steps").map_or(o.len(), |i| i + 1 + j.traktor_running.is_some() as usize);
    o.insert(at, ("queued".into(), Json::List(r.queue.iter().map(|q| s(&q.1)).collect())));
    o.push(("line_from".into(), Json::Int(since.max(first))));
    o.push(("line_to".into(), Json::Int(first + j.lines.len() as i64)));
    o.push(("lines".into(), Json::List(j.lines.iter().skip(from).map(s).collect())));
    o.push(("elapsed".into(), Json::Float(j.ended.unwrap_or_else(now) - j.started)));
    o.push(("last".into(), j.lines.iter().rev().map(|l| l.trim()).find(|l| !l.is_empty()).map_or(Json::Null, s)));
    obj(vec![("job", Json::Object(o))])
}

/// int(x) of a float, with Python's errors.
fn py_int_of_float(x: f64) -> Result<i64, Error> {
    if x.is_nan() {
        return Err(Error::Py("ValueError: cannot convert float NaN to integer".into()));
    }
    if x.is_infinite() {
        return Err(Error::Py("OverflowError: cannot convert float infinity to integer".into()));
    }
    Ok(x.trunc() as i64)
}

/// GET /api/jobs: jobs.state(int(num(q, "since", 0))).
pub fn jobs_state(_: &Ctx, q: &Query) -> J {
    let since = py_int_of_float(q.num("since", Some(0.0))?.unwrap_or(0.0))?;
    Ok(state(since))
}

// ---- starting a job --------------------------------------------------------------------------------------------------

fn tool(name: &str) -> Option<String> {
    library::clipcore::find_tool(name, &library::clipcore::tool_dirs(&host::home()))
}

/// jobs.BREW and jobs.WINGET.
fn brew_winget() -> (Option<String>, Option<String>) {
    (tool("brew"), if cfg!(windows) { tool("winget") } else { None })
}

/// library.running_state(): the chosen DJ app's.
fn app_running() -> Result<Option<bool>, Error> {
    Ok(if tk::app()? == "rekordbox" { rbsync::running() } else { tk::running_state() })
}

/// POST /api/jobs/start: web.start_job(b): jobs.start(action, options, dry_run).
pub fn start_job(c: &Ctx, b: &Body) -> J {
    let action = pystr(wr::body(b, "action")?);
    let options = match get(b, "options") {
        Some(v) if v.truthy() => v.clone(),
        _ => Json::Object(vec![]),
    };
    let dry = get(b, "dry_run").is_some_and(|v| v.truthy());
    start(&action, &options, dry, c)
}

/// `{**options, "file": f}`.
fn with_file(options: &Json, f: &Json) -> Json {
    let Json::Object(o) = options else { return options.clone() };
    let mut o = o.clone();
    match o.iter_mut().find(|(k, _)| k == "file") {
        Some(x) => x.1 = f.clone(),
        None => o.push(("file".into(), f.clone())),
    }
    Json::Object(o)
}

/// jobs.start(action, options, dry_run): analyze_mix takes several recordings (`files`): the first runs now, the rest
/// one after another; a mix asked for while another is analysed waits its turn too.
fn start(action: &str, options: &Json, dry_run: bool, c: &Ctx) -> J {
    let Some(&(_, label, writes)) = library::jobs::ACTIONS.iter().find(|a| a.0 == action) else {
        return value_err(format!("unknown action {}", py_repr(action)));
    };
    let label = wr::action_label(action, label)?;
    let (brew, winget) = brew_winget();
    let ctx = library::jobs::Ctx {
        app_name: wr::dj_name()?.into(),
        brew: brew.clone(),
        winget,
        audio_exts: { let mut e: Vec<String> = crate::media::AUDIO_EXTS.iter().map(|x| x.to_string()).collect(); e.sort(); e },
        mix_dir: c.dirs.first().map(|d| d.display().to_string()).unwrap_or_default(),
        hints: if brew.is_some() { vec![] } else {
            ["ffmpeg", "rubberband"].iter().map(|t| (t.to_string(), library::clipcore::install_hint(t))).collect()
        },
    };
    let build = |o: &Json| library::jobs::build(action, o, &ctx);
    let files = match options {
        Json::Object(o) if action == "analyze_mix" => match o.iter().rev().find(|(k, _)| k == "files") {
            Some((_, Json::List(l))) => Some(l.clone()),
            _ => None,
        },
        Json::Object(_) => None,
        o if action == "analyze_mix" => {
            return Err(Error::Py(format!("AttributeError: '{}' object has no attribute 'get'", type_name(o))));
        }
        _ => None,
    };
    let runs = match &files {
        Some(l) => l.iter().map(|f| build(&with_file(options, f))).collect::<Result<Vec<_>, _>>()?,
        None => vec![build(options)?],
    };
    if runs.is_empty() {
        return value_err("Pick a recording");
    }
    let mut runs: Vec<(String, Vec<String>)> = if action == "analyze_mix" {
        runs.into_iter().map(|a| (format!("Analysing {}", library::pathpy::name(&a[1], cfg!(windows)).unwrap_or_default()), a)).collect()
    } else {
        vec![(label.clone(), runs.into_iter().next().unwrap())]
    };
    if dry_run {
        if !writes || NO_DRY_RUN.contains(&action) {
            return value_err(format!("{label} has no preview"));
        }
        runs[0].1.push("--dry-run".into());
    }
    {
        let mut r = run();
        if is_busy(&r) {
            let (job_action, now) = {
                let j = lock(r.job.as_ref().unwrap());
                let now = if j.running { j.label.clone() } else { r.queue.front().map(|q| q.1.clone()).unwrap_or_default() };
                (j.action.clone(), now)
            };
            if action != "analyze_mix" || job_action != "analyze_mix" {
                return value_err(format!("Busy with: {now}. Wait for it or stop it first."));
            }
            host::log(&format!("Job queued: {}", runs.iter().map(|x| x.0.as_str()).collect::<Vec<_>>().join(", ")));
            r.queue.extend(runs.into_iter().map(|(lb, a)| (action.to_string(), lb, a)));
            drop(r);
            return Ok(state(0));
        }
        let mut it = runs.into_iter();
        let (lb, args) = it.next().unwrap();
        r.queue.extend(it.map(|(lb, a)| (action.to_string(), lb, a)));
        launch(&mut r, action, lb, args, dry_run)?;
    }
    Ok(state(0))
}

/// Start the job's process (holding RUN, nothing running): jobs._launch.
fn launch(r: &mut Runner, action: &str, label: String, args: Vec<String>, dry_run: bool) -> Result<(), Error> {
    let writes = library::jobs::ACTIONS.iter().find(|a| a.0 == action).is_some_and(|a| a.2);
    let (brew, winget) = brew_winget();
    let tool_job = args.first().is_some_and(|a| Some(a) == brew.as_ref() || Some(a) == winget.as_ref());
    let mut cmd = if tool_job {
        let mut c = std::process::Command::new(&args[0]);
        c.args(&args[1..]);
        c
    } else {
        let mut c = std::process::Command::new(std::env::current_exe()?);
        c.args(&args).env(host::JOB_ENV, "1");
        c
    };
    // Windows: the job's output and files in UTF-8, as read here (not the ANSI code page)
    cmd.env("PYTHONUNBUFFERED", "1").env("HOMEBREW_NO_AUTO_UPDATE", "1").env("PYTHONUTF8", "1");
    if TOUCHES_TRAKTOR.contains(&action) && !dry_run && app_running()?.is_none() {
        // ask the page now, not the job later
        if tk::app()? == "rekordbox" { rbsync::check_closed(false, "these changes")? } else { tk::check_closed(false, "these changes")? }
        cmd.env("TRACK_ANALYZER_TRAKTOR_CLOSED", "1");
    }
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped())
        .current_dir(host::project());
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| {
            libc::setsid(); // its own session and group: a stop reaches its workers, never the page
            Ok(())
        });
    }
    // Windows: its own process group, so Stop's Ctrl-Break reaches the job and its workers, never the page
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP);
    }
    // started before the job is recorded: one that can't start never leaves the page busy (docs/notes/bugs.md)
    let mut child = cmd.spawn()?;
    r.seq += 1;
    let job = Arc::new(Mutex::new(Job {
        id: r.seq, action: action.into(), label, command: library::jobs::command_line(&args, brew.as_deref(), winget.as_deref()),
        dry_run, writes, undo: wr::UNDO.iter().find(|u| u.0 == action).map(|u| u.1), started: now(), ended: None,
        running: true, returncode: None, lines: VecDeque::new(), dropped: 0, progress: Json::Null, live: None,
        result: Json::Null, error: Json::Null, stopping: false, stage: None,
        steps: if action == "analyze_mix" {
            MIX_STEPS.iter().filter(|x| args.iter().any(|a| a == "--tracklist") || !x.contains("tracklist")).map(|x| x.to_string()).collect()
        } else { vec![] },
        traktor_running: None,
    }));
    let exited = Arc::new(AtomicBool::new(false));
    r.job = Some(job.clone());
    r.proc = Some(Proc { pid: child.id(), exited: exited.clone() });
    let out = Arc::new(Mutex::new(String::new()));
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let err = child.stderr.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (j1, t1) = (job.clone(), done_tx.clone());
    std::thread::spawn(move || {
        read_err(&j1, err);
        let _ = t1.send(());
    });
    let (j2, o2) = (job.clone(), out.clone());
    std::thread::spawn(move || {
        read_out(&j2, stdout, &o2, tool_job);
        let _ = done_tx.send(());
    });
    let cmd_line = lock(&job).command.clone();
    std::thread::spawn(move || wait(job, child, out, done_rx, exited));
    host::log(&format!("Job started: {cmd_line}"));
    Ok(())
}

/// jobs._read_err: log lines; a line that ends in a carriage return (curl's download meter) is shown as `live` until
/// replaced; the marked line is the job's error; [n/total] lines and analyze_file's stages are its progress.
/// On Windows "\r\n" (its line end, from a tool such as winget) is a plain line end.
fn read_err(job: &Mutex<Job>, err: impl Read) {
    read_err_as(job, err, cfg!(windows));
}

fn read_err_as(job: &Mutex<Job>, mut err: impl Read, windows: bool) {
    let mut buf: Vec<u8> = vec![];
    let mut after_cr = false;
    let mut chunk = vec![0u8; 65536];
    loop {
        let n = match err.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        buf.extend_from_slice(&chunk[..n]);
        while let Some(i) = buf.iter().position(|&b| b == b'\r' || b == b'\n') {
            let mut end = i + 1;
            if windows && buf[i] == b'\r' {
                match buf.get(i + 1) {
                    None => break, // maybe the "\r" of a "\r\n" whose "\n" comes in the next read
                    Some(b'\n') => end = i + 2,
                    Some(_) => {}
                }
            }
            let cr = end == i + 1 && buf[i] == b'\r';
            let line = String::from_utf8_lossy(&buf[..i]).into_owned();
            buf.drain(..end);
            take_line(&mut lock(job), line, cr, after_cr);
            after_cr = cr;
        }
    }
    if !buf.trim_ascii().is_empty() {
        lock(job).add(String::from_utf8_lossy(&buf).into_owned());
    }
}

fn take_line(j: &mut Job, line: String, cr: bool, after_cr: bool) {
    if cr {
        let t = line.trim();
        if !t.is_empty() {
            j.live = Some(t.to_string());
        }
        return;
    }
    if after_cr && line.is_empty() {
        return; // the newline after a meter's last update
    }
    j.live = None;
    // the mark can follow a meter that ended without a newline
    let (line, err) = match line.find(host::ERROR_MARK) {
        Some(i) => (line[..i].to_string(), line[i + host::ERROR_MARK.len()..].to_string()),
        None => (line, String::new()),
    };
    if !err.is_empty()
        && let Ok(v) = pyjson::loads(&err)
    {
        j.error = v;
    }
    if let Some(m) = PROGRESS.captures(&line) {
        let int = |k| m.get(k).and_then(|x| x.as_str().parse::<i64>().ok()).map_or(Json::Null, Json::Int);
        let what = m.get(4).map_or(String::new(), |x| x.as_str().split_whitespace().collect::<Vec<_>>().join(" "));
        j.progress = obj(vec![("done", int(1)), ("total", int(2)), ("eta", m.get(3).map_or(Json::Null, |x| s(x.as_str()))),
                              ("what", if what.is_empty() { Json::Null } else { s(what) })]);
    } else if let Some(m) = STAGE.captures(&line) {
        let stage = m[1].to_string();
        if let Some(i) = j.steps.iter().position(|x| stage.starts_with(x.as_str())) {
            j.progress = obj(vec![("done", Json::Int(i as i64)), ("total", Json::Int(j.steps.len() as i64)), ("eta", Json::Null),
                                  ("steps", Json::Bool(true))]);
        }
        j.stage = Some(stage);
    }
    if !line.is_empty() || err.is_empty() {
        j.add(line);
    }
}

/// jobs._read_out: the CLI prints its JSON result on stdout; another program's (brew's) output is just more log.
fn read_out(job: &Mutex<Job>, stdout: impl Read, out: &Mutex<String>, text: bool) {
    let mut rd = std::io::BufReader::new(stdout);
    let mut raw = vec![];
    loop {
        raw.clear();
        match rd.read_until(b'\n', &mut raw) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&raw).into_owned();
        if text {
            lock(job).add(line.trim_end_matches(['\r', '\n']).to_string());
        } else {
            out.lock().unwrap_or_else(|e| e.into_inner()).push_str(&line);
        }
    }
}

/// jobs._wait: the job's end, its result and error, the after-job refresh, then the next queued mix.
fn wait(job: Arc<Mutex<Job>>, mut child: std::process::Child, out: Arc<Mutex<String>>, readers: std::sync::mpsc::Receiver<()>,
        exited: Arc<AtomicBool>) {
    let status = child.wait();
    exited.store(true, Ordering::SeqCst);
    for _ in 0..2 {
        let _ = readers.recv_timeout(Duration::from_secs(5));
    }
    let rc: i64 = match &status {
        Ok(st) => st.code().map(i64::from).unwrap_or_else(|| {
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                -(st.signal().unwrap_or(0) as i64)
            }
            #[cfg(not(unix))]
            1
        }),
        Err(_) => 1,
    };
    let text = out.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let (ended_row, j_snapshot) = {
        let mut j = lock(&job);
        if let Some(i) = text.find('{')
            && let Ok(v) = pyjson::raw_decode(&text[i..])
        {
            j.result = v;
        }
        if rc != 0 && !j.error.truthy() {
            j.error = s(if j.stopping {
                "Stopped.".to_string()
            } else {
                j.lines.iter().rev().find(|l| !l.trim().is_empty()).cloned().unwrap_or_else(|| format!("Ended with exit code {rc}"))
            });
        }
        j.returncode = Some(rc);
        j.ended = Some(now());
        j.running = false;
        j.live = None;
        j.traktor_running = Some(app_running().ok().flatten() == Some(true));
        let err = if rc == 0 { "ok".to_string() } else { wr::py_str(&j.error) };
        host::log(&format!("Job ended ({err}): {}", j.command));
        let mut row: Vec<(String, Json)> = j.fields(Json::Null).into_iter()
            .filter(|(k, _)| ["id", "action", "label", "command", "dry_run", "writes", "undo", "returncode", "error", "traktor_running"].contains(&k.as_str()))
            .collect();
        row.push(("running".into(), Json::Bool(false)));
        row.push(("elapsed".into(), Json::Float(j.ended.unwrap() - j.started)));
        (Json::Object(row), (j.action.clone(), j.dry_run, j.command.clone()))
    };
    {
        let mut r = run();
        r.ended.push(ended_row);
        let n = r.ended.len();
        if n > ENDED_KEEP {
            r.ended.drain(..n - ENDED_KEEP);
        }
    }
    after_job(&j_snapshot.0, j_snapshot.1, &j_snapshot.2);
    // the next queued mix, also after one failed; Stop empties the queue
    let mut r = run();
    while !r.queue.is_empty() && !r.job.as_ref().is_some_and(|j| lock(j).running) {
        let (action, label, args) = r.queue.pop_front().unwrap();
        if let Err(e) = launch(&mut r, &action, label.clone(), args, false) {
            // e.g. the recording was moved meanwhile: on to the next
            host::log(&format!("  queued job didn't start ({label}): {}", message(&e)));
        }
    }
}

/// web._after_job: a job may have changed the collection, the scans or the models: read them again next time.
fn after_job(action: &str, dry_run: bool, command: &str) {
    webmedia::forget_waves();
    if action == "analyze_mix" {
        let uploads = host::home().join("uploads");
        // the copy of a dropped mix, analysed now (not one being uploaded for the next run)
        if shlex_split(command).iter().any(|a| Path::new(a).parent() == Some(uploads.as_path())) {
            webmedia::clear_uploads();
        }
    }
    if action == "cues_train" && !dry_run {
        // a new cue model: count the proposed corrections now, not when the Tracks tab is next opened
        std::thread::spawn(wr::correction_counts_start);
    }
}

/// shlex.split of command_line's own quoting (plain words and '…' with '"'"' inside).
fn shlex_split(line: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut any = false;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                any = true;
                for d in chars.by_ref() {
                    if d == '\'' { break; }
                    cur.push(d);
                }
            }
            '"' => {
                any = true;
                while let Some(d) = chars.next() {
                    match d {
                        '"' => break,
                        '\\' => if let Some(e) = chars.next() { if !matches!(e, '"' | '\\' | '$' | '`') { cur.push('\\') } cur.push(e) },
                        _ => cur.push(d),
                    }
                }
            }
            c if c.is_whitespace() => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

// ---- stopping ------------------------------------------------------------------------------------------------------------

#[cfg(unix)]
fn signal_group(pid: u32, sig: libc::c_int) -> bool {
    unsafe { libc::killpg(pid as libc::pid_t, sig) == 0 }
}

/// Ctrl-C for the job's group (false: it's gone). Windows: jobs._interrupt's Ctrl-Break to the job's group (the job
/// makes it a Ctrl-C: host.rs, workers.rs); with no console to send it through, the hard way.
fn interrupt(pid: u32) -> bool {
    #[cfg(unix)]
    {
        signal_group(pid, libc::SIGINT)
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GenerateConsoleCtrlEvent(event: u32, group: u32) -> i32;
        }
        const CTRL_BREAK_EVENT: u32 = 1;
        // SAFETY: a plain call; the group is the job's (CREATE_NEW_PROCESS_GROUP: its id is the job's pid)
        if unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid) } == 0 {
            kill(pid);
        }
        true
    }
}

/// Harder: SIGTERM to the group.
fn kill(pid: u32) {
    #[cfg(unix)]
    signal_group(pid, libc::SIGTERM);
    #[cfg(not(unix))]
    let _ = std::process::Command::new("taskkill").args(["/T", "/F", "/PID", &pid.to_string()]).output();
}

/// POST /api/jobs/stop: jobs.stop(): Ctrl-C for the job (scans save what they have); harder after 20 s.
pub fn stop_job(_: &Ctx, _: &Body) -> J {
    let target = {
        let mut r = run();
        r.queue.clear();
        match (&r.proc, &r.job) {
            (Some(p), Some(j)) if lock(j).running => Some((p.pid, p.exited.clone(), j.clone())),
            _ => None,
        }
    };
    let Some((pid, exited, job)) = target else { return Ok(state(0)) };
    lock(&job).stopping = true;
    if !interrupt(pid) {
        return Ok(state(0));
    }
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(20));
        if !exited.load(Ordering::SeqCst) {
            kill(pid);
        }
    });
    Ok(state(0))
}

/// jobs.stop_on_exit(): when the server stops, its job stops as Ctrl-C would (it's resumable), not left running unseen.
pub fn stop_on_exit() {
    let p = run().proc.as_ref().map(|p| (p.pid, p.exited.clone()));
    if let Some((pid, exited)) = p
        && !exited.load(Ordering::SeqCst)
        && interrupt(pid)
    {
        for _ in 0..150 {
            if exited.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

// ---- update.py: is a newer release out ---------------------------------------------------------------------------------

/// The repo, then its name before 2.0 (GitHub redirects that one): asked in this order, the first that answers wins.
const REPOS: [&str; 2] = ["puppi3-music/puppi3s-track-analyzer", "puppi3-music/puppi3s-dj-tools"];
const CHANNELS: [&str; 2] = ["stable", "dev"];
const DEV_TAG: &str = "dev";
const FIRST_SEEN: &str = "1.0.1";
/// update.AFTER: version → the steps a release needs after updating to it. 2.0.0: TensorFlow is the data folder's
/// download now, where 1.x had it in .venv (docs/RUST.md 15-10).
const AFTER: [(&str, &[&str]); 3] = [("1.3.0", &["regenre"]), ("1.4.1", &["regenre"]), ("2.0.0", &["models"])];
pub(crate) const STEPS: [(&str, &str); 4] = [
    ("models", "Download the new analysis models"),
    ("regenre", "Work out the genres again (the genre list changed; seconds)"),
    ("rescan", "Analyse every track again (the analysis changed; about half an hour per 500 tracks)"),
    ("train", "Update the training of your colour scale"),
];
/// The launchers start the page again when it stops with this.
pub const RESTART_CODE: u8 = 75;
const UPDATE_EVERY: f64 = 6.0 * 3600.0;

/// update.RELEASES_PAGE: the repo that last answered.
static RELEASES_PAGE: LazyLock<Mutex<String>> = LazyLock::new(|| Mutex::new(format!("https://github.com/{}/releases", REPOS[0])));
/// web._update_cache: (when, update.check()'s answer)
static UPDATE_CACHE: Mutex<(f64, Option<Json>)> = Mutex::new((0.0, None));

fn page() -> String {
    RELEASES_PAGE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub(crate) fn version_key(v: &str) -> [u128; 3] {
    static NUM: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\d+").unwrap());
    let mut k = [0u128; 3];
    for (i, m) in NUM.find_iter(v).take(3).enumerate() {
        k[i] = m.as_str().parse().unwrap_or(u128::MAX);
    }
    k
}

fn setting(k: &str) -> Result<Option<Json>, Error> {
    bundle::setting(k)
}

fn save_setting(k: &str, v: Option<Json>) -> Result<(), Error> {
    store::settings::save(&tk::settings(), k, v).map_err(|e| Error::Unsupported(format!("{e:?}")))
}

/// update.channel(): 'stable' (the default) or 'dev'. An installed copy is always on stable: the dev build has no
/// installers (stage 15b-4; IDEAS.md).
pub(crate) fn channel() -> Result<String, Error> {
    if PACKAGE_KINDS.contains(&install_kind()) {
        return Ok("stable".into());
    }
    Ok(match setting("update_channel")? {
        Some(Json::Str(c)) if CHANNELS.contains(&c.as_str()) => c,
        _ => "stable".into(),
    })
}

/// update.APP: the app folder (TRACK_ANALYZER_APP, the native gate's stand-in app, else the project).
pub(crate) fn app_dir() -> PathBuf {
    match std::env::var_os("TRACK_ANALYZER_APP") {
        Some(a) if !a.is_empty() => PathBuf::from(a),
        _ => host::project(),
    }
}

/// update.installed_commit(): the commit a dev build was made from (its COMMIT file).
pub(crate) fn installed_commit() -> Option<String> {
    installed_commit_at(&app_dir())
}

pub(crate) fn installed_commit_at(app: &Path) -> Option<String> {
    let t = std::fs::read(app.join("COMMIT")).ok()?;
    let sha = String::from_utf8(t).ok()?.trim().to_lowercase();
    (sha.len() >= 7 && sha.len() <= 40 && sha.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))).then_some(sha)
}

/// update.installed_version().
pub(crate) fn installed_version() -> Result<String, Error> {
    super::appcmds::version_at(&app_dir())
}

/// shutil.which(name).
pub(crate) fn which(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            p.is_file() && p.metadata().is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
        }
        #[cfg(not(unix))]
        p.is_file()
    })
}

/// update.install_kind(): 'git' (a clone) or 'zip' (a release zip, unpacked), or the package it came from
/// (docs/RUST.md stage 15b-3): 'win-installer' (setup.exe), 'mac-app' (the .app from the .dmg) or 'deb', as the
/// package's one-line INSTALL_KIND file in the app folder says.
pub(crate) fn install_kind() -> &'static str {
    install_kind_at(&app_dir())
}

/// The kinds a package names in its INSTALL_KIND file.
const PACKAGE_KINDS: [&str; 3] = ["win-installer", "mac-app", "deb"];

fn install_kind_at(app: &Path) -> &'static str {
    if let Ok(t) = std::fs::read_to_string(app.join("INSTALL_KIND"))
        && let Some(k) = PACKAGE_KINDS.iter().find(|k| **k == t.trim())
    {
        return k;
    }
    if [Some(app), app.parent()].into_iter().flatten().any(|d| d.join(".git").exists()) && which("git").is_some() {
        return "git";
    }
    "zip"
}

/// update._git(app, *args, check=False): its output, stripped; never asking for a password.
fn git(app: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").arg("-C").arg(app).args(args)
        .env("GIT_TERMINAL_PROMPT", "0").env("GIT_ASKPASS", "").env("SSH_ASKPASS", "")
        .env("GIT_SSH_COMMAND", std::env::var("GIT_SSH_COMMAND").unwrap_or_else(|_| "ssh -o BatchMode=yes".into()))
        .stdin(std::process::Stdio::null()).output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

/// update._git_blocker(app): why `git pull` isn't safe here, or None.
pub(crate) fn git_blocker_at(app: &Path) -> Option<String> {
    let branch = git(app, &["rev-parse", "--abbrev-ref", "HEAD"]);
    if branch != "main" {
        return Some(format!("This clone is on branch {}, not main: switch to main (or pull) yourself.",
                            if branch.is_empty() { "?" } else { &branch }));
    }
    if !git(app, &["status", "--porcelain", "--untracked-files=no"]).is_empty() {
        return Some("This clone has changes of its own: commit or stash them, then update (or git pull yourself).".into());
    }
    None
}

/// update._releases_json(repo): GitHub's release list (curl, as update._get falls back to), or the gate's file.
fn releases_json(repo: &str) -> Result<Vec<u8>, Error> {
    if let Ok(dir) = std::env::var("TRACK_ANALYZER_RELEASES")
        && !dir.is_empty()
    {
        let p = Path::new(&dir).join(format!("{}.json", repo.replace('/', "__")));
        return std::fs::read(&p).map_err(|e| Error::Py(format!("{}: {}", crate::web::io_type(&e), super::clips::os_text(&e, &p.display().to_string(), None))));
    }
    let url = format!("https://api.github.com/repos/{repo}/releases?per_page=100");
    let out = std::process::Command::new("curl")
        .args(["-fsSL", "--max-time", "15", "-H", "User-Agent: puppi3s-track-analyzer", "-H", "Accept: application/vnd.github+json", &url])
        .stdin(std::process::Stdio::null()).output()
        .map_err(|e| Error::Py(format!("OSError: couldn't reach GitHub ({e})")))?;
    if !out.status.success() {
        return Err(Error::Py(format!("OSError: couldn't reach GitHub (curl exit {})", out.status.code().unwrap_or(-1))));
    }
    Ok(out.stdout)
}

pub(crate) fn field<'a>(r: &'a Json, k: &str) -> Option<&'a Json> {
    match r {
        Json::Object(o) => o.iter().rev().find(|(n, _)| n == k).map(|(_, v)| v),
        _ => None,
    }
}

/// `r.get(k) or ""` for a text field (another kind of value: Python's own errors, not followed here).
fn text_of(r: &Json, k: &str) -> Result<String, Error> {
    match field(r, k) {
        None => Ok(String::new()),
        Some(v) if !v.truthy() => Ok(String::new()),
        Some(Json::Str(x)) => Ok(x.clone()),
        Some(_) => Err(Error::Unsupported(format!("a release's {k} that isn't text"))),
    }
}

fn date10(r: &Json) -> Result<Json, Error> {
    Ok(s(text_of(r, "published_at")?.chars().take(10).collect::<String>()))
}

/// The release asset each install kind updates from (stage 15b-4): its field in a release, how the page names it, and
/// the end of its file name (scripts/package.sh's names).
const ASSETS: [(&str, &str, &str, &str); 4] = [("zip", "zip", "zip", ".zip"), ("win-installer", "setup", "Windows setup", "-setup.exe"),
                                               ("mac-app", "dmg", ".dmg", "-macos-arm64.dmg"), ("deb", "deb", ".deb", "_amd64.deb")];

/// The release field of `kind`'s asset (a clone's and a zip's: "zip").
pub(crate) fn asset_key(kind: &str) -> &'static str {
    ASSETS.iter().find(|a| a.0 == kind).map_or("zip", |a| a.1)
}

/// update._asset(r): the release's zip (or, with another `ends`, the installer whose name ends so).
fn asset(r: &Json, ends: &str) -> Result<Json, Error> {
    let assets = match field(r, "assets") {
        Some(Json::List(l)) => l.clone(),
        Some(v) if v.truthy() => return Err(Error::Unsupported("assets that aren't a list".into())),
        _ => vec![],
    };
    let mut zips = vec![];
    for a in &assets {
        let Json::Object(_) = a else { return Err(Error::Py(format!("AttributeError: '{}' object has no attribute 'get'", type_name(a)))) };
        match field(a, "name") {
            None => {}
            Some(Json::Str(n)) => if n.ends_with(ends) { zips.push(a) },
            Some(_) => return Err(Error::Unsupported("an asset name that isn't text".into())),
        }
    }
    let Some(z) = zips.first() else { return Ok(Json::Null) };
    let url = field(z, "browser_download_url").cloned().ok_or_else(|| Error::Py("KeyError: 'browser_download_url'".into()))?;
    let digest = text_of(z, "digest")?;
    let sha = digest.strip_prefix("sha256:").unwrap_or(&digest).to_string();
    Ok(obj(vec![("name", field(z, "name").cloned().unwrap()), ("url", url), ("size", field(z, "size").cloned().unwrap_or(Json::Null)),
                ("sha256", if sha.is_empty() { Json::Null } else { s(sha) })]))
}

fn is_sha(x: &str) -> bool {
    (7..=40).contains(&x.len()) && x.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// update._dev_entry(r): the `dev` prerelease as a release.
fn dev_entry(r: &Json) -> Result<Option<Json>, Error> {
    static COMMIT: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?mi)^Commit:\s*([0-9a-f]{7,40})\s*$").unwrap());
    static BASE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?m)^Based on:\s*v(\d+(?:\.\d+)*)").unwrap());
    let notes = text_of(r, "body")?;
    let sha = match COMMIT.captures(&notes) {
        Some(m) => m[1].to_string(),
        None => text_of(r, "target_commitish")?,
    }.to_lowercase();
    if !is_sha(&sha) {
        return Ok(None); // a target like "main" says nothing about what's in the zip
    }
    let version = BASE.captures(&notes).map_or("0".to_string(), |m| m[1].to_string());
    Ok(Some(obj(vec![("version", s(version)), ("tag", s(DEV_TAG)), ("dev", Json::Bool(true)), ("commit", s(&sha)),
                     ("label", s(format!("dev {}", &sha[..7]))), ("notes", s(notes)), ("url", field(r, "html_url").cloned().unwrap_or(Json::Null)),
                     ("published", date10(r)?), ("zip", asset(r, ".zip")?)])))
}

pub(crate) fn jstr(v: &Json, k: &str) -> String {
    match field(v, k) {
        Some(Json::Str(x)) => x.clone(),
        _ => String::new(),
    }
}

/// update.releases(dev): the app's releases (tags v…), newest first; with `dev`, the dev build at the end.
pub(crate) fn releases(dev: bool) -> Result<Vec<Json>, Error> {
    releases_with(dev, releases_json)
}

/// releases with GitHub's answer for a repo from `get` (update._get).
fn releases_with(dev: bool, get: impl Fn(&str) -> Result<Vec<u8>, Error>) -> Result<Vec<Json>, Error> {
    static TAG: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^v\d+(\.\d+)*$").unwrap());
    let mut last: Option<Error> = None;
    let mut data = None;
    for repo in REPOS {
        let got = get(repo).and_then(|b| {
            let t = String::from_utf8(b).map_err(|e| Error::Py(format!("ValueError: {e}")))?;
            let v = pyjson::loads(&t).map_err(|e| Error::Py(format!("ValueError: {e}")))?;
            match v {
                Json::List(l) => Ok(l),
                Json::Object(_) => Err(Error::Py(format!("ValueError: GitHub answered: {}", field(&v, "message").map_or("None".into(), wr::py_str)))),
                other => Err(Error::Py(format!("ValueError: GitHub answered: {}", super::webwrite::pyrepr(&other)))),
            }
        });
        match got {
            Ok(l) => {
                *RELEASES_PAGE.lock().unwrap_or_else(|e| e.into_inner()) = format!("https://github.com/{repo}/releases");
                data = Some(l);
                break;
            }
            Err(e) => last = Some(e),
        }
    }
    let Some(data) = data else { return Err(last.unwrap()) };
    let (mut out, mut extra) = (vec![], vec![]);
    for r in &data {
        let Json::Object(_) = r else { return Err(Error::Py(format!("AttributeError: '{}' object has no attribute 'get'", type_name(r)))) };
        let tag = text_of(r, "tag_name")?;
        if field(r, "draft").is_some_and(Json::truthy) {
            continue;
        }
        if dev && tag == DEV_TAG && extra.is_empty() {
            extra = dev_entry(r)?.into_iter().collect();
        }
        if field(r, "prerelease").is_some_and(Json::truthy) || !TAG.is_match(&tag) {
            continue;
        }
        let mut e = vec![("version".to_string(), s(&tag[1..])), ("tag".into(), s(&tag)), ("label".into(), s(&tag[1..])),
                         ("notes".into(), s(text_of(r, "body")?)), ("url".into(), field(r, "html_url").cloned().unwrap_or(Json::Null)),
                         ("published".into(), date10(r)?)];
        for (_, key, _, ends) in ASSETS {
            e.push((key.into(), asset(r, ends)?));
        }
        out.push(Json::Object(e));
    }
    out.sort_by_key(|r| std::cmp::Reverse(version_key(&jstr(r, "version"))));
    out.extend(extra);
    Ok(out)
}

/// update.pick(rel, now, commit, chan): (the release to install or None, the releases whose notes to show).
fn pick(rel: &[Json], now: &str, commit: Option<&str>, chan: &str) -> (Option<Json>, Vec<Json>) {
    let is_dev = |r: &&Json| field(r, "dev").is_some_and(Json::truthy);
    let stable: Vec<&Json> = rel.iter().filter(|r| !is_dev(r)).collect();
    let newer: Vec<Json> = stable.iter().filter(|r| version_key(&jstr(r, "version")) > version_key(now)).map(|r| (*r).clone()).collect();
    let dev = if chan == "dev" { rel.iter().find(is_dev) } else { None };
    if let Some(d) = dev
        && jstr(d, "commit") != commit.unwrap_or("")
        && version_key(&jstr(d, "version")) >= version_key(now)
        && !stable.first().is_some_and(|s0| version_key(&jstr(s0, "version")) > version_key(&jstr(d, "version")))
    {
        return (Some(d.clone()), vec![d.clone()]);
    }
    (newer.first().cloned(), newer)
}

/// `r.get("label") or r["version"]`.
fn label_of(r: &Json) -> Json {
    match field(r, "label") {
        Some(v) if v.truthy() => v.clone(),
        _ => field(r, "version").cloned().unwrap_or(Json::Null),
    }
}

/// update.check(): what's installed, the newest release, whether it's newer, its notes, and whether this install can
/// update itself (or why not).
pub(crate) fn check() -> J {
    check_at(&app_dir(), channel, releases)
}

/// update.check(app, rel, chan): `chan` and the releases `rel` (dev: with the dev build) asked for as check() does.
fn check_at(app: &Path, chan: impl FnOnce() -> Result<String, Error>, rel: impl FnOnce(bool) -> Result<Vec<Json>, Error>) -> J {
    let (now, commit, kind, chan) = (super::appcmds::version_at(app)?, installed_commit_at(app), install_kind_at(app), chan()?);
    let mut st: Vec<(String, Json)> = vec![("installed".into(), s(&now)), ("commit".into(), opt_s(commit.clone())),
        ("channel".into(), s(&chan)), ("kind".into(), s(kind)), ("checked".into(), s(crate::web::local_now())), ("page".into(), s(page()))];
    let rel = rel(chan == "dev")?;
    if rel.is_empty() {
        st.push(("latest".into(), Json::Null));
        st.push(("newer".into(), Json::Bool(false)));
        return Ok(Json::Object(st));
    }
    let (target, shown) = pick(&rel, &now, commit.as_deref(), &chan);
    let newest = target.clone().unwrap_or_else(|| rel[0].clone());
    let f = |k: &str| field(&newest, k).cloned().unwrap_or(Json::Null);
    st.extend([("latest".into(), label_of(&newest)), ("newer".into(), Json::Bool(target.is_some())), ("url".into(), f("url")),
               ("published".into(), f("published")), ("target".into(), target.clone().unwrap_or(Json::Null)),
               ("notes".into(), Json::List(shown.iter().map(|r| obj(vec![("version", label_of(r)),
                   ("notes", field(r, "notes").cloned().unwrap_or(Json::Null)), ("url", field(r, "url").cloned().unwrap_or(Json::Null))])).collect()))]);
    // each kind updates from its own asset (stage 15b-4): a zip unpacked, setup.exe run, the .dmg's app swapped in;
    // a .deb is installed by the user (apt needs sudo), so the card only links it
    let key = asset_key(kind);
    let download = target.as_ref().and_then(|t| field(t, key)).filter(|a| a.truthy()).cloned();
    let why: Option<String> = match (kind, &target) {
        ("git", _) => git_blocker_at(app),
        (_, None) => None,
        (_, Some(t)) if download.is_none() => Some(format!("Release {} has no {} to install.", jstr(t, "tag"),
            ASSETS.iter().find(|a| a.1 == key).unwrap().2)),
        ("mac-app", _) => mac_app_blocker(app),
        _ => None,
    };
    if PACKAGE_KINDS.contains(&kind) {
        st.push(("download".into(), download.unwrap_or(Json::Null)));
    }
    st.push(("can_update".into(), Json::Bool(why.is_none() && kind != "deb")));
    st.push(("why_not".into(), opt_s(why)));
    Ok(Json::Object(st))
}

/// The .app a macOS package runs from: its app folder is the bundle's Contents/Resources.
pub(crate) fn mac_app_of(app: &Path) -> Option<PathBuf> {
    let b = app.parent()?.parent()?;
    (b.extension().is_some_and(|e| e == "app") && app.ends_with("Contents/Resources")).then(|| b.to_path_buf())
}

/// Why the .app can't swap itself for the new one: macOS runs it from a temporary copy (App Translocation: it was
/// opened where it was downloaded, still flagged), or from a folder (or disk image) it can't write to.
fn mac_app_blocker(app: &Path) -> Option<String> {
    let Some(bundle) = mac_app_of(app) else { return Some("Can't find the app this copy runs from: download the .dmg and drag the app into Applications.".into()) };
    if bundle.components().any(|c| c.as_os_str() == "AppTranslocation") {
        return Some("macOS runs this copy from a temporary place, because it wasn't moved out of the download first. \
                     Quit it, drag Puppi3's Track Analyzer into Applications, open it from there, then update.".into());
    }
    let dir = bundle.parent().unwrap_or(&bundle);
    if !writable(dir) || !writable(&bundle) {
        return Some(format!("The analyzer can't replace itself in {}: download the .dmg and drag the app into Applications \
                             over the old one.", dir.display()));
    }
    None
}

/// The folder can be written to (a bundle moved to another folder needs that too, for its `..`).
fn writable(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else { return false };
        // SAFETY: a valid NUL-terminated path
        unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        std::fs::metadata(p).is_ok_and(|m| !m.permissions().readonly())
    }
}

/// update.steps_between(old, new): the AFTER steps of every release after `old` up to `new`, in STEPS' order.
pub(crate) fn steps_between(old: &str, new: &str) -> Vec<&'static str> {
    steps_in(&AFTER, old, new)
}

fn steps_in(after: &[(&str, &[&str])], old: &str, new: &str) -> Vec<&'static str> {
    let (o, n) = (version_key(old), version_key(new));
    let want: Vec<&str> = after.iter().filter(|(v, _)| o < version_key(v) && version_key(v) <= n).flat_map(|(_, ss)| ss.iter().copied()).collect();
    STEPS.iter().map(|x| x.0).filter(|k| want.contains(k)).collect()
}

/// update.mark_seen().
fn mark_seen() -> J {
    let v = installed_version()?;
    save_setting("app_version_seen", Some(s(&v)))?;
    Ok(obj(vec![("seen", s(v))]))
}

/// update.pending_steps(): what updating from the version you last confirmed still asks for; a fresh install, or an
/// update that needs nothing, is noted as seen.
fn pending_steps() -> J {
    let now = installed_version()?;
    let seen = match setting("app_version_seen")? {
        Some(v) if v != Json::Null => v,
        _ => s(if host::home().join("collection.db").exists() { FIRST_SEEN } else { &now }),
    };
    let seen_s = wr::py_str(&seen);
    let steps = if version_key(&seen_s) < version_key(&now) { steps_between(&seen_s, &now) } else { vec![] };
    if steps.is_empty() && seen != s(&now) {
        mark_seen()?;
    }
    let label = |k: &str| STEPS.iter().find(|x| x.0 == k).unwrap().1;
    Ok(obj(vec![("since", seen), ("version", s(now)),
                ("steps", Json::List(steps.iter().map(|k| obj(vec![("key", s(*k)), ("label", s(label(k)))])).collect()))]))
}

/// update.last_backup(): the newest app-backups/<…>/update.json.
fn last_backup() -> Result<Option<Json>, Error> {
    let dir = host::home().join("app-backups");
    let Ok(rd) = std::fs::read_dir(&dir) else { return Ok(None) };
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = rd.flatten().map(|e| e.path())
        .filter(|d| d.join("update.json").exists())
        .filter_map(|d| Some((d.metadata().ok()?.modified().ok()?, d))).collect();
    found.sort_by_key(|a| a.0);
    let Some((_, d)) = found.last() else { return Ok(None) };
    let t = std::fs::read_to_string(d.join("update.json"))?;
    pyjson::loads(&t).map(Some).map_err(|m| Error::Py(format!("JSONDecodeError: {m}")))
}

/// web.can_restart(): under a launcher that loops on RESTART_CODE, or (Mac, Linux) by replacing its own process.
fn can_restart() -> bool {
    std::env::var("TRACK_ANALYZER_LAUNCHER").is_ok_and(|v| !v.is_empty()) || !cfg!(windows)
}

/// web.update_status(force, auto): the Setup tab's update card (GitHub asked at most every 6 hours, unless forced).
fn update_status(force: bool, auto: bool) -> J {
    let on = setting("update_check")? != Some(Json::Bool(false));
    let installed = installed_version()?;
    let mut st: Vec<(String, Json)> = vec![("installed".into(), s(&installed)), ("commit".into(), opt_s(installed_commit())),
        ("channel".into(), s(channel()?)), ("kind".into(), s(install_kind())), ("auto".into(), Json::Bool(on)),
        ("pending".into(), pending_steps()?), ("restart".into(), Json::Bool(can_restart())), ("page".into(), s(page()))];
    if let Some(r) = RUNNING.get()
        && *r != installed
    {
        st.push(("running".into(), s(r))); // a .deb installed under the running page: restart to use it
    }
    if install_kind() == "deb" {
        if let Some(p) = deb_previous(&installed)? {
            st.push(("previous".into(), s(p)));
        }
    } else if let Some(b) = last_backup()?
        && field(&b, "to") == Some(&s(&installed))
    {
        st.push(("previous".into(), field(&b, "from").cloned().ok_or_else(|| Error::Py("KeyError: 'from'".into()))?));
    }
    if auto && !on && !force {
        return Ok(Json::Object(st));
    }
    let mut cache = UPDATE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let stale = match &cache.1 {
        None => true,
        Some(d) => now() - cache.0 > UPDATE_EVERY
            || ["installed", "commit", "channel"].iter().any(|k| field(d, k) != st.iter().find(|x| x.0 == *k).map(|x| &x.1)),
    };
    if force || stale {
        match check() {
            Ok(d) => {
                cache.1 = Some(d);
                cache.0 = now();
            }
            Err(e) if caught(&e) => {
                host::log(&format!("Update check failed: {}", message(&e)));
                st.push(("error".into(), s("Couldn't reach GitHub to check for updates. Check the internet connection and try again.")));
                return Ok(Json::Object(st));
            }
            Err(e) => return Err(e),
        }
    }
    let Some(Json::Object(mut out)) = cache.1.clone() else { unreachable!() };
    for (k, v) in st {
        match out.iter_mut().find(|x| x.0 == k) {
            Some(x) => x.1 = v,
            None => out.push((k, v)),
        }
    }
    Ok(Json::Object(out))
}

/// The version this page started with (stage 15b-4): a .deb installed while it runs is on disk, not running yet.
static RUNNING: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The web page's start: remembers the version it runs.
pub(crate) fn note_running_version() {
    if let Ok(v) = installed_version() {
        let _ = RUNNING.set(v);
    }
}

/// The version a .deb copy had before this one. apt installs it, so no update record says; the page remembers the
/// version it last saw (`version_ran`) and, when that changes, the one before (`version_before`). Only an older one
/// is offered to go back to.
fn deb_previous(installed: &str) -> Result<Option<String>, Error> {
    let ran = setting("version_ran")?.map(|v| wr::py_str(&v));
    if ran.as_deref() != Some(installed) {
        if let Some(r) = &ran {
            save_setting("version_before", Some(s(r)))?;
        }
        save_setting("version_ran", Some(s(installed)))?;
    }
    Ok(match setting("version_before")? {
        Some(Json::Str(b)) if version_key(&b) < version_key(installed) => Some(b),
        _ => None,
    })
}

/// update_status's `except (OSError, ValueError, SystemExit)`.
fn caught(e: &Error) -> bool {
    match e {
        Error::Io(_) => true,
        Error::Py(m) => ["OSError", "ValueError", "SystemExit", "JSONDecodeError", "FileNotFoundError", "PermissionError"]
            .contains(&m.split(':').next().unwrap_or("")),
        _ => false,
    }
}

/// GET /api/update.
pub fn update_route(_: &Ctx, q: &Query) -> J {
    update_status(q.get("force") == Some("1"), q.get("auto") == Some("1"))
}

/// POST /api/update/settings: web.update_settings(b): {auto}, {seen}, {channel}.
pub fn update_settings(_: &Ctx, b: &Body) -> J {
    if let Some(v) = get(b, "auto") {
        save_setting("update_check", if v.truthy() { None } else { Some(Json::Bool(false)) })?;
    }
    if get(b, "seen").is_some_and(Json::truthy) {
        mark_seen()?;
    }
    if let Some(c) = get(b, "channel") {
        let c = pystr(c);
        if !CHANNELS.contains(&c.as_str()) {
            return value_err(format!("Unknown update channel {}: stable or dev.", py_repr(&c)));
        }
        save_setting("update_channel", if c == "stable" { None } else { Some(s(c)) })?;
        return update_status(true, false); // the cache was for the other channel
    }
    update_status(false, true)
}

// ---- restart ---------------------------------------------------------------------------------------------------------

/// web._restart["asked"]
static RESTART: AtomicBool = AtomicBool::new(false);

pub fn restart_asked() -> bool {
    RESTART.load(Ordering::SeqCst)
}

/// POST /api/restart: web.restart(): stop the page so it starts again with the code now on disk (after an update).
pub fn restart(_: &Ctx, _: &Body) -> J {
    if busy() {
        return tk::exit("Wait for the job that's running to finish, then restart.");
    }
    let setup = pending_setup();
    if setup.is_none() && !can_restart() {
        return tk::exit("Close the analyzer's window and double-click its launcher again to start the new version.");
    }
    RESTART.store(true, Ordering::SeqCst);
    if let Some(p) = setup {
        host::log(&format!("Stopping, so the setup can install version {}…", jstr(&p, "to")));
        *INSTALL.lock().unwrap_or_else(|e| e.into_inner()) = Some(p);
    } else {
        host::log("Restarting with the new version…");
    }
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(300)); // after this answer is sent
        crate::web::SHUTDOWN.notify_one();
    });
    Ok(obj(vec![("restarting", Json::Bool(true))]))
}

/// POST /api/quit (stage 15b): the page's Quit button. An installed copy runs with no window, so this is how it stops;
/// under a launcher its window closes too. Refused while a job runs, as a restart is.
pub fn quit(_: &Ctx, _: &Body) -> J {
    if busy() {
        return tk::exit("Wait for the job that's running to finish (or stop it), then quit.");
    }
    host::log("Quit from the page.");
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(300)); // after this answer is sent
        crate::web::SHUTDOWN.notify_one();
    });
    Ok(obj(vec![("quitting", Json::Bool(true))]))
}

/// The Windows setup an update (or going back) downloaded and checked, to run once the server has stopped: written by
/// appcmds' `setup_update` as `{setup, sha256, from, to}`. Only while this is still the version it was downloaded
/// from, so an old one never runs again.
pub(crate) fn setup_marker() -> PathBuf {
    host::home().join("updates").join("install.json")
}

fn pending_setup() -> Option<Json> {
    if install_kind() != "win-installer" {
        return None;
    }
    let rec = pyjson::loads(&std::fs::read_to_string(setup_marker()).ok()?).ok()?;
    (Some(jstr(&rec, "from")) == installed_version().ok() && Path::new(&jstr(&rec, "setup")).is_file()).then_some(rec)
}

/// The setup /api/restart chose: run by start_again.
static INSTALL: Mutex<Option<Json>> = Mutex::new(None);

/// The server has stopped: the setup installs the new version over this one (`/SILENT`: its progress window, no
/// questions; setup.iss's [Run] starts the starter after it, `--no-open` as the page reloads itself) and this process
/// ends with 0, so the starter's loop ends too. The file is checked again first; if it can't run, the page starts
/// again on this version.
fn run_setup(rec: &Json) -> Option<std::process::ExitCode> {
    let _ = std::fs::remove_file(setup_marker());
    let path = PathBuf::from(jstr(rec, "setup"));
    match library::model_files::sha256_file(&path) {
        Ok(got) if got == jstr(rec, "sha256") => {}
        _ => {
            host::log(&format!("{} isn't the file that was checked: not run.", path.display()));
            return None;
        }
    }
    let mut cmd = std::process::Command::new(&path);
    cmd.args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/starterargs=--no-open"])
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x8;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP); // outlives this process and the starter
    }
    match cmd.spawn() {
        Ok(_) => {
            host::log(&format!("The setup installs version {} and starts the analyzer again.", jstr(rec, "to")));
            Some(std::process::ExitCode::SUCCESS)
        }
        Err(e) => {
            host::log(&format!("Couldn't run {}: {e}", path.display()));
            None
        }
    }
}

/// web._start_again(argv): after the server stopped for a restart, the launcher starts it again; without one, this
/// process is replaced with the new version's page. A Windows setup waiting to run goes first.
pub fn start_again() -> std::process::ExitCode {
    let setup = INSTALL.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(code) = setup.as_ref().and_then(run_setup) {
        return code;
    }
    if std::env::var("TRACK_ANALYZER_LAUNCHER").is_ok_and(|v| !v.is_empty()) {
        return std::process::ExitCode::from(RESTART_CODE);
    }
    let mut args: Vec<String> = std::env::args().skip(1).filter(|a| a != "--no-open").collect();
    args.push("--no-open".into());
    let _ = std::env::set_current_dir(app_dir());
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            host::log(&format!("{e}"));
            return std::process::ExitCode::from(1);
        }
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(&args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let e = cmd.exec();
        host::log(&format!("{e}"));
        std::process::ExitCode::from(1)
    }
    #[cfg(not(unix))]
    match cmd.status() {
        // the child's whole code (an NTSTATUS is 32 bits): `as u8` made a crash look like another exit code
        Ok(st) => std::process::exit(st.code().unwrap_or(1)),
        Err(_) => std::process::ExitCode::from(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> Job {
        Job { id: 1, action: "scan".into(), label: "x".into(), command: "c".into(), dry_run: false, writes: false, undo: None,
              started: 0.0, ended: None, running: true, returncode: None, lines: VecDeque::new(), dropped: 0, progress: Json::Null,
              live: None, result: Json::Null, error: Json::Null, stopping: false, stage: None,
              steps: MIX_STEPS.iter().map(|x| x.to_string()).collect(), traktor_running: None }
    }

    fn read(chunks: &[&[u8]]) -> Job {
        let j = Mutex::new(job());
        read_err(&j, std::io::Cursor::new(chunks.concat()));
        j.into_inner().unwrap()
    }

    #[test]
    fn log_lines_meters_marks_and_progress_as_jobs_py() {
        // a meter (only shown as `live`, its last value ending in "\r\n"); the mark after a meter without a newline;
        // jobs._read_err gives the same on these chunks. Mac and Linux's reading: on Windows "\r\n" is a plain line
        // end, so the meter's last value stays (log_lines_with_windows_line_ends)
        let j = read_as(&[b"ready\n10%\r50%\r100%\r\n", b"  [3/17  ~2m left]  scanning   a  b\n[ 25.1s] measuring loudness\n",
                          b"75%\r\x1eTRACK-ANALYZER-ERROR \"No such file\"\nlast"], false);
        assert_eq!(j.lines, ["ready", "  [3/17  ~2m left]  scanning   a  b", "[ 25.1s] measuring loudness", "last"]);
        assert_eq!(j.error, s("No such file"));
        assert_eq!(j.stage.as_deref(), Some("measuring loudness"));
        assert_eq!(pyjson::dumps(&j.progress), r#"{"done": 1, "total": 6, "eta": null, "steps": true}"#);
        let j = read(&[b"[3/17] what\n"]);
        assert_eq!(pyjson::dumps(&j.progress), r#"{"done": 3, "total": 17, "eta": null, "what": "what"}"#);
    }

    fn read_as(chunks: &[&[u8]], windows: bool) -> Job {
        let j = Mutex::new(job());
        read_err_as(&j, Chunks(chunks.iter().map(|c| c.to_vec()).collect()), windows);
        j.into_inner().unwrap()
    }

    /// A reader that hands out one chunk per read, as a pipe does.
    struct Chunks(VecDeque<Vec<u8>>);

    impl Read for Chunks {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            let Some(c) = self.0.pop_front() else { return Ok(0) };
            b[..c.len()].copy_from_slice(&c);
            Ok(c.len())
        }
    }

    /// test_jobs.py's log_lines_with_windows_line_ends and log_meter_on_mac_and_linux.
    #[test]
    fn log_lines_with_windows_line_ends() {
        // "\r\n" split across two reads; a meter's "\r" updates; the meter's last value ends in "\r\n"
        let j = read_as(&[b"ready\r\n", b"one\r", b"\ntwo\r\n", b"10%\r50%\r100%\r\n", b"last"], true);
        assert_eq!(j.lines, ["ready", "one", "two", "100%", "last"]);
        assert_eq!(j.live, None);
        let j = read_as(&[b"start\n", b"10%\r50%\r", b"100%\r", b"\ndone\n"], false);
        assert_eq!(j.lines, ["start", "done"]);
        assert_eq!(j.live, None);
    }

    #[test]
    fn versions_and_steps_as_update_py() {
        assert!(version_key("v1.10.2") > version_key("1.9"));
        assert_eq!(version_key("1.1"), version_key("1.1.0"));
        assert_eq!(steps_between("1.2.0", "1.4.1"), ["regenre"]);
        assert!(steps_between("1.4.1", "1.5.0").is_empty());
        assert_eq!(steps_between("1.5.0", "2.0.0"), ["models"]); // 1.x's TensorFlow was in .venv
        assert_eq!(steps_between("1.2.0", "2.0.0"), ["models", "regenre"]);
        assert_eq!(shlex_split("uv run x 'a b' 'it'\"'\"'s'"), ["uv", "run", "x", "a b", "it's"]);
    }

    // ---- test_update.py ----

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("djta-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn j(t: &str) -> Json {
        pyjson::loads(t).unwrap()
    }

    /// No user Docker image any more (RUST.md 14-6e): a container is an unpacked copy like a zip's.
    #[test]
    fn a_container_updates_like_any_other_install() {
        let d = tmp("kind");
        assert_eq!(install_kind_at(&d), "zip");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A package's INSTALL_KIND file names its kind (15b-3); anything else in it is a zip's.
    #[test]
    fn a_package_names_its_kind() {
        let d = tmp("pkgkind");
        for k in PACKAGE_KINDS {
            std::fs::write(d.join("INSTALL_KIND"), format!("{k}\n")).unwrap();
            assert_eq!(install_kind_at(&d), k);
        }
        std::fs::write(d.join("INSTALL_KIND"), "snap\n").unwrap();
        assert_eq!(install_kind_at(&d), "zip");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(version_key("v1.10.0") > version_key("1.9.3") && version_key("1.9.3") > version_key("1.9"));
        assert_eq!(version_key("v1.1"), version_key("1.1.0")); // a short tag isn't "older" than its own version
        assert!(!super::super::appcmds::version_at(&host::project()).unwrap().is_empty()); // the real pyproject.toml has one
        assert_eq!(version_key("dev"), [0, 0, 0]);
        assert_eq!(version_key("1.3.1-dev-abc1234"), [1, 3, 1]);
    }

    #[test]
    fn steps_after_an_update_cover_every_skipped_release() {
        let after: [(&str, &[&str]); 3] = [("1.0.2", &["regenre"]), ("1.1.0", &["train", "regenre"]), ("2.0.0", &["rescan"])];
        assert_eq!(steps_in(&after, "1.0.1", "1.1.0"), ["regenre", "train"]);
        assert_eq!(steps_in(&after, "1.0.2", "1.1.0"), ["regenre", "train"]);
        assert!(steps_in(&after, "1.1.0", "1.9.0").is_empty());
    }

    #[test]
    fn restart_code_is_the_launchers() {
        assert_eq!(RESTART_CODE, 75); // tests/update.rs's launchers_restart_after_an_update reads it there
    }

    #[test]
    fn every_after_step_has_a_label() {
        assert!(AFTER.iter().flat_map(|(_, ss)| ss.iter()).all(|k| STEPS.iter().any(|x| x.0 == *k)));
    }

    const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const SHA2: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    /// test_update.py's _gh: a release as GitHub lists it.
    fn gh(tag: &str, prerelease: bool, body: &str, target: &str, asset: &str) -> String {
        format!(r#"{{"tag_name": {}, "prerelease": {prerelease}, "body": {}, "target_commitish": "{target}",
                   "assets": [{{"name": "{asset}", "browser_download_url": "https://x/{asset}", "digest": "sha256:00"}}]}}"#,
                pyjson::dumps(&s(tag)), pyjson::dumps(&s(body)))
    }

    /// test_update.py's _rel: a release as releases() gives it (dev: the dev build of `commit`).
    fn rel(version: &str, dev: bool, commit: &str) -> Json {
        let zip = r#"{"name": "x.zip", "url": "", "size": 1, "sha256": null}"#;
        if dev {
            return j(&format!(r#"{{"version": "{version}", "label": "dev {}", "tag": "dev", "notes": "", "url": "", "published": "",
                                  "zip": {zip}, "dev": true, "commit": "{commit}"}}"#, &commit[..7]));
        }
        j(&format!(r#"{{"version": "{version}", "label": "{version}", "tag": "v{version}", "notes": "", "url": "", "published": "", "zip": {zip}}}"#))
    }

    /// GitHub's answers (the repos asked for, in order, and RELEASES_PAGE after) in one test: RELEASES_PAGE is shared.
    #[test]
    fn releases_as_github_lists_them() {
        // an error message is an error
        let e = releases_with(false, |_| Ok(br#"{"message": "API rate limit exceeded"}"#.to_vec())).unwrap_err();
        assert!(format!("{e:?}").contains("rate limit"), "{e:?}");
        // the repo first, then its old name
        let asked = std::cell::RefCell::new(vec![]);
        let got = releases_with(false, |repo| {
            asked.borrow_mut().push(repo.to_string());
            if repo == REPOS[0] {
                return Err(Error::Py("OSError: couldn't reach GitHub (HTTP Error 404: Not Found)".into()));
            }
            Ok(br#"[{"tag_name": "v9.0.0", "assets": []}]"#.to_vec())
        }).unwrap();
        assert_eq!(got.iter().map(|r| jstr(r, "version")).collect::<Vec<_>>(), ["9.0.0"]);
        assert_eq!(*asked.borrow(), REPOS);
        assert_eq!(page(), format!("https://github.com/{}/releases", REPOS[1]));
        // ... and stopping at the first when it answers
        asked.borrow_mut().clear();
        let got = releases_with(false, |repo| {
            asked.borrow_mut().push(repo.to_string());
            Ok(b"[]".to_vec())
        }).unwrap();
        assert!(got.is_empty() && *asked.borrow() == [REPOS[0]]);
        assert_eq!(page(), format!("https://github.com/{}/releases", REPOS[0]));
        // the dev build is read only on the dev channel
        let dev = gh("dev", true, &format!("Dev build from main.\n\nCommit: {SHA}\nBased on: v1.3.1 (changes since v1.3.1)\n"), SHA,
                     "puppi3s-track-analyzer-dev.zip");
        let list = format!("[{dev}, {}, {}, {}]", gh("v1.3.1", false, "", "main", "x.zip"), gh("v1.4.0-rc", true, "", "main", "x.zip"),
                           gh("dsp-v0.5.0", false, "", "main", "x.zip"));
        let get = |_: &str| Ok(list.clone().into_bytes());
        assert_eq!(releases_with(false, get).unwrap().iter().map(|r| jstr(r, "version")).collect::<Vec<_>>(), ["1.3.1"]);
        let r = releases_with(true, get).unwrap();
        assert_eq!(r.iter().map(|r| jstr(r, "tag")).collect::<Vec<_>>(), ["v1.3.1", "dev"]);
        assert_eq!((jstr(&r[1], "version"), jstr(&r[1], "commit"), jstr(&r[1], "label")), ("1.3.1".into(), SHA.into(), "dev aaaaaaa".into()));
        assert_eq!(field(&r[1], "dev"), Some(&Json::Bool(true)));
        assert_eq!(jstr(field(&r[1], "zip").unwrap(), "name"), "puppi3s-track-analyzer-dev.zip");
        // a dev build without a commit isn't offered
        let none = format!("[{}]", gh("dev", true, "no commit", "main", "x.zip"));
        assert!(releases_with(true, |_| Ok(none.clone().into_bytes())).unwrap().is_empty());
    }

    #[test]
    fn which_release_each_channel_installs() {
        let stable = |v: &str| rel(v, false, "");
        let dev = |v: &str, c: &str| rel(v, true, c);
        let cases: Vec<(&str, Option<&str>, &str, Vec<Json>, Option<&str>)> = vec![
            ("1.3.1", None, "stable", vec![stable("1.3.1"), dev("1.3.1", SHA)], None), // stable ignores dev
            ("1.3.1", None, "dev", vec![stable("1.3.1"), dev("1.3.1", SHA)], Some("dev")), // stable install → dev
            ("1.3.1", Some(SHA), "dev", vec![stable("1.3.1"), dev("1.3.1", SHA)], None), // already this build
            ("1.3.1", Some(SHA), "dev", vec![stable("1.3.1"), dev("1.3.1", SHA2)], Some("dev")), // a newer build
            ("1.3.1", Some(SHA), "stable", vec![stable("1.3.1"), dev("1.3.1", SHA2)], None), // back to stable: no downgrade
            ("1.3.1", Some(SHA), "stable", vec![stable("1.3.2"), stable("1.3.1")], Some("1.3.2")), // … until the next release
            ("1.3.1", Some(SHA), "dev", vec![stable("1.3.2"), dev("1.3.1", SHA2)], Some("1.3.2")), // dev build older than a release
            ("1.3.2", None, "dev", vec![stable("1.3.2"), dev("1.3.1", SHA2)], None), // never an older dev build
            ("1.3.1", None, "dev", vec![stable("1.3.1")], None), // no dev build out
        ];
        for (now, commit, chan, rel, want) in cases {
            let (target, shown) = pick(&rel, now, commit, chan);
            let got = target.as_ref().map(|t| if field(t, "dev").is_some_and(Json::truthy) { "dev".to_string() } else { jstr(t, "version") });
            assert_eq!(got.as_deref(), want, "{now} {commit:?} {chan}");
            match target {
                Some(t) => assert!(shown.contains(&t)),
                None => assert!(shown.is_empty()),
            }
        }
    }

    #[test]
    fn check_and_update_use_the_channel() {
        let app = tmp("check");
        std::fs::write(app.join("pyproject.toml"), "name = \"x\"\nversion = \"1.0.1\"\n").unwrap();
        let rels = vec![rel("1.0.1", false, ""), rel("1.0.1", true, SHA)];
        let st = check_at(&app, || Ok("dev".into()), |dev| { assert!(dev); Ok(rels.clone()) }).unwrap();
        assert!(field(&st, "newer").unwrap().truthy() && field(field(&st, "target").unwrap(), "dev").unwrap().truthy());
        assert_eq!((jstr(&st, "latest"), jstr(&st, "channel"), jstr(&st, "kind")), ("dev aaaaaaa".into(), "dev".into(), "zip".into()));
        let st = check_at(&app, || Ok("stable".into()), |dev| { assert!(!dev); Ok(rels.clone()) }).unwrap();
        assert!(!field(&st, "newer").unwrap().truthy());
        let _ = std::fs::remove_dir_all(&app);
    }

    /// Stage 15b-4: each package updates from its own asset; a release without it says so; a .deb is only linked
    /// (apt installs it); a Mac app outside an .app, or run from a temporary place, can't swap itself.
    #[test]
    fn each_package_updates_from_its_own_installer() {
        let root = tmp("check-pkg");
        let at = |app: &Path, kind: &str, assets: &[&str]| {
            std::fs::create_dir_all(app).unwrap();
            std::fs::write(app.join("pyproject.toml"), "name = \"x\"\nversion = \"1.0.0\"\n").unwrap();
            std::fs::write(app.join("INSTALL_KIND"), format!("{kind}\n")).unwrap();
            let mut r = rel("1.0.1", false, "");
            if let Json::Object(o) = &mut r {
                for a in assets {
                    o.push((a.to_string(), j(&format!(r#"{{"name": "x.{a}", "url": "https://x/x.{a}", "size": 1, "sha256": null}}"#))));
                }
            }
            let st = check_at(app, || Ok("stable".into()), |_| Ok(vec![r.clone()])).unwrap();
            (field(&st, "can_update").unwrap().truthy(), jstr(&st, "why_not"), field(&st, "download").map(|d| jstr(d, "name")))
        };
        let win = root.join("win");
        assert_eq!(at(&win, "win-installer", &["setup"]), (true, String::new(), Some("x.setup".into())));
        assert_eq!(at(&win, "win-installer", &[]), (false, "Release v1.0.1 has no Windows setup to install.".into(), Some(String::new())));
        assert_eq!(at(&root.join("deb"), "deb", &["deb"]), (false, String::new(), Some("x.deb".into())));
        let mac = root.join("Apps/A.app/Contents/Resources");
        assert_eq!(at(&mac, "mac-app", &["dmg"]), (true, String::new(), Some("x.dmg".into())));
        assert!(at(&root.join("loose"), "mac-app", &["dmg"]).1.starts_with("Can't find the app"));
        let moved = root.join("AppTranslocation/X/d/A.app/Contents/Resources");
        assert!(at(&moved, "mac-app", &["dmg"]).1.starts_with("macOS runs this copy from a temporary place"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let apps = root.join("Apps");
            std::fs::set_permissions(&apps, std::fs::Permissions::from_mode(0o555)).unwrap();
            let why = at(&mac, "mac-app", &["dmg"]).1;
            std::fs::set_permissions(&apps, std::fs::Permissions::from_mode(0o755)).unwrap();
            if unsafe { libc::geteuid() } != 0 {
                assert!(why.starts_with("The analyzer can't replace itself in"), "{why}");
            }
        }
        // a zip copy is as before: only its zip
        assert!(at(&root.join("zip"), "zip", &["setup"]).0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_release_lists_each_installer() {
        let r = format!(r#"[{{"tag_name": "v2.1.0", "assets": [{}]}}]"#, ["puppi3s-track-analyzer-2.1.0.zip", "puppi3s-track-analyzer-2.1.0-setup.exe",
            "puppi3s-track-analyzer-2.1.0-macos-arm64.dmg", "puppi3s-track-analyzer_2.1.0_amd64.deb"].iter()
            .map(|n| format!(r#"{{"name": "{n}", "browser_download_url": "https://x/{n}", "digest": "sha256:ab"}}"#)).collect::<Vec<_>>().join(", "));
        let got = releases_with(false, |_| Ok(r.clone().into_bytes())).unwrap();
        let name = |k: &str| jstr(field(&got[0], k).unwrap(), "name");
        assert_eq!([name("zip"), name("setup"), name("dmg"), name("deb")], ["puppi3s-track-analyzer-2.1.0.zip",
            "puppi3s-track-analyzer-2.1.0-setup.exe", "puppi3s-track-analyzer-2.1.0-macos-arm64.dmg", "puppi3s-track-analyzer_2.1.0_amd64.deb"]);
        assert_eq!(jstr(field(&got[0], "dmg").unwrap(), "sha256"), "ab");
        assert_eq!(["zip", "win-installer", "mac-app", "deb", "git"].map(asset_key), ["zip", "setup", "dmg", "deb", "zip"]);
    }
}
