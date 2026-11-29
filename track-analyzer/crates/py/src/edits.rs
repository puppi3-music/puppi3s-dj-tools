//! The bindings of crates/library's names.rs, keys.rs, edit.rs and mygenres.rs (docs/RUST.md stage 13-6).
//! NotImplementedError means "not done in Rust": Python's code runs.

use crate::glue::{json_to_py, py_to_json, PyCon};
use crate::traktor::err;
use library::traktor::{Error, Result as LResult};
use library::{edit, keys, mygenres, names};
use pyo3::exceptions::PyNotImplementedError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyString};
use store::pyjson::Json;

fn r<T>(py: Python<'_>, x: LResult<T>) -> PyResult<T> {
    x.map_err(|e| err(py, e))
}

fn ni(m: &str) -> PyErr {
    PyNotImplementedError::new_err(m.to_string())
}

#[pyfunction]
fn names_usable(py: Python<'_>, path: &str, dj: Bound<'_, PyDict>) -> PyResult<Vec<(String, String)>> {
    let mut v: [Option<String>; 2] = [None, None];
    for (i, k) in names::FIELDS.iter().enumerate() {
        v[i] = dj_str(&dj, k)?;
    }
    let pairs = [("artist", v[0].as_deref()), ("title", v[1].as_deref())];
    Ok(r(py, names::usable(path, &pairs))?.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

/// dj.get(k) as a truthy str, None for falsy; NotImplemented for anything else.
fn dj_str(dj: &Bound<'_, PyDict>, k: &str) -> PyResult<Option<String>> {
    match dj.get_item(k)? {
        None => Ok(None),
        Some(x) if x.is_none() => Ok(None),
        Some(x) => match x.cast::<PyString>() {
            Ok(s) => Ok(Some(s.to_str()?.to_string()).filter(|s| !s.is_empty())),
            Err(_) if !x.is_truthy()? => Ok(None),
            Err(_) => Err(ni("a name that isn't a str")),
        },
    }
}

/// names.plan on Python's connection; meta: {path: {field: value}}.
#[pyfunction]
fn names_plan(py: Python<'_>, con: Bound<'_, PyAny>, meta: Bound<'_, PyDict>) -> PyResult<Vec<(String, Vec<(String, String)>)>> {
    let mut lookup = |p: &str| -> LResult<Option<[Option<String>; 2]>> {
        let d = match meta.get_item(p).map_err(|e| Error::Raised(Box::new(e)))? {
            None => return Ok(None),
            Some(d) => d,
        };
        if !d.is_truthy().map_err(|e| Error::Raised(Box::new(e)))? {
            return Ok(None);
        }
        let d = d.cast::<PyDict>().map_err(|_| Error::Unsupported("meta that isn't a dict".into()))?;
        let a = dj_str(d, "artist").map_err(|_| Error::Unsupported("artist".into()))?;
        let t = dj_str(d, "title").map_err(|_| Error::Unsupported("title".into()))?;
        Ok(Some([a, t]))
    };
    let out = r(py, names::plan(&mut PyCon(con), &mut lookup))?;
    Ok(out.into_iter().map(|(p, w)| (p, w.into_iter().map(|(k, v)| (k.to_string(), v)).collect())).collect())
}

#[pyfunction]
fn names_stamp_text(py: Python<'_>, text: &str, paths: Vec<String>, nml: &str) -> PyResult<(String, usize, usize)> {
    r(py, names::stamp_text(text, &paths, nml))
}

#[pyfunction]
fn keys_index_of(camelot: Bound<'_, PyAny>) -> PyResult<Option<usize>> {
    if camelot.is_none() {
        return Ok(None);
    }
    let s = camelot.cast::<PyString>().map_err(|_| ni("not a str"))?;
    Ok(keys::index_of(Some(s.to_str()?)))
}

#[pyfunction]
fn keys_relation(est: usize, refk: usize) -> PyResult<&'static str> {
    if est > 23 || refk > 23 {
        return Err(ni("an index outside 0-23"));
    }
    Ok(keys::relation(est, refk))
}

#[pyfunction]
fn keys_compare<'py>(py: Python<'py>, pairs: Vec<(usize, usize)>) -> PyResult<Bound<'py, PyAny>> {
    if pairs.iter().any(|&(a, b)| a > 23 || b > 23) {
        return Err(ni("an index outside 0-23"));
    }
    json_to_py(py, &keys::compare(&pairs))
}

#[pyfunction]
fn keys_report<'py>(py: Python<'py>, con: Bound<'py, PyAny>, show: usize) -> PyResult<Bound<'py, PyAny>> {
    let j = r(py, keys::report(&mut PyCon(con), show))?;
    json_to_py(py, &j)
}

#[pyfunction]
fn keys_report_text(py: Python<'_>, out: Bound<'_, PyAny>) -> PyResult<String> {
    let j = py_to_json(&out).map_err(|_| ni("not JSON"))?;
    r(py, keys::report_text(&j))
}

#[pyfunction]
fn edit_parse<'py>(py: Python<'py>, field: &str, value: &str) -> PyResult<Bound<'py, PyAny>> {
    let j = r(py, edit::parse(field, value))?;
    json_to_py(py, &j)
}

#[pyfunction]
fn edit_find_track(py: Python<'_>, con: Bound<'_, PyAny>, text: &str) -> PyResult<String> {
    r(py, edit::find_track(&mut PyCon(con), text))
}

/// edit's plan: (changes dict, clear list, undo dict); now(): current(path)'s (colour, key, by_hand, held).
#[pyfunction]
fn edit_plan<'py>(py: Python<'py>, changes: Bound<'py, PyAny>, clear: Vec<String>, now: Bound<'py, PyAny>)
                  -> PyResult<(Bound<'py, PyAny>, Vec<String>, Bound<'py, PyAny>)> {
    let mut ch = vec![];
    if !changes.is_none() {
        let d = changes.cast::<PyDict>().map_err(|_| ni("changes that aren't a dict"))?;
        for (k, v) in d.iter() {
            let k = k.cast::<PyString>().map_err(|_| ni("a field that isn't a str"))?.to_str()?.to_string();
            if v.is_none() || v.eq("")? {
                continue;
            }
            ch.push((k, v.str()?.to_str()?.to_string()));
        }
    }
    let raised = |e: PyErr| Error::Raised(Box::new(e));
    let mut get = || -> LResult<edit::Now> {
        let t = now.call0().map_err(raised)?;
        let (colour, key, bh, held): (Option<String>, Option<String>, Bound<'py, PyAny>, Vec<String>) =
            t.extract().map_err(|_| Error::Unsupported("current() values".into()))?;
        let by_hand = match py_to_json(&bh).map_err(|_| Error::Unsupported("by_hand".into()))? {
            Json::Object(v) => v,
            _ => return Err(Error::Unsupported("by_hand".into())),
        };
        Ok(edit::Now { colour, key, by_hand, held })
    };
    let p = r(py, edit::plan(&ch, &clear, &mut get))?;
    Ok((json_to_py(py, &Json::Object(p.changes))?, p.clear, json_to_py(py, &p.undo)?))
}

#[pyfunction]
fn mygenres_playlist_sets(py: Python<'_>, have: Vec<(String, String, Vec<String>)>, ticked: Vec<String>, app_name: &str)
    -> PyResult<Vec<(String, Vec<String>)>> {
    r(py, mygenres::playlist_sets(&have, &ticked, app_name))
}

#[pyfunction]
fn mygenres_genre_sets(py: Python<'_>, field: Vec<(String, Vec<String>)>, genres: Vec<String>, app_name: &str)
    -> PyResult<Vec<(String, Vec<String>)>> {
    r(py, mygenres::genre_sets(&field, &genres, app_name))
}

#[pyfunction]
fn mygenres_tempo_view_loaded(state: &str, app: &str) -> bool {
    mygenres::tempo_view_loaded(state, app)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(names_usable, m)?)?;
    m.add_function(wrap_pyfunction!(names_plan, m)?)?;
    m.add_function(wrap_pyfunction!(names_stamp_text, m)?)?;
    m.add_function(wrap_pyfunction!(keys_index_of, m)?)?;
    m.add_function(wrap_pyfunction!(keys_relation, m)?)?;
    m.add_function(wrap_pyfunction!(keys_compare, m)?)?;
    m.add_function(wrap_pyfunction!(keys_report, m)?)?;
    m.add_function(wrap_pyfunction!(keys_report_text, m)?)?;
    m.add_function(wrap_pyfunction!(edit_parse, m)?)?;
    m.add_function(wrap_pyfunction!(edit_find_track, m)?)?;
    m.add_function(wrap_pyfunction!(edit_plan, m)?)?;
    m.add_function(wrap_pyfunction!(mygenres_playlist_sets, m)?)?;
    m.add_function(wrap_pyfunction!(mygenres_genre_sets, m)?)?;
    m.add_function(wrap_pyfunction!(mygenres_tempo_view_loaded, m)?)?;
    Ok(())
}
