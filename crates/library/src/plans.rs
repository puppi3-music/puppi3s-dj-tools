//! The pure parts of the sync (docs/RUST.md stage 10c): trackfiles.py's `plan` and `stats`, and sync.py's
//! `_sorted_out` (on the folders Python found), `_listed` and `text`. Paths and names follow Python's string rules:
//! `unicodedata.normalize("NFC")`, `str.casefold`, `os.path.basename` and `Path.is_relative_to` of this system, `sorted`
//! (code point order, which is UTF-8's byte order).

use std::collections::{HashMap, HashSet};

use crate::pytables::CASEFOLD;
use crate::text::nfc;

pub const SIZE_SLACK: i64 = 1024; // bytes: Traktor stores the size in kB

/// `str.casefold()`.
pub fn casefold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match CASEFOLD.binary_search_by_key(&(c as u32), |e| e.0) {
            Ok(i) => out.push_str(CASEFOLD[i].1),
            Err(_) => out.push(c),
        }
    }
    out
}

/// `os.path.basename` on this system.
pub fn basename(p: &str) -> &str {
    crate::pathpy::basename(p, cfg!(windows))
}

/// One planned sync: moves as (index into missing, index into tracks), adds as indexes into tracks (by path),
/// ambiguous names sorted and once each.
#[derive(Debug, PartialEq)]
pub struct Plan {
    pub moves: Vec<(usize, usize)>,
    pub adds: Vec<usize>,
    pub ambiguous: Vec<String>,
}

/// trackfiles.plan. present: NFC paths the DJ app lists. missing: (file name, size or None). tracks: (path, size).
pub fn plan(present: &HashSet<String>, missing: &[(String, Option<i64>)], tracks: &[(String, Option<i64>)]) -> Plan {
    let free: Vec<usize> = (0..tracks.len()).filter(|&i| !present.contains(&tracks[i].0)).collect();
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    for &i in &free {
        by_name.entry(casefold(&nfc(basename(&tracks[i].0)))).or_default().push(i);
    }
    let (mut moves, mut used, mut ambiguous) = (vec![], HashSet::new(), vec![]);
    for (m, (name, size)) in missing.iter().enumerate() {
        let cands: Vec<usize> = by_name.get(&casefold(&nfc(name))).map(|v| v.as_slice()).unwrap_or(&[]).iter().copied()
            .filter(|&i| !used.contains(&tracks[i].0)
                    && match (size, tracks[i].1) {
                        (Some(s), Some(t)) => (t - s).abs() <= SIZE_SLACK,
                        _ => true,
                    })
            .collect();
        if cands.len() == 1 {
            moves.push((m, cands[0]));
            used.insert(tracks[cands[0]].0.clone());
        } else if cands.len() > 1 {
            ambiguous.push(name.clone());
        }
    }
    let mut adds: Vec<usize> = free.into_iter().filter(|&i| !used.contains(&tracks[i].0)).collect();
    adds.sort_by(|&a, &b| tracks[a].0.cmp(&tracks[b].0)); // stable, as sorted()
    ambiguous.sort();
    ambiguous.dedup();
    Plan { moves, adds, ambiguous }
}

/// trackfiles.stats' examples: the first 10 moves ("old → new", old as the app names it) and the first 10 adds.
pub fn examples(moves: &[(String, String)], adds: &[String]) -> Vec<String> {
    moves.iter().take(10).map(|(o, n)| format!("{o} → {n}"))
        .chain(adds.iter().take(10).map(|a| format!("+ {a}"))).collect()
}

/// `Path(p).is_relative_to(d)` on this system (Python 3.11).
pub fn is_relative_to(p: &str, d: &str) -> bool {
    crate::pathpy::is_relative_to(p, d, cfg!(windows))
}

/// sync._sorted_out on the folders Python found: (tracks, samples, recordings left out), sorted.
pub fn sorted_out(paths: &[String], rec: &[String], loops: &[String], sampler: &str) -> (Vec<String>, Vec<String>, usize) {
    let loops: Vec<&String> = loops.iter().filter(|d| !rec.contains(d)).collect();
    let mut all: Vec<&String> = paths.iter().collect();
    all.sort();
    let (mut tracks, mut samples, mut n_rec) = (vec![], vec![], 0);
    for p in all {
        if p.contains("/TraktorContent/") {
            continue;
        }
        if is_relative_to(p, sampler) || loops.iter().any(|d| is_relative_to(p, d)) {
            samples.push(p.clone());
        } else if rec.iter().any(|d| is_relative_to(p, d)) {
            n_rec += 1;
        } else {
            tracks.push(p.clone());
        }
    }
    (tracks, samples, n_rec)
}

/// sync._listed's `changes`.
pub fn listed(folder: &str, playlists: &[(String, i64)]) -> Vec<String> {
    playlists.iter().map(|(n, k)| format!("{folder} / {n}: {k} tracks")).collect()
}

/// One step for sync.text: (name, why it was skipped, changed).
pub type Step = (String, Option<String>, bool);

/// sync.text's steps from the run's {step: result}: "skipped" as a reason (a string) skips the step; the cues and
/// grids steps list the tracks they left alone under "skipped", which is no reason (the text read "cues: skipped
/// ([])" once).
pub fn steps_of(out: &[(String, store::pyjson::Json)]) -> Vec<Step> {
    use store::pyjson::Json;
    let field = |r: &Json, k: &str| match r {
        Json::Object(o) => o.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()),
        _ => None,
    };
    out.iter().map(|(s, r)| {
        let skipped = match field(r, "skipped") { Some(Json::Str(m)) => Some(m), _ => None };
        (s.clone(), skipped, field(r, "changed").is_some_and(|v| v.truthy()))
    }).collect()
}

/// sync.text.
pub fn text(app: &str, from: Option<&str>, dry_run: bool, steps: &[Step], undo: Option<&str>) -> String {
    let mut lines = vec![format!("{}{}:", match from {
        Some(f) => format!("Copy from {f} to {app}"),
        None => format!("Sync to {app}"),
    }, if dry_run { " (preview, nothing written)" } else { "" })];
    for (s, skipped, changed) in steps {
        lines.push(format!("  {s}: {}", match skipped {
            Some(why) => format!("skipped ({why})"),
            None => (if *changed { "changes" } else { "nothing to change" }).to_string(),
        }));
    }
    if let Some(u) = undo {
        lines.push(format!("Undo all of it: {u}"));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// tests/test_sync.py: a step that ran tells from a skipped one.
    #[test]
    fn text_tells_a_step_that_ran_from_a_skipped_one() {
        use store::pyjson::Json;
        let o = |v: Vec<(&str, Json)>| Json::Object(v.into_iter().map(|(k, x)| (k.to_string(), x)).collect());
        let out = vec![
            ("cues".to_string(), o(vec![("changed", Json::Bool(true)), ("skipped", Json::List(vec![]))])),
            ("grids".to_string(), o(vec![("changed", Json::Bool(false)),
                                         ("skipped", Json::List(vec![Json::Str("a.mp3: grid changed".into())]))])),
            ("hype".to_string(), o(vec![("skipped", Json::Str("Nothing to do".into()))])),
        ];
        let t = text("Traktor", None, false, &steps_of(&out), None);
        assert_eq!(t.lines().skip(1).collect::<Vec<_>>(),
                   ["  cues: changes", "  grids: nothing to change", "  hype: skipped (Nothing to do)"]);
    }

    #[test]
    fn casefold_is_pythons() {
        assert_eq!(casefold("Straße ΣΑΣ İ"), "strasse σασ i\u{307}");
    }

    #[test]
    fn posix_parts() {
        assert!(is_relative_to("/a/b/c", "/a/b"));
        assert!(is_relative_to("/a//b/./c", "/a/b/"));
        assert!(!is_relative_to("/a/bc", "/a/b"));
        assert!(!is_relative_to("//a/b", "/a"));
        assert!(is_relative_to("///a/b", "/a"));
        assert!(is_relative_to("a/b", ""));
        assert!(!is_relative_to("/a", ""));
    }
}
