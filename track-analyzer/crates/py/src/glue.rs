//! Bindings for stage 4a (docs/RUST.md): cache.db (crates/store) on Python's own sqlite3 connection, Python's JSON
//! text, and the analysis glue (crates/analysis). The Python functions in analysis.py keep their names and call these.

use crate::{f32_bytearray, read_f32, read_f32_shaped};
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::{PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};
use store::pyjson::Json;
use store::{BoxError, Sql, Value};

// ---- cache.db --------------------------------------------------------------------------------------------------

/// Python's sqlite3 connection as the store's SQL backend (one SQLite per process).
pub(crate) struct PyCon<'py>(pub(crate) Bound<'py, PyAny>);

fn boxed(e: PyErr) -> BoxError {
    Box::new(e)
}

pub(crate) fn value_to_py<'py>(py: Python<'py>, v: &Value) -> PyResult<Bound<'py, PyAny>> {
    Ok(match v {
        Value::Null => py.None().into_bound(py),
        Value::Int(i) => i.into_pyobject(py)?.into_any(),
        Value::Real(x) => PyFloat::new(py, *x).into_any(),
        Value::Text(s) => PyString::new(py, s).into_any(),
        Value::Blob(b) => PyBytes::new(py, b).into_any(),
    })
}

pub(crate) fn value_from_py(v: &Bound<'_, PyAny>) -> PyResult<Value> {
    Ok(if v.is_none() {
        Value::Null
    } else if let Ok(b) = v.cast::<PyBytes>() {
        Value::Blob(b.as_bytes().to_vec())
    } else if let Ok(s) = v.cast::<PyString>() {
        Value::Text(s.to_str()?.to_owned())
    } else if v.is_instance_of::<PyInt>() {
        Value::Int(v.extract()?)
    } else if let Ok(f) = v.cast::<PyFloat>() {
        Value::Real(f.value())
    } else {
        return Err(PyTypeError::new_err(format!("unexpected SQL value {v}")));
    })
}

impl PyCon<'_> {
    fn run(&self, sql: &str, params: &[Value]) -> PyResult<Bound<'_, PyAny>> {
        let py = self.0.py();
        let p: Vec<Bound<'_, PyAny>> = params.iter().map(|v| value_to_py(py, v)).collect::<PyResult<_>>()?;
        self.0.call_method1("execute", (sql, PyTuple::new(py, p)?))
    }
}

impl Sql for PyCon<'_> {
    fn execute(&mut self, sql: &str, params: &[Value]) -> Result<(), BoxError> {
        self.run(sql, params).map(|_| ()).map_err(boxed)
    }

    fn query(&mut self, sql: &str, params: &[Value]) -> Result<Vec<Vec<Value>>, BoxError> {
        let rows = (|| -> PyResult<Vec<Vec<Value>>> {
            let cur = self.run(sql, params)?;
            let mut out = Vec::new();
            for row in cur.call_method0("fetchall")?.try_iter()? {
                out.push(row?.try_iter()?.map(|v| value_from_py(&v?)).collect::<PyResult<_>>()?);
            }
            Ok(out)
        })();
        rows.map_err(boxed)
    }

    fn commit(&mut self) -> Result<(), BoxError> {
        self.0.call_method0("commit").map(|_| ()).map_err(boxed)
    }
}

pub(crate) fn store_err(e: store::Error) -> PyErr {
    match e {
        store::Error::Io(e) => e.into(),
        store::Error::Backend(b) => match b.downcast::<PyErr>() {
            Ok(e) => *e,
            Err(b) => PyRuntimeError::new_err(b.to_string()),
        },
        store::Error::Data(s) => PyValueError::new_err(s),
    }
}

/// `length()` -> the file's audio length or None, called only when there are rows to recover from.
pub(crate) fn length_fn<'a, 'py>(f: &'a Bound<'py, PyAny>) -> impl FnMut() -> Result<Option<f64>, BoxError> + 'a {
    move || f.call0().and_then(|v| v.extract::<Option<f64>>()).map_err(boxed)
}

fn path_test<'a, 'py>(f: &'a Bound<'py, PyAny>) -> impl FnMut(&str) -> Result<bool, BoxError> + 'a {
    move |p| f.call1((p,)).and_then(|v| v.is_truthy()).map_err(boxed)
}

/// analysis._cache_key of a file (`path` = str(Path)); FileNotFoundError / OSError as os.stat raises them.
#[pyfunction]
pub fn cache_key(path: &str, version: &str) -> PyResult<String> {
    Ok(store::cache_key(path, version)?)
}

/// The tables of a new cache.db, or an old one brought up to date (analysis._db), on `con`; commits.
#[pyfunction]
pub fn cache_schema(con: &Bound<'_, PyAny>, version: &str) -> PyResult<()> {
    store::ensure_schema(&mut PyCon(con.clone()), version).map_err(store_err)
}

/// analysis._recover_key.
#[pyfunction]
pub fn cache_recover(con: &Bound<'_, PyAny>, path: &str, version: &str, key: &str, length: &Bound<'_, PyAny>) -> PyResult<bool> {
    store::recover_key(&mut PyCon(con.clone()), path, version, key, &mut length_fn(length)).map_err(store_err)
}

/// cache_get's row: (duration, embedding bytes, styles bytes) or None.
#[pyfunction]
pub fn cache_emb_get<'py>(py: Python<'py>, con: &Bound<'py, PyAny>, path: &str, version: &str, length: &Bound<'py, PyAny>)
    -> PyResult<Option<(f64, Bound<'py, PyBytes>, Bound<'py, PyBytes>)>> {
    let row = store::emb_get(&mut PyCon(con.clone()), path, version, &mut length_fn(length)).map_err(store_err)?;
    Ok(row.map(|(d, e, s)| (d, PyBytes::new(py, &e), PyBytes::new(py, &s))))
}

/// deep_get's row: (MAEST embedding bytes or None, moods, instruments or None, extras or None) or None.
#[pyfunction]
pub fn cache_deep_get<'py>(py: Python<'py>, con: &Bound<'py, PyAny>, path: &str, version: &str, length: &Bound<'py, PyAny>)
    -> PyResult<Option<Bound<'py, PyTuple>>> {
    let row = store::deep_get(&mut PyCon(con.clone()), path, version, &mut length_fn(length)).map_err(store_err)?;
    let Some((maest, moods, instruments, extra)) = row else { return Ok(None) };
    let opt = |j: Option<Json>| -> PyResult<Bound<'py, PyAny>> { j.map_or(Ok(py.None().into_bound(py)), |j| json_to_py(py, &j)) };
    let maest = maest.map_or(py.None().into_bound(py), |m| PyBytes::new(py, &m).into_any());
    Ok(Some(PyTuple::new(py, [maest, json_to_py(py, &moods)?, opt(instruments)?, opt(extra)?])?))
}

/// maest_cached's row: (MAEST style bytes, MAEST embedding bytes) or None.
#[pyfunction]
pub fn cache_maest_get<'py>(py: Python<'py>, con: &Bound<'py, PyAny>, path: &str, version: &str, length: &Bound<'py, PyAny>)
    -> PyResult<Option<(Bound<'py, PyBytes>, Bound<'py, PyBytes>)>> {
    let row = store::maest_get(&mut PyCon(con.clone()), path, version, &mut length_fn(length)).map_err(store_err)?;
    Ok(row.map(|(s, m)| (PyBytes::new(py, &s), PyBytes::new(py, &m))))
}

/// cache_put: `emb` and `styles` as float32 bytes.
#[pyfunction]
pub fn cache_emb_put(con: &Bound<'_, PyAny>, path: &str, version: &str, duration: f64, emb: &[u8], styles: &[u8]) -> PyResult<()> {
    store::emb_put(&mut PyCon(con.clone()), path, version, duration, emb, styles).map_err(store_err)
}

/// deep_put: the arrays as float32 bytes or None, the dicts as Python's json.dumps takes them.
#[pyfunction]
#[pyo3(signature = (con, path, version, maest, moods, instruments=None, extra=None, maest_styles=None))]
#[allow(clippy::too_many_arguments)]
pub fn cache_deep_put(con: &Bound<'_, PyAny>, path: &str, version: &str, maest: Option<&[u8]>, moods: &Bound<'_, PyAny>,
                      instruments: Option<&Bound<'_, PyAny>>, extra: Option<&Bound<'_, PyAny>>, maest_styles: Option<&[u8]>)
    -> PyResult<()> {
    let moods = py_to_json(moods)?;
    let opt = |o: Option<&Bound<'_, PyAny>>| o.filter(|o| !o.is_none()).map(py_to_json).transpose();
    let (instruments, extra) = (opt(instruments)?, opt(extra)?);
    store::deep_put(&mut PyCon(con.clone()), path, version, maest, &moods, instruments.as_ref(), extra.as_ref(), maest_styles)
        .map_err(store_err)
}

/// prune_cache on `con` (the caller commits): rows dropped.
#[pyfunction]
pub fn cache_prune(con: &Bound<'_, PyAny>, version: &str, missing_for_good: &Bound<'_, PyAny>, never_read: &Bound<'_, PyAny>)
    -> PyResult<usize> {
    store::prune(&mut PyCon(con.clone()), version, &mut path_test(missing_for_good), &mut path_test(never_read))
        .map_err(store_err)
}

// ---- Python's JSON ---------------------------------------------------------------------------------------------

pub(crate) fn py_to_json(v: &Bound<'_, PyAny>) -> PyResult<Json> {
    Ok(if v.is_none() {
        Json::Null
    } else if let Ok(b) = v.cast::<PyBool>() {
        Json::Bool(b.is_true())
    } else if v.is_instance_of::<PyInt>() {
        Json::Int(v.extract()?)
    } else if let Ok(f) = v.cast::<PyFloat>() {
        Json::Float(f.value())
    } else if let Ok(s) = v.cast::<PyString>() {
        Json::Str(s.to_str()?.to_owned())
    } else if let Ok(d) = v.cast::<PyDict>() {
        let mut items = Vec::with_capacity(d.len());
        for (k, val) in d.iter() {
            let k = k.cast::<PyString>().map_err(|_| PyTypeError::new_err("JSON keys must be str here"))?;
            items.push((k.to_str()?.to_owned(), py_to_json(&val)?));
        }
        Json::Object(items)
    } else if v.cast::<PyList>().is_ok() || v.cast::<PyTuple>().is_ok() {
        Json::List(v.try_iter()?.map(|x| py_to_json(&x?)).collect::<PyResult<_>>()?)
    } else {
        return Err(PyTypeError::new_err(format!("Object of type {} is not JSON serializable", v.get_type().name()?)));
    })
}

pub(crate) fn json_to_py<'py>(py: Python<'py>, j: &Json) -> PyResult<Bound<'py, PyAny>> {
    Ok(match j {
        Json::Null => py.None().into_bound(py),
        Json::Bool(b) => PyBool::new(py, *b).to_owned().into_any(),
        Json::Int(i) => i.into_pyobject(py)?.into_any(),
        Json::Float(x) => PyFloat::new(py, *x).into_any(),
        Json::Str(s) => PyString::new(py, s).into_any(),
        Json::List(items) => PyList::new(py, items.iter().map(|x| json_to_py(py, x)).collect::<PyResult<Vec<_>>>()?)?.into_any(),
        Json::Object(items) => {
            let d = PyDict::new(py);
            for (k, v) in items {
                d.set_item(k, json_to_py(py, v)?)?;
            }
            d.into_any()
        }
    })
}

/// json.dumps(obj) as the store writes it (for checks).
#[pyfunction]
pub fn py_json_dumps(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(store::pyjson::dumps(&py_to_json(obj)?))
}

/// json.loads(text) as the store reads it (for checks).
#[pyfunction]
pub fn py_json_loads<'py>(py: Python<'py>, text: &str) -> PyResult<Bound<'py, PyAny>> {
    json_to_py(py, &store::pyjson::loads(text).map_err(PyValueError::new_err)?)
}

// ---- the analysis glue -----------------------------------------------------------------------------------------

/// A mask, as a bool array viewed as uint8 (`mask.view(np.uint8)`: no copy).
fn read_bool(obj: &Bound<'_, PyAny>) -> PyResult<Vec<bool>> {
    let buf = PyBuffer::<u8>::get(obj)?;
    if !buf.is_c_contiguous() {
        return Err(PyValueError::new_err("expected a C-contiguous mask (a bool array viewed as uint8)"));
    }
    Ok(buf.to_vec(obj.py())?.into_iter().map(|b| b != 0).collect())
}

fn read_f64(obj: &Bound<'_, PyAny>) -> PyResult<Vec<f64>> {
    let buf = PyBuffer::<f64>::get(obj)?;
    if !buf.is_c_contiguous() {
        return Err(PyValueError::new_err("expected a C-contiguous float64 array"));
    }
    buf.to_vec(obj.py())
}

pub(crate) fn scores_from_dict(d: &Bound<'_, PyDict>) -> PyResult<Vec<(String, f64)>> {
    d.iter().map(|(k, v)| Ok((k.extract::<String>()?, v.extract::<f64>()?))).collect()
}

/// window_energy_db -> float32 bytes.
#[pyfunction]
pub fn window_energy_db(py: Python<'_>, mono16: &Bound<'_, PyAny>, n: usize, hop: usize, win: usize) -> PyResult<Py<PyAny>> {
    let x = read_f32(mono16)?;
    f32_bytearray(py, py.detach(|| analysis::window_energy_db(&x, n, hop, win)))
}

/// main_section_mask -> bool bytes (np.frombuffer(..., np.bool_)).
#[pyfunction]
pub fn main_section_mask<'py>(py: Python<'py>, energy_db: &Bound<'py, PyAny>, db: f64) -> PyResult<Bound<'py, PyBytes>> {
    let e = read_f32(energy_db)?;
    let m: Vec<u8> = analysis::main_section_mask(&e, db).into_iter().map(u8::from).collect();
    Ok(PyBytes::new(py, &m))
}

/// emb[mask].mean(axis=0) of a (rows, cols) float32 array -> float32 bytes.
#[pyfunction]
pub fn masked_rows_mean(py: Python<'_>, m: &Bound<'_, PyAny>, mask: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let (shape, x) = read_f32_shaped(m)?;
    let mask = read_bool(mask)?;
    if shape.len() != 2 || shape[0] != mask.len() {
        return Err(PyValueError::new_err("expected a (rows, cols) array and a mask of its rows"));
    }
    f32_bytearray(py, analysis::masked_rows_mean(&x, shape[1], &mask))
}

/// p[mask].mean() of a float32 array (the float32 value).
#[pyfunction]
pub fn masked_mean(x: &Bound<'_, PyAny>, mask: &Bound<'_, PyAny>) -> PyResult<f32> {
    let (x, mask) = (read_f32(x)?, read_bool(mask)?);
    if x.len() != mask.len() {
        return Err(PyValueError::new_err("mask length differs"));
    }
    Ok(analysis::masked_mean(&x, &mask))
}

/// x.mean() of a float32 array.
#[pyfunction]
pub fn mean_f32(x: &Bound<'_, PyAny>) -> PyResult<f32> {
    Ok(analysis::np::mean_f32(&read_f32(x)?))
}

/// (x > thr).mean().
#[pyfunction]
pub fn share_above(x: &Bound<'_, PyAny>, thr: f32) -> PyResult<f64> {
    Ok(analysis::share_above(&read_f32(x)?, thr))
}

/// energy_arc -> its dict.
#[pyfunction]
pub fn energy_arc<'py>(py: Python<'py>, short: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let v = analysis::energy_arc(&read_f32(short)?);
    let d = PyDict::new(py);
    for (k, x) in analysis::ARC_FEATURES.iter().zip(v) {
        d.set_item(k, x)?;
    }
    Ok(d)
}

/// energy_curve -> [{"t", "lufs"}].
#[pyfunction]
#[pyo3(signature = (short, duration, points=16))]
pub fn energy_curve<'py>(py: Python<'py>, short: &Bound<'py, PyAny>, duration: f64, points: usize) -> PyResult<Bound<'py, PyList>> {
    let c = analysis::energy_curve(&read_f32(short)?, duration, points);
    let items = c.into_iter().map(|(t, l)| {
        let d = PyDict::new(py);
        d.set_item("t", t)?;
        d.set_item("lufs", l)?;
        Ok(d)
    }).collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, items)
}

/// label_scores -> {label: score}; the means as float64 arrays (exact for float32 ones).
#[pyfunction]
#[pyo3(signature = (effnet_classes, effnet_mean, maest_classes=None, maest_mean=None, maest_weight=0.6))]
pub fn label_scores<'py>(py: Python<'py>, effnet_classes: Vec<String>, effnet_mean: &Bound<'py, PyAny>,
                         maest_classes: Option<Vec<String>>, maest_mean: Option<&Bound<'py, PyAny>>, maest_weight: f64)
    -> PyResult<Bound<'py, PyDict>> {
    let ev = read_f64(effnet_mean)?;
    if ev.len() != effnet_classes.len() {
        return Err(PyValueError::new_err("EffNet classes and scores differ in length"));
    }
    let e = analysis::Scores { classes: &effnet_classes, values: &ev };
    let mv = maest_mean.map(read_f64).transpose()?;
    let mc = maest_classes.unwrap_or_default();
    let m = match &mv {
        Some(v) if v.len() == mc.len() => Some(analysis::Scores { classes: &mc, values: v }),
        Some(_) => return Err(PyValueError::new_err("MAEST classes and scores differ in length")),
        None => None,
    };
    let d = PyDict::new(py);
    for (k, v) in analysis::label_scores(&e, m.as_ref(), maest_weight) {
        d.set_item(k, v)?;
    }
    Ok(d)
}

/// top_styles -> [{"style", "parent_genre", "score"}].
#[pyfunction]
#[pyo3(signature = (scores, n=5, min_score=0.05))]
pub fn top_styles<'py>(py: Python<'py>, scores: &Bound<'py, PyDict>, n: usize, min_score: f64) -> PyResult<Bound<'py, PyList>> {
    let sc = scores_from_dict(scores)?;
    if analysis::has_nan(&sc) {
        return Err(pyo3::exceptions::PyTypeError::new_err("a NaN score: Python's sort order"));
    }
    let out = analysis::top_styles(&sc, n, min_score);
    let items = out.into_iter().map(|(s, p, v)| {
        let d = PyDict::new(py);
        d.set_item("style", s)?;
        d.set_item("parent_genre", p)?;
        d.set_item("score", v)?;
        Ok(d)
    }).collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, items)
}

/// dj_genres.json's rules, read once (`GenreRules(rules dict)`), for `dj_genre`.
#[pyclass(frozen)]
pub struct GenreRules(pub(crate) Vec<analysis::Rule>);

#[pymethods]
impl GenreRules {
    #[new]
    fn new(rules: &Bound<'_, PyDict>) -> PyResult<Self> {
        let mut out = Vec::with_capacity(rules.len());
        for (name, rule) in rules.iter() {
            let rule = rule.cast::<PyDict>()?;
            let needs: Vec<Vec<String>> = match rule.get_item("needs")? {
                Some(n) => n.extract()?,
                None => vec![],
            };
            let bpm: (f64, f64) = match rule.get_item("bpm")? {
                Some(b) => {
                    let v: Vec<f64> = b.extract()?;
                    let [lo, hi] = v[..] else { return Err(PyValueError::new_err("a rule's bpm is [lo, hi]")) };
                    (lo, hi)
                }
                None => (0.0, 1000.0),
            };
            out.push(analysis::Rule { name: name.extract()?, needs, bpm });
        }
        Ok(GenreRules(out))
    }

    /// dj_genre(scores, bpm, top) -> [{"genre", "score"[, "note"]}].
    #[pyo3(signature = (scores, bpm=None, top=3))]
    fn dj_genre<'py>(&self, py: Python<'py>, scores: &Bound<'py, PyDict>, bpm: Option<f64>, top: usize) -> PyResult<Bound<'py, PyList>> {
        let sc = scores_from_dict(scores)?;
        if analysis::has_nan(&sc) {
            return Err(pyo3::exceptions::PyTypeError::new_err("a NaN score: Python's sort order"));
        }
        let out = analysis::dj_genre(&sc, bpm, &self.0, top);
        let items = out.into_iter().map(|g| {
            let d = PyDict::new(py);
            d.set_item("genre", g.genre)?;
            d.set_item("score", g.score)?;
            if g.bpm_outside {
                d.set_item("note", "BPM outside usual range")?;
            }
            Ok(d)
        }).collect::<PyResult<Vec<_>>>()?;
        PyList::new(py, items)
    }
}

/// Python's round(x, ndigits), as the Rust code rounds (for checks).
#[pyfunction]
pub fn py_round(x: f64, ndigits: usize) -> f64 {
    analysis::np::py_round(x, ndigits)
}

/// analysis.fmt_time.
#[pyfunction]
pub fn fmt_time(sec: f64) -> String {
    analysis::fmt_time(sec)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    for f in [
        wrap_pyfunction!(cache_key, m)?, wrap_pyfunction!(cache_schema, m)?, wrap_pyfunction!(cache_recover, m)?,
        wrap_pyfunction!(cache_emb_get, m)?, wrap_pyfunction!(cache_deep_get, m)?, wrap_pyfunction!(cache_maest_get, m)?,
        wrap_pyfunction!(cache_emb_put, m)?, wrap_pyfunction!(cache_deep_put, m)?, wrap_pyfunction!(cache_prune, m)?,
        wrap_pyfunction!(py_json_dumps, m)?, wrap_pyfunction!(py_json_loads, m)?,
        wrap_pyfunction!(window_energy_db, m)?, wrap_pyfunction!(main_section_mask, m)?,
        wrap_pyfunction!(masked_rows_mean, m)?, wrap_pyfunction!(masked_mean, m)?, wrap_pyfunction!(mean_f32, m)?,
        wrap_pyfunction!(share_above, m)?, wrap_pyfunction!(energy_arc, m)?, wrap_pyfunction!(energy_curve, m)?,
        wrap_pyfunction!(label_scores, m)?, wrap_pyfunction!(top_styles, m)?, wrap_pyfunction!(py_round, m)?,
        wrap_pyfunction!(fmt_time, m)?,
    ] {
        m.add_function(f)?;
    }
    m.add_class::<GenreRules>()?;
    Ok(())
}
