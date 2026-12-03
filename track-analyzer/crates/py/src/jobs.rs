//! The bindings of crates/library's jobs.rs (docs/RUST.md stage 13-5): the page's job options to CLI arguments,
//! `command_line`, and setup_status's leaf reads. NotImplementedError means "not done in Rust": Python's code runs.

use crate::glue::{py_to_json, PyCon};
use crate::traktor::err;
use library::jobs as j;
use pyo3::exceptions::PyNotImplementedError;
use pyo3::prelude::*;
use pyo3::types::PyDict;

fn r<T>(py: Python<'_>, x: library::traktor::Result<T>) -> PyResult<T> {
    x.map_err(|e| err(py, e))
}

/// jobs.ACTIONS[action][1](options); ctx: jobs.py's module values and the chosen app's name.
#[pyfunction]
#[allow(clippy::too_many_arguments)]
fn jobs_build(py: Python<'_>, action: &str, options: Bound<'_, PyAny>, app_name: String, brew: Option<String>,
              audio_exts: Vec<String>, mix_dir: String, hints: Vec<(String, String)>) -> PyResult<Vec<String>> {
    if cfg!(windows) && action == "install" {
        return Err(PyNotImplementedError::new_err("jobs.WINGET isn't passed: Python's"));
    }
    if options.cast::<PyDict>().is_err() {
        return Err(PyNotImplementedError::new_err("options that aren't a dict"));
    }
    let o = py_to_json(&options).map_err(|_| PyNotImplementedError::new_err("options that aren't JSON"))?;
    r(py, j::build(action, &o, &j::Ctx { app_name, brew, winget: None, audio_exts, mix_dir, hints }))
}

#[pyfunction]
#[pyo3(signature = (args, brew=None, winget=None))]
fn jobs_command_line(args: Vec<String>, brew: Option<String>, winget: Option<String>) -> String {
    j::command_line(&args, brew.as_deref(), winget.as_deref())
}

/// (scanned paths, changed, hyped, errors, predicted, tagged) on the connection Python opened.
#[pyfunction]
fn jobs_scan_counts(py: Python<'_>, con: Bound<'_, PyAny>) -> PyResult<(Vec<String>, i64, i64, i64, i64, i64)> {
    let c = r(py, j::scan_counts(&mut PyCon(con)))?;
    Ok((c.scanned, c.changed, c.hyped, c.errors, c.predicted, c.tagged))
}

#[pyfunction]
fn jobs_coloured(py: Python<'_>, path: &str) -> PyResult<usize> {
    r(py, j::coloured_file(path))
}

#[pyfunction]
fn jobs_tempo_views(py: Python<'_>, home: &str) -> PyResult<Vec<f64>> {
    r(py, j::tempo_views(home))
}

#[pyfunction]
fn jobs_latest_backup(py: Python<'_>, folder: &str, prefix: &str, skip: Vec<String>) -> PyResult<Option<String>> {
    let skip: Vec<&str> = skip.iter().map(String::as_str).collect();
    r(py, j::latest_backup(folder, prefix, &skip))
}

#[pyfunction]
fn jobs_sync_undoable(py: Python<'_>, file: &str, app: &str) -> PyResult<bool> {
    r(py, j::sync_undoable(file, app))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(jobs_build, m)?)?;
    m.add_function(wrap_pyfunction!(jobs_command_line, m)?)?;
    m.add_function(wrap_pyfunction!(jobs_scan_counts, m)?)?;
    m.add_function(wrap_pyfunction!(jobs_coloured, m)?)?;
    m.add_function(wrap_pyfunction!(jobs_tempo_views, m)?)?;
    m.add_function(wrap_pyfunction!(jobs_latest_backup, m)?)?;
    m.add_function(wrap_pyfunction!(jobs_sync_undoable, m)?)?;
    Ok(())
}
