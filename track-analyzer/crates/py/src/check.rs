//! tracklist.check from the measurements on, and tracklist.summary (docs/RUST.md stage 12b-4): the library's rows,
//! the sound references (cache rows through crates/store, the tempo view's cache.db and version passed in directly),
//! the key fit, the per-track rows, _rejudge_genres (on stage 12b-3's groove_headline) and the terminal text.
//! `pool.measure` stays a hook into Python. Nothing is written to `result` before everything that can fail on a
//! value is worked out, so a TypeError leaves it as it was and tracklist.py runs its Python.

use crate::glue::{length_fn, store_err, GenreRules, PyCon};
use library::mixes as m;
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::{PyKeyError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyCFunction, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn te<E: std::fmt::Display>(e: E) -> PyErr {
    PyTypeError::new_err(e.to_string())
}

fn get<'py>(d: &Bound<'py, PyDict>, k: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
    d.get_item(k)
}

/// d.get(k), None when missing or None.
fn opt<'py>(d: &Bound<'py, PyDict>, k: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
    Ok(d.get_item(k)?.filter(|v| !v.is_none()))
}

fn num(o: &Bound<'_, PyAny>) -> PyResult<f64> {
    if o.is_instance_of::<PyFloat>() || (o.is_instance_of::<PyInt>() && !o.is_instance_of::<PyBool>()) {
        o.extract()
    } else {
        Err(te("not a number"))
    }
}

/// A truthy number (Python's `if x`), else None.
fn truthy_num(o: Option<Bound<'_, PyAny>>) -> PyResult<Option<f64>> {
    match o {
        Some(o) if o.is_truthy()? => num(&o).map(Some),
        _ => Ok(None),
    }
}

fn s(o: &Bound<'_, PyAny>) -> PyResult<String> {
    o.cast::<PyString>().map_err(te)?.extract()
}

fn py_min(a: f64, b: f64) -> f64 {
    if b < a { b } else { a }
}

fn py_max(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}

/// int(x) of a float (toward zero).
fn trunc(x: f64) -> PyResult<i64> {
    if !x.is_finite() {
        return Err(te("int() of a non-finite float"));
    }
    Ok(x.trunc() as i64)
}

/// seq[i0:i1] bounds with Python's slice rules.
fn slice(n: usize, i0: i64, i1: i64) -> (usize, usize) {
    let n = n as i64;
    let fix = |i: i64| if i < 0 { (i + n).max(0) } else { i.min(n) };
    let (a, b) = (fix(i0), fix(i1));
    (a as usize, b.max(a) as usize)
}

/// round_bpm(fold_bpm(x)).
fn round_bpm(x: Option<f64>) -> Option<i64> {
    analysis::round_bpm(x)
}

/// np.average(rows, axis=0, weights=w) of float32 rows: products in float64 added row after row, over numpy's
/// pairwise sum of the weights.
fn average_rows(rows: &[Vec<f32>], w: &[f64]) -> Vec<f64> {
    let mut acc: Vec<f64> = rows[0].iter().map(|&v| v as f64 * w[0]).collect();
    for (r, &wi) in rows.iter().zip(w).skip(1) {
        for (a, &v) in acc.iter_mut().zip(r) {
            *a += v as f64 * wi;
        }
    }
    let scl = m::np_sum(w);
    acc.iter_mut().for_each(|a| *a /= scl);
    acc
}

/// np.average(values, weights=w) of a 1-D list.
fn average(v: &[f64], w: &[f64]) -> f64 {
    let p: Vec<f64> = v.iter().zip(w).map(|(a, b)| a * b).collect();
    m::np_sum(&p) / m::np_sum(w)
}

/// mixing_effect of a float64 difference (numpy's stable argsort, NaN last).
fn mixing_f64(diff: &[f64], names: &[String], n: usize, min_change: f64) -> (Vec<String>, Vec<String>) {
    let mut order: Vec<usize> = (0..diff.len()).collect();
    order.sort_by(|&i, &j| match (diff[i].is_nan(), diff[j].is_nan()) {
        (true, true) => std::cmp::Ordering::Equal,
        (true, false) => std::cmp::Ordering::Greater,
        (false, true) => std::cmp::Ordering::Less,
        _ => diff[i].partial_cmp(&diff[j]).unwrap(),
    });
    let up = order.iter().rev().take(n).filter(|&&i| diff[i] >= min_change)
        .map(|&i| format!("{} +{:.2}", names[i], diff[i])).collect();
    let down = order.iter().take(n).filter(|&&i| diff[i] <= -min_change)
        .map(|&i| format!("{} {:.2}", names[i], diff[i])).collect();
    (up, down)
}

fn mixing_dict<'py>(py: Python<'py>, (up, down): (Vec<String>, Vec<String>)) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    if !up.is_empty() {
        d.set_item("up", up)?;
    }
    if !down.is_empty() {
        d.set_item("down", down)?;
    }
    Ok(d)
}

fn genre_list<'py>(py: Python<'py>, g: Vec<analysis::Genre>) -> PyResult<Bound<'py, PyList>> {
    let items = g.into_iter().map(|x| {
        let d = PyDict::new(py);
        d.set_item("genre", x.genre)?;
        d.set_item("score", x.score)?;
        if x.bpm_outside {
            d.set_item("note", "BPM outside usual range")?;
        }
        Ok(d)
    }).collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, items)
}

/// A library row: genre, camelot, {mood: value} (values as the database has them).
struct Row {
    genre: Py<PyAny>,
    camelot: Py<PyAny>,
    mood: Vec<(String, Py<PyAny>)>,
}

fn value(py: Python<'_>, v: m::Value) -> PyResult<Py<PyAny>> {
    use m::Value as V;
    Ok(match v {
        V::Null => py.None(),
        V::Integer(i) => i.into_pyobject(py)?.into_any().unbind(),
        V::Real(f) => f.into_pyobject(py)?.into_any().unbind(),
        V::Text(t) => t.into_pyobject(py)?.into_any().unbind(),
        V::Blob(_) => return Err(te("a blob in the library")),
    })
}

fn library(py: Python<'_>, db: &Path, moods: &[String], paths: &[String]) -> PyResult<HashMap<String, Row>> {
    let rows = m::library_at(db, moods, paths).map_err(|e| pyo3::exceptions::PyRuntimeError::new_err(e.to_string()))?;
    let mut out = HashMap::new();
    for (p, r) in paths.iter().zip(rows) {
        let Some(vals) = r else { continue };
        let mut it = vals.into_iter();
        let genre = value(py, it.next().unwrap())?;
        let camelot = value(py, it.next().unwrap())?;
        let mut mood = vec![];
        for (mn, v) in moods.iter().zip(it) {
            if !matches!(v, m::Value::Null) {
                mood.push((mn.clone(), value(py, v)?));
            }
        }
        out.insert(p.clone(), Row { genre, camelot, mood });
    }
    Ok(out)
}

fn mood_dict<'py>(py: Python<'py>, mood: &[(String, Py<PyAny>)]) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    for (k, v) in mood {
        d.set_item(k, v.bind(py))?;
    }
    Ok(d)
}

/// A placed play.
struct P<'py> {
    d: Bound<'py, PyDict>,
    rec_start: f64,
    rec_end: f64,
    next_start: f64,
    bpm: Option<f64>,
    key: Option<(String, String)>,
    path: Option<String>,
    played_bpm: Option<i64>,
    speed: Option<f64>,
    camelot: Option<String>,
    off_key: Option<String>,
    own: Option<Row>,
    view: Option<Row>,
    view_bpm: Option<f64>,
    native_acts: Option<Vec<f32>>,
    view_acts: Option<Vec<f32>>,
    heard: Option<String>,
}

impl P<'_> {
    fn window(&self, lag: f64) -> (f64, f64) {
        m::window(self.rec_start, self.rec_end, self.next_start, lag)
    }
    fn slot(&self, lag: f64) -> (f64, f64) {
        m::slot(self.rec_start, self.rec_end, self.next_start, lag)
    }
}

fn placed<'py>(list: &Bound<'py, PyAny>) -> PyResult<Vec<P<'py>>> {
    let mut out = vec![];
    for d in list.try_iter()? {
        let d = d?.cast_into::<PyDict>().map_err(te)?;
        let f = |k: &str| -> PyResult<f64> { num(&get(&d, k)?.ok_or_else(|| te(k))?) };
        let key = match opt(&d, "key")? {
            Some(k) if k.is_truthy()? => {
                let (a, b): (Bound<'_, PyAny>, Bound<'_, PyAny>) = k.cast::<PyTuple>().map_err(te)?.extract()?;
                Some((s(&a)?, s(&b)?))
            }
            _ => None,
        };
        let path = match opt(&d, "path")? {
            Some(p) if p.is_truthy()? => Some(s(&p)?),
            _ => None,
        };
        out.push(P {
            rec_start: f("rec_start")?, rec_end: f("rec_end")?, next_start: f("next_start")?,
            bpm: truthy_num(get(&d, "bpm")?)?, key, path, d,
            played_bpm: None, speed: None, camelot: None, off_key: None, own: None, view: None, view_bpm: None,
            native_acts: None, view_acts: None, heard: None,
        });
    }
    Ok(out)
}

/// What check needs from tracklist.py and analysis (tracklist._check_env).
struct Env<'py> {
    e: Bound<'py, PyDict>,
}

impl<'py> Env<'py> {
    fn item(&self, k: &str) -> PyResult<Bound<'py, PyAny>> {
        self.e.get_item(k)?.ok_or_else(|| PyKeyError::new_err(k.to_owned()))
    }
    fn f(&self, k: &str) -> PyResult<f64> {
        num(&self.item(k)?)
    }
    fn st(&self, k: &str) -> PyResult<String> {
        s(&self.item(k)?)
    }
    fn strings(&self, k: &str) -> PyResult<Vec<String>> {
        self.item(k)?.extract()
    }
    /// A value the env gives as a callable, so it is only worked out when needed.
    fn lazy(&self, k: &str) -> PyResult<Bound<'py, PyAny>> {
        self.item(k)?.call0()
    }
}

/// analysis.cache_get's styles on a connection (`with con:` commits), or None.
fn cache_styles(con: &Bound<'_, PyAny>, path: &str, version: &str, length: &Bound<'_, PyAny>) -> PyResult<Option<Vec<f32>>> {
    let row = store::emb_get(&mut PyCon(con.clone()), path, version, &mut length_fn(length)).map_err(store_err);
    match row {
        Ok(row) => {
            con.call_method0("commit")?;
            Ok(row.map(|(_, _, st)| st.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()))
        }
        Err(e) => {
            con.call_method0("rollback")?;
            Err(e)
        }
    }
}

fn exists(p: &str) -> bool {
    Path::new(p).exists()
}

/// _sound_references: native_acts from the normal cache; with a tempo view near the mix's tempo, the view's rows
/// and its cache's acts.
fn sound_references<'py>(py: Python<'py>, env: &Env<'py>, ps: &mut [P<'py>]) -> PyResult<()> {
    let version = env.st("cache_version")?;
    let recover = env.item("recover_length")?;
    let mut con = None;
    for p in ps.iter_mut() {
        let Some(path) = p.path.clone().filter(|p| exists(p)) else { continue };
        if con.is_none() {
            con = Some(env.lazy("db")?);
        }
        let key = library::mixtools::posix_str(&path);
        let length = PyCFunction::new_closure(py, None, None, {
            let recover = recover.clone().unbind();
            let key = key.clone();
            move |a: &Bound<'_, PyTuple>, _k: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
                Ok(recover.bind(a.py()).call1((key.as_str(),))?.unbind())
            }
        })?;
        if let Some(st) = cache_styles(con.as_ref().unwrap(), &key, &version, length.as_any())? {
            p.native_acts = Some(st);
        }
    }
    let played: Vec<f64> = ps.iter().filter_map(|p| p.played_bpm.map(|b| b as f64)).collect();
    if played.is_empty() {
        return Ok(());
    }
    let bpm = analysis::groove::median(&played);
    let home = PathBuf::from(env.st("home")?);
    let near: Vec<f64> = m::views(&home).into_iter().filter(|v| (v - bpm).abs() <= 3.0).collect();
    let Some(&first) = near.first() else { return Ok(()) };
    let view = near.iter().copied().fold(first, |best, v| if (v - bpm).abs() < (best - bpm).abs() { v } else { best });
    let vh = home.join(format!("at-{}", m::fmt_g(view)));
    let moods = env.strings("moods")?;
    let paths: Vec<String> = ps.iter().filter_map(|p| p.path.clone()).collect();
    let mut rows = library(py, &vh.join("collection.db"), &moods, &paths)?;
    let near_view = |p: &P<'_>| (p.played_bpm.map_or(bpm, |b| b as f64) - view).abs() <= 3.0;
    for p in ps.iter_mut() {
        if let Some(path) = &p.path {
            if rows.contains_key(path) && near_view(p) {
                p.view = rows.remove(path).or_else(|| None);
                p.view_bpm = Some(view);
                // a path listed twice: each play gets the row
                if let Some(r) = &p.view {
                    rows.insert(path.clone(), Row { genre: r.genre.clone_ref(py), camelot: r.camelot.clone_ref(py),
                        mood: r.mood.iter().map(|(k, v)| (k.clone(), v.clone_ref(py))).collect() });
                }
            }
        }
    }
    let wanted: Vec<usize> = (0..ps.len()).filter(|&i| ps[i].native_acts.is_some() && near_view(&ps[i])).collect();
    if wanted.is_empty() {
        return Ok(());
    }
    // the view's cache.db and version, as tempo.use_view names them, opened as analysis._db opens a cache
    let version = format!("{}|tempo-{}|{}", env.st("base_cache_version")?, m::fmt_g(view), env.st("view_stretch")?);
    let stretch = m::view_stretch(&vh.join("collection.db"), view);
    let con = py.import("sqlite3")?.call_method("connect", (vh.join("cache.db"),), Some(&[("timeout", 60)].into_py_dict(py)?))?;
    let out = (|| -> PyResult<()> {
        store::ensure_schema(&mut PyCon(con.clone()), &version).map_err(store_err)?;
        let audio_length = env.item("audio_length")?;
        for i in wanted {
            let key = library::mixtools::posix_str(ps[i].path.as_ref().unwrap());
            let ratio = stretch.get(&key).copied().unwrap_or(1.0);
            let length = PyCFunction::new_closure(py, None, None, {
                let audio_length = audio_length.clone().unbind();
                let key = key.clone();
                move |a: &Bound<'_, PyTuple>, _k: Option<&Bound<'_, PyDict>>| -> PyResult<Option<f64>> {
                    let l: Option<f64> = audio_length.bind(a.py()).call1((key.as_str(),))?.extract()?;
                    Ok(l.map(|l| l / ratio))
                }
            })?;
            if let Some(st) = cache_styles(&con, &key, &version, length.as_any())? {
                ps[i].view_acts = Some(st);
                ps[i].view_bpm = Some(view);
            }
        }
        Ok(())
    })();
    con.call_method0("close")?;
    out
}

use pyo3::types::IntoPyDict;

/// pool.measure(jobs, meter) with a meter n -> text.
fn measure<'py>(py: Python<'py>, pool: &Bound<'py, PyAny>, jobs: Vec<Bound<'py, PyTuple>>,
                meter: impl Fn(usize) -> String + Send + Sync + 'static) -> PyResult<Vec<Bound<'py, PyAny>>> {
    let meter = PyCFunction::new_closure(py, None, None, move |a: &Bound<'_, PyTuple>, _k: Option<&Bound<'_, PyDict>>| -> PyResult<String> {
        Ok(meter(a.get_item(0)?.extract()?))
    })?;
    pool.call_method1("measure", (PyList::new(py, jobs)?, meter))?.try_iter()?.collect()
}

struct Acts {
    rows: usize,
    cols: usize,
    data: Vec<f32>,
}

impl Acts {
    /// tracklist._acts.
    fn mean(&self, duration: f64, a: f64, b: f64) -> PyResult<Vec<f32>> {
        let n = self.rows as f64;
        let i0 = trunc(a / duration * n)?;
        let i1 = trunc(b / duration * n)?.max(i0 + 1);
        let (lo, hi) = slice(self.rows, i0, i1);
        Ok(analysis::np::mean_rows_f32((lo..hi).map(|r| &self.data[r * self.cols..(r + 1) * self.cols]), self.cols))
    }
}

fn read_acts(o: &Bound<'_, PyAny>) -> PyResult<Acts> {
    let buf = PyBuffer::<f32>::get(o).map_err(te)?;
    if !buf.is_c_contiguous() || buf.dimensions() != 2 {
        return Err(te("acts: a C-ordered 2-D float32 array"));
    }
    let sh = buf.shape().to_vec();
    Ok(Acts { rows: sh[0], cols: sh[1], data: buf.to_vec(o.py())? })
}

/// The mean of a 1-D float32 or float64 array (a mood patch), as numpy's x.mean().
fn patch_mean(o: &Bound<'_, PyAny>, duration: f64, a: f64, b: f64) -> PyResult<f64> {
    let (v64, v32) = if let Ok(buf) = PyBuffer::<f32>::get(o) {
        if !buf.is_c_contiguous() || buf.dimensions() != 1 { return Err(te("a mood patch: 1-D")) }
        (None, Some(buf.to_vec(o.py())?))
    } else if let Ok(buf) = PyBuffer::<f64>::get(o) {
        if !buf.is_c_contiguous() || buf.dimensions() != 1 { return Err(te("a mood patch: 1-D")) }
        (Some(buf.to_vec(o.py())?), None)
    } else {
        return Err(te("a mood patch: float32 or float64"));
    };
    let n = v64.as_ref().map_or_else(|| v32.as_ref().unwrap().len(), |v| v.len());
    let i0 = trunc(a / duration * n as f64)?;
    let i1 = trunc(b / duration * n as f64)?.max(i0 + 1);
    let (lo, hi) = slice(n, i0, i1);
    let mean = match (v64, v32) {
        (Some(v), _) => {
            let x = &v[lo..hi];
            if x.len() > analysis::np::NUMPY_BUFSIZE { return Err(te("a long patch")) }
            m::np_sum(x) / x.len() as f64
        }
        (_, Some(v)) => analysis::np::mean_f32(&v[lo..hi]) as f64,
        _ => unreachable!(),
    };
    Ok(analysis::np::py_round(mean, 3))
}

/// The styles' indexes for the psy and juke holds (tracklist.corrected).
struct Hold {
    classes: Vec<String>,
    label_classes: Vec<String>,
    groups: Vec<Vec<usize>>,
    gate: f64,
    names: Vec<String>,
}

impl Hold {
    fn new(env: &Env<'_>) -> PyResult<Self> {
        let classes: Vec<String> = env.lazy("classes")?.extract()?;
        let groups = ["psy_styles", "juke_styles"].iter().map(|k| {
            Ok(env.strings(k)?.iter().filter_map(|s| classes.iter().position(|c| c == s)).collect())
        }).collect::<PyResult<Vec<Vec<usize>>>>()?;
        Ok(Hold { label_classes: env.lazy("label_classes")?.extract()?, names: env.lazy("style_names")?.extract()?,
                  gate: env.f("psy_gate")?, groups, classes })
    }

    /// corrected(heard, p)[0].
    fn fixed(&self, heard: Vec<f32>, native: Option<&Vec<f32>>) -> PyResult<Vec<f32>> {
        let Some(native) = native else { return Ok(heard) };
        if native.len() != heard.len() || heard.len() != self.classes.len() {
            return Err(te("acts and the style classes differ in length"));
        }
        Ok(m::hold(&heard, native, &self.groups, self.gate))
    }

    /// label_scores(x) of EffNet's means alone: {class: score} in the classes' order.
    fn scores(&self, x: impl Iterator<Item = f64>) -> PyResult<Vec<(String, f64)>> {
        let mut out: Vec<(String, f64)> = vec![];
        for (c, v) in self.label_classes.iter().zip(x) {
            match out.iter_mut().find(|(k, _)| k == c) {
                Some(e) => e.1 = v,
                None => out.push((c.clone(), v)),
            }
        }
        if analysis::has_nan(&out) {
            return Err(te("a NaN score: Python's sort order"));
        }
        Ok(out)
    }
}

fn basis(corrected: bool) -> &'static str {
    if corrected { "as heard, psy and juke held to 1.5x the track's own-tempo level" }
    else { "as heard; scan the track to hold back the models' psy-at-speed habit" }
}

/// tracklist.check after `place`: placed (non-empty) is place's list; start the recording's start as text.
#[pyfunction]
#[pyo3(signature = (result, placed_list, pool, acts, scores, duration, history, start, moods, env))]
#[allow(clippy::too_many_arguments)]
fn mixes_check<'py>(py: Python<'py>, result: &Bound<'py, PyDict>, placed_list: &Bound<'py, PyAny>, pool: &Bound<'py, PyAny>,
                    acts: Option<&Bound<'py, PyAny>>, scores: Option<&Bound<'py, PyAny>>, duration: f64, history: &str,
                    start: &str, moods: Option<&Bound<'py, PyDict>>, env: &Bound<'py, PyDict>) -> PyResult<()> {
    let env = Env { e: env.clone() };
    let acts = match acts { Some(a) if !a.is_none() => Some(read_acts(a)?), _ => None };
    let scores = match scores {
        Some(o) if o.is_truthy()? => Some(crate::glue::scores_from_dict(o.cast::<PyDict>().map_err(te)?).map_err(te)?),
        _ => None,
    };
    let rules_b = env.lazy("rules")?.cast_into::<GenreRules>().map_err(te)?;
    let rules = rules_b.borrow();
    let mut ps = placed(placed_list)?;
    let (min_main, lags) = (env.f("min_main")?, env.item("lags")?.extract::<Vec<i64>>()?);
    let (bpm_lo, bpm_hi) = (env.f("bpm_min")?, env.f("bpm_max")?);
    let mood_names = env.strings("moods")?;
    let paths: Vec<String> = ps.iter().filter_map(|p| p.path.clone()).collect();
    let mut lib = match opt(&env.e, "library_db")? {
        Some(db) => library(py, Path::new(&s(&db)?), &mood_names, &paths)?,
        None => HashMap::new(),
    };

    // the tempo each was played at
    let timed: Vec<usize> = (0..ps.len()).filter(|&i| ps[i].bpm.is_some() && {
        let (a, b) = ps[i].window(0.0);
        b - a >= min_main
    }).collect();
    let jobs = timed.iter().map(|&i| {
        let (a, b) = ps[i].window(0.0);
        PyTuple::new(py, [a.into_pyobject(py)?.into_any(), b.into_pyobject(py)?.into_any(),
                          PyBool::new(py, true).to_owned().into_any(), PyBool::new(py, false).to_owned().into_any()])
    }).collect::<PyResult<Vec<_>>>()?;
    let nt = timed.len();
    let got = measure(py, pool, jobs, move |n| format!("  tempo played: {n}/{nt} tracks"))?;
    for (&i, mm) in timed.iter().zip(&got) {
        let mm = mm.cast::<PyDict>().map_err(te)?;
        if let Some(b) = get(mm, "bpm")? {
            let b = num(&b)?;
            if b.is_nan() {
                return Err(te("a NaN BPM"));
            }
            let p = &mut ps[i];
            p.played_bpm = round_bpm(Some(analysis::fold_bpm(b, bpm_lo, bpm_hi)));
            p.speed = m::speed(p.played_bpm.map(|b| b as f64), p.bpm);
        }
    }
    for p in ps.iter_mut() {
        p.camelot = p.key.as_ref().and_then(|(k, sc)| m::camelot(k, sc));
        p.off_key = m::off_key(p.key.as_ref().map(|(a, b)| (a.as_str(), b.as_str())), p.speed.filter(|s| *s != 0.0)).map_err(te)?;
        if let Some(path) = &p.path {
            if let Some(r) = lib.get(path) {
                p.own = Some(Row { genre: r.genre.clone_ref(py), camelot: r.camelot.clone_ref(py),
                                   mood: r.mood.iter().map(|(k, v)| (k.clone(), v.clone_ref(py))).collect() });
            }
        }
    }
    lib.clear();
    sound_references(py, &env, &mut ps)?;

    // _fit_keys
    let cells: Vec<(usize, i64)> = ps.iter().enumerate().flat_map(|(i, p)| lags.iter().map(move |&l| (i, l)).filter(move |_| p.key.is_some()))
        .filter(|&(i, l)| { let (a, b) = ps[i].window(l as f64); b - a >= min_main }).collect();
    let mut last: Vec<(usize, usize)> = vec![]; // (track, index of its last cell), in first-seen order
    for (k, &(i, _)) in cells.iter().enumerate() {
        match last.iter_mut().find(|(t, _)| *t == i) { Some(e) => e.1 = k, None => last.push((i, k)) }
    }
    let lasts: Vec<usize> = last.iter().map(|e| e.1).collect();
    let (n_tracks, n_cells) = (lasts.len(), cells.len());
    let jobs = cells.iter().map(|&(i, l)| {
        let (a, b) = ps[i].window(l as f64);
        PyTuple::new(py, [a.into_pyobject(py)?.into_any(), b.into_pyobject(py)?.into_any(),
                          PyBool::new(py, false).to_owned().into_any(), PyString::new(py, "cnn").into_any()])
    }).collect::<PyResult<Vec<_>>>()?;
    let got = measure(py, pool, jobs, move |n| format!("  matching keys: {}/{n_tracks} tracks ({n}/{n_cells} stretches)",
                                                       lasts.iter().filter(|&&k| k < n).count()))?;
    let mut heard: Vec<((usize, i64), Option<String>)> = vec![];
    for (&cell, mm) in cells.iter().zip(&got) {
        let v = mm.get_item("cnn_camelot")?;
        let v = if v.is_none() { None } else { Some(s(&v)?) };
        match heard.iter_mut().find(|(c, _)| *c == cell) { Some(e) => e.1 = v, None => heard.push((cell, v)) }
    }
    let kl = m::pick_keylock(&ps.iter().map(|p| (p.camelot.clone(), p.off_key.clone())).collect::<Vec<_>>(), &heard);
    let lag = kl.lag;
    for (i, p) in ps.iter_mut().enumerate() {
        if let Some((_, v)) = heard.iter().find(|(c, _)| *c == (i, lag)) {
            p.heard = v.clone();
        }
    }
    let hold = match &acts { Some(a) if a.rows > 0 => Some(Hold::new(&env)?), _ => None };
    let have_model = hold.is_some();

    // the per-track rows
    let tracks = PyList::empty(py);
    let mut kinput = vec![];
    for (n, p) in ps.iter().enumerate() {
        let (a, b) = p.window(lag as f64);
        let t = PyDict::new(py);
        t.set_item("n", n + 1)?;
        t.set_item("start", m::fmt_time(p.rec_start).map_err(te)?)?;
        t.set_item("deck", get(&p.d, "deck")?.ok_or_else(|| PyKeyError::new_err("deck"))?)?;
        t.set_item("artist", opt(&p.d, "artist")?)?;
        t.set_item("title", opt(&p.d, "title")?)?;
        t.set_item("judged_on", format!("{}-{}", m::fmt_time(a).map_err(te)?, m::fmt_time(b).map_err(te)?))?;
        let own = round_bpm(p.bpm);
        if let Some(o) = own.filter(|o| *o != 0) {
            t.set_item("bpm", o)?;
        }
        if let Some(pb) = p.played_bpm.filter(|b| *b != 0) {
            t.set_item("played_bpm", pb)?;
        }
        if let Some(sp) = p.speed.filter(|s| *s != 0.0) {
            t.set_item("speed", format!("{:+.0}%", (sp - 1.0) * 100.0))?;
        }
        if let Some((k, sc)) = &p.key {
            t.set_item("key", format!("{k} {sc}"))?;
            t.set_item("camelot", &p.camelot)?;
        }
        let mut check = None;
        if let Some(h) = p.heard.as_ref().filter(|h| !h.is_empty()) {
            t.set_item("heard_camelot", h)?;
            let (expected, c) = m::key_check(&kl.verdict, p.camelot.as_deref(), p.off_key.as_deref(), h).map_err(te)?;
            if let Some(expected) = expected {
                t.set_item("expected_camelot", expected)?;
            }
            t.set_item("key_check", &c)?;
            check = Some(c);
        }
        kinput.push((p.heard.clone().filter(|h| !h.is_empty()), check));
        if let Some(own) = &p.own {
            if own.genre.bind(py).is_truthy()? {
                t.set_item("library_genre", own.genre.bind(py))?;
            }
            if own.camelot.bind(py).is_truthy()? {
                t.set_item("library_camelot", own.camelot.bind(py))?;
            }
        }
        if let Some(md) = moods.filter(|d| !d.is_empty()) {
            if b - a >= min_main {
                let hm = PyDict::new(py);
                for (k, patch) in md.iter() {
                    hm.set_item(k, patch_mean(&patch, duration, a, b)?)?;
                }
                t.set_item("heard_mood", hm)?;
            }
        }
        if let Some(own) = p.own.as_ref().filter(|o| !o.mood.is_empty()) {
            t.set_item("own_mood", mood_dict(py, &own.mood)?)?;
        }
        if let Some(v) = &p.view {
            t.set_item("view_bpm", p.view_bpm)?;
            if !v.mood.is_empty() {
                t.set_item("view_mood", mood_dict(py, &v.mood)?)?;
            }
            if v.genre.bind(py).is_truthy()? {
                t.set_item("view_genre", v.genre.bind(py))?;
            }
        }
        if let Some(path) = &p.path {
            t.set_item("path", path)?;
        }
        if let (Some(h), Some(acts)) = (&hold, &acts) {
            if b - a >= min_main {
                let heard = acts.mean(duration, a, b)?;
                let bpm = p.played_bpm.filter(|b| *b != 0).or(own.filter(|o| *o != 0)).map(|b| b as f64);
                let g = analysis::dj_genre(&h.scores(heard.iter().map(|&v| v as f64))?, bpm, &rules.0, 1);
                if let Some(g) = g.first() {
                    t.set_item("genre_uncorrected", &g.genre)?;
                }
                let fixed = h.fixed(heard.clone(), p.native_acts.as_ref())?;
                let g = analysis::dj_genre(&h.scores(fixed.iter().map(|&v| v as f64))?, bpm, &rules.0, 1);
                if let Some(g) = g.first() {
                    t.set_item("genre", &g.genre)?;
                    t.set_item("genre_basis", basis(p.native_acts.is_some()))?;
                }
                if let Some(va) = &p.view_acts {
                    if va.len() != heard.len() || heard.len() != h.names.len() {
                        return Err(te("view acts and the style names differ in length"));
                    }
                    let diff: Vec<f32> = heard.iter().zip(va).map(|(x, y)| x - y).collect();
                    t.set_item("mixing", mixing_dict(py, m::mixing_effect(&diff, &h.names, 3, 0.05))?)?;
                }
            }
        }
        tracks.append(t)?;
    }
    let _ = have_model;
    let ks = m::key_summary(&kinput, &kl.verdict).map_err(te)?;
    for (t, step) in tracks.iter().zip(&ks.transitions) {
        if let Some(step) = step {
            t.set_item("transition", step)?;
        }
    }
    let keylock = PyDict::new(py);
    keylock.set_item("verdict", &kl.verdict)?;
    keylock.set_item("matches_with_keylock_on", kl.on)?;
    keylock.set_item("matches_with_keylock_off", kl.off)?;
    keylock.set_item("blend_lag_seconds", kl.lag)?;
    let per = PyDict::new(py);
    for (l, n) in &kl.per_lag {
        per.set_item(l.to_string(), n)?;
    }
    keylock.set_item("matches_per_lag", per)?;
    keylock.set_item("basis", &ks.basis)?;
    keylock.set_item("summary", &ks.summary)?;
    let transitions = PyDict::new(py);
    for (k, n) in &ks.counts {
        transitions.set_item(k, n)?;
    }
    // _overlap_share
    let cells_n = trunc(duration)? + 1;
    if cells_n <= 0 {
        return Err(te("a negative duration"));
    }
    let mut grid = vec![0i8; cells_n as usize];
    for p in &ps {
        let (lo, hi) = slice(grid.len(), trunc(p.rec_start)?, trunc(p.rec_end)?);
        grid[lo..hi].iter_mut().for_each(|g| *g = g.wrapping_add(1));
    }
    let share = grid.iter().filter(|&&g| g >= 2).count() as f64 / grid.len() as f64;
    let report = PyDict::new(py);
    report.set_item("history", history)?;
    report.set_item("recording_start", start)?;
    report.set_item("keylock", keylock)?;
    report.set_item("overlap_share", analysis::np::py_round(share, 2))?;
    report.set_item("key_model", "cnn")?;
    report.set_item("tracks", tracks)?;
    report.set_item("transitions", transitions)?;

    let rejudge = match (&acts, &hold) {
        (Some(acts), Some(h)) => rejudge(py, result, &ps, acts, h, &rules, scores.as_deref(), duration, lag as f64, &env)?,
        _ => None,
    };
    result.set_item("tracklist", report)?;
    if let Some(r) = rejudge {
        r.write(py, result, &rules_b)?;
    }
    Ok(())
}

/// _rejudge_genres' values, all worked out before the first write.
struct Rejudge<'py> {
    uncorrected: Bound<'py, PyAny>,
    capped: Vec<(String, f64)>,
    dj: Vec<analysis::Genre>,
    played_bpm: Option<i64>,
    gated: f64,
    mixing: Option<(Vec<String>, Vec<String>)>,
    segs: Vec<(Bound<'py, PyDict>, Vec<Bound<'py, PyAny>>, Option<String>)>,
}

#[allow(clippy::too_many_arguments)]
fn rejudge<'py>(py: Python<'py>, result: &Bound<'py, PyDict>, ps: &[P<'py>], acts: &Acts, h: &Hold, rules: &GenreRules,
                scores: Option<&[(String, f64)]>, duration: f64, lag: f64, env: &Env<'py>) -> PyResult<Option<Rejudge<'py>>> {
    let speeds: Vec<f64> = ps.iter().filter_map(|p| p.speed.filter(|s| *s != 0.0)).collect();
    if speeds.is_empty() || (analysis::groove::median(&speeds) - 1.0).abs() <= env.f("speed_genre")? {
        return Ok(None);
    }
    let min_main = env.f("min_main")?;
    let (mut fixed, mut diffs, mut dw, mut weights, mut bv, mut bw, mut scanned) = (vec![], vec![], vec![], vec![], vec![], vec![], 0.0);
    for p in ps {
        let (a, b) = p.slot(lag);
        if b - a < min_main {
            continue;
        }
        let span = b - a;
        let heard = acts.mean(duration, a, b)?;
        fixed.push(h.fixed(heard.clone(), p.native_acts.as_ref())?);
        weights.push(span);
        scanned += if p.native_acts.is_some() { span } else { 0.0 };
        if let Some(v) = p.played_bpm.filter(|b| *b != 0).map(|b| b as f64).or(p.bpm) {
            bv.push(v);
            bw.push(span);
        }
        if let Some(va) = &p.view_acts {
            if va.len() != heard.len() {
                return Err(te("view acts differ in length"));
            }
            diffs.push(heard.iter().zip(va).map(|(x, y)| x - y).collect::<Vec<f32>>());
            dw.push(span);
        }
    }
    if fixed.is_empty() {
        return Ok(None);
    }
    let played_bpm = if bv.is_empty() { None } else { round_bpm(Some(average(&bv, &bw))) };
    let pb = played_bpm.map(|b| b as f64);
    let uncorrected = match scores {
        Some(sc) => {
            if analysis::has_nan(sc) {
                return Err(te("a NaN score: Python's sort order"));
            }
            let gb = match get(result, "genre_basis")? {
                Some(g) => opt(g.cast::<PyDict>().map_err(te)?, "bpm")?.map(|b| num(&b)).transpose()?,
                None => None,
            };
            genre_list(py, analysis::dj_genre(sc, gb, &rules.0, 3))?.into_any()
        }
        None => get(result, "dj_genre")?.unwrap_or_else(|| py.None().into_bound(py)),
    };
    let capped = h.scores(average_rows(&fixed, &weights).into_iter())?;
    let dj = analysis::dj_genre(&capped, pb, &rules.0, 3);
    let gated = scanned / weights.iter().sum::<f64>();
    let mixing = if diffs.is_empty() { None } else {
        if diffs[0].len() != h.names.len() {
            return Err(te("view acts and the style names differ in length"));
        }
        Some(mixing_f64(&average_rows(&diffs, &dw), &h.names, 5, 0.03))
    };
    let mut segs = vec![];
    if let Some(tl) = get(result, "timeline")? {
        for seg in tl.try_iter()? {
            let seg = seg?.cast_into::<PyDict>().map_err(te)?;
            let a = m::seconds(&s(&seg.get_item("start")?.ok_or_else(|| PyKeyError::new_err("start"))?)?).map_err(te)?;
            let b = m::seconds(&s(&seg.get_item("end")?.ok_or_else(|| PyKeyError::new_err("end"))?)?).map_err(te)?;
            let mut here: Vec<(f64, &P<'_>)> = ps.iter().map(|p| {
                let (s0, s1) = p.slot(lag);
                (py_min(b, s1) - py_max(a, s0), p)
            }).filter(|(t, _)| *t > 0.0).collect();
            if here.is_empty() {
                continue;
            }
            here.sort_by(|x, y| y.0.partial_cmp(&x.0).unwrap());
            let names = here.iter().map(|(_, p)| -> PyResult<Bound<'py, PyAny>> {
                match get(&p.d, "title")? {
                    Some(t) if t.is_truthy()? => Ok(t),
                    _ => Ok(PyString::new(py, &stem(p.path.as_deref().unwrap_or(""))).into_any()),
                }
            }).collect::<PyResult<Vec<_>>>()?;
            let main = here[0].1;
            let bpm = match truthy_num(get(&seg, "bpm")?)? {
                Some(b) => Some(b),
                None => main.played_bpm.filter(|b| *b != 0).map(|b| b as f64),
            };
            let fixed = h.fixed(acts.mean(duration, a, b)?, main.native_acts.as_ref())?;
            let g = analysis::dj_genre(&h.scores(fixed.iter().map(|&v| v as f64))?, bpm, &rules.0, 1);
            let cur = opt(&seg, "dj_genre")?;
            let new = match (g.first(), &cur) {
                (Some(g), Some(c)) if c.cast::<PyString>().is_ok_and(|c| c.to_str().is_ok_and(|c| c == g.genre)) => None,
                (Some(g), _) => Some(g.genre.clone()),
                (None, _) => None,
            };
            segs.push((seg, names, new));
        }
    }
    Ok(Some(Rejudge { uncorrected, capped, dj, played_bpm, gated, mixing, segs }))
}

/// Path(p).stem.
fn stem(p: &str) -> String {
    let p = library::mixtools::posix_str(p);
    let name = if p == "." || p == "/" || p == "//" { "" } else { p.rsplit('/').next().unwrap_or("") };
    match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => name[..i].to_owned(),
        _ => name.to_owned(),
    }
}

impl<'py> Rejudge<'py> {
    fn write(self, py: Python<'py>, result: &Bound<'py, PyDict>, rules: &Bound<'py, GenreRules>) -> PyResult<()> {
        result.set_item("dj_genre_uncorrected", &self.uncorrected)?;
        result.set_item("dj_genre", genre_list(py, self.dj)?)?;
        let capped = PyDict::new(py);
        for (k, v) in &self.capped {
            capped.set_item(k, v)?;
        }
        let pb = self.played_bpm.map(|b| b as f64);
        // then the measured groove checks what the cap left (stage 12b-3's Rust; Python's on a value it doesn't take)
        match crate::groove::groove_headline(py, result, Some(capped.as_any()), pb, rules.borrow()) {
            Err(e) if e.is_instance_of::<PyTypeError>(py) => {
                let kw = [("python", true)].into_py_dict(py)?;
                py.import("dj_track_analyzer.analysis")?.getattr("groove_headline")?
                    .call((result, &capped, self.played_bpm), Some(&kw))?;
            }
            r => r?,
        }
        let limited = match get(result, "discogs_styles_adjusted")? {
            Some(v) if v.is_truthy()? => v,
            _ => crate::glue::top_styles(py, &capped, 5, 0.05)?.into_any(),
        };
        result.set_item("discogs_styles_limited", limited)?;
        let gb = PyDict::new(py);
        if let Some(old) = get(result, "genre_basis")? {
            gb.update(old.cast::<pyo3::types::PyMapping>().map_err(te)?)?;
        }
        let at = self.played_bpm.map_or(String::new(), |b| format!(" at {b} BPM"));
        gb.set_item("dj_genre", format!("the mix as heard{at}, psy and juke held to 1.5x each track's own-tempo level \
                                         ({:.0}% of the mix; the rest has no scan)", self.gated * 100.0))?;
        result.set_item("genre_basis", gb)?;
        if let Some(mx) = self.mixing {
            result.set_item("mixing", mixing_dict(py, mx)?)?;
        }
        for (seg, names, new) in self.segs {
            seg.set_item("tracks", PyList::new(py, names)?)?;
            if let Some(g) = new {
                seg.set_item("dj_genre_uncorrected", get(&seg, "dj_genre")?)?;
                seg.set_item("dj_genre", g)?;
            }
        }
        Ok(())
    }
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(mixes_check, m)?)?;
    crate::summary::register(m)
}
