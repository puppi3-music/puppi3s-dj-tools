//! The bindings of crates/analysis's groove.rs (docs/RUST.md stage 12b-3): groove_genre's mix side and
//! analysis.groove_headline. A value they don't take raises TypeError, and the Python side then runs its own code.

use crate::glue::{GenreRules, scores_from_dict};
use analysis::groove::{self as g, Evidence, Feats, Fit, V, Win};
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};

fn te<E: std::fmt::Display>(e: E) -> PyErr {
    PyTypeError::new_err(e.to_string())
}

fn need<'py>(d: &Bound<'py, PyDict>, k: &str) -> PyResult<Bound<'py, PyAny>> {
    d.get_item(k)?.ok_or_else(|| te(format!("KeyError: '{k}'")))
}

fn num(d: &Bound<'_, PyDict>, k: &str) -> PyResult<f64> {
    need(d, k)?.extract::<f64>().map_err(te)
}

fn win_from(o: &Bound<'_, PyAny>) -> PyResult<Win> {
    let d = o.cast::<PyDict>().map_err(te)?;
    let prof = need(d, "profiles")?;
    let prof = prof.cast::<PyDict>().map_err(te)?;
    let minor = need(d, "minor")?;
    Ok(Win {
        bpm: num(d, "bpm")?,
        kick_contrast: num(d, "kick_contrast")?,
        kick_level: num(d, "kick_level")?,
        kick_ms: num(d, "kick_ms")?,
        rumble: num(d, "rumble")?,
        gallop: num(d, "gallop")?,
        bass_swell: num(d, "bass_swell")?,
        hat_offbeat: num(d, "hat_offbeat")?,
        hat_16ths: num(d, "hat_16ths")?,
        pump: num(d, "pump")?,
        chord_change: num(d, "chord_change")?,
        chroma_dist: num(d, "chroma_dist")?,
        minor: if minor.is_truthy()? { 1.0 } else { 0.0 },
        melodic_ratio: num(d, "melodic_ratio")?,
        bass: need(prof, "bass")?.extract::<Vec<f64>>().map_err(te)?,
        t: num(d, "t")?,
    })
}

fn summary_dict<'py>(py: Python<'py>, s: &[(&str, V)]) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    for (k, v) in s {
        match v {
            V::F(x) => d.set_item(*k, *x)?,
            V::I(i) => d.set_item(*k, *i)?,
            V::None => d.set_item(*k, py.None())?,
            V::List(xs) => d.set_item(*k, xs.clone())?,
            V::Sections(ss) => {
                let items = ss.iter().map(|(a, b, bpm)| {
                    let e = PyDict::new(py);
                    e.set_item("start", *a)?;
                    e.set_item("end", *b)?;
                    e.set_item("bpm", *bpm)?;
                    Ok(e)
                }).collect::<PyResult<Vec<_>>>()?;
                d.set_item(*k, PyList::new(py, items)?)?
            }
        }
    }
    Ok(d)
}

fn opt_y(y: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Vec<f32>>> {
    y.filter(|o| !o.is_none()).map(crate::read_f32).transpose()
}

/// groove_genre.summarize(wins, y) (y: float32 or None).
#[pyfunction]
#[pyo3(signature = (wins, y=None))]
fn groove_summarize<'py>(py: Python<'py>, wins: &Bound<'py, PyAny>, y: Option<&Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyDict>> {
    let ws = wins.try_iter()?.map(|w| win_from(&w?)).collect::<PyResult<Vec<_>>>()?;
    let y = opt_y(y)?;
    let s = py.detach(|| g::summarize(&ws, y.as_deref())).map_err(te)?;
    summary_dict(py, &s)
}

/// groove_genre.find_breakdowns(y, bpm, min_bars, thresh).
#[pyfunction]
#[pyo3(signature = (y, bpm, min_bars=4, thresh=0.3))]
fn groove_find_breakdowns<'py>(py: Python<'py>, y: &Bound<'py, PyAny>, bpm: f64, min_bars: i64, thresh: f64) -> PyResult<Bound<'py, PyDict>> {
    let x = crate::read_f32(y)?;
    let b = py.detach(|| g::find_breakdowns(&x, bpm, min_bars, thresh)).map_err(te)?;
    let d = PyDict::new(py);
    d.set_item("bars", b.bars)?;
    if let Some(s) = b.bar_seconds {
        d.set_item("bar_seconds", s)?;
    }
    d.set_item("runs", b.runs)?;
    Ok(d)
}

fn window_dict<'py>(py: Python<'py>, w: &features::groove::Window, t: f64) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("bpm", w.bpm)?;
    d.set_item("kick_contrast", w.kick_contrast)?;
    d.set_item("kick_level", w.kick_level)?;
    d.set_item("kick_ms", w.kick_ms)?;
    d.set_item("rumble", w.rumble)?;
    d.set_item("gallop", w.gallop)?;
    d.set_item("bass_swell", w.bass_swell)?;
    d.set_item("hat_offbeat", w.hat_offbeat)?;
    d.set_item("hat_16ths", w.hat_16ths)?;
    d.set_item("pump", w.pump)?;
    d.set_item("chord_change", w.chord_change)?;
    d.set_item("chroma_dist", w.chroma_dist)?;
    d.set_item("minor", w.minor)?;
    d.set_item("key_conf", w.key_conf)?;
    d.set_item("melodic_ratio", w.melodic_ratio)?;
    let p = PyDict::new(py);
    p.set_item("kick", w.kick.clone())?;
    p.set_item("bass", w.bass.clone())?;
    p.set_item("hats", w.hats.clone())?;
    d.set_item("profiles", p)?;
    d.set_item("t", t)?;
    Ok(d)
}

/// groove_genre.analyze of a mono float32 array at 22,050 Hz: the windows on threads (a batch per thread count,
/// `progress(done, total)` after each), then summarize. {"windows": [...], "summary": {...}}.
#[pyfunction]
#[pyo3(signature = (y, window=30.0, stride=1, bpm_hint=None, progress=None))]
fn groove_analyze<'py>(py: Python<'py>, y: &Bound<'py, PyAny>, window: f64, stride: usize, bpm_hint: Option<f64>,
                       progress: Option<Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyDict>> {
    use rayon::prelude::*;
    let x = crate::read_f32(y)?;
    let n = (window * g::SR).trunc() as usize;
    let starts = g::window_starts(x.len(), window, stride);
    let batch = rayon::current_num_threads().max(1);
    let mut wins: Vec<features::groove::Window> = Vec::with_capacity(starts.len());
    for chunk in starts.chunks(batch) {
        let got: Vec<_> = py.detach(|| chunk.par_iter().map(|&w0| {
            features::groove::analyze_window(&x[w0..(w0 + n).min(x.len())], bpm_hint)
        }).collect());
        wins.extend(got);
        if let Some(p) = &progress {
            p.call1((wins.len(), starts.len()))?;
        }
    }
    let ts: Vec<f64> = starts.iter().map(|&w0| w0 as f64 / g::SR).collect();
    let ws: Vec<Win> = wins.iter().zip(&ts).map(|(w, &t)| Win {
        bpm: w.bpm, kick_contrast: w.kick_contrast, kick_level: w.kick_level, kick_ms: w.kick_ms, rumble: w.rumble,
        gallop: w.gallop, bass_swell: w.bass_swell, hat_offbeat: w.hat_offbeat, hat_16ths: w.hat_16ths, pump: w.pump,
        chord_change: w.chord_change, chroma_dist: w.chroma_dist, minor: if w.minor { 1.0 } else { 0.0 },
        melodic_ratio: w.melodic_ratio, bass: w.bass.clone(), t,
    }).collect();
    let s = py.detach(|| g::summarize(&ws, Some(&x))).map_err(te)?;
    let d = PyDict::new(py);
    let items = wins.iter().zip(&ts).map(|(w, &t)| window_dict(py, w, t)).collect::<PyResult<Vec<_>>>()?;
    d.set_item("windows", PyList::new(py, items)?)?;
    d.set_item("summary", summary_dict(py, &s)?)?;
    Ok(d)
}

fn feats(d: &Bound<'_, PyDict>) -> PyResult<Feats> {
    let opt = |k: &str| -> PyResult<f64> {
        match d.get_item(k)? {
            Some(v) => v.extract::<f64>().map_err(te),
            None => Ok(0.0),
        }
    };
    Ok(Feats {
        bpm: num(d, "bpm")?,
        gallop: num(d, "gallop")?,
        hat_16ths: num(d, "hat_16ths")?,
        hat_offbeat: num(d, "hat_offbeat")?,
        bass_swell: num(d, "bass_swell")?,
        chord_change: num(d, "chord_change")?,
        minor_share: num(d, "minor_share")?,
        rumble: num(d, "rumble")?,
        melodic_ratio: num(d, "melodic_ratio")?,
        psy_windows: opt("psy_windows")?,
        long_breakdown_share: opt("long_breakdown_share")?,
    })
}

fn opt_scores(s: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Vec<(String, f64)>>> {
    match s {
        Some(o) if !o.is_none() => Ok(Some(scores_from_dict(o.cast::<PyDict>().map_err(te)?).map_err(te)?)),
        _ => Ok(None),
    }
}

fn ev_dict<'py>(py: Python<'py>, ev: &Evidence) -> PyResult<Bound<'py, PyDict>> {
    let fits = PyDict::new(py);
    for f in &ev.fits {
        let e = PyDict::new(py);
        e.set_item("fit", f.fit)?;
        e.set_item("tempo_fit", f.tempo_fit)?;
        e.set_item("reasons", f.reasons.clone())?;
        let checks = f.checks.iter().map(|(x, r)| PyList::new(py, [x.into_pyobject(py)?.into_any(), r.into_pyobject(py)?.into_any()]))
            .collect::<PyResult<Vec<_>>>()?;
        e.set_item("checks", PyList::new(py, checks)?)?;
        fits.set_item(&f.genre, e)?;
    }
    let d = PyDict::new(py);
    d.set_item("fits", fits)?;
    d.set_item("ranking", ev.ranking.clone())?;
    let label = PyDict::new(py);
    label.set_item("category", &ev.category)?;
    label.set_item("descriptor", &ev.descriptor)?;
    label.set_item("secondary", ev.secondary.clone())?;
    d.set_item("label", label)?;
    if let Some(adj) = &ev.adjusted {
        let a = PyDict::new(py);
        for (k, v) in adj {
            a.set_item(k, *v)?;
        }
        d.set_item("adjusted_model_scores", a)?;
    }
    Ok(d)
}

/// An evidence dict (genre_evidence's) read back, for why.
fn ev_from(d: &Bound<'_, PyDict>) -> PyResult<Evidence> {
    let fits_d = need(d, "fits")?;
    let mut fits = Vec::new();
    for (k, v) in fits_d.cast::<PyDict>().map_err(te)?.iter() {
        let v = v.cast::<PyDict>().map_err(te)?.clone();
        let checks = need(&v, "checks")?.try_iter()?.map(|c| {
            let c = c?;
            let pair: Vec<Bound<'_, PyAny>> = c.try_iter()?.collect::<PyResult<_>>()?;
            let [f, r] = &pair[..] else { return Err(te("a check is [fit, reason]")) };
            Ok((f.extract::<f64>().map_err(te)?, r.extract::<String>().map_err(te)?))
        }).collect::<PyResult<Vec<_>>>()?;
        fits.push(Fit { genre: k.extract().map_err(te)?, fit: num(&v, "fit")?, tempo_fit: 0.0, checks, reasons: vec![] });
    }
    let label = need(d, "label")?;
    let label = label.cast::<PyDict>().map_err(te)?;
    let adjusted = match d.get_item("adjusted_model_scores")? {
        Some(a) if !a.is_none() => Some(scores_from_dict(a.cast::<PyDict>().map_err(te)?).map_err(te)?),
        _ => None,
    };
    Ok(Evidence {
        fits,
        ranking: vec![],
        category: need(label, "category")?.extract().map_err(te)?,
        descriptor: need(label, "descriptor")?.extract().map_err(te)?,
        secondary: vec![],
        adjusted,
    })
}

/// groove_genre.genre_evidence(f, model_scores, floor).
#[pyfunction]
#[pyo3(signature = (f, model_scores=None, floor=0.15))]
fn groove_evidence<'py>(py: Python<'py>, f: &Bound<'py, PyDict>, model_scores: Option<&Bound<'py, PyAny>>, floor: f64)
    -> PyResult<Bound<'py, PyDict>> {
    let ms = opt_scores(model_scores)?;
    let ev = g::genre_evidence(&feats(f)?, ms.as_deref(), floor).map_err(te)?;
    ev_dict(py, &ev)
}

/// groove_genre.why(ev, model_scores).
#[pyfunction]
#[pyo3(signature = (ev, model_scores=None))]
fn groove_why(ev: &Bound<'_, PyDict>, model_scores: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    let ms = opt_scores(model_scores)?;
    g::why(&ev_from(ev)?, ms.as_deref()).map_err(te)
}

/// analysis.groove_headline(result, scores, bpm) with dj_genres.json's rules: sets groove_label, groove_why,
/// groove["fits"] and, with scores, discogs_styles_adjusted and dj_genre.
#[pyfunction]
#[pyo3(signature = (result, scores, bpm, rules))]
pub(crate) fn groove_headline<'py>(py: Python<'py>, result: &Bound<'py, PyDict>, scores: Option<&Bound<'py, PyAny>>, bpm: Option<f64>,
                        rules: PyRef<'py, GenreRules>) -> PyResult<()> {
    let Some(groove) = result.get_item("groove")? else { return Ok(()) };
    if !groove.is_truthy()? {
        return Ok(());
    }
    let groove = groove.cast::<PyDict>().map_err(te)?.clone();
    let ms = opt_scores(scores)?.filter(|m| !m.is_empty());
    let ev = g::genre_evidence(&feats(&groove)?, ms.as_deref(), 0.15).map_err(te)?;
    let why = g::why(&ev, ms.as_deref()).map_err(te)?;
    let label = PyDict::new(py);
    label.set_item("category", &ev.category)?;
    label.set_item("descriptor", &ev.descriptor)?;
    label.set_item("secondary", ev.secondary.clone())?;
    // everything is computed before the first write, so a TypeError leaves result as it was
    let fits = PyDict::new(py);
    for r in &ev.ranking {
        fits.set_item(r, ev.fit(r).unwrap().fit)?;
    }
    let mut extra = None;
    if let Some(ms) = &ms {
        let adj = ev.adjusted.as_ref().unwrap();
        // {**scores, **adjusted}: the scores' order, the adjusted values
        let merged: Vec<(String, f64)> = ms.iter().map(|(k, v)| (k.clone(), adj.iter().find(|a| &a.0 == k).map_or(*v, |a| a.1))).collect();
        let bpm = match bpm { Some(b) if b != 0.0 => Some(b), _ => match groove.get_item("bpm")? {
            Some(b) if !b.is_none() => Some(b.extract::<f64>().map_err(te)?),
            _ => None,
        } };
        if analysis::has_nan(&merged) {
            return Err(te("a NaN score: Python's sort order"));
        }
        let top = analysis::top_styles(&merged, 5, 0.05);
        let dj = analysis::dj_genre(&merged, bpm, &rules.0, 3);
        extra = Some((top, dj));
    }
    result.set_item("groove_label", label)?;
    result.set_item("groove_why", why)?;
    groove.set_item("fits", fits)?;
    if let Some((top, dj)) = extra {
        let items = top.into_iter().map(|(s, p, v)| {
            let d = PyDict::new(py);
            d.set_item("style", s)?;
            d.set_item("parent_genre", p)?;
            d.set_item("score", v)?;
            Ok(d)
        }).collect::<PyResult<Vec<_>>>()?;
        result.set_item("discogs_styles_adjusted", PyList::new(py, items)?)?;
        let items = dj.into_iter().map(|x| {
            let d = PyDict::new(py);
            d.set_item("genre", x.genre)?;
            d.set_item("score", x.score)?;
            if x.bpm_outside {
                d.set_item("note", "BPM outside usual range")?;
            }
            Ok(d)
        }).collect::<PyResult<Vec<_>>>()?;
        result.set_item("dj_genre", PyList::new(py, items)?)?;
    }
    Ok(())
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(groove_summarize, m)?)?;
    m.add_function(wrap_pyfunction!(groove_find_breakdowns, m)?)?;
    m.add_function(wrap_pyfunction!(groove_analyze, m)?)?;
    m.add_function(wrap_pyfunction!(groove_evidence, m)?)?;
    m.add_function(wrap_pyfunction!(groove_why, m)?)?;
    m.add_function(wrap_pyfunction!(groove_headline, m)?)?;
    Ok(())
}
