//! model_files.py's pure parts (docs/RUST.md stage 13-7): the model tables, which files `download` has to fetch,
//! and `_fetch`'s curl commands. The download itself (curl subprocesses, urllib) stays Python.

use std::path::Path;

pub const MODEL_BASE: &str = "https://essentia.upf.edu/models";
pub const MOODS: [&str; 5] = ["aggressive", "happy", "party", "relaxed", "sad"];
pub const INSTRUMENT_MODEL: &str = "mtg_jamendo_instrument-discogs-effnet-1";
pub const VOICE_MODEL: &str = "voice_instrumental-discogs-effnet-1";
pub const EXTRA_HEADS: [&str; 2] = ["approachability", "engagement"];

pub type Table = Vec<(String, String)>;

/// MODEL_FILES, MAEST_FILES, MOOD_FILES, INSTRUMENT_FILES, EXTRA_HEAD_FILES in Python's dict order.
pub fn tables() -> [Table; 5] {
    let b = MODEL_BASE;
    let e = |n: &str, u: String| (n.to_string(), u);
    let model = vec![
        e("discogs-effnet-bs64-1.pb", format!("{b}/feature-extractors/discogs-effnet/discogs-effnet-bs64-1.pb")),
        e("genre_discogs400-discogs-effnet-1.pb", format!("{b}/classification-heads/genre_discogs400/genre_discogs400-discogs-effnet-1.pb")),
        e("genre_discogs400-discogs-effnet-1.json", format!("{b}/classification-heads/genre_discogs400/genre_discogs400-discogs-effnet-1.json")),
    ];
    let maest = vec![
        e("discogs-maest-30s-pw-519l-2.pb", format!("{b}/feature-extractors/maest/discogs-maest-30s-pw-519l-2.pb")),
        e("discogs-maest-30s-pw-519l-2.json", format!("{b}/feature-extractors/maest/discogs-maest-30s-pw-519l-2.json")),
    ];
    let mut mood = vec![];
    for m in MOODS {
        for ext in ["pb", "json"] {
            mood.push((format!("mood_{m}-discogs-effnet-1.{ext}"),
                       format!("{b}/classification-heads/mood_{m}/mood_{m}-discogs-effnet-1.{ext}")));
        }
    }
    let mut inst = vec![];
    for (head, name) in [("mtg_jamendo_instrument", INSTRUMENT_MODEL), ("voice_instrumental", VOICE_MODEL)] {
        for ext in ["pb", "json"] {
            inst.push((format!("{name}.{ext}"), format!("{b}/classification-heads/{head}/{name}.{ext}")));
        }
    }
    let mut extra = vec![];
    for h in EXTRA_HEADS {
        for ext in ["pb", "json"] {
            extra.push((format!("{h}_regression-discogs-effnet-1.{ext}"),
                        format!("{b}/classification-heads/{h}/{h}_regression-discogs-effnet-1.{ext}")));
        }
    }
    [model, maest, mood, inst, extra]
}

/// `dest.exists() and dest.stat().st_size > 0` (both follow links).
fn have(p: &Path) -> bool {
    std::fs::metadata(p).map(|m| m.len() > 0).unwrap_or(false)
}

/// What `download(folder, maest)` does per file, in its order: ("ok" | "get" | "opt", name, url). "ok" only for the
/// required ones (an optional file already there is silent); "opt" is an optional one to fetch.
pub fn plan(folder: &Path, maest: bool) -> Vec<(&'static str, String, String)> {
    let [model, maest_t, mood, inst, extra] = tables();
    let mut out = vec![];
    let mut req = model;
    if maest {
        req.extend(maest_t);
    }
    for (n, u) in req {
        out.push((if have(&folder.join(&n)) { "ok" } else { "get" }, n, u));
    }
    // {**MOOD_FILES, **INSTRUMENT_FILES, **EXTRA_HEAD_FILES}: later keys win, first position kept
    let mut opt: Table = vec![];
    for (n, u) in mood.into_iter().chain(inst).chain(extra) {
        match opt.iter_mut().find(|(k, _)| *k == n) {
            Some(x) => x.1 = u,
            None => opt.push((n, u)),
        }
    }
    for (n, u) in opt {
        if !have(&folder.join(&n)) {
            out.push(("opt", n, u));
        }
    }
    out
}

/// `_fetch`'s curl attempts: the normal one, then IPv4 only.
pub fn curl_attempts(curl: &str, tmp: &str, url: &str) -> Vec<Vec<String>> {
    let base: Vec<String> = [curl, "-fL", "--retry", "3", "--retry-delay", "3", "--connect-timeout", "20", "-C", "-",
                             "-o", tmp, url].iter().map(|s| s.to_string()).collect();
    let mut v4 = vec![base[0].clone(), "-4".to_string()];
    v4.extend(base[1..].iter().cloned());
    vec![base, v4]
}
