//! ml.py's bundles as the commands read and write them (ml.saved, ml.load, ml._dec's plain values, the models in a
//! bundle, ml._enc's tags), the Setup tab's switches (analysis.switch_weight, colors.switch_status) and
//! analysis.track_hash, shared by cues.rs, cuetrain.rs and colors.rs (docs/RUST.md stage 14-3b-2).

use super::*;

pub(super) const MODEL_MODES: [&str; 3] = ["starter", "both", "mine"];
pub(super) const SWITCH_DEFAULT_WEIGHT: f64 = 0.5;
pub(super) const SWITCH_WEIGHTS: [f64; 3] = [0.25, 0.5, 0.75];
pub(super) const SWITCH_MIN_FAIR: usize = 30;
const STARTER_SALT: &str = "puppi3-track-analyzer-starter-1";

/// ml.saved(path): the bundle's .json, else the .joblib of a 1.x model when it is newer than its .json (or alone),
/// else None.
pub(super) fn saved(base: &Path) -> Result<Option<PathBuf>, Error> {
    let (js, old) = (base.with_extension("json"), base.with_extension("joblib"));
    let mt = |p: &Path| std::fs::metadata(p).ok().and_then(|m| m.modified().ok());
    if old.exists() && (!js.exists() || mt(&old) > mt(&js)) {
        return Ok(Some(old));
    }
    Ok(js.exists().then_some(js))
}

/// ml.load(path) of a .joblib: its JSON (ml::joblib, stage 15-2), written beside it as ml.write_json does
/// (atomically; a folder that can't be written to, an installed starter's, just isn't).
fn joblib_json(old: &Path) -> Result<String, Error> {
    let text = match ml::joblib::to_json(&std::fs::read(old)?) {
        Ok(t) => t,
        // ml.Unsupported: Python kept joblib's objects (a model crates/ml doesn't know); or joblib raised
        Err(e) => return Err(Error::Py(joblib_message(old, &e))),
    };
    let js = old.with_extension("json");
    let name = js.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = js.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    if std::fs::write(&tmp, &text).and_then(|_| std::fs::rename(&tmp, &js)).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(text)
}

/// ml.load(ml.saved(path)): the bundle (ml._enc's form), or None when there is none.
pub(super) fn load(base: &Path) -> Result<Option<Json>, Error> {
    let Some(p) = saved(base)? else { return Ok(None) };
    let text = if p.extension().is_some_and(|e| e == "joblib") { joblib_json(&p)? } else { std::fs::read_to_string(&p)? };
    let d = crate::fail::loads(&text)?;
    if jkey(&d, "format") != Some(&Json::Int(1)) {
        return Err(Error::Py(cant_read(&p)));
    }
    match jkey(&d, "bundle") {
        Some(b @ Json::Object(o)) if !o.is_empty() => Ok(Some(b.clone())),
        _ => bad_value(),
    }
}

/// ml.load's ValueError for a bundle whose format this version can't read (named as its .json).
pub(super) fn cant_read(p: &Path) -> String {
    let name = p.with_extension("json").file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    format!("ValueError: {name} is in a format this version can't read; train it again")
}

/// A .joblib ml::joblib can't convert: a model it doesn't know (Python kept joblib's object), or one joblib can't
/// load: ml.load's message, with what the reader found.
fn joblib_message(old: &Path, e: &ml::joblib::Error) -> String {
    let name = old.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let why = match e {
        ml::joblib::Error::Unsupported(m) => format!("a model this version doesn't know: {m}"),
        ml::joblib::Error::Invalid(m) => format!("it can't be read: {m}"),
    };
    format!("ValueError: {name} is in a format this version can't read ({why}); train it again")
}

/// ml._enc of a dict with string keys: an object, or `{"__dict__": [[k, v], ...]}` when a key is one of ml's tags
/// (a genre named `__tuple__`).
pub(super) fn enc_dict(items: Vec<(String, Json)>) -> Json {
    if items.iter().any(|(k, _)| ML_TAGS.contains(&k.as_str())) {
        return obj(vec![("__dict__", Json::List(items.into_iter().map(|(k, v)| Json::List(vec![Json::Str(k), v])).collect()))]);
    }
    Json::Object(items)
}

pub(super) const ML_TAGS: [&str; 5] = ["__ndarray__", "__tuple__", "__dict__", "__np__", "__model__"];

/// ml._dec for plain values: numpy scalars as their value, tuples and 1-d arrays as lists.
pub(super) fn plain(j: &Json) -> Result<Json, Error> {
    Ok(match j {
        Json::List(l) => Json::List(l.iter().map(plain).collect::<Result<_, _>>()?),
        Json::Object(o) if o.len() == 2 && jkey(j, "__np__").is_some() => plain(jkey(j, "value").ok_or(Error::Unsupported("np".into()))?)?,
        Json::Object(o) if o.len() == 1 => match o[0].0.as_str() {
            "__tuple__" => plain(&o[0].1)?,
            "__ndarray__" => match jkey(&o[0].1, "data") {
                Some(d) => plain(d)?,
                None => return bad_value(),
            },
            "__dict__" => {
                // a dict whose keys ml._enc couldn't write as an object's: an object again when they are strings
                let Json::List(pairs) = &o[0].1 else { return bad_value() };
                let mut out: Vec<(String, Json)> = vec![];
                for p in pairs {
                    let Json::List(kv) = p else { return bad_value() };
                    let [k, v] = kv.as_slice() else { return bad_value() };
                    let Json::Str(k) = plain(k)? else { return bad_value() }; // other keys: Python's dict only
                    let v = plain(v)?;
                    match out.iter_mut().find(|(x, _)| *x == k) {
                        Some(slot) => slot.1 = v,
                        None => out.push((k, v)),
                    }
                }
                Json::Object(out)
            }
            "__model__" => return bad_value(),
            _ => Json::Object(vec![(o[0].0.clone(), plain(&o[0].1)?)]),
        },
        Json::Object(o) => Json::Object(o.iter().map(|(k, v)| Ok((k.clone(), plain(v)?))).collect::<Result<_, Error>>()?),
        x => x.clone(),
    })
}

/// A model of the bundle (`__model__`), with the classes of its last step.
pub(super) fn model_of(b: &Json, k: &str) -> Result<Option<(ml::Model, Vec<Json>)>, Error> {
    let Some(m) = jkey(b, k) else { return Ok(None) };
    if *m == Json::Null {
        return Ok(None);
    }
    let spec = jkey(m, "__model__").ok_or(Error::Unsupported("model".into()))?;
    let last = match jkey(spec, "type") {
        Some(Json::Str(t)) if t == "pipeline" => match jkey(spec, "steps") {
            Some(Json::List(v)) if !v.is_empty() => &v[v.len() - 1],
            _ => return bad_value(),
        },
        _ => spec,
    };
    let classes = match jkey(last, "classes") {
        Some(c) => match plain(c)? {
            Json::List(l) => l,
            _ => return bad_value(),
        },
        None => vec![],
    };
    Ok(Some((ml::Model::from_json(&pyjson::dumps(spec)).map_err(Error::Unsupported)?, classes)))
}

pub(super) fn truthy_key(b: &Json, k: &str) -> bool {
    jkey(b, k).is_some_and(Json::truthy)
}

pub(super) fn setting(k: &str) -> Result<Option<Json>, Error> {
    store::settings::get(&tk::settings(), k).map_err(|e| Error::Unsupported(format!("{e:?}")))
}

/// analysis.switch_weight(own)
pub(super) fn switch_weight(own: &Json) -> Result<f64, Error> {
    let sw = jkey(own, "switch").map(plain).transpose()?;
    match sw.as_ref().and_then(|s| jkey(s, "both_weight")) {
        None | Some(Json::Null) => Ok(SWITCH_DEFAULT_WEIGHT),
        Some(v) => jnum(v).map_or_else(bad_value, Ok),
    }
}

/// colors.switch_status(own, starter, setting, mode)
pub(super) fn switch_status(own: Option<&Json>, starter: Option<&Json>, key: &str, mode: &str) -> Result<Json, Error> {
    let mut sw = match own.and_then(|o| jkey(o, "switch")).map(plain).transpose()? {
        Some(Json::Object(o)) => o,
        None | Some(Json::Null) => vec![],
        _ => return bad_value(),
    };
    sw.retain(|(k, _)| k != "starter_position");
    let get = |k: &str| sw.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    let chosen = setting(key)?.filter(Json::truthy).unwrap_or(Json::Str("auto".into()));
    let stale = !sw.is_empty() && starter.is_some()
        && get("starter_trained_at").unwrap_or(Json::Null) != starter.and_then(|s| jkey(s, "trained_at")).map(plain).transpose()?.unwrap_or(Json::Null);
    Ok(Json::Object(vec![
        ("trained".into(), Json::Bool(own.is_some())),
        ("starter".into(), Json::Bool(starter.is_some())),
        ("mode".into(), Json::Str(mode.into())),
        ("chosen".into(), chosen),
        ("auto".into(), if own.is_some() { get("auto").unwrap_or(Json::Null) } else { Json::Null }),
        ("measured".into(), if sw.is_empty() { Json::Null } else { Json::Object(sw.clone()) }),
        ("both_weight".into(), match own { Some(o) => Json::Float(switch_weight(o)?), None => Json::Null }),
        ("stale".into(), Json::Bool(stale)),
    ]))
}

pub(super) fn obj(v: Vec<(&str, Json)>) -> Json {
    Json::Object(v.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

/// ml._enc(np.asarray(v)) of int64 values
pub(super) fn int_array(v: &[i64]) -> Json {
    obj(vec![("__ndarray__", obj(vec![
        ("dtype", Json::Str("<i8".into())),
        ("shape", Json::List(vec![Json::Int(v.len() as i64)])),
        ("data", Json::List(v.iter().map(|&x| Json::Int(x)).collect())),
    ]))])
}

// ---- track_hash ------------------------------------------------------------------------------------------------------

/// hashlib.sha256(data).hexdigest()
pub(super) fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98,
        0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
        0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8,
        0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
        0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819,
        0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
        0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut m = data.to_vec();
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0);
    }
    m.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for chunk in m.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for (a, b) in h.iter_mut().zip(v) {
            *a = a.wrapping_add(b);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

/// analysis._norm_ident: accents dropped, "(Original Mix)" and the like dropped, words joined by single spaces.
pub(super) fn norm_ident(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let t: String = text.nfkd().filter(|c| unicode_normalization::char::canonical_combining_class(*c) == 0).collect();
    let c: Vec<char> = t.to_lowercase().chars().collect();
    let at = |i: usize, w: &str| -> bool { w.chars().enumerate().all(|(k, x)| c.get(i + k) == Some(&x)) };
    let word = |i: usize| c.get(i).is_some_and(|x| library::py::is_word(*x));
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        // \((original|extended)( mix)?\)
        let mut hit = None;
        if c[i] == '(' {
            for w in ["original", "extended"] {
                if at(i + 1, w) {
                    let j = i + 1 + w.len();
                    if at(j, " mix)") {
                        hit = Some(j + 5);
                    } else if at(j, ")") {
                        hit = Some(j + 1);
                    }
                }
            }
        }
        // \b(original|extended) mix\b
        if hit.is_none() && (i == 0 || !word(i - 1)) {
            for w in ["original mix", "extended mix"] {
                let j = i + w.chars().count();
                if at(i, w) && !word(j) {
                    hit = Some(j);
                }
            }
        }
        match hit {
            Some(j) => {
                out.push(' ');
                i = j;
            }
            None => {
                out.push(c[i]);
                i += 1;
            }
        }
    }
    let spaced: String = out.chars().map(|x| if library::py::is_word(x) { x } else { ' ' }).collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Path(p).stem as Python spells it
pub(super) fn py_stem(p: &str) -> &str {
    let name = library::write::path_name(p);
    match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => &name[..i],
        _ => name,
    }
}

/// analysis.track_hash(p)
pub(super) fn track_hash(p: &str) -> String {
    let fs = crate::py_path(p);
    let tags = if Path::new(&fs).exists() { library::collection::read_tags(&fs) } else { vec![] };
    let tag = |k: &str| tags.iter().find(|(n, _)| *n == k).and_then(|(_, v)| match v {
        Json::Str(s) if !s.is_empty() => Some(s.clone()),
        _ => None,
    });
    hash_of(tag("artist"), tag("title"), p)
}

/// track_hash from the tags read: the release (artist and title, normalised), else the file's name.
fn hash_of(artist: Option<String>, title: Option<String>, p: &str) -> String {
    let ident = match (artist, title) {
        (Some(a), Some(t)) => format!("{}|{}", norm_ident(&a), norm_ident(&t)),
        _ => format!("file|{}", norm_ident(py_stem(p))),
    };
    sha256_hex(format!("{STARTER_SALT}|{ident}").as_bytes())[..16].to_string()
}

/// analysis.switch_mode(key, own, starter_ok): the starter until you've trained; then your choice (`chosen`, the
/// setting), else the lowest error measured at training; yours alone when there's no starter to use.
pub(super) fn switch_mode(own: Option<&Json>, starter_ok: bool, chosen: impl FnOnce() -> Result<Option<Json>, Error>)
                          -> Result<String, Error> {
    let Some(own) = own else { return Ok("starter".into()) };
    if truthy_key(own, "starter") {
        return Ok("starter".into());
    }
    if !starter_ok {
        return Ok("mine".into());
    }
    if let Some(Json::Str(c)) = chosen()?
        && MODEL_MODES.contains(&c.as_str())
    {
        return Ok(c);
    }
    match jkey(own, "switch").map(plain).transpose()?.and_then(|s| jkey(&s, "auto").cloned()) {
        Some(Json::Str(s)) if !s.is_empty() => Ok(s),
        Some(x) if x.truthy() => bad_value(),
        _ => Ok("mine".into()),
    }
}

/// np.float16(x) as a float (numpy's double-to-half: one rounding, ties to even).
pub(super) fn f16(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    let e = ((x.to_bits() >> 52) & 0x7ff) as i32 - 1023;
    if x.abs() >= 65520.0 {
        return f64::INFINITY.copysign(x);
    }
    let step = 2f64.powi(e.max(-14) - 10);
    (x / step).round_ties_even() * step
}

/// ml._enc of a float16 array
pub(super) fn f16_array(v: &[f64]) -> Json {
    obj(vec![("__ndarray__", obj(vec![
        ("dtype", Json::Str("<f2".into())),
        ("shape", Json::List(vec![Json::Int(v.len() as i64)])),
        ("data", Json::List(v.iter().map(|&x| Json::Float(f16(x))).collect())),
    ]))])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn j(t: &str) -> Json {
        store::pyjson::loads(t).unwrap()
    }

    fn mode(own: Option<&Json>, starter_ok: bool, chosen: Option<&str>) -> String {
        switch_mode(own, starter_ok, || Ok(chosen.map(|c| Json::Str(c.into())))).unwrap()
    }

    /// test_model_switches.py's starter_until_trained_then_measured_auto_then_your_choice (the choice as the setting
    /// holds it; a starter that's gone as starter_ok false).
    #[test]
    fn starter_until_trained_then_measured_auto_then_your_choice() {
        assert_eq!(mode(None, true, None), "starter");
        assert_eq!(mode(None, true, Some("mine")), "starter"); // a choice can't apply before you've trained
        let old = j(r#"{"trained_at": "t"}"#); // trained before the switch measured anything: as before
        assert_eq!(mode(Some(&old), true, None), "mine");
        let own = j(r#"{"trained_at": "t2", "switch": {"auto": "both", "both_weight": 0.25}}"#);
        assert_eq!(mode(Some(&own), true, None), "both");
        assert_eq!(switch_weight(&own).unwrap(), 0.25);
        assert_eq!(switch_weight(&old).unwrap(), SWITCH_DEFAULT_WEIGHT);
        assert_eq!(mode(Some(&own), true, Some("starter")), "starter");
        assert_eq!(mode(Some(&own), true, Some("half")), "both"); // not a choice
        // no starter in this copy: yours, whatever was chosen
        assert_eq!(mode(Some(&own), false, Some("starter")), "mine");
        assert_eq!(mode(Some(&j(r#"{"starter": true}"#)), true, Some("mine")), "starter");
    }

    /// tests/test_ml.py's newer_joblib_is_exported_again and trained_in_rust_saved_as_json_old_joblib_still_loads
    /// (the loading half; the retrain that removes the .joblib: tests/mygenres.rs): a 1.x model's .joblib is read
    /// and its JSON written beside it; the .json is read from then on, until the .joblib is newer again.
    #[test]
    fn joblib_until_its_json_is_newer() {
        let dir = std::env::temp_dir().join(format!("bundle-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (base, old) = (dir.join("my_colors.json"), dir.join("my_colors.joblib"));
        assert_eq!(saved(&base).unwrap(), None);
        assert_eq!(load(&base).unwrap(), None);
        std::fs::write(&old, include_bytes!("../../ml/tests/data/bundle-zlib.joblib")).unwrap();
        let want = jkey(&j(include_str!("../../ml/tests/data/bundle.json")), "bundle").unwrap().clone();
        assert_eq!(saved(&base).unwrap(), Some(old.clone()));
        assert_eq!(load(&base).unwrap(), Some(want.clone()));
        assert_eq!(saved(&base).unwrap(), Some(base.clone())); // exported to JSON beside it on first use
        std::fs::write(&base, r#"{"format": 1, "bundle": {"gap": 0.5}}"#).unwrap();
        assert_eq!(load(&base).unwrap(), Some(j(r#"{"gap": 0.5}"#)));
        // a newer .joblib (1.x still running beside this version) is exported again
        let later = std::fs::metadata(&base).unwrap().modified().unwrap() + std::time::Duration::from_secs(1);
        std::fs::File::options().write(true).open(&old).unwrap().set_modified(later).unwrap();
        assert_eq!(load(&base).unwrap(), Some(want));
        std::fs::write(&old, b"BZh91AY").unwrap();
        // newer than the JSON just exported: Windows' file times tick every ~15 ms, so a write right after can tie
        let later = std::fs::metadata(&base).unwrap().modified().unwrap() + std::time::Duration::from_secs(1);
        std::fs::File::options().write(true).open(&old).unwrap().set_modified(later).unwrap();
        let e = format!("{:?}", load(&base).unwrap_err());
        assert!(e.contains("my_colors.joblib is in a format this version can't read (it can't be read"), "{e}");
        std::fs::remove_file(&old).unwrap();
        std::fs::write(&base, r#"{"format": 2, "bundle": {"gap": 0.5}}"#).unwrap();
        assert!(format!("{:?}", load(&base).unwrap_err()).contains("my_colors.json is in a format this version can't read; train it again"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// test_model_switches.py's track_hash_same_release_same_hash: the tags as read.
    #[test]
    fn track_hash_same_release_same_hash() {
        let s = |x: &str| Some(x.to_string());
        let a = hash_of(s("Beyoncé"), s("Halo (Original Mix)"), "/m/a.mp3");
        let b = hash_of(s("BEYONCE"), s("Halo"), "/m/b.flac");
        let c = hash_of(s("Beyonce"), s("Halo (Dub)"), "/m/c.mp3");
        assert!(a == b && b != c);
        assert!(a.len() == 16 && !a.contains("halo"));
        // no tags: by the file's name, wherever it is
        assert_eq!(hash_of(None, None, "/m/d.mp3"), hash_of(None, s("Halo"), "/m/elsewhere/d.mp3"));
        // a file that isn't there has no tags
        assert_eq!(track_hash("/nowhere/d.mp3"), hash_of(None, None, "/m/d.mp3"));
    }
}
