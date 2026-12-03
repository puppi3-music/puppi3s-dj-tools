//! Rekordbox stage 4: set and crate playlists, History for tracklists and the learned arc, the tempo view's swap
//! (tests/test_rekordbox_sets.py ported, docs/RUST-tests.md; key_camelot_folded_minor is a unit test in
//! library/rekordbox.rs).

mod common;
use common::*;
use rusqlite::types::Value;
use std::path::{Path, PathBuf};

const SETS: &str = "Sets (Track Analyzer)";
const CRATES: &str = "Crates (Track Analyzer)";

/// A scanned, tagged library and a master.db of `files` (the first coloured 2, Rekordbox's Orange), chosen. With
/// `by_hand`, colours Green, Blue, Violet and hype 3, 5, 7 edited in (scoring hype needs 20 tracks; a colour set by
/// hand is held, so the tempo view leaves it).
fn rb(lib: &Lib, files: &[PathBuf], by_hand: bool) -> PathBuf {
    lib.scan();
    lib.cli(&["tag", "--multi"]);
    for (f, (c, h)) in lib.files.iter().zip([("Green", "3"), ("Blue", "5"), ("Violet", "7")]).filter(|_| by_hand) {
        lib.cli(&["edit", f.to_str().unwrap(), "--colour", c, "--hype", h, "--no-traktor"]);
    }
    let db = make_master_db(&lib.tmp.0.join("rekordbox"), files, &[(0, 2)], None, &[]);
    lib.choose_rekordbox(&db);
    db
}

/// {playlist name: (its folder's name, its tracks' paths in order)}.
fn playlists(db: &Path) -> Vec<(String, (Option<String>, Vec<String>))> {
    let lists = rb_query(db, "SELECT p.ID, p.Name, f.Name FROM djmdPlaylist p LEFT JOIN djmdPlaylist f ON f.ID = p.ParentID \
                              ORDER BY p.Seq");
    lists.into_iter().map(|r| {
        let songs = rb_query(db, &format!("SELECT c.FolderPath FROM djmdSongPlaylist s JOIN djmdContent c ON c.ID = s.ContentID \
                                           WHERE s.PlaylistID = '{}' ORDER BY s.TrackNo", r[0]));
        (r[1].clone(), ((!r[2].is_empty()).then(|| r[2].clone()), songs.into_iter().map(|s| s[0].clone()).collect()))
    }).collect()
}

fn playlist(db: &Path, name: &str) -> Option<(Option<String>, Vec<String>)> {
    playlists(db).into_iter().find(|p| p.0 == name).map(|p| p.1)
}

fn paths(j: &Json) -> Vec<String> {
    list(j).iter().map(|t| str_of(at(t, "path")).to_string()).collect()
}

#[test]
fn set_playlist_write_replace_remove() {
    let lib = library();
    let db = rb(&lib, &lib.files[..2], true); // the third track isn't in Rekordbox
    let set = |more: &[&str]| {
        let mut a = vec!["set", "--tracks", "3", "--traktor", "--name", "Friday", "--json"];
        a.extend(more);
        lib.cli(&a).json()
    };
    let dry = set(&["--dry-run"]);
    let planned = paths(at(&dry, "tracks"));
    assert_eq!(planned.len(), 3, "{}", store::pyjson::dumps(&dry));
    let in_rb: Vec<String> = planned.iter().filter(|p| **p != lib.files[2].to_str().unwrap()).cloned().collect();
    let t = at(&dry, "traktor");
    assert_eq!(int(at(at(t, "playlists"), "Friday")), 2, "{}", store::pyjson::dumps(t));
    assert!(playlist(&db, "Friday").is_none());

    let out = set(&[]);
    let t = at(&out, "traktor");
    let show = store::pyjson::dumps(t);
    assert!(at(t, "backup").truthy(), "{show}");
    // the summary line's keys (as Traktor's result has them), and the undo mark is master.db as it is now on disk
    assert_eq!((str_of(at(t, "playlist")), int(at(t, "tracks"))), (format!("{SETS} / Friday").as_str(), 2), "{show}");
    let missing: Vec<&str> = list(at(t, "not_in_traktor")).iter().map(str_of).collect();
    assert_eq!(missing, ["Plain Track.flac"], "{show}"); // no title tag: the file's name
    let mark = std::fs::read_to_string(Path::new(str_of(at(t, "backup"))).join("written-sha1")).unwrap();
    assert_eq!(mark, library::write::sha1_file(&db).unwrap());
    assert_eq!(playlist(&db, "Friday"), Some((Some(SETS.to_string()), in_rb)));

    let one = lib.cli(&["set", "--tracks", "1", "--traktor", "--name", "Friday", "--json"]).json();
    let t = at(&one, "traktor");
    assert!(at(t, "replaced").truthy(), "{}", store::pyjson::dumps(t));
    let want: Vec<String> = paths(at(&one, "tracks")).into_iter().filter(|p| p != lib.files[2].to_str().unwrap()).collect();
    assert_eq!(playlist(&db, "Friday").unwrap().1, want);

    lib.cli(&["set", "--remove", "Friday"]);
    assert!(playlist(&db, "Friday").is_none() && playlist(&db, SETS).is_none()); // the empty folder goes too
    let r = lib.run(&["set", "--remove", "Friday"]);
    assert!(r.code != 0 && r.both().contains("No playlist"), "{}", r.both());
}

#[test]
fn crates() {
    let lib = library();
    let db = rb(&lib, &lib.files, true);
    let out = lib.cli(&["crates", "--traktor", "--warmup-max-hype", "10", "--json"]).json();
    let mut n = 0;
    for c in list(at(&out, "crates")) {
        let tracks = paths(at(c, "tracks"));
        if tracks.is_empty() {
            continue;
        }
        n += 1;
        assert_eq!(playlist(&db, str_of(at(c, "crate"))), Some((Some(CRATES.to_string()), tracks)));
    }
    assert!(n > 0, "no crate with tracks: {}", store::pyjson::dumps(&out));
}

/// A playlist "Warmers" in Rekordbox (in a folder of the user's own) with these tracks (djmdContent IDs).
fn add_playlist(db: &Path, ids: &[&str]) {
    let c = rb_open(db);
    rb_insert(&c, "djmdPlaylist", &[("ID", text("500")), ("Seq", Value::Integer(1)), ("Name", text("My lists")),
                                    ("Attribute", Value::Integer(1)), ("ParentID", text("root"))]);
    rb_insert(&c, "djmdPlaylist", &[("ID", text("501")), ("Seq", Value::Integer(1)), ("Name", text("Warmers")),
                                    ("Attribute", Value::Integer(0)), ("ParentID", text("500"))]);
    for (n, id) in ids.iter().enumerate() {
        rb_insert(&c, "djmdSongPlaylist", &[("ID", text(&format!("sp{n}"))), ("PlaylistID", text("501")),
                                            ("ContentID", text(id)), ("TrackNo", Value::Integer(n as i64 + 1))]);
    }
}

#[test]
fn playlist_filter_reads_rekordbox() {
    // set/crates --playlist with Rekordbox chosen read Rekordbox's playlists (they read Traktor's collection)
    let lib = library();
    let db = rb(&lib, &lib.files, true);
    add_playlist(&db, &["3", "1"]);
    std::fs::rename(&lib.nml, lib.nml.with_extension("away")).unwrap(); // reading Traktor's collection would fail
    let out = lib.cli(&["set", "--playlist", "warmers", "--tracks", "2", "--json"]).json();
    let mut got = paths(at(&out, "tracks"));
    got.sort();
    let mut want = vec![lib.files[0].to_str().unwrap().to_string(), lib.files[2].to_str().unwrap().to_string()];
    want.sort();
    assert_eq!(got, want);
    let r = lib.run(&["set", "--playlist", "nope"]);
    assert!(r.code != 0 && r.both().contains("No Rekordbox playlist called 'nope'"), "{}", r.both());
}

/// A History playlist "2026-11-01" with these plays: (djmdContent ID, created_at or None).
fn add_history(db: &Path, plays: &[(&str, Option<&str>)]) {
    let c = rb_open(db);
    rb_insert(&c, "djmdHistory", &[("ID", text("h1")), ("Name", text("2026-11-01")), ("Attribute", Value::Integer(0)),
                                   ("ParentID", text("root")), ("DateCreated", text("2026-11-01"))]);
    for (n, (id, at)) in plays.iter().enumerate() {
        rb_insert(&c, "djmdSongHistory", &[("ID", text(&format!("s{n}"))), ("HistoryID", text("h1")), ("ContentID", text(id)),
                                           ("TrackNo", Value::Integer(n as i64 + 1)),
                                           ("created_at", at.map_or(Value::Null, text))]);
    }
}

fn histories(db: &Path) -> Vec<(String, Vec<library::mixes::HPlay>)> {
    library::mixes::rb_histories(&library::rekordbox::history_rows(db).unwrap(), cfg!(windows)).unwrap()
}

const DAY_US: i64 = 86_400_000_000;

#[test]
fn history_plays() {
    let lib = library();
    let db = make_master_db(&lib.tmp.0.join("rekordbox"), &lib.files, &[], None, &[]);
    add_history(&db, &[("2", Some("2026-11-01 22:00:00.000")), ("1", Some("2026-11-01 22:05:00.000"))]);
    let h = histories(&db);
    assert_eq!(h.len(), 1);
    let [a, b] = &h[0].1[..] else { panic!("{} plays", h[0].1.len()) };
    assert_eq!((a.path.as_deref(), b.path.as_deref()), (lib.files[1].to_str(), lib.files[0].to_str()));
    assert_eq!(a.start.rem_euclid(DAY_US), 22 * 3600 * 1_000_000); // started 22:00, local time as stored
    assert!(a.seconds == 300.0 && b.seconds > 0.0);
}

#[test]
fn history_play_before_a_row_without_a_time() {
    // a row without created_at gave the play before it 0 s, so it was never placed (docs/notes/bugs.md)
    let lib = library();
    let db = make_master_db(&lib.tmp.0.join("rekordbox"), &lib.files, &[], None, &[]);
    {
        let c = rb_open(&db);
        rb_insert(&c, "djmdKey", &[("ID", text("1")), ("ScaleName", text("8A")), ("Seq", Value::Integer(1))]);
        rb_insert(&c, "djmdKey", &[("ID", text("2")), ("ScaleName", text("Am")), ("Seq", Value::Integer(2))]);
        c.execute_batch("UPDATE djmdContent SET BPM = 12600, KeyID = ID WHERE ID IN ('1', '2')").unwrap();
    }
    add_history(&db, &[("1", Some("2026-11-01 22:00:00.000")), ("2", None), ("3", Some("2026-11-01 22:06:00.000"))]);
    let h = histories(&db);
    let [a, c] = &h[0].1[..] else { panic!("{} plays", h[0].1.len()) };
    assert_eq!((a.path.as_deref(), c.path.as_deref()), (lib.files[0].to_str(), lib.files[2].to_str()));
    assert!(a.seconds == 360.0 && c.seconds == 420.0, "{} {}", a.seconds, c.seconds);
    assert_eq!((a.key, a.bpm), (Some(("A", "minor")), Some(126.0)));
}

/// (Genre, ColorID, Commnt) of the first track in master.db.
fn first(db: &Path) -> Vec<String> {
    rb_query(db, "SELECT g.Name, c.ColorID, c.Commnt FROM djmdContent c LEFT JOIN djmdGenre g ON g.ID = c.GenreID \
                  WHERE c.ID = '1'").remove(0)
}

#[test]
fn tempo_view_swap_and_back() {
    let lib = library();
    let db = rb(&lib, &lib.files, false);
    lib.cli(&["tempo", "scan", "--bpm", "145", "--workers", "1"]);
    {
        // the view as test_rekordbox_sets gave it: the first track Techno, one colour warmer, hype 7; the others
        // nothing to change
        let c = rusqlite::Connection::open(lib.data.join("at-145").join("collection.db")).unwrap();
        c.execute("UPDATE tracks SET genre = NULL, hype = NULL, color_position = 2.0, native_color_position = 2.0", []).unwrap();
        let n = c.execute("UPDATE tracks SET genre = 'Techno', genre_2 = NULL, genre_3 = NULL, hype = 7, color_position = 3.0 \
                           WHERE path = ?1", [lib.files[0].to_str().unwrap()]).unwrap();
        assert_eq!(n, 1);
    }
    let before = first(&db);
    assert_eq!(before[1..], ["2", "my note"]);
    let out = lib.cli(&["tempo", "load", "--bpm", "145"]).json();
    let show = store::pyjson::dumps(&out);
    assert_eq!((int(at(&out, "genres_set")), int(at(&out, "colours_moved")), int(at(&out, "hype_set"))), (1, 1, 1), "{show}");
    let now = first(&db);
    assert_eq!(now[0], "Techno");
    assert_ne!(now[1], "2");
    assert!(now[2].contains("Hype 07"), "{now:?}");
    let back = lib.cli(&["tempo", "native"]).json();
    assert_eq!((int(at(&back, "restored")), int(at(&back, "kept_your_changes"))), (3, 0), "{}", store::pyjson::dumps(&back));
    assert_eq!(first(&db), before);
}
