//! mygenres.py's pure parts (docs/RUST.md stage 13-6): `traktor_sets`' examples from the ticked playlists or genres,
//! and `_tempo_view_loaded`. Training, the refresh and the Setup tab's lists stay in Python (they call code already
//! in Rust or the models).

use crate::traktor::{Error, Result};
use store::pyjson::{self, Json};

pub type Sets = Vec<(String, Vec<String>)>;

/// The playlists branch. have: library.playlists' (path, name, files) in order.
pub fn playlist_sets(have: &[(String, String, Vec<String>)], ticked: &[String], app_name: &str) -> Result<Sets> {
    let find = |p: &str| have.iter().rev().find(|h| h.0 == p); // the dict keeps the last of a path
    let missing: Vec<&str> = ticked.iter().filter(|p| find(p).is_none()).map(String::as_str).collect();
    if !missing.is_empty() {
        return Err(Error::Py(format!("SystemExit: {app_name} has no playlist {} (with tracks) any more.", missing.join(", "))));
    }
    let mut sets: Sets = vec![];
    for p in ticked {
        let h = find(p).unwrap();
        match sets.iter_mut().find(|s| s.0 == h.1) {
            Some(s) => s.1.extend(h.2.iter().cloned()),
            None => sets.push((h.1.clone(), h.2.clone())),
        }
    }
    let mut seen: std::collections::HashMap<String, usize> = Default::default();
    for s in &mut sets {
        let mut once = std::collections::HashSet::new();
        s.1.retain(|f| once.insert(f.clone()));
        for f in &s.1 {
            *seen.entry(f.clone()).or_default() += 1;
        }
    }
    for s in &mut sets {
        s.1.retain(|f| seen[f] == 1);
    }
    Ok(sets)
}

/// The genres branch (after the tempo view check). field: library.genre_field's "genres" in order.
pub fn genre_sets(field: &[(String, Vec<String>)], genres: &[String], app_name: &str) -> Result<Sets> {
    let find = |g: &str| field.iter().rev().find(|x| x.0 == g);
    let missing: Vec<&str> = genres.iter().filter(|g| find(g).is_none()).map(String::as_str).collect();
    if !missing.is_empty() {
        return Err(Error::Py(format!("SystemExit: No tracks with the genre {} in {app_name}'s collection.", missing.join(", "))));
    }
    let mut out: Sets = vec![];
    for g in genres {
        let v = find(g).unwrap().1.clone();
        match out.iter_mut().find(|x| &x.0 == g) {
            Some(x) => x.1 = v,
            None => out.push((g.clone(), v)),
        }
    }
    Ok(out)
}

/// `_tempo_view_loaded()`: state = HOME / traktor.TEMPO_STATE. Not an object: not loaded (fixed: AttributeError).
pub fn tempo_view_loaded(state: &str, app: &str) -> bool {
    let Ok(b) = std::fs::read(state) else { return false };
    let Ok(t) = String::from_utf8(b) else { return false };
    let Ok(Json::Object(st)) = pyjson::loads(&t) else { return false };
    let get = |k: &str| st.iter().rev().find(|x| x.0 == k).map(|x| &x.1);
    get("collection").is_some_and(Json::truthy)
        && match get("app") {
            None => app == "traktor",
            Some(Json::Str(a)) => a == app,
            Some(_) => false,
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// test_edits_rust.py's tempo_state_not_an_object: a tempo state file that isn't a JSON object raised
    /// AttributeError on the Setup tab.
    #[test]
    fn tempo_state_not_an_object() {
        let f = std::env::temp_dir().join(format!("tempo-state-{}.json", std::process::id()));
        let p = f.to_str().unwrap();
        for content in ["[]", "null", "\"x\"", "3"] {
            std::fs::write(&f, content).unwrap();
            assert!(!tempo_view_loaded(p, "traktor"), "{content}");
        }
        std::fs::write(&f, r#"{"collection": "/c.nml"}"#).unwrap();
        assert!(tempo_view_loaded(p, "traktor") && !tempo_view_loaded(p, "rekordbox"));
        std::fs::remove_file(&f).unwrap();
    }
}
