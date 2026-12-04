//! The MP3 decoder offset (traktor.audio_offset) is kept in cache.db's audio_offset table until the file changes
//! (tests/test_offset_cache.py ported, docs/RUST-tests.md). pytest faked ffprobe and counted its calls; here the
//! files are real MP3 frames and the table is what's checked: a row is written only when the file is probed, so a
//! row changed by hand that stays as it is shows the probe was skipped.

mod common;
use common::*;
use std::path::{Path, PathBuf};

/// Silent MPEG-1 Layer III frames (128 kbit/s, 44.1 kHz, stereo: 417 bytes each); with `info`, the first is a
/// Xing "Info" frame as encoders write one (the decoder then starts a frame, 1152 samples, later).
fn write_mp3(path: &Path, info: bool) {
    let mut out = vec![];
    for k in 0..20 {
        let mut f = vec![0u8; 417];
        f[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
        if k == 0 && info {
            f[36..40].copy_from_slice(b"Info");
        }
        out.extend(f);
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, out).unwrap();
}

/// The library's collection.nml replaced by one of `files`, each with a beat grid (BPM and an AutoGrid marker), so
/// `grids check` looks at them all.
fn gridded_collection(lib: &Lib, files: &[PathBuf]) {
    let t = collection_nml(files, &[]).replace("</ENTRY>",
        "<CUE_V2 NAME=\"AutoGrid\" TYPE=\"4\" START=\"100.0\" LEN=\"0\" REPEATS=\"-1\" HOTCUE=\"-1\"></CUE_V2>\n</ENTRY>");
    std::fs::write(&lib.nml, t).unwrap();
}

/// {path: (size, mtime_ns, offset)} of cache.db's audio_offset.
fn rows(lib: &Lib) -> Vec<(String, (i64, i64, i64))> {
    let c = rusqlite::Connection::open(lib.data.join("cache.db")).unwrap();
    let mut q = c.prepare("SELECT path, size, mtime_ns, offset FROM audio_offset ORDER BY path").unwrap();
    q.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?)))).unwrap().map(Result::unwrap).collect()
}

fn row(lib: &Lib, f: &Path) -> (i64, i64, i64) {
    rows(lib).into_iter().find(|(p, _)| p == f.to_str().unwrap()).unwrap_or_else(|| panic!("no row for {}", f.display())).1
}

/// `grids check`: probes every gridded track's offset (its cache key holds it); the measuring itself may fail on
/// these silent frames, which doesn't matter here.
fn check(lib: &Lib) {
    lib.run(&["grids", "check", "--workers", "1"]);
}

#[test]
fn offset_kept_on_disk_until_file_changes() {
    let lib = library();
    let f = lib.music.join("a.mp3");
    write_mp3(&f, true);
    gridded_collection(&lib, std::slice::from_ref(&f));
    check(&lib);
    let (size, mtime, n) = row(&lib, &f);
    assert_eq!(n, 1152);

    // a new process (memory empty, disk kept): the row is used, not probed again (a probe would write 1152 back)
    let c = rusqlite::Connection::open(lib.data.join("cache.db")).unwrap();
    c.execute("UPDATE audio_offset SET offset = 7", []).unwrap();
    drop(c);
    check(&lib);
    assert_eq!(row(&lib, &f), (size, mtime, 7));

    // the file changed: probed again
    std::fs::File::options().write(true).open(&f).unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000)).unwrap();
    check(&lib);
    let (size2, mtime2, n2) = row(&lib, &f);
    assert_eq!((size2, n2), (size, 1152));
    assert_ne!(mtime2, mtime);
}

/// Five MP3s (one without an Info frame) and a WAV: one run stores each MP3's offset.
#[test]
fn warm_offsets_probes_each_once() {
    let lib = library();
    let mut files: Vec<PathBuf> = (0..5).map(|i| lib.music.join(format!("{i}.mp3"))).collect();
    for (i, f) in files.iter().enumerate() {
        write_mp3(f, i > 0);
    }
    let wav = lib.music.join("x.wav");
    std::fs::copy(&lib.files[0], &wav).unwrap(); // the offset only looks at the name: no decoder delay for these
    files.push(wav.clone());
    gridded_collection(&lib, &files);
    check(&lib);
    let got: Vec<i64> = files[..5].iter().map(|f| row(&lib, f).2).collect();
    assert_eq!(got, [0, 1152, 1152, 1152, 1152]);
    assert!(rows(&lib).iter().all(|(p, r)| p != wav.to_str().unwrap() || r.2 == 0));
}
