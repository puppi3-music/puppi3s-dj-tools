//! The bindings of crates/library's scanloop.rs (docs/RUST.md stage 13-4): collection.py's scan loop, regenre and the
//! genre switch's writes. The hooks are methods of a Python object (collection._ScanHooks / _GenreHooks); their
//! exceptions pass through with their own type. NotImplementedError: Python's code runs (nothing written yet).

use crate::colledit::with_ctx;
use crate::glue::{json_to_py, value_from_py, value_to_py, PyCon};
use crate::traktor::err;
use library::colledit::Row;
use library::scanloop as s;
use library::traktor::{Error, Result};
use pyo3::exceptions::{PyKeyboardInterrupt, PyNotImplementedError, PyStopIteration};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyString};
use std::collections::HashSet;
use store::pyjson::Json;
use store::Value;

fn raised(e: PyErr) -> Error {
    Error::Raised(Box::new(e))
}

fn r<T>(py: Python<'_>, x: Result<T>) -> PyResult<T> {
    x.map_err(|e| err(py, e))
}

/// A column value that crosses as Python's own: None, int (not bool), float or str.
fn plain(v: &Bound<'_, PyAny>) -> Option<Value> {
    if v.is_none() || v.is_instance_of::<PyString>() || v.is_instance_of::<PyFloat>()
        || (v.is_instance_of::<PyInt>() && !v.is_instance_of::<PyBool>()) {
        value_from_py(v).ok()
    } else {
        None
    }
}

fn row_of(d: &Bound<'_, PyAny>) -> Option<Row> {
    let d = d.cast::<PyDict>().ok()?;
    let mut v = Vec::new();
    for (k, x) in d.iter() {
        let k = k.cast::<PyString>().ok()?.to_str().ok()?.to_owned();
        v.push((k, plain(&x)?));
    }
    let row = Row(v);
    let num = |k: &str| matches!(row.get(k), Value::Null | Value::Int(_) | Value::Real(_));
    (matches!(row.get("path"), Value::Text(_)) && matches!(row.get("color"), Value::Null | Value::Text(_))
        && num("color_confidence")).then_some(row)
}

fn row_dict<'py>(py: Python<'py>, row: &Row) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    for (k, v) in &row.0 {
        d.set_item(k, value_to_py(py, v)?)?;
    }
    Ok(d)
}

fn json_of(x: &Bound<'_, PyAny>) -> Result<Json> {
    crate::glue::py_to_json(x).map_err(raised)
}

struct Hooks<'py> {
    h: Bound<'py, PyAny>,
    it: Option<Bound<'py, PyAny>>,
}

impl<'py> Hooks<'py> {
    fn call<A: pyo3::call::PyCallArgs<'py>>(&self, name: &str, args: A) -> Result<Bound<'py, PyAny>> {
        self.h.call_method1(name, args).map_err(raised)
    }

    fn call0(&self, name: &str) -> Result<Bound<'py, PyAny>> {
        self.h.call_method0(name).map_err(raised)
    }

    fn strs(x: &Bound<'py, PyAny>) -> Result<Vec<String>> {
        x.extract::<Vec<String>>().map_err(|_| Error::Unsupported("a path Rust can't take".into()))
    }
}

impl s::ScanHooks for Hooks<'_> {
    fn log(&mut self, m: &str) -> Result<()> {
        self.call("log", (m,)).map(|_| ())
    }

    fn dj_tracks(&mut self) -> Result<(Vec<String>, Vec<String>, i64)> {
        let t = self.call0("dj_tracks")?;
        let (a, f, n): (Bound<'_, PyAny>, Bound<'_, PyAny>, i64) = t.extract().map_err(|_| Error::Unsupported("DJ tracks".into()))?;
        Ok((Self::strs(&a)?, Self::strs(&f)?, n))
    }

    fn recording_dirs(&mut self) -> Result<Vec<String>> {
        Self::strs(&self.call0("recording_dirs")?)
    }

    fn traktor_info(&mut self) -> Result<(Vec<(String, Value, Value)>, bool)> {
        let d = self.call0("traktor_info")?;
        let d = d.cast::<PyDict>().map_err(|_| Error::Unsupported("info".into()))?;
        let (mut v, mut whole) = (Vec::new(), true);
        for (k, x) in d.iter() {
            let one = (|| {
                let k = k.cast::<PyString>().ok()?.to_str().ok()?.to_owned();
                let (b, c): (Bound<'_, PyAny>, Bound<'_, PyAny>) = x.extract().ok()?;
                Some((k, plain(&b)?, plain(&c)?))
            })();
            match one {
                Some(e) => v.push(e),
                None => whole = false,
            }
        }
        Ok((v, whole))
    }

    fn store_py(&mut self) -> Result<()> {
        self.call0("store_py").map(|_| ())
    }

    fn prune(&mut self) -> Result<i64> {
        self.call0("prune")?.extract().map_err(raised)
    }

    fn start(&mut self, jobs: &[(String, Value)], workers: usize) -> Result<()> {
        let py = self.h.py();
        let l = PyList::empty(py);
        for (p, b) in jobs {
            l.append((p, value_to_py(py, b).map_err(raised)?)).map_err(raised)?;
        }
        self.it = Some(self.call("start", (l, workers))?.try_iter().map_err(raised)?.into_any());
        Ok(())
    }

    fn next(&mut self, done: usize, total: usize, t0: f64) -> Result<s::Next> {
        let it = self.it.as_ref().expect("started");
        let x = match it.call_method0("__next__") {
            Ok(x) => x,
            Err(e) if e.is_instance_of::<PyStopIteration>(it.py()) => return Ok(s::Next::End),
            Err(e) => return Err(raised(e)),
        };
        if let Some(row) = row_of(&x) {
            return Ok(s::Next::Row(row));
        }
        Ok(s::Next::Done(self.call("step", (x, done, total, t0))?.is_truthy().map_err(raised)?))
    }

    fn stop(&mut self) -> Result<()> {
        self.call0("stop").map(|_| ())
    }

    fn close(&mut self) -> Result<()> {
        self.call0("close").map(|_| ())
    }

    fn is_interrupt(&self, e: &Error) -> bool {
        match e {
            Error::Raised(b) => b.downcast_ref::<PyErr>().is_some_and(|e| e.is_instance_of::<PyKeyboardInterrupt>(self.h.py())),
            _ => false,
        }
    }

    fn held_genre(&mut self) -> Result<HashSet<String>> {
        // a held path Rust can't take never equals a row's path
        let x = self.call0("held_genre")?;
        let mut out = HashSet::new();
        for p in x.try_iter().map_err(raised)? {
            if let Ok(p) = p.map_err(raised)?.extract::<String>() {
                out.insert(p);
            }
        }
        Ok(out)
    }

    fn write_tags_py(&mut self, row: &Row, fields: &[String], _held: &HashSet<String>) -> Result<Value> {
        let py = self.h.py();
        let x = self.call("write_tags_py", (row_dict(py, row).map_err(raised)?, fields.to_vec()))?;
        Ok(plain(&x).unwrap_or(Value::Text(x.str().map_err(raised)?.to_string())))
    }

    fn stat_py(&mut self, p: &str) -> Result<(i64, i64)> {
        self.call("stat_py", (p,))?.extract().map_err(raised)
    }

    fn multi_genre_py(&mut self, row: &Row) -> Result<Value> {
        let py = self.h.py();
        let x = self.call("multi_genre_py", (row_dict(py, row).map_err(raised)?,))?;
        Ok(plain(&x).unwrap_or(Value::Null))
    }

    fn hype(&mut self) -> Result<()> {
        self.call0("hype").map(|_| ())
    }

    fn export_csv(&mut self) -> Result<()> {
        self.call0("export_csv").map(|_| ())
    }

    fn summary_py(&mut self) -> Result<Json> {
        json_of(&self.call0("summary_py")?)
    }

    fn apply_manual_py(&mut self) -> Result<()> {
        self.call0("apply_manual_py").map(|_| ())
    }
}

#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (con, hooks, roots, workers, rescan, tag_fields, use_traktor, exclude, include_recordings, exts,
                    native_db, color_names, platform, cpu_count, version, log, rekey))]
fn collection_scan<'py>(py: Python<'py>, con: Bound<'py, PyAny>, hooks: Bound<'py, PyAny>, roots: Vec<String>,
                        workers: Option<i64>, rescan: bool, tag_fields: Vec<String>, use_traktor: bool, exclude: Vec<String>,
                        include_recordings: bool, exts: Vec<String>, native_db: &str, color_names: Vec<String>,
                        platform: &str, cpu_count: Option<i64>, version: &str, log: Bound<'py, PyAny>,
                        rekey: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let o = s::ScanOpts { roots: &roots, workers, rescan, tag_fields: &tag_fields, use_traktor, exclude: &exclude,
                          include_recordings, exts: &exts, native_db, color_names: &color_names, platform, cpu_count };
    let mut h = Hooks { h: hooks, it: None };
    let res = with_ctx(version, &log, &rekey, |cx| s::scan(&mut PyCon(con), cx, &mut h, &o));
    json_to_py(py, &r(py, res)?)
}

/// load_traktor_info's values from library.track_info's {path: (bpm, camelot)} and the hand BPMs [(path, text)].
#[pyfunction]
fn collection_traktor_info<'py>(py: Python<'py>, info: Bound<'py, PyDict>, hand: Vec<(String, String)>, lo: f64, hi: f64)
                                -> PyResult<Bound<'py, PyDict>> {
    let ni = |w: &str| PyNotImplementedError::new_err(w.to_string());
    let mut v = Vec::new();
    for (k, x) in info.iter() {
        let k = k.extract::<String>().map_err(|_| ni("a path Rust can't take"))?;
        let (b, c): (Bound<'_, PyAny>, Bound<'_, PyAny>) = x.extract().map_err(|_| ni("info"))?;
        v.push((k, plain(&b).ok_or_else(|| ni("bpm"))?, plain(&c).ok_or_else(|| ni("camelot"))?));
    }
    let out = r(py, s::traktor_info(&v, &hand, lo, hi))?;
    let d = PyDict::new(py);
    for (p, b, c) in out {
        d.set_item(p, (value_to_py(py, &b)?, value_to_py(py, &c)?))?;
    }
    Ok(d)
}

#[pyfunction]
fn collection_migrate_genre_switch(py: Python<'_>, con: Bound<'_, PyAny>) -> PyResult<()> {
    r(py, s::migrate_genre_switch(&mut PyCon(con)))
}

struct GHooks<'py>(Bound<'py, PyAny>);

impl s::GenreHooks for GHooks<'_> {
    fn genres(&mut self, path: &str, bpm: &Value) -> Result<Option<Vec<(Value, Value)>>> {
        let py = self.0.py();
        let x = self.0.call_method1("genres", (path, value_to_py(py, bpm).map_err(raised)?)).map_err(raised)?;
        if x.is_none() {
            return Ok(None);
        }
        let mut v = Vec::new();
        for e in x.try_iter().map_err(raised)? {
            let (g, sc): (Bound<'_, PyAny>, Bound<'_, PyAny>) = e.map_err(raised)?.extract().map_err(raised)?;
            v.push((plain(&g).ok_or(Error::Py("TypeError: genre".into()))?, plain(&sc).ok_or(Error::Py("TypeError: score".into()))?));
        }
        Ok(Some(v))
    }

    fn refresh(&mut self) -> Result<()> {
        self.0.call_method0("refresh").map(|_| ()).map_err(raised)
    }

    fn export_csv(&mut self) -> Result<()> {
        self.0.call_method0("export_csv").map(|_| ()).map_err(raised)
    }
}

#[pyfunction]
fn collection_regenre<'py>(py: Python<'py>, con: Bound<'py, PyAny>, hooks: Bound<'py, PyAny>, bpm_sql: &str) -> PyResult<Bound<'py, PyAny>> {
    let res = s::regenre(&mut PyCon(con), &mut GHooks(hooks), bpm_sql);
    json_to_py(py, &r(py, res)?)
}

#[pyfunction]
#[pyo3(signature = (con, predict, fits, mode))]
fn collection_refresh_my_genres(py: Python<'_>, con: Bound<'_, PyAny>, predict: bool, fits: Option<Vec<Bound<'_, PyAny>>>,
                                mode: &str) -> PyResult<()> {
    let ni = || PyNotImplementedError::new_err("a prediction Rust can't take");
    let fits = match fits {
        None => None,
        Some(v) => Some(v.iter().map(|t| {
            let (a, b, c, d, p): (Bound<'_, PyAny>, Bound<'_, PyAny>, Bound<'_, PyAny>, Bound<'_, PyAny>, String) =
                t.extract().map_err(|_| ni())?;
            Ok((plain(&a).ok_or_else(ni)?, plain(&b).ok_or_else(ni)?, plain(&c).ok_or_else(ni)?, plain(&d).ok_or_else(ni)?, p))
        }).collect::<PyResult<Vec<s::Fit>>>()?),
    };
    r(py, s::refresh_my_genres(&mut PyCon(con), predict, fits.as_deref(), mode))
}

#[pyfunction]
fn collection_my_genres_preview<'py>(py: Python<'py>, con: Bound<'py, PyAny>, mode: &str, limit: i64, hand: HashSet<String>)
                                     -> PyResult<Bound<'py, PyAny>> {
    json_to_py(py, &r(py, s::my_genres_preview(&mut PyCon(con), mode, limit, &hand))?)
}

#[pyfunction]
fn collection_scan_fields(py: Python<'_>, text: &str) -> PyResult<Vec<String>> {
    r(py, s::scan_fields(text))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(collection_scan, m)?)?;
    m.add_function(wrap_pyfunction!(collection_traktor_info, m)?)?;
    m.add_function(wrap_pyfunction!(collection_migrate_genre_switch, m)?)?;
    m.add_function(wrap_pyfunction!(collection_regenre, m)?)?;
    m.add_function(wrap_pyfunction!(collection_refresh_my_genres, m)?)?;
    m.add_function(wrap_pyfunction!(collection_my_genres_preview, m)?)?;
    m.add_function(wrap_pyfunction!(collection_scan_fields, m)?)?;
    Ok(())
}
