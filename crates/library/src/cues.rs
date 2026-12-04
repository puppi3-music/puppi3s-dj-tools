//! The NML edits of cues.py's `apply` (with `resolve`, what an approval does to a track's cues) and gridfix.py's
//! `apply` (docs/RUST.md stage 9b-2). Python keeps the DB, the plans' loading, `_preview_pending`, `_unticked` and
//! `_save`: it passes the approvals as plain values and gets the new text, the counts, the examples and what was done.
//! A value Python would refuse (a HOTCUE int() can't read, a cue that isn't found, NaN times) goes back to Python.

use crate::py;
use crate::traktor::{Error, Result, attrs, esc, file_stamp, get, location_paths, search_tag, set_attr, set_entry_stamp};
use crate::write::{each_entry, path_name};
use std::collections::HashMap;

fn unsupported(m: &str) -> Error {
    Error::Unsupported(m.into())
}

/// Python's `f"{x:.{prec}f}"` (and `+` for `f"{x:+.{prec}f}"`) of a float: correctly rounded, ties to even on the
/// exact binary value, as Rust's own; "inf"/"nan" spelled as Python's.
pub fn fixed(x: f64, prec: usize, plus: bool) -> String {
    let sign = if plus && (x > 0.0 || (x == 0.0 && x.is_sign_positive()) || x.is_nan()) { "+" } else { "" };
    if x.is_nan() {
        return format!("{sign}nan");
    }
    if x.is_infinite() {
        return format!("{sign}{}", if x > 0.0 { "inf" } else { "-inf" });
    }
    format!("{sign}{x:.prec$}")
}

/// Python's float `divmod(vx, wx)` (floatobject.c's `_float_div_mod`).
fn divmod(vx: f64, wx: f64) -> (f64, f64) {
    let mut m = vx % wx;
    let mut div = (vx - m) / wx;
    if m != 0.0 {
        if (wx < 0.0) != (m < 0.0) {
            m += wx;
            div -= 1.0;
        }
    } else {
        m = 0.0_f64.copysign(wx);
    }
    let fd = if div != 0.0 {
        let mut f = div.floor();
        if div - f > 0.5 {
            f += 1.0;
        }
        f
    } else {
        0.0_f64.copysign(vx / wx)
    };
    (fd, m)
}

/// cues.py's `_clock(s)`: `f"{int(s // 60)}:{s % 60:04.1f}"`; int() of inf/NaN raises: Python's code.
pub fn clock(s: f64) -> Result<String> {
    if !s.is_finite() {
        return Err(unsupported("clock of inf/nan"));
    }
    let (d, m) = divmod(s, 60.0);
    let d = if d == 0.0 { 0.0 } else { d }; // int(-0.0) is 0
    let r = fixed(m, 1, false);
    Ok(format!("{d:.0}:{}{r}", if r.len() < 4 { "0".repeat(4 - r.len()) } else { String::new() }))
}

// ---------------------------------------------------------------------------------------------------------------
// resolve
// ---------------------------------------------------------------------------------------------------------------

/// One of the track's cues (not the grid marker): {ms, type, hotcue}; type None where the CUE_V2 has no TYPE.
#[derive(Clone, Debug)]
pub struct Cue {
    pub ms: f64,
    pub kind: Option<String>,
    pub hotcue: i64,
}

#[derive(Clone, Debug)]
pub struct Add {
    pub name: String,
    pub kind: String,
    pub ms: f64,
    pub len_ms: f64,
    pub slot: Option<i64>,
    pub hand: bool,
    /// `a.get("source")` when truthy, as str()
    pub source: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Move {
    pub hotcue: i64,
    pub from_ms: f64,
    pub to_ms: f64,
}

#[derive(Clone, Debug)]
pub struct Remove {
    pub hotcue: i64,
    pub kind: String,
    pub ms: f64,
    /// `r["name"]` (None: falsy)
    pub name: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub add: Vec<Add>,
    pub moves: Vec<Move>,
    pub remove: Vec<Remove>,
    pub renumber: bool,
}

/// `resolve`'s answer, by index into the plan's lists: (moves, [(add, slot)], renumbered (hotcue, ms, to), skipped,
/// removes).
pub struct Resolved {
    pub moves: Vec<usize>,
    pub adds: Vec<(usize, i64)>,
    pub renum: Vec<(i64, f64, i64)>,
    pub skipped: Vec<String>,
    pub removes: Vec<usize>,
}

fn same_cue(a: &Cue, b: &Remove) -> bool {
    a.hotcue == b.hotcue && a.kind.as_deref() == Some(b.kind.as_str()) && (a.ms - b.ms).abs() < 1.0
}

struct Held {
    ms: f64,
    kind: Option<String>,
    hotcue: i64,
    h0: i64,
}

fn lt(a: f64, b: f64) -> std::cmp::Ordering {
    a.partial_cmp(&b).expect("no NaN here")
}

/// cues.py's `resolve(every, plan, bpm)`.
pub fn resolve(every: &[Cue], plan: &Plan, bpm: f64) -> Result<Resolved> {
    if every.iter().any(|c| c.ms.is_nan())
        || plan.add.iter().any(|a| a.ms.is_nan())
        || plan.moves.iter().any(|m| m.to_ms.is_nan())
    {
        return Err(unsupported("NaN cue time")); // Python's sort with NaN
    }
    let bar_ms = 4.0 * 60000.0 / bpm;
    let (mut moves, mut skipped, mut removes) = (vec![], vec![], vec![]);
    for (i, r) in plan.remove.iter().enumerate() {
        if every.iter().any(|c| same_cue(c, r)) {
            removes.push(i);
        } else {
            let what = if r.hotcue >= 0 { format!("cue {}", r.hotcue + 1) } else { r.kind.clone() };
            skipped.push(format!("{what} at {} isn't where it was; not deleted", clock(r.ms / 1000.0)?));
        }
    }
    let every: Vec<&Cue> = every.iter().filter(|c| !removes.iter().any(|&i| same_cue(c, &plan.remove[i]))).collect();
    let mut cues: Vec<Held> =
        every.iter().map(|c| Held { ms: c.ms, kind: c.kind.clone(), hotcue: c.hotcue, h0: c.hotcue }).collect();
    for (i, mv) in plan.moves.iter().enumerate() {
        match cues.iter_mut().find(|c| c.hotcue == mv.hotcue && (c.ms - mv.from_ms).abs() < 1.0) {
            None => skipped.push(format!("cue {} isn't where it was; not moved", mv.hotcue + 1)),
            Some(hit) => {
                hit.ms = mv.to_ms;
                moves.push(i);
            }
        }
    }
    let gone: Vec<i64> = removes.iter().map(|&i| plan.remove[i].hotcue).filter(|h| (0..7).contains(h)).collect();
    for c in cues.iter_mut() {
        if (0..7).contains(&c.hotcue) {
            let h = c.hotcue;
            c.hotcue -= gone.iter().filter(|&&g| g < h).count() as i64;
        }
    }
    let n_cues = cues.len();
    let starts: Vec<f64> =
        cues.iter().filter(|c| matches!(c.kind.as_deref(), Some("cue" | "loop"))).map(|c| c.ms).collect();
    // the arena: the track's cues, then the new ones; held = your hot cues and, as they're placed, the new ones
    let mut held: Vec<usize> = (0..n_cues).filter(|&i| cues[i].hotcue >= 0).collect();
    let mut new: Vec<(usize, usize)> = vec![]; // (arena index, add index)
    let picked = plan.add.iter().any(|a| a.slot.is_some());
    let mut order: Vec<usize> = (0..plan.add.len()).collect();
    order.sort_by(|&x, &y| {
        let (a, b) = (&plan.add[x], &plan.add[y]);
        (a.slot.is_none(), a.kind == "loop").cmp(&(b.slot.is_none(), b.kind == "loop")).then(lt(a.ms, b.ms))
    });
    for ai in order {
        let a = &plan.add[ai];
        let near = if a.hand { 1.0 } else { bar_ms };
        if starts.iter().any(|s| (a.ms - s).abs() < near) {
            skipped.push(format!("one of your cues is already {} {}", if a.hand { "at" } else { "within a bar of" },
                                 clock(a.ms / 1000.0)?));
            continue;
        }
        if new.iter().any(|&(k, _)| (a.ms - cues[k].ms).abs() < near) {
            skipped.push(format!("{} at {} is {} another approved cue", a.name, clock(a.ms / 1000.0)?,
                                 if a.hand { "at the same spot as" } else { "within a bar of" }));
            continue;
        }
        let mut at: HashMap<i64, usize> = HashMap::new();
        for &k in &held {
            at.insert(cues[k].hotcue, k);
        }
        let slot;
        if let Some(s) = a.slot {
            let mut chain: Vec<usize> = vec![];
            while let Some(&k) = at.get(&(s + chain.len() as i64)) {
                chain.push(k);
            }
            if s + chain.len() as i64 > 7 || chain.iter().any(|&k| cues[k].kind.as_deref() != Some("cue")) {
                skipped.push(if chain.is_empty() {
                    format!("slot {} isn't a hot-cue slot", s + 1)
                } else {
                    format!("no room to put {} at {} in slot {}: the slots after it are full or hold a loop", a.name,
                            clock(a.ms / 1000.0)?, s + 1)
                });
                continue;
            }
            for k in chain {
                cues[k].hotcue += 1;
            }
            slot = s;
        } else {
            let prefer: Vec<i64> = if a.kind == "loop" { std::iter::once(7).chain(0..7).collect() } else { (0..8).collect() };
            match prefer.into_iter().find(|s| !at.contains_key(s)) {
                None => {
                    skipped.push(format!("no free hot-cue slot for {} at {}", a.name, clock(a.ms / 1000.0)?));
                    continue;
                }
                Some(s) => slot = s,
            }
        }
        cues.push(Held { ms: a.ms, kind: Some(a.kind.clone()), hotcue: slot, h0: slot });
        new.push((cues.len() - 1, ai));
        held.push(cues.len() - 1);
    }
    let mut pts: Vec<&&Cue> = every.iter().filter(|c| c.kind.as_deref() == Some("cue") && c.hotcue >= 0).collect();
    pts.sort_by(|a, b| lt(a.ms, b.ms));
    let hs: Vec<i64> = pts.iter().map(|c| c.hotcue).collect();
    let mut sorted_hs = hs.clone();
    sorted_hs.sort();
    let in_order = hs == sorted_hs;
    if in_order && !picked && new.iter().any(|&(k, _)| cues[k].kind.as_deref() == Some("cue")) {
        let mut mine: Vec<usize> = held.iter().copied().filter(|&k| cues[k].kind.as_deref() == Some("cue")).collect();
        mine.sort_by(|&x, &y| lt(cues[x].ms, cues[y].ms));
        let mut slots: Vec<i64> = mine.iter().map(|&k| cues[k].hotcue).collect();
        slots.sort();
        for (k, s) in mine.into_iter().zip(slots) {
            cues[k].hotcue = s;
        }
    }
    if plan.renumber {
        let taken: Vec<i64> = held.iter().filter(|&&k| !(cues[k].kind.as_deref() == Some("cue") && cues[k].hotcue < 7))
            .map(|&k| cues[k].hotcue).collect();
        let free: Vec<i64> = (0..7).filter(|s| !taken.contains(s)).collect();
        let mut pick: Vec<usize> =
            held.iter().copied().filter(|&k| cues[k].kind.as_deref() == Some("cue") && cues[k].hotcue < 7).collect();
        pick.sort_by(|&x, &y| lt(cues[x].ms, cues[y].ms));
        for (k, s) in pick.into_iter().zip(free) {
            cues[k].hotcue = s;
        }
    }
    let renum = cues[..n_cues].iter().filter(|c| c.hotcue != c.h0).map(|c| (c.h0, c.ms, c.hotcue)).collect();
    let adds = new.iter().map(|&(k, ai)| (ai, cues[k].hotcue)).collect();
    Ok(Resolved { moves, adds, renum, skipped, removes })
}

// ---------------------------------------------------------------------------------------------------------------
// cues.apply's pass
// ---------------------------------------------------------------------------------------------------------------

pub struct Todo {
    pub grid: String,
    pub plan: Plan,
    /// `plan.get("bpm")` when truthy
    pub bpm: Option<f64>,
    pub restore: bool,
}

pub struct CuesPass {
    pub text: Option<String>,
    /// tracks, cues_added, cues_moved, cues_renumbered, cues_deleted
    pub counts: [usize; 5],
    pub skipped: Vec<String>,
    pub examples: Vec<String>,
    pub done: Vec<String>,
}

const NOGRID: &str = "nogrid";

fn cue_type(t: Option<&str>) -> Option<String> {
    Some(match t? {
        "0" => "cue",
        "1" => "fade-in",
        "2" => "fade-out",
        "3" => "load",
        "4" => "grid",
        "5" => "loop",
        o => o,
    }.to_string())
}

fn type_code(kind: &str) -> Result<&'static str> {
    Ok(match kind {
        "cue" => "0",
        "fade-in" => "1",
        "fade-out" => "2",
        "load" => "3",
        "grid" => "4",
        "loop" => "5",
        _ => return Err(unsupported("cue type")), // KeyError
    })
}

/// `float(s)`, ValueError back to Python.
fn pyfloat(s: &str) -> Result<f64> {
    py::float(s).ok_or_else(|| unsupported("float()"))
}

/// The CUE_V2 start tags: (start, end, attrs).
fn cue_tags(entry: &str) -> Vec<(usize, usize, crate::traktor::Attrs)> {
    let mut out = vec![];
    let mut at = 0;
    while let Some((s, e)) = search_tag(entry, "CUE_V2", at) {
        out.push((s, e, attrs(&entry[s..e])));
        at = e;
    }
    out
}

fn start_or(a: &crate::traktor::Attrs, default: f64) -> Result<f64> {
    get(a, "START").map(pyfloat).unwrap_or(Ok(default))
}

/// `same_grid(key, bpm, grid_ms)`.
fn same_grid(key: &str, bpm: f64, grid_ms: f64) -> bool {
    let k = key.split_once('|').map_or(key, |(_, r)| r);
    k == format!("{}|{}", fixed(bpm, 4, false), fixed(grid_ms, 3, false))
}

/// The first hit of `next(c for c in finditer(CUE_V2, entry) if want(attrs))`; none: StopIteration, Python's code.
fn find_cue(entry: &str, mut want: impl FnMut(&crate::traktor::Attrs) -> Result<bool>) -> Result<(usize, usize)> {
    for (s, e, a) in cue_tags(entry) {
        if want(&a)? {
            return Ok((s, e));
        }
    }
    Err(unsupported("cue not found"))
}

/// `_drop_tag(entry, hit)`.
fn drop_tag(entry: &str, (s, e): (usize, usize)) -> Result<String> {
    let (mut a, mut b) = (s, e);
    if !entry[s..e].ends_with("/>") {
        b = b + entry[b..].find("</CUE_V2>").ok_or_else(|| unsupported("no </CUE_V2>"))? + "</CUE_V2>".len();
    }
    while a > 0 && matches!(entry.as_bytes()[a - 1], b' ' | b'\t') {
        a -= 1;
    }
    if entry[b..].starts_with("\r\n") {
        b += 2;
    } else if entry[b..].starts_with('\n') {
        b += 1;
    }
    Ok(format!("{}{}", &entry[..a], &entry[b..]))
}

/// `_cue_tag(name, kind, ms, len_ms, slot)`.
fn cue_tag(a: &Add, slot: i64) -> String {
    format!("<CUE_V2 NAME=\"{}\" DISPL_ORDER=\"0\" TYPE=\"{}\" START=\"{}\" LEN=\"{}\" REPEATS=\"-1\" HOTCUE=\"{slot}\"></CUE_V2>\n",
            esc(&a.name), if a.kind == "loop" { 5 } else { 0 }, fixed(a.ms, 6, false), fixed(a.len_ms, 6, false))
}

fn first_stamp(paths: &[String]) -> Option<String> {
    paths.iter().find_map(|p| file_stamp(p).filter(|s| !s.is_empty()))
}

fn splice(entry: &str, (s, e): (usize, usize), tag: &str) -> String {
    format!("{}{tag}{}", &entry[..s], &entry[e..])
}

/// cues.py `apply`'s pass over the COLLECTION.
pub fn cues_write(t: &str, todo: &HashMap<String, Todo>) -> Result<CuesPass> {
    let mut c = [0usize; 5];
    let (mut skipped_all, mut examples, mut done) = (vec![], vec![], vec![]);
    let text = each_entry(t, |entry| {
        let Some((ls, le)) = search_tag(entry, "LOCATION", 0) else { return Ok(entry.to_string()) };
        let paths = location_paths(&attrs(&entry[ls..le]));
        let Some(p) = paths.iter().find(|p| todo.contains_key(*p)) else { return Ok(entry.to_string()) };
        let td = &todo[p];
        let name = path_name(p);
        let tags = cue_tags(entry);
        let grid: Vec<&crate::traktor::Attrs> = tags.iter().map(|x| &x.2).filter(|a| get(a, "TYPE") == Some("4")).collect();
        let bpm = match search_tag(entry, "TEMPO", 0) {
            Some((s, e)) => match get(&attrs(&entry[s..e]), "BPM") {
                Some(v) if !v.is_empty() => pyfloat(v)?,
                _ => 0.0,
            },
            None => 0.0,
        };
        let quiet = td.restore;
        if td.grid != NOGRID && (grid.is_empty() || bpm == 0.0 || {
            let g = get(grid[0], "START").ok_or_else(|| unsupported("grid START"))?; // KeyError
            !same_grid(&td.grid, bpm, pyfloat(g)?)
        }) {
            if !quiet {
                skipped_all.push(format!("{name}: beat grid changed since you approved; approve again"));
            }
            return Ok(entry.to_string());
        }
        if !quiet {
            done.push(p.clone());
        }
        let mut every = vec![];
        for (_, _, a) in &tags {
            if get(a, "TYPE") == Some("4") {
                continue;
            }
            let ms = pyfloat(get(a, "START").ok_or_else(|| unsupported("START"))?)?;
            let hotcue = match get(a, "HOTCUE") {
                None => -1,
                Some(h) => py::int(h).and_then(|v| i64::try_from(v).ok()).ok_or_else(|| unsupported("int()"))?,
            };
            every.push(Cue { ms, kind: cue_type(get(a, "TYPE")), hotcue });
        }
        let eff = if bpm != 0.0 { bpm } else { td.bpm.unwrap_or(120.0) };
        let r = resolve(&every, &td.plan, eff)?;
        if !quiet {
            skipped_all.extend(r.skipped.iter().map(|w| format!("{name}: {w}")));
        }
        let plan = &td.plan;
        let old = entry;
        let mut entry = entry.to_string();
        for &i in &r.removes {
            let rm = &plan.remove[i];
            let (hc, code) = (rm.hotcue.to_string(), type_code(&rm.kind)?);
            let hit = find_cue(&entry, |a| {
                Ok(get(a, "HOTCUE").unwrap_or("-1") == hc && get(a, "TYPE") == Some(code)
                    && (start_or(a, -1e9)? - rm.ms).abs() < 1.0)
            })?;
            entry = drop_tag(&entry, hit)?;
            c[4] += 1;
            let what = if rm.hotcue >= 0 { format!("cue {}", rm.hotcue + 1) } else { rm.kind.clone() };
            let nm = rm.name.as_deref().filter(|n| !n.is_empty()).map(|n| format!(" {n}")).unwrap_or_default();
            examples.push(format!("{name}: − {what}{nm} at {} deleted", clock(rm.ms / 1000.0)?));
        }
        for &i in &r.moves {
            let mv = &plan.moves[i];
            let hc = mv.hotcue.to_string();
            let hit = find_cue(&entry, |a| Ok(get(a, "HOTCUE") == Some(hc.as_str()) && (start_or(a, -1e9)? - mv.from_ms).abs() < 1.0))?;
            let tag = set_attr(&entry[hit.0..hit.1], "START", &fixed(mv.to_ms, 6, false))?;
            entry = splice(&entry, hit, &tag);
            c[2] += 1;
            examples.push(format!("{name}: cue {} {} → {}", mv.hotcue + 1, clock(mv.from_ms / 1000.0)?, clock(mv.to_ms / 1000.0)?));
        }
        let mut hits = vec![];
        for &(h, ms, to) in &r.renum {
            let hc = h.to_string();
            let hit = find_cue(&entry, |a| Ok(get(a, "HOTCUE") == Some(hc.as_str()) && (start_or(a, -1e9)? - ms).abs() < 1.0))?;
            hits.push(((h, to), hit));
        }
        hits.sort_by_key(|x| std::cmp::Reverse(x.1.0));
        for ((h, to), hit) in hits {
            let tag = set_attr(&entry[hit.0..hit.1], "HOTCUE", &to.to_string())?;
            entry = splice(&entry, hit, &tag);
            c[3] += 1;
            examples.push(format!("{name}: cue {} → slot {}", h + 1, to + 1));
        }
        let mut new = String::new();
        for &(ai, slot) in &r.adds {
            let a = &plan.add[ai];
            new.push_str(&cue_tag(a, slot));
            c[1] += 1;
            let from = match &a.source {
                Some(s) => format!(" (from {s})"),
                None if quiet => " (restored)".into(),
                None => String::new(),
            };
            examples.push(format!("{name}: + {} at {} in slot {}{from}", a.name, clock(a.ms / 1000.0)?, slot + 1));
        }
        if !new.is_empty() {
            let k = entry.rfind("</ENTRY>").ok_or_else(|| unsupported("no </ENTRY>"))?;
            entry.insert_str(k, &new);
        }
        if entry != old {
            c[0] += 1;
            if let Some(stamp) = first_stamp(&paths) {
                entry = set_entry_stamp(&entry, Some(&stamp))?;
            }
        }
        Ok(entry)
    })?;
    Ok(CuesPass { text, counts: c, skipped: skipped_all, examples, done })
}

// ---------------------------------------------------------------------------------------------------------------
// gridfix.apply's pass
// ---------------------------------------------------------------------------------------------------------------

/// An approved grid fix: (bpm, grid_ms, shift_ms) as the plan has them.
pub struct GridPass {
    pub text: Option<String>,
    /// tracks, cues_moved
    pub counts: [usize; 2],
    pub skipped: Vec<String>,
    pub examples: Vec<String>,
    /// (path, Traktor's bpm, the new grid marker as written) in the order written
    pub done: Vec<(String, f64, f64)>,
}

fn plural(n: usize, w: &str) -> String {
    format!("{w}{}", if n != 1 { "s" } else { "" })
}

/// gridfix.py `apply`'s pass.
pub fn grid_write(t: &str, todo: &HashMap<String, (f64, f64, f64)>) -> Result<GridPass> {
    let mut c = [0usize; 2];
    let (mut skipped, mut examples, mut done) = (vec![], vec![], vec![]);
    let text = each_entry(t, |entry| {
        let Some((ls, le)) = search_tag(entry, "LOCATION", 0) else { return Ok(entry.to_string()) };
        let paths = location_paths(&attrs(&entry[ls..le]));
        let Some(p) = paths.iter().find(|p| todo.contains_key(*p)) else { return Ok(entry.to_string()) };
        let (pbpm, pgrid, shift) = todo[p];
        let name = path_name(p);
        let tags = cue_tags(entry);
        let grid: Vec<&crate::traktor::Attrs> = tags.iter().map(|x| &x.2).filter(|a| get(a, "TYPE") == Some("4")).collect();
        let bpm = match search_tag(entry, "TEMPO", 0) {
            Some((s, e)) => match get(&attrs(&entry[s..e]), "BPM") {
                Some(v) if !v.is_empty() => pyfloat(v)?,
                _ => 0.0,
            },
            None => 0.0,
        };
        if grid.is_empty() || bpm == 0.0 || {
            let g = pyfloat(get(grid[0], "START").ok_or_else(|| unsupported("grid START"))?)?;
            !((pbpm - bpm).abs() < 1e-3 && (pgrid - g).abs() < 1e-3)
        } {
            skipped.push(format!("{name}: beat grid changed since you approved; approve again"));
            return Ok(entry.to_string());
        }
        let bar = 4.0 * 60000.0 / bpm;
        let mut new = vec![];
        for (s, e, a) in &tags {
            let start = start_or(a, 0.0)?;
            let mut t = start + shift;
            let is_grid = get(a, "TYPE") == Some("4");
            if t < 0.0 && is_grid {
                t += bar * (-t / bar).ceil();
            } else if t < 0.0 {
                skipped.push(format!("{name}: a cue at {} would move before the start", clock(start / 1000.0)?));
                return Ok(entry.to_string());
            }
            new.push(((*s, *e), t, is_grid));
        }
        let mut entry = entry.to_string();
        for &(hit, t, _) in new.iter().rev() {
            let tag = set_attr(&entry[hit.0..hit.1], "START", &fixed(t, 6, false))?;
            entry = splice(&entry, hit, &tag);
        }
        let moved = new.len() - grid.len();
        c[0] += 1;
        c[1] += moved;
        let with = if moved > 0 {
            format!(", with {moved} {}/{}/{}", plural(moved, "cue"), plural(moved, "loop"), plural(moved, "marker"))
        } else {
            String::new()
        };
        examples.push(format!("{name}: grid {} ms{with}", fixed(shift, 1, true)));
        let t4 = new.iter().find(|x| x.2).map(|x| x.1).expect("grid not empty");
        let as_written = pyfloat(&fixed(t4, 6, false))?;
        done.push((p.clone(), bpm, as_written));
        Ok(match first_stamp(&paths) {
            Some(s) => set_entry_stamp(&entry, Some(&s))?,
            None => entry,
        })
    })?;
    Ok(GridPass { text, counts: c, skipped, examples, done })
}
