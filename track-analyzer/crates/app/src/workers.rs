//! Workers as processes of the binary (docs/RUST.md stage 14-3), in place of Python's
//! `mp.get_context("spawn").Pool(workers, initializer=_worker_init).imap_unordered(job, jobs, chunksize=1)`.
//! The binary started with DJTA_WORKER=<kind> is a worker: it ignores Ctrl-C (the parent handles it, as
//! `_worker_init` has it), reads one job per line on stdin (JSON) and answers each with one line of JSON.

use crate::media;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;
use store::pyjson::{self, Json};

/// The environment variable that makes the binary a worker of that kind.
pub const ENV: &str = "DJTA_WORKER";

/// Set by Ctrl-C once `catch_ctrl_c` is on: Python's KeyboardInterrupt, caught where the command catches it.
pub static STOP: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn on_sigint(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

#[cfg(windows)]
pub(crate) mod console {
    pub type Handler = unsafe extern "system" fn(u32) -> i32;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn SetConsoleCtrlHandler(h: Option<Handler>, add: i32) -> i32;
    }
    pub const CTRL_C: u32 = 0;
    pub const CTRL_BREAK: u32 = 1;
}

/// Windows: Ctrl-C, and in a job Ctrl-Break (the page's Stop; jobs.child_signals makes it KeyboardInterrupt).
#[cfg(windows)]
unsafe extern "system" fn on_ctrl(event: u32) -> i32 {
    if event == console::CTRL_C || (event == console::CTRL_BREAK && crate::host::job_mode()) {
        STOP.store(true, Ordering::SeqCst);
        return 1;
    }
    0
}

/// From here on Ctrl-C sets STOP instead of ending the run.
pub fn catch_ctrl_c() {
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGINT, on_sigint as *const () as libc::sighandler_t);
    }
    // SAFETY: registers a handler that only stores a flag (handlers run last-registered first)
    #[cfg(windows)]
    unsafe {
        console::SetConsoleCtrlHandler(Some(on_ctrl), 1);
    }
}

/// Undoes `catch_ctrl_c`: Ctrl-C ends the run again (Python's KeyboardInterrupt where nothing catches it), and in a
/// job as jobs.py's does.
pub fn release_ctrl_c() {
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGINT, libc::SIG_DFL);
    }
    // SAFETY: removes the handler catch_ctrl_c added
    #[cfg(windows)]
    unsafe {
        console::SetConsoleCtrlHandler(Some(on_ctrl), 0);
    }
    crate::host::job_signals();
}

fn ignore_ctrl_c() {
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGINT, libc::SIG_IGN);
    }
    // SAFETY: NULL with TRUE: this process ignores Ctrl-C. In a job the page's Stop is a Ctrl-Break to the job's whole
    // group: ignored here too, as the job stops its workers itself (a worker that died first gave its track the error
    // "the worker process stopped"); outside one a Ctrl-Break still ends it.
    #[cfg(windows)]
    unsafe {
        console::SetConsoleCtrlHandler(None, 1);
        if crate::host::job_mode() {
            console::SetConsoleCtrlHandler(Some(ignore_break), 1);
        }
    }
}

#[cfg(windows)]
unsafe extern "system" fn ignore_break(event: u32) -> i32 {
    (event == console::CTRL_BREAK) as i32
}

pub fn stopped() -> bool {
    STOP.load(Ordering::SeqCst)
}

/// One job of the kind, as the Python worker function returns it.
fn job(kind: &str, j: &Json) -> Json {
    match (kind, j) {
        ("keys", Json::Str(path)) => media::keys_one(path),
        ("grids", Json::List(_)) => crate::native::grids_job(j),
        ("cues", Json::List(_)) => crate::native::cues_job(j),
        #[cfg(feature = "tf")]
        ("scan", Json::List(_)) => crate::native::scanhost::scan_job(j),
        #[cfg(feature = "tf")]
        ("deep", Json::Str(_)) => crate::native::deep_job(j),
        #[cfg(feature = "tf")]
        ("tempo", Json::List(_)) => crate::native::tempscan::tempo_job(j),
        _ => failed(kind, j, &format!("RuntimeError: no {kind} job like {}", pyjson::dumps(j))),
    }
}

/// Why a worker whose output ended stopped, for its job's error: " (the system ended it, most likely for lack of
/// memory)" when SIGKILL ended it (Linux's out-of-memory killer: the Docker test lost a track so, stage 15-9 step 22),
/// " (signal N)" for another signal, nothing otherwise. Waits up to 2 s for the process to be gone.
fn why_stopped(child: &mut Child) -> String {
    let mut status = None;
    for _ in 0..40 {
        match child.try_wait() {
            Ok(Some(s)) => {
                status = Some(s);
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => break,
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        match status.and_then(|s| s.signal()) {
            Some(9) => return " (the system ended it, most likely for lack of memory)".into(),
            Some(n) => return format!(" (signal {n})"),
            None => {}
        }
    }
    let _ = status;
    String::new()
}

/// What a job whose worker died gives (Python's pool would have hung or raised: the run goes on).
fn failed(_kind: &str, j: &Json, err: &str) -> Json {
    let path = match j {
        Json::Str(s) => s.clone(),
        Json::List(l) if matches!(l.first(), Some(Json::Str(_))) => match &l[0] { Json::Str(s) => s.clone(), _ => unreachable!() },
        _ => pyjson::dumps(j),
    };
    Json::Object(vec![("path".into(), Json::Str(path)), ("error".into(), Json::Str(err.into()))])
}

/// The worker's loop (DJTA_WORKER=<kind>).
pub fn serve(kind: &str) -> ExitCode {
    ignore_ctrl_c();
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let r = match pyjson::loads(&line) {
            Ok(j) => job(kind, &j),
            Err(e) => failed(kind, &Json::Str(line.clone()), &format!("RuntimeError: {e}")),
        };
        if writeln!(out, "{}", pyjson::dumps(&r)).and_then(|_| out.flush()).is_err() {
            break;
        }
    }
    ExitCode::SUCCESS
}

struct Worker {
    child: Child,
    stdin: Option<ChildStdin>,
    job: Option<usize>,
}

fn kill(ws: &mut [Worker]) {
    for w in ws.iter_mut() {
        w.stdin = None;
        let _ = w.child.kill();
        let _ = w.child.wait();
    }
}

/// `imap_unordered(job, jobs, chunksize=1)` on `workers` processes: `each` gets every result as a worker
/// finishes it, in any order; workers == 1 runs the jobs in this process, in order (Python's plain map).
/// Ok(false) when Ctrl-C stopped it (the workers are killed, as `pool.terminate()`); an error from `each`
/// stops it too.
pub fn imap_unordered<E>(kind: &str, jobs: &[Json], workers: usize, mut each: impl FnMut(Json) -> Result<(), E>)
    -> Result<bool, E> {
    if workers <= 1 {
        for j in jobs {
            if stopped() {
                return Ok(false);
            }
            each(job(kind, j))?;
        }
        return Ok(!stopped());
    }
    let exe = std::env::current_exe().unwrap_or_else(|_| "dj-track-analyzer".into());
    let (tx, rx) = mpsc::channel::<(usize, Option<String>)>();
    let mut ws: Vec<Worker> = vec![];
    for i in 0..workers {
        let mut child = match Command::new(&exe).env(ENV, kind).stdin(Stdio::piped()).stdout(Stdio::piped())
            .stderr(Stdio::inherit()).spawn() {
            Ok(c) => c,
            Err(_) if !ws.is_empty() => break, // fewer workers than asked for
            Err(e) => {
                // none at all: run them here
                eprintln!("(couldn't start a worker process: {e}; working in this one)");
                return imap_unordered(kind, jobs, 1, each);
            }
        };
        let out = child.stdout.take().unwrap();
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                match line {
                    Ok(l) => {
                        if tx.send((i, Some(l))).is_err() {
                            return;
                        }
                    }
                    Err(_) => break,
                }
            }
            let _ = tx.send((i, None));
        });
        let stdin = child.stdin.take();
        ws.push(Worker { child, stdin, job: None });
    }
    drop(tx);
    let mut next = 0;
    let give = |w: &mut Worker, next: &mut usize| {
        if *next < jobs.len() {
            let line = pyjson::dumps(&jobs[*next]);
            if let Some(s) = w.stdin.as_mut()
                && writeln!(s, "{line}").and_then(|_| s.flush()).is_ok()
            {
                w.job = Some(*next);
                *next += 1;
                return;
            }
        }
        w.stdin = None; // no more jobs: the worker ends
    };
    for w in ws.iter_mut() {
        give(w, &mut next);
    }
    let mut done = 0;
    while done < jobs.len() {
        if stopped() {
            kill(&mut ws);
            return Ok(false);
        }
        let (i, line) = match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(m) => m,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let r = match line {
            Some(l) => match pyjson::loads(&l) {
                Ok(r) => r,
                Err(_) => continue, // not an answer (nothing else writes to its stdout)
            },
            None => match ws[i].job.take() {
                // the worker died with a job: that job fails, the others go on
                Some(k) => failed(kind, &jobs[k], &format!("RuntimeError: the worker process stopped{}", why_stopped(&mut ws[i].child))),
                None => continue,
            },
        };
        ws[i].job = None;
        done += 1;
        if let Err(e) = each(r) {
            kill(&mut ws);
            return Err(e);
        }
        give(&mut ws[i], &mut next);
    }
    for w in ws.iter_mut() {
        w.stdin = None;
        let _ = w.child.wait();
    }
    Ok(!stopped())
}
