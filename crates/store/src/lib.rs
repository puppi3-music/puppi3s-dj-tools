//! cache.db, the analysis cache, in the Python app's schema and byte for byte as it writes it (docs/RUST.md stage 4):
//! the `emb` table (EffNet's pooled embedding and style scores) and `deep` (MAEST's embedding and styles, moods,
//! instruments, extras), their keys, the migration of old files, the recovery of a key after a tag edit and the
//! pruning of rows nothing can reach.
//!
//! The SQL goes through [`Sql`]. While Python is the app's shell the Python module backs it with Python's own sqlite3
//! connection: other modules open cache.db with it too, and a second SQLite library in the same process on the same
//! file loses POSIX locks when either closes the file (sqlite.org/howtocorrupt.html, 2.2.1).
//!
//! The cache file and version are the caller's: the Python app swaps `CACHE_DB` and `CACHE_VERSION` for a tempo view.

pub mod pyjson;
pub mod settings;

use pyjson::Json;
use std::collections::{HashMap, HashSet};
use std::io;
use unicode_normalization::UnicodeNormalization;

/// A value bound to or read from SQL, as Python's sqlite3 module maps them.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl Value {
    fn text(&self) -> Option<&str> {
        match self {
            Value::Text(s) => Some(s),
            _ => None,
        }
    }

    /// A blob that is there and not empty (Python's `if row[0]`).
    fn blob(&self) -> Option<&[u8]> {
        match self {
            Value::Blob(b) if !b.is_empty() => Some(b),
            _ => None,
        }
    }

    fn real(&self) -> Option<f64> {
        match self {
            Value::Real(x) => Some(*x),
            Value::Int(i) => Some(*i as f64),
            _ => None,
        }
    }
}

pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// The SQL connection: statements in Python sqlite3's way (an implicit transaction opens before a write and lasts
/// until `commit`).
pub trait Sql {
    fn execute(&mut self, sql: &str, params: &[Value]) -> std::result::Result<(), BoxError>;
    fn query(&mut self, sql: &str, params: &[Value]) -> std::result::Result<Vec<Vec<Value>>, BoxError>;
    fn commit(&mut self) -> std::result::Result<(), BoxError>;
}

#[derive(Debug)]
pub enum Error {
    /// A file couldn't be read (its stat for the key).
    Io(io::Error),
    /// From the SQL connection or a callback (in the Python module: the Python exception).
    Backend(BoxError),
    /// A row that isn't what the Python app writes.
    Data(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Backend(e) => write!(f, "{e}"),
            Error::Data(e) => write!(f, "cache.db: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<BoxError> for Error {
    fn from(e: BoxError) -> Self {
        Error::Backend(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// `os.stat(path).st_mtime` as CPython makes it: whole seconds + nanoseconds × 1e-9 in a double (so a time just
/// under a whole second can round up to it, and `int()` of it then says the next second).
fn st_mtime(meta: &std::fs::Metadata) -> f64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.mtime() as f64 + meta.mtime_nsec() as f64 * 1e-9
    }
    #[cfg(windows)]
    {
        // CPython's FILE_TIME_to_time_t_nsec: 100 ns ticks since 1601
        use std::os::windows::fs::MetadataExt;
        let t = meta.last_write_time() as i64;
        let nsec = (t % 10_000_000) * 100;
        let sec = t / 10_000_000 - 11_644_473_600;
        sec as f64 + nsec as f64 * 1e-9
    }
}

/// The cache key of a file: sha1 of `"{version}|{path}|{size}|{int(st_mtime)}"` (`analysis._cache_key`). `path` is
/// the text Python's `str(Path)` gives.
pub fn cache_key(path: &str, version: &str) -> io::Result<String> {
    let meta = std::fs::metadata(path)?;
    let raw = format!("{version}|{path}|{}|{}", meta.len(), st_mtime(&meta).trunc() as i64);
    Ok(sha1_smol::Sha1::from(raw.as_bytes()).digest().to_string())
}

/// Creates the tables of a new file and brings an old one up to date (`analysis._db`): the columns added over time,
/// the path index, and (user_version 0 to 1) `ver` filled in on rows from before that column whose key still matches
/// their file.
pub fn ensure_schema(sql: &mut dyn Sql, version: &str) -> Result<()> {
    sql.execute(
        "CREATE TABLE IF NOT EXISTS emb (k TEXT PRIMARY KEY, path TEXT, duration REAL, embedding BLOB, styles BLOB, ver TEXT)",
        &[],
    )?;
    sql.execute(
        "CREATE TABLE IF NOT EXISTS deep (k TEXT PRIMARY KEY, path TEXT, maest BLOB, moods TEXT, instruments TEXT, \
         extra TEXT, maest_styles BLOB, ver TEXT)",
        &[],
    )?;
    let added: [(&str, &[(&str, &str)]); 2] = [
        ("emb", &[("ver", "TEXT")]),
        ("deep", &[("instruments", "TEXT"), ("extra", "TEXT"), ("maest_styles", "BLOB"), ("ver", "TEXT")]),
    ];
    for (table, cols) in added {
        let have: HashSet<String> = sql
            .query(&format!("PRAGMA table_info({table})"), &[])?
            .into_iter()
            .filter_map(|r| r.get(1).and_then(Value::text).map(str::to_owned))
            .collect();
        for (col, typ) in cols {
            if !have.contains(*col) {
                // caches from older versions; another worker may have added it first (that error is ignored)
                let _ = sql.execute(&format!("ALTER TABLE {table} ADD COLUMN {col} {typ}"), &[]);
            }
        }
    }
    sql.execute("CREATE INDEX IF NOT EXISTS ix_emb_path ON emb(path)", &[])?;
    let user_version = sql.query("PRAGMA user_version", &[])?;
    if matches!(user_version.first().and_then(|r| r.first()), Some(Value::Int(v)) if *v < 1) {
        for table in ["emb", "deep"] {
            let rows = sql.query(&format!("SELECT k, path FROM {table} WHERE ver IS NULL"), &[])?;
            for r in rows {
                let (Some(k), Some(path)) = (r[0].text(), r[1].text()) else { continue };
                if let Ok(key) = cache_key(path, version) {
                    if key == k {
                        sql.execute(&format!("UPDATE {table} SET ver=? WHERE k=?"),
                                    &[Value::Text(version.into()), Value::Text(k.into())])?;
                    }
                }
            }
        }
        sql.execute("PRAGMA user_version = 1", &[])?;
    }
    sql.commit()?;
    Ok(())
}

/// The audio length of a file (mutagen's in the Python app), for recovering a key; None if it can't be read.
pub type Length<'a> = &'a mut dyn FnMut() -> std::result::Result<Option<f64>, BoxError>;

/// A tag edit changes a file's size and date, and with them its key, although the audio is the same. If this path
/// has rows of this version whose duration is within 0.25 s of the file's audio length, the newest one moves to the
/// new key (`analysis._recover_key`). `length` is only called when there are rows. True if one was moved.
pub fn recover_key(sql: &mut dyn Sql, path: &str, version: &str, key: &str, length: Length) -> Result<bool> {
    let rows = sql.query("SELECT k, duration FROM emb WHERE path=? AND ver=? ORDER BY rowid DESC",
                         &[Value::Text(path.into()), Value::Text(version.into())])?;
    if rows.is_empty() {
        return Ok(false);
    }
    let Some(length) = length()? else { return Ok(false) };
    for r in rows {
        if let Some(duration) = r[1].real() {
            if (duration - length).abs() < 0.25 {
                let params = [Value::Text(key.into()), r[0].clone()];
                sql.execute("UPDATE OR REPLACE emb SET k=? WHERE k=?", &params)?;
                sql.execute("UPDATE OR REPLACE deep SET k=? WHERE k=?", &params)?;
                sql.commit()?;
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// One row for the file's current key (`analysis._get`): None when the file is gone or has no row, after trying to
/// recover its key.
fn get_row(sql: &mut dyn Sql, select: &str, path: &str, version: &str, length: Length) -> Result<Option<Vec<Value>>> {
    let key = match cache_key(path, version) {
        Ok(k) => k,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::Io(e)),
    };
    let one = |sql: &mut dyn Sql| -> Result<Option<Vec<Value>>> {
        Ok(sql.query(select, &[Value::Text(key.clone())])?.into_iter().next())
    };
    let mut row = one(sql)?;
    if row.is_none() && recover_key(sql, path, version, &key, length)? {
        row = one(sql)?;
    }
    Ok(row)
}

fn blob_of(v: &Value, what: &str) -> Result<Vec<u8>> {
    match v {
        Value::Blob(b) => Ok(b.clone()),
        _ => Err(Error::Data(format!("{what} is not a blob"))),
    }
}

/// `cache_get`: (duration, embedding, styles) as float32 bytes.
pub fn emb_get(sql: &mut dyn Sql, path: &str, version: &str, length: Length) -> Result<Option<(f64, Vec<u8>, Vec<u8>)>> {
    let Some(r) = get_row(sql, "SELECT duration, embedding, styles FROM emb WHERE k=?", path, version, length)? else {
        return Ok(None);
    };
    let duration = r[0].real().ok_or_else(|| Error::Data("duration is not a number".into()))?;
    Ok(Some((duration, blob_of(&r[1], "embedding")?, blob_of(&r[2], "styles")?)))
}

fn json_col(v: &Value, what: &str) -> Result<Option<Json>> {
    match v {
        Value::Text(s) if !s.is_empty() => pyjson::loads(s).map(Some).map_err(|e| Error::Data(format!("{what}: {e}"))),
        Value::Null | Value::Text(_) => Ok(None),
        _ => Err(Error::Data(format!("{what} is not text"))),
    }
}

/// What `deep_get` returns: MAEST's embedding (float32 bytes) or None, moods, instruments or None, extras or None.
pub type Deep = (Option<Vec<u8>>, Json, Option<Json>, Option<Json>);

/// `deep_get`.
pub fn deep_get(sql: &mut dyn Sql, path: &str, version: &str, length: Length) -> Result<Option<Deep>> {
    let select = "SELECT maest, moods, instruments, extra FROM deep WHERE k=?";
    let Some(r) = get_row(sql, select, path, version, length)? else { return Ok(None) };
    let moods = json_col(&r[1], "moods")?.unwrap_or(Json::Object(vec![]));
    Ok(Some((r[0].blob().map(<[u8]>::to_vec), moods, json_col(&r[2], "instruments")?, json_col(&r[3], "extra")?)))
}

/// `maest_cached`: (MAEST's style scores, its embedding) as float32 bytes, if both are there.
pub fn maest_get(sql: &mut dyn Sql, path: &str, version: &str, length: Length) -> Result<Option<(Vec<u8>, Vec<u8>)>> {
    let Some(r) = get_row(sql, "SELECT maest_styles, maest FROM deep WHERE k=?", path, version, length)? else {
        return Ok(None);
    };
    Ok(match (r[0].blob(), r[1].blob()) {
        (Some(s), Some(m)) => Some((s.to_vec(), m.to_vec())),
        _ => None,
    })
}

fn key_of(path: &str, version: &str) -> Result<String> {
    cache_key(path, version).map_err(Error::Io)
}

/// `cache_put`: `emb` and `styles` are float32 bytes.
pub fn emb_put(sql: &mut dyn Sql, path: &str, version: &str, duration: f64, emb: &[u8], styles: &[u8]) -> Result<()> {
    let k = key_of(path, version)?;
    sql.execute(
        "INSERT OR REPLACE INTO emb (k, path, duration, embedding, styles, ver) VALUES (?,?,?,?,?,?)",
        &[Value::Text(k), Value::Text(path.into()), Value::Real(duration), Value::Blob(emb.to_vec()),
          Value::Blob(styles.to_vec()), Value::Text(version.into())],
    )?;
    Ok(())
}

/// `deep_put`. A MAEST embedding or style scores left out (None) are kept from the row already there for the same
/// audio. Instruments and extras that are None or empty are stored as NULL; the arrays are float32 bytes.
pub fn deep_put(sql: &mut dyn Sql, path: &str, version: &str, maest: Option<&[u8]>, moods: &Json,
                instruments: Option<&Json>, extra: Option<&Json>, maest_styles: Option<&[u8]>) -> Result<()> {
    let mut maest = maest.map(<[u8]>::to_vec);
    let mut maest_styles = maest_styles.map(<[u8]>::to_vec);
    if maest.is_none() || maest_styles.is_none() {
        let old = sql.query("SELECT maest, maest_styles FROM deep WHERE k=?", &[Value::Text(key_of(path, version)?)])?;
        if let Some(old) = old.first() {
            if maest.is_none() {
                maest = old[0].blob().map(<[u8]>::to_vec);
            }
            if maest_styles.is_none() {
                maest_styles = old[1].blob().map(<[u8]>::to_vec);
            }
        }
    }
    let blob = |b: Option<Vec<u8>>| b.map_or(Value::Null, Value::Blob);
    let text = |j: Option<&Json>| j.filter(|j| j.truthy()).map_or(Value::Null, |j| Value::Text(pyjson::dumps(j)));
    sql.execute(
        "INSERT OR REPLACE INTO deep (k, path, maest, moods, instruments, extra, maest_styles, ver) VALUES (?,?,?,?,?,?,?,?)",
        &[Value::Text(key_of(path, version)?), Value::Text(path.into()), blob(maest), Value::Text(pyjson::dumps(moods)),
          text(instruments), text(extra), blob(maest_styles), Value::Text(version.into())],
    )?;
    Ok(())
}

/// A test on a path: `missing_for_good` (gone, not just on an unplugged drive) or `never_read` (a Syncthing conflict copy).
pub type PathTest<'a> = &'a mut dyn FnMut(&str) -> std::result::Result<bool, BoxError>;

/// Drops the rows nothing can reach (`analysis.prune_cache`): rows of another version, of files gone for good, a
/// file's older keys once its current key has a row, and every row of a path scans never read (`never_read`, or the
/// decomposed spelling of a path whose composed spelling has rows too). A file whose current key has no row keeps
/// its old ones for `recover_key`. Returns the number of rows dropped; the caller commits.
pub fn prune(sql: &mut dyn Sql, version: &str, missing_for_good: PathTest, never_read: PathTest) -> Result<usize> {
    let mut dropped = 0;
    for table in ["emb", "deep"] {
        let rows = sql.query(&format!("SELECT k, path, ver FROM {table}"), &[])?;
        let mut parsed = Vec::with_capacity(rows.len());
        for r in rows {
            let path = r[1].text().ok_or_else(|| Error::Data(format!("{table} row without a path")))?.to_owned();
            parsed.push((r[0].clone(), path, r[2].text().map(str::to_owned)));
        }
        let paths: HashSet<&str> = parsed.iter().map(|(_, p, _)| p.as_str()).collect();
        let mut unused = HashSet::new();
        let mut current: HashMap<&str, Option<String>> = HashMap::new();
        for &path in &paths {
            let nfc: String = path.nfc().collect();
            if never_read(path)? || (nfc != path && paths.contains(nfc.as_str())) {
                unused.insert(path);
            } else {
                current.insert(path, cache_key(path, version).ok());
            }
        }
        // the keys there, None for a NULL one (another type never equals a key)
        let have: HashSet<Option<&str>> = parsed
            .iter()
            .filter_map(|(k, _, _)| match k {
                Value::Null => Some(None),
                Value::Text(t) => Some(Some(t.as_str())),
                _ => None,
            })
            .collect();
        let mut dead = Vec::new();
        for (k, path, ver) in &parsed {
            if unused.contains(path.as_str()) {
                dead.push(k.clone());
                continue;
            }
            // Python: `if k == cur: continue` and `cur in have`, where a NULL key is None like a missing file's key
            let cur = &current[path.as_str()];
            let cur_value = cur.as_ref().map_or(Value::Null, |c| Value::Text(c.clone()));
            if *k == cur_value {
                continue;
            }
            let cur_has_row = have.contains(&cur.as_deref());
            if ver.as_deref() != Some(version) || (cur.is_none() && missing_for_good(path)?) || cur_has_row {
                dead.push(k.clone());
            }
        }
        for k in &dead {
            sql.execute(&format!("DELETE FROM {table} WHERE k=?"), std::slice::from_ref(k))?;
        }
        dropped += dead.len();
    }
    Ok(dropped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_matches_python() {
        // python3 -c "import hashlib; print(hashlib.sha1(b'v|/x|3|5').digest().to_string())"
        assert_eq!(sha1_smol::Sha1::from(b"v|/x|3|5".as_slice()).digest().to_string(), "dfc2c27cce4ad62bdc0491514cee064ee56be4bd");
        assert!(cache_key("/no/such/file", "v").is_err());
    }
}
