//! The bindings of crates/library's colledit.rs (docs/RUST.md stage 13-3): collection.py's holds, hand values,
//! feedback, colour guesses, tag writing, summary, search and mix suggestions. Each takes the connection Python
//! opened; NotImplementedError means "not done in Rust" (raised before anything is written): Python's code runs.

use crate::glue::{json_to_py, py_to_json, value_from_py, value_to_py, PyCon};
use crate::traktor::err;
use library::colledit as e;
use pyo3::exceptions::PyNotImplementedError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use std::collections::HashSet;
use store::{BoxError, Value};

fn r<T>(py: Python<'_>, x: library::traktor::Result<T>) -> PyResult<T> {
    x.map_err(|e| err(py, e))
}

fn ni(what: &str) -> PyErr {
    PyNotImplementedError::new_err(what.to_string())
}

fn pairs(d: &Bound<'_, PyDict>) -> PyResult<Vec<(Value, Value)>> {
    d.iter().map(|(k, v)| Ok((value_from_py(&k).map_err(|_| ni("key"))?, value_from_py(&v).map_err(|_| ni("value"))?))).collect()
}

fn pairs_dict<'py>(py: Python<'py>, v: &[(Value, Value)]) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    for (k, x) in v {
        d.set_item(value_to_py(py, k)?, value_to_py(py, x)?)?;
    }
    Ok(d)
}

fn row_of(d: &Bound<'_, PyDict>) -> PyResult<e::Row> {
    let mut v = Vec::new();
    for (k, x) in d.iter() {
        v.push((k.extract::<String>().map_err(|_| ni("key"))?, value_from_py(&x).map_err(|_| ni("value"))?));
    }
    Ok(e::Row(v))
}

/// `str()` of the Python exception inside a database error.
pub(crate) fn errtext(b: &BoxError) -> String {
    match b.downcast_ref::<PyErr>() {
        Some(e) => Python::attach(|py| e.value(py).str().map(|s| s.to_string()).unwrap_or_default()),
        None => b.to_string(),
    }
}

macro_rules! con_fn {
    ($name:ident, $f:path) => {
        #[pyfunction]
        fn $name(py: Python<'_>, con: Bound<'_, PyAny>) -> PyResult<()> {
            r(py, $f(&mut PyCon(con)))
        }
    };
}

con_fn!(collection_hold_tables, e::hold_tables);
con_fn!(collection_manual_table, e::manual_table);
con_fn!(collection_feedback_table, e::feedback_table);
con_fn!(collection_guess_table, e::guess_table);

#[pyfunction]
fn collection_held<'py>(py: Python<'py>, con: Bound<'py, PyAny>, kind: &str) -> PyResult<Vec<Bound<'py, PyAny>>> {
    r(py, e::held(&mut PyCon(con), kind))?.iter().map(|v| value_to_py(py, v)).collect()
}

#[pyfunction]
fn collection_set_hold(py: Python<'_>, con: Bound<'_, PyAny>, kind: &str, values: Bound<'_, PyDict>, on: bool) -> PyResult<i64> {
    let v = pairs(&values)?;
    r(py, e::set_hold(&mut PyCon(con), kind, &v, on))
}

#[pyfunction]
fn collection_holds_list<'py>(py: Python<'py>, con: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    json_to_py(py, &r(py, e::holds_list(&mut PyCon(con)))?)
}

/// hold_matching's values {path: value} (on: `con` on NATIVE_DB; off: on _hold_db).
#[pyfunction]
fn collection_hold_matching<'py>(py: Python<'py>, con: Bound<'py, PyAny>, kind: &str, text: &str, on: bool) -> PyResult<Bound<'py, PyDict>> {
    let v = r(py, e::hold_matching(&mut PyCon(con), kind, text, on))?;
    pairs_dict(py, &v)
}

#[pyfunction]
fn collection_hold_matching_result<'py>(py: Python<'py>, kind: &str, values: Bound<'py, PyDict>, on: bool) -> PyResult<Bound<'py, PyAny>> {
    let v = pairs(&values)?;
    json_to_py(py, &r(py, e::hold_matching_result(kind, &v, on))?)
}

/// manual(): {path: {field: value}}.
#[pyfunction]
fn collection_manual<'py>(py: Python<'py>, con: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let out = PyDict::new(py);
    for row in r(py, e::manual_rows(&mut PyCon(con)))? {
        let p = value_to_py(py, &row[0])?;
        let d = match out.get_item(&p)? {
            Some(d) => d.cast_into::<PyDict>()?,
            None => {
                let d = PyDict::new(py);
                out.set_item(&p, &d)?;
                d
            }
        };
        d.set_item(value_to_py(py, &row[1])?, value_to_py(py, &row[2])?)?;
    }
    Ok(out)
}

#[pyfunction]
fn collection_apply_manual(py: Python<'_>, con: Bound<'_, PyAny>, native_db: &str) -> PyResult<i64> {
    r(py, e::apply_manual(&mut PyCon(con), native_db))
}

#[pyfunction]
#[pyo3(signature = (con, path, field, value))]
fn collection_set_manual(py: Python<'_>, con: Bound<'_, PyAny>, path: &str, field: &str, value: Option<&str>) -> PyResult<()> {
    r(py, e::set_manual(&mut PyCon(con), path, field, value))
}

/// log_feedback(kind, items) on `con`; data that isn't plain JSON (numpy): Python's.
#[pyfunction]
fn collection_log_feedback(py: Python<'_>, con: Bound<'_, PyAny>, kind: &str, items: Bound<'_, PyAny>) -> PyResult<()> {
    let mut v = Vec::new();
    for it in items.try_iter()? {
        let (p, d): (Bound<'_, PyAny>, Bound<'_, PyAny>) = it?.extract().map_err(|_| ni("item"))?;
        v.push((value_from_py(&p).map_err(|_| ni("path"))?, py_to_json(&d).map_err(|_| ni("data"))?));
    }
    r(py, e::log_feedback(&mut PyCon(con), kind, &v))
}

#[pyfunction]
fn collection_feedback_counts<'py>(py: Python<'py>, con: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let v = r(py, e::feedback_counts(&mut PyCon(con)))?;
    pairs_dict(py, &v)
}

#[pyfunction]
fn collection_add_guesses(py: Python<'_>, con: Bound<'_, PyAny>, guesses: Bound<'_, PyDict>) -> PyResult<()> {
    let v = pairs(&guesses)?;
    r(py, e::add_guesses(&mut PyCon(con), &v))
}

#[pyfunction]
fn collection_unchecked_guesses<'py>(py: Python<'py>, con: Bound<'py, PyAny>, colors: Bound<'py, PyDict>) -> PyResult<Bound<'py, PyDict>> {
    let v = pairs(&colors)?;
    let out = r(py, e::unchecked_guesses(&mut PyCon(con), &v))?;
    pairs_dict(py, &out)
}

#[pyfunction]
fn collection_accept_guesses(py: Python<'_>, con: Bound<'_, PyAny>, paths: Bound<'_, PyList>) -> PyResult<i64> {
    let v = paths.iter().map(|p| value_from_py(&p).map_err(|_| ni("path"))).collect::<PyResult<Vec<_>>>()?;
    r(py, e::accept_guesses(&mut PyCon(con), &v))
}

#[pyfunction]
fn collection_camelot_to_key(py: Python<'_>, code: &str) -> PyResult<Option<String>> {
    r(py, e::camelot_to_key(code))
}

#[pyfunction]
fn collection_camelot_neighbors(py: Python<'_>, code: &str) -> PyResult<Vec<String>> {
    r(py, e::camelot_neighbors(code))
}

/// _wanted(row, fields) with the row's genre held or not.
#[pyfunction]
fn collection_wanted<'py>(py: Python<'py>, row: Bound<'py, PyDict>, fields: Vec<String>, genre_held: bool) -> PyResult<Bound<'py, PyDict>> {
    let w = r(py, e::wanted(&row_of(&row)?, &fields, genre_held))?;
    let d = PyDict::new(py);
    for (k, v) in w {
        d.set_item(k, v)?;
    }
    Ok(d)
}

pub(crate) fn with_ctx<T>(version: &str, log: &Bound<'_, PyAny>, rekey: &Bound<'_, PyAny>, f: impl FnOnce(&mut e::Ctx<'_>) -> T) -> T {
    let mut lg = |m: &str| {
        let _ = log.call1((m,));
    };
    let mut rk = |a: &str, b: &str| {
        let _ = rekey.call1((a, b));
    };
    let mut cx = e::Ctx { version, rekey: &mut rk, errtext: &errtext, log: &mut lg };
    f(&mut cx)
}

/// write_tags(p, row, fields, con): None or the error text.
#[pyfunction]
fn collection_write_tags(py: Python<'_>, con: Bound<'_, PyAny>, path: &str, row: Bound<'_, PyDict>, fields: Vec<String>,
                         genre_held: bool, version: &str, log: Bound<'_, PyAny>, rekey: Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let row = row_of(&row)?;
    let res = with_ctx(version, &log, &rekey, |cx| e::write_tags(&mut PyCon(con), cx, path, &row, &fields, genre_held));
    r(py, res)
}

#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (con, roots, fields, min_score, use_my_genre, dry_run, multi, multi_ratio, max_genres, genre_held, use_mine, version, log, rekey))]
fn collection_tag_from_db<'py>(py: Python<'py>, con: Bound<'py, PyAny>, roots: Option<Vec<String>>, fields: Vec<String>, min_score: f64,
                               use_my_genre: bool, dry_run: bool, multi: bool, multi_ratio: f64, max_genres: usize,
                               genre_held: HashSet<String>, use_mine: bool, version: &str, log: Bound<'py, PyAny>,
                               rekey: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let o = e::TagOpts { roots: roots.as_deref(), fields: &fields, min_score, use_my_genre, dry_run, multi, multi_ratio,
                         max_genres, genre_held: &genre_held, use_mine };
    let res = with_ctx(version, &log, &rekey, |cx| e::tag_from_db(&mut PyCon(con), cx, &o));
    json_to_py(py, &r(py, res)?)
}

#[pyfunction]
fn collection_untag<'py>(py: Python<'py>, con: Bound<'py, PyAny>, roots: Option<Vec<String>>, dry_run: bool, version: &str,
                         log: Bound<'py, PyAny>, rekey: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let res = with_ctx(version, &log, &rekey, |cx| e::untag(&mut PyCon(con), cx, roots.as_deref(), dry_run));
    json_to_py(py, &r(py, res)?)
}

#[pyfunction]
fn collection_summary<'py>(py: Python<'py>, con: Bound<'py, PyAny>, color_names: Vec<String>) -> PyResult<Bound<'py, PyAny>> {
    json_to_py(py, &r(py, e::summary(&mut PyCon(con), &color_names))?)
}

fn opt_str(v: Option<Bound<'_, PyAny>>) -> PyResult<Option<String>> {
    match v {
        None => Ok(None),
        Some(x) if x.is_none() => Ok(None),
        Some(x) => x.extract::<String>().map(Some).map_err(|_| ni("a filter that isn't str")),
    }
}

fn opt_num(v: Option<Bound<'_, PyAny>>) -> PyResult<Option<Value>> {
    match v {
        None => Ok(None),
        Some(x) if x.is_none() => Ok(None),
        Some(x) => match value_from_py(&x) {
            Ok(v @ (Value::Int(_) | Value::Real(_))) => Ok(Some(v)),
            _ => Err(ni("a BPM that isn't a number")),
        },
    }
}

#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (con, color_names, genre, bpm_min, bpm_max, camelot, harmonic, text, track_type, limit, order, color, exact_genre))]
fn collection_search<'py>(py: Python<'py>, con: Bound<'py, PyAny>, color_names: Vec<String>, genre: Option<Bound<'py, PyAny>>,
                          bpm_min: Option<Bound<'py, PyAny>>, bpm_max: Option<Bound<'py, PyAny>>, camelot: Option<Bound<'py, PyAny>>,
                          harmonic: Bound<'py, PyAny>, text: Option<Bound<'py, PyAny>>, track_type: Option<Bound<'py, PyAny>>,
                          limit: Bound<'py, PyAny>, order: Bound<'py, PyAny>, color: Option<Bound<'py, PyAny>>,
                          exact_genre: Option<Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyAny>> {
    let s = e::Search {
        genre: opt_str(genre)?, bpm_min: opt_num(bpm_min)?, bpm_max: opt_num(bpm_max)?, camelot: opt_str(camelot)?,
        harmonic: harmonic.is_truthy()?, text: opt_str(text)?, track_type: opt_str(track_type)?,
        limit: value_from_py(&limit).map_err(|_| ni("limit"))?,
        order: order.extract::<String>().unwrap_or_default(), color: opt_str(color)?, exact_genre: opt_str(exact_genre)?,
    };
    json_to_py(py, &r(py, e::search(&mut PyCon(con), &s, &color_names))?)
}

#[pyfunction]
fn collection_mix_suggestions<'py>(py: Python<'py>, con: Bound<'py, PyAny>, query: &str, pct: Bound<'py, PyAny>, same_genre: bool,
                                   limit: i64, color_names: Vec<String>) -> PyResult<Bound<'py, PyAny>> {
    let pct = match value_from_py(&pct) {
        Ok(Value::Int(i)) => i as f64,
        Ok(Value::Real(f)) => f,
        _ => return Err(ni("a tolerance that isn't a number")),
    };
    json_to_py(py, &r(py, e::mix_suggestions(&mut PyCon(con), query, pct, same_genre, limit, &color_names))?)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(collection_hold_tables, m)?)?;
    m.add_function(wrap_pyfunction!(collection_manual_table, m)?)?;
    m.add_function(wrap_pyfunction!(collection_feedback_table, m)?)?;
    m.add_function(wrap_pyfunction!(collection_guess_table, m)?)?;
    m.add_function(wrap_pyfunction!(collection_held, m)?)?;
    m.add_function(wrap_pyfunction!(collection_set_hold, m)?)?;
    m.add_function(wrap_pyfunction!(collection_holds_list, m)?)?;
    m.add_function(wrap_pyfunction!(collection_hold_matching, m)?)?;
    m.add_function(wrap_pyfunction!(collection_hold_matching_result, m)?)?;
    m.add_function(wrap_pyfunction!(collection_manual, m)?)?;
    m.add_function(wrap_pyfunction!(collection_apply_manual, m)?)?;
    m.add_function(wrap_pyfunction!(collection_set_manual, m)?)?;
    m.add_function(wrap_pyfunction!(collection_log_feedback, m)?)?;
    m.add_function(wrap_pyfunction!(collection_feedback_counts, m)?)?;
    m.add_function(wrap_pyfunction!(collection_add_guesses, m)?)?;
    m.add_function(wrap_pyfunction!(collection_unchecked_guesses, m)?)?;
    m.add_function(wrap_pyfunction!(collection_accept_guesses, m)?)?;
    m.add_function(wrap_pyfunction!(collection_camelot_to_key, m)?)?;
    m.add_function(wrap_pyfunction!(collection_camelot_neighbors, m)?)?;
    m.add_function(wrap_pyfunction!(collection_wanted, m)?)?;
    m.add_function(wrap_pyfunction!(collection_write_tags, m)?)?;
    m.add_function(wrap_pyfunction!(collection_tag_from_db, m)?)?;
    m.add_function(wrap_pyfunction!(collection_untag, m)?)?;
    m.add_function(wrap_pyfunction!(collection_summary, m)?)?;
    m.add_function(wrap_pyfunction!(collection_search, m)?)?;
    m.add_function(wrap_pyfunction!(collection_mix_suggestions, m)?)?;
    Ok(())
}
