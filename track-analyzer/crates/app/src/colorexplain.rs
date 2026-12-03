//! colors.explain and explain_text (docs/RUST.md stage 14-3b-3): what each colour means in your collection. Per
//! colour: the sound (PROFILE: the deep moods, instruments and extras, the scanned values, Traktor's play counts and
//! comments) with its Spearman correlation against your scale, your playlists (NODE / PRIMARYKEY, _key_location),
//! where in a set each colour gets played (Traktor's History folder), and whether an artist's tracks sit closer in
//! colour than random groups (numpy's default_rng(0) permutations, crates/ml's Generator). Native only when the deep
//! listening pass has nothing to do (as train); otherwise, and with Rekordbox chosen, the whole command is Python's.
//! The NML and the History files are read as ElementTree sees them (library::xml). A child of colors.rs.

use super::colortrain::spearman;
use super::*;
use regex::Regex;

const MIN_TRACKS: usize = 30;

#[derive(Clone, Copy)]
enum Src {
    Db,
    Mood,
    Inst,
    Extra,
    Nml,
}

/// colors.PROFILE: (label, where the value comes from, key)
const PROFILE: [(&str, Src, &str); 26] = [
    ("approachability", Src::Extra, "approachability"), ("engagement", Src::Extra, "engagement"),
    ("aggressive", Src::Mood, "aggressive"), ("happy", Src::Mood, "happy"), ("party", Src::Mood, "party"),
    ("relaxed", Src::Mood, "relaxed"), ("sad", Src::Mood, "sad"),
    ("piano", Src::Inst, "piano"), ("bell", Src::Inst, "bell"), ("strings", Src::Inst, "strings"),
    ("guitar", Src::Inst, "guitar"), ("bass", Src::Inst, "bass"), ("computer", Src::Inst, "computer"),
    ("synthesizer", Src::Inst, "synthesizer"), ("pad", Src::Inst, "pad"), ("vocal share", Src::Inst, "vocal_share"),
    ("drop lift dB", Src::Extra, "drop_lift_db"), ("intro s", Src::Extra, "intro_sec"),
    ("breakdown share", Src::Extra, "breakdown_share"), ("longest break s", Src::Extra, "longest_break_sec"),
    ("bpm", Src::Db, "bpm"), ("lufs", Src::Db, "lufs"), ("minor key", Src::Db, "minor"),
    ("length min", Src::Db, "minutes"), ("plays (median)", Src::Nml, "plays"), ("purchased", Src::Nml, "purchased"),
];

const NOTES: [&str; 2] = [
    "profile: averages per colour (plays: median). correlation: Spearman with Red=1 … Magenta=7, so + means more of it toward Magenta.",
    "instrument scores come from a tagger trained on non-club music: compare colours, don't read them as absolute amounts.",
];

/// colors._key_location(key): a playlist PRIMARYKEY as LOCATION attributes.
fn key_location(key: &str) -> Vec<(String, String)> {
    let Some(i) = key.find("/:") else { return vec![] };
    let (vol, rest) = (&key[..i], &key[i..]);
    let j = rest.rfind("/:").unwrap_or(0);
    vec![("VOLUME".into(), vol.into()), ("DIR".into(), rest[..j + 2].into()), ("FILE".into(), rest[j + 2..].into())]
}

/// colors._artists(credit)
fn artists(re: &Regex, credit: &str) -> Vec<String> {
    re.split(credit).map(library::py::strip).filter(|a| !a.is_empty()).map(lower).collect()
}

/// `float(s)`; ValueError (Python's crash) and NaN (its sort) handed to Python.
fn pyfloat(s: &str) -> Result<f64, Error> {
    library::py::float(s).filter(|x| !x.is_nan()).map_or_else(bad_value, Ok)
}

/// colors._history_colours(hroot, colour_of): the colours of a History file's plays in play order (the HISTORY
/// playlist's entries by their start, public plays only, a track repeated back to back once).
/// A track's colour from LOCATION attributes (explain's colour_of).
type ColourOf<'a> = dyn Fn(&[(String, String)]) -> Option<i64> + 'a;

fn history_colours(h: &library::xml::Doc, colour_of: &ColourOf) -> Vec<i64> {
    let mut locs: HashMap<String, &Vec<(String, String)>> = HashMap::new();
    if let Some(hc) = h.find(h.root, "COLLECTION") {
        for e in h.iter(hc, "ENTRY") {
            if let Some(l) = h.find(e, "LOCATION") {
                let a = &h.els[l];
                let g = |k: &str| a.get(k).unwrap_or("").to_string();
                locs.insert(g("VOLUME") + &g("DIR") + &g("FILE"), &a.attrs);
            }
        }
    }
    let mut plays: Vec<((i128, i128), &str, i64)> = vec![];
    for e in h.iter(h.root, "ENTRY") {
        let (Some(pk), Some(x)) = (h.find(e, "PRIMARYKEY"), h.find(e, "EXTENDEDDATA")) else { continue };
        let x = &h.els[x];
        let Some(st) = x.get("STARTTIME") else { continue };
        if x.get("PLAYEDPUBLIC") == Some("0") {
            continue;
        }
        let (Some(d), Some(t)) = (library::py::int(x.get("STARTDATE").unwrap_or("0")), library::py::int(st)) else { continue };
        let key = h.els[pk].get("KEY").unwrap_or("");
        let c = match locs.get(key).filter(|a| !a.is_empty()) {
            Some(a) => colour_of(a),
            None => colour_of(&key_location(key)),
        };
        if let Some(c) = c {
            plays.push(((d, t), key, c));
        }
    }
    plays.sort_by_key(|p| p.0);
    let mut seq: Vec<(&str, i64)> = vec![];
    for (_, key, c) in plays {
        if seq.last().is_none_or(|l| l.0 != key) {
            seq.push((key, c));
        }
    }
    seq.into_iter().map(|(_, c)| c).collect()
}

/// `float(attrs.get(k) or 0)`
fn attr_num(e: &library::xml::Element, k: &str) -> Result<f64, Error> {
    match e.get(k) {
        None | Some("") => Ok(0.0),
        Some(s) => pyfloat(s),
    }
}

/// `(d or {}).get(k)` of a cached JSON dict, as a float (None: NaN)
fn dval(d: Option<&Json>, k: &str) -> Result<f64, Error> {
    let v = match d {
        None | Some(Json::Null) => None,
        Some(Json::List(l)) if l.is_empty() => None,
        Some(Json::Object(o)) => o.iter().rev().find(|(n, _)| n == k).map(|(_, v)| v),
        Some(_) => return bad_value(), // .get on something else raises
    };
    Ok(match v {
        None => f64::NAN,
        Some(j) => jnum_opt(j)?.unwrap_or(f64::NAN),
    })
}

/// np.nanmean(v): NaNs made 0, numpy's pairwise sum, over the count
fn nanmean(v: &[f64]) -> f64 {
    let z: Vec<f64> = v.iter().map(|x| if x.is_nan() { 0.0 } else { *x }).collect();
    library::tempo::pairwise_sum(&z) / v.iter().filter(|x| !x.is_nan()).count() as f64
}

/// np.nanmedian(v) of a 1-d array: the median of the values that aren't NaN
fn nanmedian(v: &[f64]) -> f64 {
    let mut s: Vec<f64> = v.iter().copied().filter(|x| !x.is_nan()).collect();
    s.sort_by(f64::total_cmp);
    let n = s.len();
    if n % 2 == 1 { s[n / 2] } else { (s[n / 2 - 1] + s[n / 2]) / 2.0 }
}

/// np.nanstd(v)
fn nanstd(v: &[f64]) -> f64 {
    let ok: Vec<f64> = v.iter().copied().filter(|x| !x.is_nan()).collect();
    let m = library::tempo::pairwise_sum(&ok) / ok.len() as f64;
    let d: Vec<f64> = ok.iter().map(|x| (x - m) * (x - m)).collect();
    (library::tempo::pairwise_sum(&d) / ok.len() as f64).sqrt()
}

/// np.mean of whole colours (their sum is exact)
fn imean(v: &[i64]) -> f64 {
    v.iter().sum::<i64>() as f64 / v.len() as f64
}

/// explain's spread(groups): the mean distance of each colour from its group's mean
fn spread<'a>(groups: impl Iterator<Item = &'a [i64]>) -> f64 {
    let d: Vec<f64> = groups.flat_map(|g| {
        let m = imean(g);
        g.iter().map(move |&x| (x as f64 - m).abs())
    }).collect();
    library::tempo::pairwise_sum(&d) / d.len() as f64
}

fn name(c: i64) -> &'static str {
    COLOR_NAMES[c as usize - 1]
}

struct Playlist {
    name: String,
    tracks: usize,
    average: f64,
    counts: Vec<i64>,
    stands_out: Vec<&'static str>,
}

struct Artist {
    name: String,
    tracks: usize,
    average: f64,
    colour: &'static str,
}

struct Artists {
    n: usize,
    within: f64,
    random: f64,
    top: Vec<Artist>,
}

struct Explained {
    tracks: usize,
    used: Vec<i64>,
    per_colour: Vec<i64>,
    /// (label, the value per used colour)
    profile: Vec<(&'static str, Vec<Option<f64>>)>,
    correlations: Vec<(&'static str, f64)>,
    playlists: Vec<Playlist>,
    sessions: i64,
    /// (colour, plays, thirds)
    sets: Vec<(i64, usize, [f64; 3])>,
    artists: Option<Artists>,
}

/// `colors explain` (cli.main's branch: the JSON with --json, else explain_text).
pub(super) fn run(ns: &Namespace, nml: Option<&str>, note: &dyn Fn()) -> R {
    let (nml_path, colors, _n) = match read_traktor_colors(nml) {
        Ok(x) => x,
        Err(e) => {
            note();
            return Err(e);
        }
    };
    let mut con = db()?;
    let mut rows: HashMap<String, (Value, Value, Value, Value, Value)> = HashMap::new();
    for r in con.query(&format!("SELECT path, artist, bpm, lufs, key, duration_sec FROM tracks WHERE {OK}"), &[]).map_err(sql)? {
        let mut it = r.into_iter();
        let Some(Value::Text(p)) = it.next() else { return bad_value() };
        let mut v = || it.next().unwrap_or(Value::Null);
        rows.insert(p, (v(), v(), v(), v(), v()));
    }
    drop(con);
    let colors: Vec<(String, i64)> = colors.into_iter().filter(|(p, _)| rows.contains_key(p)).collect();
    let mut paths: Vec<&str> = colors.iter().map(|(p, _)| p.as_str()).collect();
    paths.sort();
    if paths.len() < MIN_TRACKS {
        note();
        return exit("Need at least 30 coloured tracks that are also scanned: uv run dj-track-analyzer scan --traktor");
    }
    let mut cache = Cache::normal();
    note();
    let todo: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
    super::colordeep::extract_deep(&todo, workers(ns)?, &mut cache)?;
    let d = explain(&nml_path, &colors, &paths, &rows, &mut cache)?;
    if truthy(ns, "json") {
        print_json(&to_json(&d));
    } else {
        println!("{}", text(&d));
    }
    Ok(Done::Code(ExitCode::SUCCESS))
}

/// colors.explain(extract=False) for the web page: tracks without deep features are left out, not measured.
pub(super) fn json(nml: Option<&str>) -> Result<Json, Error> {
    let (nml_path, colors, _n) = read_traktor_colors(nml)?;
    let mut con = db()?;
    let mut rows: HashMap<String, (Value, Value, Value, Value, Value)> = HashMap::new();
    for r in con.query(&format!("SELECT path, artist, bpm, lufs, key, duration_sec FROM tracks WHERE {OK}"), &[]).map_err(sql)? {
        let mut it = r.into_iter();
        let Some(Value::Text(p)) = it.next() else { return bad_value() };
        let mut v = || it.next().unwrap_or(Value::Null);
        rows.insert(p, (v(), v(), v(), v(), v()));
    }
    drop(con);
    let colors: Vec<(String, i64)> = colors.into_iter().filter(|(p, _)| rows.contains_key(p)).collect();
    let mut paths: Vec<&str> = colors.iter().map(|(p, _)| p.as_str()).collect();
    paths.sort();
    if paths.len() < MIN_TRACKS {
        return exit("Need at least 30 coloured tracks that are also scanned: uv run dj-track-analyzer scan --traktor");
    }
    let mut cache = Cache::normal();
    Ok(to_json(&explain(&nml_path, &colors, &paths, &rows, &mut cache)?))
}

type Rows = HashMap<String, (Value, Value, Value, Value, Value)>;

fn explain(nml_path: &Path, colors: &[(String, i64)], paths: &[&str], rows: &Rows, cache: &mut Cache) -> Result<Explained, Error> {
    use library::xml::{self, XmlError};
    let is_nml = nml_path.extension().is_some_and(|e| e.to_string_lossy().to_lowercase() == "nml");
    let bytes = if is_nml { std::fs::read(nml_path)? } else { b"<NML><COLLECTION/></NML>".to_vec() };
    let doc = xml::parse(&bytes).map_err(Error::from)?;
    let Some(coll) = doc.find(doc.root, "COLLECTION") else { return bad_value() };
    let col: HashMap<&str, i64> = colors.iter().map(|(p, c)| (p.as_str(), *c)).collect();
    // Rekordbox: master.db's play counts and comments, playlists and History playlists (rekordbox.read, playlists,
    // histories), matched by path only
    let mut rb_info: HashMap<String, (f64, Value)> = HashMap::new();
    let mut rb_lists: Vec<(String, Vec<i64>)> = vec![];
    let mut rb_sets: Vec<Vec<i64>> = vec![];
    if !is_nml {
        use library::rekordbox::Val;
        let Ok(Some(rb)) = rb_source(Some(&nml_path.to_string_lossy())).map(Result::ok) else { return bad_value() };
        for t in &rb.rows.tracks {
            let p = rb_text(rb_val(t, "path"))?;
            if p.is_empty() {
                continue;
            }
            let plays = match rb_val(t, "plays") { Val::Int(i) => *i as f64, _ => return bad_value() };
            let comment = match rb_val(t, "comment") {
                v if !v.truthy() => Value::Text(String::new()),
                Val::Text(s) => Value::Text(s.clone()),
                _ => return bad_value(), // .lower() of something else raises
            };
            rb_info.insert(library::rekordbox::norm_path(&p, cfg!(windows)), (plays, comment));
        }
        for pl in rb_playlists(&rb)? {
            rb_lists.push((pl.name, pl.files.iter().filter_map(|f| col.get(f.as_str()).copied()).collect()));
        }
        let Ok(rows) = library::rekordbox::history_rows(nml_path) else { return bad_value() };
        let Ok(hs) = library::mixes::rb_histories(&rows, cfg!(windows)) else { return bad_value() };
        for (_, plays) in hs {
            rb_sets.push(plays.iter().filter_map(|p| p.path.as_deref().and_then(|x| col.get(x).copied())).collect());
        }
    }
    let mut nml_info: HashMap<String, usize> = HashMap::new();
    for e in doc.iter(coll, "ENTRY") {
        let (Some(loc), Some(info)) = (doc.find(e, "LOCATION"), doc.find(e, "INFO")) else { continue };
        for p in library::traktor::location_paths(&doc.els[loc].attrs) {
            nml_info.insert(p, info);
        }
    }
    // History and playlists can point to where a file used to be: the file name when one coloured track has it
    let mut by_name: HashMap<String, HashSet<i64>> = HashMap::new();
    for (p, c) in colors {
        by_name.entry(lower(&file_name(p))).or_default().insert(*c);
    }
    let colour_of = |loc: &[(String, String)]| -> Option<i64> {
        let loc = loc.to_vec();
        library::traktor::location_paths(&loc).iter().find_map(|p| col.get(p.as_str()).copied()).or_else(|| {
            let f = lower(library::traktor::get(&loc, "FILE").unwrap_or(""));
            by_name.get(&f).filter(|cs| cs.len() == 1).and_then(|cs| cs.iter().next().copied())
        })
    };

    // one value table per track
    let mut y: Vec<i64> = vec![];
    let mut values: Vec<Vec<f64>> = vec![vec![]; PROFILE.len()];
    let mut used_paths: Vec<&str> = vec![];
    for &p in paths {
        let Some((_, moods, inst, extra)) = cache.deep(p)? else { continue };
        let (_, bpm, lufs, key, dur) = &rows[p];
        let info = nml_info.get(p).map(|&i| &doc.els[i]);
        let minutes = match vnum_(dur)? {
            None => None,
            Some(d) => Some(d / 60.0).filter(|m| *m != 0.0),
        };
        let minor = match key {
            Value::Null => None,
            Value::Text(k) if k.is_empty() => None,
            Value::Text(k) => Some(if k.ends_with("minor") { 1.0 } else { 0.0 }),
            _ => return bad_value(),
        };
        for (i, (_, src, k)) in PROFILE.iter().enumerate() {
            let v = match src {
                Src::Mood => dval(Some(&moods), k)?,
                Src::Inst => dval(inst.as_ref(), k)?,
                Src::Extra => dval(extra.as_ref(), k)?,
                Src::Db => match *k {
                    "bpm" => vnum_(bpm)?,
                    "lufs" => vnum_(lufs)?,
                    "minutes" => minutes,
                    _ => minor,
                }.unwrap_or(f64::NAN),
                Src::Nml => match (*k, info, rb_info.get(p)) {
                    ("plays", Some(e), _) => attr_num(e, "PLAYCOUNT")?,
                    ("plays", None, Some((n, _))) => *n,
                    ("plays", None, None) => 0.0,
                    (_, None, Some((_, Value::Text(c)))) => if lower(c).contains("purchased") { 1.0 } else { 0.0 },
                    (_, e, _) => if lower(e.and_then(|e| e.get("COMMENT")).unwrap_or("")).contains("purchased") { 1.0 } else { 0.0 },
                },
            };
            values[i].push(v);
        }
        y.push(col[p]);
        used_paths.push(p);
    }
    let mut used: Vec<i64> = y.clone();
    used.sort();
    used.dedup();

    let mut profile = vec![];
    let mut correlations = vec![];
    for (i, (label, _, _)) in PROFILE.iter().enumerate() {
        let v = &values[i];
        let ok = v.iter().filter(|x| !x.is_nan()).count();
        if ok < 20 {
            continue;
        }
        let plays = label.starts_with("plays");
        let per = used.iter().map(|&c| {
            let sub: Vec<f64> = v.iter().zip(&y).filter(|(_, yc)| **yc == c).map(|(x, _)| *x).collect();
            sub.iter().any(|x| !x.is_nan()).then(|| np::py_round(if plays { nanmedian(&sub) } else { nanmean(&sub) }, 3))
        }).collect();
        profile.push((*label, per));
        if plays || *label == "purchased" {
            continue; // how you use tracks, not how they sound
        }
        if nanstd(v) > 1e-9 {
            let (a, b): (Vec<f64>, Vec<f64>) = v.iter().zip(&y).filter(|(x, _)| !x.is_nan()).map(|(x, c)| (*x, *c as f64)).unzip();
            let rho = spearman(&a, &b);
            if !rho.is_nan() {
                correlations.push((*label, np::py_round(rho, 2)));
            }
        }
    }
    correlations.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));

    // playlists with 3+ coloured tracks
    let n = y.len() as f64;
    let share = |c: i64| y.iter().filter(|&&x| x == c).count() as f64 / n;
    let mut lists: Vec<(String, Vec<i64>)> = vec![];
    for node in doc.iter(doc.root, "NODE") {
        if doc.els[node].get("TYPE") != Some("PLAYLIST") {
            continue;
        }
        let cs: Vec<i64> = doc.iter(node, "PRIMARYKEY").into_iter()
            .filter_map(|pk| colour_of(&key_location(doc.els[pk].get("KEY").unwrap_or("")))).collect();
        if cs.len() < 3 {
            continue;
        }
        let Some(pname) = doc.els[node].get("NAME") else { return bad_value() }; // None: explain_text raises
        lists.push((pname.to_string(), cs));
    }
    lists.extend(rb_lists);
    let mut playlists = vec![];
    for (pname, cs) in lists {
        if cs.len() < 3 {
            continue;
        }
        let cnt = |c: i64| cs.iter().filter(|&&x| x == c).count();
        playlists.push(Playlist {
            name: pname, tracks: cs.len(), average: np::py_round(imean(&cs), 1),
            counts: used.iter().map(|&c| cnt(c) as i64).collect(),
            stands_out: used.iter().filter(|&&c| cnt(c) >= 2 && cnt(c) as f64 / cs.len() as f64 > 2.0 * share(c)).map(|&c| name(c)).collect(),
        });
    }
    playlists.sort_by(|a, b| a.average.total_cmp(&b.average));

    // where in a session each colour gets played: Traktor's History folder
    let mut pos: HashMap<i64, Vec<f64>> = HashMap::new();
    let mut sessions = 0;
    let hist = nml_path.parent().unwrap_or(Path::new("")).join("History");
    let mut files: Vec<String> = vec![];
    if is_nml && hist.is_dir() && let Ok(rd) = std::fs::read_dir(&hist) {
        for e in rd {
            let Ok(e) = e else { return bad_value() };
            let Ok(f) = e.file_name().into_string() else { return bad_value() };
            if f.ends_with(".nml") {
                files.push(f);
            }
        }
    }
    files.sort();
    for f in files {
        let Ok(bytes) = std::fs::read(hist.join(&f)) else { return bad_value() }; // a folder, unreadable: Python raises
        let h = match xml::parse(&bytes) {
            Ok(h) => h,
            Err(XmlError::Parse(_)) => continue,
            Err(XmlError::Unsupported(m)) => return Err(Error::Unsupported(m)),
        };
        let seq = history_colours(&h, &colour_of);
        if seq.len() < 8 {
            continue;
        }
        sessions += 1;
        let last = (seq.len() - 1) as f64;
        for (i, c) in seq.iter().enumerate() {
            pos.entry(*c).or_default().push(i as f64 / last);
        }
    }
    for seq in rb_sets {
        // Rekordbox's History playlists, already in play order
        if seq.len() < 8 {
            continue;
        }
        sessions += 1;
        let last = (seq.len() - 1) as f64;
        for (i, c) in seq.iter().enumerate() {
            pos.entry(*c).or_default().push(i as f64 / last);
        }
    }
    let mut sets = vec![];
    for &c in &used {
        let Some(v) = pos.get(&c).filter(|v| !v.is_empty()) else { continue };
        let mut th = [0usize; 3];
        for x in v {
            th[((x * 3.0) as usize).min(2)] += 1;
        }
        let l = v.len() as f64;
        sets.push((c, v.len(), th.map(|t| np::py_round(t as f64 / l, 2))));
    }

    // artists: are an artist's tracks closer in colour than random tracks?
    let re = Regex::new(r"(?i),|&| feat\.? | ft\.? | x | vs\.? ").map_err(un)?;
    let mut by_artist: Vec<(String, Vec<i64>)> = vec![];
    let mut at: HashMap<String, usize> = HashMap::new();
    for (p, c) in used_paths.iter().zip(&y) {
        let credit = match &rows[*p].0 {
            Value::Null => String::new(),
            Value::Text(s) => s.clone(),
            _ => return bad_value(),
        };
        for a in artists(&re, &credit) {
            let i = *at.entry(a.clone()).or_insert_with(|| {
                by_artist.push((a, vec![]));
                by_artist.len() - 1
            });
            by_artist[i].1.push(*c);
        }
    }
    let multi: Vec<(String, Vec<i64>)> = by_artist.into_iter().filter(|(_, v)| v.len() >= 3).collect();
    let artists = (!multi.is_empty()).then(|| {
        let pool: Vec<i64> = multi.iter().flat_map(|(_, v)| v.iter().copied()).collect();
        let mut rng = ml::folds::Generator::new(0);
        let rand: Vec<f64> = (0..200).map(|_| {
            let mut sh = pool.clone();
            rng.shuffle(&mut sh);
            let mut at = 0;
            spread(multi.iter().map(|(_, v)| {
                let g = &sh[at..at + v.len()];
                at += v.len();
                g
            }))
        }).collect();
        let mut top: Vec<&(String, Vec<i64>)> = multi.iter().collect();
        top.sort_by_key(|(_, v)| std::cmp::Reverse(v.len()));
        Artists {
            n: multi.len(),
            within: np::py_round(spread(multi.iter().map(|(_, v)| v.as_slice())), 2),
            random: np::py_round(library::tempo::pairwise_sum(&rand) / rand.len() as f64, 2),
            top: top.into_iter().take(15).map(|(a, v)| Artist {
                name: a.clone(), tracks: v.len(), average: np::py_round(imean(v), 1), colour: name(np::py_round_int(imean(v))),
            }).collect(),
        }
    });

    Ok(Explained {
        tracks: y.len(), per_colour: used.iter().map(|&c| y.iter().filter(|&&x| x == c).count() as i64).collect(), used,
        profile, correlations, playlists, sessions, sets, artists,
    })
}

fn to_json(d: &Explained) -> Json {
    let names: Vec<&str> = d.used.iter().map(|&c| name(c)).collect();
    let by = |vals: Vec<Json>| Json::Object(names.iter().map(|n| n.to_string()).zip(vals).collect());
    let f = Json::Float;
    obj(vec![
        ("tracks", Json::Int(d.tracks as i64)),
        ("colours", Json::List(names.iter().map(|n| Json::Str(n.to_string())).collect())),
        ("tracks_per_colour", by(d.per_colour.iter().map(|&n| Json::Int(n)).collect())),
        ("profile", Json::Object(d.profile.iter().map(|(l, per)| (l.to_string(), by(per.iter().map(|v| v.map_or(Json::Null, f)).collect()))).collect())),
        ("correlations", Json::Object(d.correlations.iter().map(|(l, r)| (l.to_string(), f(*r))).collect())),
        ("strongest_links", Json::List(d.correlations.iter().take(10).map(|(l, r)| obj(vec![("feature", Json::Str(l.to_string())), ("correlation", f(*r))])).collect())),
        ("playlists", Json::List(d.playlists.iter().map(|p| obj(vec![
            ("playlist", Json::Str(p.name.clone())), ("tracks", Json::Int(p.tracks as i64)), ("average", f(p.average)),
            ("counts", by(p.counts.iter().map(|&n| Json::Int(n)).collect())),
            ("stands_out", Json::List(p.stands_out.iter().map(|n| Json::Str(n.to_string())).collect())),
        ])).collect())),
        ("sets", obj(vec![("sessions", Json::Int(d.sessions)), ("by_colour", Json::Object(d.sets.iter().map(|(c, plays, th)| (name(*c).to_string(), obj(vec![
            ("plays", Json::Int(*plays as i64)), ("first_third", f(th[0])), ("middle_third", f(th[1])), ("last_third", f(th[2])),
        ]))).collect()))])),
        ("artists", d.artists.as_ref().map_or(Json::Null, |a| obj(vec![
            ("artists_with_3_plus", Json::Int(a.n as i64)), ("spread_within_artist", f(a.within)), ("spread_random_groups", f(a.random)),
            ("top", Json::List(a.top.iter().map(|t| obj(vec![
                ("artist", Json::Str(t.name.clone())), ("tracks", Json::Int(t.tracks as i64)), ("average", f(t.average)),
                ("average_colour", Json::Str(t.colour.into())),
            ])).collect())),
        ]))),
        ("notes", Json::List(NOTES.iter().map(|n| Json::Str(n.to_string())).collect())),
    ])
}

/// `s[:n]`
fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// colors.explain_text(d)
fn text(d: &Explained) -> String {
    use library::cues::fixed;
    use store::pyjson::float_repr;
    let names: Vec<&str> = d.used.iter().map(|&c| name(c)).collect();
    let short: Vec<String> = names.iter().map(|n| head(n, 3)).collect();
    let mut out = vec![format!("{} coloured tracks: {}", d.tracks,
        names.iter().zip(&d.per_colour).map(|(n, k)| format!("{n} {k}")).collect::<Vec<_>>().join(", ")), String::new()];
    let fmt = |v: Option<f64>| match v {
        None => "-".to_string(),
        Some(v) => fixed(v, if v.abs() >= 100.0 { 0 } else if v.abs() >= 10.0 { 1 } else { 2 }, false),
    };
    out.push("PROFILE PER COLOUR (corr: + = more toward Magenta)".into());
    out.push(format!("  {:16} {:>5}  {}", "", "corr", short.iter().map(|s| format!("{s:>6}")).collect::<Vec<_>>().join(" ")));
    for (label, per) in &d.profile {
        let c = d.correlations.iter().find(|(l, _)| l == label).map_or(String::new(), |(_, r)| fixed(*r, 2, true));
        out.push(format!("  {label:16} {c:>5}  {}", per.iter().map(|v| format!("{:>6}", fmt(*v))).collect::<Vec<_>>().join(" ")));
    }
    out.extend([String::new(), "STRONGEST LINKS WITH YOUR SCALE".into()]);
    out.extend(d.correlations.iter().take(10).map(|(l, r)| format!("  {l:16} {}", fixed(*r, 2, true))));
    if !d.playlists.is_empty() {
        out.extend([String::new(), "PLAYLISTS (sorted hard → pretty; * = colour stands out in this list)".into()]);
        out.push(format!("  {:30} {:>3} {:>4}  {}", "", "n", "avg", short.iter().map(|s| format!("{s:>4}")).collect::<Vec<_>>().join(" ")));
        for p in &d.playlists {
            let cells: Vec<String> = names.iter().zip(&p.counts)
                .map(|(n, k)| format!("{k:>3}{}", if p.stands_out.contains(n) { "*" } else { " " })).collect();
            out.push(format!("  {:30} {:>3} {:>4}  {}", head(&p.name, 30), p.tracks, float_repr(p.average), cells.join(" ")));
        }
    }
    if !d.sets.is_empty() {
        out.extend([String::new(), format!("WHERE IN A SET ({} sessions from the DJ app's History)", d.sessions)]);
        out.push(format!("  {:8} {:>5}  {:>11} {:>7} {:>10}", "", "plays", "first third", "middle", "last third"));
        let pct = |x: f64| fixed(x * 100.0, 0, false) + "%";
        for (c, plays, th) in &d.sets {
            out.push(format!("  {:8} {plays:>5}  {:>11} {:>7} {:>10}", name(*c), pct(th[0]), pct(th[1]), pct(th[2])));
        }
    }
    if let Some(a) = &d.artists {
        out.extend([String::new(), format!("ARTISTS ({} with 3+ coloured tracks): colours within one artist differ by {} on average, vs {} for random tracks",
            a.n, float_repr(a.within), float_repr(a.random))]);
        out.extend(a.top.iter().map(|t| format!("  {:28} {:>3}  avg {} ({})", head(&t.name, 28), t.tracks, fixed(t.average, 1, false), t.colour)));
    }
    out.push(String::new());
    out.extend(NOTES.iter().map(|n| format!("Note: {n}")));
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_location_and_artists() {
        let k = key_location("Macintosh HD/:Users/:me/:x.mp3");
        assert_eq!(k, [("VOLUME".into(), "Macintosh HD".into()), ("DIR".into(), "/:Users/:me/:".into()), ("FILE".into(), "x.mp3".into())]);
        assert!(key_location("nothing").is_empty());
        let re = Regex::new(r"(?i),|&| feat\.? | ft\.? | x | vs\.? ").unwrap();
        // re.split(..., flags=re.I) then strip / lower: the empty parts dropped
        assert_eq!(artists(&re, "A & B FEAT. C, D X E vs F ft G"), ["a", "b", "c", "d", "e", "f", "g"]);
        assert_eq!(artists(&re, " , Xavier &"), ["xavier"]);
    }

    #[test]
    fn history_plays_in_play_order() {
        // The History file and colours of the pytest test this was ported from (test_colour_explain.py), the same answer
        const HISTORY: &str = r#"<NML VERSION="19"><COLLECTION ENTRIES="4">
<ENTRY TITLE="D"><LOCATION DIR="/:m/:" FILE="d.mp3" VOLUME="HD"></LOCATION></ENTRY>
<ENTRY TITLE="C"><LOCATION DIR="/:m/:" FILE="c.mp3" VOLUME="HD"></LOCATION></ENTRY>
<ENTRY TITLE="B"><LOCATION DIR="/:m/:" FILE="b.mp3" VOLUME="HD"></LOCATION></ENTRY>
<ENTRY TITLE="A"><LOCATION DIR="/:m/:" FILE="a.mp3" VOLUME="HD"></LOCATION></ENTRY>
</COLLECTION><PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="1"><NODE TYPE="PLAYLIST" NAME="HISTORY">
<PLAYLIST ENTRIES="9" TYPE="PROTOCOL">
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:m/:c.mp3"></PRIMARYKEY><EXTENDEDDATA STARTDATE="132778777" STARTTIME="300"></EXTENDEDDATA></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:m/:a.mp3"></PRIMARYKEY><EXTENDEDDATA STARTDATE="132778777" STARTTIME="100"></EXTENDEDDATA></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:m/:d.mp3"></PRIMARYKEY><EXTENDEDDATA STARTDATE="132778777" STARTTIME="150" PLAYEDPUBLIC="0"></EXTENDEDDATA></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:m/:b.mp3"></PRIMARYKEY><EXTENDEDDATA STARTDATE="132778777" STARTTIME="200" PLAYEDPUBLIC="1"></EXTENDEDDATA></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:m/:b.mp3"></PRIMARYKEY><EXTENDEDDATA STARTDATE="132778777" STARTTIME="250"></EXTENDEDDATA></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:m/:z.mp3"></PRIMARYKEY><EXTENDEDDATA STARTDATE="132778778" STARTTIME="10"></EXTENDEDDATA></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:m/:d.mp3"></PRIMARYKEY><EXTENDEDDATA STARTDATE="132778777"></EXTENDEDDATA></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:m/:d.mp3"></PRIMARYKEY><EXTENDEDDATA STARTDATE="x" STARTTIME="5"></EXTENDEDDATA></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="HD/:m/:d.mp3"></PRIMARYKEY><EXTENDEDDATA STARTDATE="132778777" STARTTIME="400"></EXTENDEDDATA></ENTRY>
</PLAYLIST></NODE></SUBNODES></NODE></PLAYLISTS></NML>"#;
        let h = library::xml::parse(HISTORY.as_bytes()).unwrap();
        let colours = [("a.mp3", 1), ("b.mp3", 2), ("c.mp3", 3), ("d.mp3", 4), ("z.mp3", 7)];
        let colour_of = |loc: &[(String, String)]| {
            let f = library::traktor::get(&loc.to_vec(), "FILE").unwrap_or("").to_string();
            colours.iter().find(|(n, _)| *n == f).map(|(_, c)| *c)
        };
        assert_eq!(history_colours(&h, &colour_of), [1, 2, 3, 4, 7]);
    }

    #[test]
    fn nan_reductions() {
        let v = [1.0, f64::NAN, 2.0, 4.0];
        assert_eq!(nanmean(&v), 7.0 / 3.0);
        assert_eq!(nanmedian(&v), 2.0);
        assert_eq!(nanmedian(&[3.0, 1.0, f64::NAN, 2.0, 5.0]), 2.5);
        assert_eq!(spread([[1i64, 3].as_slice(), [5, 5, 5].as_slice()].into_iter()), 0.4);
    }
}

#[cfg(test)]
mod tests_paths {
    /// tests/test_paths.py's windows_playlist_key_is_the_same_track (docs/RUST-tests.md, 15-7e2).
    #[test]
    fn windows_playlist_key_is_the_same_track() {
        let key = "C:/:Users/:me/:Music/:Traktor/:Tracks/:Beatport/:Café - Été & Co.mp3";
        let loc: Vec<(String, String)> = [("DIR", "/:Users/:me/:Music/:Traktor/:Tracks/:Beatport/:"), ("FILE", "Café - Été & Co.mp3"),
                                          ("VOLUME", "C:"), ("VOLUMEID", "f21b7ddb")]
            .iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        assert_eq!(library::traktor::location_paths(&super::key_location(key)), library::traktor::location_paths(&loc));
    }
}
