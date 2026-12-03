//! Writing into Rekordbox's master.db (genres, colours, hype, genre smart playlists, added tracks), the backup and
//! the undo, on a made-up SQLCipher master.db (tests/test_rekordbox_write.py ported, docs/RUST-tests.md;
//! colour_mapping is a unit test in rbsync.rs).

mod common;
use common::*;
use std::path::{Path, PathBuf};

const GENRE_FOLDER: &str = "Genres (Track Analyzer)";

/// A scanned, tagged library and a Rekordbox database holding its tracks (the first one coloured Aqua), chosen.
fn rb(lib: &Lib) -> PathBuf {
    lib.scan();
    lib.cli(&["tag", "--multi"]);
    let db = lib.master_db(&[(0, 6)], None, &[]);
    lib.choose_rekordbox(&db);
    db
}

/// (genre, colour ID, comment) of the track at `f`, as the app reads master.db.
fn row(db: &Path, f: &Path) -> (String, i64, String) {
    let rows = library::rekordbox::load(db).unwrap();
    let t = rows.tracks.iter().find(|t| matches!(&t[1].1, library::rekordbox::Val::Text(p) if p == f.to_str().unwrap()))
        .unwrap_or_else(|| panic!("{} not in master.db", f.display()));
    let text = |k: &str| match &t.iter().find(|x| x.0 == k).unwrap().1 {
        library::rekordbox::Val::Text(s) => s.clone(),
        _ => String::new(),
    };
    let colour = match t.iter().find(|x| x.0 == "color").unwrap().1 { library::rekordbox::Val::Int(c) => c, _ => panic!() };
    (text("genre"), colour, text("comment"))
}

fn sync(lib: &Lib, more: &[&str]) -> Json {
    let mut a = vec!["sync", "--only", "genres", "--json"];
    a.extend(more);
    lib.cli(&a).json()
}

fn step<'a>(j: &'a Json) -> &'a Json {
    at(at(j, "steps"), "genres")
}

/// The first track's Comment with a Hype in it, as `hype --traktor` writes (it needs 20 scored tracks): `edit
/// --hype` then changes it in Rekordbox.
fn seed_hype(db: &Path) {
    rb_open(db).execute("UPDATE djmdContent SET Commnt = 'my note · Hype 03' WHERE ID = '1'", []).unwrap();
}

/// A hand edit of the hype: one write into master.db.
fn hype(lib: &Lib, f: &Path, h: i64) -> Json {
    lib.cli(&["edit", f.to_str().unwrap(), "--hype", &h.to_string()]).json()
}

fn colour(lib: &Lib, f: &Path, c: &str) -> Json {
    lib.cli(&["edit", f.to_str().unwrap(), "--colour", c]).json()
}

fn playlist_names(db: &Path) -> Vec<String> {
    rb_query(db, "SELECT Name FROM djmdPlaylist").into_iter().map(|r| r[0].clone()).collect()
}

#[test]
fn dry_run_changes_nothing() {
    let lib = library();
    let db = rb(&lib);
    let before = std::fs::read(&db).unwrap();
    let j = sync(&lib, &["--dry-run"]);
    let g = step(&j);
    assert!(at(&j, "dry_run").truthy() && at(g, "changed").truthy(), "{}", store::pyjson::dumps(&j));
    assert_eq!(int(at(g, "genres_updated")), TRACKS.len() as i64);
    // Aqua is the user's own
    assert_eq!((int(at(g, "colours_kept")), int(at(g, "colours_set"))), (1, TRACKS.len() as i64 - 1));
    assert_eq!(std::fs::read(&db).unwrap(), before);
    assert!(lib.rb_backups().is_empty());
}

#[test]
fn write_then_undo_byte_for_byte() {
    let lib = library();
    let db = rb(&lib);
    seed_hype(&db);
    let before = std::fs::read(&db).unwrap();
    let j = sync(&lib, &[]);
    assert!(at(&j, "changed").truthy() && at(step(&j), "backup").truthy(), "{}", store::pyjson::dumps(&j));
    for (f, (_, _, genre, _)) in lib.files.iter().zip(TRACKS) {
        let g = row(&db, f).0;
        assert!(Some(&g) == tag(f, "genre").as_ref() || g == genre, "{g:?} for {}", f.display());
    }
    assert_eq!(row(&db, &lib.files[0]).1, 6); // the user's Aqua kept
    let names = playlist_names(&db);
    assert!(names.iter().any(|n| n == GENRE_FOLDER), "{names:?}");
    for s in list(at(step(&j), "smartlists")) {
        assert!(names.iter().any(|n| n == str_of(s)), "{} not among {names:?}", str_of(s));
    }
    // the same again: nothing to do, no new backup
    let again = sync(&lib, &[]);
    assert!(!at(&again, "changed").truthy() && get(step(&again), "backup").is_none(), "{}", store::pyjson::dumps(&again));
    assert_eq!(lib.rb_backups().len(), 1);

    let h = hype(&lib, &lib.files[0], 7);
    assert!(at(at(&h, "traktor"), "changed").truthy(), "{}", store::pyjson::dumps(&h));
    assert_eq!(row(&db, &lib.files[0]).2, "my note · Hype 07"); // your text kept
    colour(&lib, &lib.files[1], "Violet");
    assert_eq!(row(&db, &lib.files[1]).1, 8); // our Violet is Rekordbox's Purple

    for _ in 0..3 {
        // each write undone in turn, back to the very first file
        lib.cli(&["traktor", "--undo"]);
    }
    assert!(std::fs::read(&db).unwrap() == before, "master.db isn't as it was");
    let r = lib.run(&["traktor", "--undo"]);
    assert!(r.code != 0 && r.both().contains("No Puppi3"), "{}", r.both());
}

#[test]
fn undo_refuses_after_rekordbox_changed_the_database() {
    let lib = library();
    let db = rb(&lib);
    seed_hype(&db);
    hype(&lib, &lib.files[0], 5);
    {
        use std::io::Write;
        // as if Rekordbox saved something since
        std::fs::OpenOptions::new().append(true).open(&db).unwrap().write_all(b"\0").unwrap();
    }
    let r = lib.run(&["traktor", "--undo"]);
    assert!(r.code != 0 && r.both().contains("has changed since"), "{}", r.both());
    lib.cli(&["traktor", "--undo", "--force"]);
    assert_eq!(row(&db, &lib.files[0]).2, "my note · Hype 03");
}

#[test]
fn refuses_while_rekordbox_runs() {
    let lib = library_alone();
    if rekordbox_running() {
        eprintln!("skipped: Rekordbox is running on this computer");
        return;
    }
    let db = rb(&lib);
    sync(&lib, &[]); // a write to undo
    let before = std::fs::read(&db).unwrap();
    let mut app = FakeTraktor::rekordbox(&lib.tmp.0);
    app.start();
    for args in [&["sync", "--only", "genres"][..], &["hype", "--traktor", "--remove"], &["traktor", "--undo"]] {
        let r = lib.run(args);
        assert!(r.code != 0 && r.both().contains("Rekordbox is running"), "{}: {}", args.join(" "), r.both());
    }
    assert!(std::fs::read(&db).unwrap() == before);
    assert!(at(&sync(&lib, &["--dry-run"]), "dry_run").truthy()); // previews still work
    app.stop();
    // can't tell (a container): the page asks
    let r = lib.command(&["sync", "--only", "genres"]).env("TRACK_ANALYZER_CONTAINER", "1").output().unwrap();
    let both = format!("{}{}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
    assert!(!r.status.success() && both.contains("Quit Rekordbox"), "{both}");
    assert!(std::fs::read(&db).unwrap() == before);
}

#[test]
fn backups_keep_ten() {
    let lib = library();
    let _db = rb(&lib);
    for k in 0..11 {
        colour(&lib, &lib.files[1], ["Red", "Orange"][k % 2]);
    }
    assert_eq!(lib.rb_backups().len(), 10, "{:?}", lib.rb_backups());
}

#[test]
fn hand_edit_goes_to_rekordbox_when_chosen() {
    // a colour/genre edit in a track's panel writes master.db (one backup), not Traktor's collection.nml; the key
    // stays in the analyzer
    let lib = library();
    let db = rb(&lib);
    let p = lib.files[1].to_str().unwrap();
    let nml = std::fs::read(&lib.nml).unwrap();
    let j = lib.cli(&["edit", p, "--colour", "Blue", "--genre", "Techno", "--key", "8A"]).json();
    let t = at(&j, "traktor");
    assert!(at(t, "changed").truthy() && at(t, "backup").truthy(), "{}", store::pyjson::dumps(&j));
    let fields: Vec<&str> = list(at(t, "changed_fields")).iter().map(str_of).collect();
    assert_eq!(fields, ["ColorID", "Genre"]);
    assert!(get(t, "key").is_some());
    let (genre, colour, _) = row(&db, &lib.files[1]);
    assert_eq!((genre.as_str(), colour), ("Techno", 7)); // our Blue is Rekordbox's Blue (7)
    assert!(std::fs::read(&lib.nml).unwrap() == nml, "Traktor's collection changed");
    let again = lib.cli(&["edit", p, "--colour", "Blue"]).json(); // already so: no write, no backup
    assert!(!at(at(&again, "traktor"), "changed").truthy(), "{}", store::pyjson::dumps(&again));
    assert_eq!(lib.rb_backups().len(), 1);
}

const XML_HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n\r\n<MASTER_PLAYLIST Version=\"3.0.0\" AutomaticSync=\"0\">\r\n  \
                        <PRODUCT Name=\"rekordbox\" Version=\"7.2.18\" Company=\"Pioneer DJ\"/>\r\n  <PLAYLISTS>\r\n";

#[test]
fn sync_replaces_smartlists_missing_from_the_playlist_file() {
    // Rekordbox 7 leaves playlists out of masterPlaylists6.xml: replacing the genre folder must not fail on them
    // (pyrekordbox raised "Playlist with ID ... not found" and the whole sync failed; docs/notes/bugs.md)
    let lib = library();
    let db = rb(&lib);
    let xml = db.parent().unwrap().join("masterPlaylists6.xml");
    std::fs::write(&xml, format!("{XML_HEAD}  </PLAYLISTS>\r\n</MASTER_PLAYLIST>\r\n")).unwrap();
    let first = sync(&lib, &[]);
    assert!(at(&first, "changed").truthy() && !list(at(step(&first), "smartlists")).is_empty());
    let folder = rb_query(&db, &format!("SELECT ID FROM djmdPlaylist WHERE Name = '{GENRE_FOLDER}'"));
    let id: i64 = folder[0][0].parse().unwrap();
    let text = std::fs::read_to_string(&xml).unwrap();
    assert!(text.contains(&format!("Id=\"{id:X}\"")), "{text}");
    // the smart playlists dropped from the file, and one rule changed so the folder is made again
    let kids = regex::Regex::new(&format!(r#"\n\s*<NODE[^>]*ParentId="{id:X}"[^>]*/>"#)).unwrap();
    std::fs::write(&xml, kids.replace_all(&text, "").as_ref()).unwrap();
    rb_open(&db).execute("UPDATE djmdPlaylist SET SmartList = '' WHERE ID = (SELECT ID FROM djmdPlaylist WHERE ParentID = ?1 \
                          ORDER BY ID LIMIT 1)", [id.to_string()]).unwrap();
    let again = sync(&lib, &[]);
    assert!(at(&again, "changed").truthy(), "{}", store::pyjson::dumps(&again));
    assert!(str_of(at(step(&again), "smartlist_folder")).contains("replaced"), "{}", store::pyjson::dumps(&again));
    assert_eq!(playlist_names(&db).iter().filter(|n| *n == GENRE_FOLDER).count(), 1);
}

#[test]
fn writes_bump_the_update_count() {
    // every write moves Rekordbox's localUpdateCount on, so Rekordbox sees the rows as changed (pyrekordbox's
    // tracking left off after a failed write bumped none; docs/notes/bugs.md)
    let lib = library();
    let db = rb(&lib);
    let usn = || -> i64 {
        rb_query(&db, "SELECT int_1 FROM agentRegistry WHERE registry_id = 'localUpdateCount'")[0][0].parse().unwrap()
    };
    let before = usn();
    assert!(at(at(&colour(&lib, &lib.files[1], "Red"), "traktor"), "changed").truthy());
    assert!(usn() > before);
}

#[test]
fn added_tracks_dated_by_the_write() {
    // sync's tracks step dates its new rows by the write (DateCreated, StockDate), not the wall clock
    let lib = library();
    lib.scan();
    let db = make_master_db(&lib.tmp.0.join("rekordbox"), &lib.files[..2], &[], None, &[]);
    lib.choose_rekordbox(&db);
    let new = &lib.files[2];
    // 2001-02-03 12:00 UTC: the same day in every zone but the furthest east
    let r = lib.command(&["sync", "--only", "tracks", "--json"]).env("TRACK_ANALYZER_REKORDBOX_CLOCK", "981201600,5")
        .output().unwrap();
    let out = String::from_utf8_lossy(&r.stdout).to_string();
    assert!(r.status.success(), "{out}{}", String::from_utf8_lossy(&r.stderr));
    let j = store::pyjson::loads(&out).unwrap();
    assert_eq!(int(at(at(at(&j, "steps"), "tracks"), "added")), 1, "{out}");
    let got = rb_query(&db, &format!("SELECT DateCreated, StockDate, FileSize FROM djmdContent WHERE FolderPath = '{}'",
                                     new.to_str().unwrap().replace('\\', "/")));
    let size = std::fs::metadata(new).unwrap().len().to_string();
    assert_eq!(got, vec![vec!["2001-02-03".to_string(), "2001-02-03".to_string(), size]]);
}

#[test]
fn read_leaves_no_wal_files() {
    // a read of a WAL-mode master.db leaves no -wal or -shm beside it (Rust's read-only connection did, and the
    // next write's backup took them along)
    let lib = library();
    let db = lib.master_db(&[], None, &[]);
    rb_open(&db).pragma_update(None, "journal_mode", "WAL").unwrap();
    lib.choose_rekordbox(&db);
    lib.run(&["cues", "show"]);
    let mut names: Vec<String> = std::fs::read_dir(db.parent().unwrap()).unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string()).filter(|n| n.starts_with("master.db")).collect();
    names.sort();
    assert_eq!(names, ["master.db"]);
}

/// test_rekordbox_write.py's write_hype counts (2 Comments changed, 1 of them keeping your own text), through
/// `hype --traktor --remove`: `hype` scores 20 tracks or none, and taking the Hype out counts as writing it does.
#[test]
fn hype_counts_comments_and_your_text() {
    let lib = library();
    let db = rb(&lib);
    seed_hype(&db); // the first: "my note · Hype 03"
    rb_open(&db).execute("UPDATE djmdContent SET Commnt = 'Hype 05' WHERE ID = '2'", []).unwrap();
    let j = lib.cli(&["hype", "--traktor", "--remove", "--json"]).json();
    assert!(int(at(&j, "comment_updated")) == 2 && int(at(&j, "kept_your_text")) == 1, "{}", store::pyjson::dumps(&j));
    assert_eq!(row(&db, &lib.files[0]).2, "my note");
}
