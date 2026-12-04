//! The Tracks tab (/api/tracks) on a tempo view (tests/test_view_missing.py ported, docs/RUST-tests.md).

mod common;
use common::*;

/// The note on a tempo view that's behind: tracks of the normal scan the view has no row for yet, counting only
/// those a view scan would add (a tempo to stretch from, the file there).
#[test]
fn view_missing_counts_what_a_view_scan_would_add() {
    let lib = library();
    lib.scan();
    let (in_view, no_bpm, traktor_bpm_only) = (&lib.files[0], &lib.files[1], &lib.files[2]);
    let new = lib.music.join("new.flac");
    std::fs::copy(in_view, &new).unwrap();
    let gone = lib.music.join("gone.flac");
    let c = rusqlite::Connection::open(lib.data.join("collection.db")).unwrap();
    for (p, bpm) in [(&new, 128.0), (&gone, 125.0)] {
        c.execute("INSERT INTO tracks (path, type, bpm) VALUES (?1, 'track', ?2)", rusqlite::params![p.to_str().unwrap(), bpm])
            .unwrap();
    }
    // the view's scan skips a track with no tempo to stretch from; Traktor's own BPM is one
    c.execute("UPDATE tracks SET bpm = NULL, traktor_bpm = NULL WHERE path = ?1", [no_bpm.to_str().unwrap()]).unwrap();
    c.execute("UPDATE tracks SET bpm = NULL, traktor_bpm = 140 WHERE path = ?1", [traktor_bpm_only.to_str().unwrap()]).unwrap();
    drop(c);

    let web = lib.web();
    let missing = || get(&web.get("/api/tracks?lib=at-145"), "view_missing").map(int);
    assert_eq!(missing(), Some(3)); // the view is empty (made by this first read): all but no_bpm and gone
    let view = rusqlite::Connection::open(lib.data.join("at-145").join("collection.db")).unwrap();
    view.execute("INSERT INTO tracks (path, type, bpm) VALUES (?1, 'track', 145)", [in_view.to_str().unwrap()]).unwrap();
    assert_eq!(missing(), Some(2)); // new and traktor_bpm_only
    for p in [&new, traktor_bpm_only] {
        view.execute("INSERT INTO tracks (path, type, bpm) VALUES (?1, 'track', 145)", [p.to_str().unwrap()]).unwrap();
    }
    assert_eq!(missing(), None); // none: no note
}
