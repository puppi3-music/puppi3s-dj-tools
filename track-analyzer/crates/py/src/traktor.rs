//! The bindings of crates/library's Traktor part (docs/RUST.md stage 9): traktor.py's NML text helpers and reads.
//! Positions cross as Python's character indices. NotImplementedError means "not done in Rust": the Python side
//! runs its own code then.

use library::traktor::{self as tk, Error, Val};
use library::write as wr;
use pyo3::exceptions::{PyAttributeError, PyNotImplementedError, PyOverflowError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList};
use std::path::PathBuf;

pub(crate) fn err(py: Python<'_>, e: Error) -> PyErr {
    match e {
        Error::Io(e) => e.into(),
        // the real UnicodeDecodeError, from Python's own decoder
        Error::Decode(b, _) => match PyBytes::new(py, &b).call_method1("decode", ("utf-8",)) {
            Err(e) => e,
            Ok(_) => PyValueError::new_err("invalid UTF-8"),
        },
        Error::Py(m) => match m.split_once(": ") {
            Some(("AttributeError", r)) => PyAttributeError::new_err(r.to_string()),
            Some(("OverflowError", r)) => PyOverflowError::new_err(r.to_string()),
            Some(("SystemExit", r)) => pyo3::exceptions::PySystemExit::new_err(r.to_string()),
            Some((_, r)) => PyValueError::new_err(r.to_string()),
            None => PyValueError::new_err(m),
        },
        Error::Xml(m) => match py.import("xml.etree.ElementTree").and_then(|et| et.getattr("ParseError")) {
            Ok(cls) => PyErr::from_value(cls.call1((m,)).unwrap_or_else(|e| e.into_value(py).into_bound(py).into_any())),
            Err(e) => e,
        },
        Error::Unsupported(m) => PyNotImplementedError::new_err(m),
        Error::Raised(b) => match b.downcast::<PyErr>() {
            Ok(e) => *e,
            Err(b) => PyValueError::new_err(b.to_string()),
        },
    }
}

fn attrs_dict<'py>(py: Python<'py>, a: &tk::Attrs) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    for (k, v) in a {
        d.set_item(k, v)?;
    }
    Ok(d)
}

fn dict_attrs(d: &Bound<'_, PyDict>) -> PyResult<tk::Attrs> {
    d.iter().map(|(k, v)| Ok((k.extract::<String>()?, v.extract::<String>()?))).collect()
}

/// `attrs(tag_text)`.
#[pyfunction]
fn traktor_attrs<'py>(py: Python<'py>, tag: &str) -> PyResult<Bound<'py, PyDict>> {
    attrs_dict(py, &tk::attrs(tag))
}

/// `esc(s)`.
#[pyfunction]
fn traktor_esc(s: &str) -> String {
    tk::esc(s)
}

/// `location_paths(loc)`.
#[pyfunction]
fn traktor_location_paths(loc: &Bound<'_, PyDict>) -> PyResult<Vec<String>> {
    Ok(tk::location_paths(&dict_attrs(loc)?))
}

/// `set_attr(tag, name, value)`.
#[pyfunction]
fn traktor_set_attr(py: Python<'_>, tag: &str, name: &str, value: &str) -> PyResult<String> {
    tk::set_attr(tag, name, value).map_err(|e| err(py, e))
}

/// `query_term(genre)`.
#[pyfunction]
fn traktor_query_term(genre: &str) -> String {
    tk::query_term(genre)
}

/// `smartlist_query(genre, all_genres)`.
#[pyfunction]
fn traktor_smartlist_query(genre: &str, all: Vec<String>) -> String {
    tk::smartlist_query(genre, &all)
}

/// `smartlist_folder(genres, folder)`; `rules` = analysis.dj_rules()'s names.
#[pyfunction]
fn traktor_smartlist_folder(genres: Vec<String>, rules: Vec<String>, folder: &str) -> String {
    tk::smartlist_folder(&genres, &rules, folder)
}

/// `_node_span(text, start)`, in character indices.
#[pyfunction]
fn traktor_node_span(py: Python<'_>, text: &str, start: usize) -> PyResult<usize> {
    let b = library::py::byte_at(text, start);
    let end = tk::node_span(text, b).map_err(|e| err(py, e))?;
    Ok(start + library::py::char_at(&text[b..], end - b))
}

/// `remove_root_folder(text, folder)`.
#[pyfunction]
fn traktor_remove_root_folder(py: Python<'_>, text: &str, folder: &str) -> PyResult<(String, Option<String>)> {
    tk::remove_root_folder(text, folder).map_err(|e| err(py, e))
}

/// `swap_root_folder(text, folder, node)`.
#[pyfunction]
fn traktor_swap_root_folder(py: Python<'_>, text: &str, folder: &str, node: &str) -> PyResult<(String, Option<String>)> {
    tk::swap_root_folder(text, folder, node).map_err(|e| err(py, e))
}

/// `insert_root_node(text, node)`.
#[pyfunction]
fn traktor_insert_root_node(py: Python<'_>, text: &str, node: &str) -> PyResult<String> {
    tk::insert_root_node(text, node).map_err(|e| err(py, e))
}

/// `install_smartlists(text, genres, folder)`; `rules` = analysis.dj_rules()'s names.
#[pyfunction]
fn traktor_install_smartlists(py: Python<'_>, text: &str, genres: Vec<String>, rules: Vec<String>, folder: &str)
                              -> PyResult<(String, bool)> {
    tk::install_smartlists(text, &genres, &rules, folder).map_err(|e| err(py, e))
}

/// `entry_stamp(entry)`.
#[pyfunction]
fn traktor_entry_stamp(entry: &str) -> Option<String> {
    tk::entry_stamp(entry)
}

/// `set_entry_stamp(entry, stamp)`.
#[pyfunction]
#[pyo3(signature = (entry, stamp))]
fn traktor_set_entry_stamp(py: Python<'_>, entry: &str, stamp: Option<&str>) -> PyResult<String> {
    tk::set_entry_stamp(entry, stamp).map_err(|e| err(py, e))
}

/// `file_stamp(path)`.
#[pyfunction]
fn traktor_file_stamp(path: &str) -> Option<String> {
    tk::file_stamp(path)
}

/// `collection_tracks`' files (unsorted) and missing count, for the collection at `path`.
#[pyfunction]
fn traktor_collection_tracks(py: Python<'_>, path: PathBuf, exts: Vec<String>) -> PyResult<(Vec<String>, usize)> {
    py.detach(|| tk::collection_tracks(&path, &exts)).map_err(|e| err(py, e))
}

/// `track_info()` of the collection at `path`.
#[pyfunction]
fn traktor_track_info<'py>(py: Python<'py>, path: PathBuf) -> PyResult<Bound<'py, PyDict>> {
    let rows = py.detach(|| tk::track_info(&path)).map_err(|e| err(py, e))?;
    let d = PyDict::new(py);
    for (p, v) in rows {
        d.set_item(p, v)?;
    }
    Ok(d)
}

/// `read_track(target)` in the collection at `path`.
#[pyfunction]
fn traktor_read_track<'py>(py: Python<'py>, target: &str, path: PathBuf) -> PyResult<Option<Bound<'py, PyDict>>> {
    let Some(t) = tk::read_track(target, &path).map_err(|e| err(py, e))? else { return Ok(None) };
    let d = PyDict::new(py);
    d.set_item("colour", t.colour)?;
    d.set_item("camelot", t.camelot)?;
    d.set_item("genre", t.genre)?;
    d.set_item("comment", t.comment)?;
    Ok(Some(d))
}

/// `track_meta()` of the collection at `path`: each path's dict (one dict object shared, as Python's).
#[pyfunction]
fn traktor_track_meta<'py>(py: Python<'py>, path: PathBuf) -> PyResult<Bound<'py, PyDict>> {
    let rows = py.detach(|| tk::track_meta(&path)).map_err(|e| err(py, e))?;
    let d = PyDict::new(py);
    for (p, m) in rows {
        let md = PyDict::new(py);
        for (k, v) in m {
            match v {
                Val::Str(s) => md.set_item(k, s)?,
                Val::Float(f) => md.set_item(k, f)?,
                Val::Int(i) => md.set_item(k, i)?,
            }
        }
        d.set_item(p, md)?;
    }
    Ok(d)
}

/// `playlists()` of the collection at `path`.
#[pyfunction]
fn traktor_playlists<'py>(py: Python<'py>, path: PathBuf, exts: Vec<String>) -> PyResult<Bound<'py, PyList>> {
    let rows = py.detach(|| tk::playlists(&path, &exts)).map_err(|e| err(py, e))?;
    let out = PyList::empty(py);
    for p in rows {
        let d = PyDict::new(py);
        d.set_item("path", p.path)?;
        d.set_item("name", p.name)?;
        d.set_item("files", p.files)?;
        out.append(d)?;
    }
    Ok(out)
}

/// `genre_field()` of the collection at `path`.
#[pyfunction]
fn traktor_genre_field<'py>(py: Python<'py>, path: PathBuf, exts: Vec<String>) -> PyResult<Bound<'py, PyDict>> {
    let (genres, multi) = py.detach(|| tk::genre_field(&path, &exts)).map_err(|e| err(py, e))?;
    let g = PyDict::new(py);
    for (k, v) in genres {
        g.set_item(k, v)?;
    }
    let d = PyDict::new(py);
    d.set_item("genres", g)?;
    d.set_item("multi", multi)?;
    Ok(d)
}

/// `collection_version(path)`.
#[pyfunction]
fn traktor_collection_version<'py>(py: Python<'py>, path: PathBuf) -> PyResult<Bound<'py, PyDict>> {
    let v = tk::collection_version(&path);
    let d = PyDict::new(py);
    d.set_item("traktor", v.traktor)?;
    d.set_item("format", v.format)?;
    d.set_item("untested", v.untested)?;
    d.set_item("tested_traktor", tk::TESTED_TRAKTOR.iter().map(|x| x.to_string()).collect::<Vec<_>>().join("."))?;
    d.set_item("tested_formats", tk::TESTED_FORMATS.to_vec())?;
    Ok(d)
}

type Pass = (Option<String>, usize, usize, usize, Vec<String>, Vec<String>);

fn pass_out(p: library::write::Pass) -> Pass {
    (p.text, p.changed, p.skipped, p.done, p.examples, p.paths)
}

/// `_set_info_attr(entry, name, value)`.
#[pyfunction]
fn traktor_set_info_attr(py: Python<'_>, entry: &str, name: &str, value: &str) -> PyResult<(String, Option<String>)> {
    wr::set_info_attr(entry, name, value).map_err(|e| err(py, e))
}

/// `set_colors`'s pass: (new text or None without a COLLECTION, changed, skipped, done, examples, changed paths).
#[pyfunction]
fn traktor_set_colors_pass(py: Python<'_>, text: &str, changes: Vec<(String, Option<i64>, i64)>, names: Vec<String>) -> PyResult<Pass> {
    wr::set_colors(text, &changes, &names).map(pass_out).map_err(|e| err(py, e))
}

/// `set_genres`'s pass.
#[pyfunction]
fn traktor_set_genres_pass(py: Python<'_>, text: &str, changes: Vec<(String, Option<String>, String)>) -> PyResult<Pass> {
    wr::set_genres(text, &changes).map(pass_out).map_err(|e| err(py, e))
}

/// `_save`'s XML check (ParseError's message: the caller re-parses with ET for expat's own).
#[pyfunction]
fn traktor_check_xml(py: Python<'_>, text: &str) -> PyResult<()> {
    wr::check_xml(text).map_err(|e| err(py, e))
}

/// `_save`'s write: the backup's path.
#[pyfunction]
fn traktor_save(py: Python<'_>, path: PathBuf, text: &str, prefix: &str) -> PyResult<PathBuf> {
    py.detach(|| wr::save(&path, text, prefix)).map_err(|e| err(py, e))
}

/// `undo`'s restore: the backup restored from.
#[pyfunction]
fn traktor_undo(py: Python<'_>, path: PathBuf, force: bool, prefix: &str) -> PyResult<PathBuf> {
    py.detach(|| wr::undo(&path, force, prefix)).map_err(|e| err(py, e))
}

/// `set_setting(collection, name, value, backup_tag)`.
#[pyfunction]
fn traktor_set_setting(py: Python<'_>, collection: PathBuf, name: &str, value: &str, backup_tag: &str) -> PyResult<Option<String>> {
    wr::set_setting(&collection, name, value, backup_tag).map_err(|e| err(py, e))
}

/// `running_state()`'s decision from the process list's exit code and output.
#[pyfunction]
fn traktor_running_from(windows: bool, code: i64, stdout: &str) -> Option<bool> {
    wr::running_from(windows, code, stdout)
}

/// `unicodedata.normalize("NFC", s)` (the check compares it with Python's on every string it sees).
#[pyfunction]
fn traktor_nfc(s: &str) -> String {
    library::text::nfc(s)
}

/// `with_hype(comment, hype)`.
#[pyfunction]
#[pyo3(signature = (comment, hype))]
fn traktor_with_hype(comment: Option<&str>, hype: Option<i64>) -> String {
    library::text::with_hype(comment, hype)
}

/// `bool(HYPE_RE.search(s))`.
#[pyfunction]
fn traktor_has_hype(s: &str) -> bool {
    library::text::hype_at(s).is_some()
}

/// `_set_or_drop_info(entry, name, value)`.
#[pyfunction]
fn traktor_set_or_drop_info(py: Python<'_>, entry: &str, name: &str, value: &str) -> PyResult<String> {
    wr::set_or_drop_info(entry, name, value).map_err(|e| err(py, e))
}

/// `file_tags(path)` (None: unreadable).
#[pyfunction]
fn traktor_file_tags<'py>(py: Python<'py>, path: &str) -> PyResult<Option<Bound<'py, PyDict>>> {
    let Some(v) = py.detach(|| wr::file_tags(path)) else { return Ok(None) };
    let d = PyDict::new(py);
    for (k, x) in v {
        d.set_item(k, x)?;
    }
    Ok(Some(d))
}

/// `file_genre(path)`.
#[pyfunction]
fn traktor_file_genre(py: Python<'_>, path: &str) -> Option<String> {
    py.detach(|| wr::file_genre(path))
}

/// `tags_match(entry, path)`.
#[pyfunction]
fn traktor_tags_match(py: Python<'_>, entry: &str, path: &str) -> bool {
    py.detach(|| wr::tags_match(entry, path))
}

/// `stamp_if_unchanged(entry, paths)`.
#[pyfunction]
fn traktor_stamp_if_unchanged(py: Python<'_>, entry: &str, paths: Vec<String>) -> PyResult<(String, &'static str)> {
    py.detach(|| wr::stamp_if_unchanged(entry, &paths)).map_err(|e| err(py, e))
}

/// `write_hype`'s pass: (text or None, (comment_updated, already_up_to_date, kept_your_text, moved_out_of_comment2,
/// restamped, skipped_file_tags_changed), examples, skipped names).
#[pyfunction]
fn traktor_write_hype_pass(py: Python<'_>, text: &str, hype: std::collections::HashMap<String, i64>, remove: bool,
                           comment2_only: bool) -> PyResult<(Option<String>, [usize; 6], Vec<String>, Vec<String>)> {
    let p = py.detach(|| wr::write_hype(text, &hype, remove, comment2_only)).map_err(|e| err(py, e))?;
    Ok((p.text, p.counts, p.examples, p.skipped))
}

type SyncOut = (Option<String>, [usize; 10], Vec<&'static str>, Vec<String>, Vec<String>, Vec<(String, i64)>, Vec<(String, i64)>);

/// `sync`'s pass: (text or None, counts, held keys in order, examples, genres seen, traktor colours, guessed).
#[pyfunction]
#[pyo3(signature = (text, scanned, analysed, predicted, genre_held, colour_held, update_genres, colors, overwrite_colors, names))]
#[allow(clippy::too_many_arguments)]
fn traktor_sync_pass(py: Python<'_>, text: &str, scanned: std::collections::HashSet<String>,
                     analysed: Option<std::collections::HashMap<String, String>>,
                     predicted: std::collections::HashMap<String, i64>, genre_held: std::collections::HashSet<String>,
                     colour_held: std::collections::HashSet<String>, update_genres: bool, colors: bool,
                     overwrite_colors: bool, names: Vec<String>) -> PyResult<SyncOut> {
    let a = wr::SyncIn { scanned, analysed, predicted, genre_held, colour_held, update_genres, colors, overwrite_colors, names };
    let p = py.detach(|| wr::sync(text, &a)).map_err(|e| err(py, e))?;
    Ok((p.text, p.counts, p.held_order, p.examples, p.genres_seen, p.traktor_colors, p.guessed))
}

/// `set_track`'s pass: (text or None, entries found, changed fields, note keys in order).
#[pyfunction]
#[pyo3(signature = (text, path, colour, key, genre, hype, tag_writing))]
#[allow(clippy::too_many_arguments)]
fn traktor_set_track_pass(py: Python<'_>, text: &str, path: String, colour: Option<i64>, key: Option<(String, String)>,
                          genre: Option<String>, hype: Option<i64>, tag_writing: bool)
                          -> PyResult<(Option<String>, usize, Vec<&'static str>, Vec<&'static str>)> {
    let a = wr::TrackIn { path, colour, key, genre, hype, tag_writing };
    let p = py.detach(|| wr::set_track(text, &a)).map_err(|e| err(py, e))?;
    Ok((p.text, p.found, p.changed_fields, p.notes))
}

// ---- cues.py / gridfix.py (stage 9b-2) ----

type PlanIn = (Vec<(String, String, f64, f64, Option<i64>, bool, Option<String>)>, Vec<(i64, f64, f64)>,
               Vec<(i64, String, f64, Option<String>)>, bool);

fn plan_in(p: PlanIn) -> library::cues::Plan {
    use library::cues::*;
    Plan {
        add: p.0.into_iter().map(|(name, kind, ms, len_ms, slot, hand, source)| Add { name, kind, ms, len_ms, slot, hand, source }).collect(),
        moves: p.1.into_iter().map(|(hotcue, from_ms, to_ms)| Move { hotcue, from_ms, to_ms }).collect(),
        remove: p.2.into_iter().map(|(hotcue, kind, ms, name)| Remove { hotcue, kind, ms, name }).collect(),
        renumber: p.3,
    }
}

type ResolveOut = (Vec<usize>, Vec<(usize, i64)>, Vec<(i64, f64, i64)>, Vec<String>, Vec<usize>);

/// cues.py `resolve`: (move indexes, [(add index, slot)], [(hotcue, ms, to)], skipped, remove indexes).
#[pyfunction]
fn traktor_cues_resolve(py: Python<'_>, every: Vec<(f64, Option<String>, i64)>, plan: PlanIn, bpm: f64) -> PyResult<ResolveOut> {
    let every: Vec<_> = every.into_iter().map(|(ms, kind, hotcue)| library::cues::Cue { ms, kind, hotcue }).collect();
    let r = library::cues::resolve(&every, &plan_in(plan), bpm).map_err(|e| err(py, e))?;
    Ok((r.moves, r.adds, r.renum, r.skipped, r.removes))
}

/// cues.py `apply`'s pass: (text or None, (tracks, added, moved, renumbered, deleted), skipped, examples, done).
#[pyfunction]
fn traktor_cues_write_pass(py: Python<'_>, text: &str, todo: std::collections::HashMap<String, (String, PlanIn, Option<f64>, bool)>)
                           -> PyResult<(Option<String>, [usize; 5], Vec<String>, Vec<String>, Vec<String>)> {
    let todo = todo.into_iter()
        .map(|(k, (grid, plan, bpm, restore))| (k, library::cues::Todo { grid, plan: plan_in(plan), bpm, restore }))
        .collect();
    let p = py.detach(|| library::cues::cues_write(text, &todo)).map_err(|e| err(py, e))?;
    Ok((p.text, p.counts, p.skipped, p.examples, p.done))
}

/// gridfix.py `apply`'s pass: (text or None, (tracks, cues_moved), skipped, examples, [(path, bpm, new grid)]).
#[pyfunction]
fn traktor_grid_write_pass(py: Python<'_>, text: &str, todo: std::collections::HashMap<String, (f64, f64, f64)>)
                           -> PyResult<(Option<String>, [usize; 2], Vec<String>, Vec<String>, Vec<(String, f64, f64)>)> {
    let p = py.detach(|| library::cues::grid_write(text, &todo)).map_err(|e| err(py, e))?;
    Ok((p.text, p.counts, p.skipped, p.examples, p.done))
}

type TracksScan = (Vec<String>, Vec<(String, String, Option<i128>)>, Vec<(String, String)>);

/// `sync_tracks`'s scan: (present NFC paths, missing (LOCATION tag, FILE, size), vols in setdefault order).
#[pyfunction]
fn traktor_tracks_scan(py: Python<'_>, text: &str) -> PyResult<TracksScan> {
    let s = py.detach(|| library::tracks::scan(text)).map_err(|e| err(py, e))?;
    Ok((s.present, s.missing, s.vols))
}

/// `sync_tracks`'s edit: (text, paths left for Traktor in order, entries added). adds: (path, title, artist, size).
#[pyfunction]
fn traktor_tracks_edit(py: Python<'_>, text: &str, moves: Vec<(String, String)>,
                       adds: Vec<(String, Option<String>, Option<String>, Option<i128>)>, vols: Vec<(String, String)>)
    -> PyResult<(String, Vec<String>, usize)> {
    let adds: Vec<library::tracks::Add> = adds.into_iter()
        .map(|(path, title, artist, size)| library::tracks::Add { path, title, artist, size }).collect();
    let e = py.detach(|| library::tracks::edit(text, &moves, &adds, &vols)).map_err(|e| err(py, e))?;
    Ok((e.text, e.no_volume, e.added))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(traktor_attrs, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_esc, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_location_paths, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_set_attr, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_query_term, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_smartlist_query, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_smartlist_folder, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_node_span, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_remove_root_folder, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_swap_root_folder, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_insert_root_node, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_install_smartlists, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_entry_stamp, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_set_entry_stamp, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_file_stamp, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_collection_tracks, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_track_info, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_read_track, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_track_meta, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_playlists, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_genre_field, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_collection_version, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_set_info_attr, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_set_colors_pass, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_set_genres_pass, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_check_xml, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_save, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_undo, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_set_setting, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_running_from, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_nfc, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_with_hype, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_has_hype, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_set_or_drop_info, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_file_tags, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_file_genre, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_tags_match, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_stamp_if_unchanged, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_write_hype_pass, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_sync_pass, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_tracks_scan, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_tracks_edit, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_set_track_pass, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_cues_resolve, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_cues_write_pass, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_grid_write_pass, m)?)?;
    Ok(())
}
