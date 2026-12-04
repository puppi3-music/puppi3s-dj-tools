//! `names`: the DJ app's artist/title into files without those tags, Traktor stamped, and undo (tests/test_names.py
//! ported, docs/RUST-tests.md).

mod common;
use common::*;

#[test]
fn names_written_stamped_and_undone() {
    let mut lib = library();
    if traktor_running() {
        eprintln!("skipped: Traktor is running on this computer");
        return;
    }
    let nml = lib.nml.clone();
    let (a, b) = (lib.files[0].clone(), lib.files[1].clone());
    set_tag(&b, "artist", "Own Artist"); // a name the file has is never replaced
    // The made-up collection says ARTIST="Test" and the file name as TITLE (Traktor's filler for no tag)
    let text = std::fs::read_to_string(&nml).unwrap();
    let a_stem = a.file_stem().unwrap().to_str().unwrap();
    let text = text.replacen(&format!("TITLE=\"{}\"", esc(a_stem)), "TITLE=\"Real Name\"", 1);
    // Traktor's split of "Ayū - Song" dropped the ū: "Ay" isn't a name, the title is
    let old = lib.files[2].clone();
    let c = old.with_file_name("Ayū - Song.flac");
    std::fs::rename(&old, &c).unwrap();
    lib.files[2] = c.clone();
    let text = text
        .replace(&format!("TITLE=\"{}\" ARTIST=\"Test\"", esc(old.file_stem().unwrap().to_str().unwrap())),
                 "TITLE=\"Song\" ARTIST=\"Ay\"")
        .replace(&format!("FILE=\"{}\"", esc(old.file_name().unwrap().to_str().unwrap())),
                 &format!("FILE=\"{}\"", c.file_name().unwrap().to_str().unwrap()));
    std::fs::write(&nml, text).unwrap();
    lib.scan();
    let before = std::fs::read(&nml).unwrap();

    // the Tracks tab shows Traktor's names where the file has none (not a title that's only the file name)
    {
        let web = lib.web();
        let tracks = web.get("/api/tracks");
        let row = |p: &std::path::Path| {
            list(at(&tracks, "tracks")).iter().find(|r| str_of(at(r, "path")) == p.to_str().unwrap()).unwrap().clone()
        };
        let names = |r: &Json| get(r, "names_from_dj").map(|l| list(l).iter().map(|x| str_of(x).to_string()).collect::<Vec<_>>());
        let ra = row(&a);
        assert_eq!((str_of(at(&ra, "artist")), str_of(at(&ra, "title"))), ("Test", "Real Name"));
        assert_eq!(names(&ra), Some(vec!["artist".to_string(), "title".to_string()]));
        let rb = row(&b);
        assert_eq!(str_of(at(&rb, "artist")), "Own Artist");
        assert!(get(&rb, "title").is_none() && names(&rb).is_none());
        let rc = row(&c);
        assert_eq!(str_of(at(&rc, "title")), "Song");
        assert_eq!(names(&rc), Some(vec!["title".to_string()]));
        assert!(get(&rc, "artist").is_none());
    }

    let n = lib.files.len() as i64;
    let out = lib.cli(&["names", "--dry-run"]).json();
    assert_eq!(int(at(&out, "would_write")), n - 1); // b keeps its own artist and has no title but its name
    assert!(list(at(&out, "examples")).iter().any(|x| str_of(x).contains("Real Name")));
    assert_eq!(std::fs::read(&nml).unwrap(), before);
    assert_eq!(tag(&a, "artist"), None);

    let out = lib.cli(&["names"]).json();
    assert_eq!(int(at(&out, "written")), n - 1);
    assert_eq!(int(at(&out, "stamped_in_traktor")), n - 1);
    assert_eq!((tag(&a, "artist").as_deref(), tag(&a, "title").as_deref()), (Some("Test"), Some("Real Name")));
    assert_eq!(tag(&b, "artist").as_deref(), Some("Own Artist"));
    assert_eq!(tag(&b, "title"), None); // its Traktor title is only the file name
    assert_eq!((tag(&c, "title").as_deref(), tag(&c, "artist")), (Some("Song"), None));
    let stamp = |p: &std::path::Path| {
        format!("{} {}", entry_attr(&nml, p, "MODIFIED_DATE").unwrap(), entry_attr(&nml, p, "MODIFIED_TIME").unwrap())
    };
    assert_eq!(stamp(&a), library::traktor::file_stamp(a.to_str().unwrap()).unwrap());
    assert_eq!(entry_attr(&nml, &b, "MODIFIED_TIME").as_deref(), Some("40000")); // untouched
    let row: (String, String) = lib.db()
        .query_row("SELECT artist, title FROM tracks WHERE path=?1", [a.to_str().unwrap()], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!(row, ("Test".to_string(), "Real Name".to_string()));
    assert!(get(&out, "backup").is_some_and(Json::truthy));
    assert_eq!(int(at(&lib.cli(&["names", "--dry-run"]).json(), "would_write")), 0);

    let out = lib.cli(&["names", "--undo"]).json();
    assert_eq!(int(at(&out, "restored")), n - 1);
    assert_eq!((tag(&a, "artist"), tag(&a, "title")), (None, None));
    assert_eq!(tag(&b, "artist").as_deref(), Some("Own Artist"));
    assert_eq!(stamp(&a), library::traktor::file_stamp(a.to_str().unwrap()).unwrap());
    assert_eq!(int(at(&lib.cli(&["names", "--undo", "--dry-run"]).json(), "would_restore")), 0);
}
