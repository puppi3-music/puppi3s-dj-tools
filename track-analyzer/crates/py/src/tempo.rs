//! The bindings of crates/library's tempo.rs and lexicon.rs (docs/RUST.md stage 11a). A value they don't take
//! raises TypeError, and tempo.py / lexicon.py then run their Python (as plans.rs).

use std::collections::{HashMap, HashSet};

use library::lexicon as lx;
use library::tempo as t;
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyString};

fn val(o: Option<Bound<'_, PyAny>>) -> PyResult<lx::Val> {
    let Some(o) = o else { return Ok(lx::Val::Nil) };
    if o.is_none() {
        Ok(lx::Val::Nil)
    } else if o.is_instance_of::<PyBool>() {
        Err(PyTypeError::new_err("bool"))
    } else if o.is_instance_of::<PyInt>() {
        Ok(lx::Val::Int(o.extract()?))
    } else if o.is_instance_of::<PyFloat>() {
        Ok(lx::Val::Float(o.extract()?))
    } else if o.is_instance_of::<PyString>() {
        Ok(lx::Val::Str(o.extract()?))
    } else {
        Err(PyTypeError::new_err("not a Lexicon value"))
    }
}

fn val_py<'py>(py: Python<'py>, v: &lx::Val) -> PyResult<Bound<'py, PyAny>> {
    Ok(match v {
        lx::Val::Nil => py.None().into_bound(py),
        lx::Val::Int(i) => i.into_pyobject(py)?.into_any(),
        lx::Val::Float(f) => f.into_pyobject(py)?.into_any(),
        lx::Val::Str(s) => s.into_pyobject(py)?.into_any(),
    })
}

fn opt_str(d: &Bound<'_, PyDict>, k: &str) -> PyResult<Option<String>> {
    match d.get_item(k)? {
        Some(v) if !v.is_none() => Ok(Some(v.extract()?)),
        _ => Ok(None),
    }
}

fn track(d: &Bound<'_, PyAny>) -> PyResult<lx::Track> {
    let d = d.cast::<PyDict>()?;
    let id = d.get_item("id")?.ok_or_else(|| PyTypeError::new_err("no id"))?;
    let id = match val(Some(id))? {
        lx::Val::Int(i) => i.to_string(),
        lx::Val::Str(s) => s,
        _ => return Err(PyTypeError::new_err("id")),
    };
    let title = match val(d.get_item("title")?)? {
        lx::Val::Nil => None,
        lx::Val::Str(s) => Some(s),
        _ => return Err(PyTypeError::new_err("title")),
    };
    Ok(lx::Track {
        id,
        location: opt_str(d, "location")?,
        title,
        genre: val(d.get_item("genre")?)?,
        color: val(d.get_item("color")?)?,
        comment: val(d.get_item("comment")?)?,
        energy: val(d.get_item("energy")?)?,
    })
}

#[pyfunction]
fn lexicon_paths(location: Option<&str>) -> Vec<String> {
    lx::paths(location)
}

#[pyfunction]
fn lexicon_smartlist_rule(genre: &str) -> String {
    lx::smartlist_rule(genre)
}

/// `build` after the view query: (changes, stats with examples, genres).
#[pyfunction]
fn lexicon_build<'py>(py: Python<'py>, tracks: Vec<Bound<'py, PyAny>>,
                      view: Vec<(String, Option<String>, Option<f64>, Option<f64>, Option<i64>)>,
                      genre_held: HashSet<String>, colour_held: HashSet<String>)
                      -> PyResult<(Bound<'py, PyDict>, Bound<'py, PyDict>, Vec<String>)> {
    let tracks = tracks.iter().map(track).collect::<PyResult<Vec<_>>>()?;
    let view: Vec<lx::ViewRow> = view.into_iter().map(|(path, genres_multi, color_position, native_color_position, hype)|
        lx::ViewRow { path, genres_multi, color_position, native_color_position, hype }).collect();
    let b = lx::build(&tracks, &view, &genre_held, &colour_held).map_err(PyTypeError::new_err)?;
    let changes = PyDict::new(py);
    for c in &b.changes {
        let d = PyDict::new(py);
        d.set_item("title", &c.title)?;
        for (f, cur, v) in &c.fields {
            d.set_item(*f, PyList::new(py, [val_py(py, cur)?, val_py(py, v)?])?)?;
        }
        changes.set_item(&c.id, d)?;
    }
    let stats = PyDict::new(py);
    for (k, n) in &b.stats {
        stats.set_item(*k, n)?;
    }
    stats.set_item("examples", &b.examples)?;
    Ok((changes, stats, b.genres))
}

/// `unload`'s plan: ({id: {field: yours}} for each track still in Lexicon, restored, kept_your_changes,
/// gone_from_lexicon, kept).
#[pyfunction]
fn lexicon_restore<'py>(py: Python<'py>, state: Bound<'py, PyDict>, now: Vec<Bound<'py, PyAny>>)
                        -> PyResult<(Bound<'py, PyDict>, i64, i64, i64, Vec<String>)> {
    let mut st: Vec<lx::Remembered> = Vec::new();
    for (tid, ch) in state.iter() {
        let ch = ch.cast::<PyDict>()?;
        let title: String = ch.get_item("title")?.ok_or_else(|| PyTypeError::new_err("title"))?.extract()?;
        let mut fields = Vec::new();
        for f in lx::FIELDS {
            if let Some(p) = ch.get_item(f)? {
                let p: Vec<Bound<PyAny>> = p.extract()?; // [yours, view], a list as JSON gives it
                let [a, b]: [Bound<PyAny>; 2] = p.try_into().map_err(|_| PyTypeError::new_err("not a pair"))?;
                fields.push((f.to_string(), val(Some(a))?, val(Some(b))?));
            }
        }
        st.push((tid.extract()?, title, fields));
    }
    let mut by = HashMap::new();
    for t in &now {
        let t = track(t)?;
        by.insert(t.id.clone(), t);
    }
    let r = lx::restore(&st, &by);
    let edits = PyDict::new(py);
    for (tid, e) in &r.edits {
        let d = PyDict::new(py);
        for (f, v) in e {
            d.set_item(f, val_py(py, v)?)?;
        }
        edits.set_item(tid, d)?;
    }
    Ok((edits, r.restored, r.kept_your_changes, r.gone_from_lexicon, r.kept))
}

#[pyfunction]
fn tempo_shifted_colour(yours: Option<i64>, view_pos: Option<f64>, native_pos: Option<f64>) -> PyResult<Option<i64>> {
    t::shifted_colour(yours, view_pos, native_pos).map_err(PyValueError::new_err)
}

/// ((path, artist, title, filename, source_bpm, genre, genres_multi, color_position, native_color_position, hype),
///  (native genre, native genres_multi, traktor_color, native hype))
type JoinedRow = ((String, Option<String>, Option<String>, Option<String>, Option<f64>, Option<String>, Option<String>,
                   Option<f64>, Option<f64>, Option<i64>), (Option<String>, Option<String>, Option<String>, Option<i64>));

fn joined(rows: Vec<JoinedRow>) -> Vec<t::Joined> {
    rows.into_iter().map(|(r, n)| t::Joined {
        path: r.0, artist: r.1, title: r.2, filename: r.3, source_bpm: r.4, genre: r.5, genres_multi: r.6,
        color_position: r.7, native_color_position: r.8, hype: r.9, native_genre: n.0, native_genres_multi: n.1,
        traktor_color: n.2, native_hype: n.3,
    }).collect()
}

fn compared<'py>(py: Python<'py>, c: &t::Compared) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("path", &c.path)?;
    d.set_item("artist", &c.artist)?;
    d.set_item("title", &c.title)?;
    d.set_item("filename", &c.filename)?;
    d.set_item("source_bpm", c.source_bpm)?;
    d.set_item("tempo_change_pct", c.tempo_change_pct)?;
    d.set_item("native_genres", &c.native_genres)?;
    d.set_item("genres", &c.genres)?;
    d.set_item("native_genre", &c.native_genre)?;
    d.set_item("genre", &c.genre)?;
    d.set_item("your_colour", &c.your_colour)?;
    d.set_item("colour_shift", c.colour_shift)?;
    d.set_item("colour_at_bpm", &c.colour_at_bpm)?;
    d.set_item("native_hype", c.native_hype)?;
    d.set_item("hype", c.hype)?;
    Ok(d)
}

#[pyfunction]
fn tempo_compare<'py>(py: Python<'py>, bpm: f64, rows: Vec<JoinedRow>) -> PyResult<Vec<Bound<'py, PyDict>>> {
    let c = t::compare(bpm, &joined(rows)).map_err(PyValueError::new_err)?;
    c.iter().map(|c| compared(py, c)).collect()
}

fn counts<'py>(py: Python<'py>, c: &[(String, i64)]) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    for (k, n) in c {
        d.set_item(k, n)?;
    }
    Ok(d)
}

fn briefs<'py>(py: Python<'py>, b: &[t::Brief]) -> PyResult<Bound<'py, PyList>> {
    let l = PyList::empty(py);
    for r in b {
        let d = PyDict::new(py);
        d.set_item("track", &r.track)?;
        d.set_item("bpm", r.bpm)?;
        d.set_item("genres", &r.genres)?;
        d.set_item("colour", &r.colour)?;
        d.set_item("hype", &r.hype)?;
        l.append(d)?;
    }
    Ok(l)
}

/// `report` of the joined rows, "bpm" first as given; None when there are none (Python raises its SystemExit).
#[pyfunction]
fn tempo_report<'py>(py: Python<'py>, bpm: Bound<'py, PyAny>, limit: usize, rows: Vec<JoinedRow>)
                     -> PyResult<Option<Bound<'py, PyDict>>> {
    let c = t::compare(bpm.extract()?, &joined(rows)).map_err(PyValueError::new_err)?;
    let Some(r) = t::report(&c, limit).map_err(PyTypeError::new_err)? else { return Ok(None) };
    let d = PyDict::new(py);
    d.set_item("bpm", bpm)?;
    d.set_item("tracks", r.tracks)?;
    let tc = PyDict::new(py);
    tc.set_item("min_pct", r.min_pct)?;
    tc.set_item("median_pct", r.median_pct)?;
    tc.set_item("max_pct", r.max_pct)?;
    d.set_item("tempo_change", tc)?;
    d.set_item("genres_native", counts(py, &r.genres_native)?)?;
    d.set_item("genres_at_bpm", counts(py, &r.genres_at_bpm)?)?;
    d.set_item("genre_changed", r.genre_changed)?;
    let flips = PyList::empty(py);
    for (a, b, n) in &r.genre_flips {
        let f = PyDict::new(py);
        f.set_item("from", a)?;
        f.set_item("to", b)?;
        f.set_item("tracks", n)?;
        flips.append(f)?;
    }
    d.set_item("genre_flips", flips)?;
    d.set_item("colour_mean_shift", r.colour_mean_shift)?;
    d.set_item("colour_changed", r.colour_changed)?;
    d.set_item("colours_coloured_tracks", r.colours_coloured_tracks)?;
    d.set_item("colours_native", counts(py, &r.colours_native)?)?;
    d.set_item("colours_at_bpm", counts(py, &r.colours_at_bpm)?)?;
    let by = PyDict::new(py);
    for c in &r.by_your_colour {
        let e = PyDict::new(py);
        e.set_item("tracks", c.tracks)?;
        e.set_item("mean_shift", c.mean_shift)?;
        e.set_item("now", counts(py, &c.now)?)?;
        by.set_item(&c.name, e)?;
    }
    d.set_item("by_your_colour", by)?;
    d.set_item("hardest_turns", briefs(py, &r.hardest_turns)?)?;
    d.set_item("prettiest_turns", briefs(py, &r.prettiest_turns)?)?;
    d.set_item("most_hype", briefs(py, &r.most_hype)?)?;
    d.set_item("hype_risers", briefs(py, &r.hype_risers)?)?;
    Ok(Some(d))
}

fn item<'py, T: for<'a> FromPyObject<'a, 'py>>(d: &Bound<'py, PyDict>, k: &str) -> PyResult<T> {
    d.get_item(k)?.ok_or_else(|| PyTypeError::new_err(k.to_string()))?.extract().map_err(Into::into)
}

fn counts_from(d: &Bound<'_, PyDict>, k: &str) -> PyResult<Vec<(String, i64)>> {
    let c: Bound<PyDict> = item(d, k)?;
    c.iter().map(|(a, b)| Ok((a.extract()?, b.extract()?))).collect()
}

fn briefs_from(d: &Bound<'_, PyDict>, k: &str) -> PyResult<Vec<t::Brief>> {
    let l: Vec<Bound<PyDict>> = item(d, k)?;
    l.iter().map(|b| Ok(t::Brief { track: item(b, "track")?, bpm: item(b, "bpm")?, genres: item(b, "genres")?,
                                   colour: item(b, "colour")?, hype: item(b, "hype")? })).collect()
}

/// `report_text` of a `report` dict.
#[pyfunction]
fn tempo_report_text(d: Bound<'_, PyDict>) -> PyResult<String> {
    let tc: Bound<PyDict> = item(&d, "tempo_change")?;
    let flips: Vec<Bound<PyDict>> = item(&d, "genre_flips")?;
    let by: Bound<PyDict> = item(&d, "by_your_colour")?;
    let r = t::Report {
        tracks: item(&d, "tracks")?,
        min_pct: item(&tc, "min_pct")?,
        median_pct: item(&tc, "median_pct")?,
        max_pct: item(&tc, "max_pct")?,
        genres_native: counts_from(&d, "genres_native")?,
        genres_at_bpm: counts_from(&d, "genres_at_bpm")?,
        genre_changed: item(&d, "genre_changed")?,
        genre_flips: flips.iter().map(|f| Ok((item(f, "from")?, item(f, "to")?, item(f, "tracks")?))).collect::<PyResult<_>>()?,
        colour_mean_shift: item(&d, "colour_mean_shift")?,
        colour_changed: item(&d, "colour_changed")?,
        colours_coloured_tracks: item(&d, "colours_coloured_tracks")?,
        colours_native: counts_from(&d, "colours_native")?,
        colours_at_bpm: counts_from(&d, "colours_at_bpm")?,
        by_your_colour: by.iter().map(|(k, v)| {
            let v = v.cast_into::<PyDict>()?;
            Ok(t::ByColour { name: k.extract()?, tracks: item(&v, "tracks")?, mean_shift: item(&v, "mean_shift")?,
                             now: counts_from(&v, "now")? })
        }).collect::<PyResult<_>>()?,
        hardest_turns: briefs_from(&d, "hardest_turns")?,
        prettiest_turns: briefs_from(&d, "prettiest_turns")?,
        most_hype: briefs_from(&d, "most_hype")?,
        hype_risers: briefs_from(&d, "hype_risers")?,
    };
    Ok(t::report_text(item(&d, "bpm")?, &r))
}

type ViewTuple = (String, Option<String>, Option<f64>, Option<f64>, Option<i64>);
type ChangeTuple = (String, Option<String>, Option<String>);

/// build_view's pass. rows: (path, genres_multi, color_position, native_color_position, hype); returns (text,
/// [(key, [(field, yours, view)])], the 9 counts, examples, genres_seen).
#[pyfunction]
#[allow(clippy::type_complexity)]
fn tempo_build_view(py: Python<'_>, text: &str, rows: Vec<ViewTuple>, genre_held: Vec<String>,
                    colour_held: Vec<String>)
    -> PyResult<(String, Vec<(String, Vec<ChangeTuple>)>, Vec<i64>, Vec<String>, Vec<String>)> {
    let mut view = HashMap::new();
    for (path, genres_multi, color_position, native_color_position, hype) in rows {
        view.insert(path.clone(), t::ViewEntry { path, genres_multi, color_position, native_color_position, hype });
    }
    let (genre_held, colour_held): (HashSet<_>, HashSet<_>) = (genre_held.into_iter().collect(), colour_held.into_iter().collect());
    let p = py.detach(|| t::build_view_pass(text, &view, &genre_held, &colour_held))
        .map_err(|e| crate::traktor::err(py, e))?;
    Ok((p.text, p.remembered, p.counts.to_vec(), p.examples, p.genres_seen))
}

/// unload's pass. tracks: [(key, [(field, yours, view)])]; returns (text, restored, kept_your_changes, kept).
#[pyfunction]
fn tempo_unload(py: Python<'_>, text: &str, tracks: Vec<(String, Vec<ChangeTuple>)>)
    -> PyResult<(String, i64, i64, Vec<String>)> {
    let tracks: HashMap<_, _> = tracks.into_iter().collect();
    let p = py.detach(|| t::unload_pass(text, &tracks)).map_err(|e| crate::traktor::err(py, e))?;
    Ok((p.text, p.restored, p.kept_your_changes, p.kept))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    for f in [wrap_pyfunction!(lexicon_paths, m)?, wrap_pyfunction!(lexicon_smartlist_rule, m)?,
              wrap_pyfunction!(lexicon_build, m)?, wrap_pyfunction!(lexicon_restore, m)?,
              wrap_pyfunction!(tempo_shifted_colour, m)?, wrap_pyfunction!(tempo_compare, m)?,
              wrap_pyfunction!(tempo_report, m)?, wrap_pyfunction!(tempo_report_text, m)?,
              wrap_pyfunction!(tempo_build_view, m)?, wrap_pyfunction!(tempo_unload, m)?] {
        m.add_function(f)?;
    }
    Ok(())
}
