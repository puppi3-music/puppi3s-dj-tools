//! The colour and cue switches (Starter / Both / Mine only) as the command line and the page set them
//! (tests/test_model_switches.py's CLI and page tests ported, docs/RUST-tests.md). Which choice applies, Both's mix
//! and training's measurement are unit tests (bundle.rs, colors.rs, cues.rs, colortrain.rs, cuetrain.rs).

mod common;
use common::*;
use std::time::{Duration, Instant};

/// The JSON a `switch` prints (after any lines before it).
fn status(r: &Out) -> Json {
    let i = r.out.find('{').unwrap_or_else(|| panic!("no JSON:\n{}\n{}", r.out, r.err));
    store::pyjson::loads(&r.out[i..]).unwrap()
}

/// Your cue model, as training saves it (ml.save's wrapper; only what the switch reads).
fn trained_cues(lib: &Lib) {
    std::fs::create_dir_all(&lib.data).unwrap();
    std::fs::write(lib.data.join("my_cues.json"), r#"{"format": 1, "bundle": {"trained_at": "t", "switch": {"auto": "mine"}}}"#).unwrap();
}

#[test]
fn cli_switch_shows_and_refuses_like_the_page() {
    let lib = library();
    let st = status(&lib.cli(&["cues", "switch"]));
    assert_eq!(at(&st, "trained"), &Json::Bool(false));
    assert_eq!(str_of(at(&st, "mode")), "starter");
    assert_eq!(str_of(at(&st, "chosen")), "auto");
    let r = lib.run(&["colors", "switch", "--use", "mine"]);
    assert!(r.code != 0 && r.both().contains("Learn your colours first"), "{}", r.both());
    let r = lib.run(&["cues", "show", "x", "--use", "both"]);
    assert!(r.code != 0 && r.both().contains("--use goes with switch or train"), "{}", r.both());
}

#[test]
fn set_mode_refuses_what_cant_apply() {
    let lib = library();
    let r = lib.run(&["cues", "switch", "--use", "mine"]);
    assert!(r.code != 0 && r.both().contains("Learn your cue points first"), "{}", r.both());
    let r = lib.run(&["cues", "switch", "--use", "half"]);
    assert!(r.code != 0 && r.both().contains("half"), "{}", r.both());
    trained_cues(&lib);
    assert_eq!(str_of(at(&status(&lib.cli(&["cues", "switch", "--use", "both"])), "mode")), "both");
    let st = status(&lib.cli(&["cues", "switch", "--use", "auto"]));
    assert_eq!(str_of(at(&st, "chosen")), "auto");
    assert_eq!(str_of(at(&st, "mode")), "mine"); // what training measured
}

/// The colour switch recolours every track, so the page runs it as a job; the cue switch is instant, but not while
/// a job runs.
#[test]
fn page_switches_colours_as_a_job_and_cues_at_once() {
    let lib = library();
    lib.stand_in(Some(3.0)); // a scan still running when the switch is asked for
    let web = lib.web();
    let mode = |m: &str| Json::Object(vec![("mode".into(), Json::Str(m.into()))]);
    let args = |j: &Json| str_of(at(j, "command")).split_once("dj-track-analyzer ").unwrap().1.to_string();
    assert_eq!(args(&job(&web, "colors_switch", mode("both"), false)), "colors switch --use both");
    assert!(args(&job(&web, "colors_switch", mode("auto"), false)).ends_with(" auto"));
    let (st, r) = web.post("/api/jobs/start", &body(vec![("action", Json::Str("colors_switch".into())), ("options", mode("mine; rm -rf"))]));
    assert!(st >= 400, "{}", store::pyjson::dumps(&r));

    let music = Json::List(vec![Json::Str(lib.music.display().to_string())]);
    let (st, _) = web.post("/api/jobs/start", &body(vec![("action", Json::Str("scan".into())),
                                                        ("options", Json::Object(vec![("folders".into(), music)]))]));
    assert_eq!(st, 200);
    let (st, r) = web.request("POST", "/api/cues/use", Some(&body(vec![("mode", Json::Str("starter".into()))])));
    assert!(st >= 400 && r.contains("job is running"), "{st} {r}");
    web.post("/api/jobs/stop", "{}");
    let t = Instant::now();
    while at(&at(&web.get("/api/jobs"), "job").clone(), "running").truthy() {
        assert!(t.elapsed() < Duration::from_secs(30), "the scan didn't stop");
        std::thread::sleep(Duration::from_millis(100));
    }
    let (st, r) = web.post("/api/cues/use", &body(vec![("mode", Json::Str("starter".into()))]));
    assert_eq!(st, 200, "{}", store::pyjson::dumps(&r));
    assert_eq!(str_of(at(&r, "chosen")), "starter"); // needs no training of yours
    let (st, _) = web.post("/api/cues/use", &body(vec![("mode", Json::Str("mine".into()))]));
    assert!(st >= 400); // nothing of yours to use yet
}
