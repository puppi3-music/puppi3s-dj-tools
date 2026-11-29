//! The bindings of crates/library's standalone.rs (docs/RUST.md stage 12a-2b-1): bands, _stretch, the Mix class and
//! scipy's nnls. Arrays come in as C-contiguous float32 (float64 for nnls) buffers and go back as bytearrays
//! (np.frombuffer); a value they don't take raises ValueError/TypeError, and standalone.py then runs its own code.

use crate::{f32_bytearray, read_f32, read_f32_shaped};
use library::standalone as s;
use pyo3::buffer::PyBuffer;
use crate::glue::{json_to_py, py_to_json};
use library::standalone_find as sf;
use pyo3::exceptions::{PyException, PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyBytes;

fn ve<E: std::fmt::Display>(e: E) -> PyErr {
    PyValueError::new_err(e.to_string())
}

fn frames(o: &Bound<'_, PyAny>) -> PyResult<s::Frames> {
    let (shape, data) = read_f32_shaped(o)?;
    if shape.len() != 2 {
        return Err(ve(format!("expected a 2-D array, not {}-D", shape.len())));
    }
    s::Frames::new(shape[0], shape[1], data).map_err(ve)
}

#[pyfunction]
fn standalone_bands(py: Python<'_>, mono: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let x = read_f32(mono)?;
    f32_bytearray(py, py.detach(|| s::bands(&x)).data)
}

#[pyfunction]
fn standalone_stretch(py: Python<'_>, o: &Bound<'_, PyAny>, speed: f64) -> PyResult<Py<PyAny>> {
    let o = frames(o)?;
    if !(speed > 0.0 && speed.is_finite()) || o.rows == 0 {
        return Err(ve("speed must be positive and the original not empty"));
    }
    f32_bytearray(py, py.detach(|| s::stretch(&o, speed)).data)
}

#[pyfunction]
fn standalone_nnls(py: Python<'_>, a: &Bound<'_, PyAny>, b: &Bound<'_, PyAny>) -> PyResult<(Vec<f64>, f64)> {
    let ab = PyBuffer::<f64>::get(a)?;
    let bb = PyBuffer::<f64>::get(b)?;
    if !ab.is_c_contiguous() || !bb.is_c_contiguous() || ab.shape().len() != 2 || bb.shape().len() != 1 {
        return Err(ve("expected a C-contiguous 2-D and 1-D float64 array"));
    }
    let (m, n) = (ab.shape()[0], ab.shape()[1]);
    let av = ab.to_vec(py)?;
    let bv = bb.to_vec(py)?;
    if bv.len() != m {
        return Err(ve("A and b differ in length"));
    }
    let cols: Vec<Vec<f64>> = (0..n).map(|j| (0..m).map(|i| av[i * n + j]).collect()).collect();
    py.detach(|| s::nnls_cols(&cols, &bv)).map_err(ve)
}

/// standalone.Mix's Rust half: built from the mix's (frames, 96) bands.
#[pyclass(name = "standalone_Mix", frozen)]
struct Mix(s::Mix);

#[pymethods]
impl Mix {
    #[new]
    fn new(py: Python<'_>, full: &Bound<'_, PyAny>) -> PyResult<Self> {
        let f = frames(full)?;
        if f.cols != s::NB || f.rows == 0 {
            return Err(ve("expected the mix's (frames, 96) bands"));
        }
        Ok(Mix(py.detach(|| s::Mix::new(&f))))
    }
    #[getter]
    fn keep<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, &self.0.keep.iter().map(|k| u8::from(*k)).collect::<Vec<u8>>())
    }
    #[getter]
    fn m(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        f32_bytearray(py, self.0.m.data.clone())
    }
    #[getter]
    fn w(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        f32_bytearray(py, self.0.w.clone())
    }
    fn logz(&self, py: Python<'_>, x: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let x = frames(x)?;
        f32_bytearray(py, py.detach(|| self.0.logz(&x)).map_err(ve)?.data)
    }
    fn locate(&self, py: Python<'_>, st: &Bound<'_, PyAny>, points: Vec<f64>) -> PyResult<Vec<(f64, f64)>> {
        let st = frames(st)?;
        if points.iter().any(|t| !(t.is_finite() && *t >= 0.0)) {
            return Err(ve("points must be finite seconds >= 0"));
        }
        py.detach(|| self.0.locate(&st, &points)).map_err(ve)
    }
    /// (score agree, score match, speed, offset, agree, span, need_span, ok, S as float32 bytes)
    #[allow(clippy::type_complexity)]
    fn line_up(&self, py: Python<'_>, o: &Bound<'_, PyAny>, own_bpm: f64, played_bpm: f64, a: f64, b: f64)
               -> PyResult<(f64, f64, f64, f64, f64, f64, f64, bool, Py<PyAny>)> {
        let o = frames(o)?;
        if o.rows == 0 || ![own_bpm, played_bpm, a, b].iter().all(|v| v.is_finite()) || own_bpm <= 0.0
            || played_bpm <= 0.0 || a < 0.0 {
            return Err(ve("an empty original, or BPMs/window it doesn't take"));
        }
        let r = py.detach(|| self.0.line_up(&o, own_bpm, played_bpm, (a, b))).map_err(ve)?;
        Ok((r.score.0, r.score.1, r.speed, r.offset, r.agree, r.span, r.need_span, r.ok, f32_bytearray(py, r.s.data)?))
    }
    fn frames(&self, py: Python<'_>, st: &Bound<'_, PyAny>, off: f64, x0: f64, x1: f64) -> PyResult<Py<PyAny>> {
        let st = frames(st)?;
        if ![off, x0, x1].iter().all(|v| v.is_finite()) {
            return Err(ve("times must be finite"));
        }
        f32_bytearray(py, self.0.frames(&st, off, x0, x1).data)
    }
    fn gains(&self, py: Python<'_>, x0: f64, x1: f64, parts: Vec<(Bound<'_, PyAny>, f64)>) -> PyResult<Vec<f64>> {
        if !(x0.is_finite() && x1.is_finite()) || parts.iter().any(|p| !p.1.is_finite()) {
            return Err(ve("times must be finite"));
        }
        let fs = parts.iter().map(|(a, _)| frames(a)).collect::<PyResult<Vec<_>>>()?;
        let ps: Vec<(&s::Frames, f64)> = fs.iter().zip(&parts).map(|(f, p)| (f, p.1)).collect();
        py.detach(|| self.0.gains(x0, x1, &ps)).map_err(ve)
    }
}

/// standalone.find's hooks back into Python (each takes the GIL only for its call).
struct FindHooks {
    load: Py<PyAny>,
    load_stems: Py<PyAny>,
    split: Py<PyAny>,
    grid: Py<PyAny>,
    say: Py<PyAny>,
}

fn f32_list(o: &Bound<'_, PyAny>) -> PyResult<Vec<Vec<f32>>> {
    o.try_iter()?.map(|x| read_f32(&x?)).collect()
}

impl sf::Hooks for FindHooks {
    type Error = PyErr;
    fn load(&self, path: &str) -> PyResult<Vec<f32>> {
        Python::attach(|py| read_f32(&self.load.bind(py).call1((path,))?))
    }
    fn load_stems(&self, path: &str) -> PyResult<Option<Vec<Vec<f32>>>> {
        Python::attach(|py| {
            let r = self.load_stems.bind(py).call1((path,))?;
            if r.is_none() { Ok(None) } else { f32_list(&r).map(Some) }
        })
    }
    fn split(&self, path: &str, t0: f64, t1: f64) -> PyResult<Vec<Vec<f32>>> {
        Python::attach(|py| f32_list(&self.split.bind(py).call1((path, t0, t1))?))
    }
    fn grid(&self, path: &str) -> PyResult<Option<(f64, f64)>> {
        Python::attach(|py| self.grid.bind(py).call1((path,))?.extract())
    }
    fn say(&self, msg: &str) -> PyResult<()> {
        Python::attach(|py| self.say.bind(py).call1((msg,)).map(|_| ()))
    }
    fn caught(&self, e: &PyErr) -> Option<String> {
        Python::attach(|py| e.is_instance_of::<PyException>(py).then(|| e.value(py).to_string()))
    }
    fn dup(&self, e: &PyErr) -> PyErr {
        Python::attach(|py| e.clone_ref(py))
    }
}

/// standalone.find from its tracks on (docs/RUST.md stage 12a-2b-2). NotImplemented: a report or mix it doesn't
/// take (nothing has run yet), and standalone.py runs its own.
#[pyfunction]
#[allow(clippy::too_many_arguments)]
fn standalone_find<'py>(py: Python<'py>, report: &Bound<'py, PyAny>, mono44: &Bound<'py, PyAny>, load: Py<PyAny>,
                        load_stems: Py<PyAny>, split: Py<PyAny>, grid: Py<PyAny>, say: Py<PyAny>, separate_missing: bool,
                        multi: bool, solo: bool, near_db: &Bound<'py, PyAny>, readers: usize, workers: usize,
                        consts: std::collections::HashMap<String, f64>)
                        -> PyResult<Bound<'py, PyAny>> {
    let ni = || Ok(py.NotImplemented().into_bound(py));
    let (Ok(rep), Ok(x), Ok(nd), Ok(ndj)) = (py_to_json(report), read_f32(mono44), near_db.extract::<f64>(), py_to_json(near_db))
    else { return ni() };
    // the rest of standalone.py's constants must be Rust's: one set otherwise runs the Python
    let fixed = [("GAP", sf::GAP as f64), ("STEADY_DB", sf::STEADY_DB), ("STEADY", sf::STEADY), ("PHRASE", sf::PHRASE as f64),
                 ("CONTEXT", sf::CONTEXT as f64), ("SOLO", sf::SOLO), ("REWORK_SHARE", sf::REWORK_SHARE),
                 ("REWORK_EQ", sf::REWORK_EQ), ("EQ_BANDS", sf::EQ_BANDS as f64), ("REWORK_STEM", sf::REWORK_STEM),
                 ("REWORK_STEM2", sf::REWORK_STEM2), ("STEM_HEARD", sf::STEM_HEARD), ("REWORK_OFF", sf::REWORK_OFF),
                 ("LEVEL_HEARD", sf::LEVEL_HEARD), ("PROBE", s::PROBE), ("BLOCKS", s::BLOCKS as f64)];
    let (Some(&min_bars), Some(&min_seconds)) = (consts.get("MIN_BARS"), consts.get("MIN_SECONDS")) else { return ni() };
    if fixed.iter().any(|(k, v)| consts.get(*k) != Some(v)) || min_bars.fract() != 0.0 {
        return ni();
    }
    let o = sf::FindOpts { separate_missing, multi, solo, near_db: nd, near_db_json: ndj, min_bars: min_bars as i64,
                           min_seconds, readers, workers };
    let h = FindHooks { load, load_stems, split, grid, say };
    match py.detach(|| sf::find(&rep, &x, &h, &o)) {
        Ok(Some(j)) => json_to_py(py, &j),
        Ok(None) => ni(),
        Err(sf::FindErr::Hook(e)) => Err(e),
        Err(sf::FindErr::Rust(s)) => Err(PyRuntimeError::new_err(format!("standalone pieces: {s}"))),
        Err(sf::FindErr::Cancelled) => Err(PyRuntimeError::new_err("standalone pieces: cancelled")),
    }
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(standalone_find, m)?)?;
    for f in [wrap_pyfunction!(standalone_bands, m)?, wrap_pyfunction!(standalone_stretch, m)?,
              wrap_pyfunction!(standalone_nnls, m)?] {
        m.add_function(f)?;
    }
    m.add_class::<Mix>()
}
