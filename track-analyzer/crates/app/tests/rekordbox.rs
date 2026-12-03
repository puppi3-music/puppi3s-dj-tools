//! The DJ-app switch and choosing Rekordbox's database on the page, on a made-up master.db (tests/test_rekordbox.py's
//! check_database, app_switch and page_switches_app_and_database ported, docs/RUST-tests.md; its plain-rows cases
//! are unit tests beside the code).

mod common;
use common::*;

#[test]
fn page_switches_app_and_database() {
    let lib = library();
    let mut files = lib.files.clone();
    files.push(lib.music.join("gone.flac")); // in Rekordbox, not on disk
    let db = make_master_db(&lib.tmp.0.join("rekordbox"), &files, &[], None, &[]);
    let web = lib.web();
    let (code, _) = web.post("/api/dj-app", r#"{"app": "serato"}"#);
    assert_ne!(code, 200);
    let (code, j) = web.post("/api/dj-app", r#"{"app": "rekordbox"}"#);
    assert_eq!((code, store::pyjson::dumps(&j)), (200, r#"{"app": "rekordbox"}"#.to_string()));

    // rekordbox.check_database: a folder without master.db, another file, then the folder (quoted, as pasted)
    let empty = lib.tmp.0.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let body = |p: &str| store::pyjson::dumps(&Json::Object(vec![("path".into(), Json::Str(p.into()))]));
    assert_ne!(web.post("/api/rekordbox/database", &body(empty.to_str().unwrap())).0, 200);
    let other = db.parent().unwrap().join("other.db");
    std::fs::write(&other, b"").unwrap();
    let (code, j) = web.post("/api/rekordbox/database", &body(other.to_str().unwrap()));
    assert_ne!(code, 200);
    assert!(store::pyjson::dumps(&j).contains("isn't Rekordbox's database"), "{}", store::pyjson::dumps(&j));
    let folder = db.parent().unwrap().to_str().unwrap();
    let (code, j) = web.post("/api/rekordbox/database", &body(&format!("\"{folder}\"")));
    assert_eq!(code, 200);
    assert_eq!(str_of(at(&j, "database")), db.to_str().unwrap());

    // the Setup tab counts Rekordbox's tracks on disk and the ones missing
    let st = web.get("/api/setup");
    let rb = at(at(&st, "dj_app"), "rekordbox");
    assert_eq!((int(at(rb, "tracks")), int(at(rb, "missing"))), (3, 1), "{}", store::pyjson::dumps(rb));
    assert_eq!(str_of(at(rb, "database")), db.to_str().unwrap());

    // --nml is Traktor's: with Rekordbox chosen a collection.nml given is still read as Traktor's
    let r = lib.run(&["cues", "show", "Plain Track", "--nml", lib.nml.to_str().unwrap()]);
    assert!(!r.both().contains("not a database"), "{}", r.both());

    let (code, _) = web.post("/api/rekordbox/database", r#"{"auto": true}"#);
    assert_eq!(code, 200);
    let s = std::fs::read_to_string(lib.data.join("settings.json")).unwrap();
    assert!(!s.contains("rekordbox_database\": \"/"), "{s}"); // back to finding it on its own
    let (code, _) = web.post("/api/dj-app", r#"{"app": "traktor"}"#);
    assert_eq!(code, 200);
    assert_eq!(str_of(at(at(&web.get("/api/setup"), "dj_app"), "app")), "traktor");
}
