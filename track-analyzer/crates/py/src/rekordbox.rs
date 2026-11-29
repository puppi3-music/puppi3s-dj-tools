//! The bindings of crates/library's Rekordbox part (docs/RUST.md stage 10): rekordbox.py's reads of master.db and
//! the ANLZ files, as the same plain rows. Any error is NotImplementedError: rekordbox.py then runs pyrekordbox.

use library::rekordbox as rb;
use pyo3::exceptions::PyNotImplementedError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use std::path::PathBuf;

fn ni(m: String) -> PyErr {
    PyNotImplementedError::new_err(format!("rbox: {m}"))
}

/// rekordbox.norm_path: NFC, and on Windows a drive path with backslashes.
pub fn norm_path(p: &str) -> String {
    let p = library::text::nfc(p);
    let b = p.as_bytes();
    if cfg!(windows) && b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/' {
        return p.replace('/', "\\");
    }
    p
}

fn val<'py>(py: Python<'py>, v: &rb::Val) -> PyResult<Bound<'py, PyAny>> {
    Ok(match v {
        rb::Val::Null => py.None().into_bound(py),
        rb::Val::Int(i) => i.into_pyobject(py)?.into_any(),
        rb::Val::Real(f) => f.into_pyobject(py)?.into_any(),
        rb::Val::Text(t) => t.into_pyobject(py)?.into_any(),
        rb::Val::Blob(b) => pyo3::types::PyBytes::new(py, b).into_any(),
    })
}

fn row<'py>(py: Python<'py>, r: &rb::Row) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    for (k, v) in r {
        d.set_item(*k, val(py, v)?)?;
    }
    Ok(d)
}

fn row_list<'py>(py: Python<'py>, rs: &[rb::Row]) -> PyResult<Bound<'py, PyList>> {
    let out = PyList::empty(py);
    for r in rs {
        out.append(row(py, r)?)?;
    }
    Ok(out)
}

#[pyfunction]
fn rekordbox_load<'py>(py: Python<'py>, path: PathBuf) -> PyResult<Bound<'py, PyDict>> {
    let r = py.detach(|| rb::load(&path)).map_err(ni)?;
    let out = PyDict::new(py);
    out.set_item("tracks", row_list(py, &r.tracks)?)?;
    out.set_item("playlists", row_list(py, &r.playlists)?)?;
    out.set_item("songs", row_list(py, &r.songs)?)?;
    out.set_item("cues", row_list(py, &r.cues)?)?;
    Ok(out)
}

#[pyfunction]
fn rekordbox_meta_rows<'py>(py: Python<'py>, path: PathBuf) -> PyResult<Bound<'py, PyList>> {
    let rows = py.detach(|| rb::meta_rows(&path)).map_err(ni)?;
    row_list(py, &rows)
}

/// rekordbox._grids's data dicts: {path: {bpm, grid_ms, (nogrid,) cues, all_cues, marks, shift_ms}}.
#[pyfunction]
fn rekordbox_grids<'py>(py: Python<'py>, path: PathBuf, ungridded: bool) -> PyResult<Bound<'py, PyDict>> {
    let gs = py.detach(|| rb::grids(&path, ungridded, norm_path)).map_err(ni)?;
    let out = PyDict::new(py);
    for (p, g) in gs {
        out.set_item(p, grid_dict(py, g)?)?;
    }
    Ok(out)
}

/// One grids() entry as rekordbox._grids makes it.
fn grid_dict<'py>(py: Python<'py>, mut g: rb::Grid) -> PyResult<Bound<'py, PyDict>> {
    {
        let d = PyDict::new(py);
        d.set_item("bpm", g.bpm)?;
        d.set_item("grid_ms", g.grid_ms)?;
        if g.grid_ms.is_none() {
            d.set_item("nogrid", true)?;
        }
        let all = PyList::empty(py);
        for c in &g.cues {
            let a = PyDict::new(py);
            a.set_item("ms", c.ms)?;
            a.set_item("type", if c.loop_ { "loop" } else { "cue" })?;
            a.set_item("hotcue", c.hotcue)?;
            all.append(a)?;
        }
        g.cues.sort_by(|a, b| a.ms.partial_cmp(&b.ms).unwrap_or(std::cmp::Ordering::Equal));
        let cues = PyList::empty(py);
        for c in g.cues {
            let a = PyDict::new(py);
            a.set_item("ms", c.ms)?;
            a.set_item("type", if c.loop_ { "loop" } else { "cue" })?;
            a.set_item("hotcue", c.hotcue)?;
            a.set_item("name", val(py, &c.name)?)?;
            a.set_item("bars", c.bars)?;
            cues.append(a)?;
        }
        d.set_item("cues", cues)?;
        d.set_item("all_cues", all)?;
        d.set_item("marks", PyList::empty(py))?;
        d.set_item("shift_ms", g.shift_ms)?;
        Ok(d)
    }
}

/// rekordbox.histories's rows: [(name, date, [{artist, title, path, bpm, key, track_no, created}])], created as stored.
#[pyfunction]
fn rekordbox_history_rows<'py>(py: Python<'py>, path: PathBuf) -> PyResult<Bound<'py, PyList>> {
    let hs = py.detach(|| rb::history_rows(&path)).map_err(ni)?;
    let out = PyList::empty(py);
    for (name, date, plays) in &hs {
        out.append((val(py, name)?, val(py, date)?, row_list(py, plays)?))?;
    }
    Ok(out)
}

// ---- stage 10b-1: the write session, backup, undo --------------------------------------------------------------

use library::rbwrite as rw;

fn werr(e: rw::WErr) -> PyErr {
    match e {
        rw::WErr::Unsupported(m) => ni(m),
        rw::WErr::Py(m) => match m.split_once(": ") {
            Some(("SystemExit", r)) => pyo3::exceptions::PySystemExit::new_err(r.to_string()),
            Some(("OSError", r)) => pyo3::exceptions::PyOSError::new_err(r.to_string()),
            Some(("RuntimeError", r)) => pyo3::exceptions::PyRuntimeError::new_err(r.to_string()),
            Some((_, r)) => pyo3::exceptions::PyValueError::new_err(r.to_string()),
            None => pyo3::exceptions::PyValueError::new_err(m),
        },
    }
}

fn to_val(v: &Bound<'_, PyAny>) -> PyResult<rb::Val> {
    if v.is_none() {
        return Ok(rb::Val::Null);
    }
    if let Ok(s) = v.cast::<pyo3::types::PyString>() {
        return Ok(rb::Val::Text(s.to_str()?.to_string()));
    }
    if v.is_exact_instance_of::<pyo3::types::PyInt>() {
        return Ok(rb::Val::Int(v.extract()?));
    }
    Err(PyNotImplementedError::new_err("rbox: a value that isn't text"))
}

/// One write on master.db as pyrekordbox makes it (rekordbox._RsMaster wraps it). `unsendable`: one thread.
#[pyclass(unsendable)]
struct RekordboxSession(Option<rw::Session>);

impl RekordboxSession {
    fn s(&mut self) -> PyResult<&mut rw::Session> {
        self.0.as_mut().ok_or_else(|| pyo3::exceptions::PyRuntimeError::new_err("session closed"))
    }
}

#[pymethods]
impl RekordboxSession {
    /// [(ID, FolderPath, rb_local_deleted, ColorID, Commnt, genre name or None)] in row order.
    fn contents<'py>(&mut self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let out = PyList::empty(py);
        for c in self.s()?.contents().map_err(werr)? {
            out.append((c.id, val(py, &c.path)?, val(py, &c.deleted)?, val(py, &c.color)?, val(py, &c.comment)?, c.genre))?;
        }
        Ok(out)
    }

    /// get_content(ID=id): (FolderPath, OrgFolderPath).
    fn content_paths<'py>(&mut self, py: Python<'py>, id: &str) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyAny>)> {
        let (a, b) = self.s()?.content_paths(id).map_err(werr)?;
        Ok((val(py, &a)?, val(py, &b)?))
    }

    fn add_content(&mut self, path: &str, title: &str, date: &str) -> PyResult<String> {
        self.s()?.add_content(path, title, date).map_err(werr)
    }

    /// (AnalysisDataPath, Length) of a content row.
    fn content_anlz<'py>(&mut self, py: Python<'py>, id: &str) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyAny>)> {
        let (a, l) = self.s()?.content_anlz(id).map_err(werr)?;
        Ok((val(py, &a)?, val(py, &l)?))
    }

    fn set_content(&mut self, id: &str, col: &str, v: &Bound<'_, PyAny>) -> PyResult<()> {
        let v = to_val(v)?;
        self.s()?.set_content(id, col, &v).map_err(werr)
    }

    #[pyo3(signature = (id, genre))]
    fn set_genre(&mut self, id: &str, genre: Option<&str>) -> PyResult<()> {
        self.s()?.set_genre(id, genre).map_err(werr)
    }

    fn genre_first(&mut self, name: &str) -> PyResult<Option<String>> {
        self.s()?.genre_first(name).map_err(werr)
    }

    fn add_genre(&mut self, name: &str) -> PyResult<String> {
        self.s()?.add_genre(name).map_err(werr)
    }

    /// [(ID, Seq, Name, Attribute, ParentID, SmartList)] in row order.
    fn playlists<'py>(&mut self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let out = PyList::empty(py);
        for p in self.s()?.playlists().map_err(werr)? {
            out.append((p.id, p.seq, val(py, &p.name)?, p.attribute, p.parent, val(py, &p.smart)?))?;
        }
        Ok(out)
    }

    #[pyo3(signature = (name, parent, seq, attribute, smart=None))]
    fn create_playlist(&mut self, name: &str, parent: Option<&str>, seq: Option<i64>, attribute: i64,
                       smart: Option<(String, String, Vec<[String; 5]>)>) -> PyResult<String> {
        let sm = smart.map(|(logical, auto, conds)| rw::Smart { logical, auto, conds });
        self.s()?.create_playlist(name, parent, seq, attribute, sm.as_ref()).map_err(werr)
    }

    fn delete_playlist(&mut self, id: &str) -> PyResult<()> {
        self.s()?.delete_playlist(id).map_err(werr)
    }

    #[pyo3(signature = (playlist, content, track_no=None))]
    fn add_to_playlist(&mut self, playlist: &str, content: &str, track_no: Option<i64>) -> PyResult<()> {
        self.s()?.add_to_playlist(playlist, content, track_no).map_err(werr)
    }

    /// rekordbox._grids's entries: [(path, content ID, content UUID, entry)].
    fn grids<'py>(&mut self, py: Python<'py>, ungridded: bool) -> PyResult<Bound<'py, PyList>> {
        let gs = self.s()?.grids(ungridded, norm_path).map_err(werr)?;
        let out = PyList::empty(py);
        for (p, g) in gs {
            let (id, uuid) = (g.content_id.clone(), val(py, &g.content_uuid)?);
            out.append((p, id, uuid, grid_dict(py, g)?))?;
        }
        Ok(out)
    }

    /// get_cue(ContentID=id): [(ID, Kind, InMsec, OutMsec)].
    fn cues(&mut self, content: &str) -> PyResult<Vec<(String, Option<i64>, Option<i64>, Option<i64>)>> {
        Ok(self.s()?.cues(content).map_err(werr)?.into_iter().map(|q| (q.id, q.kind, q.in_ms, q.out_ms)).collect())
    }

    fn set_cue(&mut self, id: &str, col: &str, v: &Bound<'_, PyAny>) -> PyResult<()> {
        let v = to_val(v)?;
        self.s()?.set_cue(id, col, &v).map_err(werr)
    }

    fn delete_cue(&mut self, id: &str) -> PyResult<()> {
        self.s()?.delete_cue(id).map_err(werr)
    }

    /// master.add(DjmdCue.create(**cols)), cols as [(column, value)].
    fn add_cue(&mut self, cols: Vec<(String, Bound<'_, PyAny>)>) -> PyResult<()> {
        let cols = cols.iter().map(|(k, v)| Ok((k.clone(), to_val(v)?))).collect::<PyResult<Vec<_>>>()?;
        self.s()?.add_cue(&cols).map_err(werr)
    }

    fn unused_id(&mut self, table: &str) -> PyResult<String> {
        self.s()?.unused_id_for(table).map_err(werr)
    }

    fn uuid4(&mut self) -> PyResult<String> {
        Ok(self.s()?.uuid4())
    }

    fn commit(&mut self) -> PyResult<()> {
        let s = self.0.take().ok_or_else(|| pyo3::exceptions::PyRuntimeError::new_err("session closed"))?;
        s.commit().map_err(werr)
    }

    /// Roll back and close (dropping an open transaction rolls it back).
    fn close(&mut self) {
        self.0 = None;
    }
}

/// Open master.db for one write: now as (UTC seconds, microseconds), IDs from `seed` or the OS.
#[pyfunction]
#[pyo3(signature = (path, secs, us, seed=None))]
fn rekordbox_session(path: PathBuf, secs: i64, us: i64, seed: Option<u64>) -> PyResult<RekordboxSession> {
    let ids = seed.map(rw::Ids::Seeded).unwrap_or(rw::Ids::Os);
    Ok(RekordboxSession(Some(rw::Session::open(&path, rw::Moment { secs, us }, ids).map_err(werr)?)))
}

/// SmartList.to_xml() for a playlist ID (the gate checks it on its own).
#[pyfunction]
fn rekordbox_smart_xml(id: i64, logical: String, auto: String, conds: Vec<[String; 5]>) -> String {
    rw::smart_xml(id, &rw::Smart { logical, auto, conds })
}

#[pyfunction]
fn rekordbox_backup(path: PathBuf, dir: PathBuf, stamp: &str, keep: usize) -> PyResult<PathBuf> {
    rw::backup(&path, &dir, stamp, keep).map_err(werr)
}

#[pyfunction]
fn rekordbox_backups(path: PathBuf, dir: PathBuf) -> PyResult<Vec<PathBuf>> {
    rw::backups(&path, &dir).map_err(werr)
}

#[pyfunction]
fn rekordbox_mark_written(saved: PathBuf, path: PathBuf) -> PyResult<()> {
    rw::mark_written(&saved, &path).map_err(werr)
}

#[pyfunction]
fn rekordbox_undo(path: PathBuf, dir: PathBuf, force: bool) -> PyResult<PathBuf> {
    rw::undo(&path, &dir, force).map_err(werr)
}

/// rekordbox._anlz_beats: a .DAT's PQTZ beats [(beat, tempo, time)], None when there's no readable one.
#[pyfunction]
fn rekordbox_anlz_beats(path: PathBuf) -> Option<Vec<(u16, u16, u32)>> {
    library::anlz::read_grid(&path)
}

/// rekordbox._anlz_files: [(path, bytes)] a grid write changes (ValueError for a file it can't rebuild).
#[pyfunction]
fn rekordbox_anlz_files<'py>(py: Python<'py>, dat: PathBuf, beats: Vec<(i64, i64, i64)>) -> PyResult<Vec<(PathBuf, Bound<'py, pyo3::types::PyBytes>)>> {
    let out = library::anlz::set_grid(&dat, &beats).map_err(pyo3::exceptions::PyValueError::new_err)?;
    Ok(out.into_iter().map(|(p, b)| (p, pyo3::types::PyBytes::new(py, &b))).collect())
}

#[pyfunction]
fn rekordbox_save_anlz(saved: PathBuf, files: Vec<(PathBuf, Vec<u8>)>) -> PyResult<()> {
    rw::save_anlz(&saved, &files).map_err(werr)
}

#[pyfunction]
fn rekordbox_running_from(windows: bool, code: i64, stdout: &str) -> Option<bool> {
    rw::running_from(windows, code, stdout)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<RekordboxSession>()?;
    for f in [wrap_pyfunction!(rekordbox_session, m)?, wrap_pyfunction!(rekordbox_smart_xml, m)?,
              wrap_pyfunction!(rekordbox_backup, m)?, wrap_pyfunction!(rekordbox_backups, m)?,
              wrap_pyfunction!(rekordbox_mark_written, m)?, wrap_pyfunction!(rekordbox_undo, m)?,
              wrap_pyfunction!(rekordbox_running_from, m)?, wrap_pyfunction!(rekordbox_anlz_beats, m)?,
              wrap_pyfunction!(rekordbox_anlz_files, m)?, wrap_pyfunction!(rekordbox_save_anlz, m)?] {
        m.add_function(f)?;
    }
    m.add_function(wrap_pyfunction!(rekordbox_load, m)?)?;
    m.add_function(wrap_pyfunction!(rekordbox_meta_rows, m)?)?;
    m.add_function(wrap_pyfunction!(rekordbox_grids, m)?)?;
    m.add_function(wrap_pyfunction!(rekordbox_history_rows, m)?)?;
    Ok(())
}
