//! The bindings of crates/library's mixtools.rs (docs/RUST.md stage 12a-2a): Python values in and out as `Json`.
//! A value they don't take raises TypeError, and the Python module then runs its own code.

use crate::glue::{json_to_py, py_to_json};
use library::mixtools as t;
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::PyDict;
use store::pyjson::Json;

fn te<E: std::fmt::Display>(e: E) -> PyErr {
    PyTypeError::new_err(e.to_string())
}

fn j(o: &Bound<'_, PyAny>) -> PyResult<Json> {
    py_to_json(o).map_err(te)
}

fn out<'py>(py: Python<'py>, r: Result<Json, String>) -> PyResult<Bound<'py, PyAny>> {
    json_to_py(py, &r.map_err(te)?)
}

#[pyfunction]
fn mixtools_secs(t_: Bound<'_, PyAny>) -> PyResult<f64> {
    t::secs(&j(&t_)?).map_err(te)
}

#[pyfunction]
fn mixtools_keys_heard<'py>(py: Python<'py>, mixes: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    out(py, t::keys_heard(&j(&mixes)?))
}

#[pyfunction]
fn mixtools_keys_flags<'py>(py: Python<'py>, heard: Bound<'py, PyAny>, lib: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    out(py, t::keys_flags(&j(&heard)?, &j(&lib)?))
}

#[pyfunction]
fn mixtools_view<'py>(py: Python<'py>, mixes: Bound<'py, PyAny>, moods: Vec<String>) -> PyResult<Bound<'py, PyAny>> {
    out(py, t::view(&j(&mixes)?, &moods))
}

#[pyfunction]
fn mixtools_shape<'py>(py: Python<'py>, mixes: Bound<'py, PyAny>, libs: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    out(py, t::shape(&j(&mixes)?, &j(&libs)?))
}

#[pyfunction]
fn mixtools_arc<'py>(py: Python<'py>, mixes: Bound<'py, PyAny>, moods: Vec<String>) -> PyResult<Bound<'py, PyAny>> {
    out(py, t::arc(&j(&mixes)?, &moods))
}

#[pyfunction]
fn mixtools_report_rows<'py>(py: Python<'py>, mixes: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    out(py, t::report_rows(&j(&mixes)?))
}

/// mixreport.load (stage 12b-2).
#[pyfunction]
fn mixtools_load<'py>(py: Python<'py>, dirs: Vec<String>) -> PyResult<Bound<'py, PyAny>> {
    out(py, t::load(&dirs))
}

/// mixreport._library_keys (stage 12b-2): {path: [traktor, ours, artist, title]}.
#[pyfunction]
#[pyo3(signature = (db, paths))]
fn mixtools_library_keys<'py>(py: Python<'py>, db: Option<String>, paths: Vec<String>) -> PyResult<Bound<'py, PyAny>> {
    out(py, t::library_keys(db.as_deref(), &paths))
}

/// mixreport.report end to end (stage 12b-2). `played(tracks)` gives shape's [[n, {"hype", "colour"} or None], ...];
/// whatever it raises makes this raise TypeError, and Python then runs its own report.
#[pyfunction]
#[pyo3(signature = (dirs, db, moods, played))]
fn mixtools_report<'py>(py: Python<'py>, dirs: Vec<String>, db: Option<String>, moods: Vec<String>, played: Bound<'py, PyAny>)
    -> PyResult<Bound<'py, PyAny>> {
    let mut call = |tracks: &Json| -> Result<Json, String> {
        let r = played.call1((json_to_py(py, tracks).map_err(|e| e.to_string())?,)).map_err(|e| e.to_string())?;
        py_to_json(&r).map_err(|e| e.to_string())
    };
    out(py, t::report(&dirs, db.as_deref(), &moods, &mut call))
}

#[pyfunction]
fn mixtools_text(r: Bound<'_, PyAny>) -> PyResult<String> {
    t::text(&j(&r)?).map_err(te)
}

/// parse_pick: (index of the suggestion, None) or (None, (start, end)).
#[pyfunction]
fn mixtools_parse_pick(item: &str, clips: Bound<'_, PyAny>) -> PyResult<(Option<usize>, Option<(f64, f64)>)> {
    Ok(match t::parse_pick(item, &j(&clips)?).map_err(te)? {
        Ok(i) => (Some(i), None),
        Err(r) => (None, Some(r)),
    })
}

#[pyfunction]
fn mixtools_rank_with_movement(clips: Bound<'_, PyAny>) -> PyResult<Vec<(i64, i64)>> {
    t::rank_with_movement(&j(&clips)?).map_err(te)
}

#[pyfunction]
fn mixtools_stamp(sec: Bound<'_, PyAny>) -> PyResult<String> {
    t::stamp(crate::mixes::f64_of(&sec)?).map_err(te)
}

#[pyfunction]
fn mixtools_label(c: Bound<'_, PyAny>) -> PyResult<String> {
    t::label(&j(&c)?).map_err(te)
}

#[pyfunction]
fn mixtools_check_fits(clips: Bound<'_, PyAny>, length: Bound<'_, PyAny>) -> PyResult<Option<String>> {
    t::check_fits(&j(&clips)?, crate::mixes::f64_of(&length)?).map_err(te)
}

#[pyfunction]
fn mixtools_confident(m: Bound<'_, PyAny>) -> PyResult<bool> {
    t::confident(&j(&m)?).map_err(te)
}

/// per_second over a 1-D float32 or float64 array (float32 widened, as np.where + astype(float) do).
#[pyfunction]
fn mixtools_per_second(py: Python<'_>, short: Bound<'_, PyAny>, hop: Bound<'_, PyAny>) -> PyResult<Vec<f64>> {
    let xs: Vec<f64> = if let Ok(b) = PyBuffer::<f64>::get(&short) {
        if b.dimensions() != 1 { return Err(te("not 1-D")) }
        b.to_vec(py)?
    } else if let Ok(b) = PyBuffer::<f32>::get(&short) {
        if b.dimensions() != 1 { return Err(te("not 1-D")) }
        b.to_vec(py)?.into_iter().map(f64::from).collect()
    } else {
        return Err(te("not a float array"));
    };
    t::per_second(&xs, crate::mixes::f64_of(&hop)?).map_err(te)
}

#[pyfunction]
fn mixtools_parse_at(items: Vec<String>) -> PyResult<Vec<(i64, f64)>> {
    t::parse_at(&items).map_err(te)
}

/// video_offset: the --offset worked back from a clip suggestion's video time.
#[pyfunction]
pub(crate) fn mixtools_video_offset<'py>(py: Python<'py>, result: Bound<'py, PyDict>) -> PyResult<Option<f64>> {
    let lead = crate::mixes::f64_of(&crate::mixes::lead(py, &result)?)?;
    let Some(hs) = result.get_item("highlights")? else { return Ok(None) };
    let hs = match j(&hs)? {
        Json::List(v) => v,
        _ => return Err(te("highlights")),
    };
    for h in &hs {
        let Json::Object(kv) = h else { return Err(te("a highlight")) };
        let g = |k: &str| kv.iter().find(|(a, _)| a == k).map(|(_, v)| v);
        match g("video") {
            Some(v) if v.truthy() => {
                let Json::Str(v) = v else { return Err(te("video")) };
                let v = library::mixes::seconds(v.split('-').next().unwrap()).map_err(te)?;
                if v > 0.0 {
                    let Some(Json::Str(s)) = g("start") else { return Err(te("start")) };
                    return Ok(Some(v - (library::mixes::seconds(s).map_err(te)? - lead)));
                }
            }
            _ => {}
        }
    }
    Ok(None)
}

#[pyfunction]
fn mixtools_line(c: Bound<'_, PyAny>, cli: bool) -> PyResult<String> {
    t::line(&j(&c)?, cli).map_err(te)
}

#[pyfunction]
fn mixtools_st_seconds(text: &str) -> PyResult<f64> {
    t::st_seconds(text).map_err(te)
}

#[pyfunction]
fn mixtools_clock(x: Bound<'_, PyAny>) -> PyResult<String> {
    t::clock(&j(&x)?).map_err(te)
}

#[pyfunction]
fn mixtools_longest(flags: Vec<bool>, gap: i64) -> (usize, usize) {
    t::longest(&flags, gap)
}

fn opt_nums(xs: &[Json]) -> PyResult<Vec<Option<f64>>> {
    xs.iter().map(|x| match x {
        Json::Null => Ok(None),
        Json::Float(f) => Ok(Some(*f)),
        Json::Int(i) if i.unsigned_abs() <= 1 << 53 => Ok(Some(*i as f64)),
        _ => Err(te("a level")),
    }).collect()
}

#[pyfunction]
fn mixtools_near(col: Bound<'_, PyAny>, near_db: f64) -> PyResult<Vec<bool>> {
    let Json::List(xs) = j(&col)? else { return Err(te("col")) };
    Ok(t::near(&opt_nums(&xs)?, near_db))
}

#[pyfunction]
fn mixtools_near_bars(levels: Bound<'_, PyAny>, near_db: f64) -> PyResult<Vec<Vec<bool>>> {
    let Json::List(rows) = j(&levels)? else { return Err(te("levels")) };
    let rows = rows.iter().map(|r| match r {
        Json::List(v) => opt_nums(v),
        _ => Err(te("a row")),
    }).collect::<PyResult<Vec<_>>>()?;
    t::near_bars(&rows, near_db).map_err(te)
}

#[pyfunction]
fn mixtools_plain(title: Option<&str>) -> String {
    t::plain(title)
}

#[pyfunction]
fn mixtools_credit(tr: Bound<'_, PyAny>) -> PyResult<String> {
    t::credit(&j(&tr)?).map_err(te)
}

#[pyfunction]
fn mixtools_date(report: Bound<'_, PyAny>) -> PyResult<String> {
    t::date(&j(&report)?).map_err(te)
}

#[pyfunction]
#[allow(clippy::too_many_arguments)]
fn mixtools_piece<'py>(py: Python<'py>, a: Bound<'py, PyAny>, b: Bound<'py, PyAny>, run: Bound<'py, PyAny>,
                       report: Bound<'py, PyAny>, name: &str, link: &str, more: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let more = match j(&more)? {
        Json::List(v) => v,
        Json::Null => vec![],
        _ => return Err(te("more")),
    };
    out(py, t::piece(&j(&a)?, &j(&b)?, &j(&run)?, &j(&report)?, name, link, &more))
}

#[pyfunction]
fn mixtools_summary_lines(result: Bound<'_, PyAny>, chapters: Option<Vec<String>>) -> PyResult<Vec<String>> {
    t::summary_lines(&j(&result)?, chapters.as_deref()).map_err(te)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    for f in [wrap_pyfunction!(mixtools_secs, m)?, wrap_pyfunction!(mixtools_keys_heard, m)?,
              wrap_pyfunction!(mixtools_keys_flags, m)?, wrap_pyfunction!(mixtools_view, m)?,
              wrap_pyfunction!(mixtools_shape, m)?, wrap_pyfunction!(mixtools_arc, m)?,
              wrap_pyfunction!(mixtools_report_rows, m)?, wrap_pyfunction!(mixtools_text, m)?,
              wrap_pyfunction!(mixtools_load, m)?, wrap_pyfunction!(mixtools_library_keys, m)?, wrap_pyfunction!(mixtools_report, m)?,
              wrap_pyfunction!(mixtools_parse_pick, m)?, wrap_pyfunction!(mixtools_rank_with_movement, m)?,
              wrap_pyfunction!(mixtools_stamp, m)?, wrap_pyfunction!(mixtools_label, m)?,
              wrap_pyfunction!(mixtools_check_fits, m)?, wrap_pyfunction!(mixtools_confident, m)?,
              wrap_pyfunction!(mixtools_per_second, m)?, wrap_pyfunction!(mixtools_parse_at, m)?,
              wrap_pyfunction!(mixtools_video_offset, m)?, wrap_pyfunction!(mixtools_line, m)?,
              wrap_pyfunction!(mixtools_st_seconds, m)?, wrap_pyfunction!(mixtools_clock, m)?,
              wrap_pyfunction!(mixtools_longest, m)?, wrap_pyfunction!(mixtools_near, m)?,
              wrap_pyfunction!(mixtools_near_bars, m)?, wrap_pyfunction!(mixtools_plain, m)?,
              wrap_pyfunction!(mixtools_credit, m)?, wrap_pyfunction!(mixtools_date, m)?,
              wrap_pyfunction!(mixtools_piece, m)?, wrap_pyfunction!(mixtools_summary_lines, m)?] {
        m.add_function(f)?;
    }
    Ok(())
}
