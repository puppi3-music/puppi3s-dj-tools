//! collection.py's scan side (docs/RUST.md stage 13-2): the `tracks` table of collection.db, the files a scan finds,
//! a track's row from its analysis, saving rows, Traktor's BPM/key on them and the CSV export, with Python's rules
//! (pathlib's sort order, `os.walk`, `unicodedata.normalize`, `csv.writer`, `f"{x:.2f}"`, `repr(float)`).
//! The SQL goes through store's [`Sql`] (Python's own sqlite3 connection). `Error::Unsupported`: Python's code runs.

use crate::cues::fixed;
use crate::pathpy;
use crate::traktor::{Error, Result};
use std::collections::HashSet;
use store::pyjson::{float_repr, Json};
use store::{Sql, Value};
use crate::text::nfc as nfc_str;

pub const COLUMNS: &[(&str, &str)] = &[
    ("path", "TEXT PRIMARY KEY"), ("folder", "TEXT"), ("filename", "TEXT"),
    ("artist", "TEXT"), ("title", "TEXT"), ("album", "TEXT"), ("tag_genre", "TEXT"),
    ("type", "TEXT"), ("duration_sec", "REAL"),
    ("bpm", "REAL"), ("bpm_confidence", "REAL"), ("key", "TEXT"), ("camelot", "TEXT"),
    ("key_strength", "REAL"), ("traktor_bpm", "REAL"), ("traktor_camelot", "TEXT"),
    ("cnn_key", "TEXT"), ("cnn_camelot", "TEXT"), ("cnn_confidence", "REAL"),
    ("lufs", "REAL"), ("loudness_range", "REAL"),
    ("genre", "TEXT"), ("genre_score", "REAL"), ("genre_2", "TEXT"), ("genre_3", "TEXT"),
    ("genre_2_score", "REAL"), ("genre_3_score", "REAL"),
    ("traktor_color", "TEXT"), ("color", "TEXT"), ("color_position", "REAL"), ("color_confidence", "REAL"),
    ("mood_aggressive", "REAL"), ("mood_happy", "REAL"), ("mood_party", "REAL"), ("mood_relaxed", "REAL"),
    ("mood_sad", "REAL"), ("instruments", "TEXT"), ("approachability", "REAL"), ("hype", "INTEGER"),
    ("styles", "TEXT"), ("my_genre", "TEXT"), ("my_genre_confidence", "REAL"),
    ("trained_genre", "TEXT"), ("trained_genre_confidence", "REAL"),
    ("nearest_genre", "TEXT"), ("nearest_genre_confidence", "REAL"),
    ("error", "TEXT"), ("size", "INTEGER"), ("mtime", "INTEGER"), ("scanned_at", "TEXT"),
];

pub const KEEP_ON_RESCAN: &[&str] = &["traktor_color", "traktor_bpm", "traktor_camelot", "hype"];

fn sql_err(e: store::BoxError) -> Error {
    Error::Raised(e)
}

pub fn names() -> Vec<&'static str> {
    COLUMNS.iter().map(|c| c.0).collect()
}

/// db()'s CREATE TABLE and ALTERs. true: an older file without the genre switch (Python then moves its genres).
pub fn ensure_tracks(sql: &mut dyn Sql) -> Result<bool> {
    let cols: Vec<String> = COLUMNS.iter().map(|(c, t)| format!("{c} {t}")).collect();
    sql.execute(&format!("CREATE TABLE IF NOT EXISTS tracks ({})", cols.join(", ")), &[]).map_err(sql_err)?;
    let have: HashSet<String> = sql.query("PRAGMA table_info(tracks)", &[]).map_err(sql_err)?
        .into_iter().filter_map(|r| match r.get(1) { Some(Value::Text(s)) => Some(s.clone()), _ => None }).collect();
    for (c, t) in COLUMNS {
        if !have.contains(*c) {
            sql.execute(&format!("ALTER TABLE tracks ADD COLUMN {c} {t}"), &[]).map_err(sql_err)?;
        }
    }
    Ok(!have.is_empty() && !have.contains("trained_genre"))
}

/// db()'s indexes.
pub fn tracks_indexes(sql: &mut dyn Sql) -> Result<()> {
    for idx in ["genre", "bpm", "camelot"] {
        sql.execute(&format!("CREATE INDEX IF NOT EXISTS ix_{idx} ON tracks({idx})"), &[]).map_err(sql_err)?;
    }
    Ok(())
}

/// collection.nfc: the composed spelling (macOS always; elsewhere only when a file has that name).
pub fn nfc(path: &str, darwin: bool, windows: bool) -> Result<String> {
    let composed = nfc_str(path);
    pathpy::path_str(if darwin || pathpy::os_exists(&composed) { &composed } else { path }, windows)
}

/// sync_conflict: Syncthing's conflict copies.
pub fn sync_conflict(path: &str, windows: bool) -> Result<bool> {
    Ok(pathpy::name(path, windows)?.contains(".sync-conflict-"))
}

/// `os.path.normcase`-based collection.under.
pub fn under(path: &str, folder: &str, windows: bool) -> bool {
    let (p, d) = (pathpy::normcase(path, windows), pathpy::normcase(folder, windows));
    let sep = if windows { '\\' } else { '/' };
    let trimmed = d.trim_end_matches(|c| c == '/' || c == sep);
    p == d || p.starts_with(&format!("{trimmed}{sep}"))
}

/// Path(p).parts (3.11).
pub fn parts(p: &str, windows: bool) -> Result<Vec<String>> {
    let (d, r, mut v) = pathpy::parse(p, windows)?;
    if !d.is_empty() || !r.is_empty() {
        v.insert(0, format!("{d}{r}"));
    }
    Ok(v)
}

fn os_isdir(p: &str) -> bool {
    !p.contains('\0') && std::fs::metadata(p).map(|m| m.is_dir()).unwrap_or(false)
}

/// `posixpath.ismount`.
#[cfg(unix)]
fn ismount(p: &str) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(s1) = std::fs::symlink_metadata(p) else { return false };
    if s1.file_type().is_symlink() {
        return false;
    }
    let Ok(s2) = std::fs::symlink_metadata(format!("{p}/..")) else { return false };
    s1.dev() != s2.dev() || s1.ino() == s2.ino()
}

#[cfg(not(unix))]
fn ismount(_p: &str) -> bool {
    false
}

/// _missing_for_good's Windows rule for a file that isn't there: gone for good when its drive is (or it has none);
/// a drive or share not there now is unplugged. `isdir`: os.path.isdir.
pub fn win_missing_for_good(path: &str, isdir: impl Fn(&str) -> bool) -> bool {
    let drive = pathpy::nt_splitdrive(path).0;
    drive.is_empty() || isdir(&format!("{drive}\\"))
}

/// Python's `sys.platform` on this OS: "win32", "darwin" or "linux" (Rust's own name for Windows is "windows", which
/// the "win32" checks never matched, so a scan on Windows dropped the tracks of an unplugged drive).
pub fn sys_platform() -> &'static str {
    if cfg!(windows) { "win32" } else if cfg!(target_os = "macos") { "darwin" } else { "linux" }
}

/// _missing_for_good. `platform`: sys.platform.
pub fn missing_for_good(path: &str, platform: &str) -> Result<bool> {
    if path.contains('\0') {
        return Err(Error::Unsupported("NUL in a path".into()));
    }
    if pathpy::os_exists(path) {
        return Ok(false);
    }
    if platform == "win32" {
        return Ok(win_missing_for_good(path, os_isdir));
    }
    let parts = parts(path, false)?;
    let join = |n: usize| pathpy::os_join(&parts[0], &parts[1..n].iter().map(String::as_str).collect::<Vec<_>>(), false);
    if parts.len() > 2 && parts[1] == "Volumes" {
        return Ok(os_isdir(&join(3)));
    }
    let n = match parts.get(1).map(String::as_str) {
        Some("media") => 4,
        Some("run") => 5,
        Some("mnt") => 3,
        _ => 0,
    };
    if n > 0 && platform.starts_with("linux") && parts.len() > n && (parts[1] != "run" || parts[2] == "media") {
        return Ok(ismount(&join(n)));
    }
    Ok(true)
}

/// pathlib's ordering (3.11: the parts, lower-cased on Windows).
pub fn sort_paths(v: &mut Vec<String>, windows: bool) -> Result<()> {
    // (sorted Paths: on Windows by their parts through str.lower, so "a" and "A" tie)
    let mut keyed: Vec<(Vec<String>, String)> = v.drain(..).map(|p| {
        let k = parts(&p, windows)?;
        Ok((if windows { k.iter().map(|s| crate::py::lower(s)).collect() } else { k }, p))
    }).collect::<Result<_>>()?;
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    v.extend(keyed.into_iter().map(|x| x.1));
    Ok(())
}

/// `sorted(set(a) | set(b))` of Paths: equal Paths (on Windows the same but for case) kept once, the first one met.
pub fn path_union(a: Vec<String>, b: Vec<String>, windows: bool) -> Result<Vec<String>> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for p in a.into_iter().chain(b) {
        let k = parts(&p, windows)?;
        let k: Vec<String> = if windows { k.iter().map(|s| crate::py::lower(s)).collect() } else { k };
        if seen.insert(k) {
            out.push(p);
        }
    }
    sort_paths(&mut out, windows)?;
    Ok(out)
}

/// Files `find_audio` found whose path isn't UTF-8: (Python's str of it, `\udcXX` for each byte that isn't, the
/// path). Python carries them on and fails when the scan stores one (see [`pathpy::not_utf8`]).
pub type NotUtf8 = Vec<(String, std::ffi::OsString)>;

/// os.walk(root) (top down, links to folders not followed, errors skipped), hidden folders pruned; the audio files.
/// A name that isn't UTF-8 is tested as Python tests its surrogates (never a dot, never an audio extension) and
/// carried on.
fn walk(dir: &std::ffi::OsStr, exts: &[String], darwin: bool, windows: bool, out: &mut Vec<String>, bad: &mut NotUtf8)
    -> Result<()> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Ok(()) };
    let mut dirs = Vec::new();
    for e in rd {
        let Ok(e) = e else { break };
        let raw = e.file_name();
        let name = raw.to_string_lossy();
        let is_dir = pathpy::entry_is_dir(&e);
        if is_dir {
            if !name.starts_with('.') {
                dirs.push(raw);
            }
            continue;
        }
        if name.starts_with('.') {
            continue;
        }
        let ext = match name.rfind('.') {
            Some(i) if name[..i].chars().any(|c| c != '.') => name[i..].to_lowercase(),
            _ => String::new(),
        };
        if exts.iter().any(|x| *x == ext) {
            match (dir.to_str(), raw.to_str()) {
                (Some(d), Some(n)) => out.push(nfc(&pathpy::path_join(d, n, windows)?, darwin, windows)?),
                _ => {
                    let p = pathpy::os_join_os(dir, &raw);
                    out.push(pathpy::py_show(&p));
                    bad.push((pathpy::py_show(&p), p));
                }
            }
        }
    }
    for d in dirs {
        let sub = pathpy::os_join_os(dir, &d);
        if !pathpy::islink(&sub) {
            walk(&sub, exts, darwin, windows, out, bad)?;
        }
    }
    Ok(())
}

/// find_audio: (files sorted as Paths, the roots skipped as "not found"); a file whose path isn't UTF-8 stops it
/// with Python's UnicodeEncodeError naming the file ([`find_audio_os`] carries them).
pub fn find_audio(roots: &[String], exts: &[String], darwin: bool, windows: bool) -> Result<(Vec<String>, Vec<String>)> {
    let (files, skipped, bad) = find_audio_os(roots, exts, darwin, windows)?;
    match bad.first() {
        Some((_, p)) => pathpy::not_utf8(p),
        None => Ok((files, skipped)),
    }
}

/// find_audio with the files whose path isn't UTF-8 carried: in the list as Python's str of them, and in the third
/// part (in Python's order).
pub fn find_audio_os(roots: &[String], exts: &[String], darwin: bool, windows: bool) -> Result<(Vec<String>, Vec<String>, NotUtf8)> {
    let (mut files, mut skipped, mut bad) = (Vec::new(), Vec::new(), NotUtf8::new());
    for r in roots {
        let root = pathpy::resolve_os(&pathpy::expanduser(r, windows)?)?;
        if pathpy::os_is(&root, false)? {
            match root.to_str() {
                Some(s) => files.push(nfc(s, darwin, windows)?),
                None => {
                    files.push(pathpy::py_show(&root));
                    bad.push((pathpy::py_show(&root), root));
                }
            }
        } else if !pathpy::os_is(&root, true)? {
            skipped.push(pathpy::py_show(&root));
        } else {
            walk(&root, exts, darwin, windows, &mut files, &mut bad)?;
        }
    }
    sort_paths(&mut files, windows)?;
    bad.sort_by_cached_key(|(_, p)| p.as_encoded_bytes().split(|&c| c == b'/' || (windows && c == b'\\')).filter(|x| !x.is_empty())
        .map(|x| pathpy::py_key(&pathpy::os(x.to_vec()))).collect::<Vec<_>>());
    Ok((files, skipped, bad))
}

fn get<'a>(o: &'a Json, k: &str) -> Option<&'a Json> {
    match o {
        Json::Object(v) => v.iter().find(|(n, _)| n == k).map(|(_, x)| x),
        _ => None,
    }
}

fn unsup<T>(m: &str) -> Result<T> {
    Err(Error::Unsupported(m.into()))
}

/// `d.get(k)` of a dict (anything else: Python would raise).
fn dget<'a>(o: &'a Json, k: &str) -> Result<&'a Json> {
    match o {
        Json::Object(_) => Ok(get(o, k).unwrap_or(&Json::Null)),
        _ => unsup("not a dict"),
    }
}

/// `x or {}` / `x or []`, then indexed as Python would.
fn or_empty(x: &Json) -> Option<&Json> {
    if x.truthy() { Some(x) } else { None }
}

fn num(x: &Json) -> Result<f64> {
    match x {
        Json::Float(f) => Ok(*f),
        Json::Int(i) => Ok(*i as f64),
        Json::Bool(b) => Ok(*b as i64 as f64),
        _ => unsup("not a number"),
    }
}

/// `f"{v:.2f}"` of an int or float.
fn f2(x: &Json) -> Result<String> {
    match x {
        Json::Int(i) => Ok(format!("{i}.00")),
        Json::Bool(b) => Ok(format!("{}.00", *b as i64)),
        Json::Float(f) => Ok(fixed(*f, 2, false)),
        _ => unsup("not a number"),
    }
}

/// instruments_text (analysis.top_instruments(n=3) plus vocals).
pub fn instruments_text(scores: &Json, voice: &[String]) -> Result<Option<String>> {
    let items = match scores {
        Json::Object(v) => v,
        Json::Null => return Ok(None),
        _ => return unsup("instruments"),
    };
    let mut inst = Vec::new();
    for (k, v) in items {
        if voice.contains(k) {
            continue;
        }
        if num(v)? >= 0.1 {
            inst.push((k, v));
        }
    }
    inst.sort_by(|a, b| num(b.1).unwrap().partial_cmp(&num(a.1).unwrap()).unwrap_or(std::cmp::Ordering::Equal));
    if inst.iter().any(|x| num(x.1).unwrap().is_nan()) {
        return unsup("nan score");
    }
    let mut parts = Vec::new();
    for (k, v) in inst.into_iter().take(3) {
        parts.push(format!("{k} {}", f2(v)?));
    }
    if let Some(v) = get(scores, "vocal_share") {
        parts.push(format!("vocals {}", f2(v)?));
    }
    Ok(if parts.is_empty() { None } else { Some(parts.join("; ")) })
}

/// `x[i][k]` of `g = r.get(..) or []` where Python needs it (an IndexError / KeyError / TypeError: Python's code).
fn nth(g: Option<&Json>, i: usize, k: &str) -> Result<Json> {
    let Some(Json::List(v)) = g else {
        return if g.is_none() { Ok(Json::Null) } else { unsup("not a list") };
    };
    match v.get(i) {
        None => Ok(Json::Null),
        Some(x @ Json::Object(_)) => get(x, k).cloned().map_or_else(|| unsup("KeyError"), Ok),
        Some(_) => unsup("not a dict"),
    }
}

/// `sum(int(x) * 60 ** i for i, x in enumerate(reversed(dur.split(":"))))` for plain digits.
fn duration_sec(d: &Json) -> Result<i64> {
    let Json::Str(s) = d else { return unsup("duration") };
    let mut t: i64 = 0;
    for (i, x) in s.split(':').rev().enumerate() {
        if x.is_empty() || !x.bytes().all(|b| b.is_ascii_digit()) || x.len() > 12 || i > 4 {
            return unsup("duration");
        }
        t += x.parse::<i64>().unwrap() * 60i64.pow(i as u32);
    }
    Ok(t)
}

/// The stat a row records: (size, int(st_mtime)).
pub fn stat(p: &str) -> Result<(i64, i64)> {
    let m = std::fs::metadata(p).map_err(Error::Io)?;
    let mt = pathpy::st_mtime(&m).map_err(Error::Io)?;
    Ok((m.len() as i64, mt as i64))
}

/// `time.strftime("%Y-%m-%d %H:%M")`, local time.
pub fn now_minute() -> Result<String> {
    let [y, mo, d, h, mi, _] = crate::localtime::local_now();
    Ok(format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}"))
}

/// read_tags: artist, title, album and genre from the tags (none on any error).
pub fn read_tags(p: &str) -> Vec<(&'static str, Json)> {
    let Ok(Some(f)) = tags::TagFile::open(std::path::Path::new(p), true) else { return vec![] };
    if f.easy_empty().unwrap_or(true) {
        return vec![];
    }
    let s = |k| f.easy_first(k).map_or(Json::Null, Json::Str);
    vec![("artist", s("artist")), ("title", s("title")), ("album", s("album")), ("tag_genre", s("genre"))]
}

/// to_row(p, r, err): the row in COLUMNS' order. `mode`: analysis.my_genres_mode(); `moods`: analysis.MOODS.
pub fn to_row(p: &str, r: Option<&Json>, err: Option<&str>, mode: &str, moods: &[String], voice: &[String],
              windows: bool) -> Result<Vec<(String, Json)>> {
    let (size, mtime) = stat(p)?;
    let mut row: Vec<(String, Json)> = COLUMNS.iter().map(|c| (c.0.to_owned(), Json::Null)).collect();
    let set = |row: &mut Vec<(String, Json)>, k: &str, v: Json| {
        row.iter_mut().find(|x| x.0 == k).expect("column").1 = v;
    };
    let pstr = pathpy::path_str(p, windows)?;
    set(&mut row, "path", Json::Str(pstr.clone()));
    set(&mut row, "folder", Json::Str(pathpy::parent(&pstr, windows)?));
    set(&mut row, "filename", Json::Str(pathpy::name(&pstr, windows)?));
    set(&mut row, "size", Json::Int(size));
    set(&mut row, "mtime", Json::Int(mtime));
    set(&mut row, "scanned_at", Json::Str(now_minute()?));
    set(&mut row, "error", err.map_or(Json::Null, |e| Json::Str(e.into())));
    for (k, v) in read_tags(p) {
        set(&mut row, k, v);
    }
    let Some(r) = r.filter(|r| r.truthy()) else { return Ok(row) };
    let g = or_empty(dget(r, "dj_genre")?);
    let mine = or_empty(dget(r, "my_genre")?);
    let dur = get(r, "duration").cloned().unwrap_or_else(|| Json::Str("0:00".into()));
    for k in ["type", "bpm", "bpm_confidence", "key", "camelot", "key_strength", "cnn_key", "cnn_camelot",
              "cnn_confidence", "approachability"] {
        set(&mut row, k, dget(r, k)?.clone());
    }
    set(&mut row, "duration_sec", Json::Int(duration_sec(&dur)?));
    let Some(loud @ Json::Object(_)) = get(r, "loudness") else { return unsup("loudness") };
    for (col, k) in [("lufs", "integrated_lufs"), ("loudness_range", "loudness_range_lu")] {
        set(&mut row, col, get(loud, k).cloned().map_or_else(|| unsup("KeyError"), Ok)?);
    }
    set(&mut row, "genre", nth(g, 0, "genre")?);
    set(&mut row, "genre_score", nth(g, 0, "score")?);
    set(&mut row, "genre_2", nth(g, 1, "genre")?);
    set(&mut row, "genre_3", nth(g, 2, "genre")?);
    set(&mut row, "genre_2_score", nth(g, 1, "score")?);
    set(&mut row, "genre_3_score", nth(g, 2, "score")?);
    let empty = Json::Object(vec![]);
    let color = or_empty(dget(r, "color")?).unwrap_or(&empty);
    set(&mut row, "color", dget(color, "color")?.clone());
    set(&mut row, "color_position", dget(color, "position")?.clone());
    set(&mut row, "color_confidence", dget(color, "confidence")?.clone());
    let mood = or_empty(dget(r, "mood")?).unwrap_or(&empty);
    for m in moods {
        set(&mut row, &format!("mood_{m}"), dget(mood, m)?.clone());
    }
    let mut inst = match or_empty(dget(r, "instruments")?) {
        None => vec![],
        Some(Json::Object(v)) => v.clone(),
        Some(_) => return unsup("instruments"),
    };
    if let Some(v) = get(r, "vocal_share") {
        match inst.iter_mut().find(|x| x.0 == "vocal_share") {
            Some(x) => x.1 = v.clone(),
            None => inst.push(("vocal_share".into(), v.clone())),
        }
    }
    set(&mut row, "instruments", instruments_text(&Json::Object(inst), voice)?.map_or(Json::Null, Json::Str));
    let styles = match or_empty(dget(r, "discogs_styles")?) {
        None => vec![],
        Some(Json::List(v)) => v.iter().take(3).map(|s| {
            let (Some(Json::Str(n)), Some(sc)) = (get(s, "style"), get(s, "score")) else { return unsup("style") };
            Ok(format!("{n} {}", f2(sc)?))
        }).collect::<Result<Vec<_>>>()?,
        Some(_) => return unsup("styles"),
    };
    set(&mut row, "styles", Json::Str(styles.join("; ")));
    set(&mut row, "trained_genre", nth(mine, 0, "genre")?);
    set(&mut row, "trained_genre_confidence", nth(mine, 0, "confidence")?);
    let near = or_empty(dget(r, "my_genre_nearest")?).unwrap_or(&empty);
    set(&mut row, "nearest_genre", dget(near, "genre")?.clone());
    set(&mut row, "nearest_genre_confidence", dget(near, "confidence")?.clone());
    let used = match mode { "both" => Some("trained_genre"), "mine" => Some("nearest_genre"), _ => None };
    if let Some(u) = used {
        let v = row.iter().find(|x| x.0 == u).unwrap().1.clone();
        if v.truthy() {
            let c = row.iter().find(|x| x.0 == format!("{u}_confidence")).unwrap().1.clone();
            set(&mut row, "my_genre", v);
            set(&mut row, "my_genre_confidence", c);
        }
    }
    let se = dget(r, "styles_error")?;
    if se.truthy() {
        set(&mut row, "error", se.clone());
    }
    Ok(row)
}

/// save_row: KEEP_ON_RESCAN's values kept where the row has none, then INSERT OR REPLACE and commit.
pub fn save_row(sql: &mut dyn Sql, row: &mut Vec<(String, Value)>) -> Result<()> {
    let path = row.iter().find(|x| x.0 == "path").map_or(Value::Null, |x| x.1.clone());
    let old = sql.query(&format!("SELECT {} FROM tracks WHERE path=?", KEEP_ON_RESCAN.join(", ")), &[path])
        .map_err(sql_err)?;
    if let Some(old) = old.first() {
        for (i, c) in KEEP_ON_RESCAN.iter().enumerate() {
            match row.iter_mut().find(|x| x.0 == *c) {
                Some(x) if x.1 == Value::Null => x.1 = old[i].clone(),
                Some(_) => {}
                None => row.push((c.to_string(), old[i].clone())),
            }
        }
    }
    let names = names();
    let vals: Vec<Value> = names.iter().map(|c| row.iter().find(|x| x.0 == *c).map_or(Value::Null, |x| x.1.clone())).collect();
    let q = vec!["?"; names.len()].join(", ");
    sql.execute(&format!("INSERT OR REPLACE INTO tracks ({}) VALUES ({q})", names.join(", ")), &vals).map_err(sql_err)?;
    sql.commit().map_err(sql_err)
}

/// store_traktor_info without its apply_manual (Python's). `info`: (path, bpm, camelot).
pub fn store_traktor_info(sql: &mut dyn Sql, info: &[(String, Value, Value)]) -> Result<()> {
    if info.is_empty() {
        return Ok(());
    }
    for (p, b, c) in info {
        sql.execute("UPDATE tracks SET traktor_bpm=?, traktor_camelot=? WHERE path=?", &[b.clone(), c.clone(), Value::Text(p.clone())])
            .map_err(sql_err)?;
    }
    let have: HashSet<&str> = info.iter().map(|x| x.0.as_str()).collect();
    let rows = sql.query("SELECT path FROM tracks WHERE traktor_bpm IS NOT NULL OR traktor_camelot IS NOT NULL", &[])
        .map_err(sql_err)?;
    for r in rows {
        match &r[0] {
            Value::Text(p) if have.contains(p.as_str()) => {}
            v => sql.execute("UPDATE tracks SET traktor_bpm=NULL, traktor_camelot=NULL WHERE path=?", &[v.clone()]).map_err(sql_err)?,
        }
    }
    sql.commit().map_err(sql_err)
}

/// _drop_decomposed_duplicates: how many rows went.
pub fn drop_decomposed_duplicates(sql: &mut dyn Sql) -> Result<usize> {
    let paths: HashSet<String> = sql.query("SELECT path FROM tracks", &[]).map_err(sql_err)?.into_iter()
        .map(|r| match &r[0] { Value::Text(s) => Ok(s.clone()), _ => unsup("a path that isn't text") })
        .collect::<Result<_>>()?;
    let dupes: Vec<&String> = paths.iter().filter(|p| {
        let c = nfc_str(p);
        c != **p && paths.contains(&c)
    }).collect();
    if !dupes.is_empty() {
        for p in &dupes {
            sql.execute("DELETE FROM tracks WHERE path = ?", &[Value::Text((*p).clone())]).map_err(sql_err)?;
        }
        sql.commit().map_err(sql_err)?;
    }
    Ok(dupes.len())
}

fn overlaps(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    a.contains(&b) || b.contains(&a)
}

fn vtrue(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Int(i) => *i != 0,
        Value::Real(f) => *f != 0.0,
        Value::Text(s) => !s.is_empty(),
        Value::Blob(b) => !b.is_empty(),
    }
}

fn vnum(v: &Value) -> Result<Option<f64>> {
    match v {
        Value::Null => Ok(None),
        Value::Int(i) => Ok(Some(*i as f64)),
        Value::Real(f) => Ok(Some(*f)),
        _ => unsup("a score that isn't a number"),
    }
}

/// multi_genre(r) of a tracks row (`col`: its value by column name).
pub fn multi_genre(col: &dyn Fn(&str) -> Value) -> Result<Option<String>> {
    multi_genre_with(col, 0.7, 3)
}

/// multi_genre(r, ratio, max_genres).
pub fn multi_genre_with(col: &dyn Fn(&str) -> Value, ratio: f64, max_genres: usize) -> Result<Option<String>> {
    let Value::Text(top_g) = col("genre") else {
        return if vtrue(&col("genre")) { unsup("genre not text") } else { Ok(None) };
    };
    if top_g.is_empty() {
        return Ok(None);
    }
    let top = { let v = col("genre_score"); if vtrue(&v) { vnum(&v)?.unwrap() } else { 0.0 } };
    let mut chosen = vec![top_g];
    for (g, s) in [("genre_2", "genre_2_score"), ("genre_3", "genre_3_score")] {
        let (g, sc) = (col(g), vnum(&col(s))?);
        if chosen.len() >= max_genres || !vtrue(&g) || sc.is_none() || top <= 0.0 {
            continue;
        }
        let Value::Text(g) = g else { return unsup("genre not text") };
        if sc.unwrap() >= ratio * top && !chosen.iter().any(|c| overlaps(&g, c)) {
            chosen.push(g);
        }
    }
    Ok(Some(chosen.join("; ")))
}

/// `str()` of an SQL value as csv.writer writes it ("" for None).
fn csv_text(col: &str, v: &Value) -> Result<String> {
    if matches!(col, "bpm" | "traktor_bpm" | "source_bpm") && *v != Value::Null {
        let x = vnum(v)?.unwrap();
        return Ok(if x != 0.0 { format!("{}", (x + 0.5).floor() as i64) } else { String::new() });
    }
    Ok(match v {
        Value::Null => String::new(),
        Value::Int(i) => i.to_string(),
        Value::Real(f) => float_repr(*f),
        Value::Text(s) => s.clone(),
        Value::Blob(_) => return unsup("a blob in the CSV"),
    })
}

/// csv.writer's QUOTE_MINIMAL line ("\r\n" at the end).
fn csv_line(fields: &[String], out: &mut String) {
    for (i, f) in fields.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let quote = f.contains([',', '"', '\r', '\n']) || (fields.len() == 1 && f.is_empty());
        if quote {
            out.push('"');
            out.push_str(&f.replace('"', "\"\""));
            out.push('"');
        } else {
            out.push_str(f);
        }
    }
    out.push_str("\r\n");
}

/// tempo.export's text: export_csv's columns, then `extra_head`, each row's extra fields from `extra(path, source_bpm)`.
pub fn export_csv_extra(sql: &mut dyn Sql, extra_head: &[&str],
                        extra: &mut dyn FnMut(&str, &Value) -> Result<Vec<String>>) -> Result<String> {
    let names = names();
    let rows = sql.query(&format!("SELECT {}, path, source_bpm FROM tracks ORDER BY folder, filename", names.join(", ")), &[])
        .map_err(sql_err)?;
    let cols: Vec<&str> = names.iter().copied().filter(|c| !matches!(*c, "size" | "mtime")).collect();
    let gi = cols.iter().position(|c| *c == "genre").unwrap();
    let mut out = String::new();
    let mut head: Vec<String> = cols.iter().map(|s| s.to_string()).collect();
    head.insert(gi, "genres_multi".into());
    head.extend(extra_head.iter().map(|s| s.to_string()));
    csv_line(&head, &mut out);
    for r in rows {
        let at = |c: &str| r[names.iter().position(|n| *n == c).unwrap()].clone();
        let mut vals = cols.iter().map(|c| csv_text(c, &at(c))).collect::<Result<Vec<_>>>()?;
        vals.insert(gi, multi_genre(&at)?.unwrap_or_default());
        let n = names.len();
        let Value::Text(path) = &r[n] else { return unsup("a path that isn't text") };
        vals.extend(extra(path, &r[n + 1])?);
        csv_line(&vals, &mut out);
    }
    Ok(out)
}

/// `str()` of a value for csv.writer, as tempo.export's extra columns give it (source_bpm rounded as csv_value).
pub fn csv_field(col: &str, v: &Value) -> Result<String> {
    csv_text(col, v)
}

/// export_csv's text: every row by folder, filename, without size/mtime, genres_multi before genre.
pub fn export_csv_text(sql: &mut dyn Sql) -> Result<String> {
    let names = names();
    let rows = sql.query(&format!("SELECT {} FROM tracks ORDER BY folder, filename", names.join(", ")), &[])
        .map_err(sql_err)?;
    let cols: Vec<&str> = names.iter().copied().filter(|c| !matches!(*c, "size" | "mtime")).collect();
    let gi = cols.iter().position(|c| *c == "genre").unwrap();
    let mut out = String::new();
    let mut head: Vec<String> = cols.iter().map(|s| s.to_string()).collect();
    head.insert(gi, "genres_multi".into());
    csv_line(&head, &mut out);
    for r in rows {
        let at = |c: &str| r[names.iter().position(|n| *n == c).unwrap()].clone();
        let mut vals = cols.iter().map(|c| csv_text(c, &at(c))).collect::<Result<Vec<_>>>()?;
        vals.insert(gi, multi_genre(&at)?.unwrap_or_default());
        csv_line(&vals, &mut out);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_union_as_windows_paths() {
        // sorted(set(files) | set(tk_files)): on Windows Paths equal but for case are one (the walk's kept)
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(path_union(v(&["C:\\M\\b.mp3", "C:\\M\\A.mp3"]), v(&["c:\\m\\a.MP3", "C:\\M\\c.mp3"]), true).unwrap(),
                   v(&["C:\\M\\A.mp3", "C:\\M\\b.mp3", "C:\\M\\c.mp3"]));
        assert_eq!(path_union(v(&["/m/b", "/m/A"]), v(&["/m/a", "/m/b"]), false).unwrap(), v(&["/m/A", "/m/a", "/m/b"]));
    }

    #[test]
    fn helpers() {
        assert!(under("/a/b/c", "/a/b/", false));
        assert!(!under("/a/bc", "/a/b", false));
        assert!(under("C:/Music/x.mp3", "c:\\music", true));
        let mut v = vec!["/m/a/x".to_string(), "/m/a b/x".to_string()];
        sort_paths(&mut v, false).unwrap();
        assert_eq!(v, ["/m/a/x", "/m/a b/x"]);
        assert_eq!(duration_sec(&Json::Str("1:02:03".into())).unwrap(), 3723);
        let mut s = String::new();
        csv_line(&["a,b".into(), "q\"".into(), "".into()], &mut s);
        assert_eq!(s, "\"a,b\",\"q\"\"\",\r\n");
        let row = |c: &str| match c {
            "genre" => Value::Text("Trance".into()),
            "genre_score" => Value::Real(0.5),
            "genre_2" => Value::Text("Hard Trance".into()),
            "genre_2_score" => Value::Real(0.45),
            "genre_3" => Value::Text("Techno".into()),
            "genre_3_score" => Value::Real(0.36),
            _ => Value::Null,
        };
        assert_eq!(multi_genre(&row).unwrap().as_deref(), Some("Trance; Techno"));
        assert!(missing_for_good("/Volumes/NoSuchDisk/x.mp3", "darwin").unwrap() == false);
    }

    /// test_collection_rust.py's to_row_odd_result_same, Python's row written in: vocal_share overrides the
    /// instruments' vocals, 0.125 rounds to even, a style's 0.005 to 0.01, an int loudness range stays an int.
    #[test]
    fn to_row_odd_result() {
        let d = std::env::temp_dir().join(format!("to-row-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("a.mp3");
        std::fs::write(&p, "junk").unwrap();
        let r = store::pyjson::loads(r#"{"loudness": {"integrated_lufs": -8.0, "loudness_range_lu": 5},
            "duration": "1:02:03", "instruments": {"piano": 0.125, "bass": 0.125, "vocals": 0.9}, "vocal_share": 0.375,
            "discogs_styles": [{"style": "Techno", "score": 0.005}], "dj_genre": [{"genre": "A", "score": 1}]}"#).unwrap();
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let row = to_row(p.to_str().unwrap(), Some(&r), None, "starter", &s(&["aggressive", "happy", "party", "relaxed", "sad"]),
                         &s(&["vocals", "vocal_share"]), cfg!(windows)).unwrap();
        let set: Vec<(String, Json)> = row.into_iter().filter(|(k, v)| *v != Json::Null && k != "mtime" && k != "scanned_at").collect();
        let j = |x: &str| Json::Str(x.into());
        assert_eq!(set, vec![
            ("path".into(), j(p.to_str().unwrap())), ("folder".into(), j(d.to_str().unwrap())), ("filename".into(), j("a.mp3")),
            ("duration_sec".into(), Json::Int(3723)), ("lufs".into(), Json::Float(-8.0)),
            ("loudness_range".into(), Json::Int(5)), ("genre".into(), j("A")), ("genre_score".into(), Json::Int(1)),
            ("instruments".into(), j("piano 0.12; bass 0.12; vocals 0.38")), ("styles".into(), j("Techno 0.01")), ("size".into(), Json::Int(4)),
        ]);
        std::fs::remove_dir_all(&d).unwrap();
    }
}

#[cfg(test)]
mod tests_paths {
    //! tests/test_paths.py's under_windows, under_posix and unplugged_drive_windows (docs/RUST-tests.md, 15-7e2).
    use super::*;

    const TRACK: &str = "C:\\Users\\me\\Music\\Traktor\\Tracks\\a.mp3";

    #[test]
    fn under_windows() {
        for (folder, want) in [("C:\\Users\\me\\Music\\Traktor\\Tracks", true), ("C:\\Users\\me\\Music\\Traktor\\Tracks\\", true),
                               ("c:\\users\\me\\music\\TRAKTOR\\tracks", true), // Windows ignores case
                               ("C:/Users/me/Music/Traktor/Tracks", true),
                               ("C:\\Users\\me\\Music\\Traktor\\Track", false), // a longer name is another folder
                               ("D:\\Users\\me", false), ("C:\\", true)] {
            assert_eq!(under(TRACK, folder, true), want, "{folder}");
        }
    }

    #[test]
    fn under_posix() {
        for (path, folder, want) in [("/Users/x/Music/a.mp3", "/Users/x/Music/", true),
                                     ("/Users/x/Music/a.mp3", "/users/x/music", false), // case matters as stored
                                     ("/Users/x/Music2/a.mp3", "/Users/x/Music", false), ("/Users/x/a.mp3", "/", true)] {
            assert_eq!(under(path, folder, false), want, "{path} {folder}");
        }
    }

    /// Windows' rule with C: and one music folder there (Python simulated os.path on any computer).
    #[test]
    fn unplugged_drive_windows() {
        let present = ["C:\\", "C:\\Users\\me\\Music\\Traktor\\Tracks"];
        let isdir = |p: &str| present.contains(&p);
        assert!(win_missing_for_good(TRACK, isdir)); // C: is there, the file isn't: gone
        assert!(!win_missing_for_good("E:\\Music\\a.mp3", isdir)); // E: isn't plugged in
        assert!(!win_missing_for_good("\\\\nas\\music\\a.mp3", isdir)); // the share isn't reachable
    }
}
