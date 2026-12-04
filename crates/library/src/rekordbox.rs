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

/// rekordbox.shift_ms: milliseconds to add to a Rekordbox time to get Traktor's (the timeline cues measure on): one
/// 1152-sample frame for an MP3, 0 for other files. A rate of 0 or none counts as 44100.
pub fn shift_ms(path: &str, sample_rate: Option<i64>) -> f64 {
    if !path.to_lowercase().ends_with(".mp3") {
        return 0.0;
    }
    1152.0 * 1000.0 / sample_rate.filter(|s| *s != 0).unwrap_or(44100) as f64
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
        let sh = shift_ms(&p, get(&r, "SampleRate").int()?);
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

// ---- the scan's and the tracklist's reads (docs/RUST.md stage 14-3c-3c) --------------------------------------------

// analysis.CAMELOT_MINOR / CAMELOT_MAJOR: pitch class -> Camelot number
const CAMELOT_MINOR: [u8; 12] = [5, 12, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10];
const CAMELOT_MAJOR: [u8; 12] = [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1];
// analysis.PITCH
const PITCH: [(&str, u8); 21] = [("C", 0), ("B#", 0), ("C#", 1), ("Db", 1), ("D", 2), ("D#", 3), ("Eb", 3), ("E", 4),
    ("Fb", 4), ("F", 5), ("E#", 5), ("F#", 6), ("Gb", 6), ("G", 7), ("G#", 8), ("Ab", 8), ("A", 9), ("A#", 10),
    ("Bb", 10), ("B", 11), ("Cb", 11)];

/// `(1[0-2]|[1-9])\s*` then one char of `letters` at the end: (the number, the letter).
fn num_letter(s: &str, letters: &str) -> Option<(u8, char)> {
    let b = s.as_bytes();
    let tail = |n: usize| -> Option<char> {
        let rest = s[n..].trim_start_matches(crate::py::is_space);
        let mut cs = rest.chars();
        let c = cs.next()?;
        (cs.next().is_none() && letters.contains(c)).then_some(c)
    };
    if b.len() >= 2 && b[0] == b'1' && (b'0'..=b'2').contains(&b[1])
        && let Some(c) = tail(2) {
        return Some((10 + b[1] - b'0', c));
    }
    if !b.is_empty() && (b'1'..=b'9').contains(&b[0])
        && let Some(c) = tail(1) {
        return Some((b[0] - b'0', c));
    }
    None
}

/// rekordbox.key_camelot: djmdKey.ScaleName (classic, Open Key or Camelot, free text) as Camelot, or None.
pub fn key_camelot(name: Option<&str>) -> Option<String> {
    let s = crate::py::strip(name.unwrap_or(""));
    if let Some((n, l)) = num_letter(s, "mMdD") {
        let n = (n as u32 + 6) % 12 + 1; // Open Key 1 = Camelot 8
        return Some(format!("{n}{}", if l.eq_ignore_ascii_case(&'m') { 'A' } else { 'B' }));
    }
    if let Some((n, l)) = num_letter(s, "aAbB") {
        return Some(format!("{n}{}", l.to_ascii_uppercase()));
    }
    // CLASSIC, re.I: ([A-Ga-g])\s*([#b♯♭]?)\s*(m|min|minor|maj|major)?
    let mut cs = s.chars();
    let tonic = cs.next().filter(|c| c.is_ascii_alphabetic() && ('A'..='G').contains(&c.to_ascii_uppercase()))?;
    let rest = cs.as_str().trim_start_matches(crate::py::is_space);
    let (acc, rest) = match rest.chars().next() {
        Some(c @ ('#' | 'b' | 'B' | '♯' | '♭')) => (Some(c), &rest[c.len_utf8()..]),
        _ => (None, rest),
    };
    // re.I folds the mode's letters; of the non-ASCII ones only "ı" and "İ" fold to one of them (i)
    let mode: String = rest.trim_start_matches(crate::py::is_space).chars()
        .map(|c| if c == 'ı' || c == 'İ' { 'i' } else { c.to_ascii_lowercase() }).collect();
    let minor = match mode.as_str() {
        "" | "maj" | "major" => false,
        "m" | "min" | "minor" => true,
        _ => return None, // nothing to backtrack to: no mode starts with b or a space
    };
    classic(tonic, acc, minor)
}

fn classic(tonic: char, acc: Option<char>, minor: bool) -> Option<String> {
    let acc = match acc {
        Some('♯') => "#".to_string(),
        Some('♭') => "b".to_string(),
        Some(c) => c.to_string(),
        None => String::new(),
    };
    let name = format!("{}{acc}", tonic.to_ascii_uppercase());
    let pc = PITCH.iter().find(|(n, _)| *n == name)?.1 as usize;
    Some(if minor { format!("{}A", CAMELOT_MINOR[pc]) } else { format!("{}B", CAMELOT_MAJOR[pc]) })
}

/// rekordbox.norm_path: NFC, and on Windows a drive path with backslashes.
pub fn norm_path(p: &str, windows: bool) -> String {
    let p = crate::text::nfc(p);
    let b = p.as_bytes();
    if windows && b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/' { p.replace('/', "\\") } else { p }
}

/// Camelot's number and letter as tracklist's key: (PITCH_NAMES of the pitch class, "minor" / "major").
pub fn camelot_pitch(cam: &str) -> Option<(usize, bool)> {
    let (n, l) = cam.split_at(cam.len().checked_sub(1)?);
    let n: u8 = n.parse().ok()?;
    let minor = l == "A";
    let t = if minor { CAMELOT_MINOR } else { CAMELOT_MAJOR };
    t.iter().position(|&v| v == n).map(|pc| (pc, minor))
}

/// rekordbox.track_info(rows=...): (file path, (BPM, Camelot)) a dict by path; Err where Python raises.
pub fn track_info(rows: &Rows, windows: bool) -> Res<crate::traktor::TrackInfo> {
    let mut out: crate::traktor::TrackInfo = vec![];
    let mut at: HashMap<String, usize> = HashMap::new();
    for t in &rows.tracks {
        let f = |k: &str| t.iter().find(|(n, _)| *n == k).map(|(_, v)| v).unwrap_or(&Val::Null);
        let bpm = match f("bpm") {
            Val::Null => None,
            Val::Int(b) => (*b > 0).then(|| *b as f64 / 100.0),
            Val::Real(b) => (*b > 0.0).then(|| b / 100.0),
            Val::Text(s) if s.is_empty() => None,
            _ => return Err("track_info: a BPM that isn't a number".into()),
        };
        let cam = match f("key") {
            Val::Null => key_camelot(None),
            Val::Text(k) => key_camelot(Some(k)),
            _ => return Err("track_info: a key name that isn't text".into()),
        };
        let path = match f("path") {
            Val::Text(p) => p,
            _ => return Err("track_info: a path that isn't text".into()),
        };
        if !path.is_empty() && (bpm.is_some() || cam.is_some()) {
            let k = norm_path(path, windows);
            match at.get(&k) {
                Some(&i) => out[i].1 = (bpm, cam),
                None => {
                    at.insert(k.clone(), out.len());
                    out.push((k, (bpm, cam)));
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod key_tests {
    use super::*;

    #[test]
    fn key_camelot_as_python() {
        // expectations from rekordbox.key_camelot (Python, after its folded-minor fix)
        let cases: &[(&str, Option<&str>)] = &[
            ("8A", Some("8A")), ("8a", Some("8A")), (" 12 B ", Some("12B")), ("1m", Some("8A")), ("1D", Some("8B")),
            ("7d", Some("2B")), ("10m", Some("5A")), ("13m", None), ("0A", None), ("Am", Some("8A")),
            ("A m", Some("8A")), ("Amin", Some("8A")), ("AMINOR", Some("8A")), ("Amaj", Some("11B")), ("C#", Some("3B")),
            ("Db m", Some("12A")), ("Bbm", Some("3A")), ("bb", Some("6B")), ("BB", None), ("ABM", None),
            ("E♭m", Some("2A")), ("F♯", Some("2B")), ("Hm", None), ("", None), ("A minor x", None), ("1 2m", None),
            ("B#", Some("8B")), ("Cb", Some("1B")), ("Fb min", Some("9A")), ("Amİn", Some("8A")), ("Amın", Some("8A")),
            ("A\u{2003}m", Some("8A")), ("12M", Some("7A")),
        ];
        for (k, want) in cases {
            assert_eq!(key_camelot(Some(k)).as_deref(), *want, "{k:?}");
        }
        assert_eq!(key_camelot(None), None);
        assert_eq!(camelot_pitch("8A"), Some((9, true)));
        assert_eq!(camelot_pitch("11B"), Some((9, false)));
    }

    #[test]
    fn rb_local_forms() {
        use crate::rbwrite::rb_local;
        // zoneless: the wall time as written (spaces stripped as pyrekordbox's fallback does)
        assert_eq!(rb_local("2026-01-15 21:00:00"), Some(([2026, 1, 15, 21, 0, 0], 0)));
        assert_eq!(rb_local(" 2026-01-15 21:00:00.5 "), Some(([2026, 1, 15, 21, 0, 0], 500000)));
        // zoned: "Z", "+HH:MM" and Rekordbox's " +00:00" after the milliseconds name the same moment
        let a = rb_local("2026-01-15 21:00:00.123 +00:00").unwrap();
        assert_eq!(rb_local("2026-01-15T21:00:00.123Z").unwrap(), a);
        assert_eq!(rb_local("2026-01-15 23:00:00.123+02:00").unwrap(), a);
        assert_eq!(a.1, 123000);
        assert_eq!(rb_local("yesterday"), None);
        assert_eq!(rb_local("2026-01-15 21:00:00.123 +0x:00"), None);
    }

    #[test]
    fn mp3_times_move_one_frame() {
        assert!((shift_ms("a.MP3", Some(44100)) - 26.122).abs() < 1e-3);
        assert!((shift_ms("a.mp3", None) - 26.122).abs() < 1e-3);
        assert_eq!(shift_ms("a.flac", Some(44100)), 0.0);
    }

    #[test]
    fn all_open_keys_match_classic() {
        // Open Key nm/nd and the classic names Rekordbox writes itself give the same Camelot
        let minor = ["Am", "Em", "Bm", "F#m", "C#m", "G#m", "D#m", "A#m", "Fm", "Cm", "Gm", "Dm"];
        let major = ["C", "G", "D", "A", "E", "B", "F#", "C#", "G#", "D#", "A#", "F"];
        for n in 1..=12 {
            assert_eq!(key_camelot(Some(&format!("{n}M"))), key_camelot(Some(minor[n - 1])), "{n}M");
            assert_eq!(key_camelot(Some(&format!("{n}D"))), key_camelot(Some(major[n - 1])), "{n}D");
        }
        // the folded minor: "mİn" isn't read as A major (docs/notes/bugs.md)
        assert_eq!(key_camelot(Some("Amİn")).as_deref(), Some("8A"));
        assert_eq!(key_camelot(Some("AMAJ")).as_deref(), Some("11B"));
        assert_eq!(key_camelot(Some("A")).as_deref(), Some("11B"));
    }

    #[test]
    fn track_info_from_rows() {
        let t = |s: &str| Val::Text(s.into());
        let track = |p: &str, bpm: i64, key: Option<&str>| vec![("id", t("1")), ("path", t(p)), ("bpm", Val::Int(bpm)),
                                                               ("key", key.map_or(Val::Null, t))];
        let rows = Rows { tracks: vec![track("/m/a.flac", 12800, Some("1M")), track("/m/b.flac", 12600, Some("C#")),
                                       track("/m/c.flac", 14000, None)],
                          playlists: vec![], songs: vec![], cues: vec![] };
        let got = track_info(&rows, false).unwrap();
        let want = [("/m/a.flac", Some(128.0), Some("8A")), ("/m/b.flac", Some(126.0), Some("3B")), ("/m/c.flac", Some(140.0), None)];
        assert_eq!(got.len(), 3);
        for ((p, (bpm, cam)), (wp, wb, wc)) in got.iter().zip(want) {
            assert_eq!((p.as_str(), *bpm, cam.as_deref()), (norm_path(wp, false).as_str(), wb, wc));
        }
    }
}
