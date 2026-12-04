//! A made-up Rekordbox master.db (conftest.make_master_db ported): SQLCipher with Rekordbox's own key, the tables
//! as pyrekordbox declares them (`tests/fixtures/master-schema.sql`, dumped once from its models), one djmdContent
//! row per file. Columns Rekordbox fills that the tests don't need stay empty; the dates and the rb_* bookkeeping
//! columns are filled as pyrekordbox's models fill them.

use std::path::{Path, PathBuf};

use rusqlite::types::Value;

const SCHEMA: &str = include_str!("../fixtures/master-schema.sql");

/// A djmdCue row (ContentID = the file's index + 1).
pub struct Cue {
    pub content: &'static str,
    pub in_ms: Option<i64>,
    pub out_ms: i64,
    pub kind: i64,
    pub comment: &'static str,
}

pub fn cue(content: &'static str, in_ms: i64, out_ms: i64, kind: i64, comment: &'static str) -> Cue {
    Cue { content, in_ms: Some(in_ms), out_ms, kind, comment }
}

/// Rekordbox's time stamps: "2026-12-03 16:45:50.002 +00:00", and the *Updated columns' isoformat.
fn stamps() -> (String, String) {
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
    let (days, rest) = ((s.as_secs() / 86400) as i64, s.as_secs() % 86400);
    // civil-from-days (Howard Hinnant's), UTC
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    let hms = format!("{:02}:{:02}:{:02}", rest / 3600, rest / 60 % 60, rest % 60);
    let us = s.subsec_micros();
    (format!("{y:04}-{m:02}-{d:02} {hms}.{:03} +00:00", us / 1000), format!("{y:04}-{m:02}-{d:02} {hms}.{us:06}+00:00"))
}

/// master.db opened for writing, with Rekordbox's key.
pub fn rb_open(db: &Path) -> rusqlite::Connection {
    library::rekordbox::open(db, true).unwrap()
}

/// INSERT a row: the given columns, plus what pyrekordbox's models fill (dates, rb_* zero) where the table has them.
pub fn rb_insert(c: &rusqlite::Connection, table: &str, cols: &[(&str, Value)]) {
    let (stamp, iso) = stamps();
    let mut st = c.prepare(&format!("PRAGMA table_info(\"{table}\")")).unwrap();
    let have: Vec<String> = st.query_map([], |r| r.get::<_, String>(1)).unwrap().map(Result::unwrap).collect();
    assert!(!have.is_empty(), "no table {table}");
    let mut row: Vec<(String, Value)> = cols.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    for k in &have {
        if row.iter().any(|(n, _)| n == k) {
            continue;
        }
        let v = if k.ends_with("_at") || k.contains("date") {
            Value::Text(stamp.clone())
        } else if table == "djmdContent" && ["CueUpdated", "AnalysisUpdated", "TrackInfoUpdated"].contains(&k.as_str()) {
            Value::Text(iso.clone())
        } else if ["rb_data_status", "rb_local_data_status", "rb_local_deleted", "rb_local_synced", "rb_local_usn"]
            .contains(&k.as_str()) {
            Value::Integer(0)
        } else {
            continue;
        };
        row.push((k.clone(), v));
    }
    let names: Vec<String> = row.iter().map(|(k, _)| format!("\"{k}\"")).collect();
    let marks = vec!["?"; row.len()].join(",");
    let vals: Vec<Value> = row.into_iter().map(|(_, v)| v).collect();
    c.execute(&format!("INSERT INTO \"{table}\" ({}) VALUES ({marks})", names.join(",")), rusqlite::params_from_iter(vals))
        .unwrap();
}

pub fn text(s: &str) -> Value {
    Value::Text(s.to_string())
}

/// conftest.make_master_db: `folder/master.db` with one djmdContent row per file (ID = index + 1, the first with
/// the comment "my note"); colours: (row index, djmdColor ID); bpm: djmdContent.BPM (× 100) for every row.
pub fn make_master_db(folder: &Path, files: &[PathBuf], colours: &[(usize, i64)], bpm: Option<i64>, cues: &[Cue]) -> PathBuf {
    std::fs::create_dir_all(folder).unwrap();
    let path = folder.join("master.db");
    let _ = std::fs::remove_file(&path);
    std::fs::write(&path, b"").unwrap(); // an empty file is a new database: the key set on it encrypts it
    let c = rb_open(&path);
    c.execute_batch(SCHEMA).unwrap();
    c.execute_batch("BEGIN").unwrap();
    rb_insert(&c, "agentRegistry", &[("registry_id", text("localUpdateCount")), ("int_1", Value::Integer(100))]);
    // add_content needs both, as a real library has
    rb_insert(&c, "djmdMenuItems", &[("ID", text("1")), ("Class", Value::Integer(1)), ("Name", text("TRACK"))]);
    rb_insert(&c, "djmdDevice", &[("ID", text("1")), ("MasterDBID", text("1")), ("Name", text("this computer"))]);
    for (i, f) in files.iter().enumerate() {
        let colour = colours.iter().find(|x| x.0 == i).map_or(0, |x| x.1);
        rb_insert(&c, "djmdContent", &[
            ("ID", text(&(i + 1).to_string())), ("UUID", text(&format!("uuid-{}", i + 1))),
            ("FolderPath", text(f.to_str().unwrap())), ("Title", text(f.file_stem().unwrap().to_str().unwrap())),
            ("Commnt", text(if i == 0 { "my note" } else { "" })), ("ColorID", text(&colour.to_string())),
            ("BPM", bpm.map_or(Value::Null, Value::Integer)), ("SampleRate", Value::Integer(44100)),
        ]);
    }
    for (k, q) in cues.iter().enumerate() {
        rb_insert(&c, "djmdCue", &[
            ("ID", text(&(900 + k).to_string())), ("UUID", text(&format!("cue-{k}"))), ("ContentID", text(q.content)),
            ("InMsec", q.in_ms.map_or(Value::Null, Value::Integer)), ("OutMsec", Value::Integer(q.out_ms)),
            ("Kind", Value::Integer(q.kind)), ("Comment", text(q.comment)),
        ]);
    }
    c.execute_batch("COMMIT").unwrap();
    drop(c);
    path
}

/// The first column of each row of `sql` on master.db, as text ("" for NULL).
pub fn rb_query(db: &Path, sql: &str) -> Vec<Vec<String>> {
    let c = rb_open(db);
    let mut st = c.prepare(sql).unwrap();
    let n = st.column_count();
    st.query_map([], |r| {
        (0..n).map(|i| Ok(match r.get::<_, Value>(i)? {
            Value::Null => String::new(),
            Value::Integer(v) => v.to_string(),
            Value::Real(v) => v.to_string(),
            Value::Text(v) => v,
            Value::Blob(_) => "<blob>".into(),
        })).collect::<rusqlite::Result<Vec<String>>>()
    }).unwrap().map(Result::unwrap).collect()
}

/// Whether a real Rekordbox is running here (the tests that write then skip, as pytest did).
pub fn rekordbox_running() -> bool {
    if super::WINDOWS {
        let o = std::process::Command::new("tasklist").args(["/FO", "CSV", "/NH"]).output().unwrap();
        return String::from_utf8_lossy(&o.stdout).to_lowercase().contains("\"rekordbox.exe\"");
    }
    std::process::Command::new("pgrep").args(["-x", "rekordbox"]).output().map(|o| o.status.success()).unwrap_or(false)
}

impl super::Lib {
    /// Rekordbox chosen on the Setup tab, with this master.db (library.choose_app, rekordbox.choose_database).
    pub fn choose_rekordbox(&self, db: &Path) {
        let s = self.data.join("settings.json");
        std::fs::create_dir_all(&self.data).unwrap();
        library::find::choose_app(&s, "rekordbox").unwrap();
        library::find::choose_database(&s, Some(db.to_str().unwrap())).unwrap();
    }

    /// The tests' master.db in `tmp/rekordbox/`, holding the library's tracks.
    pub fn master_db(&self, colours: &[(usize, i64)], bpm: Option<i64>, cues: &[Cue]) -> PathBuf {
        make_master_db(&self.tmp.0.join("rekordbox"), &self.files, colours, bpm, cues)
    }

    /// The backups of master.db the app made (data/rekordbox-backups/).
    pub fn rb_backups(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(self.data.join("rekordbox-backups"))
            .map(|d| d.map(|e| e.unwrap().path()).collect()).unwrap_or_default();
        v.sort();
        v
    }
}

/// test_rekordbox_grids._dat: a minimal ANLZ .DAT with only a PQTZ grid, beat 1 at `t0` s, beat k at
/// tempos[k * len / n] BPM (pyrekordbox's AnlzFileHeader + AnlzTag as the test built them). Returns its bytes.
pub fn write_dat(path: &Path, t0: f64, tempos: &[f64], n: usize) -> Vec<u8> {
    let mut tag = b"PQTZ".to_vec();
    for v in [24u32, (24 + 8 * n) as u32, 0, 0x80000, n as u32] {
        tag.extend_from_slice(&v.to_be_bytes());
    }
    let mut t = t0;
    for k in 0..n {
        let bpm = tempos[k * tempos.len() / n];
        tag.extend_from_slice(&((k % 4 + 1) as u16).to_be_bytes());
        tag.extend_from_slice(&((bpm * 100.0).round() as u16).to_be_bytes());
        tag.extend_from_slice(&((t * 1000.0).round() as u32).to_be_bytes());
        t += 60.0 / bpm;
    }
    let mut d = b"PMAI".to_vec();
    for v in [28u32, (28 + tag.len()) as u32, 1, 0x10000, 0x10000, 0] {
        d.extend_from_slice(&v.to_be_bytes());
    }
    d.extend(tag);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, &d).unwrap();
    d
}

/// Track `id`'s ANLZ files are `dat` (AnalysisDataPath as Rekordbox writes it: from share/ beside master.db, with
/// a leading "/"), and it's 30 s long.
pub fn rb_anlz(db: &Path, id: &str, dat: &Path) {
    let rel = dat.strip_prefix(db.parent().unwrap().join("share")).unwrap();
    let rel = format!("/{}", rel.to_str().unwrap().replace('\\', "/"));
    rb_open(db).execute("UPDATE djmdContent SET AnalysisDataPath = ?1, Length = 30 WHERE ID = ?2", [rel.as_str(), id])
        .unwrap();
}

/// Every track in master.db gridded at 120 BPM from `t0` s (one .DAT each, in share/PIONEER/USBANLZ/).
pub fn grid_all(db: &Path, t0: f64) {
    let ids = rb_query(db, "SELECT ID FROM djmdContent");
    for r in ids {
        let dat = db.parent().unwrap().join("share/PIONEER/USBANLZ").join(&r[0]).join("ANLZ0000.DAT");
        write_dat(&dat, t0, &[120.0], 60);
        rb_anlz(db, &r[0], &dat);
    }
}
