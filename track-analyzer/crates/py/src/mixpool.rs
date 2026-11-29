//! A mix's measuring on threads (docs/RUST.md stage 12b-5): `MixPool` stands in for analysis.AudioPool on
//! analyze_core's route. `measure(jobs, meter)` runs analysis._measure's jobs, (start s, end s, want BPM, want key),
//! with the same slices (Python's int() and slice rules), RhythmExtractor2013's BPM, Essentia's edma key or the
//! KeyCNN camelot, and writes the meter to sys.stderr as AudioPool.measure does. The groove windows don't come
//! here: groove_measure runs them in Rust (stage 12b-3).
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use pyo3::buffer::PyBuffer;
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyString};

use crate::KeyNet;

#[derive(Clone, Copy, PartialEq)]
enum Key {
    None,
    Edma,
    Cnn,
}

struct Job {
    i: usize,
    j: usize,
    bpm: bool,
    key: Key,
}

/// What one job measured: the BPM, and the key as (key, scale, strength), a camelot index, or logits the net refused.
struct Out {
    bpm: Option<f32>,
    edma: Option<Result<(&'static str, &'static str, f32), String>>,
    cnn: Option<Result<usize, String>>,
}

/// Python's x[int(a * 44100): int(b * 44100)] on n samples.
fn py_slice(n: usize, a: f64, b: f64) -> PyResult<(usize, usize)> {
    let idx = |v: f64| -> PyResult<usize> {
        let t = v * 44100.0;
        if !t.is_finite() {
            return Err(if t.is_nan() {
                PyValueError::new_err("cannot convert float NaN to integer")
            } else {
                pyo3::exceptions::PyOverflowError::new_err("cannot convert float infinity to integer")
            });
        }
        let t = t.trunc();
        let n = n as f64;
        Ok(if t < 0.0 { (t + n).max(0.0) } else { t.min(n) } as usize)
    };
    let (i, j) = (idx(a)?, idx(b)?);
    Ok((i, j.max(i)))
}

/// np.argmax: the first NaN, else the first of the highest.
fn argmax(z: &[f64]) -> usize {
    if let Some(k) = z.iter().position(|v| v.is_nan()) {
        return k;
    }
    z.iter().enumerate().fold(0, |best, (k, v)| if *v > z[best] { k } else { best })
}

fn want_key(o: &Bound<'_, PyAny>) -> PyResult<Key> {
    if let Ok(s) = o.cast::<PyString>() {
        let s = s.to_str()?;
        return Ok(if s == "cnn" { Key::Cnn } else if s.is_empty() { Key::None } else { Key::Edma });
    }
    Ok(if o.is_truthy()? { Key::Edma } else { Key::None })
}

#[pyclass(module = "track_analyzer_dsp")]
pub struct MixPool {
    _audio: Py<PyAny>, // keeps the array alive with buf
    buf: PyBuffer<f32>,
    net: Option<Py<KeyNet>>,
    camelots: Vec<String>,
    lo: i32,
    hi: i32,
    #[pyo3(get)]
    workers: usize,
}

#[pymethods]
impl MixPool {
    /// MixPool(mono44 float32, workers, KeyCNN net or None, BPM low, BPM high, the 24 camelots by index).
    #[new]
    fn new(mono44: Bound<'_, PyAny>, workers: usize, net: Option<Py<KeyNet>>, lo: i32, hi: i32, camelots: Vec<String>)
        -> PyResult<Self> {
        let buf = PyBuffer::<f32>::get(&mono44)?;
        if !buf.is_c_contiguous() {
            return Err(PyValueError::new_err("expected a C-contiguous float32 array"));
        }
        if camelots.len() != 24 {
            return Err(PyValueError::new_err("expected the 24 camelots"));
        }
        Ok(MixPool { _audio: mono44.unbind(), buf, net, camelots, lo, hi, workers: workers.max(1) })
    }

    fn __enter__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    fn __exit__(&self, _a: Option<Bound<'_, PyAny>>, _b: Option<Bound<'_, PyAny>>, _c: Option<Bound<'_, PyAny>>) -> bool {
        false
    }

    /// AudioPool.measure: a dict per job in the jobs' order; meter(n done) -> the line kept updated on stderr.
    #[pyo3(signature = (jobs, meter = None, r#fn = None))]
    fn measure<'py>(&self, py: Python<'py>, jobs: Vec<Bound<'py, PyAny>>, meter: Option<Bound<'py, PyAny>>,
                    r#fn: Option<Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyList>> {
        if let Some(f) = r#fn {
            let own = py.import("dj_track_analyzer.analysis")?.getattr("_measure")?;
            if !f.is(&own) {
                return Err(PyTypeError::new_err("MixPool runs analysis._measure's jobs only"));
            }
        }
        let n = self.buf.item_count();
        let mut parsed = Vec::with_capacity(jobs.len());
        for job in &jobs {
            let (a, b, bpm, key): (f64, f64, Bound<'_, PyAny>, Bound<'_, PyAny>) = job.extract()?;
            let (i, j) = py_slice(n, a, b)?;
            parsed.push(Job { i, j, bpm: bpm.is_truthy()?, key: want_key(&key)? });
        }
        let err = py.import("sys")?.getattr("stderr")?.unbind();
        let meter_py = meter.as_ref().map(|m| m.clone().unbind());
        let show = |py: Python<'_>, k: usize, end: &str| -> PyResult<()> {
            if let Some(m) = &meter_py {
                let err = err.bind(py);
                let line: String = m.bind(py).call1((k,))?.str()?.extract()?;
                err.call_method1("write", (format!("\r{line}{end}"),))?;
                err.call_method0("flush")?;
            }
            Ok(())
        };
        show(py, 0, "")?;
        let net_ref = self.net.as_ref().map(|n| n.borrow(py));
        let net = net_ref.as_ref().map(|r| &r.0);
        let (p, lo, hi, workers) = (self.buf.buf_ptr() as usize, self.lo, self.hi, self.workers);
        let stop = AtomicBool::new(false);
        let (tx, rx) = mpsc::channel::<()>();
        let mut outs: Vec<Option<Out>> = Vec::new();
        let mut first_err: Option<PyErr> = None;
        let mut done = 0;
        // SAFETY: self.buf keeps the array's memory alive and unmoved; it is only read.
        let x = unsafe { std::slice::from_raw_parts(p as *const f32, n) };
        let parsed = &parsed;
        let stop_ref = &stop;
        std::thread::scope(|scope| {
            let work = scope.spawn(move || {
                use rayon::prelude::*;
                let pool = rayon::ThreadPoolBuilder::new().num_threads(workers).build().expect("thread pool");
                pool.install(|| {
                    parsed.par_iter().map_with(tx, |tx, job| {
                        if stop_ref.load(Ordering::Relaxed) {
                            let _ = tx.send(());
                            return None;
                        }
                        let s = &x[job.i..job.j];
                        let bpm = job.bpm.then(|| dsp::bpm::rhythm(s, lo, hi, [4, 3, 2, 0, 1]).0);
                        let edma = (job.key == Key::Edma).then(|| if s.is_empty() {
                            Err("KeyExtractor: empty input signal".to_string())
                        } else {
                            let (k, minor, strength) = dsp::key::key_of(&dsp::key::hpcps(s));
                            Ok((dsp::key::KEYS[k], if minor { "minor" } else { "major" }, strength))
                        });
                        let cnn = (job.key == Key::Cnn).then(|| match net.map(|n| n.logits(s)) {
                            Some(Ok(z)) => Ok(argmax(&z)),
                            Some(Err(e)) => Err(e),
                            None => Err(String::new()),
                        });
                        let _ = tx.send(());
                        Some(Out { bpm, edma, cnn })
                    }).collect::<Vec<_>>()
                })
            });
            py.detach(|| {
                let rx = rx;
                while done < parsed.len() && rx.recv().is_ok() {
                    done += 1;
                    if first_err.is_none() {
                        Python::attach(|py| {
                            if let Err(e) = py.check_signals() {
                                stop_ref.store(true, Ordering::Relaxed);
                                first_err = Some(e);
                            }
                        });
                    }
                    if first_err.is_none() && done < parsed.len() {
                        if let Err(e) = Python::attach(|py| show(py, done, "")) {
                            stop_ref.store(true, Ordering::Relaxed);
                            first_err = Some(e);
                        }
                    }
                }
            });
            outs = work.join().expect("measure threads");
        });
        if let Some(e) = first_err {
            return Err(e);
        }
        let keycnn = py.import("dj_track_analyzer.keycnn")?;
        let np = py.import("numpy")?;
        let out = PyList::empty(py);
        for (job, got) in parsed.iter().zip(outs) {
            let got = got.expect("a job skipped without a stop");
            let d = PyDict::new(py);
            if let Some(b) = got.bpm {
                d.set_item("bpm", b as f64)?;
            }
            if let Some(k) = got.cnn {
                let i = match k {
                    Ok(i) => i,
                    Err(_) => {
                        // the Rust net refuses audio under ~2 s: keycnn.logits' librosa + numpy fallback
                        let arr = np.call_method1("frombuffer", (pyo3::types::PyBytes::new(py, &f32_bytes(&x[job.i..job.j])),))?
                            .call_method1("astype", ("float32",))?;
                        let kw = PyDict::new(py);
                        kw.set_item("python", true)?;
                        let z: Vec<f64> = keycnn.getattr("logits")?.call((arr,), Some(&kw))?.call_method0("tolist")?.extract()?;
                        argmax(&z)
                    }
                };
                d.set_item("cnn_camelot", &self.camelots[i])?;
            } else if let Some(k) = got.edma {
                let (key, scale, strength) = k.map_err(PyValueError::new_err)?;
                d.set_item("key", (key, scale, strength as f64))?;
            }
            out.append(d)?;
        }
        if meter.is_some() {
            show(py, parsed.len(), "\n")?;
        }
        Ok(out)
    }
}

fn f32_bytes(x: &[f32]) -> Vec<u8> {
    x.iter().flat_map(|v| v.to_le_bytes()).collect()
}
