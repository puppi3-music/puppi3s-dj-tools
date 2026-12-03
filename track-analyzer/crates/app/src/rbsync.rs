//! `sync` and `sync --copy` with Rekordbox chosen (docs/RUST.md stage 14-2, thirteenth part): rekordbox.py's writers
//! (_write with its backup and clock, sync, set_colors, set_genres, write_hype, write_playlists, write_cues,
//! write_grids, shift_grids, sync_tracks, undo) on crates/library's write session (rbwrite, stage 10), and the steps of
//! sync.run that call them (cues._apply_rekordbox, gridfix._apply_rekordbox, setplan.crates_to_traktor, sync._samples,
//! the copy's steps from Traktor). A child of native.rs: its helpers are used as they are.
//!
//! What would go to Python (a master.db the session or the reader can't take, trained genres, new cue approvals, a
//! saved sample not listed yet) is found before the first step writes, as for Traktor.

use super::*;
use library::rbwrite::{self as rw, Session, WErr};
use library::rekordbox::{self as rbl, Val};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicI64, Ordering};

const BACKUPS: &str = "rekordbox-backups";
const KEEP_BACKUPS: usize = 10;
const PLAYLIST: i64 = 0;
const FOLDER: i64 = 1;
const SMART: i64 = 4;
/// rekordbox.OUR_TO_RB: our colour 1-7 as Rekordbox's colour ID.
const OUR_TO_RB: [i64; 7] = [2, 3, 4, 5, 7, 8, 1];
const CUE_COLOR_POINT: i64 = 1;
const CUE_COLOR_LOOP: i64 = 21;
/// rekordbox.CLOCK_ENV: "<epoch seconds>,<seed>", the native gate's clock on both sides.
const CLOCK_ENV: &str = "TRACK_ANALYZER_REKORDBOX_CLOCK";
static ENV_WRITES: AtomicI64 = AtomicI64::new(0);
const NOGRID: &str = "nogrid";
const RB_SAMPLES: &str = "Track Analyzer loops";
/// pyrekordbox's smart-list values as rekordbox._RsMaster passes them: LogicalOperator.ALL, auto update off,
/// Property.GENRE, Operator.CONTAINS / NOT_CONTAINS.
const SMART_ALL: &str = "1";
const OP_CONTAINS: i64 = 8;
const OP_NOT_CONTAINS: i64 = 9;

type Stats = Vec<(String, Json)>;
/// An ANLZ file's PQTZ beats: (beat in the bar, tempo × 100, time in ms).
type Beats = Vec<(u16, u16, u32)>;
/// One of Traktor's cue points or loops: (ms, loop, hotcue, name, bars).
pub(super) type TkCue = (f64, bool, i64, Option<String>, Option<f64>);
/// A grid fix written: (path, shift, bpm, new grid).
type GridDone = Vec<(String, i64, f64, f64)>;
/// A smart playlist's conditions: (operator, value).
type Conds = Vec<(i64, String)>;
/// run_steps's answer: (how it ended, the steps' reports, changed, (step, backup) for the undo).
type Ran = (Result<(), Error>, Stats, bool, Vec<(String, String)>);
/// sync._diff's changes: genres {path: (now, new)} and colours {path: (now, new)}.
type Diffs = (Vec<(String, (Option<String>, String))>, Vec<(String, (Option<i64>, i64))>);

fn werr(e: WErr) -> Error {
    match e {
        WErr::Unsupported(m) => Error::Unsupported(m),
        WErr::Py(m) => Error::Py(m),
    }
}

/// The message of an error rekordbox._RsMaster's caller sees as a ValueError (the Python bindings' werr, crates/py
/// until stage 15-9, mapped every kind but SystemExit, OSError and RuntimeError to one).
fn value_error(e: &WErr) -> Option<String> {
    let WErr::Py(m) = e else { return None };
    match m.split_once(": ") {
        Some((k, _)) if ["SystemExit", "OSError", "RuntimeError"].contains(&k) => None,
        Some((_, r)) => Some(r.to_string()),
        None => Some(m.clone()),
    }
}

fn strs(v: &[String]) -> Json {
    Json::List(v.iter().cloned().map(Json::Str).collect())
}

fn int(n: usize) -> Json {
    Json::Int(n as i64)
}

/// rekordbox.norm_path.
pub(super) fn norm(p: &str) -> String {
    let p = library::text::nfc(p);
    if cfg!(windows) && p.len() > 2 && p.as_bytes()[0].is_ascii_alphabetic() && &p[1..3] == ":/" {
        return p.replace('/', "\\");
    }
    p
}

fn rb_to_our(c: i64) -> Option<i64> {
    super::rb_to_our(c)
}

/// rekordbox.color_id on a row's ColorID.
fn color_of(v: &Val) -> Result<i64, Error> {
    let n = rbl::color_id(v).map_err(Error::Unsupported)?;
    Ok(if (1..=8).contains(&n) { n } else { 0 })
}

/// Python's round(x) on a float: ties to even.
fn pround(x: f64) -> Result<i64, Error> {
    if !x.is_finite() || x.abs() > 9e15 {
        return bad_value();
    }
    Ok(x.round_ties_even() as i64)
}

fn name_of(p: &str) -> String {
    library::write::path_name(p).to_string()
}

// ---- finding master.db, Rekordbox running, the clock -----------------------------------------------------------

/// rekordbox.find_collection(db).
pub(super) fn find(db: Option<&str>) -> Result<PathBuf, Error> {
    library::find::find_database(&tk::settings(), db).map(PathBuf::from)
}

pub(super) fn running() -> Option<bool> {
    if std::env::var("TRACK_ANALYZER_CONTAINER").as_deref() == Ok("1") {
        return None;
    }
    if cfg!(windows) {
        let out = std::process::Command::new("tasklist").args(["/FO", "CSV", "/NH"]).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
        return rw::running_from(true, out.status.code().unwrap_or(-1) as i64, &text);
    }
    let out = std::process::Command::new("pgrep").args(["-x", "rekordbox"]).output().ok()?;
    rw::running_from(false, out.status.code().unwrap_or(-1) as i64, &String::from_utf8_lossy(&out.stdout))
}

/// rekordbox.check_closed(dry_run, what). Unclear with nobody's answer: ConfirmClosed.
pub(super) fn check_closed(dry: bool, what: &str) -> Result<(), Error> {
    if dry {
        return Ok(());
    }
    match running() {
        Some(true) => tk::exit(format!("Rekordbox is running. Quit Rekordbox first, then try {what} again.")),
        Some(false) => Ok(()),
        None if tk::closed_confirmed() => Ok(()),
        None => tk::confirm_closed("Rekordbox", false), // rekordbox.check_closed never asks in the terminal
    }
}

/// One write's clock: rekordbox.write_clock (now with no whole second; the gate's env clock a second later per write).
struct Clock {
    now: rw::Moment,
    stamp: String,
    date: String,
    seed: Option<u64>,
}

fn local(secs: i64) -> Result<[i64; 6], Error> {
    match library::localtime::local(secs) {
        Some(tm) => Ok(library::localtime::fields(&tm)),
        None => bad_value(),
    }
}

fn write_clock() -> Result<Clock, Error> {
    let (secs, us, seed) = match std::env::var(CLOCK_ENV) {
        Ok(e) if !e.is_empty() => {
            let Some((a, b)) = e.split_once(',') else { return bad_value() };
            let (Ok(a), Ok(b)) = (a.trim().parse::<i64>(), b.trim().parse::<i64>()) else { return bad_value() };
            let k = ENV_WRITES.fetch_add(1, Ordering::Relaxed);
            (a + k, 123456, Some((b + k) as u64))
        }
        _ => {
            let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(un)?;
            (d.as_secs() as i64, d.subsec_micros() as i64, None)
        }
    };
    let us = if us == 0 { 1 } else { us };
    let t = local(secs)?;
    Ok(Clock {
        now: rw::Moment { secs, us },
        stamp: format!("{:04}{:02}{:02}-{:02}{:02}{:02}", t[0], t[1], t[2], t[3], t[4], t[5]),
        date: format!("{:04}-{:02}-{:02}", t[0], t[1], t[2]),
        seed,
    })
}

/// Before a sync's first step writes: master.db opens as a write session and reads (else Python's pyrekordbox would
/// take it: a hand-off). Not found: each step says so.
fn probe(db: Option<&str>) -> Result<(), Error> {
    let path = match find(db) {
        Ok(p) => p,
        Err(e) if system_exit(&e).is_some() => return Ok(()),
        Err(e) => return Err(e),
    };
    if !path.is_file() {
        return Ok(());
    }
    match Session::open(&path, rw::Moment { secs: 0, us: 1 }, rw::Ids::Seeded(0)) {
        Ok(s) => drop(s),
        Err(WErr::Unsupported(m)) => return Err(Error::Unsupported(m)),
        Err(_) => {}
    }
    rbl::load(&path).map_err(|e| Error::Py(format!("ValueError: Couldn't read Rekordbox's database: {e}")))?;
    Ok(())
}

// ---- _write ------------------------------------------------------------------------------------------------------

/// rekordbox._write: master.db found, Rekordbox closed, `collection` and `dry_run` in the stats, a backup (before
/// opening), change(session, stats, today) says whether it changed anything, then commit (or roll back), the mark
/// for undo and the log lines.
fn write(db: Option<&str>, dry: bool, what: &str, stats: &mut Stats,
         change: impl FnOnce(&mut Session, &mut Stats, &str) -> Result<bool, Error>) -> Result<(), Error> {
    let path = find(db)?;
    check_closed(dry, what)?;
    tk::put(stats, "collection", Json::Str(path.display().to_string()));
    tk::put(stats, "dry_run", Json::Bool(dry));
    let clk = write_clock()?;
    let saved = if dry { None } else { Some(rw::backup(&path, &host::home().join(BACKUPS), &clk.stamp, KEEP_BACKUPS).map_err(werr)?) };
    let ids = clk.seed.map(rw::Ids::Seeded).unwrap_or(rw::Ids::Os);
    let mut s = match Session::open(&path, clk.now, ids) {
        Ok(s) => s,
        Err(WErr::Unsupported(m)) => {
            if let Some(b) = &saved {
                let _ = std::fs::remove_dir_all(b);
            }
            return Err(Error::Unsupported(m));
        }
        Err(e) => return Err(werr(e)),
    };
    let changed = change(&mut s, stats, &clk.date)?;
    tk::put(stats, "changed", Json::Bool(changed));
    if dry || !changed {
        drop(s);
    } else {
        s.commit().map_err(werr)?;
    }
    let Some(saved) = saved else { return Ok(()) };
    if !changed {
        std::fs::remove_dir_all(&saved)?;
        return Ok(());
    }
    rw::mark_written(&saved, &path).map_err(werr)?;
    tk::put(stats, "backup", Json::Str(saved.display().to_string()));
    host::log(&format!("Updated {}\nBackup: {}", path.display(), saved.display()));
    Ok(())
}

/// rekordbox.undo(db, force): the backup restored.
pub(super) fn undo(db: Option<&str>, force: bool) -> Result<String, Error> {
    let path = find(db)?;
    check_closed(false, "the undo")?;
    Ok(rw::undo(&path, &host::home().join(BACKUPS), force).map_err(werr)?.display().to_string())
}

/// rekordbox._content_by_path: {norm path: row} for tracks not deleted, as a dict (a later row takes an earlier
/// one's place).
fn by_path(s: &Session) -> Result<Vec<(String, rw::Content)>, Error> {
    let mut out: Vec<(String, rw::Content)> = vec![];
    let mut at: HashMap<String, usize> = HashMap::new();
    for c in s.contents().map_err(werr)? {
        if !c.path.truthy() || c.deleted.truthy() {
            continue;
        }
        let Val::Text(p) = &c.path else { return bad_value() };
        let k = norm(p);
        match at.get(&k) {
            Some(&i) => out[i].1 = c,
            None => {
                at.insert(k.clone(), out.len());
                out.push((k, c));
            }
        }
    }
    Ok(out)
}

/// rekordbox._genre_row: the genre's ID, made once per write.
fn genre_row(s: &mut Session, name: &str, made: &mut HashMap<String, String>) -> Result<String, Error> {
    if let Some(id) = made.get(name) {
        return Ok(id.clone());
    }
    let id = match s.genre_first(name).map_err(werr)? {
        Some(id) => id,
        None => s.add_genre(name).map_err(werr)?,
    };
    made.insert(name.to_string(), id.clone());
    Ok(id)
}

// ---- the writers -------------------------------------------------------------------------------------------------

/// rekordbox.set_colors(changes, None, dry_run): {path: (colour it must have now, new colour)}.
pub(super) fn set_colors(changes: &[(String, (Option<i64>, i64))], dry: bool) -> Result<Stats, Error> {
    let want: HashMap<&str, (Option<i64>, i64)> = changes.iter().map(|(p, c)| (p.as_str(), *c)).collect();
    let mut stats: Stats = vec![("colours_changed".into(), Json::Int(0)), ("skipped_changed_since".into(), Json::Int(0))];
    let (mut examples, mut done, mut changed) = (vec![], HashSet::new(), vec![]);
    write(None, dry, "the colours", &mut stats, |s, st, _| {
        let (mut n, mut skipped) = (0, 0);
        for (p, c) in by_path(s)? {
            let Some(&(expect, to)) = want.get(p.as_str()) else { continue };
            done.insert(p.clone());
            if rb_to_our(color_of(&c.color)?) != expect {
                skipped += 1;
                continue;
            }
            s.set_content(&c.id, "ColorID", &Val::Text(OUR_TO_RB[to as usize - 1].to_string())).map_err(werr)?;
            n += 1;
            examples.push(format!("{}: {} → {}", name_of(&p), expect.map_or("(none)", |e| COLOR_NAMES[e as usize - 1]),
                                  COLOR_NAMES[to as usize - 1]));
            changed.push(p);
        }
        tk::put(st, "colours_changed", int(n));
        tk::put(st, "skipped_changed_since", int(skipped));
        Ok(!changed.is_empty())
    })?;
    stats.push(("not_in_collection".into(), int(changes.len() - done.len())));
    stats.push(("changes".into(), strs(&examples)));
    if stats.iter().any(|(k, v)| k == "changed" && v.truthy()) && !dry && db_path().exists() {
        let mut con = Con::open(&db_path()).map_err(sql)?;
        let ps: Vec<Value> = changed.into_iter().map(Value::Text).collect();
        colledit::accept_guesses(&mut con, &ps)?;
        con.commit().map_err(sql)?;
    }
    Ok(stats)
}

/// rekordbox.set_genres(changes, None, dry_run): {path: (genre it must have now or None, new genre)}.
fn set_genres(changes: &[(String, (Option<String>, String))], dry: bool) -> Result<Stats, Error> {
    let want: HashMap<&str, &(Option<String>, String)> = changes.iter().map(|(p, c)| (p.as_str(), c)).collect();
    let mut stats: Stats = vec![("genres_changed".into(), Json::Int(0)), ("skipped_changed_since".into(), Json::Int(0))];
    let (mut examples, mut done) = (vec![], HashSet::new());
    write(None, dry, "the genres", &mut stats, |s, st, _| {
        let mut made = HashMap::new();
        let (mut n, mut skipped) = (0, 0);
        for (p, c) in by_path(s)? {
            let Some((expect, to)) = want.get(p.as_str()) else { continue };
            done.insert(p.clone());
            let cur = c.genre.as_deref().map(library::py::strip).filter(|g| !g.is_empty());
            if cur != expect.as_deref() {
                skipped += 1;
                continue;
            }
            let g = genre_row(s, to, &mut made)?;
            s.set_genre(&c.id, Some(&g)).map_err(werr)?;
            n += 1;
            examples.push(format!("{}: {} → {to}", name_of(&p), expect.as_deref().unwrap_or("(none)")));
        }
        tk::put(st, "skipped_changed_since", int(skipped));
        tk::put(st, "genres_changed", int(n));
        Ok(n > 0)
    })?;
    stats.push(("not_in_collection".into(), int(changes.len() - done.len())));
    stats.push(("changes".into(), strs(&examples)));
    Ok(stats)
}

/// rekordbox.write_hype(hype, None, dry_run, remove, comment2_only): 'Hype NN' at the end of Comments (remove: taken
/// out again; comment2_only: Rekordbox has no Comment 2, nothing changes).
pub(super) fn write_hype(hype: &HashMap<String, i64>, dry: bool, remove: bool, comment2_only: bool) -> Result<Stats, Error> {
    let mut stats: Stats = ["comment_updated", "already_up_to_date", "kept_your_text"].iter().map(|k| (k.to_string(), Json::Int(0))).collect();
    let mut examples: Vec<String> = vec![];
    write(None, dry, "the hype", &mut stats, |s, st, _| {
        if comment2_only {
            return Ok(false);
        }
        let (mut upd, mut same, mut kept) = (0, 0, 0);
        for (p, c) in by_path(s)? {
            let want = if remove { None } else { hype.get(&p).copied() };
            if want.is_none() && !remove {
                continue;
            }
            let cur = match &c.comment {
                Val::Null => String::new(),
                Val::Text(t) => t.clone(),
                _ => return bad_value(),
            };
            let new = library::text::with_hype(Some(&cur), want);
            if new == cur {
                same += want.is_some() as usize;
                continue;
            }
            s.set_content(&c.id, "Commnt", &Val::Text(new.clone())).map_err(werr)?;
            upd += 1;
            kept += !library::py::strip(library::text::hype_sub(&cur)).is_empty() as usize;
            if examples.len() < 15 {
                examples.push(format!("{}: {} → {}", name_of(&p), if cur.is_empty() { "(empty)" } else { &cur },
                                      if new.is_empty() { "(empty)" } else { &new }));
            }
        }
        tk::put(st, "comment_updated", int(upd));
        tk::put(st, "already_up_to_date", int(same));
        tk::put(st, "kept_your_text", int(kept));
        Ok(upd > 0)
    })?;
    stats.push(("examples".into(), strs(&examples)));
    Ok(stats)
}

fn pl_name(p: &rw::Playlist) -> Option<&str> {
    p.name.text()
}

/// rekordbox._root_folder's search: the folders of this name under the root.
fn root_folders(s: &Session, name: &str) -> Result<Vec<rw::Playlist>, Error> {
    Ok(s.playlists().map_err(werr)?.into_iter()
        .filter(|p| pl_name(p) == Some(name) && p.attribute == FOLDER && p.parent.as_deref() == Some("root")).collect())
}

/// rekordbox.write_playlists(lists, folder, db, dry_run, first, what): {name: [paths] or None to remove}.
pub(super) fn write_playlists(lists: &[(String, Option<Vec<String>>)], folder: &str, db: Option<&str>, dry: bool, first: bool,
                   what: &str) -> Result<Stats, Error> {
    let mut stats: Stats = vec![
        ("folder".into(), Json::Str(folder.into())), ("playlists".into(), Json::Object(vec![])),
        ("removed".into(), Json::List(vec![])), ("replaced".into(), Json::List(vec![])),
        ("not_in_rekordbox".into(), Json::Int(0)), ("missing".into(), Json::List(vec![])),
    ];
    write(db, dry, what, &mut stats, |s, st, _| {
        let rows: HashMap<String, String> = by_path(s)?.into_iter().map(|(p, c)| (p, c.id)).collect();
        let make = lists.iter().any(|(_, v)| v.is_some());
        let parent = match root_folders(s, folder)?.into_iter().next() {
            Some(p) => p.id,
            None if make => s.create_playlist(folder, None, None, FOLDER, None).map_err(werr)?,
            None => return Ok(false),
        };
        // a dict by name: a later child takes an earlier one's place
        let mut kids: Vec<(Option<String>, String)> = vec![];
        for p in s.playlists().map_err(werr)? {
            if p.parent.as_deref() != Some(parent.as_str()) {
                continue;
            }
            let n = pl_name(&p).map(str::to_string);
            match kids.iter_mut().find(|k| k.0 == n) {
                Some(k) => k.1 = p.id,
                None => kids.push((n, p.id)),
            }
        }
        let (mut written, mut removed, mut replaced, mut missing, mut n_missing): (Stats, Vec<String>, Vec<String>, Vec<String>, i64) =
            (vec![], vec![], vec![], vec![], 0);
        for (name, paths) in lists {
            if let Some(i) = kids.iter().position(|k| k.0.as_deref() == Some(name.as_str())) {
                let (_, id) = kids.remove(i);
                s.delete_playlist(&id).map_err(werr)?;
                if paths.is_none() { removed.push(name.clone()) } else { replaced.push(name.clone()) }
            }
            let Some(paths) = paths else { continue };
            let pl = s.create_playlist(name, Some(&parent), if first { Some(1) } else { None }, PLAYLIST, None).map_err(werr)?;
            let mut n = 0;
            for p in paths {
                match rows.get(&norm(p)) {
                    None => {
                        n_missing += 1;
                        missing.push(p.clone());
                    }
                    Some(c) => {
                        n += 1;
                        s.add_to_playlist(&pl, c, Some(n)).map_err(werr)?;
                    }
                }
            }
            tk::put(&mut written, name, Json::Int(n));
        }
        if kids.is_empty() && written.is_empty() {
            s.delete_playlist(&parent).map_err(werr)?;
        }
        let changed = !written.is_empty() || !removed.is_empty();
        tk::put(st, "playlists", Json::Object(written));
        tk::put(st, "removed", strs(&removed));
        tk::put(st, "replaced", strs(&replaced));
        tk::put(st, "not_in_rekordbox", Json::Int(n_missing));
        tk::put(st, "missing", strs(&missing));
        Ok(changed)
    })?;
    Ok(stats)
}

// ---- one track's fields: the tempo view and edit ----------------------------------------------------------------

/// The fields tempo_load, tempo_unload and set_track change, as rekordbox.py names them.
const FIELDS: [&str; 3] = ["Genre", "ColorID", "Commnt"];

/// {Genre: name or None, ColorID: str(c.ColorID or "0"), Commnt: c.Commnt or ""}, in FIELDS' order.
fn cur_fields(c: &rw::Content) -> Result<[Option<String>; 3], Error> {
    let color = match &c.color {
        Val::Null | Val::Int(0) => "0".to_string(),
        Val::Int(n) => n.to_string(),
        Val::Text(t) if t.is_empty() => "0".to_string(),
        Val::Text(t) => t.clone(),
        _ => return bad_value(),
    };
    let comment = match &c.comment {
        Val::Null => String::new(),
        Val::Text(t) => t.clone(),
        _ => return bad_value(),
    };
    Ok([c.genre.clone(), Some(color), Some(comment)])
}

fn field_at(f: &str) -> Result<usize, Error> {
    FIELDS.iter().position(|x| *x == f).map_or_else(bad_value, Ok)
}

/// rekordbox._set_fields: Genre through its row (None or "" clears it), the others as they are.
fn set_fields(s: &mut Session, id: &str, fields: &[(String, Option<String>)], made: &mut HashMap<String, String>) -> Result<(), Error> {
    for (f, w) in fields {
        if f == "Genre" {
            let g = match w.as_deref().filter(|w| !w.is_empty()) {
                Some(w) => Some(genre_row(s, w, made)?),
                None => None,
            };
            s.set_genre(id, g.as_deref()).map_err(werr)?;
        } else {
            field_at(f)?;
            s.set_content(id, f, &w.clone().map_or(Val::Null, Val::Text)).map_err(werr)?;
        }
    }
    Ok(())
}

/// One track's values in the view, as tempo.load_rekordbox builds them: the genre (None to keep), the colour's
/// positions (None when the colour is held: kept) and the hype.
pub(super) struct ViewRb {
    pub genre: Option<String>,
    pub colour: Option<(Option<f64>, Option<f64>)>,
    pub hype: Option<i64>,
}

/// rekordbox.tempo_load(view, None, dry_run): (stats, remembered {path: {field: [yours, view]}}).
pub(super) fn tempo_load(view: &HashMap<String, ViewRb>, dry: bool) -> Result<(Stats, Vec<(String, Json)>), Error> {
    let mut stats: Stats = ["tracks_in_view", "genres_set", "colours_moved", "hype_set"].iter().map(|k| (k.to_string(), Json::Int(0))).collect();
    let (mut remembered, mut examples): (Vec<(String, Json)>, Vec<String>) = (vec![], vec![]);
    let show = |f: &str, x: &Option<String>| -> Result<String, Error> {
        if f == "ColorID" {
            let o = rb_to_our(rbl::color_id(&x.clone().map_or(Val::Null, Val::Text)).map_err(Error::Unsupported)?);
            return Ok(o.map_or("no colour".into(), |o| COLOR_NAMES[o as usize - 1].to_string()));
        }
        Ok(x.clone().filter(|x| !x.is_empty()).unwrap_or_else(|| "(empty)".into()))
    };
    write(None, dry, "the tempo view", &mut stats, |s, st, _| {
        let mut made = HashMap::new();
        let mut n = [0i64; 4];
        for (p, c) in by_path(s)? {
            let Some(v) = view.get(&p) else { continue };
            n[0] += 1;
            let cur = cur_fields(&c)?;
            let mut want: Vec<(usize, Option<String>)> = vec![];
            if let Some(g) = v.genre.as_ref().filter(|g| !g.is_empty()) {
                want.push((0, Some(g.clone())));
            }
            if let Some((vp, np)) = v.colour {
                let yours = rb_to_our(color_of(&c.color)?);
                let col = library::tempo::shifted_colour(yours, vp, np).map_err(|e| Error::Py(format!("ValueError: {e}")))?;
                if let Some(col) = col.filter(|c| *c != 0) {
                    want.push((1, Some(OUR_TO_RB[col as usize - 1].to_string())));
                }
            }
            if let Some(h) = v.hype {
                want.push((2, Some(library::text::with_hype(cur[2].as_deref(), Some(h)))));
            }
            let changed: Vec<(usize, Option<String>, Option<String>)> = want.into_iter()
                .filter(|(f, w)| *w != cur[*f]).map(|(f, w)| (f, cur[f].clone(), w)).collect();
            if changed.is_empty() {
                continue;
            }
            let fields: Vec<(String, Option<String>)> = changed.iter().map(|(f, _, w)| (FIELDS[*f].to_string(), w.clone())).collect();
            set_fields(s, &c.id, &fields, &mut made)?;
            let ostr = |x: &Option<String>| x.clone().map_or(Json::Null, Json::Str);
            tk::put(&mut remembered, &p, Json::Object(changed.iter()
                .map(|(f, a, b)| (FIELDS[*f].to_string(), Json::List(vec![ostr(a), ostr(b)]))).collect()));
            let has = |k: usize| changed.iter().any(|x| x.0 == k);
            n[1] += has(0) as i64;
            n[2] += has(1) as i64;
            n[3] += has(2) as i64;
            if examples.len() < 12 && (has(0) || has(1)) {
                let parts: Vec<String> = changed.iter().filter(|x| x.0 != 2)
                    .map(|(f, a, b)| Ok(format!("{} → {}", show(FIELDS[*f], a)?, show(FIELDS[*f], b)?))).collect::<Result<_, Error>>()?;
                examples.push(format!("{}: {}", name_of(&p), parts.join("; ")));
            }
        }
        for (k, v) in ["tracks_in_view", "genres_set", "colours_moved", "hype_set"].iter().zip(n) {
            tk::put(st, k, Json::Int(v));
        }
        Ok(!remembered.is_empty())
    })?;
    stats.push(("examples".into(), strs(&examples)));
    Ok((stats, remembered))
}

/// One track's remembered changes: (field, yours, the view's).
pub(super) type Remembered = Vec<(String, Option<String>, Option<String>)>;

/// rekordbox.tempo_unload(tracks, None, dry_run): what tempo_load remembered put back; a field changed in Rekordbox
/// while the view was loaded is kept.
pub(super) fn tempo_unload(tracks: &HashMap<String, Remembered>, dry: bool) -> Result<Stats, Error> {
    for t in tracks.values() {
        for (f, _, _) in t {
            field_at(f)?; // Python would setattr any other name
        }
    }
    let mut stats: Stats = vec![("restored".into(), Json::Int(0)), ("kept_your_changes".into(), Json::Int(0))];
    let mut kept: Vec<String> = vec![];
    write(None, dry, "switching back from the tempo view", &mut stats, |s, st, _| {
        let mut made = HashMap::new();
        let (mut restored, mut keep) = (0i64, 0i64);
        for (p, c) in by_path(s)? {
            let Some(t) = tracks.get(&p) else { continue };
            let cur = cur_fields(&c)?;
            let mut back: Vec<(String, Option<String>)> = vec![];
            for (f, yours, view) in t {
                let now = &cur[field_at(f)?];
                if now == view {
                    match back.iter_mut().find(|x| x.0 == *f) {
                        Some(x) => x.1 = yours.clone(),
                        None => back.push((f.clone(), yours.clone())),
                    }
                    restored += 1;
                } else if now != yours {
                    keep += 1;
                    if kept.len() < 30 {
                        let e = |x: &Option<String>| x.clone().filter(|x| !x.is_empty()).unwrap_or_else(|| "(empty)".into());
                        kept.push(format!("{}: {f} {} (view had {})", name_of(&p), e(now), e(view)));
                    }
                }
            }
            set_fields(s, &c.id, &back, &mut made)?;
        }
        tk::put(st, "restored", Json::Int(restored));
        tk::put(st, "kept_your_changes", Json::Int(keep));
        Ok(restored > 0)
    })?;
    stats.push(("kept".into(), strs(&kept)));
    Ok(stats)
}

/// rekordbox.set_track(path, colour, genre, hype, None, dry_run): one track's colour (our 1-7), genre (Some("")
/// clears it) and the Hype in Comment only where Comment already has one; None leaves a field as it is.
pub(super) fn set_track(path: &str, colour: Option<i64>, genre: Option<String>, hype: Option<i64>, dry: bool) -> Result<Stats, Error> {
    if let Some(st) = tk::tempo_state()? {
        let Json::Object(_) = &st else { return bad_value() };
        if matches!(jget(&st, "app"), Some(Json::Str(a)) if a == "rekordbox") {
            return tk::exit("A tempo view is loaded in Rekordbox: switch it back to normal on the Tempo tab first.");
        }
    }
    let mut stats: Stats = vec![("changed_fields".into(), Json::List(vec![]))];
    let key = norm(path);
    write(None, dry, "this edit", &mut stats, |s, st, _| {
        let Some((_, c)) = by_path(s)?.into_iter().find(|(p, _)| *p == key) else {
            // not an error: the edit still lands in the analyzer (and the backup is dropped)
            tk::put(st, "not_in_collection", Json::Bool(true));
            return Ok(false);
        };
        let cur = cur_fields(&c)?;
        let mut want: Vec<(usize, Option<String>)> = vec![];
        if let Some(k) = colour.filter(|k| *k != 0) {
            if !(1..=7).contains(&k) {
                return bad_value();
            }
            want.push((1, Some(OUR_TO_RB[k as usize - 1].to_string())));
        }
        if let Some(g) = &genre {
            want.push((0, Some(g.clone()).filter(|g| !g.is_empty())));
        }
        if let Some(h) = hype
            && library::text::hype_at(cur[2].as_deref().unwrap_or("")).is_some()
        {
            want.push((2, Some(library::text::with_hype(cur[2].as_deref(), Some(h)))));
        }
        let changed: Vec<(String, Option<String>)> = want.into_iter().filter(|(f, w)| *w != cur[*f])
            .map(|(f, w)| (FIELDS[f].to_string(), w)).collect();
        set_fields(s, &c.id, &changed, &mut HashMap::new())?;
        let mut names: Vec<String> = changed.iter().map(|x| x.0.clone()).collect();
        names.sort();
        tk::put(st, "changed_fields", strs(&names));
        Ok(!changed.is_empty())
    })?;
    Ok(stats)
}

/// One of a track's cue rows as write_cues and shift_grids change them.
struct Q {
    id: String,
    kind: Option<i64>,
    in_ms: Option<i64>,
    out_ms: Option<i64>,
}

fn slot(q: &Q) -> i64 {
    q.kind.and_then(|k| rbl::HOT_CUE_KINDS.iter().position(|x| *x == k)).map_or(-1, |i| i as i64)
}

fn is_loop(q: &Q) -> bool {
    matches!((q.in_ms, q.out_ms), (Some(i), Some(o)) if o > i)
}

fn cue_rows(s: &Session, content: &str) -> Result<Vec<Q>, Error> {
    Ok(s.cues(content).map_err(werr)?.into_iter().map(|c| Q { id: c.id, kind: c.kind, in_ms: c.in_ms, out_ms: c.out_ms }).collect())
}

/// A grids() entry's all_cues as cues.resolve takes them.
fn all_cues(g: &rbl::Grid) -> Vec<library::cues::Cue> {
    g.cues.iter().map(|c| library::cues::Cue { ms: c.ms, kind: Some(if c.loop_ { "loop" } else { "cue" }.into()), hotcue: c.hotcue }).collect()
}

/// cues.same_grid(key, bpm, grid_ms): the approval's grid is this one.
fn same_grid(key: &str, bpm: f64, grid_ms: f64) -> bool {
    key.split_once('|').map_or(key, |(_, r)| r) == format!("{bpm:.4}|{grid_ms:.3}")
}

/// What cues.resolve gave for one track, as write_cues applies it.
struct CuePlan {
    moves: Vec<(i64, f64, f64)>,
    adds: Vec<(library::cues::Add, i64)>,
    renum: Vec<(i64, f64, i64)>,
    removes: Vec<(i64, f64, String)>,
}

/// rekordbox.write_cues(paths, plan_for, db, dry_run, stats).
fn write_cues(want: &HashSet<String>, db: Option<&str>, dry: bool, stats: &mut Stats,
              mut plan_for: impl FnMut(&str, &rbl::Grid) -> Result<Option<CuePlan>, Error>) -> Result<(), Error> {
    write(db, dry, "the cues", stats, |s, _, _| {
        let mut changed = false;
        for (p, d) in s.grids(true, norm).map_err(werr)? {
            if !want.contains(&p) {
                continue;
            }
            let Some(got) = plan_for(&p, &d)? else { continue };
            let sh = d.shift_ms;
            let mut rows = cue_rows(s, &d.content_id)?;
            let find = |rows: &[Q], sl: i64, ms: f64, kind: Option<&str>| -> Result<usize, Error> {
                rows.iter().position(|q| q.in_ms.is_some_and(|i| slot(q) == sl && (i as f64 + sh - ms).abs() < 1.0
                    && kind.is_none_or(|k| (if is_loop(q) { "loop" } else { "cue" }) == k))).map_or_else(bad_value, Ok)
            };
            for (h, ms, kind) in &got.removes {
                let i = find(&rows, *h, *ms, Some(kind))?;
                let q = rows.remove(i);
                s.delete_cue(&q.id).map_err(werr)?;
            }
            for (h, from, to) in &got.moves {
                let i = find(&rows, *h, *from, None)?;
                let length = if is_loop(&rows[i]) { Some(rows[i].out_ms.unwrap_or(0) - rows[i].in_ms.unwrap_or(0)) } else { None };
                let new_in = pround(to - sh)?;
                let q = &mut rows[i];
                s.set_cue(&q.id, "InMsec", &Val::Int(new_in)).map_err(werr)?;
                q.in_ms = Some(new_in);
                s.set_cue(&q.id, "CueMicrosec", &Val::Int(new_in * 1000)).map_err(werr)?;
                if let Some(l) = length {
                    s.set_cue(&q.id, "OutMsec", &Val::Int(new_in + l)).map_err(werr)?;
                    q.out_ms = Some(new_in + l);
                }
            }
            let mut hits = vec![];
            for (h, ms, to) in &got.renum {
                hits.push((find(&rows, *h, *ms, None)?, *to));
            }
            for (i, to) in hits {
                let k = if to >= 0 { rbl::HOT_CUE_KINDS[to as usize] } else { 0 };
                s.set_cue(&rows[i].id, "Kind", &Val::Int(k)).map_err(werr)?;
                rows[i].kind = Some(k);
            }
            for (a, sl) in &got.adds {
                let in_ms = pround(a.ms - sh)?;
                let lp = a.kind == "loop" && a.len_ms > 0.0;
                let id = s.unused_id_for("djmdCue").map_err(werr)?;
                let uuid = s.uuid4();
                let i = |v: i64| Val::Int(v);
                let cols: Vec<(String, Val)> = vec![
                    ("ID".into(), Val::Text(id)), ("ContentID".into(), Val::Text(d.content_id.clone())),
                    ("ContentUUID".into(), d.content_uuid.clone()), ("UUID".into(), Val::Text(uuid)),
                    ("InMsec".into(), i(in_ms)), ("OutMsec".into(), i(if lp { in_ms + pround(a.len_ms)? } else { -1 })),
                    ("Kind".into(), i(if *sl >= 0 { rbl::HOT_CUE_KINDS[*sl as usize] } else { 0 })),
                    ("Comment".into(), Val::Text(a.name.clone())), ("Color".into(), i(-1)),
                    ("ColorTableIndex".into(), i(if lp { CUE_COLOR_LOOP } else if *sl >= 0 { CUE_COLOR_POINT } else { 0 })),
                    ("ActiveLoop".into(), i(0)), ("BeatLoopSize".into(), i(-1)), ("CueMicrosec".into(), i(in_ms * 1000)),
                    ("InFrame".into(), i(0)), ("InMpegFrame".into(), i(0)), ("InMpegAbs".into(), i(0)),
                    ("OutFrame".into(), i(0)), ("OutMpegFrame".into(), i(0)), ("OutMpegAbs".into(), i(0)),
                ];
                s.add_cue(&cols).map_err(werr)?;
            }
            changed = changed || !(got.moves.is_empty() && got.adds.is_empty() && got.renum.is_empty() && got.removes.is_empty());
        }
        Ok(changed)
    })
}

/// rekordbox._anlz_grid: (.DAT path, its PQTZ beats) for an analysed track, else None.
fn anlz_grid(s: &Session, db_dir: &Path, content: &str) -> Result<(Option<(PathBuf, Beats)>, f64), Error> {
    let (a, len) = s.content_anlz(content).map_err(werr)?;
    let length = match len {
        Val::Null => 0.0,
        Val::Int(i) => i as f64,
        Val::Real(f) => f,
        _ => return bad_value(),
    };
    let a = match a {
        Val::Null => return Ok((None, length)),
        Val::Text(t) if t.is_empty() => return Ok((None, length)),
        Val::Text(t) => t,
        _ => return bad_value(),
    };
    let rel = a.trim_start_matches(['/', '\\']);
    let mut dat = db_dir.join("share").join(rel);
    if dat.file_name().is_none() {
        return bad_value();
    }
    dat.set_extension("DAT");
    let beats = if dat.is_file() { library::anlz::read_grid(&dat) } else { None };
    Ok((beats.map(|b| (dat, b)), length))
}

/// rekordbox._grid_entries: (beat, tempo, time) for one steady tempo, beat 1 at t0 seconds.
fn grid_entries(t0: f64, bpm: f64, length_s: f64) -> Result<Vec<(i64, i64, i64)>, Error> {
    let beat = 60.0 / bpm;
    let mut k = (-t0 / beat - 1e-9).ceil() as i64;
    let tempo = pround(bpm * 100.0)?;
    let mut out = vec![];
    loop {
        let t = t0 + k as f64 * beat;
        if t > length_s {
            break;
        }
        out.push((k.rem_euclid(4) + 1, tempo, pround(t * 1000.0)?));
        k += 1;
    }
    Ok(out)
}

/// rekordbox._set_grid: the .DAT with a steady grid and the .EXT without its PQT2, queued.
fn set_grid(dat: &Path, t0: f64, bpm: f64, length_s: f64, files: &mut Vec<(PathBuf, Vec<u8>)>) -> Result<Vec<(i64, i64, i64)>, Error> {
    let entries = grid_entries(t0, bpm, length_s)?;
    files.extend(library::anlz::set_grid(dat, &entries).map_err(Error::Unsupported)?);
    Ok(entries)
}

fn tempos(beats: &[(u16, u16, u32)]) -> usize {
    beats.iter().map(|b| b.1).collect::<HashSet<_>>().len()
}

/// rekordbox._save_anlz after a committed write.
fn save_anlz(stats: &Stats, files: &[(PathBuf, Vec<u8>)]) -> Result<(), Error> {
    if let Some((_, Json::Str(b))) = stats.iter().find(|(k, _)| k == "backup") {
        rw::save_anlz(Path::new(b), files).map_err(werr)?;
    }
    Ok(())
}

/// Traktor's beat grid for a track as cues.grids(nml) reads it (gridded tracks only): bpm, grid_ms and its own cue
/// points and loops (ms, loop, hotcue, name, bars), by time.
pub(super) struct TkTrack {
    pub(super) bpm: f64,
    pub(super) grid_ms: f64,
    pub(super) cues: Vec<TkCue>,
    /// every non-grid cue's hot-cue slot (all_cues' hotcues: fade and load markers take slots too)
    pub(super) held: Vec<i64>,
    /// all_cues: every non-grid cue as (ms, type as CUE_TYPES names it, hotcue), in the entry's order
    pub(super) every: Vec<(f64, Option<String>, i64)>,
    /// marks: your fade-in, fade-out and load markers (ms, type, hotcue, name), by time
    pub(super) marks: Vec<(f64, String, i64, Option<String>)>,
}

/// cues.CUE_TYPES.get(t, t).
pub(super) fn cue_type(t: Option<&str>) -> Option<String> {
    Some(match t? {
        "0" => "cue",
        "1" => "fade-in",
        "2" => "fade-out",
        "3" => "load",
        "4" => "grid",
        "5" => "loop",
        x => x,
    }.to_string())
}

/// cues.grids(path) on Traktor's collection: {path: track} as a dict. A value Python's float()/int() raises on is a
/// hand-off.
pub(super) fn tk_grids(path: &Path) -> Result<Vec<(String, Rc<TkTrack>)>, Error> {
    let text = library::traktor::read_text(path)?;
    let (Some(c0), Some(c1)) = (text.find("<COLLECTION"), text.find("</COLLECTION>")) else { return bad_value() };
    let body = if c1 >= c0 { &text[c0..c1] } else { "" };
    let mut out: Vec<(String, Rc<TkTrack>)> = vec![];
    let num = |v: Option<&str>| v.and_then(library::py::float).map_or_else(bad_value, Ok);
    for e in library::traktor::entries(body) {
        let tag = |n: &str| library::traktor::search_tag(e, n, 0).map(|(a, b)| library::traktor::attrs(&e[a..b]));
        let (Some(loc), Some(tm)) = (tag("LOCATION"), tag("TEMPO")) else { continue };
        let cues: Vec<library::traktor::Attrs> = library::traktor::findall_tags(e, "CUE_V2").into_iter().map(library::traktor::attrs).collect();
        let get = |a: &library::traktor::Attrs, k: &str| library::traktor::get(a, k).map(str::to_string);
        let b = get(&tm, "BPM").filter(|b| !b.is_empty()).unwrap_or("0".into());
        let Some(bpm) = library::py::float(&b) else { continue };
        let g = cues.iter().find(|c| library::traktor::get(c, "TYPE") == Some("4"));
        let Some(g) = g.filter(|_| bpm > 0.0) else { continue };
        let beat_ms = 60000.0 / bpm;
        let mut own = vec![];
        let mut held = vec![];
        let mut every = vec![];
        let mut marks = vec![];
        for c in &cues {
            let t = get(c, "TYPE");
            if t.as_deref() == Some("4") {
                continue;
            }
            let ms = num(library::traktor::get(c, "START"))?;
            let hot = match library::traktor::get(c, "HOTCUE") {
                None => -1,
                Some(h) => i64::try_from(library::py::int(h).map_or_else(bad_value, Ok)?).map_err(un)?,
            };
            held.push(hot);
            every.push((ms, cue_type(t.as_deref()), hot));
            if matches!(t.as_deref(), Some("1") | Some("2") | Some("3")) {
                marks.push((ms, cue_type(t.as_deref()).unwrap_or_default(), hot, get(c, "NAME")));
            }
            if matches!(t.as_deref(), Some("0") | Some("5")) {
                let lp = t.as_deref() == Some("5");
                let bars = if lp {
                    let l = num(Some(library::traktor::get(c, "LEN").filter(|l| !l.is_empty()).unwrap_or("0")))?;
                    Some(rbl::round2(l / beat_ms / 4.0))
                } else {
                    None
                };
                own.push((ms, lp, hot, get(c, "NAME"), bars));
            }
        }
        own.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        marks.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let d = Rc::new(TkTrack { bpm, grid_ms: num(library::traktor::get(g, "START"))?, cues: own, held, every, marks });
        for p in library::traktor::location_paths(&loc) {
            match out.iter_mut().find(|x| x.0 == p) {
                Some(x) => x.1 = d.clone(),
                None => out.push((p, d.clone())),
            }
        }
    }
    Ok(out)
}

/// rekordbox.write_grids(tk, db, dry_run): Traktor's grids into the analysed tracks' ANLZ files.
fn write_grids(tk: &[(String, Rc<TkTrack>)], db: Option<&str>, dry: bool) -> Result<Stats, Error> {
    let mut stats: Stats = vec![("tracks".into(), Json::Int(0)), ("not_analysed".into(), Json::List(vec![])),
                                ("changes".into(), Json::List(vec![]))];
    let mut files: Vec<(PathBuf, Vec<u8>)> = vec![];
    let (mut not_analysed, mut changes, mut n) = (vec![], vec![], 0);
    let dir = find(db)?.parent().map(Path::to_path_buf).unwrap_or_default();
    write(db, dry, "the beat grids", &mut stats, |s, st, _| {
        let have: HashMap<String, rbl::Grid> = s.grids(true, norm).map_err(werr)?.into_iter().collect();
        for (p, t) in tk {
            let Some(d) = have.get(p) else { continue };
            let (got, length) = anlz_grid(s, &dir, &d.content_id)?;
            if let Some(gm) = d.grid_ms {
                let bar = 4.0 * 60000.0 / t.bpm;
                let dd = (gm - t.grid_ms).rem_euclid(bar);
                let same = (d.bpm - t.bpm).abs() <= 0.005 && dd.min(bar - dd) < 1.0;
                if same && got.as_ref().is_none_or(|g| tempos(&g.1) <= 1) {
                    continue;
                }
            }
            let Some((dat, _)) = got else {
                not_analysed.push(name_of(p));
                continue;
            };
            set_grid(&dat, (t.grid_ms - d.shift_ms) / 1000.0, t.bpm, length, &mut files)?;
            s.set_content(&d.content_id, "BPM", &Val::Int(pround(t.bpm * 100.0)?)).map_err(werr)?;
            n += 1;
            changes.push(if d.bpm != 0.0 && (d.bpm - t.bpm).abs() > 0.005 {
                format!("{}: {} → {} BPM", name_of(p), library::tempo::fmt_g(d.bpm), library::tempo::fmt_g(t.bpm))
            } else {
                format!("{}: beat 1 moved to Traktor's", name_of(p))
            });
        }
        tk::put(st, "tracks", int(n));
        tk::put(st, "not_analysed", strs(&not_analysed));
        Ok(!files.is_empty())
    })?;
    if !not_analysed.is_empty() {
        changes.push(format!("{} track(s) not analysed in Rekordbox yet (analyse them there, then sync again): {}",
                             not_analysed.len(), not_analysed[..not_analysed.len().min(5)].join(", ")));
    }
    tk::put(&mut stats, "changes", strs(&changes));
    if !dry {
        save_anlz(&stats, &files)?;
    }
    Ok(stats)
}

/// rekordbox.shift_grids(todo, gridfix.same, db, dry_run): the approved grid fixes. done: (path, shift, bpm, new grid).
fn shift_grids(todo: &[GridRow], db: Option<&str>, dry: bool) -> Result<(Stats, GridDone), Error> {
    let mut stats: Stats = ["tracks", "cues_moved"].iter().map(|k| (k.to_string(), Json::Int(0)))
        .chain(["skipped", "tempo_changes", "changes"].iter().map(|k| (k.to_string(), Json::List(vec![])))).collect();
    let mut files: Vec<(PathBuf, Vec<u8>)> = vec![];
    let mut done: GridDone = vec![];
    let (mut skipped, mut tch, mut changes, mut n, mut moved) = (vec![], vec![], vec![], 0, 0);
    let dir = find(db)?.parent().map(Path::to_path_buf).unwrap_or_default();
    write(db, dry, "the grid fixes", &mut stats, |s, st, _| {
        let have: HashMap<String, rbl::Grid> = s.grids(false, norm).map_err(werr)?.into_iter().collect();
        for (p, pbpm, pgrid, pshift, _) in todo {
            let name = name_of(p);
            let Some(d) = have.get(p) else {
                skipped.push(format!("{name}: not in Rekordbox's collection with a beat grid"));
                continue;
            };
            let Some(gm) = d.grid_ms else { return bad_value() };
            if !((pbpm - d.bpm).abs() < 1e-3 && (pgrid - gm).abs() < 1e-3) {
                skipped.push(format!("{name}: beat grid changed since you approved; approve again"));
                continue;
            }
            let (got, length) = anlz_grid(s, &dir, &d.content_id)?;
            let Some((dat, beats)) = got else {
                skipped.push(format!("{name}: no Rekordbox analysis file to write the grid into"));
                continue;
            };
            if tempos(&beats) > 1 {
                tch.push(name.clone());
                skipped.push(format!("{name}: its Rekordbox grid has tempo changes; fix it in Rekordbox"));
                continue;
            }
            let shift = pround(*pshift)?;
            let bar = 4.0 * 60000.0 / d.bpm;
            let mut rows = cue_rows(s, &d.content_id)?;
            if rows.iter().any(|q| q.in_ms.is_some_and(|i| i + shift < 0)) {
                skipped.push(format!("{name}: a cue would move before the start"));
                continue;
            }
            let mut t0 = (pround(gm - d.shift_ms)? + shift) as f64;
            while t0 < 0.0 {
                t0 += bar;
            }
            let t0 = pround(t0)?;
            let beats = set_grid(&dat, t0 as f64 / 1000.0, d.bpm, length, &mut files)?;
            let new_grid = beats.iter().find(|e| e.0 == 1).map_or(t0, |e| e.2) as f64 + d.shift_ms;
            for q in rows.iter_mut() {
                let Some(i) = q.in_ms else { continue };
                q.in_ms = Some(i + shift);
                s.set_cue(&q.id, "InMsec", &Val::Int(i + shift)).map_err(werr)?;
                s.set_cue(&q.id, "CueMicrosec", &Val::Int((i + shift) * 1000)).map_err(werr)?;
                if let Some(o) = q.out_ms.filter(|o| *o > 0) {
                    s.set_cue(&q.id, "OutMsec", &Val::Int(o + shift)).map_err(werr)?;
                }
            }
            n += 1;
            moved += rows.len();
            match done.iter_mut().find(|x| x.0 == *p) {
                Some(x) => *x = (p.clone(), shift, d.bpm, new_grid),
                None => done.push((p.clone(), shift, d.bpm, new_grid)),
            }
            changes.push(format!("{name}: grid {}{:.1} ms{}", if shift >= 0 { "+" } else { "" }, shift as f64,
                                 if rows.is_empty() { String::new() } else { format!(", with {} cues/loops", rows.len()) }));
        }
        tk::put(st, "tracks", int(n));
        tk::put(st, "cues_moved", int(moved));
        tk::put(st, "skipped", strs(&skipped));
        tk::put(st, "tempo_changes", strs(&tch));
        tk::put(st, "changes", strs(&changes));
        Ok(!files.is_empty())
    })?;
    if !dry {
        save_anlz(&stats, &files)?;
    }
    Ok((stats, done))
}

/// rekordbox._smart_folder's want: each genre's (operator, value) conditions (genre_conditions).
fn genre_conditions(genre: &str, universe: &[String]) -> Vec<(i64, String)> {
    let mut out = vec![(OP_CONTAINS, genre.to_string())];
    let mut others: Vec<&String> = universe.iter().collect();
    others.sort_by_cached_key(|o| py_lower(o));
    let gl = py_lower(genre);
    for o in others {
        let ol = py_lower(o);
        if ol != gl && ol.contains(&gl) {
            out.push((OP_NOT_CONTAINS, o.clone()));
        }
    }
    out
}

/// SmartList.parse's conditions as (operator, ValueLeft), None where pyrekordbox raises.
fn smart_conditions(v: &Val) -> Option<Vec<(i64, String)>> {
    let src = match v {
        Val::Null => "",
        Val::Text(t) => t.as_str(),
        _ => return None,
    };
    let root = rw::parse_xml(src.as_bytes()).ok()?;
    let pint = |s: Option<&str>| s.and_then(library::py::int);
    pint(root.attr("Id"))?;
    pint(root.attr("LogicalOperator"))?;
    pint(root.attr("AutomaticUpdate"))?;
    let mut out = vec![];
    for c in root.children.iter().filter(|c| c.tag == "CONDITION") {
        for k in ["PropertyName", "ValueUnit", "ValueRight"] {
            c.attr(k)?;
        }
        let op = i64::try_from(pint(c.attr("Operator"))?).ok()?;
        out.push((op, c.attr("ValueLeft")?.to_string()));
    }
    Some(out)
}

/// rekordbox._smart_folder(master, genres): None when the folder is already so, else "replaced" / "added".
fn smart_folder(s: &mut Session, genres: &[String], rules: &[String]) -> Result<Option<&'static str>, Error> {
    let mut universe: Vec<String> = genres.iter().chain(rules.iter()).cloned().collect::<HashSet<_>>().into_iter().collect();
    universe.sort();
    let want: Vec<(String, Vec<(i64, String)>)> = genres.iter().map(|g| (g.clone(), genre_conditions(g, &universe))).collect();
    let old = root_folders(s, GENRE_FOLDER)?;
    if old.len() == 1 {
        let mut have: Vec<(Option<String>, Option<Conds>)> = vec![];
        for p in s.playlists().map_err(werr)? {
            if p.parent.as_deref() != Some(old[0].id.as_str()) {
                continue;
            }
            let v = smart_conditions(&p.smart);
            let n = pl_name(&p).map(str::to_string);
            match have.iter_mut().find(|h| h.0 == n) {
                Some(h) => h.1 = v,
                None => have.push((n, v)),
            }
        }
        let same = have.len() == want.len() && want.iter().all(|(g, c)| {
            have.iter().any(|(n, v)| n.as_deref() == Some(g.as_str()) && v.as_ref() == Some(c))
        });
        if same {
            return Ok(None);
        }
    }
    for p in &old {
        s.delete_playlist(&p.id).map_err(werr)?;
    }
    let folder = s.create_playlist(GENRE_FOLDER, None, None, FOLDER, None).map_err(werr)?;
    let mut order: Vec<&(String, Vec<(i64, String)>)> = want.iter().collect();
    order.sort_by_cached_key(|(g, _)| py_lower(g));
    for (g, conds) in order {
        let sm = rw::Smart {
            logical: SMART_ALL.into(), auto: "0".into(),
            conds: conds.iter().map(|(op, v)| ["genre".to_string(), op.to_string(), String::new(), v.clone(), String::new()]).collect(),
        };
        s.create_playlist(g, Some(&folder), None, SMART, Some(&sm)).map_err(werr)?;
    }
    Ok(Some(if old.is_empty() { "added" } else { "replaced" }))
}

/// library.sync on Rekordbox (rekordbox.sync(None, dry_run, update_genres, make_smartlists, colors, overwrite=False)) as
/// sync's genres step calls it: genres from the files' tags, predicted colours for tracks without one, smart playlists.
/// rekordbox.sync's options: what the `traktor` command passes (the sync's genres step takes the defaults).
pub(super) struct SyncOpts {
    pub update_genres: bool,
    pub make_smartlists: bool,
    pub colors: bool,
    pub overwrite: bool,
    pub min_conf: f64,
    /// genres_from_analysis: {path: genre} (hand genre, my_genre, else multi_genre)
    pub analysed: Option<HashMap<String, String>>,
}

fn genres_step(dry: bool) -> Result<Stats, Error> {
    sync_lib(dry, &SyncOpts { update_genres: true, make_smartlists: true, colors: true, overwrite: false, min_conf: 0.0, analysed: None })
}

/// rekordbox.sync(None, dry_run, ...): genres (the files' tags or the analysis), predicted colours for tracks without
/// one (or every track with overwrite), and a smart playlist per genre.
pub(super) fn sync_lib(dry: bool, o: &SyncOpts) -> Result<Stats, Error> {
    let mut con = db()?;
    let mut scanned = HashSet::new();
    for r in con.query("SELECT path FROM tracks", &[]).map_err(sql)? {
        let Value::Text(s) = &r[0] else { return bad_value() };
        scanned.insert(s.clone());
    }
    if scanned.is_empty() {
        return tk::exit("Nothing scanned yet. Run `uv run dj-track-analyzer scan <music folder>` and `tag` first.");
    }
    let from_analysis = o.analysed.is_some();
    let predicted: HashMap<String, i64> = if o.colors { predicted_colours(&mut con, o.min_conf)?.into_iter().collect() } else { HashMap::new() };
    let (genre_held, colour_held) = (held_paths("genre")?, held_paths("colour")?);
    let rules: Vec<String> = dj_rules()?.into_iter().map(|r| r.name).collect();
    let no_genre = if from_analysis { "no_genre_from_analysis" } else { "no_genre_tag_in_file" };
    let mut keys = vec!["rekordbox_tracks", "matched_scanned_tracks"];
    if o.update_genres {
        keys.extend(["genres_updated", "already_up_to_date", no_genre]);
    }
    let mut stats: Stats = keys.iter().map(|k| (k.to_string(), Json::Int(0))).collect();
    if o.update_genres && from_analysis {
        stats.push(("genres_from".into(), Json::Str("the analysis (files' tags left as they are)".into())));
    }
    if o.colors {
        for k in ["colours_set", "colours_kept", "no_colour_prediction"] {
            keys.push(k);
            stats.push((k.into(), Json::Int(0)));
        }
    }
    let genre_of = |p: &str| -> Option<String> {
        match &o.analysed {
            Some(a) => a.get(p).cloned(),
            None => library::write::file_genre(p),
        }.filter(|g| !g.is_empty())
    };
    let mut examples: Vec<String> = vec![];
    let mut app_colors: Vec<(String, i64)> = vec![];
    let mut guessed: Vec<(String, i64)> = vec![];
    let put_d = |v: &mut Vec<(String, i64)>, p: &str, c: i64| match v.iter_mut().find(|x| x.0 == p) {
        Some(x) => x.1 = c,
        None => v.push((p.to_string(), c)),
    };
    write(None, dry, "the genres and colours", &mut stats, |s, st, _| {
        let mut made = HashMap::new();
        let rows = by_path(s)?;
        // rekordbox_tracks, matched, genres_updated, already_up_to_date, no genre, colours_set, colours_kept, no prediction
        let mut c = [rows.len(), 0, 0, 0, 0, 0, 0, 0];
        let (mut gh, mut ch) = (0usize, 0usize);
        let mut held_order: Vec<&str> = vec![];
        let mut seen: Vec<String> = vec![];
        let see = |seen: &mut Vec<String>, g: &str| {
            for x in g.split(';') {
                let x = library::py::strip(x);
                if !x.is_empty() && !seen.iter().any(|y| y == x) {
                    seen.push(x.to_string());
                }
            }
        };
        for (p, row) in &rows {
            if !scanned.contains(p) {
                continue;
            }
            c[1] += 1;
            let cur_g = row.genre.clone();
            if o.update_genres && genre_held.contains(p) {
                gh += 1;
                if !held_order.contains(&"genre_held") {
                    held_order.push("genre_held");
                }
                if let Some(g) = cur_g.as_deref().filter(|g| !g.is_empty()) {
                    see(&mut seen, g);
                }
            } else if o.update_genres {
                match genre_of(p) {
                    None => c[4] += 1,
                    Some(g) => {
                        see(&mut seen, &g);
                        if cur_g.as_deref() == Some(g.as_str()) {
                            c[3] += 1;
                        } else {
                            let id = genre_row(s, &g, &mut made)?;
                            s.set_genre(&row.id, Some(&id)).map_err(werr)?;
                            c[2] += 1;
                            if examples.len() < 15 {
                                examples.push(format!("{}: {} → {g}", name_of(p), cur_g.as_deref().filter(|g| !g.is_empty()).unwrap_or("(empty)")));
                            }
                        }
                    }
                }
            } else if o.make_smartlists {
                let g = if from_analysis || Path::new(p).exists() { genre_of(p) } else { None };
                if let Some(g) = g {
                    see(&mut seen, &g);
                }
            }
            if !o.colors {
                continue;
            }
            let cur = rb_to_our(color_of(&row.color)?);
            if let Some(k) = cur {
                put_d(&mut app_colors, p, k);
            }
            let want = predicted.get(p).copied();
            if colour_held.contains(p) {
                ch += 1;
                if !held_order.contains(&"colour_held") {
                    held_order.push("colour_held");
                }
            } else if let Some(w) = want {
                if cur.is_some() && !o.overwrite {
                    c[6] += 1; // your own colour always wins
                } else if cur != Some(w) {
                    s.set_content(&row.id, "ColorID", &Val::Text(OUR_TO_RB[w as usize - 1].to_string())).map_err(werr)?;
                    c[5] += 1;
                    put_d(&mut app_colors, p, w);
                    put_d(&mut guessed, p, w);
                    if examples.len() < 30 {
                        let was = cur.map_or("no colour", |k| COLOR_NAMES[k as usize - 1]);
                        examples.push(format!("{}: {was} → {}", name_of(p), COLOR_NAMES[w as usize - 1]));
                    }
                }
            } else {
                c[7] += cur.is_none() as usize;
            }
        }
        for (k, n) in ["rekordbox_tracks", "matched_scanned_tracks", "genres_updated", "already_up_to_date", no_genre,
                       "colours_set", "colours_kept", "no_colour_prediction"].iter().zip(c) {
            if keys.contains(k) {
                tk::put(st, k, int(n));
            }
        }
        // held counts were added when first met (a dict's get-or-0 + 1), in that order
        for k in held_order {
            tk::put(st, k, int(if k == "genre_held" { gh } else { ch }));
        }
        let mut how = None;
        if o.make_smartlists {
            let mut known: HashMap<String, String> = HashMap::new();
            for r in super::known_genres()? {
                known.entry(py_lower(&r)).or_insert(r);
            }
            let other = seen.iter().filter(|g| !known.contains_key(&py_lower(g))).count();
            let mut found: Vec<String> = seen.iter().filter_map(|g| known.get(&py_lower(g)).cloned()).collect::<HashSet<_>>().into_iter().collect();
            found.sort_by_cached_key(|g| py_lower(g));
            if other > 0 {
                tk::put(st, "genre_tags_without_smartlist", int(other));
            }
            tk::put(st, "smartlists", strs(&found));
            if !found.is_empty() {
                how = smart_folder(s, &found, &rules)?;
                tk::put(st, "smartlist_folder", Json::Str(format!("{GENRE_FOLDER} ({})", how.unwrap_or("already up to date"))));
            } else {
                tk::put(st, "note", Json::Str("No genre tags found in the scanned files yet. Run `uv run dj-track-analyzer tag` first.".into()));
            }
        }
        Ok(c[2] > 0 || c[5] > 0 || how.is_some())
    })?;
    stats.push(("examples".into(), strs(&examples)));
    if o.colors && !dry {
        for (p, c) in &app_colors {
            con.execute("UPDATE tracks SET traktor_color=? WHERE path=?",
                        &[Value::Text(COLOR_NAMES[*c as usize - 1].into()), Value::Text(p.clone())]).map_err(sql)?;
        }
        con.commit().map_err(sql)?;
    }
    if stats.iter().any(|(k, v)| k == "changed" && v.truthy()) && !dry && !guessed.is_empty() {
        let rows: Vec<(Value, Value)> = guessed.iter().map(|(p, c)| (Value::Text(p.clone()), Value::Int(*c))).collect();
        colledit::add_guesses(&mut con, &rows)?;
        con.commit().map_err(sql)?;
    }
    Ok(stats)
}

/// Path(p).as_posix(): on Windows str(Path(p)) with "\\" written "/" (Rekordbox's spelling, "C:/…").
fn as_posix(p: &str) -> String {
    if WIN {
        return library::pathpy::path_str(p, true).unwrap_or_else(|_| p.to_owned()).replace('\\', "/");
    }
    let lead = if p.starts_with("//") && !p.starts_with("///") { "//" } else if p.starts_with('/') { "/" } else { "" };
    let parts: Vec<&str> = p.split('/').filter(|x| !x.is_empty() && *x != ".").collect();
    let out = format!("{lead}{}", parts.join("/"));
    if out.is_empty() { ".".into() } else { out }
}

/// What rekordbox.read and _live give sync_tracks: (id, path as stored, size) per track, and the live paths.
struct Read {
    tracks: Vec<(String, Val, Val)>,
    live: Vec<(String, String)>,
}

fn read_tracks(db: Option<&str>) -> Result<Read, Error> {
    let path = find(db)?;
    let rows = rbl::load(&path).map_err(|e| Error::Py(format!("ValueError: Couldn't read Rekordbox's database: {e}")))?;
    let mut tracks = vec![];
    let mut live: Vec<(String, String)> = vec![];
    for t in &rows.tracks {
        let id = rb_text(rb_val(t, "id"))?;
        let raw = rb_val(t, "path").clone();
        let p = match &raw {
            Val::Text(s) => norm(s),
            _ => return bad_value(),
        };
        let ext = library::py::splitext_ext(&p).to_lowercase();
        if !p.is_empty() && Path::new(&p).is_file() && AUDIO_EXTS.contains(&ext.as_str()) {
            match live.iter_mut().find(|x| x.0 == id) {
                Some(x) => x.1 = p,
                None => live.push((id.clone(), p)),
            }
        }
        tracks.push((id, raw, rb_val(t, "size").clone()));
    }
    Ok(Read { tracks, live })
}

/// rekordbox.sync_tracks(None, dry_run, tracks, relink): moved files relinked, the tracks Rekordbox lacks added.
fn sync_tracks(dry: bool, tracks: &[Known], relink: bool) -> Result<Stats, Error> {
    let rd = read_tracks(None)?;
    let present: HashSet<String> = rd.live.iter().map(|(_, p)| library::text::nfc(p)).collect();
    let mut missing: Vec<(String, String, Option<i64>)> = vec![];
    for (id, raw, size) in &rd.tracks {
        if rd.live.iter().any(|x| x.0 == *id) || !raw.truthy() {
            continue;
        }
        let Val::Text(r) = raw else { return bad_value() };
        let size = match size { Val::Int(i) => Some(*i), Val::Null => None, _ => return bad_value() };
        missing.push((id.clone(), library::pathpy::basename(&norm(r), WIN).to_string(), size));
    }
    let miss_in: Vec<(String, Option<i64>)> = if relink { missing.iter().map(|(_, n, z)| (n.clone(), *z)).collect() } else { vec![] };
    let tr: Vec<(String, Option<i64>)> = tracks.iter().map(|t| (t.path.clone(), t.size)).collect();
    let p = library::plans::plan(&present, &miss_in, &tr);
    let mut moves: Vec<(String, String)> = vec![];
    for &(m, t) in &p.moves {
        let (k, v) = (missing[m].0.clone(), tracks[t].path.clone());
        match moves.iter_mut().find(|e| e.0 == k) {
            Some(e) => e.1 = v,
            None => moves.push((k, v)),
        }
    }
    let adds: Vec<&Known> = p.adds.iter().map(|&i| &tracks[i]).collect();
    if moves.is_empty() && adds.is_empty() {
        return tk::exit("every analysed track is in Rekordbox and no moved files were found");
    }
    let old = |k: &str| -> String {
        match rd.tracks.iter().rev().find(|t| t.0 == k).map(|t| &t.1) {
            Some(Val::Text(s)) => s.clone(),
            _ => k.to_string(),
        }
    };
    let ex_moves: Vec<(String, String)> = moves.iter().take(10).map(|(k, v)| (old(k), v.clone())).collect();
    let add_paths: Vec<String> = adds.iter().map(|t| t.path.clone()).collect();
    let mut stats: Stats = vec![
        ("relinked".into(), int(moves.len())), ("added".into(), int(adds.len())),
        ("examples".into(), strs(&library::plans::examples(&ex_moves, &add_paths[..add_paths.len().min(10)]))),
        ("add_paths".into(), strs(&add_paths)),
    ];
    if !p.ambiguous.is_empty() {
        stats.push(("moved_but_ambiguous".into(), strs(&p.ambiguous[..p.ambiguous.len().min(20)])));
    }
    write(None, dry, "adding and relinking tracks", &mut stats, |s, st, date| {
        for (cid, new) in &moves {
            let (fp, ofp) = s.content_paths(cid).map_err(werr)?;
            let new = as_posix(new);
            if ofp.truthy() && ofp == fp {
                s.set_content(cid, "OrgFolderPath", &Val::Text(new.clone())).map_err(werr)?;
            }
            s.set_content(cid, "FolderPath", &Val::Text(new.clone())).map_err(werr)?;
            s.set_content(cid, "FileNameL", &Val::Text(new.rsplit('/').next().unwrap_or("").to_string())).map_err(werr)?;
        }
        let mut not_added: Vec<String> = vec![];
        for t in &adds {
            let title = t.title.clone().filter(|x| !x.is_empty()).unwrap_or_else(|| path_stem(&t.path));
            match s.add_content(&t.path, &title, date) {
                Ok(_) => {}
                Err(e) => match value_error(&e) {
                    Some(m) => {
                        not_added.push(format!("{}: {m}", t.path));
                        tk::put(st, "not_added", strs(&not_added));
                    }
                    None => return Err(werr(e)),
                },
            }
        }
        Ok(true)
    })?;
    Ok(stats)
}

// ---- the sync's steps on Rekordbox ----------------------------------------------------------------------------

/// rekordbox.latest_backup(): the Setup tab's "last backup" name (None without a master.db).
pub(super) fn latest_backup() -> Result<Option<String>, Error> {
    let path = match find(None) {
        Ok(p) => p,
        Err(Error::Py(m)) if m.starts_with("SystemExit: ") => return Ok(None),
        Err(e) => return Err(e),
    };
    let b = rw::backups(&path, &host::home().join(BACKUPS)).map_err(werr)?;
    Ok(b.last().map(|b| b.file_name().unwrap_or_default().to_string_lossy().into_owned()))
}

pub(super) fn sampler() -> Result<String, Error> {
    // Path.home() / "Music" / "rekordbox" / "Sampler"
    Ok(library::pathpy::path_join(&library::pathpy::path_home(WIN)?, "Music/rekordbox/Sampler", WIN)?)
}

/// rekordbox.in_sampler(p).
pub(super) fn in_sampler(p: &str, sampler: &str) -> bool {
    library::pathpy::is_relative_to(p, sampler, WIN)
}

/// web.sample_root() with Rekordbox chosen.
pub(super) fn sample_root() -> Result<PathBuf, Error> {
    Ok(PathBuf::from(sampler()?))
}

/// sync._add_samples(files, None, dry_run, sub) on Rekordbox: copies in its sampler folder first, then added.
fn add_samples(files: &[String], dry: bool, sub: &str) -> Result<Stats, Error> {
    let smp = sampler()?;
    let dest = crate::sub_path(&smp, sub);
    let pairs: Vec<(String, String)> = files.iter().map(|f| (f.clone(), if in_sampler(f, &smp) { f.clone() } else {
        crate::sub_path(&dest, library::write::path_name(f))
    })).collect();
    if !dry {
        std::fs::create_dir_all(&dest)?;
        for (a, b) in &pairs {
            if !Path::new(b).exists() {
                library::write::copy2(Path::new(a), Path::new(b))?;
            }
        }
    }
    let files: Vec<String> = pairs.into_iter().map(|(a, b)| if Path::new(&b).exists() { b } else { a }).collect();
    let tracks = stem_known(&files)?;
    let mut out: Stats = vec![("copied_to".into(), Json::Str(dest))];
    out.extend(sync_tracks(dry, &tracks, false)?);
    Ok(out)
}

/// sync._samples on Rekordbox.
fn samples_step(dry: bool) -> Result<Stats, Error> {
    let mut con = super::webread::saved_db()?; // web._saved_db(): new samples read by their comment
    let mut rows = vec![];
    for r in con.query("SELECT file, src_name FROM saved_sample", &[]).map_err(sql)? {
        let Value::Text(f) = &r[0] else { return bad_value() };
        rows.push(f.clone());
    }
    let gone: Vec<&String> = rows.iter().filter(|f| !Path::new(f.as_str()).is_file()).collect();
    if !gone.is_empty() && !dry {
        for f in &gone {
            exec(&mut con, "DELETE FROM saved_sample WHERE file=?", &[Value::Text((*f).clone())])?;
        }
        con.commit().map_err(sql)?;
    }
    let mut files: Vec<String> = rows.iter().filter(|f| Path::new(f.as_str()).is_file()).cloned().collect();
    library::collection::sort_paths(&mut files, WIN)?;
    let mut out: Stats = vec![
        ("forgotten".into(), int(gone.len())),
        ("forgotten_examples".into(), Json::List(gone.iter().take(10).map(|f| Json::Str(name_of(f))).collect())),
    ];
    if files.is_empty() {
        let why = if gone.is_empty() { String::new() } else { format!(" ({} saved earlier no longer exist on disk, so they're forgotten)", gone.len()) };
        return tk::exit(format!("no loops saved on the page to add{why}. Samples already in the other DJ app aren't copied by this step"));
    }
    match add_samples(&files, dry, RB_SAMPLES) {
        Ok(r) => {
            out.extend(r);
            Ok(out)
        }
        Err(e) if nothing_to_sync(&e) => tk::exit(format!("every saved sample is already in Rekordbox{}",
            if gone.is_empty() { String::new() } else { format!("; {} gone, forgotten", gone.len()) })),
        Err(e) => Err(e),
    }
}

/// cues._apply_rekordbox(db, dry_run, restore, other) with its todo made (todo_plans): plan_for, the preview's
/// pending tracks, write_cues, the approvals marked written.
pub(super) fn cues_step(rdb: Option<&str>, dry: bool, todo: Vec<(String, library::cues::Todo)>, pending: &[String], restore: bool) -> Result<Stats, Error> {
    if restore {
        let mut con = db()?;
        cue_tables(&mut con)?;
        con.commit().map_err(sql)?;
    }
    if todo.is_empty() {
        return tk::exit("Nothing to write: every approved cue is in place.");
    }
    let gpath = find(rdb)?;
    let g = rbl::grids(&gpath, false, norm).map_err(|e| Error::Py(format!("ValueError: Couldn't read Rekordbox's grids: {e}")))?;
    let n_new = todo.iter().filter(|(_, t)| !t.restore).count() as i64;
    let unticked = if dry {
        vec![]
    } else {
        let keys: HashSet<&str> = g.iter().map(|(p, _)| p.as_str()).collect();
        let want: Vec<(String, String, Vec<f64>)> = todo.iter().filter(|(p, t)| keys.contains(p.as_str()) && !t.restore)
            .map(|(p, t)| (p.clone(), t.grid.clone(), t.plan.add.iter().map(|a| a.ms).collect())).collect();
        super::cues::unticked(&want, &super::cues::rb_tracks(rdb)?)?
    };
    let map: HashMap<String, library::cues::Todo> = todo.into_iter().collect();
    let mut stats: Stats = ["tracks", "cues_added", "cues_moved", "cues_renumbered", "cues_deleted"].iter()
        .map(|k| (k.to_string(), Json::Int(0))).collect();
    stats.push(("skipped".into(), Json::List(vec![])));
    let mut c = [0i64; 5];
    let mut examples: Vec<String> = vec![];
    let mut skipped: Vec<String> = vec![];
    let mut done: HashSet<String> = HashSet::new();
    let clock = |s: f64| library::cues::clock(s);
    if dry {
        for p in pending {
            let Some(t) = map.get(p) else { continue };
            let r = library::cues::resolve(&[], &t.plan, t.bpm.unwrap_or(120.0))?;
            for &(i, sl) in &r.adds {
                let a = &t.plan.add[i];
                examples.push(format!("{}: + {} at {} in slot {}{} (track added by this sync)", name_of(p), a.name, clock(a.ms / 1000.0)?,
                                      sl + 1, a.source.as_ref().map(|s| format!(" (from {s})")).unwrap_or_default()));
            }
            c[1] += r.adds.len() as i64;
            c[0] += !r.adds.is_empty() as i64;
        }
    }
    let want: HashSet<String> = map.keys().cloned().collect();
    {
        let (c, examples, skipped, done) = (&mut c, &mut examples, &mut skipped, &mut done);
        let plan_for = |p: &str, d: &rbl::Grid| -> Result<Option<CuePlan>, Error> {
            let t = &map[p];
            let name = name_of(p);
            let quiet = t.restore;
            if t.grid != NOGRID && (d.grid_ms.is_none() || !same_grid(&t.grid, d.bpm, d.grid_ms.unwrap_or(0.0))) {
                if !quiet {
                    skipped.push(format!("{name}: beat grid changed since you approved; approve again"));
                }
                return Ok(None);
            }
            if !quiet {
                done.insert(p.to_string());
            }
            let bpm = if d.bpm != 0.0 { d.bpm } else { t.bpm.unwrap_or(120.0) };
            let r = library::cues::resolve(&all_cues(d), &t.plan, bpm)?;
            if !quiet {
                skipped.extend(r.skipped.iter().map(|w| format!("{name}: {w}")));
            }
            let mut out = CuePlan { moves: vec![], adds: vec![], renum: vec![], removes: vec![] };
            for &i in &r.removes {
                let rm = &t.plan.remove[i];
                let what = if rm.hotcue >= 0 { format!("cue {}", rm.hotcue + 1) } else { rm.kind.clone() };
                let nm = rm.name.as_deref().filter(|n| !n.is_empty()).map(|n| format!(" {n}")).unwrap_or_default();
                examples.push(format!("{name}: − {what}{nm} at {} deleted", clock(rm.ms / 1000.0)?));
                out.removes.push((rm.hotcue, rm.ms, rm.kind.clone()));
            }
            for &i in &r.moves {
                let m = &t.plan.moves[i];
                examples.push(format!("{name}: cue {} {} → {}", m.hotcue + 1, clock(m.from_ms / 1000.0)?, clock(m.to_ms / 1000.0)?));
                out.moves.push((m.hotcue, m.from_ms, m.to_ms));
            }
            for &(h, ms, to) in &r.renum {
                examples.push(format!("{name}: cue {} → slot {}", h + 1, to + 1));
                out.renum.push((h, ms, to));
            }
            for &(i, sl) in &r.adds {
                let a = &t.plan.add[i];
                let tail = match &a.source {
                    Some(s) => format!(" (from {s})"),
                    None if quiet => " (restored)".into(),
                    None => String::new(),
                };
                examples.push(format!("{name}: + {} at {} in slot {}{tail}", a.name, clock(a.ms / 1000.0)?, sl + 1));
                out.adds.push((a.clone(), sl));
            }
            c[4] += out.removes.len() as i64;
            c[2] += out.moves.len() as i64;
            c[3] += out.renum.len() as i64;
            c[1] += out.adds.len() as i64;
            c[0] += !(out.removes.is_empty() && out.moves.is_empty() && out.renum.is_empty() && out.adds.is_empty()) as i64;
            Ok(Some(out))
        };
        write_cues(&want, rdb, dry, &mut stats, plan_for)?;
    }
    for (k, v) in ["tracks", "cues_added", "cues_moved", "cues_renumbered", "cues_deleted"].iter().zip(c) {
        tk::put(&mut stats, k, Json::Int(v));
    }
    tk::put(&mut stats, "skipped", strs(&skipped));
    let changed = stats.iter().any(|(k, v)| k == "changed" && v.truthy()) || c[1] > 0;
    tk::put(&mut stats, "changed", Json::Bool(changed));
    let regridded = skipped.iter().filter(|s| s.contains("beat grid changed")).count() as i64;
    stats.push(("not_in_collection".into(), Json::Int(n_new - done.len() as i64 - regridded)));
    stats.push(("changes".into(), strs(&examples)));
    if !dry && changed {
        // _mark_written (new approvals reach here only in a preview: the sync hands them off up front, as _unticked
        // runs the cue model on them)
        let mut con = db()?;
        cue_tables(&mut con)?;
        for p in &done {
            exec(&mut con, "INSERT OR REPLACE INTO cue_written SELECT * FROM cue_plan WHERE path=?", &[Value::Text(p.clone())])?;
            exec(&mut con, "DELETE FROM cue_plan WHERE path=?", &[Value::Text(p.clone())])?;
        }
        con.commit().map_err(sql)?;
        colledit::log_feedback(&mut con, "cue_unticked", &unticked)?;
        con.commit().map_err(sql)?;
        stats.push(("undo".into(), Json::Str("Undo on the Setup tab (restores master.db from its backup)".into())));
    }
    Ok(stats)
}

/// cues.other_app_plans(db) with Rekordbox chosen: Traktor's hot cues into the slots still free in Rekordbox.
fn other_plans(db: Option<&str>, src: &Result<Vec<(String, Rc<TkTrack>)>, String>, pending: &[String]) -> Result<Vec<(String, library::cues::Todo)>, Error> {
    use library::cues::{Add, Plan, Todo};
    let src = match src {
        Ok(s) => s,
        Err(m) => return tk::exit(format!("Couldn't read the other app's cues: {m}")),
    };
    let path = match find(db) {
        Ok(p) => p,
        Err(e) => return match system_exit(&e) { Some(m) => tk::exit(format!("Couldn't read the other app's cues: {m}")), None => Err(e) },
    };
    let mut dst: Vec<(String, Option<rbl::Grid>)> = rbl::grids(&path, true, norm)
        .map_err(|e| Error::Py(format!("ValueError: Couldn't read Rekordbox's grids: {e}")))?.into_iter().map(|(p, g)| (p, Some(g))).collect();
    for p in pending {
        if !dst.iter().any(|x| x.0 == *p) {
            dst.push((p.clone(), None));
        }
    }
    let by: HashMap<&str, &Rc<TkTrack>> = src.iter().map(|(p, t)| (p.as_str(), t)).collect();
    let mut out = vec![];
    for (p, d) in &dst {
        let Some(s) = by.get(p.as_str()) else { continue };
        let held: Vec<i64> = d.as_ref().map(|g| g.cues.iter().map(|c| c.hotcue).filter(|h| *h >= 0).collect()).unwrap_or_default();
        let mut add = vec![];
        for (ms, lp, hot, name, bars) in &s.cues {
            if !(0..=7).contains(hot) || held.contains(hot) {
                continue;
            }
            let name = match name.as_deref() {
                Some(n) if library::py::strip(n).to_lowercase() == "n.n." => String::new(),
                Some(n) => n.to_string(),
                None => String::new(),
            };
            add.push(Add { name, kind: if *lp { "loop" } else { "cue" }.into(), ms: *ms, len_ms: bars.unwrap_or(0.0) * 4.0 * 60000.0 / s.bpm,
                           slot: Some(*hot), hand: true, source: Some("Traktor".into()) });
        }
        if !add.is_empty() {
            let grid = match d.as_ref().and_then(|g| g.grid_ms.map(|gm| (g.bpm, gm))) {
                Some((b, gm)) => grid_key(b, gm),
                None => NOGRID.to_string(),
            };
            out.push((p.clone(), Todo { grid, plan: Plan { add, ..Plan::default() }, bpm: (s.bpm != 0.0).then_some(s.bpm), restore: true }));
        }
    }
    Ok(out)
}

/// gridfix._apply_rekordbox(dry_run, db): the approved grid fixes, then _after_write.
pub(super) fn grids_step(rdb: Option<&str>, dry: bool, todo: &[GridRow]) -> Result<Stats, Error> {
    let mut con = db()?;
    grid_tables(&mut con)?;
    con.commit().map_err(sql)?;
    if todo.is_empty() {
        return tk::exit("Nothing approved yet: approve grid fixes in the web page (uv run dj-track-analyzer web).");
    }
    let (mut out, done) = shift_grids(todo, rdb, dry)?;
    if !dry && out.iter().any(|(k, v)| k == "changed" && v.truthy()) {
        let backup = out.iter().find(|(k, _)| k == "backup").map(|(_, v)| v.clone()).unwrap_or(Json::Null);
        let d: Vec<(String, Json, f64, f64)> = done.into_iter().map(|(p, s, b, g)| (p, Json::Int(s), b, g)).collect();
        grids_after_write(&mut con, todo, &d, backup)?;
        out.push(("undo".into(), Json::Str("uv run dj-track-analyzer sync --undo".into())));
    }
    Ok(out)
}

/// setplan.crates_to_traktor on Rekordbox.
fn crates_step(cs: &[Crate], dry: bool) -> Result<Stats, Error> {
    let lists: Vec<(String, Option<Vec<String>>)> = cs.iter().map(|c| (c.name.clone(), Some(c.tracks.iter().map(|t| t.path.clone()).collect()))).collect();
    let mut out = write_playlists(&dedup(lists), CRATE_FOLDER, None, dry, false, "the crate playlists")?;
    let n = out.iter().find(|(k, _)| k == "not_in_rekordbox").map(|(_, v)| v.clone()).unwrap_or(Json::Int(0));
    out.push(("not_in_traktor".into(), n));
    out.push(("undo".into(), Json::Str("uv run dj-track-analyzer crates --remove".into())));
    Ok(out)
}

/// A dict made from (key, value) pairs: a later pair takes an earlier one's place.
pub(super) fn dedup<V>(v: Vec<(String, V)>) -> Vec<(String, V)> {
    let mut out: Vec<(String, V)> = vec![];
    for (k, x) in v {
        match out.iter_mut().find(|e| e.0 == k) {
            Some(e) => e.1 = x,
            None => out.push((k, x)),
        }
    }
    out
}

/// sync.run's loop over the steps, shared by the sync and the copy: each step's report, what it wrote for the undo.
fn run_steps(steps: &[String], dry: bool, mut step: impl FnMut(&str, &[String]) -> Result<Stats, Error>)
             -> Ran {
    let mut out_steps: Stats = vec![];
    let mut changed = false;
    let mut written: Vec<(String, String)> = vec![];
    let mut pending: Vec<String> = vec![];
    let res = (|| -> Result<(), Error> {
        for s in steps {
            host::log(&format!("Sync: {s}{}", if dry { " (preview)" } else { "" }));
            let mut r = match step(s, &pending) {
                Ok(r) => r,
                Err(e) => match system_exit(&e) {
                    Some(m) => {
                        tk::put(&mut out_steps, s, Json::Object(vec![("skipped".into(), Json::Str(m))]));
                        continue;
                    }
                    None => return Err(e),
                },
            };
            r.retain(|(k, _)| k != "undo");
            if let Some((_, Json::List(a))) = r.iter().find(|(k, _)| k == "add_paths")
                && dry
                && !a.is_empty()
            {
                pending = a.iter().filter_map(|x| match x { Json::Str(s) => Some(s.clone()), _ => None }).collect();
            }
            r.retain(|(k, _)| k != "add_paths");
            changed |= r.iter().any(|(k, v)| k == "changed" && v.truthy());
            if let Some((_, b)) = r.iter().find(|(k, _)| k == "backup")
                && b.truthy()
            {
                let Json::Str(b) = b else { return bad_value() };
                written.push((s.clone(), b.clone()));
            }
            tk::put(&mut out_steps, s, Json::Object(r));
        }
        Ok(())
    })();
    (res, out_steps, changed, written)
}

/// sync.run(nml, dry_run, steps) with Rekordbox chosen.
pub(super) fn sync(ns: &Namespace, nml: Option<&str>, dry: bool, steps: &[String]) -> R {
    check_closed(dry, "the sync")?;
    let has = |s: &str| steps.iter().any(|x| x == s);
    let mut con = db()?;
    let known = if has("tracks") { known_tracks(&mut con)? } else { vec![] };
    let (mut cue_plans, pending_plans) = if has("cues") || has("grids") { cue_todo(&mut con)? } else { (vec![], false) };
    if has("cues") && !dry && pending_plans {
        super::cues::models_ready()?; // new approvals: _unticked asks the cue model what was left unticked
    }
    let grids = if has("grids") { grid_todo(&mut con)? } else { vec![] };
    drop(con);
    probe(None)?;
    if nml.is_some() && (has("cues") || has("grids")) {
        probe(nml)?;
    }
    let (res, out_steps, changed, written) = run_steps(steps, dry, |s, pending| match s {
        "tracks" => sync_tracks(dry, &known, true),
        "genres" => genres_step(dry),
        "hype" => {
            let h: HashMap<String, i64> = db().and_then(|mut c| hype_compute(&mut c))?.into_iter().collect();
            write_hype(&h, dry, false, false)
        }
        "cues" => cues_step(nml, dry, std::mem::take(&mut cue_plans), pending, true),
        "grids" => grids_step(nml, dry, &grids),
        "crates" => {
            let ns2: Namespace = vec![("warmup_max_hype".into(), Json::Int(5)), ("peak_min_hype".into(), Json::Int(8)),
                                      ("closing_min_hype".into(), Json::Int(6))];
            crates_build(&ns2, None, nml).and_then(|(_, _, cs)| crates_step(&cs, dry))
        }
        _ => samples_step(dry),
    });
    sync_finish(ns, dry, false, res, out_steps, changed, &written, "rekordbox")
}

// ---- the copy: Traktor's library into Rekordbox -----------------------------------------------------------------

/// sync._values("rekordbox", db): Rekordbox's values, its errors raised as they are.
fn rb_values_at(db: Option<&str>) -> Result<Values, Error> {
    match rb_source(db)? {
        Ok(src) => rb_values(&Ok(src)),
        Err(m) => tk::exit(m),
    }
}

/// sync._source with Rekordbox chosen: Traktor's own collection's values.
fn source(src: &Result<Values, String>) -> Result<&Values, Error> {
    match src {
        Ok(v) => Ok(v),
        Err(m) => tk::exit(format!("Couldn't read Traktor: {m}")),
    }
}

/// sync._diff(nml, field): {raw path: (Rekordbox's value, Traktor's)} where Traktor has another one.
fn diff(src: &Values, tgt: &Values, genres: bool) -> Diffs {
    let by: HashMap<&str, usize> = src.iter().enumerate().map(|(i, v)| (v.0.as_str(), i)).collect();
    let (mut g, mut c) = (vec![], vec![]);
    for (k, raw, cg, cc) in tgt {
        let Some(&i) = by.get(k.as_str()) else { continue };
        let s = &src[i];
        if genres {
            if let Some(sg) = s.2.as_ref().filter(|x| !x.is_empty())
                && Some(sg) != cg.as_ref()
            {
                g.push((raw.clone(), (cg.clone(), sg.clone())));
            }
        } else if let Some(sc) = s.3
            && Some(sc) != *cc
        {
            c.push((raw.clone(), (*cc, sc)));
        }
    }
    (dedup(g), dedup(c))
}

fn copy_field(nml: Option<&str>, dry: bool, src: &Result<Values, String>, genres: bool) -> Result<Stats, Error> {
    let s = source(src)?;
    let t = rb_values_at(nml)?;
    let (g, c) = diff(s, &t, genres);
    if genres {
        if g.is_empty() {
            return tk::exit("every track has Traktor's genre already (or Traktor has none)");
        }
        set_genres(&g, dry)
    } else {
        if c.is_empty() {
            return tk::exit("every track has Traktor's colour already (or Traktor has none)");
        }
        set_colors(&c, dry)
    }
}

fn copy_tracks(dry: bool, src: &Result<Values, String>) -> Result<Stats, Error> {
    let (files, _, n_rec) = rb_sorted_out(source(src)?)?;
    let tracks = stem_known(&files)?;
    match sync_tracks(dry, &tracks, false) {
        Ok(mut r) => {
            if n_rec > 0 {
                r.push(("recordings_left_out".into(), int(n_rec)));
            }
            Ok(r)
        }
        Err(e) if nothing_to_sync(&e) => tk::exit(format!("every track in Traktor is already in Rekordbox{}",
            if n_rec > 0 { format!(" ({n_rec} recordings left out)") } else { String::new() })),
        Err(e) => Err(e),
    }
}

fn copy_samples(dry: bool, src: &Result<Values, String>) -> Result<Stats, Error> {
    let (_, samples, _) = rb_sorted_out(source(src)?)?;
    if samples.is_empty() {
        return tk::exit("Traktor has no samples in its collection");
    }
    match add_samples(&samples, dry, "From Traktor") {
        Err(e) if nothing_to_sync(&e) => tk::exit("every sample in Traktor is already in Rekordbox"),
        r => r,
    }
}

fn copy_grids(nml: Option<&str>, dry: bool, tkg: &Result<Vec<(String, Rc<TkTrack>)>, String>) -> Result<Stats, Error> {
    let tkg = match tkg {
        Ok(g) => g,
        Err(m) => return tk::exit(format!("Couldn't read Traktor's grids: {m}")),
    };
    let out = write_grids(tkg, nml, dry)?;
    if !out.iter().any(|(k, v)| k == "changed" && v.truthy()) {
        let n = match out.iter().find(|(k, _)| k == "not_analysed") { Some((_, Json::List(l))) => l.len(), _ => 0 };
        return tk::exit(format!("every analysed track already has Traktor's grid{}",
                                if n > 0 { format!("; {n} not analysed in Rekordbox yet") } else { String::new() }));
    }
    Ok(out)
}

fn copy_playlists(nml: Option<&str>, dry: bool, lists: &Result<Vec<library::traktor::Playlist>, String>, pending: &[String]) -> Result<Stats, Error> {
    let lists = match lists {
        Ok(l) => l,
        Err(m) => return tk::exit(format!("Couldn't read Traktor's playlists: {m}")),
    };
    let lists: Vec<&library::traktor::Playlist> = lists.iter().filter(|p| !p.path.starts_with("From ")).collect();
    if lists.is_empty() {
        return tk::exit("Traktor has no playlists with tracks on disk");
    }
    let folder = "From Traktor (Track Analyzer)";
    let pend: HashSet<String> = pending.iter().map(|p| library::text::nfc(p)).collect();
    let mut out = write_playlists(&dedup(lists.iter().map(|p| (p.path.clone(), Some(p.files.clone()))).collect()), folder, nml, dry,
                                  false, "the playlists")?;
    let missing = match out.iter().find(|(k, _)| k == "missing") { Some((_, Json::List(l))) => l.clone(), _ => vec![] };
    out.retain(|(k, _)| k != "missing");
    let gone: HashSet<String> = missing.iter().filter_map(|m| match m { Json::Str(s) => Some(library::text::nfc(s)), _ => None }).collect();
    let soon = |files: &[String]| files.iter().filter(|f| { let n = library::text::nfc(f); pend.contains(&n) && gone.contains(&n) }).count() as i64;
    let mut later_all = 0;
    if let Some((_, Json::Object(pl))) = out.iter_mut().find(|(k, _)| k == "playlists") {
        for p in &lists {
            let k = soon(&p.files);
            later_all += k;
            if let Some((_, Json::Int(n))) = pl.iter_mut().find(|(n, _)| *n == p.path) {
                *n += k;
            }
        }
    }
    let nir = match out.iter().find(|(k, _)| k == "not_in_rekordbox") { Some((_, Json::Int(n))) => *n, _ => 0 };
    out.retain(|(k, _)| k != "not_in_rekordbox");
    out.push(("not_in_this_app".into(), Json::Int(nir - later_all)));
    let items: Vec<(String, i64)> = match out.iter().find(|(k, _)| k == "playlists") {
        Some((_, Json::Object(pl))) => pl.iter().map(|(n, v)| (n.clone(), match v { Json::Int(i) => *i, _ => 0 })).collect(),
        _ => vec![],
    };
    out.push(("playlists_copied".into(), int(items.len())));
    out.push(("changes".into(), strs(&library::plans::listed(folder, &items))));
    Ok(out)
}

/// sync.run(nml, dry_run, steps, copy=True) with Rekordbox chosen: Traktor's library (its own collection, read once:
/// the copy doesn't change it) into Rekordbox.
pub(super) fn copy(ns: &Namespace, nml: Option<&str>, dry: bool, steps: &[String]) -> R {
    check_closed(dry, "the copy")?;
    let has = |s: &str| steps.iter().any(|x| x == s);
    let as_msg = |e: Error| -> Result<String, Error> { match system_exit(&e) { Some(m) => Ok(m), None => Err(e) } };
    let src: Result<Values, String> = if has("tracks") || has("genres") || has("colours") || has("samples") {
        match tk_values(None) { Ok(v) => Ok(v), Err(e) => Err(as_msg(e)?) }
    } else {
        Err(String::new())
    };
    let tkg: Result<Vec<(String, Rc<TkTrack>)>, String> = if has("cues") || has("grids") {
        match tk::find_collection(None).and_then(|p| tk_grids(&p)) { Ok(g) => Ok(g), Err(e) => Err(as_msg(e)?) }
    } else {
        Ok(vec![])
    };
    let lists: Result<Vec<library::traktor::Playlist>, String> = if has("playlists") {
        let exts: Vec<String> = AUDIO_EXTS.iter().map(|s| s.to_string()).collect();
        let mut exts = exts;
        exts.sort();
        match tk::find_collection(None).and_then(|p| library::traktor::playlists(&p, &exts)) { Ok(l) => Ok(l), Err(e) => Err(as_msg(e)?) }
    } else {
        Ok(vec![])
    };
    probe(None)?;
    if nml.is_some() {
        probe(nml)?;
    }
    let (res, out_steps, changed, written) = run_steps(steps, dry, |s, pending| match s {
        "tracks" => copy_tracks(dry, &src),
        "genres" => copy_field(nml, dry, &src, true),
        "colours" => copy_field(nml, dry, &src, false),
        "cues" => {
            let todo = other_plans(nml, &tkg, pending)?;
            cues_step(nml, dry, todo, pending, false)
        }
        "grids" => copy_grids(nml, dry, &tkg),
        "playlists" => copy_playlists(nml, dry, &lists, pending),
        _ => copy_samples(dry, &src),
    });
    sync_finish(ns, dry, true, res, out_steps, changed, &written, "rekordbox")
}

/// hype._traktor_info with Rekordbox chosen: {path: stars, plays, colour} from master.db (none where it isn't found).
pub(super) fn info() -> Result<HashMap<String, TkInfo>, Error> {
    let mut out = HashMap::new();
    let path = match find(None) {
        Ok(p) => p,
        Err(e) if system_exit(&e).is_some() => return Ok(out),
        Err(Error::Io(_)) => return Ok(out),
        Err(e) => return Err(e),
    };
    let rows = rbl::load(&path).map_err(|e| Error::Py(format!("ValueError: Couldn't read Rekordbox's database: {e}")))?;
    let mut cols: HashMap<String, i64> = HashMap::new();
    for t in &rows.tracks {
        let Val::Int(c) = rb_val(t, "color") else { return bad_value() };
        let p = rb_val(t, "path");
        if let Some(c) = rb_to_our(*c)
            && p.truthy()
        {
            cols.insert(norm(&rb_text(p)?), c);
        }
    }
    for t in &rows.tracks {
        let p = rb_val(t, "path");
        if !p.truthy() {
            continue;
        }
        let p = norm(&rb_text(p)?);
        let stars = match rb_val(t, "rating") {
            Val::Null => None,
            Val::Int(r) => (1..=5).contains(r).then_some(*r),
            _ => return bad_value(),
        };
        let plays = match rb_val(t, "plays") { Val::Int(n) => *n, _ => return bad_value() };
        let colour = cols.get(&p).map(|c| COLOR_NAMES[*c as usize - 1].to_string());
        out.insert(p, TkInfo { stars, plays, colour });
    }
    Ok(out)
}

#[cfg(test)]
mod colour_tests {
    use super::*;

    #[test]
    fn colour_mapping() {
        // our 1-7 as Rekordbox's djmdColor IDs: Red, Orange, Yellow, Green, Blue, Purple, Pink (pyrekordbox's names)
        assert_eq!(OUR_TO_RB, [2, 3, 4, 5, 7, 8, 1]);
        assert_eq!(rb_to_our(6), Some(5)); // Aqua reads as Blue; never written
        assert!(!OUR_TO_RB.contains(&6));
        assert!((1..=7).all(|i| rb_to_our(OUR_TO_RB[i - 1]) == Some(i as i64)));
    }
}
