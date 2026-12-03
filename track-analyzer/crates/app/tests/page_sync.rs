//! The page side of Sync everything: the jobs' commands, the undo row's flag and the app's name in the labels
//! (tests/test_sync_page.py ported, docs/RUST-tests.md), through the page's /api/setup and /api/jobs.

mod common;
use common::*;

/// The job's command line after the program's name.
fn args(j: &Json) -> String {
    let c = str_of(at(j, "command"));
    c.split_once("dj-track-analyzer ").unwrap_or_else(|| panic!("{c}")).1.to_string()
}

fn only(v: &[&str]) -> Json {
    Json::Object(vec![("only".into(), Json::List(v.iter().map(|s| Json::Str(s.to_string())).collect()))])
}

fn force(v: Json) -> Json {
    Json::Object(vec![("force".into(), v)])
}

fn setup(web: &Web) -> Json {
    web.get("/api/setup")
}

fn label(web: &Web, action: &str) -> String {
    str_of(at(at(&setup(web), "actions"), action)).to_string()
}

#[test]
fn sync_job_commands() {
    let lib = library();
    if traktor_running() {
        eprintln!("skipped: Traktor is running on this computer");
        return;
    }
    let web = lib.web();
    let empty = Json::Object(vec![]);
    assert_eq!(args(&job(&web, "sync", empty.clone(), true)), "sync --json --dry-run");
    assert_eq!(args(&job(&web, "sync", only(&["cues", "grids"]), true)), "sync --json --only cues,grids --dry-run");
    assert_eq!(args(&job(&web, "sync_undo", empty.clone(), false)), "sync --undo");
    assert_eq!(args(&job(&web, "sync_undo", force(Json::Bool(true)), false)), "sync --undo --force");
    assert_eq!(args(&job(&web, "sync_undo", force(Json::Str("yes".into())), false)), "sync --undo"); // only a real true
    // the Undo anyway button on the other undos too (test_tools.py's undo_anyway_passes_force)
    assert_eq!(args(&job(&web, "traktor_undo", empty.clone(), false)), "traktor --undo");
    assert_eq!(args(&job(&web, "traktor_undo", force(Json::Bool(true)), false)), "traktor --undo --force");
    assert_eq!(args(&job(&web, "traktor_undo", force(Json::Str("yes".into())), false)), "traktor --undo");
    assert_eq!(args(&job(&web, "copy", only(&["genres"]), true)), "sync --copy --json --only genres --dry-run");
    assert_eq!(args(&job(&web, "copy_undo", force(Json::Bool(true)), false)), "sync --copy --undo --force");
    for a in ["sync_undo", "copy_undo"] {
        let (st, r) = web.post("/api/jobs/start", &body(vec![("action", Json::Str(a.into())), ("dry_run", Json::Bool(true))]));
        assert!(st >= 400 && store::pyjson::dumps(&r).contains("has no preview"), "{a}: {st} {}", store::pyjson::dumps(&r));
    }
    let undo = at(&setup(&web), "undo").clone();
    assert_eq!(str_of(at(&undo, "sync")), "sync_undo");
    assert_eq!(str_of(at(&undo, "copy")), "copy_undo");
}

#[test]
fn sync_undoable_follows_the_chosen_app() {
    let lib = library();
    let web = lib.web();
    let undoable = || at(&setup(&web), "sync_undo").truthy();
    assert!(!undoable()); // no sync yet
    let last = lib.data.join("sync-last.json");
    std::fs::write(&last, "not json").unwrap();
    assert!(!undoable());
    std::fs::write(&last, "{\"app\": \"traktor\", \"steps\": []}").unwrap();
    assert!(undoable());
    lib.choose_rekordbox(&lib.master_db(&[], None, &[]));
    assert!(!undoable()); // that sync was Traktor's
}

#[test]
fn sync_labels_name_the_chosen_app() {
    let lib = library();
    lib.choose_rekordbox(&lib.master_db(&[], None, &[]));
    let web = lib.web();
    assert_eq!(label(&web, "sync"), "Sync everything into Rekordbox");
    assert_eq!(label(&web, "sync_undo"), "Undo the last sync to Rekordbox");
}

#[test]
fn copy_jobs() {
    let lib = library();
    let web = lib.web();
    assert_eq!(label(&web, "copy_undo"), "Undo the last copy into Traktor");
    assert_eq!(label(&web, "copy"), "Copy Rekordbox into Traktor");
    lib.choose_rekordbox(&lib.master_db(&[], None, &[]));
    assert_eq!(label(&web, "copy"), "Copy Traktor into Rekordbox");
}
