//! The pure parts of mixreport.py, clips.py, clipdesc.py and standalone.py (docs/RUST.md stage 12a-2a), on the
//! saved results as Python holds them (`Json`: ordered dicts, Python's float repr). Python's rules kept: `x or {}`,
//! `dict.get` defaults, `sum()` left to right from 0 (Python 3.11), numpy's pairwise mean, `round(x, n)`, `max` and
//! `Counter.most_common(1)` keeping the first of equals, `min(b, y)` / `max(a, x)` with NaN, list indexes that wrap.
//! Every `Err` is a value Python takes differently or raises on: the caller then runs its Python, which gives its
//! own result or error.

use crate::mixes::{fmt_time, np_sum, parse_offset, round_to, seconds as tl_seconds, strptime};
use crate::py;
use store::pyjson::{float_repr, Json};

type R<T> = Result<T, String>;

static EMPTY_OBJ: Json = Json::Object(Vec::new());
static EMPTY_LIST: Json = Json::List(Vec::new());

fn bad<T>(what: &str) -> R<T> {
    Err(format!("TypeError: {what}"))
}

fn items(o: &Json) -> R<&[(String, Json)]> {
    match o {
        Json::Object(v) => Ok(v),
        _ => bad("not a dict"),
    }
}

/// `o.get(k)` on a dict (None where missing).
fn get<'a>(o: &'a Json, k: &str) -> R<Option<&'a Json>> {
    Ok(items(o)?.iter().find(|(key, _)| key == k).map(|(_, v)| v).filter(|v| !matches!(v, Json::Null)))
}

/// `o.get(k, default)`: a stored None stays None.
fn get_or<'a>(o: &'a Json, k: &str, default: &'a Json) -> R<&'a Json> {
    Ok(items(o)?.iter().find(|(key, _)| key == k).map_or(default, |(_, v)| v))
}

/// `o[k]`.
fn need<'a>(o: &'a Json, k: &str) -> R<&'a Json> {
    items(o)?.iter().find(|(key, _)| key == k).map(|(_, v)| v).ok_or_else(|| format!("KeyError: {k}"))
}

/// `(x or {})`, which must then be a dict.
fn obj_or(x: Option<&Json>) -> R<&Json> {
    match x {
        Some(v) if v.truthy() => {
            items(v)?;
            Ok(v)
        }
        _ => Ok(&EMPTY_OBJ),
    }
}

fn list(x: &Json) -> R<&[Json]> {
    match x {
        Json::List(v) => Ok(v),
        _ => bad("not a list"),
    }
}

/// `(x or [])`, which must then be a list.
fn list_or(x: Option<&Json>) -> R<&[Json]> {
    match x {
        Some(v) if v.truthy() => list(v),
        _ => Ok(&[]),
    }
}

fn truthy(x: Option<&Json>) -> bool {
    x.is_some_and(Json::truthy)
}

fn num(x: &Json) -> R<f64> {
    match x {
        Json::Int(i) if i.unsigned_abs() <= 1 << 53 => Ok(*i as f64),
        Json::Float(f) => Ok(*f),
        Json::Bool(b) => Ok(*b as i64 as f64),
        _ => bad("not a number"),
    }
}

fn float(x: &Json) -> R<f64> {
    match x {
        Json::Float(f) => Ok(*f),
        _ => bad("not a float"),
    }
}

fn s(x: &Json) -> R<&str> {
    match x {
        Json::Str(v) => Ok(v),
        _ => bad("not a str"),
    }
}

/// `str(x)` (an f-string's `{x}`) of a scalar.
pub fn py_str(x: &Json) -> R<String> {
    Ok(match x {
        Json::Null => "None".into(),
        Json::Bool(b) => (if *b { "True" } else { "False" }).into(),
        Json::Int(i) => i.to_string(),
        Json::Float(f) => float_repr(*f),
        Json::Str(v) => v.clone(),
        _ => return bad("a container in a text"),
    })
}

/// `format(x, ".{p}f")` (`plus`: "+.{p}f").
pub fn fmt_f(x: f64, p: usize, plus: bool) -> String {
    let sign = if plus && x.is_sign_positive() { "+" } else { "" };
    if x.is_nan() {
        return format!("{sign}nan");
    }
    if x.is_infinite() {
        return format!("{sign}{}", if x > 0.0 { "inf" } else { "-inf" });
    }
    format!("{sign}{x:.p$}")
}

fn fmt_n(x: &Json, p: usize) -> R<String> {
    Ok(fmt_f(num(x)?, p, false))
}

/// Python's `==` between saved values (1 == 1.0 == True).
fn py_eq(a: &Json, b: &Json) -> bool {
    match (a, b) {
        (Json::Int(_) | Json::Float(_) | Json::Bool(_), Json::Int(_) | Json::Float(_) | Json::Bool(_)) => {
            match (a, b) {
                (Json::Int(x), Json::Int(y)) => x == y,
                _ => num(a).ok() == num(b).ok() && num(a).is_ok(),
            }
        }
        (Json::List(x), Json::List(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| py_eq(p, q)),
        _ => a == b,
    }
}

fn hashable(x: &Json) -> R<()> {
    match x {
        Json::List(_) | Json::Object(_) => bad("unhashable"),
        Json::Float(f) if f.is_nan() => bad("NaN key"), // a NaN key finds itself only by identity
        _ => Ok(()),
    }
}

/// `{key(x): x for x in xs}[k]`: the last one with an equal key.
fn last_by<'a>(xs: &'a [Json], field: &str, k: &Json) -> R<&'a Json> {
    hashable(k)?;
    let mut hit = None;
    for x in xs {
        let key = need(x, field)?;
        hashable(key)?;
        if py_eq(key, k) {
            hit = Some(x);
        }
    }
    hit.ok_or_else(|| "KeyError".into())
}

fn contains(xs: &[Json], k: &Json) -> bool {
    xs.iter().any(|x| py_eq(x, k))
}

/// `min(b, y)` / `max(a, x)`: the first unless the second is strictly smaller / larger.
fn pmin(b: f64, y: f64) -> f64 {
    if y < b { y } else { b }
}

fn pmax(a: f64, x: f64) -> f64 {
    if x > a { x } else { a }
}

/// `max(xs)` of floats: the first unless a later one is strictly larger.
fn first_max(xs: impl IntoIterator<Item = f64>) -> Option<f64> {
    xs.into_iter().fold(None, |m, x| Some(match m {
        Some(b) if !(x > b) => b,
        _ => x,
    }))
}

pub fn np_mean(xs: &[f64]) -> f64 {
    np_sum(xs) / xs.len() as f64
}

/// `Counter(...).most_common(1)[0][0]` over (key, weight) in order of first appearance.
fn most_common<K: PartialEq + Clone>(xs: impl IntoIterator<Item = (K, f64)>) -> Option<K> {
    let mut by: Vec<(K, f64)> = vec![];
    for (k, w) in xs {
        match by.iter_mut().find(|(c, _)| *c == k) {
            Some(e) => e.1 += w,
            None => by.push((k, 0.0 + w)),
        }
    }
    let mut best: Option<&(K, f64)> = None;
    for e in &by {
        if best.is_none_or(|b| e.1 > b.1) {
            best = Some(e);
        }
    }
    best.map(|b| b.0.clone())
}

fn file_name(d: &Json) -> R<Json> {
    Ok(Json::Str(match get(d, "file")? {
        Some(f) if f.truthy() => path_name(s(f)?),
        _ => String::new(),
    }))
}

fn obj(kv: Vec<(&str, Json)>) -> Json {
    Json::Object(kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn opt(x: Option<&Json>) -> Json {
    x.cloned().unwrap_or(Json::Null)
}

fn tracks_of(d: &Json) -> R<&[Json]> {
    list(get_or(obj_or(get(d, "tracklist")?)?, "tracks", &EMPTY_LIST)?)
}

// ---- mixreport.py ---------------------------------------------------------------------------------------------

/// mixreport._secs: "1:02:03.5" (each part a float) -> seconds.
pub fn secs(t: &Json) -> R<f64> {
    let text = py_str(t)?;
    let mut v = 0.0;
    for part in text.split(':') {
        v = v * 60.0 + py::float(part).ok_or("ValueError: float")?;
    }
    Ok(v)
}

/// keys' first half: (mixes played with key lock on, {path: keys heard in them}).
pub fn keys_heard(mixes: &Json) -> R<Json> {
    let mut heard: Vec<(String, Json)> = vec![];
    let mut used = 0;
    for d in list(mixes)? {
        let tl = obj_or(get(d, "tracklist")?)?;
        let kl = obj_or(get(tl, "keylock")?)?;
        if !get(kl, "verdict")?.is_some_and(|v| py_eq(v, &Json::Str("on".into()))) {
            continue;
        }
        used += 1;
        for t in list(get_or(tl, "tracks", &EMPTY_LIST)?)? {
            let (p, h) = (get(t, "path")?, get(t, "heard_camelot")?);
            if truthy(p) && truthy(h) {
                let (p, h) = (s(p.unwrap())?, s(h.unwrap())?);
                match heard.iter_mut().find(|(k, _)| k == p) {
                    Some((_, Json::List(v))) => v.push(Json::Str(h.into())),
                    _ => heard.push((p.into(), Json::List(vec![Json::Str(h.into())]))),
                }
            }
        }
    }
    Ok(Json::List(vec![Json::Int(used), Json::Object(heard)]))
}

/// keys' second half: the flags, given the library's (traktor, ours, artist, title) per path.
pub fn keys_flags(heard: &Json, lib: &Json) -> R<Json> {
    let mut flags = vec![];
    for (path, hs) in items(heard)? {
        let Some(row) = get_or(lib, path, &Json::Null).ok().filter(|r| !matches!(r, Json::Null)) else { continue };
        let [traktor, ours, artist, title] = list(row)? else { return bad("a library row") };
        let hs = list(hs)?;
        let top = most_common(hs.iter().map(|h| (h.clone(), 1.0))).ok_or("no keys")?;
        let n = hs.iter().filter(|h| **h == top).count();
        if ours.truthy() && py_eq(&top, ours) && traktor.truthy() && !py_eq(traktor, ours) && n * 2 > hs.len() {
            if title.truthy() {
                s(title)?;
            }
            flags.push(obj(vec![("path", Json::Str(path.clone())), ("artist", artist.clone()), ("title", title.clone()),
                                ("traktor", traktor.clone()), ("ours", ours.clone()), ("heard", Json::List(hs.to_vec())),
                                ("agree", Json::Int(n as i64))]));
        }
    }
    let key = |f: &Json| -> (i64, String) {
        let Json::Object(v) = f else { unreachable!() };
        let g = |k: &str| v.iter().find(|(a, _)| a == k).map(|(_, x)| x).unwrap();
        let Json::Int(n) = g("agree") else { unreachable!() };
        (-n, match g("title") { Json::Str(t) => t.clone(), _ => String::new() })
    };
    flags.sort_by_key(key);
    Ok(Json::List(flags))
}

/// mixreport.view.
pub fn view(mixes: &Json, moods: &[String]) -> R<Json> {
    let mut rows = vec![];
    let mut all = vec![];
    for d in list(mixes)? {
        for t in tracks_of(d)? {
            all.push(t);
            if truthy(get(t, "heard_mood")?) {
                rows.push(t);
            }
        }
    }
    let mut out_moods = vec![];
    for m in moods {
        let mut both = vec![];
        for t in &rows {
            let h = need(t, "heard_mood")?;
            if items(h)?.iter().any(|(k, _)| k == m)
                && items(get_or(t, "own_mood", &EMPTY_OBJ)?)?.iter().any(|(k, _)| k == m)
                && items(get_or(t, "view_mood", &EMPTY_OBJ)?)?.iter().any(|(k, _)| k == m)
            {
                both.push(*t);
            }
        }
        if both.is_empty() {
            continue;
        }
        let col = |f: &str| -> R<Vec<f64>> { both.iter().map(|t| float(need(need(t, f)?, m)?)).collect() };
        let (h, o, v) = (col("heard_mood")?, col("own_mood")?, col("view_mood")?);
        let err = |x: &[f64]| np_mean(&h.iter().zip(x).map(|(a, b)| (a - b).abs()).collect::<Vec<_>>());
        out_moods.push((m.clone(), obj(vec![
            ("tracks", Json::Int(both.len() as i64)), ("heard", Json::Float(round_to(np_mean(&h), 3))),
            ("own", Json::Float(round_to(np_mean(&o), 3))), ("view", Json::Float(round_to(np_mean(&v), 3))),
            ("own_error", Json::Float(round_to(err(&o), 3))), ("view_error", Json::Float(round_to(err(&v), 3)))])));
    }
    let mut g = vec![];
    for t in &all {
        if truthy(get(t, "genre")?) && truthy(get(t, "view_genre")?) && truthy(get(t, "library_genre")?) {
            g.push(*t);
        }
    }
    let same = |k: &str| -> R<i64> {
        let mut n = 0;
        for t in &g {
            n += py_eq(need(t, "genre")?, need(t, k)?) as i64;
        }
        Ok(n)
    };
    Ok(obj(vec![("tracks", Json::Int(rows.len() as i64)), ("moods", Json::Object(out_moods)),
                ("genre", obj(vec![("tracks", Json::Int(g.len() as i64)), ("same_as_view", Json::Int(same("view_genre")?)),
                                   ("same_as_own", Json::Int(same("library_genre")?))]))]))
}

pub const SLICES: usize = 20;
pub const PARTS: usize = 5;

/// mixreport.shape. `libs`: per mix, web.played_tracks of its tracks as [n, {hype, colour}] pairs.
pub fn shape(mixes: &Json, libs: &Json) -> R<Json> {
    let libs = list(libs)?;
    let mixes = list(mixes)?;
    if libs.len() != mixes.len() {
        return bad("libs");
    }
    struct Mix {
        file: Json,
        duration: Json,
        hype: Vec<Option<f64>>,
        colour: Vec<Option<String>>,
        lufs: Vec<Option<f64>>,
    }
    let mut per_mix = vec![];
    for (d, lib) in mixes.iter().zip(libs) {
        let segs = list_or(get(d, "timeline")?)?;
        if segs.is_empty() {
            continue;
        }
        let ends = segs.iter().map(|s| secs(need(s, "end")?)).collect::<R<Vec<f64>>>()?;
        let starts = segs.iter().map(|s| secs(need(s, "start")?)).collect::<R<Vec<f64>>>()?;
        let end = first_max(ends.iter().copied()).unwrap();
        let tl = obj_or(get(d, "tracklist")?)?;
        let tracks = list_or(get(tl, "tracks")?)?;
        let lib = list(lib)?;
        let find = |n: &Json| -> R<Option<&Json>> {
            hashable(n)?;
            let mut hit = None;
            for pair in lib {
                let [k, l] = list(pair)? else { return bad("lib pair") };
                if py_eq(k, n) {
                    hit = Some(l);
                }
            }
            Ok(hit)
        };
        let lag = match get(obj_or(get(tl, "keylock")?)?, "blend_lag_seconds")? {
            Some(l) if l.truthy() => num(l)?,
            _ => 0.0,
        };
        let mut spans = vec![];
        for (i, t) in tracks.iter().enumerate() {
            let x = secs(need(t, "start")?)? + lag;
            let y = if i + 1 < tracks.len() { secs(need(&tracks[i + 1], "start")?)? + lag } else { f64::INFINITY };
            spans.push((x, y, find(need(t, "n")?)?.filter(|l| l.truthy())));
        }
        let (mut hype, mut colour, mut lufs) = (vec![], vec![], vec![]);
        for i in 0..SLICES {
            let (a, b) = (end * i as f64 / SLICES as f64, end * (i + 1) as f64 / SLICES as f64);
            let mut here = vec![];
            for (x, y, l) in &spans {
                if let Some(l) = l {
                    if pmin(b, *y) > pmax(a, *x) {
                        here.push((pmin(b, *y) - pmax(a, *x), *l));
                    }
                }
            }
            let mut rated = vec![];
            for (o, l) in &here {
                let h = need(l, "hype")?;
                if !matches!(h, Json::Null) {
                    rated.push((*o, num(h)?));
                }
            }
            let w: f64 = rated.iter().fold(0.0, |acc, (o, _)| acc + o);
            hype.push((!rated.is_empty() && w != 0.0)
                .then(|| round_to(rated.iter().fold(0.0, |acc, (o, h)| acc + o * h) / w, 2)));
            let mut by = vec![];
            for (o, l) in &here {
                let c = need(l, "colour")?;
                if c.truthy() {
                    by.push((s(c)?.to_string(), *o));
                }
            }
            colour.push(most_common(by));
            let mut ov = vec![];
            for (k, seg) in segs.iter().enumerate() {
                if let Some(v) = get(seg, "lufs")? {
                    if pmin(b, ends[k]) > pmax(a, starts[k]) {
                        ov.push((pmin(b, ends[k]) - pmax(a, starts[k]), num(v)?));
                    }
                }
            }
            let w: f64 = ov.iter().fold(0.0, |acc, (o, _)| acc + o);
            lufs.push((!ov.is_empty() && w != 0.0).then(|| round_to(ov.iter().fold(0.0, |acc, (o, v)| acc + o * v) / w, 2)));
        }
        per_mix.push(Mix { file: file_name(d)?, duration: opt(get(d, "duration")?), hype, colour, lufs });
    }
    let fl = |v: &[Option<f64>]| Json::List(v.iter().map(|x| x.map_or(Json::Null, Json::Float)).collect());
    let mean = |pick: &dyn Fn(&Mix) -> Option<&Vec<Option<f64>>>| -> Json {
        Json::List((0..SLICES).map(|i| {
            let xs: Vec<f64> = per_mix.iter().filter_map(|m| pick(m).and_then(|v| v[i])).collect();
            obj(vec![("value", if xs.is_empty() { Json::Null } else { Json::Float(round_to(np_mean(&xs), 2)) }),
                     ("mixes", Json::Int(xs.len() as i64))])
        }).collect())
    };
    let has_hype = |m: &Mix| m.hype.iter().any(Option::is_some);
    let colours = (0..SLICES).map(|i| {
        most_common(per_mix.iter().filter_map(|m| m.colour[i].clone()).map(|c| (c, 1.0))).map_or(Json::Null, Json::Str)
    }).collect();
    let hype = mean(&|m| has_hype(m).then_some(&m.hype));
    let lufs = mean(&|m| Some(&m.lufs));
    let mixes_out = per_mix.iter().map(|m| obj(vec![
        ("file", m.file.clone()), ("duration", m.duration.clone()),
        ("hype", if has_hype(m) { fl(&m.hype) } else { Json::Null }),
        ("colour", Json::List(m.colour.iter().map(|c| c.clone().map_or(Json::Null, Json::Str)).collect())),
        ("lufs", fl(&m.lufs))])).collect();
    Ok(obj(vec![("slices", Json::Int(SLICES as i64)), ("mixes", Json::List(mixes_out)), ("hype", hype), ("lufs", lufs),
                ("colour", Json::List(colours))]))
}

/// mixreport.arc.
pub fn arc(mixes: &Json, moods: &[String]) -> R<Json> {
    let mut per: Vec<Vec<Vec<f64>>> = vec![vec![]; PARTS]; // per part: per mix [moods..., lufs]
    let mut used = 0;
    for d in list(mixes)? {
        let mut tl = vec![];
        for seg in list(get_or(d, "timeline", &EMPTY_LIST)?)? {
            if truthy(get(seg, "mood")?) {
                tl.push(seg);
            }
        }
        if tl.is_empty() {
            continue;
        }
        used += 1;
        let end = first_max(tl.iter().map(|seg| secs(need(seg, "end")?)).collect::<R<Vec<_>>>()?).unwrap();
        let mut parts: Vec<Vec<&Json>> = vec![vec![]; PARTS];
        for seg in &tl {
            let mid = (secs(need(seg, "start")?)? + secs(need(seg, "end")?)?) / 2.0;
            if end == 0.0 {
                return Err("ZeroDivisionError".into());
            }
            let q = mid / end * PARTS as f64;
            if !q.is_finite() || q.abs() > 1e15 {
                return Err("ValueError: int".into());
            }
            let mut i = (q.trunc() as i64).min(PARTS as i64 - 1);
            if i < 0 {
                i += PARTS as i64;
            }
            if i < 0 {
                return Err("IndexError".into());
            }
            parts[i as usize].push(seg);
        }
        for (i, segs) in parts.iter().enumerate() {
            if segs.is_empty() {
                continue;
            }
            let mut row = vec![];
            for m in moods {
                let mut xs = vec![];
                for seg in segs {
                    let md = need(seg, "mood")?;
                    if let Some((_, v)) = items(md)?.iter().find(|(k, _)| k == m) {
                        xs.push(float(v)?);
                    }
                }
                row.push(if xs.is_empty() { f64::NAN } else { np_mean(&xs) });
            }
            let mut xs = vec![];
            for seg in segs {
                if let Some(v) = get(seg, "lufs")? {
                    xs.push(float(v)?);
                }
            }
            row.push(if xs.is_empty() { f64::NAN } else { np_mean(&xs) });
            per[i].push(row);
        }
    }
    let mut out = vec![];
    for (i, xs) in per.iter().enumerate() {
        if xs.is_empty() {
            continue;
        }
        let r: Vec<Option<f64>> = (0..=moods.len()).map(|k| {
            let col: Vec<f64> = xs.iter().map(|x| x[k]).collect();
            let n = col.iter().filter(|v| !v.is_nan()).count();
            let v = np_sum(&col.iter().map(|v| if v.is_nan() { 0.0 } else { *v }).collect::<Vec<_>>()) / n as f64;
            (!v.is_nan()).then(|| round_to(v, 3))
        }).collect();
        let mood = moods.iter().zip(&r).filter_map(|(m, v)| v.map(|v| (m.clone(), Json::Float(v)))).collect();
        out.push(obj(vec![("part", Json::Int(i as i64 + 1)), ("mixes", Json::Int(xs.len() as i64)),
                          ("mood", Json::Object(mood)), ("lufs", r[moods.len()].map_or(Json::Null, Json::Float))]));
    }
    Ok(obj(vec![("mixes", Json::Int(used)), ("parts", Json::List(out))]))
}

/// report's rows per mix and the transitions counted over the CNN-keyed mixes.
pub fn report_rows(mixes: &Json) -> R<Json> {
    let mut steps: Vec<(String, i64)> = vec![];
    let mut per_mix = vec![];
    for d in list(mixes)? {
        let tl = obj_or(get(d, "tracklist")?)?;
        if get(tl, "key_model")?.is_some_and(|v| py_eq(v, &Json::Str("cnn".into()))) {
            for (k, v) in items(obj_or(get(tl, "transitions")?)?)? {
                let Json::Int(v) = v else { return bad("a count") };
                match steps.iter_mut().find(|(a, _)| a == k) {
                    Some(e) => e.1 = e.1.checked_add(*v).ok_or("overflow")?,
                    None => steps.push((k.clone(), *v)),
                }
            }
        }
        let kl = obj_or(get(tl, "keylock")?)?;
        let mut mood_timeline = false;
        for seg in list(get_or(d, "timeline", &EMPTY_LIST)?)? {
            if truthy(get(seg, "mood")?) {
                mood_timeline = true;
                break;
            }
        }
        per_mix.push(obj(vec![
            ("saved", need(d, "_saved")?.clone()), ("file", file_name(d)?), ("duration", opt(get(d, "duration")?)),
            ("tracks", Json::Int(list(get_or(tl, "tracks", &EMPTY_LIST)?)?.len() as i64)),
            ("key_model", opt(get(tl, "key_model")?)), ("keylock", opt(get(kl, "verdict")?)),
            ("blend_lag_seconds", opt(get(kl, "blend_lag_seconds")?)), ("matches_per_lag", opt(get(kl, "matches_per_lag")?)),
            ("transitions", opt(get(tl, "transitions")?)), ("mood_timeline", Json::Bool(mood_timeline))]));
    }
    let transitions = ["same key", "one step", "two steps", "clash"].iter()
        .filter_map(|k| steps.iter().find(|(a, _)| a == k).filter(|(_, n)| *n != 0).map(|(a, n)| (a.clone(), Json::Int(*n))))
        .collect();
    Ok(Json::List(vec![Json::List(per_mix), Json::Object(transitions)]))
}

/// web._json_in: the JSON object in a saved run output (also with stderr teed into the file): the text read as
/// UTF-8 with errors="replace", raw_decode from its first '{'. Ok(None) where Python gets None; Err where Python
/// would read something `Json` can't hold, so the caller lets Python read the file.
pub fn json_in(bytes: &[u8]) -> R<Option<Json>> {
    // text mode's newline translation is left out: it only turns whitespace into whitespace, or one control
    // character inside a string (an error either way) into another
    let text = String::from_utf8_lossy(bytes);
    let Some(i) = text.find('{') else { return Ok(None) };
    match store::pyjson::raw_decode(&text[i..]) {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.starts_with(store::pyjson::UNREPRESENTABLE) => Err(e),
        Err(_) => Ok(None),
    }
}

/// PurePath(p).name for a saved "file", as this platform's Path reads it.
fn rec_name(p: &str) -> R<String> {
    Ok(path_name(p)) // on Windows pathpy's PureWindowsPath rules: drives and both separators
}

/// Path.suffix.lower().
fn suffix_lower(name: &str) -> String {
    match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => name[i..].to_lowercase(),
        _ => String::new(),
    }
}

/// os.stat's st_mtime as CPython makes it: seconds + nanoseconds * 1e-9, in a double.
fn st_mtime(m: &std::fs::Metadata) -> f64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        m.mtime() as f64 + m.mtime_nsec() as f64 * 1e-9
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let t = m.last_write_time() as i64 - 116_444_736_000_000_000; // 100 ns ticks since 1601
        (t.div_euclid(10_000_000)) as f64 + (t.rem_euclid(10_000_000) * 100) as f64 * 1e-9
    }
}

fn set(o: &mut Json, k: &str, v: Json) {
    let Json::Object(items) = o else { return };
    match items.iter_mut().find(|(a, _)| a == k) {
        Some(slot) => slot.1 = v,
        None => items.push((k.to_string(), v)),
    }
}

/// mixreport.load: the saved mix analyses (.json/.txt files in `dirs`, sorted as Path sorts them), the newest one
/// per recording by mtime (the first of equals), oldest recording name first, each with "_saved".
pub fn load(dirs: &[String]) -> R<Json> {
    let mut best: Vec<(String, f64, Json)> = vec![];
    for d in dirs {
        let dir = if d.is_empty() { "." } else { d.as_str() };
        let Ok(rd) = std::fs::read_dir(dir) else { continue }; // pathlib's glob: an unreadable folder is empty
        let mut names = vec![];
        for e in rd {
            let e = e.map_err(|e| e.to_string())?;
            names.push(e.file_name().into_string().map_err(|_| "a file name that isn't UTF-8")?);
        }
        // PosixPath sorts by code point, WindowsPath by its lower-cased parts
        if cfg!(windows) {
            names.sort_by_key(|n| n.to_lowercase());
        } else {
            names.sort();
        }
        for name in names {
            if !matches!(suffix_lower(&name).as_str(), ".json" | ".txt") {
                continue;
            }
            let f = std::path::Path::new(dir).join(&name);
            if !f.is_file() {
                continue;
            }
            let bytes = std::fs::read(&f).map_err(|e| format!("OSError: {e}"))?;
            let Some(mut data) = json_in(&bytes)? else { continue };
            if !get(&data, "type")?.is_some_and(|t| *t == Json::Str("dj_mix".into())) {
                continue;
            }
            let rec = match get_or(&data, "file", &Json::Null)? {
                x if x.truthy() => rec_name(s(x)?)?,
                _ => name.clone(),
            };
            let mtime = st_mtime(&std::fs::metadata(&f).map_err(|e| format!("OSError: {e}"))?);
            match best.iter_mut().find(|(r, _, _)| *r == rec) {
                Some(b) if mtime > b.1 => {
                    set(&mut data, "_saved", Json::Str(name.clone()));
                    (b.1, b.2) = (mtime, data);
                }
                Some(_) => {}
                None => {
                    set(&mut data, "_saved", Json::Str(name.clone()));
                    best.push((rec, mtime, data));
                }
            }
        }
    }
    let mut keyed = best.into_iter().map(|(_, _, d)| {
        let k = match get_or(&d, "file", &Json::Null)? {
            x if x.truthy() => rec_name(s(x)?)?,
            _ => String::new(),
        };
        Ok((k, d))
    }).collect::<R<Vec<_>>>()?;
    keyed.sort_by(|a, b| a.0.cmp(&b.0)); // stable, as sorted()
    Ok(Json::List(keyed.into_iter().map(|(_, d)| d).collect()))
}

/// str(Path(p)) on POSIX: repeated slashes and "." parts dropped, no trailing slash, "//" kept as a root, "" -> ".".
pub fn posix_str(p: &str) -> String {
    let root = if p.starts_with("//") && !p.starts_with("///") { "//" } else if p.starts_with('/') { "/" } else { "" };
    let parts: Vec<&str> = p.split('/').filter(|c| !c.is_empty() && *c != ".").collect();
    if root.is_empty() && parts.is_empty() { ".".into() } else { format!("{root}{}", parts.join("/")) }
}

/// str(Path(p)) on this system: posix_str, or pathlib's Windows rules on Windows ("/" read as "\\", a drive kept).
pub fn path_key(p: &str) -> String {
    if cfg!(windows) { crate::pathpy::path_str(p, true).unwrap_or_else(|_| p.to_owned()) } else { posix_str(p) }
}

/// Path(p).name on this system (on Windows "\\" and "/" both end a folder's name).
pub fn path_name(p: &str) -> String {
    if cfg!(windows) {
        return crate::pathpy::name(p, true).unwrap_or_default();
    }
    let p = posix_str(p);
    if p == "." || p == "/" || p == "//" { String::new() } else { p.rsplit('/').next().unwrap_or("").to_owned() }
}

/// mixreport._library_keys: {path: [Traktor's Camelot, our CNN Camelot, artist, title]} from the library at `db`
/// (opened read-only; None or missing = no library), looked up by str(collection.nfc(path)).
pub fn library_keys(db: Option<&str>, paths: &[String]) -> R<Json> {
    let Some(db) = db.filter(|d| !paths.is_empty() && std::path::Path::new(d).exists()) else {
        return Ok(Json::Object(vec![]));
    };
    use rusqlite::{OpenFlags, OptionalExtension, types::Value};
    let sql = |e: rusqlite::Error| format!("sqlite3.Error: {e}");
    let con = rusqlite::Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(sql)?;
    let mut st = con.prepare("SELECT traktor_camelot, cnn_camelot, artist, title FROM tracks WHERE path=?").map_err(sql)?;
    let mut out = vec![];
    for p in paths {
        if cfg!(windows) && (p.contains('/') || p.ends_with('\\') || p.contains("\\\\") || p.contains("\\.\\")) {
            return Err("a path WindowsPath would rewrite".into());
        }
        let composed = crate::text::nfc(p);
        let key = if cfg!(target_os = "macos") || std::path::Path::new(&composed).exists() { composed } else { p.clone() };
        let key = path_key(&key);
        let row = st.query_row([&key], |r| (0..4).map(|i| r.get::<_, Value>(i)).collect::<rusqlite::Result<Vec<_>>>())
            .optional().map_err(sql)?;
        if let Some(row) = row {
            let row = row.into_iter().map(|v| Ok(match v {
                Value::Null => Json::Null,
                Value::Integer(i) => Json::Int(i),
                Value::Real(x) => Json::Float(x),
                Value::Text(t) => Json::Str(t),
                Value::Blob(_) => return bad("a blob in the library"),
            })).collect::<R<Vec<_>>>()?;
            out.push((p.clone(), Json::List(row)));
        }
    }
    Ok(Json::Object(out))
}

/// mixreport.report end to end: load, the rows, keys (with the library at `db`), view, shape, arc. `played` is
/// shape's per-mix library lookup (web.played_tracks, still Python: [[n, {"hype", "colour"} or None], ...]).
pub fn report(dirs: &[String], db: Option<&str>, moods: &[String], played: &mut dyn FnMut(&Json) -> R<Json>) -> R<Json> {
    let mixes = load(dirs)?;
    let rows = report_rows(&mixes)?;
    let [per_mix, transitions] = list(&rows)? else { return bad("report_rows") };
    let kh = keys_heard(&mixes)?;
    let [used, heard] = list(&kh)? else { return bad("keys_heard") };
    let paths: Vec<String> = items(heard)?.iter().map(|(k, _)| k.clone()).collect();
    let lib = library_keys(db, &paths)?;
    let keys = obj(vec![("mixes", used.clone()), ("tracks", Json::Int(paths.len() as i64)),
                        ("flags", keys_flags(heard, &lib)?)]);
    let view = view(&mixes, moods)?;
    let mut libs = vec![];
    for d in list(&mixes)? {
        let tracks = get_or(obj_or(get(d, "tracklist")?)?, "tracks", &Json::Null)?;
        libs.push(if truthy(get(d, "timeline")?) && tracks.truthy() { played(tracks)? } else { Json::List(vec![]) });
    }
    let shape = shape(&mixes, &Json::List(libs))?;
    let arc = arc(&mixes, moods)?;
    Ok(obj(vec![("mixes", per_mix.clone()), ("keys", keys), ("view", view), ("shape", shape), ("arc", arc),
                ("transitions", transitions.clone())]))
}

/// mixreport.text: the report for the terminal.
pub fn text(r: &Json) -> R<String> {
    let mixes = list(need(r, "mixes")?)?;
    let old = mixes.iter().map(|m| Ok(!need(m, "mood_timeline")?.truthy())).collect::<R<Vec<bool>>>()?;
    let n_old = old.iter().filter(|o| **o).count();
    let mut lines = vec![format!("{} recorded mixes analysed{}", mixes.len(), if n_old > 0 {
        format!("; {n_old} before the CNN key / per-segment mood (analyse them again to count them in)")
    } else { String::new() })];
    for m in mixes {
        let lag = need(m, "matches_per_lag")?;
        let dur = need(m, "duration")?;
        let kl = need(m, "keylock")?;
        let mut l = format!("  {}  {}  {} tracks", py_str(need(m, "file")?)?,
                            if dur.truthy() { py_str(dur)? } else { String::new() }, py_str(need(m, "tracks")?)?);
        if kl.truthy() {
            l += &format!(", key lock {}, blends ~{} s", py_str(kl)?, py_str(need(m, "blend_lag_seconds")?)?);
        }
        if lag.truthy() {
            let parts = items(lag)?.iter().map(|(k, n)| Ok(format!("{k} s {}", py_str(n)?))).collect::<R<Vec<_>>>()?;
            l += &format!(" (keys per lag: {})", parts.join(", "));
        }
        lines.push(l);
    }
    let k = need(r, "keys")?;
    lines.push(String::new());
    lines.push(format!("Keys Traktor may have wrong ({} tracks heard in {} mixes; heard = our key, not Traktor's)",
                       py_str(need(k, "tracks")?)?, py_str(need(k, "mixes")?)?));
    let flags = list(need(k, "flags")?)?;
    for f in flags {
        let names = [need(f, "artist")?, need(f, "title")?].into_iter().filter(|x| x.truthy())
            .map(|x| s(x).map(str::to_string)).collect::<R<Vec<_>>>()?;
        lines.push(format!("  {:>3} in Traktor, {:>3} ours and heard {}/{}x  {}", s(need(f, "traktor")?)?,
                           s(need(f, "ours")?)?, py_str(need(f, "agree")?)?, list(need(f, "heard")?)?.len(),
                           names.join(" - ")));
    }
    if flags.is_empty() {
        lines.push("  none".into());
    }
    let v = need(r, "view")?;
    lines.push(String::new());
    lines.push(format!("Mood as played vs the track alone ({} tracks; mean, and mean distance from as played)",
                       py_str(need(v, "tracks")?)?));
    let moods = items(need(v, "moods")?)?;
    for (m, x) in moods {
        lines.push(format!("  {m:<10} played {}  tempo view {} (off by {})  own tempo {} (off by {})  [{} tracks]",
                           fmt_n(need(x, "heard")?, 2)?, fmt_n(need(x, "view")?, 2)?, fmt_n(need(x, "view_error")?, 2)?,
                           fmt_n(need(x, "own")?, 2)?, fmt_n(need(x, "own_error")?, 2)?, py_str(need(x, "tracks")?)?));
    }
    if moods.is_empty() {
        lines.push("  nothing yet: needs mixes analysed with this version and a tempo view near the tempo played".into());
    }
    let g = need(v, "genre")?;
    if need(g, "tracks")?.truthy() {
        let t = py_str(need(g, "tracks")?)?;
        lines.push(format!("  genre as played = the view's on {}/{t}, = the track's own on {}/{t}",
                           py_str(need(g, "same_as_view")?)?, py_str(need(g, "same_as_own")?)?));
    }
    let sh = need(r, "shape")?;
    let Json::Int(slices) = need(sh, "slices")? else { return bad("slices") };
    if *slices <= 0 {
        return bad("slices");
    }
    lines.push(String::new());
    lines.push(format!("Your sets start to end ({} mixes stretched to the same length; per {}% of the set)",
                       list(need(sh, "mixes")?)?.len(), 100 / slices));
    for (name, key, p) in [("hype", "hype", 1), ("LUFS", "lufs", 0)] {
        let xs = list(need(sh, key)?)?;
        let vals = xs.iter().map(|x| need(x, "value")).collect::<R<Vec<_>>>()?;
        if vals.iter().any(|x| !matches!(x, Json::Null)) {
            let cells = vals.iter().map(|x| if matches!(x, Json::Null) { Ok("–".to_string()) } else { fmt_n(x, p) })
                .collect::<R<Vec<_>>>()?;
            lines.push(format!("  {name:<5} {}", cells.join(" ")));
        }
    }
    if list(need(sh, "mixes")?)?.is_empty() {
        lines.push("  nothing yet".into());
    }
    let a = need(r, "arc")?;
    lines.push(String::new());
    lines.push(format!("Your sets by fifth ({} mixes; mood measured in the recordings)", py_str(need(a, "mixes")?)?));
    let parts = list(need(a, "parts")?)?;
    for p in parts {
        let ms = items(need(p, "mood")?)?.iter().map(|(m, v)| Ok(format!("{m} {}", fmt_n(v, 2)?))).collect::<R<Vec<_>>>()?;
        let lufs = need(p, "lufs")?;
        lines.push(format!("  part {}  {}{}", py_str(need(p, "part")?)?, ms.join("  "),
                           if matches!(lufs, Json::Null) { String::new() } else { format!("  {} LUFS", fmt_n(lufs, 1)?) }));
    }
    if parts.is_empty() {
        lines.push("  nothing yet: needs mixes analysed with this version".into());
    }
    let t = items(need(r, "transitions")?)?;
    lines.push(String::new());
    lines.push("Changes of track (key to key as heard)".into());
    lines.push(if t.is_empty() { "  nothing yet".into() } else {
        format!("  {}", t.iter().map(|(k, n)| Ok(format!("{} {k}", py_str(n)?))).collect::<R<Vec<_>>>()?.join(", "))
    });
    Ok(lines.join("\n"))
}

// ---- clips.py --------------------------------------------------------------------------------------------------

/// One side of a --pick range: `\d+(?::\d{1,2}){0,2}`.
fn range_side(t: &str) -> bool {
    let parts: Vec<&str> = t.split(':').collect();
    let digits = |p: &str| p.chars().all(|c| py::decimal(c).is_some());
    parts.len() <= 3 && !parts[0].is_empty() && digits(parts[0])
        && parts[1..].iter().all(|p| (1..=2).contains(&p.chars().count()) && digits(p))
}

/// clips.parse_pick: the index of the suggestion picked, or an own range (start, end). Err: Python's SystemExit.
pub fn parse_pick(item: &str, clips: &Json) -> R<Result<usize, (f64, f64)>> {
    if py::isdigit(item) {
        let n = py::int(item).ok_or("ValueError: int")?;
        let n = Json::Int(i64::try_from(n).map_err(|_| "big")?);
        for (i, c) in list(clips)?.iter().enumerate() {
            if py_eq(need(c, "n")?, &n) {
                return Ok(Ok(i));
            }
        }
        return Err("SystemExit: no such suggestion".into());
    }
    let sides: Vec<&str> = item.split('-').collect();
    let [a, b] = sides[..] else { return Err("SystemExit: not a range".into()) };
    if !range_side(a) || !range_side(b) {
        return Err("SystemExit: not a range".into());
    }
    let (a, b) = (tl_seconds(a)?, tl_seconds(b)?);
    if b <= a {
        return Err("SystemExit: the end must come after the start".into());
    }
    Ok(Err((a, b)))
}

/// clips.rank_with_movement: (move_rank, overall) per clip, in the clips' order.
pub fn rank_with_movement(clips: &Json) -> R<Vec<(i64, i64)>> {
    let clips = list(clips)?;
    let mv = clips.iter().map(|c| num(need(c, "movement")?)).collect::<R<Vec<f64>>>()?;
    if mv.iter().any(|x| x.is_nan()) {
        return bad("NaN movement");
    }
    let mut order: Vec<usize> = (0..clips.len()).collect();
    order.sort_by(|&a, &b| (-mv[a]).partial_cmp(&-mv[b]).unwrap());
    let mut move_rank = vec![0i64; clips.len()];
    for (i, &k) in order.iter().enumerate() {
        move_rank[k] = i as i64 + 1;
    }
    let audio = clips.iter().map(|c| match get(c, "rank")? {
        Some(r) if r.truthy() => num(r),
        _ => Ok(clips.len() as f64),
    }).collect::<R<Vec<f64>>>()?;
    let keys: Vec<(f64, f64)> = (0..clips.len()).map(|k| ((audio[k] + move_rank[k] as f64) / 2.0, audio[k])).collect();
    if keys.iter().any(|(a, b)| a.is_nan() || b.is_nan()) {
        return bad("NaN rank");
    }
    let mut order: Vec<usize> = (0..clips.len()).collect();
    order.sort_by(|&a, &b| keys[a].partial_cmp(&keys[b]).unwrap());
    let mut overall = vec![0i64; clips.len()];
    for (i, &k) in order.iter().enumerate() {
        overall[k] = i as i64 + 1;
    }
    Ok(move_rank.into_iter().zip(overall).collect())
}

/// clips._stamp: 7:35 -> "7m35s", 1:07:35 -> "1h07m35s".
pub fn stamp(sec: f64) -> R<String> {
    let t = fmt_time(sec)?;
    let p: Vec<&str> = t.split(':').collect();
    Ok(match p[..] {
        [m, s] => format!("{m}m{s}s"),
        [h, m, s] => format!("{h}h{m}m{s}s"),
        _ => return bad("fmt_time"),
    })
}

/// clips._label.
pub fn label(c: &Json) -> R<String> {
    let mut out = format!("{}-{}", fmt_time(num(need(c, "start")?)?)?, fmt_time(num(need(c, "end")?)?)?);
    if let Some(r) = get(c, "rank")?.filter(|r| r.truthy()) {
        out += &format!("  #{} best", py_str(r)?);
    }
    if let Some(t) = get(c, "track")?.filter(|t| t.truthy()) {
        out += &format!("  ({})", py_str(t)?);
    }
    Ok(out)
}

/// clips._check_fits: the SystemExit message, if a clip starts after the video ends.
pub fn check_fits(clips: &Json, length: f64) -> R<Option<String>> {
    let mut late = vec![];
    for c in list(clips)? {
        if num(need(c, "start")?)? >= length {
            late.push(label(c)?);
        }
    }
    if late.is_empty() {
        return Ok(None);
    }
    Ok(Some(format!("{}: starts after the video ends ({}). Wrong video or offset?", late.join(", "), fmt_time(length)?)))
}

// ---- clipdesc.py -----------------------------------------------------------------------------------------------

pub const MIN_SCORE: f64 = 0.5;
pub const MIN_MARGIN: f64 = 0.15;

/// clipdesc.confident.
pub fn confident(m: &Json) -> R<bool> {
    if matches!(need(m, "at")?, Json::Null) {
        return Ok(false);
    }
    let score = num(need(m, "score")?)?;
    Ok(score >= MIN_SCORE && score - num(need(m, "next")?)? >= MIN_MARGIN)
}

/// clipdesc.per_second: short-term loudness (one value per `hop`; float32 values as float64) -> one per second.
pub fn per_second(short: &[f64], hop: f64) -> R<Vec<f64>> {
    if hop == 0.0 {
        return Err("ZeroDivisionError".into());
    }
    let k = py::round(1.0 / hop)?.ok_or("big")?;
    if k <= 0 {
        return Err("ValueError: reshape".into());
    }
    let k = k as usize;
    let loud: Vec<f64> = short.iter().map(|x| if x.is_finite() { *x } else { -70.0 }).collect();
    Ok(loud[..loud.len() / k * k].chunks(k).map(np_mean).collect())
}

/// clipdesc.parse_at: --at 2=41:20 -> [(2, 2480.0)]. Err: Python's SystemExit.
pub fn parse_at(items: &[String]) -> R<Vec<(i64, f64)>> {
    let mut out = vec![];
    for item in items {
        let t = py::strip(item); // \s* at both ends (\s takes what str.strip takes)
        let (a, b) = t.split_once('=').ok_or("SystemExit: --at")?;
        let (a, b) = (py::strip(a), py::strip(b));
        if a.is_empty() || !a.chars().all(|c| py::decimal(c).is_some())
            || b.is_empty() || !b.chars().all(|c| c == ':' || c == '.' || py::decimal(c).is_some())
        {
            return Err("SystemExit: --at".into());
        }
        let n = i64::try_from(py::int(a).ok_or("int")?).map_err(|_| "big")?;
        out.push((n, parse_offset(Some(b))?));
    }
    Ok(out)
}

/// clipdesc.line: one clip as a "Clip suggestions" line, then its own genre and moods.
pub fn line(c: &Json, cli: bool) -> R<String> {
    let head = format!("Clip {} ({}): ", py_str(need(c, "n")?)?, py_str(need(c, "file")?)?);
    if items(c)?.iter().all(|(k, _)| k != "start") {
        let m = obj_or(get(c, "match")?)?;
        let zero = Json::Int(0);
        let n = py_str(need(c, "n")?)?;
        let how = if cli { format!("give its start in the video with --at {n}=M:SS") } else { "place it by hand on the page".into() };
        return Ok(format!("{head}no confident match in the recording (best {}, elsewhere {}): {how}",
                          fmt_n(get_or(m, "score", &zero)?, 2)?, fmt_n(get_or(m, "next", &zero)?, 2)?));
    }
    let span = match get(c, "video")? {
        Some(v) if v.truthy() => py_str(v)?,
        _ => format!("{}-{} (mix time; no video offset)", py_str(need(c, "start")?)?, py_str(need(c, "end")?)?),
    };
    let rise = match get(c, "rise_lu")? {
        Some(r) if num(r)? > 1.0 => format!(", rises {} LU", fmt_f(num(r)?, 1, true)),
        _ => String::new(),
    };
    let energy = match get(c, "energy")? {
        Some(e) => format!(", energy {}", fmt_n(e, 2)?),
        None => String::new(),
    };
    let lufs = match get(c, "lufs")? {
        Some(l) => format!("  {} LUFS", py_str(l)?),
        None => String::new(),
    };
    let mut text = head + &span + &lufs + &rise + &energy;
    if let Some(t) = get(c, "track")?.filter(|t| t.truthy()) {
        text += &format!("  ({}", py_str(t)?);
        for x in list(get_or(c, "tracks", &EMPTY_LIST)?)?.iter().skip(1) {
            text += &format!("; also {}", py_str(need(x, "name")?)?);
        }
        text += ")";
    }
    if get(c, "placed")?.is_some_and(|p| py_eq(p, &Json::Str("by hand".into()))) {
        text += "  [placed by hand]";
    }
    let mut sound = vec![];
    if let Some(g) = get(c, "genre")?.filter(|g| g.truthy()) {
        sound.push(format!("genre {}", list(g)?.iter().map(|x| s(x).map(str::to_string)).collect::<R<Vec<_>>>()?.join(" / ")));
    }
    if let Some(m) = get(c, "moods")?.filter(|m| m.truthy()) {
        let ms = items(m)?.iter().take(3).map(|(k, v)| Ok(format!("{k} {}", fmt_n(v, 2)?))).collect::<R<Vec<_>>>()?;
        sound.push(format!("moods {}", ms.join(", ")));
    }
    if let Some(b) = get(c, "bpm")?.filter(|b| b.truthy()) {
        sound.push(format!("{} BPM", py_str(b)?));
    }
    if let Some(e) = get(c, "error")?.filter(|e| e.truthy()) {
        sound.push(format!("no genre or moods: {}", py_str(e)?));
    }
    Ok(if sound.is_empty() { text } else { format!("{text}\n    {}", sound.join(" · ")) })
}

// ---- standalone.py ---------------------------------------------------------------------------------------------

pub const STEADY_DB: f64 = -16.0;
pub const STEADY: f64 = 1.0;
pub const STEADY_READINGS: usize = 4;

/// standalone.seconds: "1:02:03.5" -> seconds (each part a float; summed from the last part).
pub fn st_seconds(text: &str) -> R<f64> {
    let mut sum = 0.0;
    for (i, v) in text.split(':').rev().enumerate() {
        if i > 12 {
            return bad("too many parts");
        }
        sum += py::float(v).ok_or("ValueError: float")? * 60f64.powi(i as i32);
    }
    Ok(sum)
}

/// standalone.clock.
pub fn clock(t: &Json) -> R<String> {
    let t = match t {
        Json::Int(i) => *i,
        Json::Bool(b) => *b as i64,
        Json::Float(f) => py::round(*f)?.ok_or("big")?,
        _ => return bad("clock"),
    }
    .max(0);
    Ok(if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) })
}

/// standalone._longest: (start, length) of the longest run of true holding at most `gap` false in a row.
pub fn longest(flags: &[bool], gap: i64) -> (usize, usize) {
    let mut best = (0, 0);
    let (mut start, mut last): (Option<usize>, usize) = (None, 0);
    for (i, &f) in flags.iter().enumerate() {
        if f {
            if start.is_none() || i as i64 - last as i64 - 1 > gap {
                start = Some(i);
            }
            last = i;
            let s0 = start.unwrap();
            if last - s0 + 1 > best.1 {
                best = (s0, last - s0 + 1);
            }
        }
    }
    best
}

/// np.median of |np.diff(w)|.
fn median_abs_diff(w: &[f64]) -> f64 {
    let mut d: Vec<f64> = w.windows(2).map(|p| (p[1] - p[0]).abs()).collect();
    if d.iter().any(|x| x.is_nan()) {
        return f64::NAN;
    }
    d.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = d.len();
    if n % 2 == 1 { d[n / 2] } else { (d[n / 2 - 1] + d[n / 2]) / 2.0 }
}

/// standalone._near.
pub fn near(col: &[Option<f64>], near_db: f64) -> Vec<bool> {
    (0..col.len()).map(|i| {
        let Some(v) = col[i] else { return false };
        if v.abs() <= near_db {
            return true;
        }
        if v >= STEADY_DB {
            let w: Vec<f64> = col[i.saturating_sub(2)..(i + 3).min(col.len())].iter().flatten().copied().collect();
            return w.len() >= STEADY_READINGS && median_abs_diff(&w) <= STEADY;
        }
        false
    }).collect()
}

/// standalone._near_bars: rows (mix seconds, dB, dB, ...) -> [track][bar].
pub fn near_bars(levels: &[Vec<Option<f64>>], near_db: f64) -> R<Vec<Vec<bool>>> {
    let Some(first) = levels.first() else { return Ok(vec![]) };
    (0..first.len().saturating_sub(1)).map(|q| {
        let col = levels.iter().map(|r| r.get(1 + q).copied().ok_or("IndexError")).collect::<Result<Vec<_>, _>>()?;
        Ok(near(&col, near_db))
    }).collect()
}

/// standalone._plain: "Desire (Deviu, MARTMAD Remix)" -> "Desire" (re `\s*[(\[][^)\]]*[)\]]\s*$` taken off).
pub fn plain(title: Option<&str>) -> String {
    let t = title.unwrap_or("");
    let cut = t.char_indices().map(|(i, _)| i).find(|&i| {
        let rest = t[i..].trim_start_matches(py::is_space);
        let mut cs = rest.char_indices();
        match cs.next() {
            Some((_, '(' | '[')) => {}
            _ => return false,
        }
        match rest.char_indices().skip(1).find(|(_, c)| *c == ')' || *c == ']') {
            Some((k, c)) => rest[k + c.len_utf8()..].chars().all(py::is_space),
            None => false,
        }
    });
    let out = py::strip(&t[..cut.unwrap_or(t.len())]);
    if out.is_empty() { py::strip(if t.is_empty() { "?" } else { t }).to_string() } else { out.to_string() }
}

pub(crate) fn or_q(t: &Json, k: &str) -> R<String> {
    Ok(match get(t, k)? {
        Some(v) if v.truthy() => py::strip(s(v)?).to_string(),
        _ => "?".into(),
    })
}

/// standalone._credit.
pub fn credit(t: &Json) -> R<String> {
    Ok(format!("{} - {}", or_q(t, "artist")?, or_q(t, "title")?))
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// standalone._date: "3 Nov 2026", or "" where the recording start is missing or no date.
pub fn date(report: &Json) -> R<String> {
    items(report)?; // only a missing key is caught (KeyError); anything else raises
    let Ok(v) = need(report, "recording_start") else { return Ok(String::new()) };
    let text = s(v)?;
    if !text.is_ascii() {
        return bad("non-ASCII date"); // strptime's \d and \s take Unicode: Python's
    }
    Ok(match strptime(text, "%Y-%m-%d %H:%M:%S") {
        Some(d) if d[0] >= 1000 => format!("{} {} {}", d[2], MONTHS[d[1] as usize - 1], d[0]),
        Some(_) => return bad("a year before 1000"),
        None => String::new(),
    })
}

/// standalone.piece: title, one-line Why and credits for one change.
pub fn piece(a: &Json, b: &Json, run: &Json, report: &Json, name: &str, link: &str, more: &[Json]) -> R<Json> {
    let mut ts: Vec<&Json> = [a, b].into_iter().chain(more).collect();
    let zero = Json::Int(0);
    let keys = ts.iter().map(|t| num(get_or(t, "n", &zero)?)).collect::<R<Vec<f64>>>()?;
    if keys.iter().any(|k| k.is_nan()) {
        return bad("NaN n");
    }
    let mut order: Vec<usize> = (0..ts.len()).collect();
    order.sort_by(|&x, &y| keys[x].partial_cmp(&keys[y]).unwrap());
    ts = order.iter().map(|&i| ts[i]).collect();
    let artists = ts.iter().map(|t| or_q(t, "artist")).collect::<R<Vec<_>>>()?;
    let titles = ts.iter().map(|t| Ok(plain(match get(t, "title")? {
        Some(v) if v.truthy() => Some(s(v)?),
        Some(_) => Some(""),
        None => None,
    }))).collect::<R<Vec<_>>>()?;
    let title = format!("{} – {} ({name})", artists.join(" vs "), titles.join(" x "));
    let mut why = format!("{} bars ({}–{}) with {} near full level", py_str(need(run, "bars")?)?, py_str(need(run, "from")?)?,
                          py_str(need(run, "to")?)?, if ts.len() == 2 { "both tracks" } else { "2 or more tracks at a time" });
    let tr = get(b, "transition")?;
    let cam = |t: &Json| -> R<String> {
        Ok(match get(t, "heard_camelot")? {
            Some(v) if v.truthy() => py_str(v)?,
            _ => py_str(&opt(get(t, "camelot")?))?,
        })
    };
    if tr.is_some_and(|t| py_eq(t, &Json::Str("clash".into()))) {
        why += &format!("; keys clash ({} into {})", cam(a)?, cam(b)?);
    } else if let Some(t) = tr.filter(|t| t.truthy()) {
        why += &format!("; keys: {}", py_str(t)?);
    }
    let when = date(report)?;
    let mut credits = vec!["Originals:".to_string()];
    for t in &ts {
        credits.push(format!("• {}", credit(t)?));
    }
    credits.push(String::new());
    credits.push(format!("Recorded live{} · full set: {link}", if when.is_empty() { String::new() } else { format!(" {when}") }));
    Ok(obj(vec![("title", Json::Str(title)), ("why", Json::Str(why)), ("credits", Json::Str(credits.join("\n")))]))
}

/// str.splitlines().
fn splitlines(t: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut start = 0;
    let mut it = t.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if matches!(c, '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}') {
            out.push(&t[start..i]);
            let mut end = i + c.len_utf8();
            if c == '\r' && it.peek().is_some_and(|(_, n)| *n == '\n') {
                it.next();
                end += 1;
            }
            start = end;
        }
    }
    if start < t.len() {
        out.push(&t[start..]);
    }
    out
}

/// standalone.summary_lines.
pub fn summary_lines(result: &Json, chapters: Option<&[String]>) -> R<Vec<String>> {
    let Some(sa) = get(result, "standalone")?.filter(|x| x.truthy()) else { return Ok(vec![]) };
    let changes = list(need(sa, "changes")?)?;
    let tracks = list(need(need(result, "tracklist")?, "tracks")?)?;
    let picks = list(need(sa, "picks")?)?;
    let gl = |k: &str| -> R<&[Json]> { list(get_or(sa, k, &EMPTY_LIST)?) };
    let mut lines = vec![String::new(), format!("  Standalone pieces ({})", py_str(need(sa, "rule")?)?)];
    let t = |k: &str| -> bool { get(sa, k).ok().flatten().is_some_and(Json::truthy) };
    if picks.is_empty() && !t("shorts") && !t("solo_picks") && !t("solo_shorts") {
        lines.push("    Nothing qualifies.".into());
        if let Some(cm) = get(sa, "closest_miss")?.filter(|c| c.truthy()) {
            let c = last_by(changes, "at", cm)?;
            lines.push(format!("    Closest miss: the change at {}, {}", py_str(need(c, "at")?)?, py_str(need(c, "why")?)?));
        }
    }
    let credits = |c: &Json, lines: &mut Vec<String>| -> R<()> {
        for x in splitlines(s(need(c, "credits")?)?) {
            lines.push(format!("        {x}"));
        }
        Ok(())
    };
    let shorts = gl("shorts")?;
    for at in picks.iter().chain(shorts) {
        let c = last_by(changes, "at", at)?;
        let short = if contains(shorts, at) { " (short edit)" } else { "" };
        let names = list(need(sa, "names")?)?.iter().map(|x| s(x).map(str::to_string)).collect::<R<Vec<_>>>()?;
        lines.extend([String::new(), format!("    {}{short}", py_str(need(c, "title")?)?),
                      format!("      Why: {}", py_str(need(c, "why")?)?),
                      format!("      Name: {} (your call)", names.join(" / ")), "      Credits:".into()]);
        credits(c, &mut lines)?;
    }
    let solos = gl("solos")?;
    let solo_shorts = gl("solo_shorts")?;
    for at in gl("solo_picks")?.iter().chain(solo_shorts) {
        let c = last_by(solos, "at", at)?;
        let short = if contains(solo_shorts, at) { " (short edit)" } else { "" };
        lines.extend([String::new(), format!("    {} (solo rework){short}", py_str(need(c, "title")?)?),
                      format!("      Why: {}", py_str(need(c, "why")?)?), "      Credits:".into()]);
        credits(c, &mut lines)?;
    }
    let mw = items(get_or(sa, "measured_with", &EMPTY_OBJ)?)?;
    let mut without = vec![];
    for (n, how) in mw {
        if py_eq(how, &Json::Str("whole".into())) {
            let n = Json::Int(i64::try_from(py::int(n).ok_or("ValueError: int")?).map_err(|_| "big")?);
            let tr = last_by(tracks, "n", &n)?;
            without.push(s(get_or(tr, "title", &Json::Str(String::new()))?)?.to_string());
        }
    }
    if !without.is_empty() && without.len() < mw.len() {
        lines.extend([String::new(), format!("    Measured without stems (no stem file): {}", without.join(", "))]);
    }
    let mut skipped = vec![];
    for c in changes {
        if !py_eq(need(c, "status")?, &Json::Str("measured".into())) {
            skipped.push(c);
        }
    }
    if !skipped.is_empty() {
        lines.push(String::new());
        for c in skipped {
            let tr = last_by(tracks, "n", need(c, "to")?)?;
            lines.push(format!("    {} {}: {}", py_str(need(c, "at")?)?, py_str(get_or(tr, "title", &Json::Str(String::new()))?)?,
                               py_str(need(c, "status")?)?));
        }
    }
    if let Some(ch) = chapters.filter(|c| !c.is_empty()) {
        if !picks.is_empty() || t("shorts") {
            lines.extend([String::new(), "  SoundCloud timestamps (for the full set)".into()]);
            lines.extend(ch.iter().map(|x| format!("    {x}")));
        }
    }
    Ok(lines)
}

#[cfg(test)]
mod tests_e2 {
    //! tests/test_mixtools_rs.py (docs/RUST-tests.md, 15-7e2), Python's answers written in.
    use super::*;
    use store::pyjson::loads;

    const MOODS: [&str; 5] = ["aggressive", "happy", "party", "relaxed", "sad"];

    fn j(t: &str) -> Json {
        loads(t).unwrap()
    }

    fn moods() -> Vec<String> {
        MOODS.iter().map(|m| m.to_string()).collect()
    }

    const MIX: &str = r#"{"_saved": "s", "file": "/x/Rec.wav", "duration": "6:00",
        "timeline": [{"start": "0:00", "end": "3:00", "lufs": -10.0, "mood": {"happy": 0.25}},
                     {"start": "3:00", "end": "6:00", "lufs": -8.0, "mood": {"happy": 0.75}}],
        "tracklist": {"key_model": "cnn", "transitions": {"same key": 2, "clash": 1},
                      "keylock": {"verdict": "on", "blend_lag_seconds": 30},
                      "tracks": [{"n": 1, "start": "0:00", "heard_mood": {"happy": 0.5}, "own_mood": {"happy": 0.25},
                                  "view_mood": {"happy": 0.75}, "genre": "Techno", "view_genre": "Techno",
                                  "library_genre": "House"}]}}"#;

    fn at<'a>(x: &'a Json, path: &[&str]) -> &'a Json {
        path.iter().fold(x, |x, k| need(x, k).unwrap())
    }

    #[test]
    fn report_parts() {
        let mixes = Json::List(vec![j(MIX)]);
        let a = arc(&mixes, &moods()).unwrap();
        let Json::List(parts) = at(&a, &["parts"]) else { panic!() };
        assert_eq!(parts[0], j(r#"{"part": 2, "mixes": 1, "mood": {"happy": 0.25}, "lufs": -10.0}"#));
        let v = view(&mixes, &moods()).unwrap();
        assert_eq!(at(&v, &["moods", "happy", "view_error"]), &Json::Float(0.25));
        assert_eq!(at(&v, &["genre"]), &j(r#"{"tracks": 1, "same_as_view": 1, "same_as_own": 0}"#));
        assert_eq!(secs(&Json::Str("1:02:03.5".into())).unwrap(), 3723.5);
    }

    #[test]
    fn clips() {
        let clips = j(r#"[{"n": 1, "start": 0.0, "end": 40.0, "rank": 1, "movement": 0.1},
                          {"n": 2, "start": 60.0, "end": 100.0, "rank": 2, "movement": 0.9}]"#);
        assert_eq!(parse_pick("2", &clips).unwrap(), Ok(1));
        assert_eq!(parse_pick("7:35-8:15", &clips).unwrap(), Err((455.0, 495.0)));
        assert!(parse_pick("8:15-7:35", &clips).unwrap_err().starts_with("SystemExit"));
        assert_eq!(rank_with_movement(&clips).unwrap(), [(2, 1), (1, 2)]);
        assert_eq!(stamp(4055.0).unwrap(), "1h07m35s");
        assert!(check_fits(&clips, 30.0).unwrap().unwrap().contains("starts after the video ends"));
    }

    #[test]
    fn clipdesc() {
        assert_eq!(parse_at(&[" 2 = 41:20 ".into()]).unwrap(), [(2, 2480.0)]);
        assert_eq!(per_second(&[-10.0, f64::NAN, -20.0, -30.0], 0.5).unwrap(), [-40.0, -25.0]);
        assert!(confident(&j(r#"{"at": 3, "score": 0.65, "next": 0.5}"#)).unwrap());
        let c = j(r#"{"n": 1, "file": "a.mp4", "start": "1:00", "end": "1:40", "rise_lu": 2.0, "lufs": -9.5}"#);
        assert_eq!(line(&c, true).unwrap(), "Clip 1 (a.mp4): 1:00-1:40 (mix time; no video offset)  -9.5 LUFS, rises +2.0 LU");
    }

    /// test_clipdesc.py's parse_at and line, whole.
    #[test]
    fn clipdesc_f() {
        assert_eq!(parse_at(&["2=41:20".into(), " 3 = 1:02:05 ".into()]).unwrap(), [(2, 2480.0), (3, 3725.0)]);
        assert!(parse_at(&[]).unwrap().is_empty());
        assert_eq!(parse_at(&["41:20".into()]).unwrap_err(), "SystemExit: --at");
        let c = j(r#"{"n": 1, "file": "c1.mp4", "start": "41:20", "end": "42:00", "video": "41:34-42:14", "lufs": -8.9,
            "rise_lu": 3.1, "energy": 0.64, "track": "A - B", "genre": ["Tech House", "House"],
            "moods": {"party": 0.71, "aggressive": 0.58, "happy": 0.4, "sad": 0.01}, "bpm": 128.0}"#);
        assert_eq!(line(&c, true).unwrap(), "Clip 1 (c1.mp4): 41:34-42:14  -8.9 LUFS, rises +3.1 LU, energy 0.64  (A - B)\n    \
                                             genre Tech House / House · moods party 0.71, aggressive 0.58, happy 0.40 · 128.0 BPM");
        let miss = line(&j(r#"{"n": 2, "file": "c2.mp4", "match": {"score": 0.31, "next": 0.29}}"#), true).unwrap();
        assert!(miss.contains("no confident match") && miss.contains("--at 2=M:SS"), "{miss}");
    }

    #[test]
    fn standalone() {
        assert_eq!(plain(Some("Desire (Deviu, MARTMAD Remix)")), "Desire");
        assert_eq!(plain(Some("(x)")), "(x)");
        assert_eq!(clock(&Json::Float(3725.4)).unwrap(), "1:02:05");
        assert_eq!(longest(&[true, false, true, false, false, true], 1), (0, 3));
        assert_eq!(date(&j(r#"{"recording_start": "2026-11-03 21:04:37"}"#)).unwrap(), "3 Nov 2026");
        let p = piece(&j(r#"{"n": 2, "artist": "B", "title": "Two (Mix)"}"#),
                      &j(r#"{"n": 1, "artist": "A", "title": "One", "transition": "one step"}"#),
                      &j(r#"{"bars": 64, "from": "1:00", "to": "3:00"}"#), &j("{}"), "Live Mashup", "<link>", &[]).unwrap();
        assert_eq!(at(&p, &["title"]), &Json::Str("A vs B – One x Two (Live Mashup)".into()));
        let Json::Str(why) = at(&p, &["why"]) else { panic!() };
        assert!(why.ends_with("; keys: one step"), "{why}");
    }
}
