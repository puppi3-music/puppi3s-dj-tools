//! The bindings of crates/library's mixes.rs (docs/RUST.md stage 12a-1a). A value they don't take raises TypeError,
//! and tracklist.py then runs its Python (as tempo.rs).

use library::mixes as m;
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyFloat, PyInt};

fn te<E: std::fmt::Display>(e: E) -> PyErr {
    PyTypeError::new_err(e.to_string())
}

#[pyfunction]
fn mixes_parse_start(text: &str, day: (u32, u32, u32)) -> PyResult<Option<[u32; 6]>> {
    m::parse_start(text, day).map_err(te)
}

/// A naive datetime in microseconds from 0001-01-01 (aware ones are Python's).
fn micros(d: &Bound<'_, PyAny>) -> PyResult<i64> {
    if !d.getattr("tzinfo")?.is_none() {
        return Err(te("aware datetime"));
    }
    let g = |k: &str| -> PyResult<i64> { d.getattr(k)?.extract() };
    let ord: i64 = d.call_method0("toordinal")?.extract()?;
    Ok((((ord * 24 + g("hour")?) * 60 + g("minute")?) * 60 + g("second")?) * 1_000_000 + g("microsecond")?)
}

pub(crate) fn f64_of(o: &Bound<'_, PyAny>) -> PyResult<f64> {
    if o.is_instance_of::<PyFloat>() || (o.is_instance_of::<PyInt>() && !o.is_instance_of::<PyBool>()) {
        o.extract()
    } else {
        Err(te("not a number"))
    }
}

fn opt_f64(o: Option<Bound<'_, PyAny>>) -> PyResult<Option<f64>> {
    match o {
        Some(o) if !o.is_none() => f64_of(&o).map(Some),
        _ => Ok(None),
    }
}

/// tracklist.place: (index, rec_start, rec_end, next_start).
#[pyfunction]
fn mixes_place(plays: Vec<Bound<'_, PyDict>>, start: Bound<'_, PyAny>, duration: f64) -> PyResult<Vec<(usize, f64, f64, f64)>> {
    let s0 = micros(&start)?;
    let mut ps = vec![];
    for p in &plays {
        let get = |k: &str| p.get_item(k)?.ok_or_else(|| te(k));
        let public = get("public")?;
        if !public.is_instance_of::<PyBool>() {
            return Err(te("public"));
        }
        ps.push(m::Play { start_us: micros(&get("start")?)? - s0, seconds: f64_of(&get("seconds")?)?, public: public.extract()? });
    }
    Ok(m::place(&ps, duration))
}

#[pyfunction]
fn mixes_window(rec_start: f64, rec_end: f64, next_start: f64, lag: f64) -> (f64, f64) {
    m::window(rec_start, rec_end, next_start, lag)
}

#[pyfunction]
fn mixes_slot(rec_start: f64, rec_end: f64, next_start: f64, lag: f64) -> (f64, f64) {
    m::slot(rec_start, rec_end, next_start, lag)
}

#[pyfunction]
fn mixes_key_relation(expected: Option<&str>, heard: Option<&str>) -> PyResult<Option<&'static str>> {
    m::key_relation(expected, heard).map_err(te)
}

#[pyfunction]
fn mixes_camelot_step(a: Option<&str>, b: Option<&str>) -> PyResult<Option<&'static str>> {
    m::camelot_step(a, b).map_err(te)
}

#[pyfunction]
fn mixes_speed(played: Option<Bound<'_, PyAny>>, own: Option<Bound<'_, PyAny>>) -> PyResult<Option<f64>> {
    Ok(m::speed(opt_f64(played)?, opt_f64(own)?))
}

#[pyfunction]
fn mixes_off_key(key: Option<(String, String)>, speed: Option<Bound<'_, PyAny>>) -> PyResult<Option<String>> {
    m::off_key(key.as_ref().map(|(a, b)| (a.as_str(), b.as_str())), opt_f64(speed)?).map_err(te)
}

/// The choosing half of _fit_keys: (verdict, on, off, lag, [(lag, matches)]).
#[pyfunction]
fn mixes_pick_keylock(tracks: Vec<(Option<String>, Option<String>)>, heard: Vec<((usize, i64), Option<String>)>)
                      -> (&'static str, i64, i64, i64, Vec<(i64, i64)>) {
    let k = m::pick_keylock(&tracks, &heard);
    (k.verdict, k.on, k.off, k.lag, k.per_lag)
}

/// (show expected?, expected, key_check)
#[pyfunction]
fn mixes_key_check(verdict: &str, camelot: Option<&str>, off_key: Option<&str>, heard: &str)
                   -> PyResult<(bool, Option<String>, String)> {
    let (shown, c) = m::key_check(verdict, camelot, off_key, heard).map_err(te)?;
    Ok((shown.is_some(), shown.flatten(), c))
}

/// (transitions per track, counts, basis, summary)
#[pyfunction]
fn mixes_key_summary(tracks: Vec<(Option<String>, Option<String>)>, verdict: &str)
                     -> PyResult<(Vec<Option<&'static str>>, Vec<(&'static str, usize)>, &'static str, String)> {
    let s = m::key_summary(&tracks, verdict).map_err(te)?;
    Ok((s.transitions, s.counts, s.basis, s.summary))
}

fn f32s(o: &Bound<'_, PyAny>) -> PyResult<Vec<f32>> {
    let b = PyBuffer::<f32>::get(o).map_err(te)?;
    if b.dimensions() != 1 {
        return Err(te("not 1-D"));
    }
    b.to_vec(o.py())
}

#[pyfunction]
fn mixes_hold<'py>(py: Python<'py>, heard: Bound<'py, PyAny>, native: Bound<'py, PyAny>, groups: Vec<Vec<usize>>, gate: f64)
                   -> PyResult<Bound<'py, PyBytes>> {
    let (h, n) = (f32s(&heard)?, f32s(&native)?);
    if groups.iter().flatten().any(|&k| k >= h.len() || k >= n.len()) {
        return Err(te("index"));
    }
    let out = m::hold(&h, &n, &groups, gate);
    Ok(PyBytes::new(py, &out.iter().flat_map(|x| x.to_ne_bytes()).collect::<Vec<u8>>()))
}

#[pyfunction]
fn mixes_mixing_effect(diff: Bound<'_, PyAny>, names: Vec<String>, n: usize, min_change: f64) -> PyResult<(Vec<String>, Vec<String>)> {
    let d = f32s(&diff)?;
    if d.len() > names.len() {
        return Err(te("names"));
    }
    Ok(m::mixing_effect(&d, &names, n, min_change))
}

/// _library's rows: per path None or [genre, cnn_camelot, moods…] as sqlite3 gives them (blobs are Python's).
#[pyfunction]
fn mixes_library(py: Python<'_>, uri: &str, moods: Vec<String>, paths: Vec<String>) -> PyResult<Vec<Option<Vec<Py<PyAny>>>>> {
    use m::Value as V;
    let rows = m::library(uri, &moods, &paths).map_err(te)?;
    rows.into_iter().map(|r| r.map(|vals| vals.into_iter().map(|v| Ok(match v {
        V::Null => py.None(),
        V::Integer(i) => i.into_pyobject(py)?.into_any().unbind(),
        V::Real(f) => f.into_pyobject(py)?.into_any().unbind(),
        V::Text(s) => s.into_pyobject(py)?.into_any().unbind(),
        V::Blob(_) => return Err(te("blob")),
    })).collect::<PyResult<Vec<_>>>()).transpose()).collect()
}

// ---------------------------------------------------------------------------- stage 12a-1b

fn get<'py>(d: &Bound<'py, PyDict>, k: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
    d.get_item(k)
}

fn need<'py>(d: &Bound<'py, PyDict>, k: &str) -> PyResult<Bound<'py, PyAny>> {
    d.get_item(k)?.ok_or_else(|| te(k))
}

fn opt_str(o: Option<Bound<'_, PyAny>>) -> PyResult<Option<String>> {
    match o {
        Some(o) if !o.is_none() => o.cast::<pyo3::types::PyString>().map_err(te)?.extract().map(Some),
        _ => Ok(None),
    }
}

fn track(t: &Bound<'_, PyAny>) -> PyResult<m::Track> {
    let d = t.cast::<PyDict>().map_err(te)?;
    let n = match get(d, "n")? {
        None => None,
        Some(o) if o.is_instance_of::<PyInt>() && !o.is_instance_of::<PyBool>() => Some(o.extract()?),
        Some(_) => return Err(te("n")),
    };
    Ok(m::Track { artist: opt_str(get(d, "artist")?)?, title: opt_str(get(d, "title")?)?,
                  start: opt_str(Some(need(d, "start")?))?.ok_or_else(|| te("start"))?, n })
}

fn tracks_of(o: Option<Bound<'_, PyAny>>) -> PyResult<Vec<m::Track>> {
    let o = o.ok_or_else(|| te("tracks"))?;
    o.cast::<pyo3::types::PyList>().map_err(te)?.iter().map(|t| track(&t)).collect()
}

/// (result.get("tracklist") or {}) as a dict, or None.
fn report<'py>(result: &Bound<'py, PyDict>) -> PyResult<Option<Bound<'py, PyDict>>> {
    match get(result, "tracklist")? {
        Some(r) if r.is_truthy()? => Ok(Some(r.cast_into::<PyDict>().map_err(te)?)),
        _ => Ok(None),
    }
}

/// anchor's value: the first track's start, or first_sound_seconds as given (0.0 when missing).
pub(crate) fn lead<'py>(py: Python<'py>, result: &Bound<'py, PyDict>) -> PyResult<Bound<'py, PyAny>> {
    if let Some(r) = report(result)? {
        if let Some(t) = get(&r, "tracks")? {
            if t.is_truthy()? {
                let first = t.get_item(0).map_err(te)?;
                let s = opt_str(Some(need(first.cast::<PyDict>().map_err(te)?, "start")?))?.ok_or_else(|| te("start"))?;
                return Ok(PyFloat::new(py, m::seconds(&s).map_err(te)?).into_any());
            }
        }
    }
    Ok(get(result, "first_sound_seconds")?.unwrap_or_else(|| PyFloat::new(py, 0.0).into_any()))
}

#[pyfunction]
fn mixes_anchor<'py>(py: Python<'py>, result: Bound<'py, PyDict>) -> PyResult<Bound<'py, PyAny>> {
    lead(py, &result)
}

#[pyfunction]
fn mixes_seconds(text: &str) -> PyResult<f64> {
    m::seconds(text).map_err(te)
}

#[pyfunction]
fn mixes_fmt_time(sec: Bound<'_, PyAny>) -> PyResult<String> {
    m::fmt_time(f64_of(&sec)?).map_err(te)
}

#[pyfunction]
fn mixes_parse_offset(text: Option<Bound<'_, PyAny>>) -> PyResult<f64> {
    match text {
        Some(t) if t.is_truthy()? => m::parse_offset(Some(&t.cast::<pyo3::types::PyString>().map_err(te)?.to_str()?)).map_err(te),
        _ => Ok(0.0),
    }
}

/// to_video: rec - start must be a float sum (one of them a float), as Python's int - int is exact.
#[pyfunction]
fn mixes_to_video(rec: Bound<'_, PyAny>, start: Bound<'_, PyAny>, offset: Bound<'_, PyAny>) -> PyResult<f64> {
    if !rec.is_instance_of::<PyFloat>() && !start.is_instance_of::<PyFloat>() {
        return Err(te("int - int"));
    }
    Ok(m::to_video(f64_of(&rec)?, f64_of(&start)?, f64_of(&offset)?))
}

#[pyfunction]
fn mixes_chapters(result: Bound<'_, PyDict>, offset: Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let Some(r) = report(&result)? else { return Ok(vec![]) };
    if !offset.is_instance_of::<PyFloat>() && !(offset.is_instance_of::<PyInt>() && !offset.is_instance_of::<PyBool>()) {
        return Err(te("offset"));
    }
    m::chapters(&tracks_of(Some(need(&r, "tracks")?))?, f64_of(&offset)?).map_err(te)
}

#[pyfunction]
fn mixes_tracks_heard(tracks: Bound<'_, PyAny>, a: f64, b: f64) -> PyResult<Vec<(String, i64)>> {
    m::tracks_heard(&tracks_of(Some(tracks))?, a, b).map_err(te)
}

/// describe_highlights' additions per highlight: (video or None, [(name, seconds)]), all worked out before any is set.
#[pyfunction]
fn mixes_describe_highlights<'py>(py: Python<'py>, result: Bound<'py, PyDict>, offset: Option<Bound<'py, PyAny>>)
                                  -> PyResult<Vec<(Option<String>, Vec<(String, i64)>)>> {
    let lead = lead(py, &result)?;
    let tracks = match report(&result)? {
        Some(r) => tracks_of(Some(get(&r, "tracks")?.unwrap_or_else(|| pyo3::types::PyList::empty(py).into_any())))?,
        None => vec![],
    };
    let Some(hs) = get(&result, "highlights")? else { return Ok(vec![]) };
    let offset = match offset {
        Some(o) if !o.is_none() => Some(o),
        _ => None,
    };
    let mut out = vec![];
    for h in hs.cast::<pyo3::types::PyList>().map_err(te)?.iter() {
        let d = h.cast::<PyDict>().map_err(te)?;
        let s_txt = opt_str(Some(need(d, "start")?))?.ok_or_else(|| te("start"))?;
        let s = m::seconds(&s_txt).map_err(te)?;
        let mut video = None;
        if let Some(o) = &offset {
            let e = m::seconds(&opt_str(Some(need(d, "end")?))?.ok_or_else(|| te("end"))?).map_err(te)?;
            let (l, o) = (f64_of(&lead)?, f64_of(o)?);
            video = Some(format!("{}-{}", m::fmt_time(m::to_video(s, l, o)).map_err(te)?,
                                 m::fmt_time(m::to_video(e, l, o)).map_err(te)?));
        }
        let e = m::seconds(&opt_str(Some(need(d, "end")?))?.ok_or_else(|| te("end"))?).map_err(te)?;
        out.push((video, m::tracks_heard(&tracks, s, e).map_err(te)?));
    }
    Ok(out)
}

/// _runs over (start, end, value) per segment (strings or a missing / None value).
#[pyfunction]
pub(crate) fn mixes_runs(timeline: Bound<'_, PyAny>, field: &str) -> PyResult<Vec<String>> {
    let mut segs = vec![];
    for seg in timeline.cast::<pyo3::types::PyList>().map_err(te)?.iter() {
        let d = seg.cast::<PyDict>().map_err(te)?;
        let v = opt_str(get(d, field)?)?;
        let s = |k| -> PyResult<String> { opt_str(Some(need(d, k)?))?.ok_or_else(|| te(k)) };
        segs.push((s("start")?, s("end")?, v));
    }
    Ok(m::runs(&segs))
}

fn f64s(o: &Bound<'_, PyAny>) -> PyResult<Vec<f64>> {
    if let Ok(b) = PyBuffer::<f64>::get(o) {
        if b.dimensions() == 1 {
            return b.to_vec(o.py());
        }
    }
    Err(te("not a 1-D float64 array"))
}

/// mood_energy: None, or the per-second energy as float64 bytes.
#[pyfunction]
fn mixes_mood_energy<'py>(py: Python<'py>, moods: Option<Bound<'py, PyAny>>, duration: Bound<'py, PyAny>)
                          -> PyResult<Option<Bound<'py, PyBytes>>> {
    let Some(moods) = moods.filter(|m| !m.is_none()) else { return Ok(None) };
    let d = moods.cast::<PyDict>().map_err(te)?;
    let (Some(p), Some(a)) = (get(d, "party")?, get(d, "aggressive")?) else { return Ok(None) };
    let e: Vec<f64> = if let (Ok(p), Ok(a)) = (f32s(&p), f32s(&a)) {
        if p.len() != a.len() { return Err(te("lengths")); }
        p.iter().zip(&a).map(|(x, y)| ((x + y) / 2.0) as f64).collect()
    } else {
        let (p, a) = (f64s(&p)?, f64s(&a)?);
        if p.len() != a.len() { return Err(te("lengths")); }
        p.iter().zip(&a).map(|(x, y)| (x + y) / 2.0).collect()
    };
    let out = m::mood_energy(&e, f64_of(&duration)?).map_err(te)?;
    Ok(Some(PyBytes::new(py, &out.iter().flat_map(|x| x.to_ne_bytes()).collect::<Vec<u8>>())))
}

#[pyfunction]
#[pyo3(signature = (short, duration, n, length, hop, energy, energy_weight))]
fn mixes_highlights<'py>(py: Python<'py>, short: Bound<'py, PyAny>, duration: Bound<'py, PyAny>, n: i64, length: Bound<'py, PyAny>,
                         hop: Bound<'py, PyAny>, energy: Option<Bound<'py, PyAny>>, energy_weight: Bound<'py, PyAny>)
                         -> PyResult<Vec<Bound<'py, PyDict>>> {
    let s = match f32s(&short) {
        Ok(v) => v.into_iter().map(f64::from).collect(),
        Err(_) => f64s(&short)?,
    };
    let en = match energy.filter(|e| !e.is_none()) {
        Some(e) => Some(f64s(&e)?),
        None => None,
    };
    let clips = m::highlights(&s, f64_of(&duration)?, n, f64_of(&length)?, f64_of(&hop)?, en.as_deref(),
                              f64_of(&energy_weight)?).map_err(te)?;
    clips.into_iter().map(|c| {
        let d = PyDict::new(py);
        d.set_item("start", c.start)?;
        d.set_item("end", c.end)?;
        d.set_item("lufs", c.lufs)?;
        d.set_item("rise_lu", c.rise)?;
        if let Some(e) = c.energy {
            d.set_item("energy", e)?;
        }
        d.set_item("rank", c.rank)?;
        Ok(d)
    }).collect()
}

// ---------------------------------------------------------------------------- reading the history (stage 12b-1)

fn he(e: m::HistErr) -> PyErr {
    te(format!("{e:?}"))
}

#[pyfunction]
fn mixes_recording_start(name: &str) -> Option<[u32; 6]> {
    m::recording_start(name).map(m::civil)
}

#[pyfunction]
fn mixes_key_name(value: Option<&str>) -> Option<(&'static str, &'static str)> {
    m::key_name(value)
}

#[pyfunction]
fn mixes_tracks_tail(path: &str) -> Option<String> {
    m::tracks_tail(path)
}

#[pyfunction]
fn mixes_tracks_index(nml: std::path::PathBuf) -> PyResult<std::collections::HashMap<String, String>> {
    m::tracks_index(&nml).map_err(he)
}

type PlayRow = (bool, Option<String>, Option<String>, Option<String>, Option<f64>, Option<(&'static str, &'static str)>,
                i64, f64, String, bool);

fn rows(plays: Vec<m::HPlay>) -> Vec<PlayRow> {
    plays.into_iter().map(|p| (p.found, p.artist, p.title, p.path, p.bpm, p.key, p.start, p.seconds,
                               p.deck.to_string(), p.public)).collect()
}

/// tracklist.read_history: None = call again with the Tracks index; starts in micros (as `micros`).
#[pyfunction]
#[pyo3(signature = (path, index=None))]
fn mixes_read_history(path: std::path::PathBuf, index: Option<std::collections::HashMap<String, String>>)
    -> PyResult<Option<Vec<PlayRow>>> {
    Ok(m::read_history(&path, index.as_ref()).map_err(he)?.map(rows))
}

#[pyfunction]
fn mixes_overlap(plays: Vec<Bound<'_, PyDict>>, start: Bound<'_, PyAny>, duration: Bound<'_, PyAny>) -> PyResult<f64> {
    let mut ps = vec![];
    for p in &plays {
        let get = |k: &str| p.get_item(k)?.ok_or_else(|| te(k));
        ps.push((micros(&get("start")?)?, f64_of(&get("seconds")?)?));
    }
    m::overlap(&ps, micros(&start)?, f64_of(&duration)?).map_err(te)
}

/// tracklist.find_history over traktor_glob's files; `index` is _tracks_index, called only when needed.
#[pyfunction]
fn mixes_find_history(files: Vec<String>, start: Bound<'_, PyAny>, duration: Bound<'_, PyAny>, days_after: i64,
                      index: Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let mut failed: Option<PyErr> = None;
    let mut ix = || -> std::collections::HashMap<String, String> {
        match index.call0().and_then(|v| v.extract()) {
            Ok(v) => v,
            Err(e) => {
                failed.get_or_insert(e);
                Default::default()
            }
        }
    };
    let s = micros(&start)?;
    let d = f64_of(&duration)?;
    let out = m::find_history(&files, s, d, days_after, &mut ix);
    if let Some(e) = failed {
        return Err(e);
    }
    out.map_err(he)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    for f in [wrap_pyfunction!(mixes_parse_start, m)?, wrap_pyfunction!(mixes_place, m)?,
              wrap_pyfunction!(mixes_window, m)?, wrap_pyfunction!(mixes_slot, m)?,
              wrap_pyfunction!(mixes_key_relation, m)?, wrap_pyfunction!(mixes_camelot_step, m)?,
              wrap_pyfunction!(mixes_speed, m)?, wrap_pyfunction!(mixes_off_key, m)?,
              wrap_pyfunction!(mixes_pick_keylock, m)?, wrap_pyfunction!(mixes_key_check, m)?,
              wrap_pyfunction!(mixes_key_summary, m)?, wrap_pyfunction!(mixes_hold, m)?,
              wrap_pyfunction!(mixes_mixing_effect, m)?, wrap_pyfunction!(mixes_library, m)?,
              wrap_pyfunction!(mixes_anchor, m)?, wrap_pyfunction!(mixes_seconds, m)?,
              wrap_pyfunction!(mixes_fmt_time, m)?, wrap_pyfunction!(mixes_parse_offset, m)?,
              wrap_pyfunction!(mixes_to_video, m)?, wrap_pyfunction!(mixes_chapters, m)?,
              wrap_pyfunction!(mixes_tracks_heard, m)?, wrap_pyfunction!(mixes_describe_highlights, m)?,
              wrap_pyfunction!(mixes_runs, m)?, wrap_pyfunction!(mixes_mood_energy, m)?,
              wrap_pyfunction!(mixes_highlights, m)?, wrap_pyfunction!(mixes_recording_start, m)?,
              wrap_pyfunction!(mixes_key_name, m)?, wrap_pyfunction!(mixes_tracks_tail, m)?,
              wrap_pyfunction!(mixes_tracks_index, m)?, wrap_pyfunction!(mixes_read_history, m)?,
              wrap_pyfunction!(mixes_overlap, m)?, wrap_pyfunction!(mixes_find_history, m)?] {
        m.add_function(f)?;
    }
    Ok(())
}
