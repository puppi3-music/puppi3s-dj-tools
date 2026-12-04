//! Scan → tag → write into Traktor → undo, on the made-up library, as you'd run them (tests/test_traktor_write.py
//! ported, docs/RUST-tests.md). Not named traktor_write: its test binary (traktor_write-<hash>) was "Traktor" to the
//! running check (pgrep's traktor.*, tasklist's traktor*.exe) on Linux and Windows, so writes were refused or skipped.

mod common;
use common::*;
use std::collections::BTreeSet;

fn scanned(lib: &Lib) -> BTreeSet<String> {
    let con = lib.db();
    let mut st = con.prepare("SELECT path FROM tracks").unwrap();
    st.query_map([], |r| r.get::<_, String>(0)).unwrap().map(Result::unwrap).collect()
}

fn paths(files: &[std::path::PathBuf]) -> BTreeSet<String> {
    files.iter().map(|f| f.to_str().unwrap().to_string()).collect()
}

#[test]
fn scan_finds_the_tracks_traktor_has() {
    let lib = library();
    lib.scan();
    let got = scanned(&lib);
    assert_eq!(got, paths(&lib.files)); // the recording is left out (Traktor Settings.tsi)
    // Traktor's paths and the scan's are the same strings, so every track matches
    let in_nml: BTreeSet<String> = lib.entries().into_iter().map(|(p, _)| p).collect();
    assert!(got.is_subset(&in_nml));
}

#[test]
fn write_into_traktor_and_undo() {
    let lib = library_alone();
    if traktor_running() {
        eprintln!("skipped: Traktor is running on this computer");
        return;
    }
    let mut tk = FakeTraktor::new(&lib.tmp.0);
    lib.scan();
    lib.cli(&["tag", "--multi"]); // as the page's "Write genres into your files' tags"
    let nml = &lib.nml;
    let before = std::fs::read(nml).unwrap();

    let out = lib.cli(&["traktor", "--dry-run"]).json();
    assert_eq!(int(at(&out, "matched_scanned_tracks")), TRACKS.len() as i64);
    assert_eq!(int(at(&out, "genres_updated")), TRACKS.len() as i64);
    assert_eq!(int(at(&out, "colours_set")), TRACKS.len() as i64);
    assert_eq!(std::fs::read(nml).unwrap(), before);

    let out = lib.cli(&["traktor"]).json();
    assert_eq!(at(&out, "changed"), &Json::Bool(true));
    let after = lib.entries();
    for (f, (_, _, genre, colour)) in lib.files.iter().zip(TRACKS) {
        assert_eq!(attr(info_of(&after, f), "GENRE"), Some(genre));
        assert_eq!(attr(info_of(&after, f), "COLOR"), Some(traktor_colour(colour).to_string().as_str()));
    }
    assert_eq!(attr(info_of(&after, &lib.recording), "GENRE"), None);
    let text = std::fs::read_to_string(nml).unwrap();
    assert!(text.contains("東京 Night - ナイト.flac") && text.contains("Été")); // names kept, in UTF-8
    assert!(!text.contains("\r\n")); // Traktor writes LF; so do we
    let doc = library::xml::parse(text.as_bytes()).unwrap();
    let lists: BTreeSet<&str> = doc.iter(doc.root, "NODE").into_iter()
        .filter(|&n| doc.els[n].get("TYPE") == Some("SMARTLIST")).filter_map(|n| doc.els[n].get("NAME")).collect();
    for g in ["Deep House", "Progressive House", "Tech House", "Trance"] {
        assert!(lists.contains(g), "no smart playlist {g}: {lists:?}");
    }
    assert!(std::fs::read_dir(nml.parent().unwrap()).unwrap()
        .any(|e| e.unwrap().file_name().to_string_lossy().starts_with(BACKUP_PREFIX)));

    // Traktor open: every write and the undo refuse, and nothing changes
    let written = std::fs::read(nml).unwrap();
    tk.start();
    for args in [&["traktor"][..], &["traktor", "--undo"]] {
        let r = lib.run(args);
        assert!(r.code != 0 && r.both().contains("Traktor is running"), "{args:?}: {}", r.both());
    }
    assert_eq!(std::fs::read(nml).unwrap(), written);

    // closed again: the undo puts back the collection byte for byte
    tk.stop();
    lib.cli(&["traktor", "--undo"]);
    assert_eq!(std::fs::read(nml).unwrap(), before);

    // Traktor saved the collection after our write: the undo refuses, --force (the page's "Undo anyway") restores
    lib.cli(&["traktor"]);
    let saved = String::from_utf8(std::fs::read(nml).unwrap()).unwrap()
        .replacen("MODIFIED_TIME=\"40000\"", "MODIFIED_TIME=\"40001\"", 1);
    std::fs::write(nml, saved).unwrap();
    let r = lib.run(&["traktor", "--undo"]);
    assert!(r.code != 0 && r.both().contains("--force"), "{}", r.both());
    lib.cli(&["traktor", "--undo", "--force"]);
    assert_eq!(std::fs::read(nml).unwrap(), before);
}

/// `traktor --genres-from-analysis` (the page's "only in Traktor"): the files' tags stay as they were.
#[test]
fn genres_only_in_traktor() {
    let lib = library();
    if traktor_running() {
        eprintln!("skipped: Traktor is running on this computer");
        return;
    }
    lib.scan();
    set_manual_genre(&lib, &lib.files[2], "My Own Genre"); // set by hand: goes in as typed
    let before = std::fs::read(&lib.nml).unwrap();
    let files: Vec<Vec<u8>> = lib.files.iter().map(|f| std::fs::read(f).unwrap()).collect();

    let out = lib.cli(&["traktor", "--genres-from-analysis"]).json();
    assert_eq!(int(at(&out, "genres_updated")), TRACKS.len() as i64);
    let after = lib.entries();
    assert_eq!(attr(info_of(&after, &lib.files[0]), "GENRE"), Some(TRACKS[0].2)); // both genres, as tag --multi picks them
    assert_eq!(attr(info_of(&after, &lib.files[1]), "GENRE"), Some(TRACKS[1].2));
    assert_eq!(attr(info_of(&after, &lib.files[2]), "GENRE"), Some("My Own Genre"));
    let now: Vec<Vec<u8>> = lib.files.iter().map(|f| std::fs::read(f).unwrap()).collect();
    assert!(now == files, "a file was touched");
    lib.cli(&["traktor", "--undo"]);
    assert_eq!(std::fs::read(&lib.nml).unwrap(), before);
}

/// A fresh library's first scan scores hype (it used to wait for `hype`, leaving the column empty); a scan with
/// nothing new leaves the scores as they are, unless there are none yet. Three tracks are too few to score (20), so
/// the scorer's "(hype not scored: …)" line shows each time it was asked (pytest counted calls of a stand-in).
#[test]
fn first_scan_scores_hype() {
    let lib = library();
    let asked = |o: &Out| o.err.contains("(hype not scored: Need at least 20 scanned tracks");
    let set = |lib: &Lib, v: Option<i64>| {
        let con = rusqlite::Connection::open(lib.data.join("collection.db")).unwrap();
        con.execute("UPDATE tracks SET hype = ?1", [v]).unwrap();
    };
    assert!(asked(&lib.scan()));
    set(&lib, Some(5));
    let o = lib.scan(); // nothing new and hype already there: left as it is
    assert!(!asked(&o), "{}", o.err);
    set(&lib, None);
    assert!(asked(&lib.scan())); // nothing new, but no hype yet: scored
}

/// collection.set_manual(path, "genre", value): the hand value in `manual`, the columns it replaced kept in `was`,
/// without holding it (`edit --genre` holds it too, and the writers then leave the track alone).
fn set_manual_genre(lib: &Lib, path: &std::path::Path, value: &str) {
    let con = rusqlite::Connection::open(lib.data.join("collection.db")).unwrap();
    let p = path.to_str().unwrap();
    con.execute("CREATE TABLE IF NOT EXISTS manual (path TEXT, field TEXT, value TEXT, was TEXT, at TEXT, \
                 PRIMARY KEY (path, field))", []).unwrap();
    let was: (Option<String>, Option<String>) = con
        .query_row("SELECT genre, my_genre FROM tracks WHERE path=?1", [p], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    let was = Json::List([was.0, was.1].into_iter().map(|v| v.map_or(Json::Null, Json::Str)).collect());
    con.execute("INSERT INTO manual VALUES (?1, 'genre', ?2, ?3, '2026-12-03 12:00')",
                [p, value, &store::pyjson::dumps(&was)]).unwrap();
    con.execute("UPDATE tracks SET genre=?1, my_genre=?1 WHERE path=?2", [value, p]).unwrap();
}

/// The tempo view loaded, then collection.nml moved (another computer, another folder): switching back finds it
/// through the collection chosen on the Setup tab, and the normal writers still see the view there.
#[test]
fn switch_back_after_the_collection_moved() {
    let lib = library();
    let folder = "Genres @165 (Track Analyzer)";
    let moved = lib.tmp.0.join("Traktor 4.4.2").join("collection.nml");
    std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
    let node = format!("<NODE TYPE=\"FOLDER\" NAME=\"{folder}\"><SUBNODES COUNT=\"0\"></SUBNODES></NODE>\n");
    let text = std::fs::read_to_string(&lib.nml).unwrap();
    let root = "<NODE TYPE=\"FOLDER\" NAME=\"$ROOT\"><SUBNODES COUNT=\"1\">";
    assert!(text.contains(root));
    std::fs::write(&moved, text.replacen(root, &format!("<NODE TYPE=\"FOLDER\" NAME=\"$ROOT\"><SUBNODES COUNT=\"2\">{node}"), 1))
        .unwrap();
    let gone = lib.tmp.0.join("gone").join("collection.nml");
    let state = Json::Object(vec![("bpm".into(), Json::Float(165.0)), ("collection".into(), Json::Str(gone.to_str().unwrap().into())),
                                  ("tracks".into(), Json::Object(vec![]))]);
    std::fs::create_dir_all(&lib.data).unwrap();
    std::fs::write(lib.data.join("tempo-loaded.json"), store::pyjson::dumps(&state)).unwrap();

    let r = lib.run(&["tempo", "native"]); // the found collection isn't the view's: says where to choose it
    assert!(r.code != 0 && r.both().contains("Setup tab"), "{}", r.both());

    let setting = Json::Object(vec![("traktor_collection".into(), Json::Str(moved.to_str().unwrap().into()))]);
    std::fs::write(lib.data.join("settings.json"), store::pyjson::dumps(&setting)).unwrap();
    let r = lib.run(&["traktor"]);
    assert!(r.code != 0 && r.both().contains("165 BPM view is loaded"), "{}", r.both());
    lib.cli(&["tempo", "native"]);
    assert!(!std::fs::read_to_string(&moved).unwrap().contains(folder));
    assert!(!lib.data.join("tempo-loaded.json").exists());
}

/// Traktor and Rekordbox are the source of truth: a track taken out of them goes, though its file is still there,
/// unless it's under a folder being scanned or an app that's here couldn't be read (1.5.0's #89,
/// test_track_taken_out_of_traktor_is_forgotten; its `colors apply` leg needs a trained colour model, so it isn't run).
#[test]
fn track_taken_out_of_traktor_is_forgotten() {
    let lib = library();
    let nml = lib.nml.to_str().unwrap();
    let traktor_scan = || lib.cli(&["scan", "--traktor", "--workers", "1", "--nml", nml]);
    traktor_scan();
    let taken_out = lib.files[0].to_str().unwrap().to_string();
    assert!(scanned(&lib).contains(&taken_out));
    let mut kept = lib.files[1..].to_vec();
    kept.push(lib.recording.clone());
    std::fs::write(&lib.nml, collection_nml(&kept, &lib.files[1..2])).unwrap();
    lib.cli(&["scan", lib.music.to_str().unwrap(), "--traktor", "--workers", "1", "--nml", nml]);
    assert!(scanned(&lib).contains(&taken_out)); // under the scanned folder: still a track of yours

    // Rekordbox chosen in Setup but its master.db can't be read: it may hold the track
    let db = lib.tmp.0.join("rekordbox").join("master.db");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    std::fs::write(&db, b"not a database").unwrap();
    let settings = lib.data.join("settings.json");
    std::fs::create_dir_all(&lib.data).unwrap();
    library::find::choose_database(&settings, Some(db.to_str().unwrap())).unwrap();
    let out = traktor_scan();
    assert!(out.err.contains("Scan: Rekordbox left out (Couldn't read Rekordbox's database"), "{}", out.err);
    assert!(out.err.contains("Keeping tracks that are in none of your DJ apps this time: Rekordbox couldn't be read"),
            "{}", out.err);
    assert!(scanned(&lib).contains(&taken_out));

    library::find::choose_database(&settings, None).unwrap();
    let out = traktor_scan();
    assert!(out.err.contains("Removed 1 entries for files that no longer exist or are no longer in your DJ apps"),
            "{}", out.err);
    let left = scanned(&lib);
    assert!(!left.contains(&taken_out) && lib.files[0].exists());
    assert!(paths(&lib.files[1..]).is_subset(&left));
}

/// A track on a drive that isn't plugged in stays in the scan; one whose drive is there but the file isn't goes.
#[cfg(windows)]
#[test]
fn unplugged_drive_keeps_its_tracks() {
    let lib = library();
    lib.scan();
    let free = "QRSTUVWXYZ".chars().find(|d| !std::path::Path::new(&format!("{d}:\\")).exists()).unwrap();
    let unplugged = format!("{free}:\\DJ\\Track on a USB stick.flac");
    let deleted = lib.music.parent().unwrap().join("elsewhere").join("deleted.flac"); // outside the scanned folder
    let deleted = deleted.to_str().unwrap().to_string();
    {
        let con = rusqlite::Connection::open(lib.data.join("collection.db")).unwrap();
        for p in [&unplugged, &deleted] {
            con.execute("INSERT INTO tracks (path, type) VALUES (?1, 'track')", [p]).unwrap();
        }
    }
    lib.scan();
    let left = scanned(&lib);
    assert!(left.contains(&unplugged)); // its drive isn't there: unplugged, kept
    assert!(!left.contains(&deleted)); // its drive is there, the file isn't: gone
}
