//! Stage 15-8: the Traktor NML text helpers pinned to traktor.py's answers. tests/goldens/nml/ holds the made-up
//! collections of dsp/check_traktor.py (`synthetic`: entities, line ends, Python's digits and whitespace, broken XML,
//! playlist trees with and without a root) and cases.json.gz, every call its `check_text` and the attrs fuzz made on
//! them with Python's answer (written by the gate's last run with GOLDENS=1; never the real collection). Each call
//! runs here through crates/library, as crates/py's bindings made it until 15-9, and must give the same answer.
//!
//! The answers' form (dsp/check_traktor.py `_gv`): a dict as {"pairs": [[k, v], ...]} in its order, a tuple as a
//! list, a text over 200 characters as "sha256:<hex>:<length in characters>", an exception as {"raised": type}.

use std::io::Read;

use library::py::{byte_at, char_at};
use library::traktor::{self as tk, Error};
use sha2::{Digest, Sha256};
use store::pyjson::{loads, Json};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/goldens/nml");

fn field<'a>(o: &'a Json, k: &str) -> &'a Json {
    match o {
        Json::Object(v) => &v.iter().find(|e| e.0 == k).unwrap_or_else(|| panic!("no {k}")).1,
        _ => panic!("not an object: {o:?}"),
    }
}

fn text(j: &Json) -> &str {
    match j {
        Json::Str(s) => s,
        _ => panic!("not a text: {j:?}"),
    }
}

fn texts(j: &Json) -> Vec<String> {
    match j {
        Json::List(v) => v.iter().map(|x| text(x).to_string()).collect(),
        _ => panic!("not a list: {j:?}"),
    }
}

/// A text as the golden keeps it.
fn s(v: &str) -> Json {
    let n = v.chars().count();
    if n <= 200 {
        return Json::Str(v.into());
    }
    let h: String = Sha256::digest(v.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    Json::Str(format!("sha256:{h}:{n}"))
}

fn opt(v: Option<String>) -> Json {
    v.map_or(Json::Null, |v| s(&v))
}

fn pairs(a: &tk::Attrs) -> Json {
    Json::Object(vec![("pairs".into(), Json::List(a.iter().map(|(k, v)| Json::List(vec![s(k), s(v)])).collect()))])
}

/// The exception the Python bindings' `err` raised for it.
fn raised(e: &Error) -> Json {
    let t = match e {
        Error::Io(_) => "OSError",
        Error::Decode(..) => "UnicodeDecodeError",
        Error::Py(m) => match m.split_once(": ") {
            Some((t @ ("AttributeError" | "OverflowError" | "SystemExit"), _)) => t,
            _ => "ValueError",
        },
        Error::Xml(_) => "ParseError",
        Error::Unsupported(_) => "NotImplementedError (not done in Rust)",
        Error::Raised(_) => "Raised",
    };
    Json::Object(vec![("raised".into(), Json::Str(t.into()))])
}

fn answer<T>(r: tk::Result<T>, f: impl FnOnce(T) -> Json) -> Json {
    r.map_or_else(|e| raised(&e), f)
}

/// One call, as the Python binding of the same name made it (positions in characters, Python's defaults filled in).
fn call(name: &str, args: &[Json], text_of: &str, rules: &[String], folder: &str) -> Json {
    let arg = |k: usize| -> std::borrow::Cow<'_, str> {
        match &args[k] {
            Json::Str(a) if a == "@text" => text_of.into(),
            Json::Object(o) if o[0].0 == "slice" => match &o[0].1 {
                Json::List(v) => match (&v[0], &v[1]) {
                    (Json::Int(i), Json::Int(n)) => text_of.chars().skip(*i as usize).take(*n as usize).collect::<String>().into(),
                    _ => panic!(),
                },
                _ => panic!(),
            },
            j => text(j).into(),
        }
    };
    match name {
        "attrs" => pairs(&tk::attrs(&arg(0))),
        "location_paths" => {
            let Json::Object(o) = &args[0] else { panic!() };
            let Json::List(ps) = &o[0].1 else { panic!() };
            let a: tk::Attrs = ps.iter().map(|p| match p {
                Json::List(kv) => (text(&kv[0]).to_string(), text(&kv[1]).to_string()),
                _ => panic!(),
            }).collect();
            Json::List(tk::location_paths(&a).iter().map(|p| s(p)).collect())
        }
        "entry_stamp" => opt(tk::entry_stamp(&arg(0))),
        "set_entry_stamp" => {
            let st = match &args[1] { Json::Null => None, j => Some(text(j)) };
            answer(tk::set_entry_stamp(&arg(0), st), |v| s(&v))
        }
        "set_attr" => answer(tk::set_attr(&arg(0), &arg(1), &arg(2)), |v| s(&v)),
        "_node_span" => {
            let t = &*arg(0);
            let Json::Int(start) = args[1] else { panic!() };
            let start = start as usize;
            let b = byte_at(t, start);
            answer(tk::node_span(t, b), |end| Json::Int((start + char_at(&t[b..], end - b)) as i64))
        }
        "remove_root_folder" => answer(tk::remove_root_folder(&arg(0), &arg(1)), |(t, f)| Json::List(vec![s(&t), opt(f)])),
        "swap_root_folder" => answer(tk::swap_root_folder(&arg(0), &arg(1), &arg(2)), |(t, f)| Json::List(vec![s(&t), opt(f)])),
        "insert_root_node" => answer(tk::insert_root_node(&arg(0), &arg(1)), |v| s(&v)),
        "install_smartlists" => {
            let f = if args.len() > 2 { arg(2) } else { folder.into() };
            answer(tk::install_smartlists(&arg(0), &texts(&args[1]), rules, &f), |(t, b)| Json::List(vec![s(&t), Json::Bool(b)]))
        }
        "query_term" => s(&tk::query_term(&arg(0))),
        "smartlist_query" => s(&tk::smartlist_query(&arg(0), &texts(&args[1]))),
        "smartlist_folder" => {
            let f = if args.len() > 1 { arg(1) } else { folder.into() };
            s(&tk::smartlist_folder(&texts(&args[0]), rules, &f))
        }
        _ => panic!("no such call in the goldens: {name}"),
    }
}

#[test]
fn nml_text_helpers_answer_as_python() {
    let gz = std::fs::read(format!("{DIR}/cases.json.gz")).unwrap();
    let mut all = String::new();
    flate2::read::GzDecoder::new(&gz[..]).read_to_string(&mut all).unwrap();
    let g = loads(&all).unwrap();
    let rules = texts(field(&g, "rules"));
    let folder = text(field(&g, "folder")).to_string();
    let Json::List(cases) = field(&g, "cases") else { panic!() };
    let mut nmls = std::collections::HashMap::new();
    let (mut bad, mut shown, mut skipped) = (0, 0, 0);
    for c in cases {
        let want = field(c, "py");
        if matches!(want, Json::Object(o) if o[0].0 == "surrogate") {
            skipped += 1; // a lone surrogate: a Rust string can't hold one
            continue;
        }
        let label = text(field(c, "label"));
        let t: &String = nmls.entry(label.to_string()).or_insert_with(|| {
            if label.is_empty() { String::new() } else { std::fs::read_to_string(format!("{DIR}/{label}")).unwrap() }
        });
        let Json::List(args) = field(c, "args") else { panic!() };
        let name = text(field(c, "fn"));
        let got = call(name, args, t, &rules, &folder);
        // a Python bug fixed in Rust (docs/notes/bugs.md, 15-8): a node with a backslash into "<PLAYLISTS />" made
        // re.sub raise re.error; it goes in as it is
        let fixed;
        let want = if name == "insert_root_node" && matches!(want, Json::Object(o) if o[0].1 == Json::Str("error".into())) {
            let node = text(&args[1]);
            let block = format!("<PLAYLISTS><NODE TYPE=\"FOLDER\" NAME=\"$ROOT\"><SUBNODES COUNT=\"1\">{node}</SUBNODES>\n</NODE>\n</PLAYLISTS>");
            fixed = s(&t.replacen("<PLAYLISTS />", &block, 1));
            &fixed
        } else {
            want
        };
        if &got != want {
            bad += 1;
            if shown < 10 {
                shown += 1;
                let a: Vec<String> = args.iter().map(|a| store::pyjson::dumps(a).chars().take(120).collect()).collect();
                eprintln!("{name}({}) on {label}:\n  python {}\n  rust   {}", a.join(", "),
                          store::pyjson::dumps(want), store::pyjson::dumps(&got));
            }
        }
    }
    eprintln!("{} cases, {bad} different, {skipped} with a lone surrogate skipped", cases.len());
    assert_eq!(bad, 0, "{bad} of {} cases differ from Python's", cases.len());
}
