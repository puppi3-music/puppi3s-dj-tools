//! Your own genres: training with "everything else" from the scanned collection, the genre switch (starter by
//! default; both and mine greyed out until there are enough examples), and what it changes and leaves alone
//! (tests/test_mygenres.py ported, docs/RUST-tests.md).
//!
//! The "sound" of each track is a made-up embedding put straight into the analysis cache (as a scan would), in three
//! clear groups: two trained genres and the rest of a house collection. Training reads the cache, so no audio is
//! decoded. Python's traktor.known_genres() and analysis.use_my_genres() follow my_genres_in_use(), which the Setup
//! status shows as `in_use`.

mod common;
use common::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const DIM: usize = 16;

/// The made-up sounds: a centre per kind, each track near its centre.
struct Sounds {
    rng: Rng,
    centres: HashMap<&'static str, Vec<f64>>,
}

impl Sounds {
    fn new() -> Sounds {
        let mut rng = Rng::new(1);
        let mut centres = HashMap::new();
        for k in ["Hyperpop", "Pop", "House"] {
            centres.insert(k, (0..DIM).map(|_| rng.normal(0.0, 1.0) * 3.0).collect());
        }
        Sounds { rng, centres }
    }

    fn sound(&mut self, kind: &str) -> Vec<f32> {
        let c = self.centres[kind].clone();
        c.iter().map(|m| (m + self.rng.normal(0.0, 0.3)) as f32).collect()
    }
}

/// A file (any bytes: the cache is keyed by path, size and time) with its sound in the cache.
fn add_file(lib: &Lib, path: &Path, emb: &[f32]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, path.file_name().unwrap().as_encoded_bytes()).unwrap();
    cache_put(&lib.data, path, emb);
}

/// conftest's setup: a training folder (Hyperpop, Pop) and a scanned collection of 40 house tracks plus copies of 3
/// Hyperpop examples. The training folder.
fn setup(lib: &Lib, n_hyper: usize, n_pop: usize) -> PathBuf {
    let mut s = Sounds::new();
    let folder = lib.tmp.0.join("genres");
    let mut copies = vec![];
    for (g, n) in [("Hyperpop", n_hyper), ("Pop", n_pop)] {
        for i in 0..n {
            let emb = s.sound(g);
            add_file(lib, &folder.join(g).join(format!("{g} {i}.mp3")), &emb);
            if g == "Hyperpop" && i < 3 {
                copies.push(emb);
            }
        }
    }
    let coll = lib.tmp.0.join("coll");
    let mut rows: Vec<(PathBuf, Vec<f32>, &str)> = (0..40).map(|i| (coll.join(format!("House {i}.mp3")), s.sound("House"), "House")).collect();
    rows.extend(copies.into_iter().enumerate().map(|(i, e)| (coll.join(format!("Copy {i}.flac")), e, "IDM"))); // the same songs, elsewhere
    let mut con = Sqlite::open(&lib.data.join("collection.db"));
    library::collection::ensure_tracks(&mut con).unwrap();
    for (p, emb, genre) in rows {
        add_file(lib, &p, &emb);
        con.0.execute("INSERT INTO tracks (path, filename, type, genre) VALUES (?1, ?2, 'track', ?3)",
                      rusqlite::params![p.to_str().unwrap(), p.file_name().unwrap().to_str().unwrap(), genre]).unwrap();
    }
    folder
}

type G = (Option<String>, Option<String>, Option<String>, Option<String>);

/// {file name: (trained_genre, my_genre, genre, nearest_genre)}
fn genres(lib: &Lib) -> HashMap<String, G> {
    let con = lib.db();
    let mut st = con.prepare("SELECT path, trained_genre, my_genre, genre, nearest_genre FROM tracks").unwrap();
    st.query_map([], |r| {
        let p: String = r.get(0)?;
        Ok((Path::new(&p).file_name().unwrap().to_string_lossy().into_owned(), (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
    }).unwrap().map(Result::unwrap).collect()
}

fn s(x: &str) -> Option<String> {
    Some(x.to_string())
}

/// mygenres.status(), as the Setup tab gets it.
fn status(lib: &Lib) -> Json {
    at(&lib.web().get("/api/setup"), "genres").clone()
}

fn train(lib: &Lib, args: &[&str]) -> Json {
    lib.cli(&[&["train"][..], args].concat()).json()
}

/// {name: n} of a JSON object, sorted.
fn counts(j: &Json) -> Vec<(String, i64)> {
    let Json::Object(o) = j else { panic!("not an object: {}", store::pyjson::dumps(j)) };
    let mut v: Vec<(String, i64)> = o.iter().map(|(k, v)| (k.clone(), int(v))).collect();
    v.sort();
    v
}

fn pairs(v: &[(&str, i64)]) -> Vec<(String, i64)> {
    v.iter().map(|(k, n)| (k.to_string(), *n)).collect()
}

#[test]
fn train_gives_your_genre_only_where_it_fits_and_waits_for_the_switch() {
    let lib = library();
    let folder = setup(&lib, 15, 15);
    // a model trained by 1.x (test_ml.py's old_joblib_still_loads): the retrain saves .json and removes the .joblib
    let old = lib.data.join("my_genres.joblib");
    std::fs::write(&old, include_bytes!("../../ml/tests/data/bundle-zlib.joblib")).unwrap();
    let report = train(&lib, &[folder.to_str().unwrap()]);
    assert!(!old.exists() && lib.data.join("my_genres.json").exists());
    assert_eq!(counts(at(&report, "genres")), pairs(&[("Hyperpop", 15), ("Pop", 15)]));
    assert_eq!(int(at(&report, "everything_else")), 40); // the copies of examples aren't "everything else"
    assert!(get(&report, "not_usable_yet").is_none());
    let g = genres(&lib);
    assert!((0..3).all(|i| g[&format!("Copy {i}.flac")].0 == s("Hyperpop")));
    assert!((0..40).all(|i| g[&format!("House {i}.mp3")].0.is_none())); // none of your genres: keeps ours
    assert!(g.values().all(|v| v.1.is_none())); // switch off: nothing uses them yet
    assert!((0..40).all(|i| matches!(g[&format!("House {i}.mp3")].3.as_deref(), Some("Hyperpop" | "Pop")))); // the closest of yours
    let st = status(&lib);
    assert!(at(&st, "trained").truthy() && str_of(at(&st, "mode")) == "starter" && !at(&st, "in_use").truthy());
    assert_eq!(at(&st, "not_ready"), &Json::Null);
    assert_eq!(int(at(&st, "tracks_with_yours")), 3);

    let web = lib.web();
    let prev = web.get("/api/genres/preview");
    assert_eq!(int(at(&prev, "changes")), 3);
    assert_eq!(counts(at(&prev, "by_genre")), pairs(&[("Hyperpop", 3)]));
    for t in list(at(&prev, "tracks")) {
        assert_eq!((str_of(at(t, "genre")), str_of(at(t, "would_be"))), ("IDM", "Hyperpop"));
    }
    assert_eq!(int(at(&web.get("/api/genres/preview?mode=mine"), "changes")), 43); // mine only: every track
}

#[test]
fn switch_starter_both_starter() {
    let lib = library();
    let folder = setup(&lib, 15, 15);
    train(&lib, &[folder.to_str().unwrap()]);
    train(&lib, &["--use", "both"]);
    let g = genres(&lib);
    assert!((0..3).all(|i| g[&format!("Copy {i}.flac")].1 == s("Hyperpop")));
    assert!((0..40).all(|i| g[&format!("House {i}.mp3")].1.is_none()));
    assert!(at(&status(&lib), "in_use").truthy());

    train(&lib, &["--use", "starter"]);
    assert!(genres(&lib).values().all(|v| v.1.is_none()));
    assert!(!at(&status(&lib), "in_use").truthy());
}

#[test]
fn mine_only_gives_every_track_one_of_yours() {
    let lib = library();
    let folder = setup(&lib, 15, 15);
    train(&lib, &[folder.to_str().unwrap()]);
    train(&lib, &["--use", "mine"]);
    let g = genres(&lib);
    assert!((0..3).all(|i| g[&format!("Copy {i}.flac")].1 == s("Hyperpop")));
    assert!((0..40).all(|i| matches!(g[&format!("House {i}.mp3")].1.as_deref(), Some("Hyperpop" | "Pop"))));
    assert_eq!(str_of(at(&status(&lib), "mode")), "mine");
    let (st, _) = lib.web().post("/api/genres/use", &body(vec![("mode", Json::Str("on".into()))]));
    assert!(st >= 400);
}

#[test]
fn switch_stays_greyed_out_with_too_few_examples() {
    let lib = library();
    let folder = setup(&lib, 12, 8); // 20 in all, Pop under 10
    let report = train(&lib, &[folder.to_str().unwrap()]);
    let why = str_of(at(&report, "not_usable_yet"));
    assert!(why.contains("Needs 30 example tracks, at least 10 in each genre") && why.contains("Pop has 8"), "{why}");
    for mode in ["both", "mine"] {
        let r = lib.run(&["train", "--use", mode]);
        assert!(r.code != 0 && r.both().contains("Needs 30"), "{}", r.both());
    }
    let settings = std::fs::read_to_string(lib.data.join("settings.json")).unwrap_or_default();
    assert!(!settings.contains("my_genres_mode"), "{settings}");
    assert_eq!(str_of(at(&status(&lib), "mode")), "starter");
}

#[test]
fn a_hand_set_genre_stays() {
    let lib = library();
    let folder = setup(&lib, 15, 15);
    train(&lib, &[folder.to_str().unwrap()]);
    let house = lib.tmp.0.join("coll").join("House 0.mp3");
    lib.cli(&["edit", house.to_str().unwrap(), "--genre", "Hyperpop", "--no-traktor"]);
    for mode in ["both", "mine", "starter"] {
        train(&lib, &["--use", mode]);
        let g = &genres(&lib)["House 0.mp3"];
        assert_eq!((g.1.as_deref(), g.2.as_deref()), (Some("Hyperpop"), Some("Hyperpop")), "{mode}");
    }
    let web = lib.web();
    for m in ["both", "mine"] {
        let prev = web.get(&format!("/api/genres/preview?mode={m}"));
        assert!(list(at(&prev, "tracks")).iter().all(|t| str_of(at(t, "path")) != house.to_str().unwrap()), "{m}");
    }
}

#[test]
fn needs_a_scanned_collection() {
    let lib = library();
    let folder = setup(&lib, 15, 15);
    let con = rusqlite::Connection::open(lib.data.join("collection.db")).unwrap();
    con.execute("DELETE FROM tracks WHERE filename LIKE 'House %' AND CAST(substr(filename, 7) AS INT) >= 10", []).unwrap();
    drop(con);
    let r = lib.run(&["train", folder.to_str().unwrap()]);
    assert!(r.code != 0 && r.both().contains("Scan your collection first"), "{}", r.both());
}

/// A database from before the switch: its trained genres were used everywhere; now they wait for the switch.
#[test]
fn older_trained_genres_are_kept_but_not_used() {
    let lib = library();
    std::fs::create_dir_all(&lib.data).unwrap();
    let con = rusqlite::Connection::open(lib.data.join("collection.db")).unwrap();
    con.execute_batch("CREATE TABLE tracks (path TEXT PRIMARY KEY, type TEXT, genre TEXT, my_genre TEXT, my_genre_confidence REAL);
        INSERT INTO tracks VALUES ('/m/a.mp3', 'track', 'House', 'Hyperpop', 0.8);
        -- set by hand (Edit puts a hand genre in genre and my_genre): not a trained genre
        INSERT INTO tracks VALUES ('/m/b.mp3', 'track', 'Techno', 'Techno', NULL);
        CREATE TABLE manual (path TEXT, field TEXT, value TEXT, was TEXT, at TEXT, PRIMARY KEY (path, field));
        INSERT INTO manual VALUES ('/m/b.mp3', 'genre', 'Techno', '[\"House\", null]', '');").unwrap();
    drop(con);
    lib.cli(&["train", "--use", "starter"]); // opens the database (refreshing it for the switch): moved over first
    let con = lib.db();
    let row = |p: &str| -> (Option<String>, Option<String>, Option<f64>) {
        con.query_row("SELECT my_genre, trained_genre, trained_genre_confidence FROM tracks WHERE path=?1", [p],
                      |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
    };
    assert_eq!(row("/m/a.mp3"), (None, s("Hyperpop"), Some(0.8)));
    // not a trained genre; the hand-set one is put back (Python's test read a copy apply_manual leaves alone)
    assert_eq!(row("/m/b.mp3"), (s("Techno"), None, None));
}

/// A Traktor collection: entries with a Genre field and a playlist folder "DJ / Genre Training" with one playlist
/// per genre, plus this app's own Sets folder of empty playlists.
fn traktor_nml(path: &Path, genre_of: &[(PathBuf, String)], folder: &[(&str, Vec<PathBuf>)]) {
    let key = |f: &Path| {
        let loc = location(f);
        esc(&format!("{}{}{}", loc[2].1, loc[0].1, loc[1].1))
    };
    let entries: String = genre_of.iter().map(|(f, g)| {
        let loc: Vec<String> = location(f).iter().map(|(k, v)| format!("{k}=\"{}\"", esc(v))).collect();
        format!("<ENTRY TITLE=\"{}\"><LOCATION {}></LOCATION>\n<INFO GENRE=\"{}\"></INFO>\n</ENTRY>\n",
                esc(&f.file_stem().unwrap().to_string_lossy()), loc.join(" "), esc(g))
    }).collect();
    let lists: String = folder.iter().enumerate().map(|(i, (n, fs))| {
        format!("<NODE TYPE=\"PLAYLIST\" NAME=\"{}\"><PLAYLIST ENTRIES=\"{}\" TYPE=\"LIST\" UUID=\"u{i}\">{}</PLAYLIST>\n</NODE>\n",
                esc(n), fs.len(), fs.iter().map(|f| format!("<ENTRY><PRIMARYKEY TYPE=\"TRACK\" KEY=\"{}\"></PRIMARYKEY>\n</ENTRY>\n", key(f)))
                    .collect::<String>())
    }).collect();
    std::fs::write(path, format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\" ?>\n<NML VERSION=\"20\">\
         <COLLECTION ENTRIES=\"{}\">{entries}</COLLECTION>\n<PLAYLISTS><NODE TYPE=\"FOLDER\" NAME=\"$ROOT\">\
         <SUBNODES COUNT=\"2\"><NODE TYPE=\"FOLDER\" NAME=\"DJ\"><SUBNODES COUNT=\"1\"><NODE TYPE=\"FOLDER\" NAME=\"Genre Training\">\
         <SUBNODES COUNT=\"{}\">{lists}</SUBNODES>\n</NODE>\n</SUBNODES>\n</NODE>\n\
         <NODE TYPE=\"FOLDER\" NAME=\"Sets (Track Analyzer)\"><SUBNODES COUNT=\"2\">\
         <NODE TYPE=\"PLAYLIST\" NAME=\"a\"><PLAYLIST ENTRIES=\"0\" TYPE=\"LIST\" UUID=\"x\"></PLAYLIST></NODE>\
         <NODE TYPE=\"PLAYLIST\" NAME=\"b\"><PLAYLIST ENTRIES=\"0\" TYPE=\"LIST\" UUID=\"y\"></PLAYLIST></NODE>\
         </SUBNODES></NODE></SUBNODES>\n</NODE>\n</PLAYLISTS>\n</NML>\n", genre_of.len(), folder.len())).unwrap();
}

/// conftest's traktor_examples: the training folder's tracks in the library's Traktor collection, by Genre field and
/// playlist; the first Pop example has two genres (left out) and is in both playlists (left out of both).
fn traktor_examples(lib: &Lib) -> HashMap<&'static str, Vec<PathBuf>> {
    let folder = setup(lib, 15, 15);
    let mut files = HashMap::new();
    for g in ["Hyperpop", "Pop"] {
        let mut v: Vec<PathBuf> = std::fs::read_dir(folder.join(g)).unwrap().flatten().map(|e| e.path()).collect();
        v.sort();
        files.insert(g, v);
    }
    let mut genre_of: Vec<(PathBuf, String)> = ["Hyperpop", "Pop"].iter().flat_map(|g| files[g].iter().map(|f| (f.clone(), g.to_string()))).collect();
    let first_pop = files["Pop"][0].clone();
    genre_of.iter_mut().find(|x| x.0 == first_pop).unwrap().1 = "Pop; Hyperpop".into();
    let hyper: Vec<PathBuf> = files["Hyperpop"].iter().cloned().chain([first_pop]).collect();
    traktor_nml(&lib.nml, &genre_of, &[("Hyperpop", hyper), ("Pop", files["Pop"].clone())]);
    files
}

#[test]
fn learn_from_traktor_playlists() {
    let lib = library();
    traktor_examples(&lib);
    let lists = ["DJ / Genre Training / Hyperpop", "DJ / Genre Training / Pop"];
    let ch = lib.web().get("/api/genres/traktor");
    // not this app's own Sets folder, nor empty playlists
    let got: Vec<(String, String, i64)> = list(at(&ch, "playlists")).iter()
        .map(|p| (str_of(at(p, "path")).to_string(), str_of(at(p, "name")).to_string(), int(at(p, "tracks")))).collect();
    assert_eq!(got, [(lists[0].to_string(), "Hyperpop".to_string(), 16), (lists[1].to_string(), "Pop".to_string(), 15)]);
    let report = train(&lib, &["--traktor-playlist", lists[0], "--traktor-playlist", lists[1]]);
    assert_eq!(counts(at(&report, "genres")), pairs(&[("Hyperpop", 15), ("Pop", 14)])); // the track in both: left out
    assert_eq!(store::pyjson::dumps(at(&status(&lib), "source_kind")),
               store::pyjson::dumps(&Json::Object(vec![("kind".into(), Json::Str("traktor_playlists".into())),
                                                        ("playlists".into(), Json::List(lists.iter().map(|l| Json::Str(l.to_string())).collect()))])));
    let r = lib.run(&["train", "--traktor-playlist", lists[0], "--traktor-playlist", "Nope"]);
    assert!(r.code != 0 && r.both().contains("no playlist Nope"), "{}", r.both());
}

#[test]
fn learn_from_traktors_genre_field() {
    let lib = library();
    traktor_examples(&lib);
    let ch = lib.web().get("/api/genres/traktor");
    let got: Vec<(String, i64, bool)> = list(at(&ch, "genres")).iter()
        .map(|g| (str_of(at(g, "genre")).to_string(), int(at(g, "tracks")), at(g, "built_in").truthy())).collect();
    assert_eq!(got, [("Hyperpop".to_string(), 15, false), ("Pop".to_string(), 14, false)]);
    assert_eq!(int(at(&ch, "multi")), 1);
    let report = train(&lib, &["--traktor-genre", "Hyperpop", "--traktor-genre", "Pop"]);
    assert_eq!(counts(at(&report, "genres")), pairs(&[("Hyperpop", 15), ("Pop", 14)]));
    assert_eq!(store::pyjson::dumps(at(&status(&lib), "source_kind")), r#"{"kind": "traktor_genres", "genres": ["Hyperpop", "Pop"]}"#);
    std::fs::write(lib.data.join("tempo-loaded.json"), r#"{"collection": "x", "bpm": 145}"#).unwrap();
    let r = lib.run(&["train", "--traktor-genre", "Hyperpop", "--traktor-genre", "Pop"]);
    assert!(r.code != 0 && r.both().contains("tempo view is loaded"), "{}", r.both());
}

/// The map's U: tagged_set reads the files' own tags, and only tests/common writes audio to tag, so it's checked
/// here through `train --by-tag`'s "Genres found in the tags" line (what follows fails: these files aren't cached).
#[test]
fn collect_tagged_set_groups_by_each_files_genre_tag() {
    let lib = library();
    let dir = lib.tmp.0.join("tagged");
    for (name, genre) in [("a.flac", Some("Hyperpop")), ("b.flac", Some("Pop / Dance")), ("sub/c.flac", Some("Hyperpop; Pop")),
                          ("d.flac", None), ("e.flac", Some("  "))] {
        let f = dir.join(name);
        write_flac(&f, 440.0, 1.0);
        if let Some(g) = genre {
            set_tag(&f, "genre", g);
        }
    }
    std::fs::write(dir.join("notes.txt"), "Pop").unwrap();
    let r = lib.run(&["train", "--by-tag", dir.to_str().unwrap()]);
    assert!(r.err.contains("Genres found in the tags: Hyperpop (2), Pop (1)\n"), "{}", r.both());
}

#[test]
fn genres_train_job_passes_by_tag() {
    let lib = library();
    let web = lib.web();
    let dir = lib.tmp.0.join("empty");
    std::fs::create_dir_all(&dir).unwrap();
    let folder = |by_tag: Option<bool>| {
        let mut o = vec![("folder".to_string(), Json::Str(dir.display().to_string()))];
        o.extend(by_tag.map(|b| ("by_tag".to_string(), Json::Bool(b))));
        Json::Object(o)
    };
    assert!(str_of(at(&job(&web, "genres_train", folder(Some(true)), false), "command")).ends_with(" --by-tag"));
    assert!(!str_of(at(&job(&web, "genres_train", folder(None), false), "command")).contains("--by-tag"));
}

/// `train` let mygenres.train's ValueError (too few genres, none readable, too few scanned tracks) and
/// NotADirectoryError reach the terminal as a traceback (docs/notes/bugs.md): now the message and exit 1.
#[test]
fn cli_says_what_the_examples_lack_without_a_traceback() {
    let lib = library();
    let one = lib.tmp.0.join("one");
    add_file(&lib, &one.join("Pop").join("a.mp3"), &Sounds::new().sound("Pop"));
    for (folder, msg) in [(one, "Need at least 2 genres"), (lib.tmp.0.join("nothere"), "is not a folder")] {
        let r = lib.run(&["train", folder.to_str().unwrap()]);
        assert_eq!(r.code, 1, "{}", r.both());
        assert!(r.both().contains(msg) && !r.both().contains("Traceback") && !r.both().contains("panicked"), "{}", r.both());
    }
}
