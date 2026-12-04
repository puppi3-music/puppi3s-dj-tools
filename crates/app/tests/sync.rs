//! `sync` (all writers in one go) and `sync --copy` into a made-up collection.nml and master.db: a preview writes
//! nothing, a sync writes, one undo puts the library back byte for byte (tests/test_sync.py ported,
//! docs/RUST-tests.md; text_tells_a_step_that_ran_from_a_skipped_one is a unit test in library/plans.rs,
//! rekordbox_backups_in_time_order one in library/rbwrite.rs).
//!
//! pytest gave every track a fixed hype score so the sync made two writes; three tracks are too few to score (20),
//! so here hype is set in collection.db, which the crates step reads: the second write is the crates step's.

mod common;
use common::*;
use std::path::{Path, PathBuf};

/// The made-up library scanned and tagged, hype 9 on every track (a "Peak" crate for the crates step).
fn scanned() -> Lib {
    let lib = library();
    lib.scan();
    lib.cli(&["tag", "--multi"]);
    let c = rusqlite::Connection::open(lib.data.join("collection.db")).unwrap();
    c.execute("UPDATE tracks SET hype = 9", []).unwrap();
    lib
}

fn sync(lib: &Lib, more: &[&str]) -> Json {
    let mut a = vec!["sync", "--json"];
    a.extend(more);
    lib.cli(&a).json()
}

fn step<'a>(j: &'a Json, s: &str) -> &'a Json {
    at(at(j, "steps"), s)
}

fn skipped(j: &Json, s: &str) -> String {
    match get(step(j, s), "skipped") {
        Some(Json::Str(m)) => m.clone(),
        _ => panic!("{s} not skipped: {}", store::pyjson::dumps(step(j, s))),
    }
}

/// The steps that wrote (made a backup), in order.
fn written(j: &Json) -> Vec<String> {
    match at(j, "steps") {
        Json::Object(o) => o.iter().filter(|(_, r)| get(r, "backup").is_some_and(Json::truthy)).map(|(k, _)| k.clone()).collect(),
        _ => panic!(),
    }
}

fn undone(j: &Json) -> Vec<String> {
    list(at(j, "undone")).iter().map(|s| str_of(s).to_string()).collect()
}

fn n(j: &Json, k: &str) -> i64 {
    int(at(j, k))
}

/// sync.run(dry_run=True), sync.run(), sync.undo() on the library at `path` (collection.nml or master.db).
fn check(lib: &Lib, path: &Path) -> Json {
    let before = std::fs::read(path).unwrap();
    let prev = sync(lib, &["--dry-run"]);
    assert!(at(&prev, "dry_run").truthy() && at(step(&prev, "genres"), "changed").truthy(), "{}", store::pyjson::dumps(&prev));
    skipped(&prev, "cues"); // nothing approved
    assert!(std::fs::read(path).unwrap() == before && get(&prev, "undo").is_none());

    let out = sync(lib, &[]);
    assert!(at(&out, "changed").truthy() && at(&out, "undo").truthy());
    assert!(std::fs::read(path).unwrap() != before);
    let w = written(&out);
    assert_eq!(w, ["genres", "crates"], "{}", store::pyjson::dumps(&out));

    let u = lib.cli(&["sync", "--undo"]).json();
    assert_eq!(undone(&u), w.iter().rev().cloned().collect::<Vec<_>>());
    assert!(std::fs::read(path).unwrap() == before);
    let again = lib.run(&["sync", "--undo"]);
    assert!(again.code != 0 && again.both().contains("No sync"), "{}", again.both());
    out
}

fn skip_if_running() -> bool {
    if traktor_running() || rekordbox_running() {
        eprintln!("skipped: Traktor or Rekordbox is running on this computer");
        return true;
    }
    false
}

#[test]
fn sync_traktor() {
    let lib = scanned();
    if skip_if_running() {
        return;
    }
    let out = check(&lib, &lib.nml);
    skipped(&out, "grids"); // nothing approved
}

#[test]
fn sync_rekordbox() {
    let lib = scanned();
    if skip_if_running() {
        return;
    }
    let db = lib.master_db(&[], None, &[]);
    lib.choose_rekordbox(&db);
    let out = check(&lib, &db);
    assert!(skipped(&out, "grids").contains("Nothing approved"));
}

/// The crates step's backup is setplan's (collection.nml.before-set-…): the undo used to look for traktor's only
/// and stopped ("Undo stopped: restored …, expected the sync's …").
#[test]
fn undo_puts_back_the_crates() {
    let lib = scanned();
    if skip_if_running() {
        return;
    }
    let before = std::fs::read(&lib.nml).unwrap();
    let out = sync(&lib, &["--only", "genres,crates"]);
    assert_eq!(written(&out), ["genres", "crates"]);
    assert!(str_of(at(step(&out, "crates"), "backup")).contains("collection.nml.before-set-"));
    assert_eq!(undone(&lib.cli(&["sync", "--undo"]).json()), ["crates", "genres"]);
    assert!(std::fs::read(&lib.nml).unwrap() == before);
}

#[test]
fn undo_refuses_after_the_app_changed_it() {
    let lib = scanned();
    if skip_if_running() {
        return;
    }
    sync(&lib, &[]);
    let t = std::fs::read_to_string(&lib.nml).unwrap();
    std::fs::write(&lib.nml, t + "\n").unwrap();
    let r = lib.run(&["sync", "--undo"]);
    assert!(r.code != 0 && r.both().contains("changed since"), "{}", r.both());
}

/// One track's file moved to a new folder, one new analysed file the DJ app doesn't list.
fn move_and_add(lib: &Lib) -> (PathBuf, PathBuf) {
    let dest = lib.music.join("Moved").join(lib.files[0].file_name().unwrap());
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    std::fs::rename(&lib.files[0], &dest).unwrap();
    let extra = lib.music.join("Extra").join("brand new.flac");
    std::fs::create_dir_all(extra.parent().unwrap()).unwrap();
    std::fs::copy(&lib.files[1], &extra).unwrap();
    lib.scan();
    (dest, extra)
}

#[test]
fn tracks_traktor() {
    let lib = scanned();
    if skip_if_running() {
        return;
    }
    // the made-up NML's FILESIZE is a stand-in; Traktor's is the real size in kB
    let kb = std::fs::metadata(&lib.files[0]).unwrap().len() / 1024;
    let t = std::fs::read_to_string(&lib.nml).unwrap().replace("FILESIZE=\"200\"", &format!("FILESIZE=\"{kb}\""));
    std::fs::write(&lib.nml, t).unwrap();
    let (dest, extra) = move_and_add(&lib);
    let before = std::fs::read(&lib.nml).unwrap();
    let prev = sync(&lib, &["--dry-run", "--only", "tracks"]);
    let tr = step(&prev, "tracks");
    assert!(n(tr, "relinked") == 1 && n(tr, "added") == 1, "{}", store::pyjson::dumps(tr));
    assert!(std::fs::read(&lib.nml).unwrap() == before);
    sync(&lib, &["--only", "tracks"]);
    let paths: Vec<String> = lib.entries().into_iter().map(|(p, _)| p).collect();
    assert!(paths.iter().all(|p| Path::new(p).exists()), "{paths:?}");
    assert!([&dest, &extra].iter().all(|f| paths.iter().any(|p| p == f.to_str().unwrap())), "{paths:?}");
    assert_eq!(collection_entries_of(&std::fs::read(&lib.nml).unwrap()), collection_entries_of(&before) + 1);
    skipped(&sync(&lib, &["--dry-run", "--only", "tracks"]), "tracks"); // nothing left to do
    lib.cli(&["sync", "--undo"]);
    assert!(std::fs::read(&lib.nml).unwrap() == before);
}

fn collection_entries_of(nml: &[u8]) -> usize {
    let t = String::from_utf8_lossy(nml);
    let k = t.find("<COLLECTION ENTRIES=\"").unwrap() + 21;
    t[k..k + t[k..].find('"').unwrap()].parse().unwrap()
}

/// Paths in master.db and how many of them are missing on disk.
fn rb_tracks(db: &Path) -> (Vec<String>, usize) {
    let p: Vec<String> = rb_query(db, "SELECT FolderPath FROM djmdContent").into_iter().map(|r| r[0].clone()).collect();
    let missing = p.iter().filter(|p| !Path::new(p.as_str()).exists()).count();
    (p, missing)
}

#[test]
fn tracks_rekordbox() {
    let lib = scanned();
    if skip_if_running() {
        return;
    }
    let db = lib.master_db(&[], None, &[]);
    move_and_add(&lib); // while Traktor is the app: its Recordings folder stays out of the scan
    lib.choose_rekordbox(&db);
    let out = sync(&lib, &["--only", "tracks"]);
    let tr = step(&out, "tracks");
    assert!(n(tr, "relinked") == 1 && n(tr, "added") == 1, "{}", store::pyjson::dumps(tr));
    let (paths, missing) = rb_tracks(&db);
    assert!(missing == 0 && paths.len() == lib.files.len() + 1, "{paths:?}");
    lib.cli(&["sync", "--undo"]);
    assert_eq!(rb_tracks(&db).1, 1);
}

/// A tiny mono WAV (10 ms of silence).
fn write_wav(f: &Path) {
    let data = vec![0u8; 882];
    let mut w = b"RIFF".to_vec();
    w.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    for v in [16u32, 1 | (1 << 16), 44100, 88200, 2 | (16 << 16)] {
        w.extend_from_slice(&v.to_le_bytes());
    }
    w.extend_from_slice(b"data");
    w.extend_from_slice(&(data.len() as u32).to_le_bytes());
    w.extend(data);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(f, w).unwrap();
}

/// Two loops saved as samples and one whose file is gone, as the page's saved_sample table lists them.
fn saved_samples(lib: &Lib, folder: &Path) -> Vec<PathBuf> {
    let files = vec![folder.join("A - Loop 1.wav"), folder.join("B - Loop 2.wav")];
    for f in &files {
        write_wav(f);
    }
    let c = rusqlite::Connection::open(lib.data.join("collection.db")).unwrap();
    c.execute("CREATE TABLE IF NOT EXISTS saved_sample (file TEXT PRIMARY KEY, src_name TEXT, start REAL, len REAL)", [])
        .unwrap();
    for f in files.iter().chain([&folder.join("Gone.wav")]) {
        c.execute("INSERT INTO saved_sample (file, src_name, start, len) VALUES (?1, 'x.flac', 1.0, 2.0)", [f.to_str().unwrap()])
            .unwrap();
    }
    files
}

fn sample_rows(lib: &Lib) -> Vec<String> {
    let c = rusqlite::Connection::open(lib.data.join("collection.db")).unwrap();
    let mut q = c.prepare("SELECT file FROM saved_sample ORDER BY file").unwrap();
    q.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
}

#[test]
fn samples_traktor() {
    let lib = scanned();
    if skip_if_running() {
        return;
    }
    let files = saved_samples(&lib, &lib.tmp.0.join("Samples"));
    let before = std::fs::read(&lib.nml).unwrap();
    let prev = sync(&lib, &["--dry-run", "--only", "samples"]);
    let s = step(&prev, "samples");
    assert!(n(s, "added") == 2 && n(s, "forgotten") == 1, "{}", store::pyjson::dumps(s));
    assert!(std::fs::read(&lib.nml).unwrap() == before);
    assert_eq!(sample_rows(&lib).len(), 3); // a preview forgets nothing
    let out = sync(&lib, &["--only", "samples"]);
    let s = step(&out, "samples");
    assert!(n(s, "added") == 2 && n(s, "relinked") == 0 && at(s, "backup").truthy(), "{}", store::pyjson::dumps(s));
    assert_eq!(sample_rows(&lib), files.iter().map(|f| f.to_str().unwrap().to_string()).collect::<Vec<_>>());
    assert!(std::fs::read_to_string(&lib.nml).unwrap().contains("A - Loop 1.wav"));
    assert!(skipped(&sync(&lib, &["--dry-run", "--only", "samples"]), "samples").contains("already in"));
    lib.cli(&["sync", "--undo"]);
    assert!(std::fs::read(&lib.nml).unwrap() == before);
}

/// Only "nothing to add" is worded as "already in": the library not found says so (it read "every saved sample is
/// already in Traktor" before).
#[test]
fn samples_and_copy_say_when_the_library_is_gone() {
    let lib = scanned();
    saved_samples(&lib, &lib.tmp.0.join("Samples"));
    std::fs::remove_file(&lib.nml).unwrap();
    let m = skipped(&sync(&lib, &["--dry-run", "--only", "samples"]), "samples");
    // on Linux the Traktor steps are skipped before the collection is looked for
    let said = if cfg!(target_os = "linux") { "Traktor doesn't run on Linux" } else { "collection.nml" };
    assert!(!m.contains("already in") && m.contains(said), "{m}");
    let db = lib.master_db(&[], None, &[]);
    lib.choose_rekordbox(&db);
    std::fs::remove_dir_all(db.parent().unwrap()).unwrap();
    let m = skipped(&sync(&lib, &["--dry-run", "--only", "samples"]), "samples");
    assert!(m.contains(&format!("{}, isn't there any more", db.display())), "{m}");
}

#[test]
fn samples_rekordbox() {
    let lib = scanned();
    if skip_if_running() {
        return;
    }
    let db = lib.master_db(&[], None, &[]);
    lib.choose_rekordbox(&db);
    saved_samples(&lib, &lib.tmp.0.join("Samples"));
    let sampler = lib.home.join("Music").join("rekordbox").join("Sampler");
    let prev = sync(&lib, &["--dry-run", "--only", "samples"]);
    assert_eq!(n(step(&prev, "samples"), "added"), 2);
    assert!(!sampler.exists());
    let out = sync(&lib, &["--only", "samples"]);
    assert_eq!(n(step(&out, "samples"), "added"), 2);
    let mut copies: Vec<String> = std::fs::read_dir(sampler.join("Track Analyzer loops")).unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    copies.sort();
    assert_eq!(copies, ["A - Loop 1.wav", "B - Loop 2.wav"]);
    lib.cli(&["sync", "--undo"]);
}

/// `scan --traktor` reads every DJ app: a track added in Traktor while Rekordbox is chosen still gets scanned; a
/// missing app is left out unless it's the chosen one.
#[test]
fn scan_reads_every_dj_app() {
    let lib = library();
    let only_rb = lib.music.join("Elsewhere").join("only in rekordbox.flac");
    write_flac(&only_rb, 330.0, 3.0);
    let db = make_master_db(&lib.tmp.0.join("rekordbox"), &[lib.files[1].clone(), lib.files[2].clone(), only_rb.clone()], &[],
                            None, &[]);
    lib.choose_rekordbox(&db);
    lib.cli(&["scan", "--traktor", "--workers", "1"]);
    let mut got: Vec<String> = lib.db().prepare("SELECT path FROM tracks WHERE type='track'").unwrap()
        .query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    got.sort();
    let mut want: Vec<String> = lib.files.iter().chain([&only_rb]).map(|f| f.to_str().unwrap().to_string()).collect();
    want.sort();
    assert_eq!(got, want);

    std::fs::remove_file(&lib.nml).unwrap(); // Traktor gone: left out while Rekordbox is chosen
    lib.cli(&["scan", "--traktor", "--workers", "1"]);
    library::find::choose_app(&lib.data.join("settings.json"), "traktor").unwrap();
    assert_ne!(lib.run(&["scan", "--traktor", "--workers", "1"]).code, 0);
}

/// Cue markers on the first ENTRY of collection.nml.
fn traktor_cues(lib: &Lib, cues: &str) {
    let t = std::fs::read_to_string(&lib.nml).unwrap();
    let k = t.find("</ENTRY>").unwrap();
    std::fs::write(&lib.nml, format!("{}{cues}{}", &t[..k], &t[k..])).unwrap();
}

fn cue_v2(name: &str, kind: i64, ms: f64, hot: i64) -> String {
    format!("<CUE_V2 NAME=\"{name}\" TYPE=\"{kind}\" START=\"{ms:.1}\" LEN=\"0\" REPEATS=\"-1\" HOTCUE=\"{hot}\"></CUE_V2>")
}

/// djmdCue rows with a time: (InMsec, Kind, Comment), sorted.
fn cue_rows(db: &Path) -> Vec<(i64, i64, String)> {
    let mut v: Vec<(i64, i64, String)> = rb_query(db, "SELECT InMsec, Kind, Comment FROM djmdCue WHERE InMsec IS NOT NULL")
        .into_iter().map(|r| (r[0].parse().unwrap(), r[1].parse().unwrap(), r[2].clone())).collect();
    v.sort();
    v
}

/// Traktor's hot cues go into a Rekordbox track that has no beat grid yet (no ANLZ files, e.g. just added by a
/// sync): cues are times, so they're written at once, at the same time (no MP3 shift for these FLACs).
#[test]
fn copy_cues_into_ungridded_rekordbox_track() {
    let lib = scanned();
    if skip_if_running() {
        return;
    }
    traktor_cues(&lib, &(cue_v2("AutoGrid", 4, 100.0, -1) + &cue_v2("Drop", 0, 2500.0, 2)));
    let db = lib.master_db(&[], None, &[]);
    lib.choose_rekordbox(&db);
    let out = sync(&lib, &["--copy", "--only", "cues"]);
    assert_eq!(n(step(&out, "cues"), "cues_added"), 1, "{}", store::pyjson::dumps(&out));
    assert_eq!(cue_rows(&db), [(2500, 3, "Drop".to_string())]);
}

/// A preview writes nothing, so a track the tracks step would add isn't in Rekordbox yet: the cue step's preview
/// still lists the Traktor cues it will copy into it.
#[test]
fn copy_cues_preview_counts_tracks_the_sync_adds() {
    let lib = scanned();
    traktor_cues(&lib, &(cue_v2("AutoGrid", 4, 100.0, -1) + &cue_v2("Drop", 0, 2500.0, 2) + &cue_v2("n.n.", 0, 4000.0, 3)));
    let db = make_master_db(&lib.tmp.0.join("rekordbox"), &lib.files[1..], &[], None, &[]); // the cued track not in it
    lib.choose_rekordbox(&db);
    let out = sync(&lib, &["--copy", "--dry-run", "--only", "tracks,cues"]);
    let tr = step(&out, "tracks");
    assert!(n(tr, "added") >= 1 && get(tr, "add_paths").is_none(), "{}", store::pyjson::dumps(tr));
    let c = step(&out, "cues");
    let changes: Vec<&str> = list(at(c, "changes")).iter().map(str_of).collect();
    assert!(changes[0].contains("added by this sync") && changes[1].contains("+  at"), "{changes:?}"); // "n.n.": no name
    assert!(n(c, "cues_added") == 2 && at(c, "changed").truthy(), "{}", store::pyjson::dumps(c));
}

/// The ANLZ .DAT's PQTZ beat times in ms.
fn beat_times(dat: &[u8]) -> Vec<u32> {
    let t = dat.windows(4).position(|w| w == b"PQTZ").unwrap();
    let u32_at = |i: usize| u32::from_be_bytes(dat[i..i + 4].try_into().unwrap());
    let (head, count) = (u32_at(t + 4) as usize, u32_at(t + 20) as usize);
    (0..count).map(|k| u32_at(t + head + 8 * k + 4)).collect()
}

/// Traktor's grid replaces Rekordbox's in an analysed track (PQTZ in its .DAT, BPM in master.db); a track with no
/// ANLZ files is only listed; the copy's undo puts the .DAT back byte for byte.
#[test]
fn copy_traktor_grid_into_rekordbox() {
    let lib = scanned();
    if skip_if_running() {
        return;
    }
    let t = std::fs::read_to_string(&lib.nml).unwrap();
    let k = t.find("</ENTRY>").unwrap();
    let t = format!("{}{}{}", &t[..k], cue_v2("AutoGrid", 4, 250.0, -1), &t[k..]);
    let k = t[k + 100..].find("</ENTRY>").unwrap() + k + 100;
    std::fs::write(&lib.nml, format!("{}{}{}", &t[..k], cue_v2("AutoGrid", 4, 80.0, -1), &t[k..])).unwrap();
    let db = lib.master_db(&[], Some(12500), &[]);
    lib.choose_rekordbox(&db);
    let dat = db.parent().unwrap().join("share/PIONEER/USBANLZ/abc/123/ANLZ0000.DAT");
    let before = write_dat(&dat, 0.3, &[125.0], 60);
    rb_anlz(&db, "1", &dat);
    let bpm = || rb_query(&db, "SELECT BPM FROM djmdContent WHERE ID = '1'")[0][0].clone();

    let prev = sync(&lib, &["--copy", "--dry-run", "--only", "grids"]);
    assert_eq!(n(step(&prev, "grids"), "tracks"), 1, "{}", store::pyjson::dumps(&prev));
    assert!(std::fs::read(&dat).unwrap() == before);
    let out = sync(&lib, &["--copy", "--only", "grids"]);
    let g = step(&out, "grids");
    assert!(n(g, "tracks") == 1 && list(at(g, "not_analysed")).len() == 1, "{}", store::pyjson::dumps(g));
    assert_eq!(bpm(), "12400");
    let times = beat_times(&std::fs::read(&dat).unwrap());
    assert!(times[0].abs_diff(250) <= 1 && *times.last().unwrap() <= 30000, "{:?}", &times[..3]);
    skipped(&sync(&lib, &["--copy", "--dry-run", "--only", "grids"]), "grids"); // already the same
    lib.cli(&["sync", "--undo", "--copy"]);
    assert!(std::fs::read(&dat).unwrap() == before);
    assert_eq!(bpm(), "12500");
}

/// Genre and colour on Traktor's first entry.
fn traktor_values(lib: &Lib, genre: &str, colour: i64) {
    let t = std::fs::read_to_string(&lib.nml).unwrap();
    std::fs::write(&lib.nml, t.replacen("FILESIZE=\"200\"", &format!("GENRE=\"{genre}\" COLOR=\"{colour}\" FILESIZE=\"200\""), 1))
        .unwrap();
}

/// Rekordbox's master.db as the one to copy from, Traktor staying the chosen app.
fn other_db(lib: &Lib, db: &Path) {
    library::find::choose_database(&lib.data.join("settings.json"), Some(db.to_str().unwrap())).unwrap();
}

/// (genre, colour ID) of the track at `f` in master.db.
fn rb_row(db: &Path, f: &Path) -> (String, String) {
    let r = rb_query(db, &format!("SELECT IFNULL(g.Name, ''), c.ColorID FROM djmdContent c LEFT JOIN djmdGenre g ON g.ID = c.GenreID \
                                   WHERE c.FolderPath = '{}'", f.to_str().unwrap().replace('\'', "''")));
    (r[0][0].clone(), r[0][1].clone())
}

/// Tracks Rekordbox lacks, Traktor's genre and colour, its playlist in a "From Traktor" folder; one undo for all
/// of it, separate from the sync's.
#[test]
fn copy_traktor_into_rekordbox() {
    let lib = scanned();
    if skip_if_running() {
        return;
    }
    traktor_values(&lib, "Techno", 3);
    let db = make_master_db(&lib.tmp.0.join("rekordbox"), &lib.files[..1], &[], None, &[]);
    lib.choose_rekordbox(&db);
    let before = std::fs::read(&db).unwrap();
    let prev = sync(&lib, &["--copy", "--dry-run"]);
    assert!(str_of(at(&prev, "from")) == "Traktor" && std::fs::read(&db).unwrap() == before);
    let tr = step(&prev, "tracks");
    assert_eq!(n(tr, "added"), lib.files.len() as i64 - 1, "{}", store::pyjson::dumps(tr)); // not the recording
    assert_eq!(n(tr, "recordings_left_out"), 1);
    assert_eq!(list(at(step(&prev, "playlists"), "changes")).iter().map(str_of).collect::<Vec<_>>(),
               ["From Traktor (Track Analyzer) / Chill: 2 tracks"]);
    let out = sync(&lib, &["--copy"]);
    assert!(n(step(&out, "genres"), "genres_changed") == 1 && n(step(&out, "colours"), "colours_changed") == 1,
            "{}", store::pyjson::dumps(&out));
    assert_eq!(store::pyjson::dumps(at(step(&out, "playlists"), "playlists")), "{\"Chill\": 2}");
    assert_eq!(rb_row(&db, &lib.files[0]), ("Techno".to_string(), "4".to_string())); // our 3 (Yellow) is Rekordbox's 4
    let mut names: Vec<String> = rb_query(&db, "SELECT Name FROM djmdPlaylist").into_iter().map(|r| r[0].clone()).collect();
    names.sort();
    assert_eq!(names, ["Chill", "From Traktor (Track Analyzer)"]);
    let again = sync(&lib, &["--copy", "--dry-run"]);
    for s in ["tracks", "genres", "colours"] {
        skipped(&again, s);
    }
    let r = lib.run(&["sync", "--undo"]); // the copy has its own undo
    assert!(r.code != 0 && r.both().contains("No sync"), "{}", r.both());
    lib.cli(&["sync", "--undo", "--copy"]);
    assert_eq!(rb_tracks(&db).0.len(), 1);
    let r = lib.run(&["sync", "--undo", "--copy"]);
    assert!(r.code != 0 && r.both().contains("No copy"), "{}", r.both());
}

/// The other way: Rekordbox's colour into Traktor (an empty Rekordbox genre erases nothing); undo is byte for byte.
#[test]
fn copy_rekordbox_into_traktor() {
    let lib = scanned();
    if skip_if_running() {
        return;
    }
    traktor_values(&lib, "House", 2);
    other_db(&lib, &lib.master_db(&[(0, 7)], None, &[])); // Rekordbox's 7 is our 5 (Blue)
    let before = std::fs::read(&lib.nml).unwrap();
    let out = sync(&lib, &["--copy", "--only", "genres,colours"]);
    skipped(&out, "genres");
    assert_eq!(str_of(at(&out, "from")), "Rekordbox");
    assert_eq!(n(step(&out, "colours"), "colours_changed"), 1);
    assert!(std::fs::read_to_string(&lib.nml).unwrap().contains("GENRE=\"House\" COLOR=\"5\""));
    lib.cli(&["sync", "--undo", "--copy"]);
    assert!(std::fs::read(&lib.nml).unwrap() == before);
}

/// A WAV in Rekordbox's sampler folder goes into Traktor (as it is) by the samples step, never the tracks step.
#[test]
fn copy_samples_rekordbox_into_traktor() {
    let lib = scanned();
    let wav = lib.home.join("Music/rekordbox/Sampler/OSC_SAMPLER/Kick.wav");
    std::fs::create_dir_all(wav.parent().unwrap()).unwrap();
    std::fs::write(&wav, b"RIFF0000WAVE").unwrap();
    let files: Vec<PathBuf> = lib.files.iter().cloned().chain([wav]).collect();
    other_db(&lib, &make_master_db(&lib.tmp.0.join("rekordbox"), &files, &[], None, &[]));
    let prev = sync(&lib, &["--copy", "--dry-run", "--only", "tracks,samples"]);
    skipped(&prev, "tracks");
    assert_eq!(n(step(&prev, "samples"), "added"), 1, "{}", store::pyjson::dumps(step(&prev, "samples")));
}

/// --nml: the slots free in that collection count, not in the one chosen on the Setup tab (a copy with --nml once
/// compared Rekordbox's cues against the chosen collection's).
#[test]
fn copy_cues_count_the_free_slots_of_the_collection_given() {
    let lib = scanned();
    let grid = cue_v2("AutoGrid", 4, 0.0, -1);
    let t = std::fs::read_to_string(&lib.nml).unwrap().replace("</ENTRY>", &format!("{grid}</ENTRY>"));
    let other = lib.tmp.0.join("other").join("collection.nml");
    std::fs::create_dir_all(other.parent().unwrap()).unwrap();
    std::fs::write(&other, &t).unwrap();
    std::fs::write(&lib.nml, &t).unwrap();
    traktor_cues(&lib, &cue_v2("Held", 0, 500.0, 0)); // slot 1 taken in the chosen collection
    let db = lib.master_db(&[], Some(12000), &[cue("1", 1000, -1, 1, "Drop")]); // a BPM: grids() skips a track without
    grid_all(&db, 0.0);
    other_db(&lib, &db);
    let c = step(&sync(&lib, &["--copy", "--dry-run", "--only", "cues"]), "cues").clone();
    assert!(get(&c, "cues_added").is_none_or(|v| int(v) == 0), "{}", store::pyjson::dumps(&c));
    let o = sync(&lib, &["--copy", "--dry-run", "--only", "cues", "--nml", other.to_str().unwrap()]);
    let c = step(&o, "cues");
    assert_eq!(n(c, "cues_added"), 1, "{}", store::pyjson::dumps(c));
    assert!(store::pyjson::dumps(at(c, "changes")).contains("Drop"));
}
