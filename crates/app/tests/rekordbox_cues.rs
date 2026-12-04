//! Cues and beat grids with Rekordbox chosen, on a made-up master.db with ANLZ grids: the page reads djmdCue rows
//! in Traktor's shape, `cues apply` writes approved plans as djmdCue rows with a backup and undo, a sync puts back
//! written cues that were deleted and copies Traktor's hot cues into free slots (tests/test_rekordbox_cues.py
//! ported, docs/RUST-tests.md; mp3_times_move_one_frame is a unit test in library/rekordbox.rs).

mod common;
use common::*;
use std::path::{Path, PathBuf};

/// The library's tracks in a master.db at 120 BPM, gridded from 0.5 s, the first with hot cue A "Drop" at 2.5 s and
/// a memory loop at 4.5-6.5 s; Rekordbox chosen.
fn rb(lib: &Lib) -> PathBuf {
    let db = lib.master_db(&[], Some(12000), &[cue("1", 2500, -1, 1, "Drop"), cue("1", 4500, 6500, 0, "Loop")]);
    grid_all(&db, 0.5);
    lib.choose_rekordbox(&db);
    db
}

fn path0(lib: &Lib) -> String {
    lib.files[0].to_str().unwrap().to_string()
}

/// POST /api/cues/approve: cues.set_plan from the page.
fn approve(web: &Web, path: &str, plan: &str) {
    let b = format!("{{\"path\": {}, \"plan\": {plan}}}", store::pyjson::dumps(&Json::Str(path.into())));
    let (code, j) = web.post("/api/cues/approve", &b);
    assert_eq!(code, 200, "{}", store::pyjson::dumps(&j));
}

/// The page's view of a track's cues: GET /api/cues.
fn track(web: &Web, path: &str) -> Json {
    web.get(&format!("/api/cues?path={}", qs(path)))
}

/// djmdCue rows with a time: (InMsec, Kind, Comment), sorted.
fn cue_rows(db: &Path) -> Vec<(i64, i64, String)> {
    let mut v: Vec<(i64, i64, String)> = rb_query(db, "SELECT InMsec, Kind, Comment FROM djmdCue WHERE InMsec IS NOT NULL")
        .into_iter().map(|r| (r[0].parse().unwrap(), r[1].parse().unwrap(), r[2].clone())).collect();
    v.sort();
    v
}

fn sync_cues(lib: &Lib, more: &[&str]) -> Out {
    let mut a = vec!["sync", "--only", "cues", "--json"];
    a.extend(more);
    lib.run(&a)
}

#[test]
fn grids_in_traktor_shape() {
    let lib = library();
    rb(&lib);
    let web = lib.web();
    let d = track(&web, &path0(&lib));
    assert_eq!((num(at(&d, "bpm")), num(at(&d, "grid_ms"))), (120.0, 500.0), "{}", store::pyjson::dumps(&d));
    let got: Vec<(f64, String, i64, Option<f64>)> = list(at(&d, "yours")).iter()
        .map(|c| (num(at(c, "ms")), str_of(at(c, "type")).to_string(), int(at(c, "hotcue")),
                  match at(c, "bars") { Json::Null => None, b => Some(num(b)) }))
        .collect();
    assert_eq!(got, [(2500.0, "cue".into(), 0, None), (4500.0, "loop".into(), -1, Some(1.0))]);
}

#[test]
fn grids_merge_tracks_sharing_a_path() {
    // two rows with one FolderPath (a duplicate in the collection): one entry, the cues of both. It used to keep only
    // the later row's cues (docs/notes/bugs.md)
    let lib = library();
    let f = lib.files[0].clone();
    let db = make_master_db(&lib.tmp.0.join("dup"), &[f.clone(), f], &[], Some(12000),
                            &[cue("1", 2500, -1, 1, "First"), cue("2", 1500, -1, 2, "Second")]);
    grid_all(&db, 0.5);
    lib.choose_rekordbox(&db);
    let web = lib.web();
    let d = track(&web, &path0(&lib));
    let got: Vec<(f64, i64, String)> = list(at(&d, "yours")).iter()
        .map(|c| (num(at(c, "ms")), int(at(c, "hotcue")), str_of(at(c, "name")).to_string())).collect();
    assert_eq!(got, [(1500.0, 1, "Second".into()), (2500.0, 0, "First".into())]);
}

#[test]
fn page_sees_master_db_changes() {
    // grids_kept_until_master_db_changes: Python kept rekordbox.grids() until master.db changed; the page reads
    // master.db on each request, so a change shows on the next one
    let lib = library();
    let db = rb(&lib);
    let web = lib.web();
    assert_eq!(list(at(&track(&web, &path0(&lib)), "yours")).len(), 2);
    rb_insert(&rb_open(&db), "djmdCue", &[
        ("ID", text("950")), ("UUID", text("cue-new")), ("ContentID", text("1")), ("InMsec", rusqlite::types::Value::Integer(8500)),
        ("OutMsec", rusqlite::types::Value::Integer(-1)), ("Kind", rusqlite::types::Value::Integer(3)), ("Comment", text("New")),
    ]);
    let d = track(&web, &path0(&lib));
    let names: Vec<&str> = list(at(&d, "yours")).iter().map(|c| str_of(at(c, "name"))).collect();
    assert_eq!(names, ["Drop", "Loop", "New"]);
}

#[test]
fn apply_adds_moves_and_undoes() {
    let lib = library();
    let db = rb(&lib);
    let p = path0(&lib);
    let web = lib.web();
    approve(&web, &p, r#"{"add": [{"ms": 8500, "name": "Break", "type": "cue"}],
                          "move": [{"from_ms": 2500, "to_ms": 4500, "hotcue": 0}]}"#);
    drop(web);
    let before = std::fs::read(&db).unwrap();
    let dry = lib.cli(&["cues", "apply", "--dry-run"]).json();
    assert_eq!((int(at(&dry, "cues_added")), int(at(&dry, "cues_moved"))), (1, 1), "{}", store::pyjson::dumps(&dry));
    assert!(std::fs::read(&db).unwrap() == before);
    let out = lib.cli(&["cues", "apply"]).json();
    assert!(at(&out, "changed").truthy() && at(&out, "backup").truthy(), "{}", store::pyjson::dumps(&out));
    assert_eq!(cue_rows(&db), [(4500, 0, "Loop".into()), (4500, 1, "Drop".into()), (8500, 2, "Break".into())]);
    let r = lib.run(&["cues", "apply", "--dry-run"]); // written: nothing approved is left
    assert!(r.code != 0 && r.both().contains("Nothing approved"), "{}", r.both());
    lib.cli(&["traktor", "--undo"]);
    assert!(std::fs::read(&db).unwrap() == before, "master.db isn't as it was");
}

#[test]
fn grid_fixing_needs_approvals() {
    // grid fixes go into Rekordbox (rekordbox_grids.rs); with nothing approved there's nothing to do
    let lib = library();
    rb(&lib);
    let r = lib.run(&["grids", "apply", "--dry-run"]);
    assert!(r.code != 0 && r.both().contains("Nothing approved"), "{}", r.both());
}

#[test]
fn setup_tab_traktor_side_with_rekordbox_chosen() {
    // the Setup tab counts Traktor's grids and labels from collection.nml even with Rekordbox chosen: a path given
    // is Traktor's, never opened as master.db ("file is not a database")
    let lib = library();
    rb(&lib);
    let web = lib.web();
    let st = web.get("/api/setup");
    let tk = get(&st, "traktor").unwrap_or_else(|| panic!("no traktor in {}", store::pyjson::dumps(&st)));
    assert!(get(tk, "error").is_none(), "{}", store::pyjson::dumps(tk));
    let r = lib.run(&["cues", "show", "Plain Track", "--nml", lib.nml.to_str().unwrap()]);
    assert!(!r.both().contains("not a database"), "{}", r.both());
}

#[test]
fn written_cues_come_back_after_deleted() {
    let lib = library();
    let db = rb(&lib);
    let p = path0(&lib);
    let web = lib.web();
    approve(&web, &p, r#"{"add": [{"ms": 8500, "name": "Break", "type": "cue"}]}"#);
    drop(web);
    lib.cli(&["cues", "apply"]);
    lib.cli(&["traktor", "--undo"]); // stands in for deleting the cue in Rekordbox
    let r = lib.run(&["cues", "apply", "--dry-run"]);
    assert!(r.code != 0 && r.both().contains("Nothing approved"), "{}", r.both());
    let r = sync_cues(&lib, &[]); // what a sync does: the written cue put back
    assert_eq!(r.code, 0, "{}", r.both());
    let c = at(at(&r.json(), "steps"), "cues").clone();
    assert_eq!(int(at(&c, "cues_added")), 1, "{}", store::pyjson::dumps(&c));
    assert!(list(at(&c, "skipped")).is_empty() && str_of(&list(at(&c, "changes"))[0]).contains("(restored)"),
            "{}", store::pyjson::dumps(&c));
    assert!(cue_rows(&db).contains(&(8500, 2, "Break".into())), "{:?}", cue_rows(&db));
    // still there: nothing to do, nothing to report
    let again = sync_cues(&lib, &["--dry-run"]);
    assert_eq!(again.code, 0, "{}", again.both());
    let c = at(at(&again.json(), "steps"), "cues").clone();
    assert!(int(at(&c, "cues_added")) == 0 && list(at(&c, "skipped")).is_empty(), "{}", store::pyjson::dumps(&c));
}

/// collection.nml with the first track gridded at 120 BPM from 0.5 s, hot cue A "Taken" at 2.5 s (a slot Drop holds
/// in Rekordbox), hot cue C "Outro" at 12.5 s and a memory cue (not a hot cue: not copied).
fn traktor_cues(lib: &Lib) {
    let text = std::fs::read_to_string(&lib.nml).unwrap();
    let tempo = "<TEMPO BPM=\"124.000000\" BPM_QUALITY=\"100.000000\"></TEMPO>";
    let cue = |name: &str, ty: i64, ms: f64, hot: i64| {
        format!("<CUE_V2 NAME=\"{name}\" DISPL_ORDER=\"0\" TYPE=\"{ty}\" START=\"{ms:.6}\" LEN=\"0.000000\" REPEATS=\"-1\" \
                 HOTCUE=\"{hot}\"></CUE_V2>\n")
    };
    let new = format!("<TEMPO BPM=\"120.000000\" BPM_QUALITY=\"100.000000\"></TEMPO>\n{}{}{}{}",
                      cue("AutoGrid", 4, 500.0, -1), cue("Taken", 0, 2500.0, 0), cue("Outro", 0, 12500.0, 2),
                      cue("Memory", 0, 9000.0, -1));
    assert!(text.contains(tempo));
    std::fs::write(&lib.nml, text.replacen(tempo, &new, 1)).unwrap();
}

#[test]
fn copies_hot_cues_from_traktor_into_free_slots() {
    let lib = library();
    let db = rb(&lib);
    traktor_cues(&lib);
    let in_place = |r: &Out| {
        assert_eq!(r.code, 0, "{}", r.both());
        let c = at(at(&r.json(), "steps"), "cues").clone();
        assert!(str_of(at(&c, "skipped")).contains("in place"), "{}", store::pyjson::dumps(&c));
    };
    in_place(&sync_cues(&lib, &["--dry-run"])); // without --copy: nothing to copy
    let r = lib.run(&["sync", "--copy", "--only", "cues", "--json"]);
    assert_eq!(r.code, 0, "{}", r.both());
    let c = at(at(&r.json(), "steps"), "cues").clone();
    assert!(int(at(&c, "cues_added")) == 1 && list(at(&c, "skipped")).is_empty(), "{}", store::pyjson::dumps(&c));
    let got = cue_rows(&db);
    assert!(got.iter().any(|q| (q.0, q.2.as_str()) == (12500, "Outro")) && got.iter().all(|q| q.2 != "Taken"), "{got:?}");
    in_place(&lib.run(&["sync", "--copy", "--only", "cues", "--dry-run", "--json"])); // already there
}

#[test]
fn write_cues_steps_over_a_cue_with_no_time() {
    // a djmdCue row with InMsec NULL on a planned track: write_cues raised (None + shift) while looking for the cue
    // to move (docs/notes/bugs.md)
    let lib = library();
    let db = make_master_db(&lib.tmp.0.join("notime"), &lib.files[..1], &[], Some(12000), &[
        Cue { content: "1", in_ms: None, out_ms: -1, kind: 1, comment: "no time" },
        cue("1", 2500, -1, 1, "Drop"),
    ]);
    grid_all(&db, 0.5);
    lib.choose_rekordbox(&db);
    let web = lib.web();
    approve(&web, &path0(&lib), r#"{"move": [{"hotcue": 0, "from_ms": 2500, "to_ms": 3000}]}"#);
    drop(web);
    let out = lib.cli(&["cues", "apply"]).json();
    assert!(at(&out, "changed").truthy(), "{}", store::pyjson::dumps(&out));
    let got: Vec<(i64, String)> = cue_rows(&db).into_iter().map(|q| (q.0, q.2)).collect();
    assert_eq!(got, [(3000, "Drop".into())]);
}
