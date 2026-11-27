//! `analyze_core` (docs/RUST.md stage 4b): crates/analysis's pipeline with its hooks back into Python
//! (analysis._CoreHooks): progress lines, the cache's sqlite3 connection, MAEST loaded on first use, and the steps
//! still in Python (my genres, colour, the tempo stretch). The work runs with the GIL released; each hook takes it.

use crate::glue::{length_fn, store_err, GenreRules, PyCon};
use crate::{audio_err, f32_bytearray, nets_err, read_f32, KeyNet, TfSession};
use analysis::pipeline::{self, CoreError, Hooks, Maest, Models, Net, Opts, Out, Styles};
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use std::sync::OnceLock;

type Obj = Py<PyAny>;

fn out_to_py<'py>(py: Python<'py>, v: &Out<Obj>) -> PyResult<Bound<'py, PyAny>> {
    Ok(match v {
        Out::Null => py.None().into_bound(py),
        Out::Bool(b) => pyo3::types::PyBool::new(py, *b).to_owned().into_any(),
        Out::Int(i) => i.into_pyobject(py)?.into_any(),
        Out::Float(x) => pyo3::types::PyFloat::new(py, *x).into_any(),
        Out::Str(s) => pyo3::types::PyString::new(py, s).into_any(),
        Out::List(items) => PyList::new(py, items.iter().map(|x| out_to_py(py, x)).collect::<PyResult<Vec<_>>>()?)?.into_any(),
        Out::Map(items) => {
            let d = PyDict::new(py);
            for (k, x) in items {
                d.set_item(k, out_to_py(py, x)?)?;
            }
            d.into_any()
        }
        Out::Obj(o) => o.bind(py).clone(),
    })
}

fn f32_bytes(py: Python<'_>, x: &[f32]) -> PyResult<Obj> {
    f32_bytearray(py, x.to_vec())
}

/// analysis._CoreHooks and the cache's connection.
struct PyHooks {
    hooks: Obj,
    con: Obj,
    maest: OnceLock<Option<(Py<TfSession>, String, String, String)>>,
}

impl PyHooks {
    fn call<'py, A: pyo3::call::PyCallArgs<'py>>(&self, py: Python<'py>, name: &str, args: A) -> PyResult<Bound<'py, PyAny>> {
        self.hooks.bind(py).call_method1(name, args)
    }
}

impl Hooks for PyHooks {
    type Obj = Obj;
    type Error = PyErr;

    fn runtime_message(&self, err: &CoreError<PyErr>) -> Option<String> {
        Python::attach(|py| {
            let of = |e: &PyErr| e.is_instance_of::<PyRuntimeError>(py).then(|| e.value(py).to_string());
            match err {
                CoreError::Runtime(s) => Some(s.clone()),
                CoreError::Nets(nets::Error::Other(s)) => Some(s.clone()),
                CoreError::Hook(e) => of(e),
                // store_err: a Python exception as it is, any other backend error as RuntimeError
                CoreError::Store(store::Error::Backend(b)) => match b.downcast_ref::<PyErr>() {
                    Some(e) => of(e),
                    None => Some(b.to_string()),
                },
                _ => None,
            }
        })
    }

    fn say(&self, msg: &str) -> PyResult<()> {
        Python::attach(|py| self.call(py, "say", (msg,)).map(|_| ()))
    }

    fn log(&self, msg: &str) -> PyResult<()> {
        Python::attach(|py| self.call(py, "log", (msg,)).map(|_| ()))
    }

    fn meter(&self, line: &str, last: bool) -> PyResult<()> {
        Python::attach(|py| self.call(py, "meter", (line, last)).map(|_| ()))
    }

    fn stretch(&self, stereo: Vec<f32>, sr: f64, src: f64, dst: f64) -> PyResult<Vec<f32>> {
        Python::attach(|py| {
            let out = self.call(py, "stretch", (f32_bytearray(py, stereo)?, sr, src, dst))?;
            read_f32(&out)
        })
    }

    fn sql<R, F>(&self, f: F) -> Result<R, CoreError<PyErr>>
    where
        F: FnOnce(&mut dyn store::Sql, store::Length) -> store::Result<R>,
    {
        Python::attach(|py| {
            let con = self.con.bind(py);
            let length = self.hooks.bind(py).getattr("recover_length").map_err(CoreError::Hook)?;
            let mut len = length_fn(&length);
            match f(&mut PyCon(con.clone()), &mut len) {
                Ok(r) => {
                    con.call_method0("commit").map_err(CoreError::Hook)?;
                    Ok(r)
                }
                Err(e) => {
                    let _ = con.call_method0("rollback"); // `with con:` on an exception
                    Err(CoreError::Store(e))
                }
            }
        })
    }

    fn maest(&self) -> PyResult<Option<Maest<'_>>> {
        if self.maest.get().is_none() {
            let got = Python::attach(|py| -> PyResult<_> {
                let m = self.call(py, "maest", ())?;
                if m.is_none() { Ok(None) } else { Ok(Some(m.extract::<(Py<TfSession>, String, String, String)>()?)) }
            })?;
            let _ = self.maest.set(got);
        }
        Ok(self.maest.get().and_then(Option::as_ref).map(|(s, input, pred, emb)| Maest {
            sess: &s.get().0,
            input: input.clone(),
            pred: pred.clone(),
            emb: emb.clone(),
        }))
    }

    fn maest_classes(&self) -> PyResult<Vec<String>> {
        Python::attach(|py| self.call(py, "maest_classes", ())?.extract())
    }

    fn maest_why(&self) -> PyResult<Option<String>> {
        Python::attach(|py| self.call(py, "maest_why", ())?.extract())
    }

    fn maest_failed(&self, err: &str) -> PyResult<()> {
        Python::attach(|py| self.call(py, "maest_failed", (err,)).map(|_| ()))
    }

    fn key_logits(&self, mono44: &[f32]) -> PyResult<Vec<f64>> {
        Python::attach(|py| self.call(py, "key_logits", (f32_bytes(py, mono44)?,))?.extract())
    }

    fn my_genre(&self, emb_mean: &[f32]) -> PyResult<(Option<Obj>, Option<Obj>)> {
        Python::attach(|py| {
            let (a, b): (Bound<'_, PyAny>, Bound<'_, PyAny>) = self.call(py, "my_genre", (f32_bytes(py, emb_mean)?,))?.extract()?;
            let opt = |x: Bound<'_, PyAny>| (!x.is_none()).then(|| x.unbind());
            Ok((opt(a), opt(b)))
        })
    }

    fn segment_my_genre(&self, emb_mean: &[f32]) -> PyResult<Option<String>> {
        Python::attach(|py| self.call(py, "segment_my_genre", (f32_bytes(py, emb_mean)?,))?.extract())
    }

    fn color(&self, emb_mean: &[f32], acts_mean: &[f32], info: &Out<Obj>, maest_emb: Option<&[f32]>,
             instruments: Option<&Out<Obj>>, extra: &Out<Obj>) -> PyResult<Option<Obj>> {
        Python::attach(|py| {
            let maest = maest_emb.map(|m| f32_bytes(py, m)).transpose()?;
            let inst = instruments.map(|i| out_to_py(py, i)).transpose()?;
            let args = (f32_bytes(py, emb_mean)?, f32_bytes(py, acts_mean)?, out_to_py(py, info)?, maest, inst,
                        out_to_py(py, extra)?);
            let got = self.call(py, "color", args)?;
            Ok((!got.is_none()).then(|| got.unbind()))
        })
    }
}

type Sess = Py<TfSession>;

/// The models' dict from analysis._core_models, held for the call.
struct Loaded {
    styles: Result<(Sess, String, String, Sess, String, String, Vec<String>), String>,
    moods: Vec<(String, Sess, String, String, usize)>,
    instruments: Option<(Sess, String, String, Vec<String>)>,
    voice: Option<(Sess, String, String, usize)>,
    extras: Vec<(String, Sess, String, String)>,
    keynet: Option<Py<KeyNet>>,
    keys: Vec<(String, String)>,
}

fn item<'py, T: for<'a> FromPyObject<'a, 'py>>(d: &Bound<'py, PyDict>, k: &str) -> PyResult<T>
where
    for<'a> <T as FromPyObject<'a, 'py>>::Error: Into<PyErr>,
{
    match d.get_item(k)? {
        Some(v) => v.extract().map_err(Into::into),
        None => Err(PyValueError::new_err(format!("missing {k}"))),
    }
}

fn load(d: &Bound<'_, PyDict>) -> PyResult<Loaded> {
    let styles = match d.get_item("styles")? {
        Some(s) if s.is_instance_of::<pyo3::types::PyString>() => Err(s.extract()?),
        Some(s) => Ok(s.extract()?),
        None => return Err(PyValueError::new_err("missing styles")),
    };
    Ok(Loaded {
        styles,
        moods: item(d, "moods")?,
        instruments: item(d, "instruments")?,
        voice: item(d, "voice")?,
        extras: item(d, "extras")?,
        keynet: item(d, "keynet")?,
        keys: item(d, "keys")?,
    })
}

fn net<'a>(s: &'a Sess, input: &str, output: &str) -> Net<'a> {
    Net { sess: &s.get().0, input: input.to_owned(), output: output.to_owned() }
}

impl Loaded {
    fn models<'a>(&'a self, rules: &'a [analysis::Rule]) -> Models<'a> {
        Models {
            styles: self.styles.as_ref().map(|(es, ei, eo, hs, hi, ho, classes)| Styles {
                embed: net(es, ei, eo),
                head: net(hs, hi, ho),
                classes: classes.clone(),
            }).map_err(Clone::clone),
            moods: self.moods.iter().map(|(n, s, i, o, idx)| (n.clone(), net(s, i, o), *idx)).collect(),
            instruments: self.instruments.as_ref().map(|(s, i, o, c)| (net(s, i, o), c.clone())),
            voice: self.voice.as_ref().map(|(s, i, o, idx)| (net(s, i, o), *idx)),
            extras: self.extras.iter().map(|(n, s, i, o)| (n.clone(), net(s, i, o))).collect(),
            keynet: self.keynet.as_ref().map(|k| &k.get().0),
            keys: self.keys.clone(),
            rules,
        }
    }
}

fn opts(path: String, d: &Bound<'_, PyDict>) -> PyResult<Opts> {
    Ok(Opts {
        path,
        segment_seconds: item(d, "segment_seconds")?,
        timeline: item(d, "timeline")?,
        genre_bpm: item(d, "genre_bpm")?,
        tempo: item(d, "tempo")?,
        own_bpm: item(d, "own_bpm")?,
        bpm_min: item(d, "bpm_min")?,
        bpm_max: item(d, "bpm_max")?,
        bpm_range: item(d, "bpm_range")?,
        mix_threshold: item(d, "mix_threshold")?,
        use_maest: item(d, "use_maest")?,
        maest_blocks: item(d, "maest_blocks")?,
        maest_weight: item(d, "maest_weight")?,
        main_section_db: item(d, "main_section_db")?,
        silence: item(d, "silence")?,
        cache_version: item(d, "cache_version")?,
        workers: item(d, "workers")?,
        my_genre_model: item(d, "my_genre_model")?,
    })
}

fn core_err(e: CoreError<PyErr>) -> PyErr {
    match e {
        CoreError::Runtime(s) => PyRuntimeError::new_err(s),
        CoreError::Value(s) => PyValueError::new_err(s),
        CoreError::Audio(e) => audio_err(e),
        CoreError::Nets(e) => nets_err(e),
        CoreError::Store(e) => store_err(e),
        CoreError::Hook(e) => e,
    }
}

/// analyze_file up to its highlights, in Rust: (result, timeline or None, the mix steps' inputs or None).
/// `path`: str(resolve_audio(path)); `opts`, `models`: analysis._core_opts / _core_models; `con`: the cache's
/// connection (_db()); `hooks`: analysis._CoreHooks.
#[pyfunction]
pub fn analyze_core<'py>(py: Python<'py>, path: String, opts_: &Bound<'py, PyDict>, models: &Bound<'py, PyDict>,
                         rules: &Bound<'py, GenreRules>, con: &Bound<'py, PyAny>, hooks: &Bound<'py, PyAny>)
    -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyAny>, Bound<'py, PyAny>)> {
    let o = opts(path, opts_)?;
    let loaded = load(models)?;
    let rules: Py<GenreRules> = rules.clone().unbind();
    let h = PyHooks { hooks: hooks.clone().unbind(), con: con.clone().unbind(), maest: OnceLock::new() };
    let out = py.detach(|| {
        let m = loaded.models(&rules.get().0);
        pipeline::analyze(&h, &o, &m)
    }).map_err(core_err)?;
    let result = out_to_py(py, &out.result)?;
    let timeline = match &out.timeline {
        Some(t) => out_to_py(py, t)?,
        None => py.None().into_bound(py),
    };
    let mix = match out.mix {
        None => py.None().into_bound(py),
        Some(st) => {
            let d = PyDict::new(py);
            d.set_item("mono44", f32_bytearray(py, st.mono44)?)?;
            d.set_item("short", f32_bytearray(py, st.short)?)?;
            match st.acts {
                Some((a, w)) => d.set_item("acts", (f32_bytearray(py, a)?, w))?,
                None => d.set_item("acts", py.None())?,
            }
            match st.scores {
                Some(s) => {
                    let sd = PyDict::new(py);
                    for (k, v) in s {
                        sd.set_item(k, v)?;
                    }
                    d.set_item("scores", sd)?;
                }
                None => d.set_item("scores", py.None())?,
            }
            match st.mood_patches {
                Some(p) => {
                    let md = PyDict::new(py);
                    for (k, v) in p {
                        md.set_item(k, f32_bytearray(py, v)?)?;
                    }
                    d.set_item("moods", md)?;
                }
                None => d.set_item("moods", py.None())?,
            }
            d.set_item("duration", st.duration)?;
            d.set_item("genre_bpm", st.genre_bpm)?;
            d.into_any()
        }
    };
    Ok((result, timeline, mix))
}
