//! The page's "Loading…" line: /api/doing names what the server works on, and nothing once it's done
//! (tests/test_doing.py ported, docs/RUST-tests.md; the guards themselves: web.rs's steps_show_while_they_run_and_go_after).

mod common;
use common::*;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

fn doing(web: &Web) -> Vec<String> {
    list(at(&web.get("/api/doing"), "doing")).iter().map(|x| str_of(x).to_string()).collect()
}

/// Every step /api/doing named while `path` was asked for, asked again until `seen_enough` says so or for 30 s: a
/// fast request (CI's macOS: /api/libraries) can end between two looks at /api/doing many times over (Python's test
/// looked from inside the request, by monkeypatch).
fn named_during(web: &Web, path: &str, seen_enough: impl Fn(&BTreeSet<String>) -> bool) -> BTreeSet<String> {
    let seen = Arc::new(Mutex::new(BTreeSet::new()));
    let done = Arc::new(AtomicBool::new(false));
    std::thread::scope(|s| {
        let (seen2, done2) = (seen.clone(), done.clone());
        s.spawn(move || {
            while !done2.load(Ordering::SeqCst) {
                seen2.lock().unwrap().extend(doing(web));
            }
        });
        let end = std::time::Instant::now() + Duration::from_secs(30);
        while std::time::Instant::now() < end {
            web.get(path);
            if seen_enough(&seen.lock().unwrap()) {
                break;
            }
        }
        done.store(true, Ordering::SeqCst);
    });
    let out = seen.lock().unwrap().clone();
    out
}

#[test]
fn a_slow_request_is_named_while_it_runs() {
    let lib = library();
    let web = lib.web();
    assert!(doing(&web).is_empty());
    let seen = named_during(&web, "/api/libraries", |s| !s.is_empty());
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), ["Getting the library list"]);
    assert!(doing(&web).is_empty());
}

#[test]
fn the_setup_checks_name_each_part() {
    let lib = library();
    let web = lib.web();
    let seen = named_during(&web, "/api/setup", |s| s.iter().any(|x| x.starts_with("Setup checks: ")));
    assert!(seen.iter().any(|x| x.starts_with("Setup checks: ")), "{seen:?}");
    for x in &seen {
        assert!(x == "Getting the Setup checks" || x.starts_with("Setup checks: "), "{x}");
    }
    assert!(doing(&web).is_empty());
}

#[test]
fn saved_mix_says_when_it_was_analysed() {
    let lib = library();
    let logs = lib.tmp.0.join("logs");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(logs.join("old.json"), r#"{"type": "dj_mix", "file": "x.wav"}"#).unwrap();
    std::fs::write(logs.join("new.json"), r#"{"type": "dj_mix", "file": "x.wav", "analysed_at": "2026-11-20T10:00:00Z"}"#)
        .unwrap();
    std::fs::File::options().write(true).open(logs.join("old.json")).unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1767225600)).unwrap(); // 2026-01-01
    let web = lib.web_with(&["--logs", logs.to_str().unwrap()], &[]);
    // an older run: the file's date
    assert_eq!(str_of(at(&web.get("/api/saved-file?id=0/old.json"), "analysed_at")), "2026-01-01T00:00:00Z");
    assert_eq!(str_of(at(&web.get("/api/saved-file?id=0/new.json"), "analysed_at")), "2026-11-20T10:00:00Z");
}
