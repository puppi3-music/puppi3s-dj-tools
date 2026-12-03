//! Commands on the made-up library that stop with a message or run on a fresh data folder (tests/test_cli.py,
//! test_cues_show.py, test_cues_scan_fresh.py and test_tempo_lexicon_rs.py's fresh-install case ported,
//! docs/RUST-tests.md).

mod common;
use common::*;

/// `analyze --out` into a folder that doesn't exist yet crashed with FileNotFoundError on the .part file; the folder
/// is made now, as scan's --csv does (docs/notes/bugs.md).
#[test]
fn analyze_out_makes_its_folder() {
    let lib = library();
    let out = lib.tmp.0.join("new").join("dir").join("a.json");
    lib.cli(&["analyze", lib.files[0].to_str().unwrap(), "--out", out.to_str().unwrap()]);
    let j = store::pyjson::loads(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!((str_of(at(&j, "type")), at(&j, "bpm")), ("track", &Json::Float(124.0)));
    let parts = std::fs::read_dir(out.parent().unwrap()).unwrap()
        .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".part")).count();
    assert_eq!(parts, 0);
}

/// A bad --offset was read only after the (hour-long) analysis; it stops the run before anything is decoded now
/// (docs/notes/bugs.md).
#[test]
fn bad_offset_stops_first() {
    let lib = library();
    let r = lib.run(&["analyze", lib.files[0].to_str().unwrap(), "--offset", "1:x"]);
    assert!(r.code != 0 && r.both().contains("--offset takes seconds"), "{}", r.both());
}

/// The made-up collection with Traktor's AutoGrid marker on the first track.
fn with_autogrid(lib: &Lib) {
    let text = std::fs::read_to_string(&lib.nml).unwrap();
    let title = format!("TITLE=\"{}\"", esc(lib.files[0].file_stem().unwrap().to_str().unwrap()));
    let at = text.find(&title).unwrap();
    let end = at + text[at..].find("</ENTRY>").unwrap();
    let cue = "<CUE_V2 NAME=\"AutoGrid\" DISPL_ORDER=\"0\" TYPE=\"4\" START=\"12.5\" LEN=\"0\" REPEATS=\"-1\" HOTCUE=\"0\"></CUE_V2>\n";
    std::fs::write(&lib.nml, format!("{}{cue}{}", &text[..end], &text[end..])).unwrap();
}

/// `cues show` on a track whose file can't be decoded: a plain message, as `cues scan` lists it, not a traceback
/// (docs/notes/bugs.md).
#[test]
fn cues_show_unreadable_file() {
    let lib = library();
    with_autogrid(&lib);
    let f = &lib.files[0];
    std::fs::write(f, b"not audio at all".repeat(64)).unwrap();
    let r = lib.run(&["cues", "show", f.file_stem().unwrap().to_str().unwrap(), "--nml", lib.nml.to_str().unwrap()]);
    let want = format!("Couldn't listen to {}: ", f.file_name().unwrap().to_str().unwrap());
    assert!(r.code != 0 && r.both().lines().any(|l| l.starts_with(&want)), "{}", r.both());
}

/// `cues scan` on a fresh data folder: cache.db has no `bars` or `wave` table yet, and the Rust side read `bars`
/// before making it, so the whole command went to Python (docs/notes/bugs.md).
#[test]
fn cues_scan_fresh_cache() {
    let lib = library();
    with_autogrid(&lib);
    lib.cli(&["cues", "scan"]);
}

/// A fresh install: no data folder yet. The tempo status (and the page's /api/libraries, which shares it) read the
/// folder for at-* views and failed with FileNotFoundError, so the launcher's page never answered.
#[test]
fn tempo_status_before_the_data_folder_exists() {
    let lib = library();
    assert!(!lib.data.exists());
    let out = lib.cli(&["tempo", "status"]).json();
    assert_eq!(at(&out, "views"), &Json::Object(vec![]));
    assert_eq!(str_of(at(&out, "loaded_in_traktor")), "normal (no tempo view)");
}
