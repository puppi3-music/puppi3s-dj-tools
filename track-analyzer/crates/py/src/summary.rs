//! tracklist.summary: the terminal report of an analysed DJ mix (docs/RUST.md stage 12b-4). Values are printed as
//! Python's str() prints them; a value of a type the f-strings would treat differently raises TypeError, and
//! tracklist.py then runs its Python.

use pyo3::exceptions::{PyKeyError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyString};

fn te<E: std::fmt::Display>(e: E) -> PyErr {
    PyTypeError::new_err(e.to_string())
}

fn get<'py>(d: &Bound<'py, PyDict>, k: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
    d.get_item(k)
}

fn need<'py>(d: &Bound<'py, PyDict>, k: &str) -> PyResult<Bound<'py, PyAny>> {
    d.get_item(k)?.ok_or_else(|| PyKeyError::new_err(k.to_owned()))
}

fn dict<'py>(o: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    o.clone().cast_into::<PyDict>().map_err(te)
}

/// A truthy value, else None.
fn truthy<'py>(o: Option<Bound<'py, PyAny>>) -> PyResult<Option<Bound<'py, PyAny>>> {
    match o {
        Some(o) if o.is_truthy()? => Ok(Some(o)),
        _ => Ok(None),
    }
}

/// str(x) for the types the report prints (str, int, float, None); others are Python's.
fn st(o: &Bound<'_, PyAny>) -> PyResult<String> {
    if o.is_none() || o.is_instance_of::<PyString>() || o.is_instance_of::<PyInt>() || o.is_instance_of::<PyFloat>() {
        Ok(o.str()?.to_str()?.to_owned())
    } else {
        Err(te("a value of another type"))
    }
}

/// A float for a format spec (an int or float; a bool formats as Python's int would, so it is left to Python).
fn f(o: &Bound<'_, PyAny>) -> PyResult<f64> {
    if o.is_instance_of::<PyFloat>() || (o.is_instance_of::<PyInt>() && !o.is_instance_of::<PyBool>()) {
        o.extract()
    } else {
        Err(te("not a number"))
    }
}

fn pct(x: f64) -> String {
    format!("{:.0}%", x * 100.0)
}

fn rpad(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n >= w { s.to_owned() } else { format!("{s}{}", " ".repeat(w - n)) }
}

fn lpad(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n >= w { s.to_owned() } else { format!("{}{s}", " ".repeat(w - n)) }
}

/// format(x, ">w") of a str (anything else goes to Python: None has no such format).
fn lfmt(o: &Bound<'_, PyAny>, w: usize) -> PyResult<String> {
    if o.is_instance_of::<PyString>() {
        Ok(lpad(o.cast::<PyString>()?.to_str()?, w))
    } else if o.is_instance_of::<PyInt>() && !o.is_instance_of::<PyBool>() {
        Ok(lpad(&o.str()?.to_string(), w))
    } else {
        Err(te("not a str"))
    }
}

/// tracklist._cut.
fn cut(o: Option<Bound<'_, PyAny>>, n: usize) -> PyResult<String> {
    let text = match truthy(o)? {
        Some(t) => t.cast::<PyString>().map_err(te)?.to_str()?.to_owned(),
        None => String::new(),
    };
    Ok(if text.chars().count() <= n { text } else { format!("{}…", text.chars().take(n - 1).collect::<String>()) })
}

/// Path(p).name.
fn name(p: &str) -> String {
    let p = library::mixtools::posix_str(p);
    if p == "." || p == "/" || p == "//" { String::new() } else { p.rsplit('/').next().unwrap_or("").to_owned() }
}

fn genres(g: Option<Bound<'_, PyAny>>) -> PyResult<String> {
    let mut out = vec![];
    if let Some(g) = truthy(g)? {
        for x in g.try_iter()? {
            out.push(need(&dict(&x?)?, "genre")?.cast_into::<PyString>().map_err(te)?.to_str()?.to_owned());
        }
    }
    Ok(if out.is_empty() { "?".into() } else { out.join(" / ") })
}

fn top4(xs: Option<Bound<'_, PyAny>>) -> PyResult<String> {
    let mut out = vec![];
    if let Some(xs) = truthy(xs)? {
        for s in xs.try_iter()?.take(4) {
            let s = dict(&s?)?;
            out.push(format!("{} {:.2}", st(&need(&s, "style")?)?, f(&need(&s, "score")?)?));
        }
    }
    Ok(out.join(", "))
}

fn strs(o: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    o.try_iter()?.map(|v| Ok(v?.cast_into::<PyString>().map_err(te)?.to_str()?.to_owned())).collect()
}

/// numpy's median of the segments' BPMs, int() of it.
fn median_int(v: &[f64]) -> PyResult<i64> {
    let m = analysis::groove::median(v);
    if !m.is_finite() {
        return Err(te("int() of a non-finite median"));
    }
    Ok(m.trunc() as i64)
}

#[pyfunction]
fn mixes_summary(py: Python<'_>, result: &Bound<'_, PyDict>) -> PyResult<String> {
    let file = need(result, "file")?;
    let mut lines = vec![format!("DJ mix: {} ({})", name(file.cast::<PyString>().map_err(te)?.to_str()?), st(&need(result, "duration")?)?),
                         String::new()];
    if let Some(sk) = truthy(get(result, "tracklist_skipped")?)? {
        lines.push(format!("  No tracklist check: {}", st(&sk)?));
        lines.push(String::new());
    }
    let raw = top4(get(result, "discogs_styles")?)?;
    if truthy(get(result, "dj_genre_uncorrected")?)?.is_some() {
        lines.push(format!("  Genre      {}  (DJ genres, psy limited)", genres(get(result, "dj_genre")?)?));
        let limited = top4(get(result, "discogs_styles_limited")?)?;
        if !limited.is_empty() {
            lines.push(format!("  Styles     {limited}  (Discogs styles, psy limited)"));
        }
        lines.push(format!("  As heard   {}  (no limit: sped up, the models hear psy in most music)",
                           genres(Some(need(result, "dj_genre_uncorrected")?))?));
        if !raw.is_empty() {
            lines.push(format!("             {raw}"));
        }
    } else {
        lines.push(format!("  Genre      {}  (DJ genres)", genres(get(result, "dj_genre")?)?));
        if !raw.is_empty() {
            lines.push(format!("  Styles     {raw}  (Discogs styles)"));
        }
    }
    let tl: Vec<Bound<'_, PyDict>> = match get(result, "timeline")? {
        Some(t) => t.try_iter()?.map(|s| dict(&s?)).collect::<PyResult<_>>()?,
        None => vec![],
    };
    let mut bpms = vec![];
    for s in &tl {
        if let Some(b) = truthy(get(s, "bpm")?)? {
            bpms.push(b);
        }
    }
    if !bpms.is_empty() {
        let vals = bpms.iter().map(f).collect::<PyResult<Vec<f64>>>()?;
        if vals.iter().any(|v| v.is_nan()) {
            return Err(te("a NaN BPM"));
        }
        // min() and max() keep the first of equal values
        let (mut lo, mut hi) = (0, 0);
        for (i, v) in vals.iter().enumerate() {
            if *v < vals[lo] { lo = i }
            if *v > vals[hi] { hi = i }
        }
        let mut line = format!("  Tempo      {} BPM", median_int(&vals)?);
        if vals[hi] - vals[lo] > 1.0 {
            line += &format!(" (segments {}-{})", st(&bpms[lo])?, st(&bpms[hi])?);
        }
        lines.push(line);
    }
    if let Some(loud) = truthy(get(result, "loudness")?)? {
        let loud = dict(&loud)?;
        lines.push(format!("  Loudness   {} LUFS, range {} LU", st(&need(&loud, "integrated_lufs")?)?,
                           st(&need(&loud, "loudness_range_lu")?)?));
    }
    if let Some(md) = get(result, "mood")? {
        let mut moods = vec![];
        for (k, v) in dict(&md)?.iter() {
            let x = f(&v)?;
            if x.is_nan() {
                return Err(te("a NaN mood"));
            }
            moods.push((st(&k)?, x));
        }
        moods.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap()); // sorted(key=-v): stable
        if !moods.is_empty() {
            let mut line = format!("  Mood       {}", moods.iter().take(3).map(|(m, v)| format!("{m} {v:.2}")).collect::<Vec<_>>().join(", "));
            if let Some(vs) = get(result, "vocal_share")? {
                line += &format!("; vocals in {}", pct(f(&vs)?));
            }
            lines.push(line);
        }
    }
    if let Some(mx) = truthy(get(result, "mixing")?)? {
        let parts = dict(&mx)?.iter().map(|(k, v)| Ok(format!("{}: {}", st(&k)?, strs(&v)?.join(", "))))
            .collect::<PyResult<Vec<_>>>()?;
        lines.push(format!("  Mixing     {}  (vs the tracks alone at that tempo)", parts.join("; ")));
    }

    let report = truthy(get(result, "tracklist")?)?.map(|r| dict(&r)).transpose()?;
    if let Some(report) = &report {
        let k = dict(&need(report, "keylock")?)?;
        let tracks: Vec<Bound<'_, PyDict>> = need(report, "tracks")?.try_iter()?.map(|t| dict(&t?)).collect::<PyResult<_>>()?;
        let history = need(report, "history")?;
        lines.push(String::new());
        lines.push(format!("  Tracklist  {} tracks from {}", tracks.len(), name(history.cast::<PyString>().map_err(te)?.to_str()?)));
        lines.push(format!("             recording started {}; two or more decks playing {} of the time",
                           st(&need(report, "recording_start")?)?, pct(f(&need(report, "overlap_share")?)?)));
        let mut line = format!("  Key lock   {} ({} keys fit on, {} off); blends take ~{} s", st(&need(&k, "verdict")?)?,
                               st(&need(&k, "matches_with_keylock_on")?)?, st(&need(&k, "matches_with_keylock_off")?)?,
                               st(&need(&k, "blend_lag_seconds")?)?);
        if let Some(per) = truthy(get(&k, "matches_per_lag")?)? {
            let parts = dict(&per)?.iter().map(|(l, n)| Ok(format!("{} s {}", st(&l)?, st(&n)?))).collect::<PyResult<Vec<_>>>()?;
            line += &format!(" (keys matching per lag: {})", parts.join(", "));
        }
        lines.push(line);
        lines.push(format!("  Keys       {}", st(&need(&k, "summary")?)?));
        if let Some(tr) = truthy(get(report, "transitions")?)? {
            let parts = dict(&tr)?.iter().map(|(k, n)| Ok(format!("{} {}", st(&n)?, st(&k)?))).collect::<PyResult<Vec<_>>>()?;
            lines.push(format!("  Changes    {}  (key to key as heard, on the Camelot wheel)", parts.join(", ")));
        }
        lines.push(String::new());
        lines.push(format!("  {}  {}  {} {}  {} {}  {} genre in the mix", lpad("#", 2), lpad("start", 7), rpad("track", 34),
                           lpad("bpm", 9), lpad("key", 3), lpad("heard", 5), rpad("library genre", 22)));
        for t in &tracks {
            let mut parts = vec![];
            for key in ["artist", "title"] {
                if let Some(x) = truthy(get(t, key)?)? {
                    parts.push(x.cast_into::<PyString>().map_err(te)?.to_str()?.to_owned());
                }
            }
            let nm = parts.join(" - ");
            let bpm_of = || -> PyResult<String> { get(t, "bpm")?.map_or(Ok("?".into()), |b| st(&b)) };
            let bpm = match truthy(get(t, "played_bpm")?)? {
                Some(pb) => format!("{}>{}", bpm_of()?, st(&pb)?),
                None => bpm_of()?,
            };
            let check = match get(t, "key_check")? {
                Some(c) => c.cast_into::<PyString>().map_err(te)?.to_str()?.to_owned(),
                None => String::new(),
            };
            let sign = [("match", "✓"), ("neighbour", "~"), ("relative major/minor", "~")].iter()
                .find(|(c, _)| check.starts_with(c)).map_or(if check.is_empty() { " " } else { "✗" }, |(_, v)| v);
            let empty = PyString::new(py, "").into_any();
            let or_empty = |k: &str| -> PyResult<Bound<'_, PyAny>> { Ok(get(t, k)?.unwrap_or_else(|| empty.clone())) };
            lines.push(format!("  {}  {}  {} {}  {} {}{} {} {}", lfmt(&need(t, "n")?, 2)?, lfmt(&need(t, "start")?, 7)?,
                               rpad(&cut(Some(PyString::new(py, &nm).into_any()), 34)?, 34), lpad(&bpm, 9),
                               lfmt(&or_empty("camelot")?, 3)?, lfmt(&or_empty("heard_camelot")?, 5)?, sign,
                               rpad(&cut(get(t, "library_genre")?, 22)?, 22), st(&or_empty("genre")?)?));
        }
        lines.push("  key: ✓ match, ~ one step on the Camelot wheel, ✗ different (may be the other deck)".into());
    }

    if let Some(ch) = truthy(get(result, "chapters")?)? {
        lines.push(String::new());
        lines.push("  YouTube chapters (paste into the description; Intro = the video before the music)".into());
        for c in ch.try_iter()? {
            lines.push(format!("    {}", st(&c?)?));
        }
    }
    if let Some(hs) = truthy(get(result, "highlights")?)? {
        let hs: Vec<Bound<'_, PyDict>> = hs.try_iter()?.map(|h| dict(&h?)).collect::<PyResult<_>>()?;
        let video = hs.iter().map(|h| h.contains("video")).collect::<PyResult<Vec<bool>>>()?.into_iter().any(|x| x);
        let where_ = if video { "video" } else { "recording (add --offset for video)" };
        lines.push(String::new());
        lines.push(format!("  Clip suggestions ({where_} times; nudge to the nearest bar in your editor)"));
        for (i, h) in hs.iter().enumerate() {
            let span = match truthy(get(h, "video")?)? {
                Some(v) => st(&v)?,
                None => format!("{}-{}", st(&need(h, "start")?)?, st(&need(h, "end")?)?),
            };
            let r = f(&need(h, "rise_lu")?)?;
            let rise = if r > 1.0 { format!(", rises {r:+.1} LU") } else { String::new() };
            let best = match truthy(get(h, "rank")?)? {
                Some(rk) if hs.len() > 1 => format!("  #{} best", st(&rk)?),
                _ => String::new(),
            };
            let energy = match get(h, "energy")?.filter(|e| !e.is_none()) {
                Some(e) => format!(", energy {:.2}", f(&e)?),
                None => String::new(),
            };
            let track = match truthy(get(h, "track")?)? {
                Some(t) => format!("  ({})", st(&t)?),
                None => String::new(),
            };
            lines.push(format!("    Clip {}: {span}{best}  {} LUFS{rise}{energy}{track}", i + 1, st(&need(h, "lufs")?)?));
        }
    }
    if truthy(get(result, "standalone")?)?.is_some() {
        let tlmod = py.import("dj_track_analyzer.tracklist")?;
        let chapters = tlmod.getattr("chapters")?.call1((result, 0))?;
        let sl = py.import("dj_track_analyzer.standalone")?.getattr("summary_lines")?.call1((result, chapters))?;
        lines.extend(strs(&sl)?);
    }
    if !tl.is_empty() {
        let tlist = PyList::new(py, &tl)?.into_any();
        lines.push(String::new());
        lines.push("  Timeline (genre)".into());
        lines.extend(crate::mixes::mixes_runs(tlist.clone(), "dj_genre")?.into_iter().map(|r| format!("    {r}")));
        if report.is_none() {
            lines.push(String::new());
            lines.push("  Timeline (key)".into());
            lines.extend(crate::mixes::mixes_runs(tlist, "camelot")?.into_iter().map(|r| format!("    {r}")));
            if truthy(get(result, "tracklist_skipped")?)?.is_none() {
                lines.push(String::new());
                lines.push("  Add --tracklist to check this against Traktor's history of the session.".into());
            }
        }
    }
    Ok(lines.join("\n"))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(mixes_summary, m)?)
}
