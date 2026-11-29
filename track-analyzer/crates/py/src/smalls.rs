//! The bindings of comments.py's `with_hype`, crates/library's model_files.rs and warnlog.rs (docs/RUST.md stage
//! 13-7). NotImplementedError means "not done in Rust": Python's code runs.

use library::{model_files, text, warnlog};
use pyo3::exceptions::PyNotImplementedError;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyInt, PyString};
use std::path::PathBuf;

#[pyfunction]
fn comments_with_hype(comment: Bound<'_, PyAny>, hype: Bound<'_, PyAny>) -> PyResult<String> {
    let c = if comment.is_none() || (!comment.is_instance_of::<PyString>() && !comment.is_truthy()?) {
        None
    } else if let Ok(s) = comment.cast::<PyString>() {
        Some(s.to_str()?.to_string())
    } else {
        return Err(PyNotImplementedError::new_err("a comment that isn't a str"));
    };
    let h = if hype.is_none() {
        None
    } else if hype.is_instance_of::<PyInt>() || hype.is_instance_of::<PyBool>() {
        Some(hype.extract::<i64>().map_err(|_| PyNotImplementedError::new_err("a huge hype"))?)
    } else {
        return Err(PyNotImplementedError::new_err("a hype that isn't an int"));
    };
    Ok(text::with_hype(c.as_deref(), h))
}

#[pyfunction]
fn model_files_tables() -> Vec<Vec<(String, String)>> {
    model_files::tables().into_iter().collect()
}

#[pyfunction]
fn model_files_plan(folder: PathBuf, maest: bool) -> Vec<(&'static str, String, String)> {
    model_files::plan(&folder, maest)
}

#[pyfunction]
fn model_files_curl_attempts(curl: &str, tmp: &str, url: &str) -> Vec<Vec<String>> {
    model_files::curl_attempts(curl, tmp, url)
}

#[pyfunction]
#[pyo3(signature = (warnoptions, env=None))]
fn warnings_route(warnoptions: bool, env: Option<&str>) -> bool {
    warnlog::route(warnoptions, env)
}

#[pyfunction]
fn warnings_append(target: PathBuf, line: &str) {
    warnlog::append(&target, line)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(comments_with_hype, m)?)?;
    m.add_function(wrap_pyfunction!(model_files_tables, m)?)?;
    m.add_function(wrap_pyfunction!(model_files_plan, m)?)?;
    m.add_function(wrap_pyfunction!(model_files_curl_attempts, m)?)?;
    m.add_function(wrap_pyfunction!(warnings_route, m)?)?;
    m.add_function(wrap_pyfunction!(warnings_append, m)?)?;
    Ok(())
}
