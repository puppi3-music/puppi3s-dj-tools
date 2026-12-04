//! The Setup tab: choosing where Traktor's collection is (pasted, picked or automatic; checked; only from this page)
//! and the page's install and undo-anyway buttons (tests/test_collection_choice.py and test_tools.py's page tests
//! ported, docs/RUST-tests.md).

mod common;
use common::*;

const NML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="no" ?><NML VERSION="20"><COLLECTION ENTRIES="0"></COLLECTION></NML>"#;

fn traktor_folder(root: &std::path::Path, version: &str) -> std::path::PathBuf {
    let d = root.join("Native Instruments").join(format!("Traktor {version}"));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("collection.nml"), NML).unwrap();
    d
}

fn choose(web: &Web, b: Vec<(&str, Json)>) -> (u16, Json) {
    web.post("/api/traktor/collection", &body(b))
}

fn path_body(p: &str) -> Vec<(&'static str, Json)> {
    vec![("path", Json::Str(p.into()))]
}

/// The collection chosen in settings.json, if any.
fn chosen(lib: &Lib) -> Option<String> {
    let t = std::fs::read_to_string(lib.data.join("settings.json")).unwrap_or_else(|_| "{}".into());
    match get(&store::pyjson::loads(&t).unwrap(), "traktor_collection") {
        Some(Json::Str(s)) => Some(s.clone()),
        _ => None,
    }
}

fn real(p: &std::path::Path) -> String {
    library::pathpy::canonical(p).unwrap().display().to_string()
}

#[test]
fn pasted_path_is_used_everywhere() {
    let lib = library();
    let web = lib.web();
    let d = traktor_folder(&lib.tmp.0.join("Elsewhere"), "4.5.0");
    let nml = d.join("collection.nml");
    let (st, r) = choose(&web, path_body(&format!("\"{}\"", nml.display()))); // Explorer's Copy as path adds the quotes
    assert_eq!(st, 200, "{}", store::pyjson::dumps(&r));
    assert_eq!(chosen(&lib).as_deref(), Some(real(&nml).as_str()));
    // the page's checks and the CLI read it
    assert_eq!(str_of(at(at(&web.get("/api/setup"), "traktor"), "collection")), real(&nml));
    std::fs::remove_file(&nml).unwrap();
    let r = lib.run(&["traktor", "--dry-run"]);
    assert!(r.err.contains("isn't there any more"), "{}", r.both());
    std::fs::write(&nml, NML).unwrap();
    assert_eq!(choose(&web, path_body(&d.display().to_string())).0, 200); // the Traktor folder itself is fine too
    let (st, r) = choose(&web, vec![("auto", Json::Bool(true))]);
    assert_eq!(st, 200);
    assert_eq!(str_of(at(&r, "collection")), real(&lib.nml)); // the one found by itself
    assert_eq!(chosen(&lib), None);
}

#[test]
fn wrong_files_are_refused() {
    let lib = library();
    let web = lib.web();
    let root = lib.tmp.0.join("w");
    let d = traktor_folder(&root, "4.5.0");
    std::fs::create_dir_all(d.join("History")).unwrap();
    let history = d.join("History").join("history_2026y11m02d_20h00m00s.nml");
    std::fs::write(&history, NML).unwrap();
    std::fs::write(root.join("collection.nml"), "not traktor").unwrap();
    for bad in [history, root.join("collection.nml"), root.join("nope.nml"), "".into()] {
        let (st, r) = choose(&web, path_body(&bad.display().to_string()));
        assert_eq!(st, 400, "{bad:?}: {}", store::pyjson::dumps(&r));
        assert!(at(&r, "error").truthy());
    }
    assert_eq!(chosen(&lib), None);
}

#[test]
fn only_this_page_may_choose() {
    let lib = library();
    let web = lib.web();
    let d = traktor_folder(&lib.tmp.0, "4.5.0");
    let b = body(path_body(&d.display().to_string()));
    let (st, _) = web.request_from("http://evil.example", "POST", "/api/traktor/collection", Some(&b));
    assert_eq!(st, 403);
    assert_eq!(chosen(&lib), None);
}

#[test]
fn chosen_collection_gone_says_so() {
    let lib = library();
    let web = lib.web();
    let d = traktor_folder(&lib.tmp.0, "4.5.0");
    assert_eq!(choose(&web, path_body(&d.display().to_string())).0, 200);
    std::fs::remove_file(d.join("collection.nml")).unwrap();
    let r = lib.run(&["traktor", "--dry-run"]);
    assert_ne!(r.code, 0);
    assert!(r.err.contains("isn't there any more"), "{}", r.both());
    lib.scan(); // --nml still wins
}

/// Browse…: the file dialog (osascript on a Mac, zenity on Linux) stood in for by a script on the page's PATH that
/// answers what `answer` holds, or is cancelled when there's no such file.
#[cfg(unix)]
#[test]
fn cancelled_dialog_changes_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let lib = library();
    let bin = lib.tmp.0.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let answer = lib.tmp.0.join("answer");
    for name in ["osascript", "zenity"] {
        std::fs::write(bin.join(name), format!("#!/bin/sh\ncat '{}' 2>/dev/null || exit 1\n", answer.display())).unwrap();
        std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = std::ffi::OsString::from(format!("{}:/usr/bin:/bin", bin.display()));
    let web = lib.web_with(&[], &[("PATH", &path)]);
    let (st, r) = choose(&web, vec![("browse", Json::Bool(true))]);
    assert_eq!((st, store::pyjson::dumps(&r)), (200, r#"{"cancelled": true}"#.to_string()));
    assert_eq!(chosen(&lib), None);
    let d = traktor_folder(&lib.tmp.0, "4.5.0");
    std::fs::write(&answer, format!("{}\n", d.join("collection.nml").display())).unwrap();
    let (st, r) = choose(&web, vec![("browse", Json::Bool(true))]);
    assert_eq!(st, 200, "{}", store::pyjson::dumps(&r));
    assert_eq!(str_of(at(&r, "collection")), real(&d.join("collection.nml")));
}

/// The Setup tab draws the install button from setup's `install`, not from whether Homebrew is there; Undo anyway
/// sends force: true (the job's command: page_sync.rs).
#[test]
fn page_buttons() {
    let lib = library();
    let web = lib.web();
    let (st, page) = web.request("GET", "/", None);
    assert_eq!(st, 200);
    assert!(page.contains("st.install[name] ? jb(`su-install-${name}`, st.install[name])"));
    assert!(page.contains(r#"go("install", { tool: "rubberband" })"#));
    assert!(page.contains("write(act, { ...opts, force: true })"));
    let setup = web.get("/api/setup");
    assert!(matches!(get(at(&setup, "install"), "rubberband"), Some(Json::Str(_) | Json::Null)));
}
