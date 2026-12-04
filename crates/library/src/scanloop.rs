//! collection.py's scan loop (docs/RUST.md stage 13-4): `scan` from the file list to the summary, `load_traktor_info`'s
//! values, `regenre`, `refresh_my_genres`' writes, `my_genres_preview`, `_migrate_genre_switch` and `main_scan`'s
//! `--write-tags` check. What still needs Python is a hook: the worker pool and its `analyze_file` (process spawning
//! stays Python's until the Rust shell, stage 14), the DJ app's track list, `prune_cache`, `hype.compute`, `log`,
//! the genre and own-genre models. A hook's exception comes back as [`Error::Raised`], its own type kept (a
//! KeyboardInterrupt stops the loop as Python's `except KeyboardInterrupt` does). `Error::Unsupported` is returned
//! only before anything is written: Python's code runs then.

use crate::colledit::{self, py_eq, truthy, Ctx, Row};
use crate::collection::{self as c, under};
use crate::cues::fixed;
use crate::mixes::fmt_time;
use crate::pathpy;
use crate::py;
use crate::traktor::{Error, Result};
use std::collections::{HashMap, HashSet};
use store::pyjson::{float_repr, Json};
use store::{Sql, Value};

const WIN: bool = cfg!(windows);
const MAC: bool = cfg!(target_os = "macos");

fn q(sql: &mut dyn Sql, s: &str, p: &[Value]) -> Result<Vec<Vec<Value>>> {
    sql.query(s, p).map_err(Error::Raised)
}

fn x(sql: &mut dyn Sql, s: &str, p: &[Value]) -> Result<()> {
    sql.execute(s, p).map_err(Error::Raised)
}

fn commit(sql: &mut dyn Sql) -> Result<()> {
    sql.commit().map_err(Error::Raised)
}

fn unsup<T>(m: &str) -> Result<T> {
    Err(Error::Unsupported(m.into()))
}

fn t(s: &str) -> Value {
    Value::Text(s.to_owned())
}

/// `str(v)` / `format(v, "")` of a column value.
pub fn pystr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Int(i) => i.to_string(),
        Value::Real(f) => float_repr(*f),
        Value::Text(s) => s.clone(),
        Value::Blob(b) => format!("b{:?}", String::from_utf8_lossy(b)), // never in a row the bindings hand over
    }
}

/// `f"{s:>w}"` / `f"{s:w}"` (left), by characters.
fn pad(s: &str, w: usize, right: bool) -> String {
    let n = s.chars().count();
    if n >= w {
        return s.to_owned();
    }
    let fill = " ".repeat(w - n);
    if right { format!("{fill}{s}") } else { format!("{s}{fill}") }
}

fn chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `time.time()`.
pub fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// Python's `round(x, 1)`.
fn round1(x: f64) -> f64 {
    format!("{x:.1}").parse().unwrap_or(x)
}

fn texts(rows: Vec<Vec<Value>>) -> Vec<String> {
    rows.into_iter().filter_map(|mut r| match r.swap_remove(0) {
        Value::Text(s) => Some(s),
        _ => None,
    }).collect()
}

/// known_all: every path in the table (only text ones: a path is always text).
fn known_all(sql: &mut dyn Sql) -> Result<Vec<String>> {
    Ok(texts(q(sql, "SELECT path FROM tracks", &[])?))
}

fn delete_paths(sql: &mut dyn Sql, paths: &[String]) -> Result<()> {
    for p in paths {
        x(sql, "DELETE FROM tracks WHERE path = ?", &[t(p)])?;
    }
    commit(sql)
}

/// load_traktor_info's (path, BPM, Camelot).
pub type TkInfo = Vec<(String, Value, Value)>;

/// What the pool hands back next.
pub enum Next {
    End,
    /// A row whose values all crossed (null, int, float or text, `path` text).
    Row(Row),
    /// A row that couldn't cross: Python's own loop body ran it (`_scan_step`); whether it counts as an error.
    Done(bool),
}

/// The Python parts of a scan.
pub trait ScanHooks {
    fn log(&mut self, m: &str) -> Result<()>;
    /// library.dj_app_tracks: (apps, files on disk as str, listed but missing, the apps that are here but couldn't be
    /// read: while one is, which tracks it holds isn't known).
    fn dj_tracks(&mut self) -> Result<(Vec<String>, Vec<String>, i64, Vec<String>)>;
    /// traktor.recording_dirs.
    fn recording_dirs(&mut self) -> Result<Vec<String>>;
    /// load_traktor_info: its (path, bpm, camelot) and whether every entry crossed (if not, `store_py` stores it).
    fn traktor_info(&mut self) -> Result<(TkInfo, bool)>;
    /// store_traktor_info (Python's), for a dict that didn't cross whole.
    fn store_py(&mut self) -> Result<()>;
    fn prune(&mut self) -> Result<i64>;
    /// The pool (or `map` for one worker) over `jobs`.
    fn start(&mut self, jobs: &[(String, Value)], workers: usize) -> Result<()>;
    /// The next result; `done` is its number (for Python's loop body when it doesn't cross).
    fn next(&mut self, done: usize, total: usize, t0: f64) -> Result<Next>;
    /// pool.terminate() after a stop.
    fn stop(&mut self) -> Result<()>;
    /// pool.close(); pool.join().
    fn close(&mut self) -> Result<()>;
    fn is_interrupt(&self, e: &Error) -> bool;
    fn held_genre(&mut self) -> Result<HashSet<String>>;
    /// collection.write_tags (Python's), where Rust's says Unsupported.
    fn write_tags_py(&mut self, row: &Row, fields: &[String], genre_held: &HashSet<String>) -> Result<Value>;
    /// Path(p).stat() raising what Python raises (called only when Rust's stat failed).
    fn stat_py(&mut self, p: &str) -> Result<(i64, i64)>;
    fn multi_genre_py(&mut self, row: &Row) -> Result<Value>;
    /// hype.compute(con), a SystemExit logged.
    fn hype(&mut self) -> Result<()>;
    /// export_csv(csv_out) when there is one.
    fn export_csv(&mut self) -> Result<()>;
    fn summary_py(&mut self) -> Result<Json>;
    /// collection.apply_manual (Python's), where Rust's says Unsupported.
    fn apply_manual_py(&mut self) -> Result<()>;
}

fn apply_manual(sql: &mut dyn Sql, h: &mut dyn ScanHooks, native_db: &str) -> Result<()> {
    match colledit::apply_manual(sql, native_db) {
        Err(Error::Unsupported(_)) => h.apply_manual_py(),
        r => r.map(|_| ()),
    }
}

pub struct ScanOpts<'a> {
    pub roots: &'a [String],
    pub workers: Option<i64>,
    pub rescan: bool,
    pub tag_fields: &'a [String],
    pub use_traktor: bool,
    /// With `use_traktor`: the DJ apps are the source of truth, so a track in none of them and under none of `roots`
    /// is forgotten, its file still there (taken out of Traktor or Rekordbox). Off for colors apply's folderless scan,
    /// where every track from your folders would go.
    pub forget_unlisted: bool,
    pub exclude: &'a [String],
    pub include_recordings: bool,
    pub exts: &'a [String],
    pub native_db: &'a str,
    pub color_names: &'a [String],
    pub platform: &'a str,
    pub cpu_count: Option<i64>,
}

/// `str(Path(os.path.expanduser(p)).resolve())`; a result that isn't UTF-8 as Python's str of it (only compared:
/// no file in collection.db is under it).
fn resolve_user(p: &str) -> Result<String> {
    Ok(pathpy::py_show(&pathpy::resolve_os(&pathpy::expanduser(p, WIN)?)?))
}

/// _score_hype.
fn score_hype(sql: &mut dyn Sql, h: &mut dyn ScanHooks, analysed: bool) -> Result<()> {
    if !analysed && !q(sql, "SELECT 1 FROM tracks WHERE hype IS NOT NULL LIMIT 1", &[])?.is_empty() {
        return Ok(());
    }
    h.hype()
}

fn summary(sql: &mut dyn Sql, h: &mut dyn ScanHooks, o: &ScanOpts<'_>) -> Result<Json> {
    match colledit::summary(sql, o.color_names) {
        Err(Error::Unsupported(_)) => h.summary_py(),
        r => r,
    }
}

/// scan() after its model check and db(): the summary (with `this_run` when anything was analysed).
pub fn scan(sql: &mut dyn Sql, cx: &mut Ctx<'_>, h: &mut dyn ScanHooks, o: &ScanOpts<'_>) -> Result<Json> {
    // find_audio first: it writes nothing, and a name Rust can't take sends the whole scan to Python before the
    // duplicate cleanup below (which Python runs first: the order doesn't change what either does)
    // (a file whose path isn't UTF-8 is carried as Python's str of it through the filters below, as Python does)
    let (mut files, not_found, bad) = if o.roots.is_empty() { (vec![], vec![], vec![]) } else { c::find_audio_os(o.roots, o.exts, MAC, WIN)? };
    let skip_user: Vec<String> = o.exclude.iter().map(|d| resolve_user(d)).collect::<Result<_>>()?;
    let roots_abs: Vec<String> = o.roots.iter().map(|r| resolve_user(r)).collect::<Result<_>>()?;
    let n = c::drop_decomposed_duplicates(sql)?;
    if n > 0 {
        h.log(&format!("Removed {n} duplicate entries (same file, accented name spelled differently)"))?;
    }
    for root in &not_found {
        h.log(&format!("Skipping {root}: not found"))?;
    }
    let mut listed: Option<(Vec<String>, Vec<String>)> = None; // the DJ apps' files and the apps that couldn't be read
    if o.use_traktor {
        let (apps, tk_files, tk_missing, unread) = h.dj_tracks()?;
        let mut m = format!("DJ apps ({}): {} tracks found on disk", apps.join("; "), tk_files.len());
        if tk_missing != 0 {
            m += &format!(", {tk_missing} listed but missing (moved or on a disconnected drive)");
        }
        h.log(&m)?;
        files = c::path_union(files, tk_files.clone(), WIN)?;
        listed = Some((tk_files, unread));
    }
    let mut conflict = Vec::new();
    for f in &files {
        conflict.push(c::sync_conflict(f, WIN)?);
    }
    let nconf = conflict.iter().filter(|b| **b).count();
    if nconf > 0 {
        files = files.into_iter().zip(&conflict).filter(|(_, b)| !**b).map(|(f, _)| f).collect();
        h.log(&format!("Skipping {nconf} Syncthing conflict copies (*.sync-conflict-*): the same tracks twice"))?;
    }
    let mut old = Vec::new();
    for p in known_all(sql)? {
        if c::sync_conflict(&p, WIN)? {
            old.push(p);
        }
    }
    if !old.is_empty() {
        delete_paths(sql, &old)?;
        h.log(&format!("Removed {} earlier results for Syncthing conflict copies", old.len()))?;
    }
    let mut skip_dirs = skip_user;
    if !o.include_recordings {
        skip_dirs.extend(h.recording_dirs()?);
    }
    if !skip_dirs.is_empty() {
        let before = files.len();
        files.retain(|f| !skip_dirs.iter().any(|d| under(f, d, WIN)));
        if before - files.len() > 0 {
            h.log(&format!("Skipping {} files in excluded folders (recordings, samples, --exclude): {}",
                           before - files.len(), skip_dirs.join(", ")))?;
        }
        let old: Vec<String> = known_all(sql)?.into_iter()
            .filter(|p| skip_dirs.iter().any(|d| under(p, d, WIN) && p != d)).collect();
        if !old.is_empty() {
            delete_paths(sql, &old)?;
            h.log(&format!("Removed {} earlier results from excluded folders", old.len()))?;
        }
    }
    let mut known: HashMap<String, (Value, Value)> = HashMap::new();
    for mut r in q(sql, "SELECT path, size, mtime FROM tracks WHERE error IS NULL OR error LIKE 'tags:%'", &[])? {
        let mtime = r.pop().unwrap_or(Value::Null);
        let size = r.pop().unwrap_or(Value::Null);
        if let Some(Value::Text(p)) = r.pop() {
            known.insert(p, (size, mtime));
        }
    }
    let mut todo: Vec<String> = Vec::new();
    for f in &files {
        if let Some((_, p)) = bad.iter().find(|(s, _)| s == f) {
            // never in collection.db: to analyse when it can be stat'ed (Python's f.stat())
            if std::fs::metadata(p).is_ok() {
                todo.push(f.clone());
            }
            continue;
        }
        let Ok((size, mtime)) = c::stat(f) else { continue };
        let same = known.get(f).is_some_and(|(s, m)| py_eq(s, &Value::Int(size)) && py_eq(m, &Value::Int(mtime)));
        if o.rescan || !same {
            todo.push(f.clone());
        }
    }
    let present: HashSet<&String> = files.iter().collect();
    let all = known_all(sql)?;
    let mut gone: Vec<String> = all.iter().filter(|p| roots_abs.iter().any(|r| under(p, r, WIN)) && !present.contains(p))
        .cloned().collect();
    let first: HashSet<String> = gone.iter().cloned().collect();
    for p in &all {
        if !present.contains(p) && !first.contains(p) && c::missing_for_good(p, o.platform)? {
            gone.push(p.clone());
        }
    }
    // tracks taken out of every DJ app (the file still there) and not under a scanned folder: nothing lists them now.
    // A file that's missing is left to the rule above (an unplugged drive's tracks are kept).
    if let Some((tk_files, unread)) = listed.filter(|_| o.forget_unlisted) {
        if !unread.is_empty() {
            h.log(&format!("Keeping tracks that are in none of your DJ apps this time: {} couldn't be read",
                           unread.join(", ")))?;
        } else {
            let listed: HashSet<String> = tk_files.iter().map(|f| crate::text::nfc(f)).collect();
            let before: HashSet<String> = gone.iter().cloned().collect();
            for p in &all {
                if !present.contains(p) && !before.contains(p) && !roots_abs.iter().any(|r| under(p, r, WIN))
                    && !listed.contains(&crate::text::nfc(p)) && std::path::Path::new(p).exists() {
                    gone.push(p.clone());
                }
            }
        }
    }
    if !gone.is_empty() {
        delete_paths(sql, &gone)?;
        h.log(&format!("Removed {} entries for files that no longer exist or are no longer in your DJ apps", gone.len()))?;
    }
    h.log(&format!("{} audio files found, {} already scanned, {} to analyze", files.len(), files.len() - todo.len(),
                   todo.len()))?;
    let (info, whole) = h.traktor_info()?;
    let tk: HashMap<String, (Value, Value)> = info.iter().map(|(p, b, k)| (p.clone(), (b.clone(), k.clone()))).collect();
    if !whole {
        h.store_py()?;
    } else if !info.is_empty() {
        c::store_traktor_info(sql, &info)?;
        apply_manual(sql, h, o.native_db)?;
    }
    let pruned = h.prune()?;
    if pruned != 0 {
        h.log(&format!("Dropped {pruned} cache entries nothing can use any more (old versions, gone files, replaced keys)"))?;
    }
    if todo.is_empty() {
        score_hype(sql, h, false)?;
        h.export_csv()?;
        return summary(sql, h, o);
    }
    let cpus = o.cpu_count.unwrap_or(4);
    // no more than the memory holds (memory.rs): a worker the system kills for memory loses its track
    let workers = o.workers.unwrap_or_else(|| crate::memory::fit_workers(1.max(5.min(cpus.div_euclid(2))) as usize) as i64);
    let workers = 1.max(workers.min(todo.len() as i64)) as usize;
    h.log(&format!("Using {workers} worker{}. Ctrl-C stops safely; run the same command to resume.\n",
                   if workers > 1 { "s" } else { "" }))?;
    // Python analyses a file whose path isn't UTF-8 and fails storing it (UnicodeEncodeError): this stops before
    // the first analysis, with Python's error and the file's name
    if let Some((_, p)) = bad.iter().find(|(s, _)| todo.contains(s)) {
        return pathpy::not_utf8(p);
    }
    let jobs: Vec<(String, Value)> = todo.iter().map(|p| (p.clone(), tk.get(p).map_or(Value::Null, |v| v.0.clone()))).collect();
    let t0 = now();
    let (mut done, mut errors) = (0usize, 0i64);
    let mut genre_held: Option<HashSet<String>> = None;
    let res = (|| -> Result<()> {
        h.start(&jobs, workers)?;
        loop {
            let mut row = match h.next(done + 1, todo.len(), t0)? {
                Next::End => return Ok(()),
                Next::Done(err) => {
                    done += 1;
                    errors += err as i64;
                    continue;
                }
                Next::Row(r) => r,
            };
            done += 1;
            let Value::Text(path) = row.get("path") else { return unsup("a row without a text path") };
            if let Some((b, k)) = tk.get(&path) {
                row.set("traktor_bpm", b.clone());
                row.set("traktor_camelot", k.clone());
            }
            if !o.tag_fields.is_empty() && !truthy(&row.get("error")) && truthy(&row.get("genre")) {
                if genre_held.is_none() {
                    genre_held = Some(if o.tag_fields.iter().any(|f| f == "genre") { h.held_genre()? } else { HashSet::new() });
                }
                let gh = genre_held.as_ref().unwrap();
                let terr = match colledit::write_tags(sql, cx, &path, &row, o.tag_fields, !gh.is_empty() && gh.contains(&path)) {
                    Err(Error::Unsupported(_)) => h.write_tags_py(&row, o.tag_fields, gh)?,
                    r => r?.map_or(Value::Null, Value::Text),
                };
                if truthy(&terr) {
                    row.set("error", t(&format!("tags: {}", pystr(&terr))));
                }
                let (size, mtime) = match c::stat(&path) {
                    Ok(s) => s,
                    Err(_) => h.stat_py(&path)?,
                };
                row.set("size", Value::Int(size));
                row.set("mtime", Value::Int(mtime));
            }
            c::save_row(sql, &mut row.0)?;
            let err = row.get("error");
            if truthy(&err) && !pystr(&err).starts_with("tags:") {
                errors += 1;
            }
            let rate = done as f64 / (now() - t0).max(1e-6);
            let eta = if rate != 0.0 { (todo.len() - done) as f64 / rate } else { 0.0 };
            let name = pathpy::name(&path, WIN)?;
            let genres = if truthy(&row.get("genre")) {
                match c::multi_genre(&|k| row.get(k)) {
                    Err(Error::Unsupported(_)) => h.multi_genre_py(&row)?,
                    r => r?.map_or(Value::Null, Value::Text),
                }
            } else {
                Value::Null
            };
            let col = row.get("color");
            let mut colour = if truthy(&col) { pystr(&col) } else { "-".into() };
            match row.get("color_confidence") {
                Value::Null => {}
                Value::Int(i) => colour += &format!(" ({})", fixed(i as f64, 2, false)),
                Value::Real(f) => colour += &format!(" ({})", fixed(f, 2, false)),
                _ => return unsup("a confidence that isn't a number"),
            }
            let bpm = row.get("bpm");
            let cam = [row.get("cnn_camelot"), row.get("camelot")].into_iter().find(truthy);
            let tail = if truthy(&genres) { pystr(&genres) } else if truthy(&err) { pystr(&err) } else { String::new() };
            let info = format!("{} {}  {} {}", pad(&if truthy(&bpm) { pystr(&bpm) } else { "-".into() }, 6, true),
                               pad(&cam.map_or("-".into(), |v| pystr(&v)), 3, true), pad(&colour, 14, false), tail);
            h.log(&format!("[{done}/{}  ~{} left] {} {}", todo.len(), fmt_time(eta).map_err(|e| Error::Py(format!("OverflowError: {e}")))?,
                           pad(&chars(&name, 44), 44, false), chars(&info, 80)))?;
        }
    })();
    match res {
        Ok(()) => h.close()?,
        Err(e) if h.is_interrupt(&e) => {
            h.log(&format!("\nStopped. {done} tracks saved; run the same command to continue."))?;
            h.stop()?;
        }
        Err(e) => {
            h.close()?;
            return Err(e);
        }
    }
    score_hype(sql, h, done > 0)?;
    apply_manual(sql, h, o.native_db)?;
    h.export_csv()?;
    let mut out = summary(sql, h, o)?;
    if let Json::Object(v) = &mut out {
        v.push(("this_run".into(), Json::Object(vec![
            ("analyzed".into(), Json::Int(done as i64)), ("errors".into(), Json::Int(errors)),
            ("minutes".into(), Json::Float(round1((now() - t0) / 60.0))),
        ])));
    }
    Ok(out)
}

/// How many files `scan` with no folders would analyse, read without writing anything: the DJ apps' `files`, Syncthing
/// conflict copies and anything under `skip_dirs` left out, against the rows that stay after the duplicate cleanup (a
/// decomposed spelling whose composed one has a row goes). For `colors apply`, which runs natively only when it's 0.
pub fn todo_count(sql: &mut dyn Sql, files: &[String], skip_dirs: &[String], rescan: bool) -> Result<usize> {
    let all = known_all(sql)?;
    let paths: HashSet<&String> = all.iter().collect();
    let dupes: HashSet<&String> = all.iter().filter(|p| {
        let n = crate::text::nfc(p);
        n != **p && paths.contains(&n)
    }).collect();
    let mut known: HashMap<String, (Value, Value)> = HashMap::new();
    for mut r in q(sql, "SELECT path, size, mtime FROM tracks WHERE error IS NULL OR error LIKE 'tags:%'", &[])? {
        let mtime = r.pop().unwrap_or(Value::Null);
        let size = r.pop().unwrap_or(Value::Null);
        if let Some(Value::Text(p)) = r.pop()
            && !dupes.contains(&p)
        {
            known.insert(p, (size, mtime));
        }
    }
    let files: HashSet<&String> = files.iter().collect();
    let mut n = 0;
    for f in files {
        if c::sync_conflict(f, WIN)? || skip_dirs.iter().any(|d| under(f, d, WIN)) {
            continue;
        }
        let Ok((size, mtime)) = c::stat(f) else { continue };
        let same = known.get(f).is_some_and(|(s, m)| py_eq(s, &Value::Int(size)) && py_eq(m, &Value::Int(mtime)));
        n += (rescan || !same) as usize;
    }
    Ok(n)
}

/// `fold_bpm`, a BPM that isn't finite left as it is (Python's looped forever on infinity).
pub fn fold_bpm(mut bpm: f64, lo: f64, hi: f64) -> f64 {
    if !bpm.is_finite() || bpm <= 0.0 {
        return bpm;
    }
    while bpm < lo {
        bpm *= 2.0;
    }
    while bpm >= hi {
        bpm /= 2.0;
    }
    bpm
}

/// load_traktor_info after library.track_info: {nfc(path): (folded whole BPM or None, Camelot)}, the BPMs set by hand
/// (`hand`: path, its text) over them. A BPM that isn't finite is None (Python's raised or hung on one).
pub fn traktor_info(info: &[(String, Value, Value)], hand: &[(String, String)], lo: f64, hi: f64)
                    -> Result<Vec<(String, Value, Value)>> {
    let mut out: Vec<(String, Value, Value)> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut put = |out: &mut Vec<(String, Value, Value)>, p: String, b: Value, k: Value| match at.get(&p) {
        Some(&i) => {
            out[i].1 = b;
            out[i].2 = k;
        }
        None => {
            at.insert(p.clone(), out.len());
            out.push((p, b, k));
        }
    };
    for (p, b, k) in info {
        let b = match b {
            Value::Null => Value::Null,
            Value::Int(0) => Value::Null,
            Value::Int(i) if i.unsigned_abs() <= 1 << 53 => folded(*i as f64, lo, hi),
            Value::Real(f) if *f == 0.0 => Value::Null,
            Value::Real(f) => folded(*f, lo, hi),
            _ => return unsup("a BPM that isn't a number"),
        };
        put(&mut out, c::nfc(p, MAC, WIN)?, b, k.clone());
    }
    for (p, v) in hand {
        let Some(b) = py::float(v) else { return unsup("a hand BPM float() refuses") };
        let k = out.iter().find(|e| &e.0 == p).map_or(Value::Null, |e| e.2.clone());
        put(&mut out, p.clone(), Value::Real(b), k);
    }
    Ok(out)
}

fn folded(b: f64, lo: f64, hi: f64) -> Value {
    let f = fold_bpm(b, lo, hi);
    if !f.is_finite() {
        return Value::Null;
    }
    match crate::tempo::round_bpm(Some(f)) {
        Some(r) => Value::Int(r),
        None => Value::Null,
    }
}

/// _migrate_genre_switch up to its apply_manual (the caller's).
pub fn migrate_genre_switch(sql: &mut dyn Sql) -> Result<()> {
    colledit::manual_table(sql)?;
    let hand = "path NOT IN (SELECT path FROM manual WHERE field='genre')";
    x(sql, &format!("UPDATE tracks SET trained_genre=my_genre, trained_genre_confidence=my_genre_confidence, \
                     nearest_genre=my_genre, nearest_genre_confidence=my_genre_confidence WHERE {hand}"), &[])?;
    x(sql, "UPDATE tracks SET my_genre=NULL, my_genre_confidence=NULL", &[])?;
    commit(sql)
}

pub trait GenreHooks {
    /// The track's genres from its cached scores at this BPM: None when it isn't in the cache (or the file is gone).
    fn genres(&mut self, path: &str, bpm: &Value) -> Result<Option<Vec<(Value, Value)>>>;
    /// refresh_my_genres(con).
    fn refresh(&mut self) -> Result<()>;
    fn export_csv(&mut self) -> Result<()>;
}

/// regenre(), after db().
pub fn regenre(sql: &mut dyn Sql, h: &mut dyn GenreHooks, bpm_sql: &str) -> Result<Json> {
    let rows = q(sql, &format!("SELECT path, genre, {bpm_sql} AS b FROM tracks WHERE type='track' \
                                AND (error IS NULL OR error LIKE 'tags:%')"), &[])?;
    let (mut changed, mut missing): (Vec<(String, i64)>, i64) = (vec![], 0);
    for r in &rows {
        let Value::Text(p) = &r[0] else { return unsup("a path that isn't text") };
        let Some(g) = h.genres(p, &r[2])? else {
            missing += 1;
            continue;
        };
        let at = |i: usize, k: usize| g.get(i).map_or(Value::Null, |e| if k == 0 { e.0.clone() } else { e.1.clone() });
        let new = at(0, 0);
        if !py_eq(&new, &r[1]) {
            let k = format!("{} → {}", pystr(&r[1]), pystr(&new));
            match changed.iter_mut().find(|e| e.0 == k) {
                Some(e) => e.1 += 1,
                None => changed.push((k, 1)),
            }
        }
        x(sql, "UPDATE tracks SET genre=?, genre_score=?, genre_2=?, genre_3=?, genre_2_score=?, genre_3_score=? WHERE path=?",
          &[new, at(0, 1), at(1, 0), at(2, 0), at(1, 1), at(2, 1), r[0].clone()])?;
    }
    commit(sql)?;
    h.refresh()?;
    h.export_csv()?;
    let total: i64 = changed.iter().map(|e| e.1).sum();
    changed.sort_by_key(|e| std::cmp::Reverse(e.1)); // Counter.most_common: by count, ties in first-seen order (a stable sort)
    Ok(Json::Object(vec![
        ("tracks".into(), Json::Int(rows.len() as i64 - missing)), ("not_in_cache".into(), Json::Int(missing)),
        ("top_genre_changed".into(), Json::Int(total)),
        ("changes".into(), Json::Object(changed.into_iter().map(|(k, n)| (k, Json::Int(n))).collect())),
    ]))
}

/// One track's own-genre predictions: (trained genre, confidence, nearest genre, confidence, path).
pub type Fit = (Value, Value, Value, Value, String);

/// refresh_my_genres' writes: `fits` the predictions when `predict` (None: no model or nothing cached), then the
/// switch's my_genre, committed (the hand values and the count are the caller's).
pub fn refresh_my_genres(sql: &mut dyn Sql, predict: bool, fits: Option<&[Fit]>, mode: &str) -> Result<()> {
    if predict {
        x(sql, "UPDATE tracks SET trained_genre=NULL, trained_genre_confidence=NULL, nearest_genre=NULL, \
                nearest_genre_confidence=NULL", &[])?;
        for (g, gc, n, nc, p) in fits.unwrap_or(&[]) {
            x(sql, "UPDATE tracks SET trained_genre=?, trained_genre_confidence=?, nearest_genre=?, \
                    nearest_genre_confidence=? WHERE path=?", &[g.clone(), gc.clone(), n.clone(), nc.clone(), t(p)])?;
        }
    }
    if mode == "starter" {
        x(sql, "UPDATE tracks SET my_genre=NULL, my_genre_confidence=NULL", &[])?;
    } else {
        let col = if mode == "both" { "trained_genre" } else { "nearest_genre" };
        x(sql, &format!("UPDATE tracks SET my_genre={col}, my_genre_confidence={col}_confidence"), &[])?;
    }
    commit(sql)
}

/// my_genres_preview: `hand` the paths with a hand-set genre (none outside the normal library).
pub fn my_genres_preview(sql: &mut dyn Sql, mode: &str, limit: i64, hand: &HashSet<String>) -> Result<Json> {
    let col = if mode == "both" { "trained_genre" } else { "nearest_genre" };
    let names = ["path", "artist", "title", "filename", "genre", "would_be", "confidence"];
    let rows = q(sql, &format!("SELECT path, artist, title, filename, genre, {col} AS would_be, {col}_confidence AS confidence \
                                FROM tracks WHERE {col} IS NOT NULL ORDER BY {col}, {col}_confidence DESC"), &[])?;
    let n = rows.len();
    let changes: Vec<Vec<Value>> = rows.into_iter()
        .filter(|r| !matches!(&r[0], Value::Text(p) if hand.contains(p)) && !py_eq(&r[5], &r[4])).collect();
    let mut by: Vec<(String, i64)> = vec![];
    for r in &changes {
        let Value::Text(g) = &r[5] else { return unsup("a genre that isn't text") };
        match by.iter_mut().find(|e| &e.0 == g) {
            Some(e) => e.1 += 1,
            None => by.push((g.clone(), 1)),
        }
    }
    let len = changes.len() as i64;
    let end = if limit < 0 { (len + limit).max(0) } else { limit.min(len) } as usize;
    let tracks = changes[..end].iter().map(|r| {
        Ok(Json::Object(names.iter().zip(r).map(|(k, v)| Ok((k.to_string(), colledit::to_json(v)?))).collect::<Result<_>>()?))
    }).collect::<Result<Vec<_>>>()?;
    Ok(Json::Object(vec![
        ("mode".into(), Json::Str(mode.into())), ("changes".into(), Json::Int(len)), ("same".into(), Json::Int(n as i64 - len)),
        ("by_genre".into(), Json::Object(by.into_iter().map(|(k, v)| (k, Json::Int(v))).collect())),
        ("tracks".into(), Json::List(tracks)),
    ]))
}

/// main_scan's `--write-tags`: the fields, or Python's SystemExit text. The unknown ones in the order typed (Python
/// listed a set: a different order from run to run).
pub fn scan_fields(text: &str) -> Result<Vec<String>> {
    let mut fields = Vec::new();
    for f in text.split(',') {
        fields.push(py::lower(py::strip(f)));
    }
    let mut bad: Vec<&str> = Vec::new();
    for f in &fields {
        if !["genre", "bpm", "key", "camelot"].contains(&f.as_str()) && !bad.contains(&f.as_str()) {
            bad.push(f);
        }
    }
    if !bad.is_empty() {
        return Err(Error::Py(format!("SystemExit: --write-tags accepts genre,bpm,key,camelot (got {})", bad.join(", "))));
    }
    if fields.iter().any(|f| f == "key") && fields.iter().any(|f| f == "camelot") {
        return Err(Error::Py("SystemExit: Pick either key or camelot for the key tag, not both.".into()));
    }
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A path as this OS writes it (Windows: str(Path("/a")) is "\\a").
    fn w(p: &str) -> String {
        if cfg!(windows) { p.replace('/', "\\") } else { p.to_string() }
    }

    #[test]
    fn fields() {
        assert_eq!(scan_fields(" Genre ,BPM").unwrap(), ["genre", "bpm"]);
        assert!(matches!(scan_fields("x,genre,y,x"), Err(Error::Py(m)) if m.ends_with("(got x, y)")));
        assert!(matches!(scan_fields("key,camelot"), Err(Error::Py(m)) if m.contains("not both")));
    }

    #[test]
    fn fold() {
        assert_eq!(fold_bpm(f64::INFINITY, 85.0, 220.0), f64::INFINITY);
        assert_eq!(fold_bpm(60.0, 85.0, 220.0), 120.0);
        assert_eq!(fold_bpm(300.0, 85.0, 220.0), 150.0);
        let v = traktor_info(&[(w("/a"), Value::Real(f64::INFINITY), Value::Null), (w("/b"), Value::Real(63.0), t("8A"))],
                             &[(w("/b"), " 140 ".into()), (w("/c"), "90".into())], 85.0, 220.0).unwrap();
        assert_eq!(v[0].1, Value::Null);
        assert_eq!((v[1].1.clone(), v[1].2.clone()), (Value::Real(140.0), t("8A")));
        assert_eq!(v[2].0, w("/c"));
    }

    /// tests/test_scanloop_rust.py's traktor_info_not_finite_is_none (docs/RUST-tests.md, 15-7e2): Python's
    /// load_traktor_info raised or hung on an infinite BPM; a NaN one is None too.
    #[test]
    fn traktor_info_not_finite_is_none() {
        let v = traktor_info(&[(w("/a.mp3"), Value::Real(f64::INFINITY), t("8A")), (w("/b.mp3"), Value::Real(f64::NAN), Value::Null),
                               (w("/c.mp3"), Value::Real(63.0), t("1B"))], &[], 85.0, 220.0).unwrap();
        assert_eq!(v, [(w("/a.mp3"), Value::Null, t("8A")), (w("/b.mp3"), Value::Null, Value::Null),
                       (w("/c.mp3"), Value::Int(126), t("1B"))]);
    }

    #[test]
    fn padding() {
        assert_eq!(pad("é", 3, true), "  é");
        assert_eq!(pystr(&Value::Real(126.0)), "126.0");
        assert_eq!(round1(0.04), 0.0);
    }
}
