//! The bindings of crates/library's find.rs (docs/RUST.md stage 13-1): where the DJ app's library is, and the
//! choices in data/settings.json (crates/store settings.rs). Paths cross as str; the Python side makes the Paths.
//! NotImplementedError means "not done in Rust": the Python side runs its own code then.

use crate::glue::{json_to_py, py_to_json};
use crate::traktor::err;
use library::find as f;
use pyo3::exceptions::PyNotImplementedError;
use pyo3::prelude::*;
use std::path::Path;

fn r<T>(py: Python<'_>, x: library::traktor::Result<T>) -> PyResult<T> {
    x.map_err(|e| err(py, e))
}

fn set_err(e: store::settings::Error) -> PyErr {
    match e {
        store::settings::Error::Unrepresentable => PyNotImplementedError::new_err("settings.json: Python's json"),
        store::settings::Error::Io(e) => e.into(),
    }
}

/// analysis.app_setting(key, default)
#[pyfunction]
fn settings_get<'py>(py: Python<'py>, file: &str, key: &str, default: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    match store::settings::get(Path::new(file), key).map_err(set_err)? {
        Some(v) => json_to_py(py, &v),
        None => Ok(default),
    }
}

/// analysis.save_app_setting(key, value)
#[pyfunction]
fn settings_save(file: &str, key: &str, value: Bound<'_, PyAny>) -> PyResult<()> {
    let v = if value.is_none() { None } else { Some(py_to_json(&value)?) };
    store::settings::save(Path::new(file), key, v).map_err(set_err)
}

#[pyfunction]
fn library_app(py: Python<'_>, file: &str) -> PyResult<String> {
    r(py, f::app(Path::new(file)))
}

#[pyfunction]
fn library_choose_app(py: Python<'_>, file: &str, name: &str) -> PyResult<String> {
    r(py, f::choose_app(Path::new(file), name))
}

#[pyfunction]
fn traktor_documents_dirs(py: Python<'_>) -> PyResult<Vec<String>> {
    r(py, f::documents_dirs())
}

#[pyfunction]
fn traktor_traktor_glob(py: Python<'_>, rest: &str) -> PyResult<Vec<String>> {
    if !matches!(rest, "collection.nml" | "Recordings" | "*.tsi") {
        return Err(PyNotImplementedError::new_err("only the three patterns traktor.py uses"));
    }
    r(py, f::traktor_glob(rest))
}

#[pyfunction]
fn traktor_auto_collection(py: Python<'_>) -> PyResult<Option<String>> {
    r(py, f::auto_collection())
}

#[pyfunction]
fn traktor_chosen_collection(py: Python<'_>, file: &str) -> PyResult<Option<String>> {
    r(py, f::chosen_collection(Path::new(file)))
}

#[pyfunction]
fn traktor_check_collection(py: Python<'_>, path: &str) -> PyResult<String> {
    r(py, f::check_collection(path))
}

#[pyfunction]
#[pyo3(signature = (file, path=None))]
fn traktor_choose_collection(py: Python<'_>, file: &str, path: Option<&str>) -> PyResult<Option<String>> {
    r(py, f::choose_collection(Path::new(file), path))
}

#[pyfunction]
#[pyo3(signature = (file, nml=None))]
fn traktor_find_collection(py: Python<'_>, file: &str, nml: Option<&str>) -> PyResult<String> {
    r(py, f::find_collection(Path::new(file), nml))
}

#[pyfunction]
fn traktor_newer_collection(py: Python<'_>, file: &str) -> PyResult<Option<String>> {
    r(py, f::newer_collection(Path::new(file)))
}

#[pyfunction]
fn traktor_mac_path(py: Python<'_>, value: &str) -> PyResult<Option<String>> {
    r(py, f::mac_path(value))
}

#[pyfunction]
#[pyo3(signature = (file, nml, names))]
fn traktor_recording_dirs(py: Python<'_>, file: &str, nml: Option<&str>, names: Vec<String>) -> PyResult<Vec<String>> {
    r(py, f::recording_dirs(Path::new(file), nml, &names))
}

#[pyfunction]
fn rekordbox_default_dirs(py: Python<'_>) -> PyResult<Vec<String>> {
    r(py, f::default_dirs())
}

#[pyfunction]
fn rekordbox_auto_database(py: Python<'_>) -> PyResult<Option<String>> {
    r(py, f::auto_database())
}

#[pyfunction]
fn rekordbox_chosen_database(py: Python<'_>, file: &str) -> PyResult<Option<String>> {
    r(py, f::chosen_database(Path::new(file)))
}

#[pyfunction]
fn rekordbox_check_database(py: Python<'_>, path: &str) -> PyResult<String> {
    r(py, f::check_database(path))
}

#[pyfunction]
#[pyo3(signature = (file, path=None))]
fn rekordbox_choose_database(py: Python<'_>, file: &str, path: Option<&str>) -> PyResult<Option<String>> {
    r(py, f::choose_database(Path::new(file), path))
}

#[pyfunction]
#[pyo3(signature = (file, db=None))]
fn rekordbox_find_collection(py: Python<'_>, file: &str, db: Option<&str>) -> PyResult<String> {
    r(py, f::find_database(Path::new(file), db))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(settings_get, m)?)?;
    m.add_function(wrap_pyfunction!(settings_save, m)?)?;
    m.add_function(wrap_pyfunction!(library_app, m)?)?;
    m.add_function(wrap_pyfunction!(library_choose_app, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_documents_dirs, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_traktor_glob, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_auto_collection, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_chosen_collection, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_check_collection, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_choose_collection, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_find_collection, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_newer_collection, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_mac_path, m)?)?;
    m.add_function(wrap_pyfunction!(traktor_recording_dirs, m)?)?;
    m.add_function(wrap_pyfunction!(rekordbox_default_dirs, m)?)?;
    m.add_function(wrap_pyfunction!(rekordbox_auto_database, m)?)?;
    m.add_function(wrap_pyfunction!(rekordbox_chosen_database, m)?)?;
    m.add_function(wrap_pyfunction!(rekordbox_check_database, m)?)?;
    m.add_function(wrap_pyfunction!(rekordbox_choose_database, m)?)?;
    m.add_function(wrap_pyfunction!(rekordbox_find_collection, m)?)?;
    Ok(())
}
