//! tests/test_store.py's puts_and_reads, migration_from_an_old_file and recover_and_prune (docs/RUST-tests.md,
//! 15-7e2): crates/store on an in-memory SQLite (`testsql::Mem`; crates/store has no SQLite of its own), with what
//! Python's sqlite3 code wrote and read written in.

use crate::testsql::Mem;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use store::pyjson::{loads, Json};
use store::{Sql, Value};

const VER: &str = "v1";

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir(name: &str) -> Dir {
    let d = std::env::temp_dir().join(format!("djta-store-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Dir(d)
}

/// test_store.py's _files: 6 files in two folders (one with accents), each its own size and date.
fn files(d: &Path) -> Vec<String> {
    (0..6).map(|i| {
        let f = d.join(if i % 2 == 1 { "music" } else { "más música" }).join(format!("t{i}-ü.flac"));
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, vec![i as u8; 1000 + i]).unwrap();
        set_mtime(&f, 1_700_000_000 - i as u64 * 7);
        f.to_str().unwrap().to_string()
    }).collect()
}

fn set_mtime(f: &Path, secs: u64) {
    let t = SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
    std::fs::File::options().write(true).open(f).unwrap().set_modified(t).unwrap();
}

fn f32s(xs: &[f32]) -> Vec<u8> {
    xs.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn rows(m: &mut Mem, sql: &str) -> Vec<Vec<Value>> {
    m.query(sql, &[]).unwrap()
}

fn none() -> Result<Option<f64>, store::BoxError> {
    Ok(None)
}

#[test]
fn puts_and_reads() {
    let d = dir("puts");
    let fs = files(&d.0);
    let mut m = Mem::new("");
    store::ensure_schema(&mut m, VER).unwrap();
    assert_eq!(rows(&mut m, "PRAGMA user_version"), [[Value::Int(1)]]);
    let moods = loads(r#"{"aggressive": 0.5, "happy": 1e-05, "sad": 0.0001, "x": 1.0}"#).unwrap();
    for (i, f) in fs.iter().enumerate() {
        store::emb_put(&mut m, f, VER, 180.0 + i as f64 / 3.0, &f32s(&[i as f32; 4]), &f32s(&[0.5; 2])).unwrap();
        let instruments = if i % 3 > 0 { loads(r#"{"piano": 0.062, "voice": 0.5}"#).unwrap() } else { Json::Object(vec![]) };
        let extra = loads(r#"{"drop_lift_db": null, "intro_sec": 12.3, "approachability": 2.5e-07}"#).unwrap();
        let maest = (i != 4).then(|| f32s(&[1.0; 3]));
        store::deep_put(&mut m, f, VER, maest.as_deref(), &moods, Some(&instruments), (i % 2 == 1).then_some(&extra),
                        (i != 4).then(|| f32s(&[0.25; 2])).as_deref()).unwrap();
    }
    // a second put without MAEST keeps the one from before
    store::deep_put(&mut m, &fs[0], VER, None, &loads(r#"{"aggressive": 0.5}"#).unwrap(), None, None, None).unwrap();
    // what Python's json.dumps wrote, and NULL for no or empty instruments and extras
    let deep_row = |m: &mut Mem, f: &str| m.query("SELECT moods, instruments, extra, maest IS NULL FROM deep WHERE path=?",
                                                  &[Value::Text(f.into())]).unwrap();
    assert_eq!(rows(&mut m, "SELECT COUNT(*) FROM deep"), [[Value::Int(6)]]);
    assert_eq!(deep_row(&mut m, &fs[0]), [[Value::Text(r#"{"aggressive": 0.5}"#.into()), Value::Null, Value::Null, Value::Int(0)]]);
    assert_eq!(deep_row(&mut m, &fs[1]), [[Value::Text(r#"{"aggressive": 0.5, "happy": 1e-05, "sad": 0.0001, "x": 1.0}"#.into()),
        Value::Text(r#"{"piano": 0.062, "voice": 0.5}"#.into()),
        Value::Text(r#"{"drop_lift_db": null, "intro_sec": 12.3, "approachability": 2.5e-07}"#.into()), Value::Int(0)]]);
    assert_eq!(deep_row(&mut m, &fs[4])[0][3], Value::Int(1));
    // the reads
    let (dur, emb, styles) = store::emb_get(&mut m, &fs[2], VER, &mut none).unwrap().unwrap();
    assert_eq!((dur, emb, styles), (180.0 + 2.0 / 3.0, f32s(&[2.0; 4]), f32s(&[0.5; 2])));
    let (maest, mo, inst, ex) = store::deep_get(&mut m, &fs[0], VER, &mut none).unwrap().unwrap();
    assert_eq!((maest, mo, inst, ex), (Some(f32s(&[1.0; 3])), loads(r#"{"aggressive": 0.5}"#).unwrap(), None, None));
    assert_eq!(store::maest_get(&mut m, &fs[1], VER, &mut none).unwrap(), Some((f32s(&[0.25; 2]), f32s(&[1.0; 3]))));
    assert_eq!(store::maest_get(&mut m, &fs[4], VER, &mut none).unwrap(), None);
    let gone = d.0.join("gone.mp3");
    assert!(store::emb_get(&mut m, gone.to_str().unwrap(), VER, &mut none).unwrap().is_none());
    assert!(store::deep_get(&mut m, gone.to_str().unwrap(), VER, &mut none).unwrap().is_none());
}

#[test]
fn migration_from_an_old_file() {
    let d = dir("migration");
    let fs = files(&d.0);
    // a cache.db from before `ver`, instruments, extra and maest_styles
    let mut m = Mem::new("CREATE TABLE emb (k TEXT PRIMARY KEY, path TEXT, duration REAL, embedding BLOB, styles BLOB);
                          CREATE TABLE deep (k TEXT PRIMARY KEY, path TEXT, maest BLOB, moods TEXT);");
    for (i, f) in fs.iter().enumerate() {
        let k = if i % 2 == 1 { store::cache_key(f, VER).unwrap() } else { format!("stale{i}") };
        m.execute("INSERT INTO emb VALUES (?,?,?,?,?)", &[Value::Text(k.clone()), Value::Text(f.clone()), Value::Real(1.0),
                  Value::Blob(vec![0; 4]), Value::Blob(vec![0; 4])]).unwrap();
        m.execute("INSERT INTO deep VALUES (?,?,?,?)", &[Value::Text(k), Value::Text(f.clone()), Value::Null,
                  Value::Text("{}".into())]).unwrap();
    }
    store::ensure_schema(&mut m, VER).unwrap();
    assert_eq!(rows(&mut m, "PRAGMA user_version"), [[Value::Int(1)]]);
    let cols = |m: &mut Mem, t: &str| rows(m, &format!("PRAGMA table_info({t})")).into_iter().map(|r| r[1].clone()).collect::<Vec<_>>();
    let names = |xs: &[&str]| xs.iter().map(|x| Value::Text(x.to_string())).collect::<Vec<_>>();
    assert_eq!(cols(&mut m, "emb"), names(&["k", "path", "duration", "embedding", "styles", "ver"]));
    assert_eq!(cols(&mut m, "deep"), names(&["k", "path", "maest", "moods", "instruments", "extra", "maest_styles", "ver"]));
    assert_eq!(rows(&mut m, "SELECT name FROM sqlite_master WHERE type='index' AND name='ix_emb_path'").len(), 1);
    // `ver` filled in where the key still matches its file
    for t in ["emb", "deep"] {
        let v: Vec<Value> = rows(&mut m, &format!("SELECT ver FROM {t} ORDER BY rowid")).into_iter().map(|r| r[0].clone()).collect();
        let want: Vec<Value> = (0..6).map(|i| if i % 2 == 1 { Value::Text(VER.into()) } else { Value::Null }).collect();
        assert_eq!(v, want, "{t}");
    }
}

#[test]
fn recover_and_prune() {
    let d = dir("prune");
    let fs = files(&d.0);
    let mut m = Mem::new("");
    store::ensure_schema(&mut m, VER).unwrap();
    for (i, f) in fs.iter().enumerate() {
        store::emb_put(&mut m, f, VER, 180.0 + i as f64 / 3.0, &f32s(&[1.0]), &f32s(&[1.0])).unwrap();
        store::deep_put(&mut m, f, VER, None, &Json::Object(vec![]), None, None, None).unwrap();
    }
    let gone = d.0.join("gone.mp3").to_str().unwrap().to_string();
    let conflict = d.0.join("x.sync-conflict-1.mp3").to_str().unwrap().to_string();
    let nfd = fs[0].replace('á', "a\u{301}").replace('ú', "u\u{301}").replace('ü', "u\u{308}");
    assert_ne!(nfd, fs[0]);
    let t = |s: &str| Value::Text(s.into());
    for (k, path, ver) in [("old-ver", fs[1].as_str(), "other"), ("gone", &gone, VER), ("unplugged", "/Volumes/Off/x.mp3", VER),
                           ("older", fs[2].as_str(), VER)] {
        m.execute("INSERT INTO emb VALUES (?, ?, 1, x'00', x'00', ?)", &[t(k), t(path), t(ver)]).unwrap();
    }
    for (k, path) in [("nfd", nfd.as_str()), ("conflict", conflict.as_str())] {
        m.execute("INSERT INTO deep (k, path, moods, ver) VALUES (?, ?, '{}', ?)", &[t(k), t(path), t(VER)]).unwrap();
    }
    // a tag edit on files 3 and 4: new size and date, same audio. File 3's length is within 0.25 s of its row's
    // duration, file 4's isn't, so only 3 gets its row back under the new key
    for f in &fs[3..5] {
        let mut b = std::fs::read(f).unwrap();
        b.extend_from_slice(b"tag");
        std::fs::write(f, b).unwrap();
        set_mtime(Path::new(f), 1_700_000_100);
    }
    let got: Vec<bool> = fs.iter().enumerate().map(|(i, f)| {
        let mut length = || -> Result<Option<f64>, store::BoxError> { Ok(Some(180.0 + i as f64 / 3.0 + if i == 4 { 0.5 } else { 0.1 })) };
        store::emb_get(&mut m, f, VER, &mut length).unwrap().is_some()
    }).collect();
    assert_eq!(got, [true, true, true, true, false, true]);
    // file 3 put back as it was: its recovered row now has an old key again; file 4 keeps its old-key row
    for f in &fs[3..5] {
        let b = std::fs::read(f).unwrap();
        std::fs::write(f, &b[..b.len() - 3]).unwrap();
    }
    set_mtime(Path::new(&fs[3]), 1_700_000_000 - 21);
    let mut missing_for_good = |p: &str| -> Result<bool, store::BoxError> { Ok(!p.starts_with("/Volumes/")) };
    let mut never_read = |p: &str| -> Result<bool, store::BoxError> { Ok(p.contains("sync-conflict")) };
    let n = store::prune(&mut m, VER, &mut missing_for_good, &mut never_read).unwrap();
    let left = |m: &mut Mem, t: &str| rows(m, &format!("SELECT k FROM {t}")).into_iter().map(|r| match &r[0] {
        Value::Text(k) => k.clone(),
        _ => panic!(),
    }).collect::<Vec<_>>();
    let emb = left(&mut m, "emb");
    let deep = left(&mut m, "deep");
    // dropped: another version's row, a file gone for good, a file's older key next to its current one, an NFD
    // spelling of a path that has rows, a Syncthing conflict copy. Kept: the unplugged drive's
    for k in ["old-ver", "gone", "older"] {
        assert!(!emb.contains(&k.to_string()), "{k}");
    }
    assert!(emb.contains(&"unplugged".to_string()));
    assert!(!deep.contains(&"nfd".to_string()) && !deep.contains(&"conflict".to_string()));
    // file 3: its key is the one from before the edit again, which has no row now (the recovered row moved off it),
    // so its rows stay for recover_key; every file keeps one emb row
    for f in &fs {
        assert_eq!(m.query("SELECT COUNT(*) FROM emb WHERE path=?", &[t(f)]).unwrap(), [[Value::Int(1)]], "{f}");
    }
    assert_eq!(n, 5);
}
