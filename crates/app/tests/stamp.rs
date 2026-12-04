//! Traktor's MODIFIED stamp on a write (`stamp_if_unchanged`): file tags Traktor hasn't read block the stamp; ones it
//! already passed over don't (tests/test_stamp.py ported, docs/RUST-tests.md; stamp_key_orders_by_time is a unit
//! test in library/write.rs).

mod common;
use common::*;
use std::path::Path;

/// The entry's MODIFIED_DATE and MODIFIED_TIME as one stamp ("2026/11/2 40000").
fn entry_stamp(lib: &Lib, f: &Path) -> String {
    format!("{} {}", entry_attr(&lib.nml, f, "MODIFIED_DATE").unwrap(), entry_attr(&lib.nml, f, "MODIFIED_TIME").unwrap())
}

fn set_entry_stamp(lib: &Lib, f: &Path, date: &str, secs: &str) {
    let t = std::fs::read_to_string(&lib.nml).unwrap();
    let title = format!("TITLE=\"{}\"", esc(f.file_stem().unwrap().to_str().unwrap()));
    let at = t.find(&title).unwrap();
    let start = t[..at].rfind("<ENTRY ").unwrap();
    let head = &t[start..at];
    let new = format!("<ENTRY MODIFIED_DATE=\"{date}\" MODIFIED_TIME=\"{secs}\" {}", &head[head.find("LOCK=").unwrap()..]);
    std::fs::write(&lib.nml, format!("{}{new}{}", &t[..start], &t[at..])).unwrap();
}

/// A key tagger's comment Traktor doesn't show: while the file is newer than Traktor's entry, an edit's write
/// leaves the stamp (Traktor should read the file first); once Traktor's entry is the newer, the write stamps it.
#[test]
fn tagger_comment_blocks_only_while_file_is_newer() {
    let lib = library();
    if traktor_running() {
        eprintln!("skipped: Traktor is running on this computer");
        return;
    }
    lib.scan();
    let f = &lib.files[0];
    set_tag(f, "artist", "Test");
    set_tag(f, "comment", "08A - 126 - 7");
    let file = library::traktor::file_stamp(f.to_str().unwrap()).unwrap();
    let (date, secs) = file.split_once(' ').unwrap();
    let (y, md) = date.split_once('/').unwrap();
    let y: i64 = y.parse().unwrap();

    // the file changed after Traktor's entry: written, not stamped
    set_entry_stamp(&lib, f, &format!("{}/{md}", y - 1), secs);
    let old = entry_stamp(&lib, f);
    lib.cli(&["edit", f.to_str().unwrap(), "--colour", "Red"]);
    assert_eq!(attr(info_of(&lib.entries(), f), "COLOR"), Some("1"));
    assert_eq!(entry_stamp(&lib, f), old);

    // Traktor wrote the entry after the file changed and still has no comment: it won't read it again, so stamped
    set_entry_stamp(&lib, f, &format!("{}/{md}", y + 1), secs);
    lib.cli(&["edit", f.to_str().unwrap(), "--colour", "Blue"]);
    assert_eq!(attr(info_of(&lib.entries(), f), "COLOR"), Some("5"));
    assert_eq!(entry_stamp(&lib, f), file);
}
