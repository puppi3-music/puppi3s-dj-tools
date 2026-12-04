//! Grid fixes written into Rekordbox: the ANLZ grid and master.db cues moved by the approved shift, cue approvals
//! moved along, a grid with tempo changes left alone and listed, and the undo putting everything back
//! (tests/test_rekordbox_grids.py ported, docs/RUST-tests.md).

mod common;
use common::*;
use std::path::{Path, PathBuf};

struct Rb {
    db: PathBuf,
    dats: [PathBuf; 2],
    before: [Vec<u8>; 2],
    paths: [String; 2],
}

/// A master.db of the library's tracks at 120 BPM (the first with hot cue A at 2.5 s and a loop at 4.5-6.5 s),
/// ANLZ grids from 0.3 s on the first two tracks (the second with a tempo change to 124), Rekordbox chosen.
fn rb(lib: &Lib) -> Rb {
    let db = lib.master_db(&[], Some(12000), &[cue("1", 2500, -1, 1, "Drop"), cue("1", 4500, 6500, 0, "Loop")]);
    let root = db.parent().unwrap().join("share/PIONEER/USBANLZ");
    let dats = [root.join("a/1/ANLZ0000.DAT"), root.join("b/2/ANLZ0000.DAT")];
    let before = [write_dat(&dats[0], 0.3, &[120.0], 60), write_dat(&dats[1], 0.3, &[120.0, 124.0], 60)];
    for (i, d) in dats.iter().enumerate() {
        rb_anlz(&db, &(i + 1).to_string(), d);
    }
    lib.choose_rekordbox(&db);
    let paths = [lib.files[0].to_str().unwrap().to_string(), lib.files[1].to_str().unwrap().to_string()];
    Rb { db, dats, before, paths }
}

/// The first track's djmdCue rows: (InMsec, OutMsec), sorted.
fn cue_rows(db: &Path) -> Vec<(i64, i64)> {
    let mut v: Vec<(i64, i64)> = rb_query(db, "SELECT InMsec, OutMsec FROM djmdCue WHERE ContentID = '1'").into_iter()
        .map(|r| (r[0].parse().unwrap(), r[1].parse().unwrap())).collect();
    v.sort();
    v
}

fn dats_now(r: &Rb) -> [Vec<u8>; 2] {
    [std::fs::read(&r.dats[0]).unwrap(), std::fs::read(&r.dats[1]).unwrap()]
}

/// POST /api/grid/approve: gridfix.set_plan from the page; its answer (the track's grid reading).
fn approve(web: &Web, path: &str, shift: f64) -> Json {
    let (code, j) = web.post("/api/grid/approve", &body(vec![("path", Json::Str(path.into())), ("shift_ms", Json::Float(shift))]));
    assert_eq!(code, 200, "{}", store::pyjson::dumps(&j));
    j
}

fn grid(web: &Web, path: &str) -> Json {
    web.get(&format!("/api/grid?path={}", qs(path)))
}

fn name(p: &str) -> &str {
    Path::new(p).file_name().unwrap().to_str().unwrap()
}

#[test]
fn grid_fix_into_rekordbox_and_undo() {
    let lib = library();
    let r = rb(&lib);
    let [p1, p2] = &r.paths;
    let web = lib.web();
    assert!((num(at(&grid(&web, p1), "grid_ms")) - 300.0).abs() < 1e-6);
    approve(&web, p1, 20.0);
    approve(&web, p2, 20.0);
    // an approved cue plan on the first track, which must move with its grid
    let (code, j) = web.post("/api/cues/approve", &body(vec![("path", Json::Str(p1.clone())), ("plan", store::pyjson::loads(
        r#"{"add": [{"ms": 1000.0, "type": "cue", "hotcue": 1, "name": null}], "move": []}"#).unwrap())]));
    assert_eq!(code, 200, "{}", store::pyjson::dumps(&j));

    let prev = lib.cli(&["grids", "apply", "--dry-run"]).json();
    let show = store::pyjson::dumps(&prev);
    assert_eq!((int(at(&prev, "tracks")), int(at(&prev, "cues_moved"))), (1, 2), "{show}");
    let tc: Vec<&str> = list(at(&prev, "tempo_changes")).iter().map(str_of).collect();
    assert_eq!(tc, [name(p2)], "{show}");
    assert!(list(at(&prev, "skipped")).iter().any(|s| str_of(s).contains("tempo changes")), "{show}");
    assert!(dats_now(&r) == r.before && cue_rows(&r.db) == [(2500, -1), (4500, 6500)]);

    let out = lib.cli(&["grids", "apply"]).json();
    let show = store::pyjson::dumps(&out);
    assert!(at(&out, "changed").truthy() && int(at(&out, "tracks")) == 1, "{show}");
    assert!(str_of(at(&out, "undo")).contains("sync --undo"), "{show}");
    let g1 = grid(&web, p1);
    assert!((num(at(&g1, "grid_ms")) - 320.0).abs() < 1e-6, "{}", store::pyjson::dumps(&g1));
    assert!(std::fs::read(&r.dats[1]).unwrap() == r.before[1]); // the tempo-change track is untouched
    assert_eq!(cue_rows(&r.db), [(2520, -1), (4520, 6520)]);
    // written; the skipped one stays approved
    assert_eq!((at(&g1, "approved"), num(at(&grid(&web, p2), "approved"))), (&Json::Null, 20.0));
    let c1 = web.get(&format!("/api/cues?path={}", qs(p1)));
    let a = at(&c1, "approved");
    assert!(!at(a, "grid_changed").truthy(), "{}", store::pyjson::dumps(a)); // the approval's grid moved along
    assert_eq!(num(at(&list(at(a, "add"))[0], "ms")), 1020.0);

    let (code, u) = web.post("/api/grid/undo", "{}");
    assert_eq!((code, int(at(&u, "approvals_restored"))), (200, 1), "{}", store::pyjson::dumps(&u));
    assert!(dats_now(&r) == r.before && cue_rows(&r.db) == [(2500, -1), (4500, 6500)]);
    assert_eq!((num(at(&grid(&web, p1), "approved")), num(at(&grid(&web, p2), "approved"))), (20.0, 20.0));
    let a = at(&web.get(&format!("/api/cues?path={}", qs(p1))), "approved").clone();
    assert!(!at(&a, "grid_changed").truthy(), "{}", store::pyjson::dumps(&a)); // back on the 300 ms grid
    assert_eq!(num(at(&list(at(&a, "add"))[0], "ms")), 1000.0);
}

#[test]
fn grid_fix_skips_a_grid_changed_since_approval() {
    let lib = library();
    let r = rb(&lib);
    approve(&lib.web(), &r.paths[0], 20.0);
    write_dat(&r.dats[0], 0.31, &[120.0], 60); // Rekordbox analysed the track again since
    let out = lib.cli(&["grids", "apply", "--dry-run"]).json();
    assert_eq!(int(at(&out, "tracks")), 0, "{}", store::pyjson::dumps(&out));
    assert!(list(at(&out, "skipped")).iter().any(|s| str_of(s).contains("changed since you approved")),
            "{}", store::pyjson::dumps(&out));
}

#[test]
fn grid_fix_page_side_for_rekordbox() {
    // the page's preview: the chosen app's running state, and the tempo-change list for the dialog
    let lib = library_alone();
    if rekordbox_running() {
        eprintln!("skipped: Rekordbox is running on this computer");
        return;
    }
    let r = rb(&lib);
    let web = lib.web();
    for p in &r.paths {
        approve(&web, p, -10.0);
    }
    let mut app = FakeTraktor::rekordbox(&lib.tmp.0);
    app.start();
    let (code, out) = web.post("/api/grid/write", r#"{"dry_run": true}"#);
    app.stop();
    let show = store::pyjson::dumps(&out);
    assert_eq!(code, 200, "{show}");
    assert!(at(&out, "traktor_running").truthy() && int(at(&out, "tracks")) == 1, "{show}");
    let tc: Vec<&str> = list(at(&out, "tempo_changes")).iter().map(str_of).collect();
    assert_eq!(tc, [name(&r.paths[1])]);
    let js = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../resources/web/js/tracks.js")).unwrap();
    assert!(!js.contains("Writing grid fixes isn't available for Rekordbox")); // the button is on for Rekordbox
}

#[test]
fn page_undo_puts_back_rekordbox() {
    // the page's Undo after a write with Rekordbox chosen restores master.db (it restored Traktor's collection.nml)
    let lib = library();
    let r = rb(&lib);
    let web = lib.web();
    approve(&web, &r.paths[0], 20.0);
    assert!(at(&lib.cli(&["grids", "apply"]).json(), "changed").truthy());
    assert_eq!(cue_rows(&r.db), [(2520, -1), (4520, 6520)]);
    let nml = std::fs::read(&lib.nml).unwrap();
    let (code, out) = web.post("/api/cues/undo", "{}");
    assert_eq!(code, 200, "{}", store::pyjson::dumps(&out));
    assert!(at(&out, "restored_from").truthy() && str_of(at(&out, "collection")) == r.db.to_str().unwrap(),
            "{}", store::pyjson::dumps(&out));
    assert_eq!(cue_rows(&r.db), [(2500, -1), (4500, 6500)]);
    assert!(std::fs::read(&lib.nml).unwrap() == nml, "Traktor's collection changed");
}
