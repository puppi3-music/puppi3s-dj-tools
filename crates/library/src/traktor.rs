//! Traktor's collection.nml as traktor.py reads and edits it (docs/RUST.md stage 9): small text edits, never a full
//! rewrite, so everything else stays byte for byte. Every regex of traktor.py is a scanner here with Python's
//! `re` rules (`\w`, `\s`, `\d`, `\b` on str), and positions are byte offsets (the bindings turn Python's character
//! indices into them).

use crate::html::unescape;
use crate::py;
use crate::xml::{self, Doc, XmlError};
use std::path::Path;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// The file isn't UTF-8 (Python's read_text raises UnicodeDecodeError): the offset of the first bad byte.
    Decode(Vec<u8>, usize),
    /// Python would raise this exception: "ValueError: ...", "AttributeError: ...", "OverflowError: ...".
    Py(String),
    /// ElementTree's ParseError.
    Xml(String),
    /// Not done here; Python's own code answers.
    Unsupported(String),
    /// An exception a hook or Python's sqlite3 connection raised, passed on as it is (its own type: an
    /// OperationalError, a KeyboardInterrupt).
    Raised(store::BoxError),
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

impl From<XmlError> for Error {
    fn from(e: XmlError) -> Self {
        match e {
            XmlError::Parse(m) => Error::Xml(m),
            XmlError::Unsupported(m) => Error::Unsupported(m),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub const FOLDER_NAME: &str = "Genres (Track Analyzer)";
const UUID_NS: [u8; 16] = [0x6f, 0x1c, 0x0a, 0x52, 0x2d, 0x0e, 0x4b, 0x4e, 0x9a, 0x51, 0x7a, 0x3c, 0x6f, 0x0d, 0x9e, 0x11];
pub const OWN_FOLDERS: [&str; 3] = [FOLDER_NAME, "Sets (Track Analyzer)", "Crates (Track Analyzer)"];
pub const TRAKTOR_LISTS: [&str; 2] = ["_RECORDINGS", "_LOOPS"];
pub const TESTED_TRAKTOR: [u128; 3] = [4, 5, 0];
pub const TESTED_FORMATS: [&str; 1] = ["20"];
// analysis.CAMELOT_MINOR / CAMELOT_MAJOR: pitch class -> Camelot number
const CAMELOT_MINOR: [u8; 12] = [5, 12, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10];
const CAMELOT_MAJOR: [u8; 12] = [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1];

/// An attribute dict as Python builds it: insertion order, a later duplicate replacing the value in place.
pub type Attrs = Vec<(String, String)>;

fn dict_set(d: &mut Attrs, k: &str, v: String) {
    match d.iter_mut().find(|(n, _)| n == k) {
        Some(e) => e.1 = v,
        None => d.push((k.to_string(), v)),
    }
}

pub fn get<'a>(d: &'a Attrs, k: &str) -> Option<&'a str> {
    d.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
}

/// `path.read_text(encoding="utf-8")`: strict UTF-8, line ends made "\n" (universal newlines).
pub fn read_text(path: &Path) -> Result<String> {
    let b = std::fs::read(path)?;
    match String::from_utf8(b) {
        Ok(s) => Ok(if s.contains('\r') { s.replace("\r\n", "\n").replace('\r', "\n") } else { s }),
        Err(e) => {
            let at = e.utf8_error().valid_up_to();
            Err(Error::Decode(e.into_bytes(), at))
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The regexes
// ---------------------------------------------------------------------------------------------------------------

/// After "<NAME" at `i`: the end of `(?:[^>"]|"[^"]*")*>`, or None where it can't match.
fn tag_rest(t: &str, mut i: usize) -> Option<usize> {
    let b = t.as_bytes();
    loop {
        match b.get(i)? {
            b'>' => return Some(i + 1),
            b'"' => i += 1 + t[i + 1..].find('"')? + 1,
            _ => i += 1,
        }
    }
}

/// `re.search(r"<NAME\b(?:[^>\x22]|\x22[^\x22]*\x22)*>", t[from:])`: (start, end).
pub fn search_tag(t: &str, name: &str, from: usize) -> Option<(usize, usize)> {
    let pat = format!("<{name}");
    let mut at = from;
    while let Some(k) = t[at..].find(&pat) {
        let s = at + k;
        let e = s + pat.len();
        if py::boundary_at(t, e)
            && let Some(end) = tag_rest(t, e)
        {
            return Some((s, end));
        }
        at = s + 1;
    }
    None
}

/// The same at the very start (`re.match`).
pub fn match_tag(t: &str, name: &str) -> Option<usize> {
    let pat = format!("<{name}");
    if t.starts_with(&pat) && py::boundary_at(t, pat.len()) { tag_rest(t, pat.len()) } else { None }
}

/// `re.findall(r"<NAME\b(?:...)*>", t)`.
pub fn findall_tags<'a>(t: &'a str, name: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some((s, e)) = search_tag(t, name, at) {
        out.push(&t[s..e]);
        at = e;
    }
    out
}

/// `re.findall(r"<ENTRY\b.*?</ENTRY>", t, flags=re.S)`.
pub fn entries(t: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(k) = t[at..].find("<ENTRY") {
        let s = at + k;
        if py::boundary_at(t, s + 6) {
            match t[s + 6..].find("</ENTRY>") {
                Some(e) => {
                    let end = s + 6 + e + 8;
                    out.push(&t[s..end]);
                    at = end;
                    continue;
                }
                None => break,
            }
        }
        at = s + 1;
    }
    out
}

/// `{k: html.unescape(v) for k, v in re.findall(r'([A-Za-z_][\w.-]*)="([^"]*)"', tag_text)}`.
pub fn attrs(t: &str) -> Attrs {
    let b = t.as_bytes();
    let mut d = Attrs::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_alphabetic() || c == b'_' {
            let mut j = i + 1;
            for ch in t[j..].chars() {
                if py::is_word(ch) || ch == '.' || ch == '-' {
                    j += ch.len_utf8();
                } else {
                    break;
                }
            }
            if t[j..].starts_with("=\"")
                && let Some(q) = t[j + 2..].find('"')
            {
                dict_set(&mut d, &t[i..j], unescape(&t[j + 2..j + 2 + q]));
                i = j + 2 + q + 1;
                continue;
            }
        }
        i += t[i..].chars().next().map_or(1, char::len_utf8);
    }
    d
}

/// `esc(s)`.
pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

pub(crate) fn is_drive(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// `location_paths(loc)`.
pub fn location_paths(loc: &Attrs) -> Vec<String> {
    let vol = get(loc, "VOLUME").unwrap_or("");
    let dir = get(loc, "DIR").unwrap_or("");
    let file = get(loc, "FILE").unwrap_or("");
    if is_drive(vol) {
        return vec![format!("{vol}{}{file}", dir.replace("/:", "\\"))];
    }
    let rel = format!("{}{file}", dir.replace("/:", "/"));
    let mut out = vec![rel.clone()];
    if !vol.is_empty() {
        out.push(format!("/Volumes/{vol}{rel}"));
    }
    out
}

fn plain_name(name: &str) -> Result<()> {
    if name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        Ok(())
    } else {
        Err(Error::Unsupported(format!("attribute name {name:?} with regex characters")))
    }
}

/// `set_attr(tag, name, value)`.
pub fn set_attr(tag: &str, name: &str, value: &str) -> Result<String> {
    plain_name(name)?;
    let head = format!("{name}=\"");
    for (k, c) in tag.char_indices() {
        if !py::is_space(c) {
            continue;
        }
        let v0 = k + c.len_utf8() + head.len();
        if tag[k + c.len_utf8()..].starts_with(&head)
            && let Some(q) = tag[v0..].find('"')
        {
            return Ok(format!("{}{}{}", &tag[..v0], esc(value), &tag[v0 + q..]));
        }
    }
    // re.match(r"<\w+", tag)
    let mut chars = tag.char_indices();
    if chars.next().map(|(_, c)| c) != Some('<') {
        return Err(Error::Py("AttributeError: 'NoneType' object has no attribute 'end'".into()));
    }
    let mut end = 1;
    for (k, c) in chars {
        if py::is_word(c) {
            end = k + c.len_utf8();
        } else {
            break;
        }
    }
    if end == 1 {
        return Err(Error::Py("AttributeError: 'NoneType' object has no attribute 'end'".into()));
    }
    Ok(format!("{} {name}=\"{}\"{}", &tag[..end], esc(value), &tag[end..]))
}

// ---------------------------------------------------------------------------------------------------------------
// Smartlists and the playlist tree
// ---------------------------------------------------------------------------------------------------------------

/// `query_term(genre)`.
pub fn query_term(genre: &str) -> String {
    let mut best: Option<&str> = None;
    for p in genre.split(['&', '|', '"', '(', ')', '!', '%', '$']) {
        let p = py::strip(p);
        if !p.is_empty() && best.is_none_or(|b| p.chars().count() > b.chars().count()) {
            best = Some(p);
        }
    }
    best.unwrap_or(genre).to_string()
}

fn lower(s: &str) -> String {
    crate::py::lower(s)
}

/// `smartlist_query(genre, all_genres)`.
pub fn smartlist_query(genre: &str, all: &[String]) -> String {
    let term = query_term(genre);
    let tl = lower(&term);
    let mut q = format!("$GENRE % \"{term}\"");
    let mut sorted: Vec<&String> = all.iter().collect();
    sorted.sort();
    let mut excluded: Vec<String> = Vec::new();
    for other in sorted {
        let ot = query_term(other);
        let ol = lower(&ot);
        if other != genre && lower(other).contains(&tl) && ol != tl && !excluded.contains(&ol) {
            excluded.push(ol);
            q.push_str(&format!(" & $GENRE !% \"{ot}\""));
        }
    }
    q
}

pub fn uuid5_hex(name: &str) -> String {
    let mut h = sha1_smol::Sha1::new();
    h.update(&UUID_NS);
    h.update(name.as_bytes());
    let mut b: [u8; 16] = h.digest().bytes()[..16].try_into().unwrap();
    b[6] = (b[6] & 0x0f) | 0x50;
    b[8] = (b[8] & 0x3f) | 0x80;
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `smartlist_folder(genres, folder)`, with `rules` = the names of analysis.dj_rules().
pub fn smartlist_folder(genres: &[String], rules: &[String], folder: &str) -> String {
    let mut universe: Vec<String> = genres.iter().chain(rules).cloned().collect();
    universe.sort();
    universe.dedup();
    let mut order: Vec<&String> = genres.iter().collect();
    order.sort_by_cached_key(|g| lower(g));
    let mut nodes = String::new();
    for g in &order {
        nodes.push_str(&format!(
            "<NODE TYPE=\"SMARTLIST\" NAME=\"{}\"><SMARTLIST UUID=\"{}\"><SEARCH_EXPRESSION VERSION=\"1\" QUERY=\"{}\"></SEARCH_EXPRESSION>\n</SMARTLIST>\n</NODE>\n",
            esc(g),
            uuid5_hex(&lower(g)),
            esc(&smartlist_query(g, &universe))
        ));
    }
    format!("<NODE TYPE=\"FOLDER\" NAME=\"{}\"><SUBNODES COUNT=\"{}\">{nodes}</SUBNODES>\n</NODE>\n", esc(folder), order.len())
}

/// `_node_span(text, start)`: the end of the NODE element starting at `start`.
pub fn node_span(t: &str, start: usize) -> Result<usize> {
    let b = t.as_bytes();
    let mut depth: i64 = 0;
    let mut i = start;
    // re.finditer(r"<NODE\b[^>]*?(/?)>|</NODE>", text, start)
    while let Some(k) = t[i..].find('<') {
        let p = i + k;
        let tok = if t[p..].starts_with("</NODE>") {
            depth -= 1;
            Some(p + 7)
        } else if t[p..].starts_with("<NODE") && py::boundary_at(t, p + 5) {
            match t[p + 5..].find('>') {
                Some(q) => {
                    let q = p + 5 + q;
                    if !(q > p + 5 && b[q - 1] == b'/') {
                        depth += 1;
                    }
                    Some(q + 1)
                }
                None => None,
            }
        } else {
            None
        };
        match tok {
            Some(end) => {
                if depth == 0 {
                    return Ok(if b.get(end) == Some(&b'\n') { end + 1 } else { end });
                }
                i = end;
            }
            None => i = p + 1,
        }
    }
    Err(Error::Py("ValueError: unbalanced NODE elements".into()))
}

/// A `<SUBNODES COUNT="(\d+)">` match: (start, end, count).
type Sub = (usize, usize, i128);

/// `\d+` then `">` at `i`: (end, value).
fn count_at(t: &str, i: usize) -> Option<(usize, i128)> {
    let mut j = i;
    let mut v: i128 = 0;
    for c in t[i..].chars() {
        match py::decimal(c) {
            Some(d) => {
                v = v.saturating_mul(10).saturating_add(d as i128);
                j += c.len_utf8();
            }
            None => break,
        }
    }
    (j > i && t[j..].starts_with("\">")).then_some((j + 2, v))
}

/// `SUBNODES_RE.search(text, pos, endpos)`.
fn search_sub(t: &str, pos: usize, endpos: usize) -> Option<Sub> {
    let w = &t[..endpos];
    let mut at = pos;
    while let Some(k) = w[at..].find("<SUBNODES COUNT=\"") {
        let s = at + k;
        if let Some((e, v)) = count_at(w, s + 17) {
            return Some((s, e, v));
        }
        at = s + 1;
    }
    None
}

const ROOT_HEAD: &str = "<NODE TYPE=\"FOLDER\" NAME=\"$ROOT\">";

/// `ROOT_RE.search(text)`: (start, end, count).
fn search_root(t: &str) -> Option<Sub> {
    let mut at = 0;
    while let Some(k) = t[at..].find(ROOT_HEAD) {
        let s = at + k;
        let mut j = s + ROOT_HEAD.len();
        for c in t[j..].chars() {
            if py::is_space(c) {
                j += c.len_utf8();
            } else {
                break;
            }
        }
        if t[j..].starts_with("<SUBNODES COUNT=\"")
            && let Some((e, v)) = count_at(t, j + 17)
        {
            return Some((s, e, v));
        }
        at = s + 1;
    }
    None
}

/// `_parent_subnodes(text, i)`.
fn parent_subnodes(t: &str, i: usize) -> Result<Option<Sub>> {
    let Some(m) = search_root(t) else { return Ok(None) };
    let mut sub = search_sub(t, m.0, t.len()).expect("ROOT_RE matched a SUBNODES");
    let mut folder_end = node_span(t, m.0)?;
    let mut j = sub.1;
    while let Some(k) = t[j..].find("<NODE ") {
        j += k;
        if j >= folder_end {
            break;
        }
        if j == i {
            return Ok(Some(sub));
        }
        let end = node_span(t, j)?;
        if j < i && i < end {
            match search_sub(t, j, end) {
                Some(s) => sub = s,
                None => return Ok(None),
            }
            j = sub.1;
            folder_end = end;
            continue;
        }
        j = end;
    }
    Ok(None)
}

fn folder_head(folder: &str) -> String {
    format!("<NODE TYPE=\"FOLDER\" NAME=\"{}\">", esc(folder))
}

/// `remove_root_folder(text, folder)`.
pub fn remove_root_folder(t: &str, folder: &str) -> Result<(String, Option<String>)> {
    let Some(i) = t.find(&folder_head(folder)) else { return Ok((t.to_string(), None)) };
    let end = node_span(t, i)?;
    let node = t[i..end].to_string();
    let parent = parent_subnodes(t, i)?;
    let mut out = format!("{}{}", &t[..i], &t[end..]);
    if let Some((s, e, n)) = parent {
        out = format!("{}<SUBNODES COUNT=\"{}\">{}", &out[..s], (n - 1).max(0), &out[e..]);
    }
    Ok((out, Some(node)))
}

/// `swap_root_folder(text, folder, node)`.
pub fn swap_root_folder(t: &str, folder: &str, node: &str) -> Result<(String, Option<String>)> {
    let Some(i) = t.find(&folder_head(folder)) else { return Ok((t.to_string(), None)) };
    let end = node_span(t, i)?;
    Ok((format!("{}{node}{}", &t[..i], &t[end..]), Some(t[i..end].to_string())))
}

/// `insert_root_node(text, node)`.
pub fn insert_root_node(t: &str, node: &str) -> Result<String> {
    if let Some((s, e, n)) = search_root(t) {
        let m = &t[s..e];
        let g1 = &m[m.rfind("COUNT=\"").unwrap() + 7..m.len() - 2];
        let head = m.replace(&format!("COUNT=\"{g1}\""), &format!("COUNT=\"{}\"", n.saturating_add(1)));
        return Ok(format!("{}{head}{node}{}", &t[..s], &t[e..]));
    }
    let block = format!("<PLAYLISTS><NODE TYPE=\"FOLDER\" NAME=\"$ROOT\"><SUBNODES COUNT=\"1\">{node}</SUBNODES>\n</NODE>\n</PLAYLISTS>\n");
    let stripped = block.trim_end_matches('\n');
    if t.contains("<PLAYLISTS></PLAYLISTS>") {
        return Ok(t.replacen("<PLAYLISTS></PLAYLISTS>", stripped, 1));
    }
    if t.contains("<PLAYLISTS/>") || t.contains("<PLAYLISTS />") {
        // re.sub(r"<PLAYLISTS\s*/>", ..., count=1), the node put in as it is: Python read it as a template, so a
        // backslash in a playlist's name raised re.error (or "\1", "\n" changed the text; docs/notes/bugs.md, 15-8)
        let mut at = 0;
        while let Some(k) = t[at..].find("<PLAYLISTS") {
            let s = at + k;
            let mut j = s + 10;
            for c in t[j..].chars() {
                if py::is_space(c) {
                    j += c.len_utf8();
                } else {
                    break;
                }
            }
            if t[j..].starts_with("/>") {
                return Ok(format!("{}{stripped}{}", &t[..s], &t[j + 2..]));
            }
            at = s + 1;
        }
    }
    let idx = py::bound(t, t.find("<INDEXING").or_else(|| t.rfind("</NML>")));
    Ok(format!("{}{block}{}", &t[..idx], &t[idx..]))
}

/// `install_smartlists(text, genres, folder)`.
pub fn install_smartlists(t: &str, genres: &[String], rules: &[String], folder: &str) -> Result<(String, bool)> {
    let (t, old) = remove_root_folder(t, folder)?;
    Ok((insert_root_node(&t, &smartlist_folder(genres, rules, folder))?, old.is_some()))
}

// ---------------------------------------------------------------------------------------------------------------
// Entry stamps
// ---------------------------------------------------------------------------------------------------------------

/// `entry_stamp(entry)`.
pub fn entry_stamp(entry: &str) -> Option<String> {
    let a = match_tag(entry, "ENTRY").map(|e| attrs(&entry[..e])).unwrap_or_default();
    Some(format!("{} {}", get(&a, "MODIFIED_DATE")?, get(&a, "MODIFIED_TIME")?))
}

/// `set_entry_stamp(entry, stamp)`.
pub fn set_entry_stamp(entry: &str, stamp: Option<&str>) -> Result<String> {
    let Some(e) = match_tag(entry, "ENTRY") else { return Ok(entry.to_string()) };
    let tag = &entry[..e];
    let new = match stamp {
        None => {
            // re.sub(r'\sMODIFIED_(?:DATE|TIME)="[^"]*"', "", tag)
            let mut out = String::new();
            let mut i = 0;
            let mut last = 0;
            while i < tag.len() {
                let c = tag[i..].chars().next().unwrap();
                let n = i + c.len_utf8();
                if py::is_space(c)
                    && (tag[n..].starts_with("MODIFIED_DATE=\"") || tag[n..].starts_with("MODIFIED_TIME=\""))
                    && let Some(q) = tag[n + 15..].find('"')
                {
                    out.push_str(&tag[last..i]);
                    i = n + 15 + q + 1;
                    last = i;
                    continue;
                }
                i = n;
            }
            out.push_str(&tag[last..]);
            out
        }
        Some(s) => {
            let parts: Vec<&str> = s.split(' ').collect();
            if parts.len() != 2 {
                return Err(Error::Py(format!("ValueError: {} values to unpack (expected 2)",
                                             if parts.len() > 2 { "too many" } else { "not enough" })));
            }
            set_attr(&set_attr(tag, "MODIFIED_DATE", parts[0])?, "MODIFIED_TIME", parts[1])?
        }
    };
    Ok(new + &entry[e..])
}

/// `os.path.getmtime(path)` as CPython makes it.
fn st_mtime(meta: &std::fs::Metadata) -> f64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.mtime() as f64 + meta.mtime_nsec() as f64 * 1e-9
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let t = meta.last_write_time() as i64;
        let nsec = (t % 10_000_000) * 100;
        let sec = t / 10_000_000 - 11_644_473_600;
        sec as f64 + nsec as f64 * 1e-9
    }
}

/// `file_stamp(path)`: the mtime as Traktor writes MODIFIED_DATE / MODIFIED_TIME (time.gmtime floors it).
pub fn file_stamp(path: &str) -> Option<String> {
    let t = st_mtime(&std::fs::metadata(path).ok()?).floor() as i64;
    let (days, secs) = (t.div_euclid(86400), t.rem_euclid(86400));
    // civil_from_days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    Some(format!("{y}/{m}/{d} {secs}"))
}

// ---------------------------------------------------------------------------------------------------------------
// Reads
// ---------------------------------------------------------------------------------------------------------------

/// `text[c0:c1]` of `text.find("<COLLECTION")`, `text.find("</COLLECTION>")`.
fn collection_part(t: &str) -> &str {
    let a = py::bound(t, t.find("<COLLECTION"));
    let b = py::bound(t, t.find("</COLLECTION>"));
    py::slice(t, a, b)
}

/// `collection_tracks`'s list (unsorted: the binding sorts it as Paths) and the missing count.
pub fn collection_tracks(path: &Path, exts: &[String]) -> Result<(Vec<String>, usize)> {
    let text = read_text(path)?;
    let mut files: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut missing = 0;
    for loc in findall_tags(collection_part(&text), "LOCATION") {
        let cands = location_paths(&attrs(loc));
        if cands.iter().any(|c| c.contains("/TraktorContent/")) {
            continue;
        }
        let Some(found) = cands.into_iter().find(|c| Path::new(c).is_file()) else {
            missing += 1;
            continue;
        };
        if exts.iter().any(|e| *e == py::splitext_ext(&found).to_lowercase()) && seen.insert(found.clone()) {
            files.push(found);
        }
    }
    Ok((files, missing))
}

fn camelot(v: i128) -> String {
    if v >= 12 { format!("{}A", CAMELOT_MINOR[(v - 12) as usize]) } else { format!("{}B", CAMELOT_MAJOR[v as usize]) }
}

/// `int(s)` where s.isdigit() already holds.
fn digit_int(s: &str) -> Result<i128> {
    py::int(s).ok_or_else(|| Error::Py(format!("ValueError: invalid literal for int() with base 10: {s:?}")))
}

/// The Camelot key of a MUSICAL_KEY VALUE (`kv.isdigit() and int(kv) < 24`).
fn key_camelot(kv: &str) -> Result<Option<String>> {
    if py::isdigit(kv) {
        let v = digit_int(kv)?;
        if v < 24 {
            return Ok(Some(camelot(v)));
        }
    }
    Ok(None)
}

pub type TrackInfo = Vec<(String, (Option<f64>, Option<String>))>;

/// `track_info(nml)` of the collection at `path`.
pub fn track_info(path: &Path) -> Result<TrackInfo> {
    let text = read_text(path)?;
    let mut out: TrackInfo = Vec::new();
    let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for entry in entries(collection_part(&text)) {
        let Some((l0, l1)) = search_tag(entry, "LOCATION", 0) else { continue };
        let bpm = search_tag(entry, "TEMPO", 0).and_then(|(s, e)| get(&attrs(&entry[s..e]), "BPM").map(str::to_string));
        let kv = search_tag(entry, "MUSICAL_KEY", 0).and_then(|(s, e)| get(&attrs(&entry[s..e]), "VALUE").map(str::to_string));
        let bpm = bpm.filter(|b| !b.is_empty()).and_then(|b| py::float(&b));
        let cam = match kv.as_deref() {
            Some(k) if !k.is_empty() => key_camelot(k)?,
            _ => None,
        };
        let bpm_true = bpm.is_some_and(|b| b != 0.0);
        if bpm_true || cam.is_some() {
            let val = (bpm.filter(|&b| bpm_true && b > 0.0), cam);
            for p in location_paths(&attrs(&entry[l0..l1])) {
                match index.get(&p) {
                    Some(&k) => out[k] = (p, val.clone()),
                    None => {
                        index.insert(p.clone(), out.len());
                        out.push((p, val.clone()));
                    }
                }
            }
        }
    }
    Ok(out)
}

pub struct Track {
    pub colour: Option<i128>,
    pub camelot: Option<String>,
    pub genre: Option<String>,
    pub comment: Option<String>,
}

/// `read_track(path, nml)` of the collection at `nml`.
pub fn read_track(target: &str, nml: &Path) -> Result<Option<Track>> {
    let text = read_text(nml)?;
    for entry in entries(collection_part(&text)) {
        let Some((l0, l1)) = search_tag(entry, "LOCATION", 0) else { continue };
        if !location_paths(&attrs(&entry[l0..l1])).iter().any(|p| p == target) {
            continue;
        }
        let info = search_tag(entry, "INFO", 0).map(|(s, e)| attrs(&entry[s..e])).unwrap_or_default();
        let kv = search_tag(entry, "MUSICAL_KEY", 0)
            .and_then(|(s, e)| get(&attrs(&entry[s..e]), "VALUE").map(str::to_string))
            .unwrap_or_default();
        let cam = key_camelot(&kv)?;
        let c = get(&info, "COLOR").unwrap_or("");
        let colour = if py::isdigit(c) {
            let v = digit_int(c)?;
            (1..=7).contains(&v).then_some(v)
        } else {
            None
        };
        return Ok(Some(Track {
            colour,
            camelot: cam,
            genre: get(&info, "GENRE").map(str::to_string),
            comment: get(&info, "COMMENT").map(str::to_string),
        }));
    }
    Ok(None)
}

fn parse_file(path: &Path) -> Result<Doc> {
    Ok(xml::parse(&std::fs::read(path)?)?)
}

fn collection_el(d: &Doc) -> Result<usize> {
    d.find(d.root, "COLLECTION")
        .ok_or_else(|| Error::Py("AttributeError: 'NoneType' object has no attribute 'iter'".into()))
}

/// A value of track_meta's dicts.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Str(String),
    Float(f64),
    Int(i64),
}

/// `_num(v, scale)`.
fn num(v: Option<&str>, scale: f64) -> Option<f64> {
    match v {
        None | Some("") => None,
        Some(s) => py::float(s).map(|x| x / scale),
    }
}

/// `_date(v)`: "2025/8/16" as "2025-08-16".
fn date(v: Option<&str>) -> Option<String> {
    let s = py::strip(v.unwrap_or(""));
    let parts: Vec<&str> = s.split('/').collect();
    if parts.len() != 3 {
        return None;
    }
    let digits = |p: &str, lo: usize, hi: usize| {
        let n = p.chars().count();
        (lo <= n && n <= hi && p.chars().all(|c| py::decimal(c).is_some())).then(|| py::int(p).unwrap())
    };
    let y = digits(parts[0], 4, 4)?;
    let m = digits(parts[1], 1, 2)?;
    let d = digits(parts[2], 1, 2)?;
    let _ = y;
    Some(format!("{}-{m:02}-{d:02}", parts[0]))
}

pub type Meta = Vec<(&'static str, Val)>;

/// `track_meta(nml)` of the collection at `path`.
pub fn track_meta(path: &Path) -> Result<Vec<(String, Meta)>> {
    let d = parse_file(path)?;
    let mut out: Vec<(String, Meta)> = Vec::new();
    let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for e in d.iter(collection_el(&d)?, "ENTRY") {
        let Some(loc) = d.find(e, "LOCATION") else { continue };
        let el = &d.els[e];
        let i = d.find(e, "INFO").map(|x| &d.els[x]);
        let ig = |k: &str| i.and_then(|x| x.get(k));
        let al = d.find(e, "ALBUM").map(|x| &d.els[x]);
        let rank = num(ig("RANKING"), 1.0);
        let rating = match rank {
            Some(r) if r != 0.0 => match py::round(r / 51.0).map_err(Error::Py)? {
                Some(v) => Some(Val::Int(v)),
                None => return Err(Error::Unsupported("a rating past i64".into())),
            },
            _ => None,
        };
        let s = |v: Option<&str>| v.map(|x| Val::Str(x.to_string()));
        let f = |v: Option<f64>| v.map(Val::Float);
        let fields: [(&'static str, Option<Val>); 19] = [
            ("artist", s(el.get("ARTIST"))),
            ("title", s(el.get("TITLE"))),
            ("album", s(al.and_then(|a| a.get("TITLE")))),
            ("track_no", f(num(al.and_then(|a| a.get("TRACK")), 1.0))),
            ("genre", s(ig("GENRE"))),
            ("label", s(ig("LABEL"))),
            ("remixer", s(ig("REMIXER"))),
            ("producer", s(ig("PRODUCER"))),
            ("mix", s(ig("MIX"))),
            ("comment", s(ig("COMMENT"))),
            ("comment2", s(ig("RATING"))),
            ("catalog", s(ig("CATALOG_NO"))),
            ("rating", rating),
            ("plays", f(num(ig("PLAYCOUNT"), 1.0))),
            ("last_played", date(ig("LAST_PLAYED")).map(Val::Str)),
            ("added", date(ig("IMPORT_DATE")).map(Val::Str)),
            ("released", date(ig("RELEASE_DATE")).map(Val::Str)),
            ("bitrate", f(num(ig("BITRATE"), 1000.0))),
            ("size_mb", f(num(ig("FILESIZE"), 1024.0))),
        ];
        let m: Meta = fields
            .into_iter()
            .filter_map(|(k, v)| match v {
                Some(Val::Str(x)) if x.is_empty() => None,
                Some(v) => Some((k, v)),
                None => None,
            })
            .collect();
        let la: Attrs = d.els[loc].attrs.clone();
        for p in location_paths(&la) {
            match index.get(&p) {
                Some(&k) => out[k].1 = m.clone(),
                None => {
                    index.insert(p.clone(), out.len());
                    out.push((p, m.clone()));
                }
            }
        }
    }
    Ok(out)
}

/// `_collection_files(root)`: {VOLUME+DIR+FILE: (the file on disk, its INFO attributes)}, in dict order.
fn collection_files(d: &Doc, exts: &[String]) -> Result<Vec<(String, (String, Attrs))>> {
    let mut out: Vec<(String, (String, Attrs))> = Vec::new();
    let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for e in d.iter(collection_el(d)?, "ENTRY") {
        let Some(loc) = d.find(e, "LOCATION") else { continue };
        let la = &d.els[loc].attrs;
        let Some(found) = location_paths(la).into_iter().find(|c| Path::new(c).is_file()) else { continue };
        let ext = py::splitext_ext(&found).to_lowercase();
        if !exts.contains(&ext) || found.contains("/TraktorContent/") {
            continue;
        }
        let info = d.find(e, "INFO").map(|x| d.els[x].attrs.clone()).unwrap_or_default();
        let key = format!("{}{}{}", get(la, "VOLUME").unwrap_or(""), get(la, "DIR").unwrap_or(""), get(la, "FILE").unwrap_or(""));
        match index.get(&key) {
            Some(&k) => out[k].1 = (found, info),
            None => {
                index.insert(key.clone(), out.len());
                out.push((key, (found, info)));
            }
        }
    }
    Ok(out)
}

pub struct Playlist {
    pub path: String,
    pub name: String,
    pub files: Vec<String>,
}

/// `playlists(nml)` of the collection at `path`.
pub fn playlists(path: &Path, exts: &[String]) -> Result<Vec<Playlist>> {
    let d = parse_file(path)?;
    let files: std::collections::HashMap<String, String> =
        collection_files(&d, exts)?.into_iter().map(|(k, (f, _))| (k, f)).collect();
    let mut out = Vec::new();
    fn walk(d: &Doc, node: usize, path: &mut Vec<String>, files: &std::collections::HashMap<String, String>, out: &mut Vec<Playlist>) {
        let Some(subs) = d.find(node, "SUBNODES") else { return };
        for child in d.findall(subs, "NODE") {
            let c = &d.els[child];
            let name = c.get("NAME").unwrap_or("").to_string();
            let ty = c.get("TYPE");
            if ty == Some("FOLDER") && !OWN_FOLDERS.contains(&name.as_str()) {
                path.push(name);
                walk(d, child, path, files, out);
                path.pop();
            } else if ty == Some("PLAYLIST") && !TRAKTOR_LISTS.contains(&name.as_str()) {
                let Some(pl) = d.find(child, "PLAYLIST") else { continue };
                let mut found: Vec<String> = Vec::new();
                for pk in d.iter(pl, "PRIMARYKEY") {
                    if let Some(f) = files.get(d.els[pk].get("KEY").unwrap_or("")).filter(|f| !found.contains(f)) {
                        found.push(f.clone());
                    }
                }
                if !found.is_empty() {
                    let mut full = path.clone();
                    full.push(name.clone());
                    out.push(Playlist { path: full.join(" / "), name, files: found });
                }
            }
        }
    }
    // root.find("PLAYLISTS/NODE")
    let top = d.findall(d.root, "PLAYLISTS").find_map(|p| d.find(p, "NODE"));
    if let Some(top) = top {
        walk(&d, top, &mut Vec::new(), &files, &mut out);
    }
    Ok(out)
}

/// `genre_field(nml)` of the collection at `path`: (sorted (genre, sorted unique files), multi).
pub fn genre_field(path: &Path, exts: &[String]) -> Result<(Vec<(String, Vec<String>)>, usize)> {
    let d = parse_file(path)?;
    let mut genres: Vec<(String, Vec<String>)> = Vec::new();
    let mut multi = 0;
    for (_, (file, info)) in collection_files(&d, exts)? {
        let g = py::strip(get(&info, "GENRE").unwrap_or("")).to_string();
        if g.is_empty() {
            continue;
        }
        if g.contains(';') || g.contains(',') || g.contains(" / ") {
            multi += 1;
            continue;
        }
        match genres.iter_mut().find(|(n, _)| *n == g) {
            Some(e) => e.1.push(file),
            None => genres.push((g, vec![file])),
        }
    }
    genres.sort_by(|a, b| a.0.cmp(&b.0));
    for (_, v) in &mut genres {
        v.sort();
        v.dedup();
    }
    Ok((genres, multi))
}

// ---------------------------------------------------------------------------------------------------------------
// The collection's version
// ---------------------------------------------------------------------------------------------------------------

/// `_folder_version(folder)`: `re.search(r"Traktor\D*(\d+(?:\.\d+)*)", folder)`.
pub fn folder_version(folder: &str) -> Option<Vec<u128>> {
    let k = folder.find("Traktor")?;
    let rest = &folder[k + 7..];
    let s = rest.char_indices().find(|&(_, c)| py::decimal(c).is_some())?.0;
    let mut parts = vec![0u128];
    let mut dot = false;
    for c in rest[s..].chars() {
        match py::decimal(c) {
            Some(d) => {
                if dot {
                    parts.push(0);
                    dot = false;
                }
                let l = parts.last_mut().unwrap();
                *l = l.saturating_mul(10).saturating_add(d as u128);
            }
            None if c == '.' && !dot => dot = true,
            None => break,
        }
    }
    Some(parts)
}

pub struct Version {
    pub traktor: Option<String>,
    pub format: Option<String>,
    pub untested: Option<&'static str>,
}

/// `collection_version(path)`.
pub fn collection_version(path: &Path) -> Version {
    let head = std::fs::File::open(path)
        .and_then(|f| {
            use std::io::Read;
            let mut b = Vec::new();
            f.take(4096).read_to_end(&mut b)?;
            Ok(b)
        })
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    // re.search(r'<NML\s+VERSION="([^"]*)"', head)
    let mut fmt = None;
    let mut at = 0;
    while let Some(k) = head[at..].find("<NML") {
        let s = at + k + 4;
        let mut j = s;
        for c in head[s..].chars() {
            if py::is_space(c) {
                j += c.len_utf8();
            } else {
                break;
            }
        }
        if j > s
            && head[j..].starts_with("VERSION=\"")
            && let Some(q) = head[j + 9..].find('"')
        {
            fmt = Some(head[j + 9..j + 9 + q].to_string());
            break;
        }
        at = s - 3;
    }
    let parent = path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let app = folder_version(&parent);
    let untested = if !fmt.as_deref().is_some_and(|f| TESTED_FORMATS.contains(&f)) {
        Some("format")
    } else if app.as_ref().is_some_and(|a| a.as_slice() > TESTED_TRAKTOR.as_slice()) {
        Some("newer")
    } else {
        None
    };
    let traktor = app.map(|a| a.iter().map(|x| x.to_string()).collect::<Vec<_>>().join("."));
    Version { traktor, format: fmt, untested }
}

#[cfg(test)]
mod tests {
    /// A playlist whose name has a backslash, put into a collection with no playlist tree yet ("<PLAYLISTS />"): as
    /// it is (Python's re.sub took it as a template and raised re.error; stage 15-8's goldens found it).
    #[test]
    fn backslash_node_goes_in_as_it_is() {
        let t = "<NML>\n<PLAYLISTS />\n</NML>\n";
        let got = super::insert_root_node(t, "<NODE NAME=\"a\\1 b\\s\"/>\n").unwrap();
        assert_eq!(got, "<NML>\n<PLAYLISTS><NODE TYPE=\"FOLDER\" NAME=\"$ROOT\"><SUBNODES COUNT=\"1\"><NODE NAME=\"a\\1 b\\s\"/>\n</SUBNODES>\n</NODE>\n</PLAYLISTS>\n</NML>\n");
    }

    use super::*;

    #[test]
    fn text_helpers() {
        let a = attrs("<LOCATION DIR=\"/:Users/:me/:\" FILE=\"a &amp; b.mp3\" VOLUME=\"Macintosh HD\" x=\"1\" x=\"2\">");
        assert_eq!(get(&a, "FILE"), Some("a & b.mp3"));
        assert_eq!(get(&a, "x"), Some("2"));
        assert_eq!(location_paths(&a), vec!["/Users/me/a & b.mp3", "/Volumes/Macintosh HD/Users/me/a & b.mp3"]);
        assert_eq!(set_attr("<INFO A=\"1\">", "A", "<2>").unwrap(), "<INFO A=\"&lt;2&gt;\">");
        assert_eq!(set_attr("<INFO A=\"1\">", "B", "x").unwrap(), "<INFO B=\"x\" A=\"1\">");
        assert_eq!(query_term("Melodic House & Techno"), "Melodic House");
        let t = "<A><NODE TYPE=\"FOLDER\" NAME=\"$ROOT\"><SUBNODES COUNT=\"1\"><NODE TYPE=\"FOLDER\" NAME=\"x\"><SUBNODES COUNT=\"0\"></SUBNODES>\n</NODE>\n</SUBNODES>\n</NODE>\n</A>";
        let (r, n) = remove_root_folder(t, "x").unwrap();
        assert!(n.is_some());
        assert!(r.contains("<SUBNODES COUNT=\"0\"></SUBNODES>\n</NODE>"));
        assert_eq!(folder_version("Traktor 4.5.0 copy"), Some(vec![4, 5, 0]));
        assert_eq!(set_entry_stamp("<ENTRY MODIFIED_DATE=\"1\" MODIFIED_TIME=\"2\" A=\"b\"></ENTRY>", None).unwrap(),
                   "<ENTRY A=\"b\"></ENTRY>");
    }

    #[test]
    fn track_meta_fields() {
        // tests/test_rekordbox.py's test_traktor_track_meta: every optional field, dates as YYYY-MM-DD
        let d = std::env::temp_dir().join(format!("tk-meta-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let nml = d.join("collection.nml");
        std::fs::write(&nml, "<?xml version=\"1.0\" encoding=\"UTF-8\"?><NML VERSION=\"19\"><COLLECTION ENTRIES=\"1\">\
            <ENTRY TITLE=\"T\" ARTIST=\"A\"><LOCATION DIR=\"/:m/:\" FILE=\"a.mp3\" VOLUME=\"\" />\
            <ALBUM TRACK=\"2\" TITLE=\"Rel\" /><INFO BITRATE=\"320000\" GENRE=\"Techno\" LABEL=\"Lab\" COMMENT=\"c1\" \
            RATING=\"c2\" PLAYCOUNT=\"26\" RANKING=\"204\" IMPORT_DATE=\"2025/8/16\" LAST_PLAYED=\"2026/11/3\" \
            RELEASE_DATE=\"2025/1/1\" FILESIZE=\"2048\" /></ENTRY></COLLECTION></NML>").unwrap();
        let m = track_meta(&nml).unwrap();
        let _ = std::fs::remove_dir_all(&d);
        let s = |v: &str| Val::Str(v.into());
        let mut want = vec![("artist", s("A")), ("title", s("T")), ("album", s("Rel")), ("track_no", Val::Float(2.0)),
                            ("genre", s("Techno")), ("label", s("Lab")), ("comment", s("c1")), ("comment2", s("c2")),
                            ("rating", Val::Int(4)), ("plays", Val::Float(26.0)), ("last_played", s("2026-11-03")),
                            ("added", s("2025-08-16")), ("released", s("2025-01-01")), ("bitrate", Val::Float(320.0)),
                            ("size_mb", Val::Float(2.0))];
        want.sort_by(|a, b| a.0.cmp(b.0));
        assert!(!m.is_empty());
        for (_, v) in m {
            let mut v = v;
            v.sort_by(|a, b| a.0.cmp(b.0));
            assert_eq!(v, want);
        }
    }
}

#[cfg(test)]
mod tests_paths {
    //! tests/test_paths.py's windows_location and mac_location_unchanged (docs/RUST-tests.md, 15-7e2).
    use super::*;

    fn loc(kv: &[(&str, &str)]) -> Attrs {
        kv.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    /// As Windows Traktor Pro 4 writes them (seen 2026-11-02).
    #[test]
    fn windows_location() {
        let l = loc(&[("DIR", "/:Users/:me/:Music/:Traktor/:Tracks/:Beatport/:"), ("FILE", "Café - Été & Co.mp3"),
                      ("VOLUME", "C:"), ("VOLUMEID", "f21b7ddb")]);
        assert_eq!(location_paths(&l), ["C:\\Users\\me\\Music\\Traktor\\Tracks\\Beatport\\Café - Été & Co.mp3"]);
    }

    #[test]
    fn mac_location_unchanged() {
        let l = loc(&[("DIR", "/:Users/:me/:Music/:"), ("FILE", "x.mp3"), ("VOLUME", "Macintosh HD")]);
        assert_eq!(location_paths(&l), ["/Users/me/Music/x.mp3", "/Volumes/Macintosh HD/Users/me/Music/x.mp3"]);
        let l = loc(&[("DIR", "/:DJ/:"), ("FILE", "x.mp3"), ("VOLUME", "USB")]);
        assert_eq!(location_paths(&l), ["/DJ/x.mp3", "/Volumes/USB/DJ/x.mp3"]);
    }
}
