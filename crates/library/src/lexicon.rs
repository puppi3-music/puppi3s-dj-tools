//! The pure parts of lexicon.py (docs/RUST.md stage 11a): `_paths`, `smartlist`'s rule, `build`'s diff on the
//! tracks Lexicon gave and the view's rows, and `unload`'s restore plan. Values are Lexicon's JSON as Python holds
//! them (str, int, float, None); equality is Python's (5 == 5.0, "" != 0).

use std::collections::{HashMap, HashSet};

use crate::py::strip;
use crate::tempo::{shifted_colour, COLOR_NAMES};
use crate::text::{nfc, with_hype};

pub const FIELDS: [&str; 4] = ["genre", "color", "comment", "energy"];

#[derive(Clone, Debug)]
pub enum Val {
    Nil,
    Int(i64),
    Float(f64),
    Str(String),
}

impl PartialEq for Val {
    fn eq(&self, o: &Val) -> bool {
        match (self, o) {
            (Val::Nil, Val::Nil) => true,
            (Val::Str(a), Val::Str(b)) => a == b,
            (Val::Int(a), Val::Int(b)) => a == b,
            (Val::Int(a), Val::Float(b)) | (Val::Float(b), Val::Int(a)) => (*a as f64) == *b && (*b as i64) == *a,
            (Val::Float(a), Val::Float(b)) => a == b,
            _ => false,
        }
    }
}

impl Val {
    fn truthy(&self) -> bool {
        match self {
            Val::Nil => false,
            Val::Int(i) => *i != 0,
            Val::Float(f) => *f != 0.0,
            Val::Str(s) => !s.is_empty(),
        }
    }
    /// `str(v)`.
    pub fn show(&self) -> String {
        match self {
            Val::Nil => "None".into(),
            Val::Int(i) => i.to_string(),
            Val::Float(f) => store::pyjson::float_repr(*f),
            Val::Str(s) => s.clone(),
        }
    }
    fn as_str(&self) -> Result<Option<&str>, String> {
        match self {
            Val::Nil => Ok(None),
            Val::Str(s) => Ok(Some(s)),
            _ => Err("not a string".into()),
        }
    }
}

/// `_cur`: empty as Lexicon stores it, 0 for energy and "" for text.
pub fn cur(v: &Val, f: &str) -> Val {
    if v.truthy() { v.clone() } else if f == "energy" { Val::Int(0) } else { Val::Str(String::new()) }
}

/// `_show`.
fn show_or_empty(v: &Val) -> String {
    match v {
        Val::Nil => "(empty)".into(),
        Val::Str(s) if s.is_empty() => "(empty)".into(),
        v => v.show(),
    }
}

/// `_paths`: our databases' forms of a path as Lexicon writes it.
pub fn paths(location: Option<&str>) -> Vec<String> {
    let loc = nfc(location.unwrap_or(""));
    let b = loc.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/' {
        return vec![loc.replace('/', "\\")];
    }
    let mut out = vec![loc.clone()];
    if let Some(rest) = loc.strip_prefix("/Volumes/") {
        if let Some(i) = rest.find('/').filter(|i| *i > 0) {
            let tail = &rest[i..]; // `(/.*)$`: no newline, but one at the very end
            let tail = match tail.find('\n') {
                None => Some(tail),
                Some(j) if j == tail.len() - 1 => Some(&tail[..j]),
                _ => None,
            };
            if let Some(t) = tail {
                out.push(t.to_string());
            }
        }
    }
    out
}

/// `_regex_escape`.
pub fn regex_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        if ".*+?^${}()|[]\\/".contains(c) {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

/// The regex of `smartlist`'s one rule (GENRE_SEP "; " stripped is ";", which re.escape leaves alone).
pub fn smartlist_rule(genre: &str) -> String {
    format!("(^|;)\\s*{}\\s*(;|$)", regex_escape(genre))
}

pub struct Track {
    pub id: String,
    pub location: Option<String>,
    pub title: Option<String>,
    pub genre: Val,
    pub color: Val,
    pub comment: Val,
    pub energy: Val,
}

impl Track {
    fn get(&self, f: &str) -> &Val {
        match f {
            "genre" => &self.genre,
            "color" => &self.color,
            "comment" => &self.comment,
            _ => &self.energy,
        }
    }
}

/// A view row: genres_multi = `multi_genre` of it (None when its genre is empty).
pub struct ViewRow {
    pub path: String,
    pub genres_multi: Option<String>,
    pub color_position: Option<f64>,
    pub native_color_position: Option<f64>,
    pub hype: Option<i64>,
}

pub struct Change {
    pub id: String,
    pub title: String,
    pub fields: Vec<(&'static str, Val, Val)>,
}

pub struct Built {
    pub changes: Vec<Change>,
    pub stats: Vec<(&'static str, i64)>,
    pub examples: Vec<String>,
    pub genres: Vec<String>,
}

fn path_name(p: &str) -> String {
    let p = if cfg!(windows) {
        let b = p.as_bytes();
        if b.len() >= 2 && b[1] == b':' { &p[2..] } else { p }
    } else {
        p
    };
    let seps: &[char] = if cfg!(windows) { &['/', '\\'] } else { &['/'] };
    let name = p.trim_end_matches(seps).rsplit(seps).next().unwrap_or("");
    if name == "." { String::new() } else { name.to_string() }
}

fn genre_parts(s: &str) -> impl Iterator<Item = String> + '_ {
    s.split(';').map(|g| strip(g).to_string())
}

/// `build` after its view query: the changes, stats (with examples) and genres used. Err on a value Python would
/// choke on (a colour or genre that isn't text) or a NaN position.
pub fn build(tracks: &[Track], view: &[ViewRow], genre_held: &HashSet<String>, colour_held: &HashSet<String>)
             -> Result<Built, String> {
    let mut by: HashMap<String, &ViewRow> = HashMap::new();
    for r in view {
        by.insert(nfc(&r.path), r);
    }
    let lex: Vec<String> = COLOR_NAMES.iter().map(|c| c.to_lowercase()).collect();
    let names = ["lexicon_tracks", "in_view", "genres_set", "colours_moved", "colours_same", "hype_set", "energy_set",
                 "not_in_view", "genre_held", "colour_held"];
    let mut st: HashMap<&str, i64> = names.iter().map(|n| (*n, 0)).collect();
    let (mut changes, mut genres, mut examples) = (Vec::new(), Vec::<String>::new(), Vec::new());
    let add_genre = |g: String, genres: &mut Vec<String>| if !genres.contains(&g) { genres.push(g) };
    for t in tracks {
        *st.get_mut("lexicon_tracks").unwrap() += 1;
        let Some(r) = paths(t.location.as_deref()).iter().find_map(|p| by.get(p).copied()) else {
            *st.get_mut("not_in_view").unwrap() += 1;
            continue;
        };
        *st.get_mut("in_view").unwrap() += 1;
        let mut want: Vec<(&'static str, Val)> = Vec::new();
        if genre_held.contains(&r.path) {
            *st.get_mut("genre_held").unwrap() += 1;
            let g = if t.genre.truthy() { t.genre.as_str()?.unwrap_or("") } else { "" };
            for p in genre_parts(g).filter(|p| !p.is_empty()) {
                add_genre(p, &mut genres);
            }
        } else if let Some(m) = &r.genres_multi {
            for p in genre_parts(m) {
                add_genre(p, &mut genres);
            }
            want.push(("genre", Val::Str(m.clone())));
        }
        let cur_col = if t.color.truthy() { t.color.as_str()?.unwrap_or("").to_lowercase() } else { String::new() };
        let yours = lex.iter().position(|c| *c == cur_col).map(|i| i as i64 + 1);
        let at = shifted_colour(yours, r.color_position, r.native_color_position)?;
        if colour_held.contains(&r.path) {
            *st.get_mut("colour_held").unwrap() += 1;
        } else if let Some(a) = at {
            want.push(("color", Val::Str(lex[a as usize - 1].clone())));
            *st.get_mut(if Some(a) != yours { "colours_moved" } else { "colours_same" }).unwrap() += 1;
        }
        if let Some(h) = r.hype {
            want.push(("comment", Val::Str(with_hype(t.comment.as_str()?, Some(h)))));
            want.push(("energy", Val::Int(h)));
        }
        let changed: Vec<(&'static str, Val, Val)> = want.into_iter()
            .filter_map(|(f, v)| { let c = cur(t.get(f), f); (v != c).then_some((f, c, v)) }).collect();
        if !changed.is_empty() {
            let title = match &t.title {
                Some(s) if !s.is_empty() => s.clone(),
                _ => path_name(t.location.as_deref().unwrap_or("")),
            };
            let has = |f: &str| changed.iter().any(|c| c.0 == f);
            *st.get_mut("genres_set").unwrap() += has("genre") as i64;
            *st.get_mut("hype_set").unwrap() += has("comment") as i64;
            *st.get_mut("energy_set").unwrap() += has("energy") as i64;
            if examples.len() < 12 && (has("genre") || has("color")) {
                let bits: Vec<String> = changed.iter().filter(|c| c.0 == "genre" || c.0 == "color")
                    .map(|c| format!("{} → {}", show_or_empty(&c.1), c.2.show())).collect();
                examples.push(format!("{title}: {}", bits.join("; ")));
            }
            changes.push(Change { id: t.id.clone(), title, fields: changed });
        }
    }
    // sorted(set, key=str.lower): ties (names differing only in case) have no fixed order in Python; here by name
    genres.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then(a.cmp(b)));
    Ok(Built { changes, stats: names.iter().map(|n| (*n, st[n])).collect(), examples, genres })
}

/// One remembered track of the loaded state: (id, title, [(field, yours, view)]).
pub type Remembered = (String, String, Vec<(String, Val, Val)>);

pub struct Restore {
    pub edits: Vec<(String, Vec<(String, Val)>)>,
    pub restored: i64,
    pub kept_your_changes: i64,
    pub gone_from_lexicon: i64,
    pub kept: Vec<String>,
}

/// `unload`'s plan: for each remembered track still in Lexicon, the fields to put back.
pub fn restore(state: &[Remembered], now: &HashMap<String, Track>) -> Restore {
    let mut r = Restore { edits: Vec::new(), restored: 0, kept_your_changes: 0, gone_from_lexicon: 0, kept: Vec::new() };
    for (tid, title, ch) in state {
        let Some(t) = now.get(tid) else {
            r.gone_from_lexicon += 1;
            continue;
        };
        let mut edits = Vec::new();
        for f in FIELDS {
            let Some((_, yours, view)) = ch.iter().find(|c| c.0 == f) else { continue };
            let c = cur(t.get(f), f);
            if c == *view {
                edits.push((f.to_string(), yours.clone()));
            } else if c != *yours {
                r.kept_your_changes += 1;
                if r.kept.len() < 30 {
                    r.kept.push(format!("{title}: {f} {} (view had {}, normally {})", show_or_empty(&c), view.show(),
                                        show_or_empty(yours)));
                }
            }
        }
        r.restored += edits.len() as i64;
        r.edits.push((tid.clone(), edits));
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_like_python() {
        assert_eq!(paths(Some("/Volumes/Macintosh HD/Users/a.mp3")), ["/Volumes/Macintosh HD/Users/a.mp3", "/Users/a.mp3"]);
        assert_eq!(paths(Some("C:/Users/a.mp3")), ["C:\\Users\\a.mp3"]);
        assert_eq!(paths(Some("/Volumes//x")), ["/Volumes//x"]);
        assert_eq!(paths(Some("/Volumes/D/a\n")), ["/Volumes/D/a\n", "/a"]);
        assert_eq!(paths(Some("/Volumes/D/a\nb")), ["/Volumes/D/a\nb"]);
        assert_eq!(paths(None), [""]);
        assert_eq!(smartlist_rule("Drum & Bass (UK)"), "(^|;)\\s*Drum & Bass \\(UK\\)\\s*(;|$)");
    }

    #[test]
    fn values_compare_like_python() {
        assert_eq!(Val::Int(5), Val::Float(5.0));
        assert_ne!(Val::Str(String::new()), Val::Int(0));
        assert_eq!(cur(&Val::Nil, "energy"), Val::Int(0));
        assert_eq!(cur(&Val::Float(0.0), "genre"), Val::Str(String::new()));
    }

    /// tests/test_tempo_lexicon_rs.py's restore_plan_on_saved_state (docs/RUST-tests.md, 15-7e2).
    #[test]
    fn restore_plan_on_saved_state() {
        let st = |s: &str| Val::Str(s.into());
        let state: Vec<Remembered> = vec![
            ("1".into(), "A".into(), vec![("genre".into(), st("House"), st("Techno")), ("energy".into(), Val::Int(0), Val::Int(7))]),
            ("2".into(), "B".into(), vec![("color".into(), st("red"), st("blue"))]),
            ("3".into(), "C".into(), vec![("energy".into(), Val::Int(5), Val::Int(6))]),
        ];
        let track = |id: &str, genre: Val, color: Val, energy: Val| (id.to_string(), Track {
            id: id.into(), location: None, title: None, genre, color, comment: Val::Nil, energy });
        let now: HashMap<String, Track> = [track("1", st("Techno"), Val::Nil, Val::Float(7.0)),
                                           track("2", Val::Nil, st("green"), Val::Nil),
                                           track("4", Val::Nil, Val::Nil, Val::Nil)].into_iter().collect();
        let r = restore(&state, &now);
        assert_eq!(r.edits, [("1".to_string(), vec![("genre".to_string(), st("House")), ("energy".to_string(), Val::Int(0))]),
                             ("2".to_string(), vec![])]);
        assert_eq!((r.restored, r.kept_your_changes, r.gone_from_lexicon), (2, 1, 1));
        assert_eq!(r.kept, ["B: color green (view had blue, normally red)"]);
    }

    /// tests/test_paths.py's lexicon_locations (docs/RUST-tests.md, 15-7e2): Windows Lexicon (seen 2026-11-02) and
    /// the Mac's boot-drive form.
    #[test]
    fn lexicon_locations() {
        assert_eq!(paths(Some("C:/Users/me/Music/Traktor/Tracks/Café - Été.mp3")),
                   ["C:\\Users\\me\\Music\\Traktor\\Tracks\\Café - Été.mp3"]);
        assert_eq!(paths(Some("/Volumes/Macintosh HD/Users/me/x.mp3")), ["/Volumes/Macintosh HD/Users/me/x.mp3", "/Users/me/x.mp3"]);
    }
}
