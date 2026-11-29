//! The bindings of crates/library's plans.rs (docs/RUST.md stage 10c): the pure parts of trackfiles.py and sync.py.

use library::plans as p;
use pyo3::prelude::*;
use std::collections::HashSet;

/// trackfiles.plan on plain values: (moves as (missing index, track index), adds as track indexes, ambiguous).
#[pyfunction]
fn plans_plan(present: HashSet<String>, missing: Vec<(String, Option<i64>)>, tracks: Vec<(String, Option<i64>)>)
              -> (Vec<(usize, usize)>, Vec<usize>, Vec<String>) {
    let r = p::plan(&present, &missing, &tracks);
    (r.moves, r.adds, r.ambiguous)
}

#[pyfunction]
fn plans_examples(moves: Vec<(String, String)>, adds: Vec<String>) -> Vec<String> {
    p::examples(&moves, &adds)
}

#[pyfunction]
fn plans_sorted_out(paths: Vec<String>, rec: Vec<String>, loops: Vec<String>, sampler: &str)
                    -> (Vec<String>, Vec<String>, usize) {
    p::sorted_out(&paths, &rec, &loops, sampler)
}

#[pyfunction]
fn plans_listed(folder: &str, playlists: Vec<(String, i64)>) -> Vec<String> {
    p::listed(folder, &playlists)
}

#[pyfunction]
#[pyo3(signature = (app, from, dry_run, steps, undo))]
fn plans_text(app: &str, from: Option<&str>, dry_run: bool, steps: Vec<p::Step>, undo: Option<&str>) -> String {
    p::text(app, from, dry_run, &steps, undo)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    for f in [wrap_pyfunction!(plans_plan, m)?, wrap_pyfunction!(plans_examples, m)?,
              wrap_pyfunction!(plans_sorted_out, m)?, wrap_pyfunction!(plans_listed, m)?,
              wrap_pyfunction!(plans_text, m)?] {
        m.add_function(f)?;
    }
    Ok(())
}
