//! The bindings of crates/library's collection.rs (docs/RUST.md stage 13-2): collection.py's scan side. Paths cross
//! as str; NotImplementedError means "not done in Rust": the Python side runs its own code then.

use crate::glue::{json_to_py, py_to_json, value_from_py, value_to_py, PyCon};
use crate::traktor::err;
use library::collection as c;
use pyo3::prelude::*;
use pyo3::types::PyDict;

fn r<T>(py: Python<'_>, x: library::traktor::Result<T>) -> PyResult<T> {
    x.map_err(|e| err(py, e))
}

const WIN: bool = cfg!(windows);
const MAC: bool = cfg!(target_os = "macos");

#[pyfunction]
fn collection_ensure_tracks(py: Python<'_>, con: Bound<'_, PyAny>) -> PyResult<bool> {
    r(py, c::ensure_tracks(&mut PyCon(con)))
}

#[pyfunction]
fn collection_tracks_indexes(py: Python<'_>, con: Bound<'_, PyAny>) -> PyResult<()> {
    r(py, c::tracks_indexes(&mut PyCon(con)))
}

#[pyfunction]
fn collection_nfc(py: Python<'_>, path: &str) -> PyResult<String> {
    r(py, c::nfc(path, MAC, WIN))
}

#[pyfunction]
fn collection_sync_conflict(py: Python<'_>, path: &str) -> PyResult<bool> {
    r(py, c::sync_conflict(path, WIN))
}

#[pyfunction]
fn collection_under(path: &str, folder: &str) -> bool {
    c::under(path, folder, WIN)
}

#[pyfunction]
fn collection_missing_for_good(py: Python<'_>, path: &str, platform: &str) -> PyResult<bool> {
    r(py, c::missing_for_good(path, platform))
}

/// find_audio(roots): (paths, roots not found).
#[pyfunction]
fn collection_find_audio(py: Python<'_>, roots: Vec<String>, exts: Vec<String>) -> PyResult<(Vec<String>, Vec<String>)> {
    r(py, py.detach(|| c::find_audio(&roots, &exts, MAC, WIN)))
}

/// to_row(p, r, err) as a dict in COLUMNS' order.
#[pyfunction]
#[pyo3(signature = (path, result, error, mode, moods, voice))]
fn collection_to_row<'py>(py: Python<'py>, path: &str, result: Option<Bound<'py, PyAny>>, error: Option<&str>, mode: &str,
                          moods: Vec<String>, voice: Vec<String>) -> PyResult<Bound<'py, PyDict>> {
    let j = match result {
        Some(x) if !x.is_none() => Some(py_to_json(&x).map_err(|_| pyo3::exceptions::PyNotImplementedError::new_err("result"))?),
        _ => None,
    };
    let row = r(py, py.detach(|| c::to_row(path, j.as_ref(), error, mode, &moods, &voice, WIN)))?;
    let d = PyDict::new(py);
    for (k, v) in row {
        d.set_item(k, json_to_py(py, &v)?)?;
    }
    Ok(d)
}

/// save_row(con, row): row's KEEP_ON_RESCAN values filled in as Python's save_row does.
#[pyfunction]
fn collection_save_row(py: Python<'_>, con: Bound<'_, PyAny>, row: Bound<'_, PyDict>) -> PyResult<()> {
    let mut v = Vec::new();
    for (k, x) in row.iter() {
        // a value Rust can't take (a numpy float32, a lone surrogate): Python's save_row, as for every other call here
        let ni = |_| pyo3::exceptions::PyNotImplementedError::new_err("a value Rust can't take");
        v.push((k.extract::<String>().map_err(ni)?, value_from_py(&x).map_err(ni)?));
    }
    r(py, c::save_row(&mut PyCon(con), &mut v))?;
    for (k, x) in v {
        if c::KEEP_ON_RESCAN.contains(&k.as_str()) {
            row.set_item(k, value_to_py(py, &x)?)?;
        }
    }
    Ok(())
}

/// store_traktor_info(con, {path: (bpm, camelot)}) without apply_manual.
#[pyfunction]
fn collection_store_traktor_info(py: Python<'_>, con: Bound<'_, PyAny>, info: Bound<'_, PyDict>) -> PyResult<()> {
    let mut v = Vec::new();
    for (k, x) in info.iter() {
        let (b, cam): (Bound<'_, PyAny>, Bound<'_, PyAny>) = x.extract()?;
        v.push((k.extract::<String>()?, value_from_py(&b)?, value_from_py(&cam)?));
    }
    r(py, c::store_traktor_info(&mut PyCon(con), &v))
}

#[pyfunction]
fn collection_drop_decomposed_duplicates(py: Python<'_>, con: Bound<'_, PyAny>) -> PyResult<usize> {
    r(py, c::drop_decomposed_duplicates(&mut PyCon(con)))
}

/// export_csv's file text.
#[pyfunction]
fn collection_export_csv_text(py: Python<'_>, con: Bound<'_, PyAny>) -> PyResult<String> {
    r(py, c::export_csv_text(&mut PyCon(con)))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(collection_ensure_tracks, m)?)?;
    m.add_function(wrap_pyfunction!(collection_tracks_indexes, m)?)?;
    m.add_function(wrap_pyfunction!(collection_nfc, m)?)?;
    m.add_function(wrap_pyfunction!(collection_sync_conflict, m)?)?;
    m.add_function(wrap_pyfunction!(collection_under, m)?)?;
    m.add_function(wrap_pyfunction!(collection_missing_for_good, m)?)?;
    m.add_function(wrap_pyfunction!(collection_find_audio, m)?)?;
    m.add_function(wrap_pyfunction!(collection_to_row, m)?)?;
    m.add_function(wrap_pyfunction!(collection_save_row, m)?)?;
    m.add_function(wrap_pyfunction!(collection_store_traktor_info, m)?)?;
    m.add_function(wrap_pyfunction!(collection_drop_decomposed_duplicates, m)?)?;
    m.add_function(wrap_pyfunction!(collection_export_csv_text, m)?)?;
    Ok(())
}
