//! Rekordbox's master.db and ANLZ files (docs/RUST.md stage 10). master.db is opened with SQLCipher (rusqlite,
//! the key as rbox and pyrekordbox derive it) and read with plain SQL in the database's own row order, every value
//! as SQLite stores it: pyrekordbox's Integer and VARCHAR columns don't convert either, so the rows match its own.
//! (rbox's models were tried first: they sort playlists and refuse NULLs real libraries have.) The ANLZ files go
//! through rbox (by pyrekordbox's author). Every error here is "leave it to Python", which runs pyrekordbox.

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub type Res<T> = Result<T, String>;

fn e<E: std::fmt::Display>(x: E) -> String {
    x.to_string()
}

/// A value as SQLite stores it.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl Val {
    fn from_ref(v: ValueRef<'_>) -> Res<Val> {
        Ok(match v {
            ValueRef::Null => Val::Null,
            ValueRef::Integer(i) => Val::Int(i),
            ValueRef::Real(f) => Val::Real(f),
            ValueRef::Text(t) => Val::Text(String::from_utf8(t.to_vec()).map_err(|_| "text that isn't UTF-8")?),
            ValueRef::Blob(b) => Val::Blob(b.to_vec()),
        })
    }
    /// Python's truthiness.
    pub fn truthy(&self) -> bool {
        match self {
            Val::Null => false,
            Val::Int(i) => *i != 0,
            Val::Real(f) => *f != 0.0,
            Val::Text(s) => !s.is_empty(),
            Val::Blob(b) => !b.is_empty(),
        }
    }
    /// Python's str(), where it's plain (an ID, used as a dict key).
    pub fn key(&self) -> Res<String> {
        match self {
            Val::Int(i) => Ok(i.to_string()),
            Val::Text(s) => Ok(s.clone()),
            Val::Null => Ok("None".into()),
            _ => Err("an ID that is neither text nor a whole number".into()),
        }
    }
    pub fn text(&self) -> Option<&str> {
        if let Val::Text(s) = self { Some(s) } else { None }
    }
    /// A whole number, for the columns Python does arithmetic on; None for NULL; an error for text or a float
    /// (Python would compare or divide those differently: left to it).
    pub fn int(&self) -> Res<Option<i64>> {
        match self {
            Val::Null => Ok(None),
            Val::Int(i) => Ok(Some(*i)),
            _ => Err("a number column holding text or a float".into()),
        }
    }
}

/// The key pyrekordbox and rbox unlock master.db with (rbox's MAGIC, each byte minus one).
fn key() -> String {
    const MAGIC: &[u8] = b"513ge593d49928d46ggb9ggc9d8e:4254c85:f8e426eg8b92843b2gg547195:8";
    MAGIC.iter().map(|b| (b - 1) as char).collect()
}

/// master.db, unlocked. Reads need a writable folder (journal files), like pyrekordbox's. Reads open it read-write
/// too, with query_only on: master.db is in WAL mode, and a read-only connection can't take away the -wal and -shm
/// it made when it closes, so they stayed next to it (and went into the next backup); pyrekordbox's don't.
pub fn open(path: &Path, write: bool) -> Res<Connection> {
    if !path.is_file() {
        return Err(format!("{} is not there", path.display()));
    }
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(e)?;
    c.pragma_update(None, "key", key()).map_err(e)?;
    c.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(())).map_err(e)?; // a wrong key fails here
    // as pyrekordbox's sqlcipher3 runs it: libsqlite3-sys's bundled build turns foreign keys on by default
    c.pragma_update(None, "foreign_keys", "OFF").map_err(e)?;
    if !write {
        c.pragma_update(None, "query_only", "ON").map_err(e)?;
    }
    Ok(c)
}

/// Every row of `sql` as {column: value}, in the order SQLite gives them.
pub fn rows(c: &Connection, sql: &str) -> Res<Vec<HashMap<String, Val>>> {
    let mut st = c.prepare(sql).map_err(e)?;
    let cols: Vec<String> = st.column_names().iter().map(|s| s.to_string()).collect();
    let mut q = st.query([]).map_err(e)?;
    let mut out = vec![];
    while let Some(r) = q.next().map_err(e)? {
        let mut m = HashMap::with_capacity(cols.len());
        for (i, name) in cols.iter().enumerate() {
            m.insert(name.clone(), Val::from_ref(r.get_ref(i).map_err(e)?)?);
        }
        out.push(m);
    }
    Ok(out)
}

fn get<'a>(r: &'a HashMap<String, Val>, k: &str) -> &'a Val {
    static NULL: Val = Val::Null;
    r.get(k).unwrap_or(&NULL)
}

/// {str(ID): Name} of a name table; empty when the table isn't there (rekordbox._meta_rows's older databases).
fn names(c: &Connection, table: &str, col: &str, optional: bool) -> Res<HashMap<String, Val>> {
    match rows(c, &format!("SELECT ID, {col} FROM {table}")) {
        Ok(rs) => rs.iter().map(|r| Ok((get(r, "ID").key()?, get(r, col).clone()))).collect(),
        Err(_) if optional => Ok(HashMap::new()),
        Err(x) => Err(x),
    }
}

/// A relationship (c.Key, c.Genre, ...): the related row's name, or None when the ID is NULL or unknown.
fn rel(m: &HashMap<String, Val>, id: &Val) -> Res<Val> {
    if *id == Val::Null {
        return Ok(Val::Null);
    }
    Ok(m.get(&id.key()?).cloned().unwrap_or(Val::Null))
}

/// rekordbox.color_id: int(v or 0) when it's a plain whole number 1-8, else 0. Text Python's int() reads in
/// ways this doesn't (underscores, other scripts' digits) is left to Python.
pub fn color_id(v: &Val) -> Res<i64> {
    let n = match v {
        Val::Null => 0,
        Val::Int(i) => *i,
        Val::Real(f) if f.is_finite() => f.trunc() as i64,
        Val::Text(s) => {
            let t = s.trim_matches(|c: char| c.is_ascii_whitespace());
            if t.is_empty() {
                0
            } else if !t.is_ascii() || t.contains('_') {
                return Err("a colour ID Python's int() reads its own way".into());
            } else {
                let d = t.strip_prefix(['+', '-']).unwrap_or(t);
                if d.is_empty() || !d.bytes().all(|b| b.is_ascii_digit()) { 0 } else { t.parse::<i64>().unwrap_or(0) }
            }
        }
        _ => 0,
    };
    Ok(if (1..=8).contains(&n) { n } else { 0 })
}

/// load()'s plays: int(p) if str(p or 0).isdigit() else 0.
fn plays(v: &Val) -> Res<i64> {
    Ok(match v {
        Val::Int(i) if *i >= 0 => *i,
        Val::Text(s) if !s.is_ascii() => return Err("a play count in other digits".into()),
        Val::Text(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => s.parse().map_err(e)?,
        _ => 0,
    })
}

pub type Row = Vec<(&'static str, Val)>;

pub struct Rows {
    pub tracks: Vec<Row>,
    pub playlists: Vec<Row>,
    pub songs: Vec<Row>,
    pub cues: Vec<Row>,
}

/// rekordbox.load: the rows the app uses, deleted tracks (rb_local_deleted) left out.
pub fn load(path: &Path) -> Res<Rows> {
    let c = open(path, false)?;
    let keys = names(&c, "djmdKey", "ScaleName", false)?;
    let genres = names(&c, "djmdGenre", "Name", false)?;
    let mut tracks = vec![];
    for r in rows(&c, "SELECT * FROM djmdContent")? {
        if get(&r, "rb_local_deleted").truthy() {
            continue;
        }
        let path = match get(&r, "FolderPath") {
            v if v.truthy() => v.clone(),
            _ => Val::Text(String::new()),
        };
        tracks.push(vec![
            ("id", Val::Text(get(&r, "ID").key()?)),
            ("path", path),
            ("bpm", get(&r, "BPM").clone()),
            ("key", rel(&keys, get(&r, "KeyID"))?),
            ("genre", rel(&genres, get(&r, "GenreID"))?),
            ("color", Val::Int(color_id(get(&r, "ColorID"))?)),
            ("comment", get(&r, "Commnt").clone()),
            ("rating", get(&r, "Rating").clone()),
            ("size", get(&r, "FileSize").clone()),
            ("plays", Val::Int(plays(get(&r, "DJPlayCount"))?)),
        ]);
    }
    let or_empty = |v: &Val| if v.truthy() { v.clone() } else { Val::Text(String::new()) };
    let or_zero = |v: &Val| if v.truthy() { v.clone() } else { Val::Int(0) };
    let playlists = rows(&c, "SELECT * FROM djmdPlaylist")?
        .iter()
        .map(|p| {
            Ok(vec![
                ("id", Val::Text(get(p, "ID").key()?)),
                ("name", or_empty(get(p, "Name"))),
                ("attribute", get(p, "Attribute").clone()),
                ("parent", Val::Text(get(p, "ParentID").key()?)),
                ("seq", or_zero(get(p, "Seq"))),
            ])
        })
        .collect::<Res<_>>()?;
    let songs = rows(&c, "SELECT * FROM djmdSongPlaylist")?
        .iter()
        .map(|s| {
            Ok(vec![
                ("playlist", Val::Text(get(s, "PlaylistID").key()?)),
                ("track", Val::Text(get(s, "ContentID").key()?)),
                ("no", or_zero(get(s, "TrackNo"))),
            ])
        })
        .collect::<Res<_>>()?;
    let cues = rows(&c, "SELECT * FROM djmdCue")?
        .iter()
        .map(|q| {
            Ok(vec![
                ("track", Val::Text(get(q, "ContentID").key()?)),
                ("in_ms", get(q, "InMsec").clone()),
                ("out_ms", get(q, "OutMsec").clone()),
                ("kind", get(q, "Kind").clone()),
                ("name", get(q, "Comment").clone()),
            ])
        })
        .collect::<Res<_>>()?;
    Ok(Rows { tracks, playlists, songs, cues })
}

/// rekordbox._meta_rows: the Tracks tab's fields per live track, in its key order.
pub fn meta_rows(path: &Path) -> Res<Vec<Row>> {
    let c = open(path, false)?;
    let artists = names(&c, "djmdArtist", "Name", true)?;
    let albums = names(&c, "djmdAlbum", "Name", true)?;
    let labels = names(&c, "djmdLabel", "Name", true)?;
    let genres = names(&c, "djmdGenre", "Name", true)?;
    let mut out = vec![];
    for r in rows(&c, "SELECT * FROM djmdContent")? {
        if get(&r, "rb_local_deleted").truthy() {
            continue;
        }
        let g = |k: &str| get(&r, k).clone();
        let path = if get(&r, "FolderPath").truthy() { g("FolderPath") } else { Val::Text(String::new()) };
        let released = if get(&r, "ReleaseDate").truthy() { g("ReleaseDate") } else { g("ReleaseYear") };
        out.push(vec![
            ("path", path),
            ("artist", rel(&artists, get(&r, "ArtistID"))?),
            ("title", g("Title")),
            ("album", rel(&albums, get(&r, "AlbumID"))?),
            ("genre", rel(&genres, get(&r, "GenreID"))?),
            ("label", rel(&labels, get(&r, "LabelID"))?),
            ("remixer", rel(&artists, get(&r, "RemixerID"))?),
            ("producer", rel(&artists, get(&r, "ComposerID"))?),
            ("org_artist", rel(&artists, get(&r, "OrgArtistID"))?),
            ("lyricist", rel(&artists, get(&r, "Lyricist"))?),
            ("mix", g("Subtitle")),
            ("comment", g("Commnt")),
            ("rating", g("Rating")),
            ("plays", g("DJPlayCount")),
            ("added", g("StockDate")),
            ("released", released),
            ("track_no", g("TrackNo")),
            ("bitrate", g("BitRate")),
            ("sample_rate", g("SampleRate")),
            ("size", g("FileSize")),
        ]);
    }
    Ok(out)
}

/// A track's ANLZ file of one kind ("DAT", "EXT", "2EX"): pyrekordbox's get_anlz_path, the share/ folder next to
/// master.db + AnalysisDataPath with that extension. None when there's no path.
pub fn anlz_path(db_path: &Path, analysis: &Val, kind: &str) -> Option<PathBuf> {
    let a = analysis.text().filter(|a| !a.is_empty())?;
    let share = db_path.parent().unwrap_or(Path::new(".")).join("share");
    Some(share.join(a.trim_start_matches(['/', '\\'])).with_extension(kind))
}

/// rekordbox.first_downbeat: seconds of the first beat 1 in the .DAT's PQTZ; None when there's none or it can't be
/// read (pyrekordbox's read errors are None there too).
pub fn first_downbeat(db_path: &Path, analysis: &Val) -> Option<f64> {
    let p = anlz_path(db_path, analysis, "DAT")?;
    if !p.is_file() {
        return None;
    }
    let mut f = rbox::anlz::Anlz::load(&p).ok()?;
    let g = f.get_beat_grid().ok()??;
    g.beats.iter().find(|b| b.beat_number == 1).map(|b| b.time as f64 / 1000.0)
}

pub struct GridCue {
    pub ms: f64,
    pub loop_: bool,
    pub hotcue: i64,
    pub name: Val,
    pub bars: Option<f64>,
}

pub struct Grid {
    pub bpm: f64,
    pub grid_ms: Option<f64>,
    pub shift_ms: f64,
    /// in the database's order: the caller sorts (stable, by ms) after making all_cues
    pub cues: Vec<GridCue>,
    /// the track the entry is for (the later one of two with one FolderPath, as Python's dict keeps it)
    pub content_id: String,
    pub content_uuid: Val,
}

pub const HOT_CUE_KINDS: [i64; 8] = [1, 2, 3, 5, 6, 7, 8, 9];

pub fn slot(kind: &Val) -> i64 {
    match kind {
        Val::Int(k) => HOT_CUE_KINDS.iter().position(|x| x == k).map_or(-1, |i| i as i64),
        _ => -1,
    }
}

/// Python's round(x, 2).
pub fn round2(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{x:.2}").parse().unwrap_or(x)
}

/// rekordbox._grids's data, in its order: (path, grid). `norm` is rekordbox.norm_path.
pub fn grids(path: &Path, ungridded: bool, norm: impl Fn(&str) -> String) -> Res<Vec<(String, Grid)>> {
    grids_on(&open(path, false)?, path, ungridded, norm)
}

/// grids() on an open connection (a write session's: it sees the session's own changes).
pub fn grids_on(c: &Connection, path: &Path, ungridded: bool, norm: impl Fn(&str) -> String) -> Res<Vec<(String, Grid)>> {
    let mut out: Vec<(String, Grid)> = vec![];
    let mut at: HashMap<String, usize> = HashMap::new(); // a dict: a later track with the same path replaces it in place
    let mut by_id: HashMap<String, usize> = HashMap::new();
    for r in rows(c, "SELECT * FROM djmdContent")? {
        let fp = match get(&r, "FolderPath") {
            Val::Text(f) if !f.is_empty() && !get(&r, "rb_local_deleted").truthy() => f.clone(),
            Val::Null | Val::Text(_) => continue,
            _ => return Err("a FolderPath that isn't text".into()),
        };
        let bpm = get(&r, "BPM").int()?.unwrap_or(0);
        let t0 = if bpm > 0 { first_downbeat(path, get(&r, "AnalysisDataPath")) } else { None };
        if t0.is_none() && !ungridded {
            continue;
        }
        let p = norm(&fp);
        let sh = if p.to_lowercase().ends_with(".mp3") {
            let sr = get(&r, "SampleRate").int()?.filter(|s| *s != 0).unwrap_or(44100);
            1152.0 * 1000.0 / sr as f64
        } else {
            0.0
        };
        let g = Grid { bpm: bpm as f64 / 100.0, grid_ms: t0.map(|t| t * 1000.0 + sh), shift_ms: sh, cues: vec![],
                         content_id: get(&r, "ID").key()?, content_uuid: get(&r, "UUID").clone() };
        // two tracks with one FolderPath (a duplicate in the collection) share one entry, in the first one's place:
        // their cues are merged, the later track's grid wins unless it has none and the earlier one has
        let i = match at.get(&p) {
            Some(&i) => {
                if g.grid_ms.is_some() || out[i].1.grid_ms.is_none() {
                    let cues = std::mem::take(&mut out[i].1.cues);
                    out[i].1 = Grid { cues, ..g };
                }
                i
            }
            None => {
                out.push((p.clone(), g));
                at.insert(p, out.len() - 1);
                out.len() - 1
            }
        };
        by_id.insert(get(&r, "ID").key()?, i);
    }
    for q in rows(c, "SELECT * FROM djmdCue")? {
        let Some(&i) = by_id.get(&get(&q, "ContentID").key()?) else { continue };
        let Some(in_ms) = get(&q, "InMsec").int()? else { continue };
        let out_ms = get(&q, "OutMsec").int()?;
        let d = &mut out[i].1;
        let lp = out_ms.is_some_and(|o| o > in_ms);
        let bars = match out_ms {
            Some(o) if lp && d.bpm != 0.0 => Some(round2((o - in_ms) as f64 / (60000.0 / d.bpm) / 4.0)),
            _ => None,
        };
        let name = if get(&q, "Comment").truthy() { get(&q, "Comment").clone() } else { Val::Null };
        d.cues.push(GridCue { ms: in_ms as f64 + d.shift_ms, loop_: lp, hotcue: slot(get(&q, "Kind")), name, bars });
    }
    Ok(out)
}

/// rekordbox.histories's rows: (name, DateCreated, plays), History playlists (not folders) in the database's
/// order, each play (artist, title, FolderPath, BPM, key name, TrackNo, created_at as stored) in its order.
pub fn history_rows(path: &Path) -> Res<Vec<(Val, Val, Vec<Row>)>> {
    let c = open(path, false)?;
    let artists = names(&c, "djmdArtist", "Name", false)?;
    let keys = names(&c, "djmdKey", "ScaleName", false)?;
    let mut contents: HashMap<String, HashMap<String, Val>> = HashMap::new();
    for r in rows(&c, "SELECT * FROM djmdContent")? {
        contents.insert(get(&r, "ID").key()?, r);
    }
    let songs = rows(&c, "SELECT * FROM djmdSongHistory")?;
    let mut out = vec![];
    for h in rows(&c, "SELECT * FROM djmdHistory")? {
        if *get(&h, "Attribute") == Val::Int(1) {
            continue;
        }
        let hid = get(&h, "ID").key()?;
        let mut plays = vec![];
        for s in &songs {
            if get(s, "HistoryID").key()? != hid {
                continue;
            }
            let Some(ct) = contents.get(&get(s, "ContentID").key()?) else { continue };
            plays.push(vec![
                ("artist", rel(&artists, get(ct, "ArtistID"))?),
                ("title", get(ct, "Title").clone()),
                ("path", get(ct, "FolderPath").clone()),
                ("bpm", get(ct, "BPM").clone()),
                ("key", rel(&keys, get(ct, "KeyID"))?),
                ("track_no", get(s, "TrackNo").clone()),
                ("created", get(s, "created_at").clone()),
            ]);
        }
        out.push((get(&h, "Name").clone(), get(&h, "DateCreated").clone(), plays));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_ids_as_python_reads_them() {
        for (v, want) in [(Val::Null, 0), (Val::Int(3), 3), (Val::Int(9), 0), (Val::Text(" 7 ".into()), 7),
                          (Val::Text("+2".into()), 2), (Val::Text("x".into()), 0), (Val::Text("".into()), 0)] {
            assert_eq!(color_id(&v).unwrap(), want, "{v:?}");
        }
        assert!(color_id(&Val::Text("1_0".into())).is_err());
    }

    #[test]
    fn plays_as_isdigit_reads_them() {
        assert_eq!(plays(&Val::Text("12".into())).unwrap(), 12);
        assert_eq!(plays(&Val::Int(-1)).unwrap(), 0);
        assert_eq!(plays(&Val::Text("1.5".into())).unwrap(), 0);
        assert_eq!(plays(&Val::Null).unwrap(), 0);
    }

    #[test]
    fn rounds_as_python() {
        assert_eq!(round2(2.675), 2.67);
        assert_eq!(round2(0.125), 0.12);
    }
}
