//! rekordbox.py's write basics (docs/RUST.md stage 10b-1): a write session on master.db that leaves the tables as
//! pyrekordbox 0.5.0 leaves them (its registry: one USN step per tracked change, `rb_local_usn` and `updated_at` on
//! every row a step touches, agentRegistry's localUpdateCount; playlist Seq shifts, cascades, new IDs and UUIDs),
//! masterPlaylists6.xml as its MasterPlaylistXml saves it (ElementTree, then minidom's toprettyxml), backup and undo.
//! The writers' logic stays in Python: their `change(master)` runs on this session through a small stand-in for
//! pyrekordbox's MasterDatabase. The clock and the ID source are passed in, so both sides can be made to agree.
//!
//! Errors: `Unsupported` (found while opening, before anything is written: Python runs pyrekordbox instead) and `Py`
//! ("ValueError: ..." where pyrekordbox raises the same).

use crate::rekordbox::{self as rb, Val};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum WErr {
    Unsupported(String),
    Py(String),
}

pub type WRes<T> = Result<T, WErr>;

fn un<E: std::fmt::Display>(x: E) -> WErr {
    WErr::Unsupported(x.to_string())
}

fn sq(x: rusqlite::Error) -> WErr {
    WErr::Py(format!("RuntimeError: {x}"))
}

fn val_err(m: String) -> WErr {
    WErr::Py(format!("ValueError: {m}"))
}

// ---- IDs ---------------------------------------------------------------------------------------------------------

/// The ID source: the OS (secrets / uuid4), or rekordbox._Ids's splitmix64 stream from a seed.
pub enum Ids {
    Os,
    Seeded(u64),
}

impl Ids {
    fn next(&mut self) -> u64 {
        match self {
            Ids::Os => {
                let mut b = [0u8; 8];
                getrandom::fill(&mut b).expect("the OS's random source");
                u64::from_le_bytes(b)
            }
            Ids::Seeded(s) => {
                *s = s.wrapping_add(0x9E3779B97F4A7C15);
                let mut z = *s;
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
                z ^ (z >> 31)
            }
        }
    }

    pub fn token_bytes(&mut self, n: usize) -> Vec<u8> {
        let mut out = vec![];
        while out.len() < n {
            out.extend_from_slice(&self.next().to_le_bytes());
        }
        out.truncate(n);
        out
    }

    /// str(uuid.UUID(bytes=..., version=4)).
    pub fn uuid4(&mut self) -> String {
        let mut b = self.token_bytes(16);
        b[6] = (b[6] & 0x0f) | 0x40;
        b[8] = (b[8] & 0x3f) | 0x80;
        let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
        format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
    }
}

// ---- time --------------------------------------------------------------------------------------------------------

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (m <= 2) as i64, m, d)
}

/// A moment: seconds since the epoch (UTC) and microseconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    pub secs: i64,
    pub us: i64,
}

impl Moment {
    /// pyrekordbox's datetime_to_str: "YYYY-MM-DD HH:MM:SS.mmm +00:00" (the microseconds cut to milliseconds).
    pub fn db(&self) -> String {
        let (y, mo, d) = civil_from_days(self.secs.div_euclid(86400));
        let s = self.secs.rem_euclid(86400);
        format!("{y:04}-{mo:02}-{d:02} {:02}:{:02}:{:02}.{:03} +00:00", s / 3600, s / 60 % 60, s % 60, self.us / 1000)
    }

    /// int(dt.timestamp() * 1000) of the naive local datetime: (whole seconds + us / 1e6) * 1000, cut.
    pub fn xml_ms(&self) -> i64 {
        ((self.secs as f64 + self.us as f64 / 1e6) * 1000.0) as i64
    }

    fn total_us(&self) -> i128 {
        self.secs as i128 * 1_000_000 + self.us as i128
    }
}

fn digits(s: &str, n: usize) -> Option<i64> {
    (s.len() == n && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

/// datetime.fromisoformat on the forms Rekordbox writes: "YYYY-MM-DD[ T]HH:MM[:SS[.f{1,6}]]" and a zone of "+HH:MM",
/// "-HH:MM" or "Z" (without one, Python reads local time: not done here).
fn iso(s: &str) -> Option<Moment> {
    let s = s.strip_suffix('Z').map(|x| format!("{x}+00:00")).unwrap_or_else(|| s.to_string());
    if s.len() < 16 || !s.is_ascii() {
        return None;
    }
    let (date, rest) = s.split_at(10);
    let b = date.as_bytes();
    if b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let (y, mo, d) = (digits(&date[..4], 4)?, digits(&date[5..7], 2)?, digits(&date[8..], 2)?);
    let sep = rest.as_bytes()[0];
    if sep != b' ' && sep != b'T' {
        return None;
    }
    let rest = &rest[1..];
    let zi = rest.rfind(['+', '-'])?;
    let (time, zone) = rest.split_at(zi);
    let zb = zone.as_bytes();
    if zone.len() != 6 || zb[3] != b':' {
        return None;
    }
    let off = (digits(&zone[1..3], 2)? * 60 + digits(&zone[4..], 2)?) * 60 * if zb[0] == b'-' { -1 } else { 1 };
    let (hms, frac) = match time.split_once('.') {
        Some((a, f)) if (1..=6).contains(&f.len()) && f.bytes().all(|c| c.is_ascii_digit()) => {
            (a, format!("{f:0<6}").parse::<i64>().ok()?)
        }
        Some(_) => return None,
        None => (time, 0),
    };
    let p: Vec<&str> = hms.split(':').collect();
    let (h, mi, sec) = match p.as_slice() {
        [h, m] => (digits(h, 2)?, digits(m, 2)?, 0),
        [h, m, s] => (digits(h, 2)?, digits(m, 2)?, digits(s, 2)?),
        _ => return None,
    };
    if !(1..=12).contains(&mo) || d < 1 || d > 31 || h > 23 || mi > 59 || sec > 59 {
        return None;
    }
    let days_in = [31, if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30,
                   31, 30, 31][mo as usize - 1];
    if d > days_in {
        return None;
    }
    Some(Moment { secs: days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + sec - off, us: frac })
}

/// pyrekordbox's string_to_datetime, as a moment (it then goes to naive local time; compared and stamped here in
/// UTC, which only differs from Python in the hour a DST change repeats).
pub fn parse_rb_time(v: &str) -> Option<Moment> {
    if let Some(m) = iso(v) {
        return Some(m);
    }
    let chars: Vec<char> = v.chars().collect();
    if v.trim().chars().count() > 23 {
        let a: String = chars.iter().take(23).collect();
        let z: String = chars.iter().skip(23).take(7).collect();
        let z = z.trim();
        let z = if z == "Z" { "+00:00" } else { z };
        return iso(&format!("{}{}", a.trim(), z));
    }
    None
}

/// fromisoformat of a text with a zone (Moment, true) or without one (its wall time as if UTC, false).
fn iso_any(s: &str) -> Option<(Moment, bool)> {
    iso(s).map(|m| (m, true)).or_else(|| iso(&format!("{s}+00:00")).map(|m| (m, false)))
}

/// rekordbox._rb_datetime(value): pyrekordbox's string_to_datetime then `.astimezone().replace(tzinfo=None)`, as
/// local wall time ([y, m, d, H, M, S], microseconds). None where Python raises or reads a form `iso` doesn't take,
/// and for a zoneless time the clocks skip (Python's _mktime moves it): the caller hands those off.
pub fn rb_local(value: &str) -> Option<([i64; 6], i64)> {
    let value = match value.strip_suffix('Z') { Some(v) => format!("{v}+00:00"), None => value.to_string() };
    let got = iso_any(&value).or_else(|| {
        let st = crate::py::strip(&value);
        if st.chars().count() > 23 {
            let a: String = value.chars().take(23).collect();
            let z: String = value.chars().skip(23).take(7).collect();
            let z = crate::py::strip(&z);
            let z = if z == "Z" { "+00:00" } else { z };
            // assert re.match(r"^[+-]?\d{1,2}:\d{2}", tzinfo)
            let zb = z.trim_start_matches(['+', '-']);
            let d = zb.find(':')?;
            if !(1..=2).contains(&d) || !zb[..d].bytes().all(|b| b.is_ascii_digit())
                || zb.len() < d + 3 || !zb[d + 1..d + 3].bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            iso_any(&format!("{}{z}", crate::py::strip(&a)))
        } else {
            iso_any(st)
        }
    })?;
    let (m, zoned) = got;
    Some((wall(m.secs, zoned)?, m.us))
}

/// local wall time of a moment (zoned), or the zoneless wall time `secs` stands for if the clocks don't skip it
fn wall(secs: i64, zoned: bool) -> Option<[i64; 6]> {
    use crate::localtime as lt;
    if zoned {
        return lt::local(secs).as_ref().map(lt::fields);
    }
    let wall = lt::gm(secs)?;
    let mut tm = wall;
    tm.tm_isdst = -1;
    let back = lt::mktime(&mut tm);
    let again = if back == -1 { None } else { lt::local(back) }?;
    (lt::fields(&again) == lt::fields(&wall)).then(|| lt::fields(&wall))
}

// ---- masterPlaylists6.xml: ElementTree's tree, minidom's pretty print -----------------------------------------------

#[derive(Clone, Debug)]
pub struct El {
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub text: Option<String>,
    pub children: Vec<El>,
    pub tail: Option<String>,
}

impl El {
    pub fn attr(&self, k: &str) -> Option<&str> {
        self.attrs.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
    }

    fn set(&mut self, k: &str, v: String) {
        match self.attrs.iter_mut().find(|(a, _)| a == k) {
            Some(x) => x.1 = v,
            None => self.attrs.push((k.to_string(), v)),
        }
    }
}

/// XML's white space (S): what expat allows between attributes and calls ignorable between elements.
fn xml_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// XML's Char: what a character reference may name (expat: "reference to invalid character number").
fn xml_char(c: char) -> bool {
    matches!(c as u32, 0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF)
}

/// expat's reading of text or an attribute value: the five entities and character references; in an attribute,
/// tabs and line ends typed as such become spaces (references keep them).
fn unescape(s: &str, attr: bool) -> WRes<String> {
    let mut out = String::new();
    let mut rest = s;
    loop {
        let i = rest.find('&').unwrap_or(rest.len());
        for c in rest[..i].chars() {
            match c {
                '\t' | '\n' if attr => out.push(' '),
                '\t' | '\n' => out.push(c),
                c if (c as u32) < 0x20 || !xml_char(c) => return Err(un("a control character in masterPlaylists6.xml")),
                c => out.push(c),
            }
        }
        if i == rest.len() {
            return Ok(out);
        }
        let j = rest[i..].find(';').ok_or_else(|| un("a bare & in masterPlaylists6.xml"))? + i;
        let name = &rest[i + 1..j];
        out.push(match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let n = if let Some(h) = name.strip_prefix("#x") {
                    (!h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit())).then(|| u32::from_str_radix(h, 16).ok()).flatten()
                } else if let Some(d) = name.strip_prefix('#') {
                    (!d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())).then(|| d.parse().ok()).flatten()
                } else {
                    return Err(un(format!("an undefined entity &{name}; in masterPlaylists6.xml")));
                };
                n.and_then(char::from_u32).filter(|&c| xml_char(c))
                    .ok_or_else(|| un("a character reference to an invalid character in masterPlaylists6.xml"))?
            }
        });
        rest = &rest[j + 1..];
    }
}

/// An XML name as this file uses them (ASCII letters, digits, "_"); namespaced or other names: a message.
fn xml_name(t: &str) -> usize {
    t.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(t.len())
}

/// The playlist file as ElementTree reads it (expat): an XML declaration (UTF-8; another encoding only for ASCII
/// text), elements with attributes, comments and processing instructions dropped, white space between elements
/// (CDATA and references included) kept as text and tails. Text that isn't white space, a DOCTYPE, names outside
/// ASCII letters, digits and "_": a message.
pub fn parse_xml(data: &[u8]) -> WRes<El> {
    let s = std::str::from_utf8(data).map_err(|_| un("masterPlaylists6.xml isn't UTF-8"))?;
    let s = s.strip_prefix('\u{feff}').unwrap_or(s);
    let s = s.replace("\r\n", "\n").replace('\r', "\n"); // expat's line ends
    let mut p = s.as_str();
    if let Some(r) = p.strip_prefix("<?xml").filter(|r| r.starts_with(xml_ws)) {
        let end = r.find("?>").ok_or_else(|| un("declaration"))?;
        let decl = &r[..end];
        if let Some(k) = decl.find("encoding") {
            let v = decl[k + 8..].trim_start_matches(xml_ws).strip_prefix('=').map(|v| v.trim_start_matches(xml_ws));
            let enc = v.and_then(|v| {
                let q = v.chars().next().filter(|c| *c == '"' || *c == '\'')?;
                v[1..].find(q).map(|e| v[1..1 + e].to_ascii_lowercase().replace(['-', '_'], ""))
            }).ok_or_else(|| un("declaration"))?;
            if enc != "utf8" && !(s.is_ascii() && ["usascii", "ascii", "iso88591", "latin1"].contains(&enc.as_str())) {
                return Err(un(format!("masterPlaylists6.xml in encoding {enc}: not read here")));
            }
        }
        p = &r[end + 2..];
    }
    let mut stack: Vec<El> = vec![];
    let mut root: Option<El> = None;
    loop {
        let lt = p.find('<');
        let raw = &p[..lt.unwrap_or(p.len())];
        if !raw.is_empty() {
            if stack.is_empty() {
                if !raw.chars().all(xml_ws) {
                    return Err(un("text outside the root of masterPlaylists6.xml"));
                }
            } else {
                add_text(&mut stack, &unescape(raw, false)?)?;
            }
        }
        let Some(lt) = lt else { break };
        p = &p[lt..];
        if let Some(r) = p.strip_prefix("<!--") {
            let e = r.find("--").ok_or_else(|| un("unclosed comment"))?;
            if !r[e..].starts_with("-->") {
                return Err(un("-- in a comment in masterPlaylists6.xml"));
            }
            p = &r[e + 3..];
            continue;
        }
        if let Some(r) = p.strip_prefix("<?") {
            let e = r.find("?>").ok_or_else(|| un("unclosed processing instruction"))?;
            let n = xml_name(r);
            if n == 0 || r[..n].eq_ignore_ascii_case("xml") || !(n == e || r[n..].starts_with(xml_ws)) {
                return Err(un("a processing instruction expat refuses in masterPlaylists6.xml"));
            }
            p = &r[e + 2..];
            continue;
        }
        if let Some(r) = p.strip_prefix("<![CDATA[") {
            if stack.is_empty() {
                return Err(un("CDATA outside the root of masterPlaylists6.xml"));
            }
            let e = r.find("]]>").ok_or_else(|| un("unclosed CDATA"))?;
            if r[..e].chars().any(|c| (c as u32) < 0x20 && !xml_ws(c)) {
                return Err(un("a control character in masterPlaylists6.xml"));
            }
            add_text(&mut stack, &r[..e])?;
            p = &r[e + 3..];
            continue;
        }
        if p.starts_with("<!") {
            return Err(un("a DOCTYPE in masterPlaylists6.xml (ElementTree reads it; not here)"));
        }
        if root.is_some() {
            return Err(un("more after the root"));
        }
        if let Some(r) = p.strip_prefix("</") {
            let n = xml_name(r);
            let after = r[n..].trim_start_matches(xml_ws);
            if !after.starts_with('>') {
                return Err(un("end tag"));
            }
            let el = stack.pop().ok_or_else(|| un("stray end tag"))?;
            if el.tag != r[..n] {
                return Err(un("mismatched end tag"));
            }
            p = &after[1..];
            match stack.last_mut() {
                Some(top) => top.children.push(el),
                None => root = Some(el),
            }
            continue;
        }
        let r = &p[1..];
        let n = xml_name(r);
        if n == 0 || r.starts_with(|c: char| c.is_ascii_digit()) {
            return Err(un("element name"));
        }
        let mut el = El { tag: r[..n].to_string(), attrs: vec![], text: None, children: vec![], tail: None };
        let mut a = &r[n..];
        let empty = loop {
            let t = a.trim_start_matches(xml_ws);
            let spaced = t.len() < a.len();
            if let Some(t) = t.strip_prefix("/>") {
                a = t;
                break true;
            }
            if let Some(t) = t.strip_prefix('>') {
                a = t;
                break false;
            }
            let k = xml_name(t);
            if !spaced || k == 0 || t.starts_with(|c: char| c.is_ascii_digit()) {
                return Err(un("attribute"));
            }
            let key = &t[..k];
            let v = t[k..].trim_start_matches(xml_ws).strip_prefix('=').ok_or_else(|| un("attribute"))?.trim_start_matches(xml_ws);
            let q = v.chars().next().filter(|c| *c == '"' || *c == '\'').ok_or_else(|| un("attribute quote"))?;
            let end = v[1..].find(q).ok_or_else(|| un("attribute end"))? + 1;
            let raw = &v[1..end];
            if raw.contains('<') || el.attr(key).is_some() {
                return Err(un("attribute value"));
            }
            el.attrs.push((key.to_string(), unescape(raw, true)?));
            a = &v[end + 1..];
        };
        p = a;
        if empty {
            match stack.last_mut() {
                Some(top) => top.children.push(el),
                None => root = Some(el),
            }
        } else {
            stack.push(el);
        }
    }
    if !stack.is_empty() {
        return Err(un("unclosed element"));
    }
    root.ok_or_else(|| un("no root"))
}

/// TreeBuilder's data: joined into the open element's text, or its last child's tail. Only white space here.
fn add_text(stack: &mut [El], t: &str) -> WRes<()> {
    if !t.chars().all(|c| matches!(c, ' ' | '\t' | '\n')) {
        return Err(un("text in masterPlaylists6.xml"));
    }
    if t.is_empty() {
        return Ok(());
    }
    let top = stack.last_mut().expect("inside an element");
    let slot = match top.children.last_mut() {
        Some(c) => &mut c.tail,
        None => &mut top.text,
    };
    slot.get_or_insert_with(String::new).push_str(t);
    Ok(())
}

fn esc_data(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;").replace('>', "&gt;")
}

fn write_el(out: &mut String, el: &El, indent: &str) {
    out.push_str(indent);
    out.push('<');
    out.push_str(&el.tag);
    for (k, v) in &el.attrs {
        out.push_str(&format!(" {k}=\"{}\"", esc_data(v)));
    }
    // minidom's childNodes: the text, then each child and its tail (empty strings make no node)
    let mut nodes: Vec<Result<&El, &str>> = vec![];
    if let Some(t) = el.text.as_deref().filter(|t| !t.is_empty()) {
        nodes.push(Err(t));
    }
    for c in &el.children {
        nodes.push(Ok(c));
        if let Some(t) = c.tail.as_deref().filter(|t| !t.is_empty()) {
            nodes.push(Err(t));
        }
    }
    if nodes.is_empty() {
        out.push_str("/>\n");
        return;
    }
    out.push('>');
    if let [Err(t)] = nodes.as_slice() {
        out.push_str(&esc_data(t));
    } else {
        out.push('\n');
        let inner = format!("{indent}    ");
        for n in nodes {
            match n {
                Ok(c) => write_el(out, c, &inner),
                Err(t) => out.push_str(&format!("{inner}{}\n", esc_data(t))),
            }
        }
        out.push_str(indent);
    }
    out.push_str(&format!("</{}>\n", el.tag));
}

/// MasterPlaylistXml.to_string(): toprettyxml(indent 4 spaces, utf-8) with the blank lines dropped. Saved as UTF-8
/// everywhere (Python's open("w") used the locale's encoding: cp1252 on Windows, docs/notes/bugs.md).
pub fn xml_text(root: &El) -> String {
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    write_el(&mut s, root, "");
    // "\n".join(l for l in s.splitlines() if l.strip()): Python's line breaks and white space
    splitlines(&s).into_iter().filter(|l| !crate::py::strip(l).is_empty()).collect::<Vec<_>>().join("\n")
}

/// ElementTree.tostring's attribute escaping, then its us-ascii encoding (&#N; past ASCII).
fn et_attr(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\r' => o.push_str("&#13;"),
            '\n' => o.push_str("&#10;"),
            '\t' => o.push_str("&#09;"),
            c if (c as u32) < 128 => o.push(c),
            c => o.push_str(&format!("&#{};", c as u32)),
        }
    }
    o
}

/// A smart playlist's rules: (logical operator, automatic update, [(property, operator, unit, left, right)]), each
/// as str() makes it.
pub struct Smart {
    pub logical: String,
    pub auto: String,
    pub conds: Vec<[String; 5]>,
}

/// SmartList.to_xml() for a playlist ID.
pub fn smart_xml(id: i64, s: &Smart) -> String {
    let mut o = format!("<NODE Id=\"{}\" LogicalOperator=\"{}\" AutomaticUpdate=\"{}\"", id - (1i64 << 32),
                        et_attr(&s.logical), et_attr(&s.auto));
    if s.conds.is_empty() {
        return o + "/>";
    }
    o.push('>');
    for [p, op, unit, l, r] in &s.conds {
        o.push_str(&format!("<CONDITION PropertyName=\"{}\" Operator=\"{}\" ValueUnit=\"{}\" ValueLeft=\"{}\" ValueRight=\"{}\"/>",
                            et_attr(p), et_attr(op), et_attr(unit), et_attr(l), et_attr(r)));
    }
    o + "</NODE>"
}

fn hex_id(id: &str) -> WRes<String> {
    id.parse::<u128>().map(|n| format!("{n:X}")).map_err(|_| un("a playlist ID that isn't digits"))
}

// ---- the session -------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum T {
    Content,
    Genre,
    Playlist,
    Song,
    Cue,
}

impl T {
    fn name(self) -> &'static str {
        match self {
            T::Content => "djmdContent",
            T::Genre => "djmdGenre",
            T::Playlist => "djmdPlaylist",
            T::Song => "djmdSongPlaylist",
            T::Cue => "djmdCue",
        }
    }
}

type Key = (T, String);

/// One content row as the writers read it.
pub struct Content {
    pub id: String,
    pub path: Val,
    pub deleted: Val,
    pub color: Val,
    pub comment: Val,
    pub genre: Option<String>,
}

/// One playlist row: (ID, Seq, Name, Attribute, ParentID, SmartList).
pub struct Playlist {
    pub id: String,
    pub seq: Option<i64>,
    pub name: Val,
    pub attribute: i64,
    pub parent: Option<String>, // NULL in odd rows: pyrekordbox reads None
    pub smart: Val,
}

/// One djmdCue row as write_cues reads it: (ID, Kind, InMsec, OutMsec).
pub struct Cue {
    pub id: String,
    pub kind: Option<i64>,
    pub in_ms: Option<i64>,
    pub out_ms: Option<i64>,
}

/// The cue columns write_cues sets (`q.InMsec = ...`) and the ones a new cue may be given.
/// djmdContent's columns in pyrekordbox's model order: add_content's INSERT names them all (NULL where not given).
const CONTENT_COLS: [&str; 78] = ["ID", "FolderPath", "FileNameL", "FileNameS", "Title", "ArtistID", "AlbumID", "GenreID",
    "BPM", "Length", "TrackNo", "BitRate", "BitDepth", "Commnt", "FileType", "Rating", "ReleaseYear", "RemixerID", "LabelID",
    "OrgArtistID", "KeyID", "StockDate", "ColorID", "DJPlayCount", "ImagePath", "MasterDBID", "MasterSongID",
    "AnalysisDataPath", "SearchStr", "FileSize", "DiscNo", "ComposerID", "Subtitle", "SampleRate", "DisableQuantize",
    "Analysed", "ReleaseDate", "DateCreated", "ContentLink", "Tag", "ModifiedByRBM", "HotCueAutoLoad", "DeliveryControl",
    "DeliveryComment", "CueUpdated", "AnalysisUpdated", "TrackInfoUpdated", "Lyricist", "ISRC", "SamplerTrackInfo",
    "SamplerPlayOffset", "SamplerGain", "VideoAssociate", "LyricStatus", "ServiceID", "OrgFolderPath", "Reserved1",
    "Reserved2", "Reserved3", "Reserved4", "ExtInfo", "rb_file_id", "DeviceID", "rb_LocalFolderPath", "SrcID", "SrcTitle",
    "SrcArtistName", "SrcAlbumName", "SrcLength", "UUID", "rb_data_status", "rb_local_data_status", "rb_local_deleted",
    "rb_local_synced", "usn", "rb_local_usn", "created_at", "updated_at"];
/// pyrekordbox's FileType names (an IntEnum, looked up by the suffix in capitals).
const FILE_TYPES: [(&str, i64); 11] = [("INVALID", 0), ("MP3", 1), ("MP4", 3), ("M4A", 4), ("AAC", 4), ("FLAC", 5),
    ("ALAC", 6), ("WAV", 11), ("AIFF", 12), ("AIF", 12), ("VIDEO", 16)];
const CONTENT_SET: [&str; 6] = ["ColorID", "Commnt", "BPM", "FolderPath", "OrgFolderPath", "FileNameL"];

/// str(Path(p)) with pyrekordbox's to_posix_path around it: forward slashes, empty and "." parts dropped, a
/// trailing slash dropped, exactly two leading slashes kept (PurePosixPath's rules; Windows' drive rules aren't
/// here: there the path is spelled with forward slashes and normalized the same way).
pub fn posix_path(p: &str) -> String {
    let p = p.replace('\\', "/");
    let lead = if p.starts_with("//") && !p.starts_with("///") { "//" } else if p.starts_with('/') { "/" } else { "" };
    let parts: Vec<&str> = p.split('/').filter(|x| !x.is_empty() && *x != ".").collect();
    let out = format!("{lead}{}", parts.join("/"));
    if out.is_empty() { ".".into() } else { out }
}

/// PurePath.suffix of a name.
fn suffix(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => &name[i..],
        _ => "",
    }
}

const CUE_SET: [&str; 4] = ["InMsec", "OutMsec", "CueMicrosec", "Kind"];
const CUE_COLS: [&str; 21] = ["ID", "ContentID", "ContentUUID", "UUID", "InMsec", "OutMsec", "Kind", "Comment", "Color",
    "ColorTableIndex", "ActiveLoop", "BeatLoopSize", "CueMicrosec", "InFrame", "InMpegFrame", "InMpegAbs", "OutFrame",
    "OutMpegFrame", "OutMpegAbs", "InPointSeekInfo", "OutPointSeekInfo"];

pub struct Session {
    c: Connection,
    path: PathBuf,
    now: Moment,
    stamp: String,
    ids: Ids,
    xml: Option<(PathBuf, El)>,
    xml_changed: bool,
    steps: Vec<Vec<Key>>,
    dead: HashSet<Key>,
}

fn text_id(v: &Val, what: &str) -> WRes<String> {
    match v {
        Val::Text(t) => Ok(t.clone()),
        _ => Err(un(format!("{what} that isn't text"))),
    }
}

fn int_or_null(v: &Val, what: &str) -> WRes<Option<i64>> {
    match v {
        Val::Null => Ok(None),
        Val::Int(i) => Ok(Some(*i)),
        _ => Err(un(format!("{what} that isn't a whole number"))),
    }
}

fn xml_int(v: Option<&str>) -> bool {
    v.is_some_and(|s| { let s = s.strip_prefix('-').unwrap_or(s); !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) })
}

impl Session {
    /// Open master.db for a write and check everything the writers lean on reads the way Python reads it.
    pub fn open(path: &Path, now: Moment, ids: Ids) -> WRes<Session> {
        let c = rb::open(path, true).map_err(un)?;
        let xml_path = path.parent().unwrap_or(Path::new(".")).join("masterPlaylists6.xml");
        let xml = match std::fs::read(&xml_path) {
            Ok(b) => {
                let root = parse_xml(&b)?;
                let pls = root.children.iter().find(|e| e.tag == "PLAYLISTS").ok_or_else(|| un("no PLAYLISTS"))?;
                for n in &pls.children {
                    if !n.children.is_empty() || n.tag != "NODE"
                        || !["Attribute", "Timestamp", "Lib_Type", "CheckType"].iter().all(|k| xml_int(n.attr(k))) {
                        return Err(un("a playlist node pyrekordbox reads otherwise"));
                    }
                }
                if root.children.iter().filter(|e| e.tag == "PLAYLISTS").count() != 1 {
                    return Err(un("PLAYLISTS twice"));
                }
                Some((xml_path, root))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(un(e)),
        };
        for r in rb::rows(&c, "SELECT ID, Seq, Attribute, ParentID, updated_at FROM djmdPlaylist").map_err(un)? {
            let id = text_id(&r["ID"], "a playlist ID")?;
            hex_id(&id)?;
            int_or_null(&r["Seq"], "a playlist Seq")?;
            int_or_null(&r["Attribute"], "a playlist Attribute")?.ok_or_else(|| un("a playlist with no Attribute"))?;
            if !matches!(r["ParentID"], Val::Null) {
                let p = text_id(&r["ParentID"], "a ParentID")?;
                if p != "root" {
                    hex_id(&p)?;
                }
            }
            match &r["updated_at"] {
                Val::Text(t) if parse_rb_time(t).is_some() => {}
                _ => return Err(un("a playlist updated_at pyrekordbox reads otherwise")),
            }
        }
        for r in rb::rows(&c, "SELECT ID, PlaylistID, TrackNo FROM djmdSongPlaylist").map_err(un)? {
            text_id(&r["ID"], "a song ID")?;
            text_id(&r["PlaylistID"], "a song PlaylistID")?;
            int_or_null(&r["TrackNo"], "a TrackNo")?;
        }
        for r in rb::rows(&c, "SELECT ID FROM djmdContent").map_err(un)? {
            text_id(&r["ID"], "a content ID")?;
        }
        for r in rb::rows(&c, "SELECT ID, ContentID, InMsec, OutMsec, Kind FROM djmdCue").map_err(un)? {
            text_id(&r["ID"], "a cue ID")?;
            if !matches!(r["ContentID"], Val::Text(_) | Val::Null) {
                return Err(un("a cue ContentID that isn't text"));
            }
            for k in ["InMsec", "OutMsec", "Kind"] {
                int_or_null(&r[k], "a cue time or kind")?;
            }
        }
        for r in rb::rows(&c, "SELECT ID, Name FROM djmdGenre").map_err(un)? {
            text_id(&r["ID"], "a genre ID")?;
            if !matches!(r["Name"], Val::Text(_) | Val::Null) {
                return Err(un("a genre name that isn't text"));
            }
        }
        let usn: Val = c.query_row("SELECT int_1 FROM agentRegistry WHERE registry_id = 'localUpdateCount'", [],
                                   |r| Ok(Val::from_sql(r.get_ref(0)?)))
            .map_err(un)?;
        if !matches!(usn, Val::Int(_)) {
            return Err(un("localUpdateCount isn't a whole number"));
        }
        c.execute_batch("BEGIN").map_err(un)?;
        Ok(Session { c, path: path.to_path_buf(), now, stamp: now.db(), ids, xml, xml_changed: false, steps: vec![], dead: HashSet::new() })
    }

    fn step(&mut self, keys: Vec<Key>) {
        self.steps.push(keys);
    }

    /// The content rows, the genre's name joined in (`c.Genre.Name`; None with no genre row).
    pub fn contents(&self) -> WRes<Vec<Content>> {
        let mut st = self.c.prepare(
            "SELECT c.ID, c.FolderPath, c.rb_local_deleted, c.ColorID, c.Commnt, \
             (SELECT g.Name FROM djmdGenre g WHERE g.ID = c.GenreID ORDER BY g.rowid LIMIT 1), \
             (SELECT count(*) FROM djmdGenre g WHERE g.ID = c.GenreID) FROM djmdContent c ORDER BY c.rowid").map_err(sq)?;
        let rows = st.query_map([], |r| {
            Ok((Val::from_sql(r.get_ref(0)?), Val::from_sql(r.get_ref(1)?), Val::from_sql(r.get_ref(2)?),
                Val::from_sql(r.get_ref(3)?), Val::from_sql(r.get_ref(4)?), Val::from_sql(r.get_ref(5)?), r.get::<_, i64>(6)?))
        }).map_err(sq)?;
        let mut out = vec![];
        for r in rows {
            let (id, path, deleted, color, comment, gname, n) = r.map_err(sq)?;
            let genre = match gname { Val::Text(t) if n > 0 => Some(t), _ => None };
            out.push(Content { id: text_id(&id, "a content ID")?, path, deleted, color, comment, genre });
        }
        Ok(out)
    }

    /// (AnalysisDataPath, Length) of a content row: what the grid writers read off `c`.
    pub fn content_anlz(&self, id: &str) -> WRes<(Val, Val)> {
        self.c.query_row("SELECT AnalysisDataPath, Length FROM djmdContent WHERE ID = ?1", [id],
                         |r| Ok((Val::from_sql(r.get_ref(0)?), Val::from_sql(r.get_ref(1)?)))).map_err(sq)
    }

    /// `get_content(ID=id)`: (FolderPath, OrgFolderPath); pyrekordbox's .one() raises when there's no such row.
    pub fn content_paths(&self, id: &str) -> WRes<(Val, Val)> {
        self.c.query_row("SELECT FolderPath, OrgFolderPath FROM djmdContent WHERE ID = ?1", [id],
                         |r| Ok((Val::from_sql(r.get_ref(0)?), Val::from_sql(r.get_ref(1)?)))).optional().map_err(sq)?
            .ok_or_else(|| WErr::Py("NoResultFound: No row was found when one was required".into()))
    }

    /// pyrekordbox's add_content(path, Title=title), the new IDs as text (sync_tracks' generate_unused_id); `date`
    /// is the write's local date (DateCreated and StockDate). Returns the new ID; one step.
    pub fn add_content(&mut self, path: &str, title: &str, date: &str) -> WRes<String> {
        let fp = posix_path(path);
        let n: i64 = self.c.query_row("SELECT count(*) FROM djmdContent WHERE FolderPath IN (?1, ?2)",
                                      params![fp, fp.replace('/', "\\")], |r| r.get(0)).map_err(sq)?;
        if n > 0 {
            return Err(val_err(format!("Track with path '{fp}' already exists in database")));
        }
        let id = self.unused_id(T::Content)?;
        let file_id = self.unused_in(T::Content, "rb_file_id")?;
        let uuid = self.ids.uuid4();
        let mut st = self.c.prepare("SELECT rb_local_usn FROM djmdMenuItems WHERE Name = 'TRACK' LIMIT 2").map_err(sq)?;
        let links: Vec<Val> = st.query_map([], |r| Ok(Val::from_sql(r.get_ref(0)?))).map_err(sq)?
            .collect::<Result<_, _>>().map_err(sq)?;
        drop(st);
        let [link] = &links[..] else {
            return Err(WErr::Py(format!("{}: {} TRACK menu items, one was required",
                                        if links.is_empty() { "NoResultFound" } else { "MultipleResultsFound" }, links.len())));
        };
        let link = link.clone();
        let (device, master_db): (Val, Val) = self.c.query_row("SELECT ID, MasterDBID FROM djmdDevice LIMIT 1", [],
            |r| Ok((Val::from_sql(r.get_ref(0)?), Val::from_sql(r.get_ref(1)?)))).optional().map_err(sq)?
            .ok_or_else(|| WErr::Py("AttributeError: 'NoneType' object has no attribute 'ID'".into()))?;
        let name = fp.rsplit('/').next().unwrap_or("").to_string();
        let size = std::fs::metadata(path).map_err(io)?.len() as i64;
        let sfx = suffix(&name);
        let Some(&(_, ft)) = FILE_TYPES.iter().find(|(n, _)| *n == sfx.trim_start_matches('.').to_uppercase()) else {
            return Err(val_err(format!("Invalid file type: {sfx}")));
        };
        use rusqlite::types::Value as V;
        let t = |x: &str| V::Text(x.to_string());
        let mut vals: Vec<V> = vec![V::Null; CONTENT_COLS.len()];
        let at = |c: &str| CONTENT_COLS.iter().position(|x| *x == c).unwrap();
        for (c, v) in [("ID", t(&id)), ("FolderPath", t(&fp)), ("FileNameL", t(&name)), ("Title", t(title)),
                       ("FileType", V::Integer(ft)), ("StockDate", t(date)), ("MasterDBID", master_db.to_sql()),
                       ("MasterSongID", t(&id)), ("FileSize", V::Integer(size)), ("DateCreated", t(date)),
                       ("ContentLink", link.to_sql()), ("HotCueAutoLoad", t("on")), ("rb_file_id", t(&file_id)),
                       ("DeviceID", device.to_sql()), ("UUID", t(&uuid)), ("rb_data_status", V::Integer(0)),
                       ("rb_local_data_status", V::Integer(0)), ("rb_local_deleted", V::Integer(0)),
                       ("rb_local_synced", V::Integer(0)), ("created_at", t(&self.stamp)), ("updated_at", t(&self.stamp))] {
            vals[at(c)] = v;
        }
        let qs = (1..=vals.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(", ");
        self.c.execute(&format!("INSERT INTO djmdContent ({}) VALUES ({qs})", CONTENT_COLS.join(", ")),
                       rusqlite::params_from_iter(vals)).map_err(sq)?;
        self.step(vec![(T::Content, id.clone())]);
        Ok(id)
    }

    /// `c.ColorID = v` / `c.Commnt = v` / `c.BPM = v` / the path columns: one step.
    pub fn set_content(&mut self, id: &str, col: &str, v: &Val) -> WRes<()> {
        if !CONTENT_SET.contains(&col) {
            return Err(un(format!("setting {col}")));
        }
        self.c.execute(&format!("UPDATE djmdContent SET {col} = ?1 WHERE ID = ?2"), params![v.to_sql(), id]).map_err(sq)?;
        self.step(vec![(T::Content, id.to_string())]);
        Ok(())
    }

    /// `c.Genre = genre or None`: one step; None leaves GenreID as it is when it points at no genre row (there was
    /// nothing to unset, so SQLAlchemy writes nothing).
    pub fn set_genre(&mut self, id: &str, genre: Option<&str>) -> WRes<()> {
        match genre {
            Some(g) => { self.c.execute("UPDATE djmdContent SET GenreID = ?1 WHERE ID = ?2", params![g, id]).map_err(sq)?; }
            None => {
                self.c.execute("UPDATE djmdContent SET GenreID = NULL WHERE ID = ?1 AND EXISTS \
                                (SELECT 1 FROM djmdGenre g WHERE g.ID = djmdContent.GenreID)", params![id]).map_err(sq)?;
            }
        }
        self.step(vec![(T::Content, id.to_string())]);
        Ok(())
    }

    /// `get_genre(Name=name).first()`: its ID.
    pub fn genre_first(&self, name: &str) -> WRes<Option<String>> {
        let v: Option<Val> = self.c.query_row("SELECT ID FROM djmdGenre WHERE Name = ?1 LIMIT 1", [name],
                                              |r| Ok(Val::from_sql(r.get_ref(0)?))).optional().map_err(sq)?;
        v.map(|v| text_id(&v, "a genre ID")).transpose()
    }

    fn unused_id(&mut self, t: T) -> WRes<String> {
        self.unused_in(t, "ID")
    }

    fn unused_in(&mut self, t: T, col: &str) -> WRes<String> {
        for _ in 0..1_000_000 {
            let b = self.ids.token_bytes(4);
            let id = (((b[0] as u32) << 24) + ((b[1] as u32) << 16) + ((b[2] as u32) << 8) + b[3] as u32) >> 4;
            if id < 100 {
                continue;
            }
            let id = id.to_string();
            let used: bool = self.c.query_row(&format!("SELECT EXISTS (SELECT 1 FROM {} WHERE {col} = ?1)", t.name()), [&id],
                                              |r| r.get(0)).map_err(sq)?;
            if !used {
                return Ok(id);
            }
        }
        Err(val_err("Could not generate unused ID".into()))
    }

    /// generate_unused_id(table) for the tables the writers add to.
    pub fn unused_id_for(&mut self, table: &str) -> WRes<String> {
        match table {
            "djmdCue" => self.unused_id(T::Cue),
            "djmdGenre" => self.unused_id(T::Genre),
            _ => Err(un(format!("an ID for {table}"))),
        }
    }

    /// uuid4(), from the session's ID source (pyrekordbox's database.uuid4 on the Python side).
    pub fn uuid4(&mut self) -> String {
        self.ids.uuid4()
    }

    /// rekordbox._grids on this session's connection (it sees the changes made so far).
    pub fn grids(&self, ungridded: bool, norm: impl Fn(&str) -> String) -> WRes<Vec<(String, rb::Grid)>> {
        rb::grids_on(&self.c, &self.path, ungridded, norm).map_err(un)
    }

    /// get_cue(ContentID=id), in row order.
    pub fn cues(&self, content: &str) -> WRes<Vec<Cue>> {
        let mut st = self.c.prepare("SELECT ID, Kind, InMsec, OutMsec FROM djmdCue WHERE ContentID = ?1 ORDER BY rowid")
            .map_err(sq)?;
        let v = st.query_map([content], |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(sq)?
            .map(|x| x.map(|(id, kind, in_ms, out_ms)| Cue { id, kind, in_ms, out_ms }))
            .collect::<Result<Vec<_>, _>>().map_err(sq)?;
        Ok(v)
    }

    /// `q.InMsec = v` etc.: one step (also when the value is the same).
    pub fn set_cue(&mut self, id: &str, col: &str, v: &Val) -> WRes<()> {
        if !CUE_SET.contains(&col) {
            return Err(un(format!("setting a cue's {col}")));
        }
        self.c.execute(&format!("UPDATE djmdCue SET {col} = ?1 WHERE ID = ?2"), params![v.to_sql(), id]).map_err(sq)?;
        self.step(vec![(T::Cue, id.to_string())]);
        Ok(())
    }

    /// master.delete(cue): one step.
    pub fn delete_cue(&mut self, id: &str) -> WRes<()> {
        self.c.execute("DELETE FROM djmdCue WHERE ID = ?1", [id]).map_err(sq)?;
        self.dead.insert((T::Cue, id.to_string()));
        self.step(vec![(T::Cue, id.to_string())]);
        Ok(())
    }

    /// master.add(DjmdCue.create(**cols)): one step; the columns not given take the models' defaults.
    pub fn add_cue(&mut self, cols: &[(String, Val)]) -> WRes<()> {
        let mut names = vec![];
        let mut vals = vec![];
        for (k, v) in cols {
            if !CUE_COLS.contains(&k.as_str()) {
                return Err(un(format!("a new cue's {k}")));
            }
            names.push(k.clone());
            vals.push(v.to_sql());
        }
        let id = match cols.iter().find(|(k, _)| k == "ID") {
            Some((_, Val::Text(t))) => t.clone(),
            _ => return Err(un("a new cue without a text ID")),
        };
        for (k, v) in [("rb_data_status", 0), ("rb_local_data_status", 0), ("rb_local_deleted", 0), ("rb_local_synced", 0)] {
            names.push(k.into());
            vals.push(rusqlite::types::Value::Integer(v));
        }
        for k in ["created_at", "updated_at"] {
            names.push(k.into());
            vals.push(rusqlite::types::Value::Text(self.stamp.clone()));
        }
        let qs = (1..=names.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(", ");
        self.c.execute(&format!("INSERT INTO djmdCue ({}) VALUES ({qs})", names.join(", ")),
                       rusqlite::params_from_iter(vals)).map_err(sq)?;
        self.step(vec![(T::Cue, id)]);
        Ok(())
    }

    /// add_genre(name): its ID.
    pub fn add_genre(&mut self, name: &str) -> WRes<String> {
        let n: i64 = self.c.query_row("SELECT count(*) FROM djmdGenre WHERE Name = ?1", [name], |r| r.get(0)).map_err(sq)?;
        if n > 0 {
            return Err(val_err(format!("Genre '{name}' already exists in database")));
        }
        let id = self.unused_id(T::Genre)?;
        let uuid = self.ids.uuid4();
        self.c.execute("INSERT INTO djmdGenre (ID, Name, UUID, rb_data_status, rb_local_data_status, rb_local_deleted, \
                        rb_local_synced, usn, rb_local_usn, created_at, updated_at) VALUES (?1, ?2, ?3, 0, 0, 0, 0, NULL, \
                        NULL, ?4, ?4)", params![id, name, uuid, self.stamp]).map_err(sq)?;
        self.step(vec![(T::Genre, id.clone())]);
        Ok(id)
    }

    pub fn playlists(&self) -> WRes<Vec<Playlist>> {
        let rows = rb::rows(&self.c, "SELECT ID, Seq, Name, Attribute, ParentID, SmartList FROM djmdPlaylist ORDER BY rowid")
            .map_err(un)?;
        rows.into_iter().map(|r| {
            Ok(Playlist { id: text_id(&r["ID"], "a playlist ID")?, seq: int_or_null(&r["Seq"], "Seq")?, name: r["Name"].clone(),
                          attribute: int_or_null(&r["Attribute"], "Attribute")?.unwrap_or(0),
                          parent: match &r["ParentID"] {
                              Val::Null => None,
                              v => Some(text_id(v, "a ParentID")?),
                          }, smart: r["SmartList"].clone() })
        }).collect()
    }

    fn playlist(&self, id: &str) -> WRes<Playlist> {
        self.playlists()?.into_iter().find(|p| p.id == id).ok_or_else(|| val_err(format!("no playlist {id}")))
    }

    fn ids_where(&self, sql: &str, p: &[&dyn rusqlite::ToSql]) -> WRes<Vec<String>> {
        let mut st = self.c.prepare(sql).map_err(sq)?;
        let v = st.query_map(p, |r| r.get::<_, String>(0)).map_err(sq)?.collect::<Result<Vec<_>, _>>().map_err(sq)?;
        Ok(v)
    }

    fn xml_nodes(&mut self) -> Option<&mut El> {
        self.xml.as_mut().and_then(|(_, r)| r.children.iter_mut().find(|e| e.tag == "PLAYLISTS"))
    }

    /// _create_playlist: the new playlist's ID.
    pub fn create_playlist(&mut self, name: &str, parent: Option<&str>, seq: Option<i64>, attribute: i64,
                           smart: Option<&Smart>) -> WRes<String> {
        let id = self.unused_id(T::Playlist)?;
        let uuid = self.ids.uuid4();
        let smart_xml = smart.map(|s| smart_xml(id.parse().unwrap_or(0), s));
        let parent_id = match parent {
            None => "root".to_string(),
            Some(p) => {
                if self.playlist(p)?.attribute != 1 {
                    return Err(val_err("Parent is not a folder".into()));
                }
                p.to_string()
            }
        };
        let n: i64 = self.c.query_row("SELECT count(*) FROM djmdPlaylist WHERE ParentID = ?1", [&parent_id], |r| r.get(0))
            .map_err(sq)?;
        let (seq, at_end) = match seq {
            None => (n + 1, true),
            Some(s) if s < 1 => return Err(val_err("Sequence number must be greater than 0".into())),
            Some(s) if s > n + 1 => return Err(val_err(format!("Sequence number too high, parent contains {n} items"))),
            Some(s) => (s, false),
        };
        if !at_end {
            let moved = self.ids_where("SELECT ID FROM djmdPlaylist WHERE ParentID = ?1 AND Seq >= ?2", &[&parent_id, &seq])?;
            for m in moved {
                self.c.execute("UPDATE djmdPlaylist SET Seq = Seq + 1, updated_at = ?1 WHERE ID = ?2", params![self.stamp, m])
                    .map_err(sq)?;
                self.step(vec![(T::Playlist, m)]);
            }
        }
        self.c.execute("INSERT INTO djmdPlaylist (ID, Seq, Name, ImagePath, Attribute, ParentID, SmartList, UUID, \
                        rb_data_status, rb_local_data_status, rb_local_deleted, rb_local_synced, usn, rb_local_usn, created_at, \
                        updated_at) VALUES (?1, ?2, ?3, NULL, ?4, ?5, ?6, ?7, 0, 0, 0, 0, NULL, NULL, ?8, ?8)",
                       params![id, seq, name, attribute, parent_id, smart_xml, uuid, self.stamp]).map_err(sq)?;
        self.step(vec![(T::Playlist, id.clone())]); // on_create
        self.step(vec![(T::Playlist, id.clone())]); // then the Name
        let ms = self.now.xml_ms();
        let hex = hex_id(&id)?;
        let phex = if parent_id == "root" { "0".to_string() } else { hex_id(&parent_id)? };
        if let Some(pls) = self.xml_nodes() {
            if pls.children.iter().any(|e| e.attr("Id") == Some(hex.as_str())) {
                return Err(val_err(format!("Playlist with ID {id} ({hex}) exists.")));
            }
            pls.children.push(El { tag: "NODE".into(), attrs: vec![("Id".into(), hex), ("ParentId".into(), phex),
                ("Attribute".into(), attribute.to_string()), ("Timestamp".into(), ms.to_string()),
                ("Lib_Type".into(), "0".into()), ("CheckType".into(), "0".into())], text: None, children: vec![], tail: None });
            self.xml_changed = true;
        }
        Ok(id)
    }

    /// delete_playlist: its songs and everything under it go too.
    pub fn delete_playlist(&mut self, id: &str) -> WRes<()> {
        let pl = self.playlist(id)?;
        let mut moved = vec![];
        if let Some(seq) = pl.seq {
            let mut sib: Vec<(i64, String)> = {
                let mut st = self.c.prepare("SELECT Seq, ID FROM djmdPlaylist WHERE ParentID IS ?1 AND Seq > ?2 ORDER BY Seq")  // IS: SQLAlchemy's == None
                    .map_err(sq)?;
                let v = st.query_map(params![pl.parent, seq], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sq)?
                    .collect::<Result<Vec<_>, _>>().map_err(sq)?;
                v
            };
            sib.sort_by_key(|s| s.0);
            for (_, s) in sib {
                self.c.execute("UPDATE djmdPlaylist SET Seq = Seq - 1, updated_at = ?1 WHERE ID = ?2", params![self.stamp, s])
                    .map_err(sq)?;
                moved.push((T::Playlist, s));
            }
        }
        moved.push((T::Playlist, id.to_string()));
        let mut all = vec![];
        let mut level = vec![id.to_string()];
        while !level.is_empty() {
            let mut next = vec![];
            for c in level {
                next.extend(self.ids_where("SELECT ID FROM djmdPlaylist WHERE ParentID = ?1 ORDER BY rowid", &[&c])?);
                all.push(c);
            }
            level = next;
        }
        let hexes = all.iter().map(|p| hex_id(p)).collect::<WRes<Vec<_>>>()?;
        if let Some(pls) = self.xml_nodes() {
            // Rekordbox 7 leaves playlists out of the file: one that isn't there is skipped (pyrekordbox raised
            // "not found" and the whole write failed, docs/notes/bugs.md)
            let mut removed = false;
            for h in &hexes {
                if let Some(i) = pls.children.iter().position(|e| e.attr("Id") == Some(h.as_str())) {
                    pls.children.remove(i);
                    removed = true;
                }
            }
            self.xml_changed |= removed;
        }
        for p in &all {
            for s in self.ids_where("SELECT ID FROM djmdSongPlaylist WHERE PlaylistID = ?1", &[p])? {
                self.dead.insert((T::Song, s));
            }
            self.c.execute("DELETE FROM djmdSongPlaylist WHERE PlaylistID = ?1", [p]).map_err(sq)?;
            self.c.execute("DELETE FROM djmdPlaylist WHERE ID = ?1", [p]).map_err(sq)?;
            self.dead.insert((T::Playlist, p.clone()));
        }
        if all.len() > 1 {
            self.step(vec![]); // the folder's children: one more step, no rows
        }
        self.step(moved);
        Ok(())
    }

    /// add_to_playlist(playlist, content, track_no).
    pub fn add_to_playlist(&mut self, pl: &str, content: &str, track_no: Option<i64>) -> WRes<()> {
        if self.playlist(pl)?.attribute != 0 {
            return Err(val_err("Playlist must be a normal playlist".into()));
        }
        let uuid = self.ids.uuid4();
        let id = self.ids.uuid4();
        let n: i64 = self.c.query_row("SELECT count(*) FROM djmdSongPlaylist WHERE PlaylistID = ?1", [pl], |r| r.get(0))
            .map_err(sq)?;
        let (no, at_end) = match track_no {
            None => (n + 1, true),
            Some(t) if t < 1 => return Err(val_err("Track number must be greater than 0".into())),
            Some(t) if t > n + 1 => return Err(val_err(format!("Track number too high, parent contains {n} items"))),
            Some(t) => (t, false),
        };
        let mut moved = vec![];
        if !at_end {
            for s in self.ids_where("SELECT ID FROM djmdSongPlaylist WHERE PlaylistID = ?1 AND TrackNo >= ?2 ORDER BY TrackNo",
                                    &[&pl, &no])? {
                self.c.execute("UPDATE djmdSongPlaylist SET TrackNo = TrackNo + 1, updated_at = ?1 WHERE ID = ?2",
                               params![self.stamp, s]).map_err(sq)?;
                moved.push((T::Song, s));
            }
        }
        self.c.execute("INSERT INTO djmdSongPlaylist (ID, PlaylistID, ContentID, TrackNo, UUID, rb_data_status, \
                        rb_local_data_status, rb_local_deleted, rb_local_synced, usn, rb_local_usn, created_at, updated_at) \
                        VALUES (?1, ?2, ?3, ?4, ?5, 0, 0, 0, 0, NULL, NULL, ?6, ?6)",
                       params![id, pl, content, no, uuid, self.stamp]).map_err(sq)?;
        self.step(vec![(T::Song, id.clone())]);
        if !at_end {
            moved.push((T::Song, id));
            self.step(moved);
        }
        Ok(())
    }

    /// commit(): the USNs, the commit, then masterPlaylists6.xml in step with the playlists' updated_at.
    pub fn commit(mut self) -> WRes<()> {
        let mut usn: i64 = self.c.query_row("SELECT int_1 FROM agentRegistry WHERE registry_id = 'localUpdateCount'", [],
                                            |r| r.get(0)).map_err(sq)?;
        let start = usn;
        let mut last: HashMap<Key, i64> = HashMap::new();
        for s in &self.steps {
            usn += 1;
            for k in s {
                last.insert(k.clone(), usn);
            }
        }
        for ((t, id), u) in &last {
            if self.dead.contains(&(*t, id.clone())) {
                continue;
            }
            self.c.execute(&format!("UPDATE {} SET rb_local_usn = ?1, updated_at = ?2 WHERE ID = ?3", t.name()),
                           params![u, self.stamp, id]).map_err(sq)?;
        }
        if usn != start {
            self.c.execute("UPDATE agentRegistry SET int_1 = ?1, updated_at = ?2 WHERE registry_id = 'localUpdateCount'",
                           params![usn, self.stamp]).map_err(sq)?;
        }
        self.c.execute_batch("COMMIT").map_err(sq)?;
        if self.xml.is_none() {
            return Ok(());
        }
        let pls: Vec<(String, String)> = {
            let mut st = self.c.prepare("SELECT ID, updated_at FROM djmdPlaylist ORDER BY rowid").map_err(sq)?;
            let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sq)?.collect::<Result<Vec<_>, _>>().map_err(sq)?;
            v
        };
        let mut changed = self.xml_changed;
        let nodes = self.xml_nodes().expect("checked when opened");
        for (id, up) in pls {
            let at = parse_rb_time(&up).ok_or_else(|| val_err(format!("Invalid isoformat string: '{up}'")))?;
            let hex = hex_id(&id)?;
            if let Some(n) = nodes.children.iter_mut().find(|e| e.attr("Id") == Some(hex.as_str())) {
                let ts: i128 = n.attr("Timestamp").and_then(|t| t.parse().ok()).unwrap_or(0);
                if (at.total_us() - ts * 1000).abs() > 1_000_000 {
                    n.set("Timestamp", at.xml_ms().to_string());
                    changed = true;
                }
            }
        }
        if changed {
            let (p, root) = self.xml.as_ref().expect("checked above");
            let s = xml_text(root);
            std::fs::write(p, if cfg!(windows) { s.replace('\n', "\r\n") } else { s }).map_err(|e| WErr::Py(format!("OSError: {e}")))?;
        }
        Ok(())
    }
}

trait SqlVal {
    fn from_sql(v: rusqlite::types::ValueRef<'_>) -> Val;
}

impl SqlVal for Val {
    fn from_sql(v: rusqlite::types::ValueRef<'_>) -> Val {
        use rusqlite::types::ValueRef as V;
        match v {
            V::Null => Val::Null,
            V::Integer(i) => Val::Int(i),
            V::Real(f) => Val::Real(f),
            V::Text(t) => Val::Text(String::from_utf8_lossy(t).into_owned()),
            V::Blob(b) => Val::Blob(b.to_vec()),
        }
    }
}

impl Val {
    fn to_sql(&self) -> rusqlite::types::Value {
        use rusqlite::types::Value as V;
        match self {
            Val::Null => V::Null,
            Val::Int(i) => V::Integer(*i),
            Val::Real(f) => V::Real(*f),
            Val::Text(t) => V::Text(t.clone()),
            Val::Blob(b) => V::Blob(b.clone()),
        }
    }
}

// ---- backup and undo ---------------------------------------------------------------------------------------------

pub const SIDE_FILES: [&str; 3] = ["master.db-wal", "master.db-shm", "masterPlaylists6.xml"];
const SOURCE: &str = "source";
const WRITTEN: &str = "written-sha1";

fn exit(m: String) -> WErr {
    WErr::Py(format!("SystemExit: {m}"))
}

fn io(e: impl std::fmt::Display) -> WErr {
    WErr::Py(format!("OSError: {e}"))
}

fn resolved(p: &Path) -> WRes<String> {
    match crate::pathpy::canonical(p) {  // Python's str(path.resolve()): no \\?\ on Windows
        Some(r) => Ok(r.to_string_lossy().into_owned()),
        None => Ok(std::fs::canonicalize(p).map_err(io)?.to_string_lossy().into_owned()),
    }
}

/// rekordbox._backup_order: a backup's place in time, its stamp and then its "-n" (two writes within a second; a plain
/// name sort put X-10 before X-2), ".restored" or not.
pub fn backup_order(b: &Path) -> (String, u64, String) {
    let name = b.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let base = name.strip_suffix(".restored").unwrap_or(&name);
    let stamp_ok = |s: &str| s.len() == 15 && s.bytes().enumerate().all(|(i, c)| if i == 8 { c == b'-' } else { c.is_ascii_digit() });
    if base.len() >= 15 && base.is_char_boundary(15) && stamp_ok(&base[..15]) {
        let rest = &base[15..];
        if rest.is_empty() {
            return (base[..15].to_string(), 1, name.clone());
        }
        if let Some(n) = rest.strip_prefix('-').filter(|d| !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit()))
            && let Ok(n) = n.parse::<u64>()
        {
            return (base[..15].to_string(), n, name.clone());
        }
    }
    (name.clone(), 0, name)
}

/// _backups: this master.db's backups, oldest first (undone ones left out).
pub fn backups(path: &Path, dir: &Path) -> WRes<Vec<PathBuf>> {
    if !dir.is_dir() {
        return Ok(vec![]);
    }
    let me = resolved(path)?;
    let mut out = vec![];
    for e in std::fs::read_dir(dir).map_err(io)? {
        let b = e.map_err(io)?.path();
        let name = b.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if b.is_dir() && !name.ends_with(".restored") && b.join(SOURCE).is_file()
            && std::fs::read_to_string(b.join(SOURCE)).map_err(io)?.trim() == me {
            out.push(b);
        }
    }
    out.sort_by_cached_key(|b| backup_order(b));
    Ok(out)
}

/// backup: master.db and its side files into dir/<stamp>/, keeping the last `keep`.
pub fn backup(path: &Path, dir: &Path, stamp: &str, keep: usize) -> WRes<PathBuf> {
    std::fs::create_dir_all(dir).map_err(io)?;
    let (mut dest, mut n) = (dir.join(stamp), 1);
    while dest.exists() || dir.join(format!("{}.restored", dest.file_name().unwrap().to_string_lossy())).exists() {
        n += 1;
        dest = dir.join(format!("{stamp}-{n}"));
    }
    std::fs::create_dir(&dest).map_err(io)?;
    let folder = path.parent().unwrap_or(Path::new("."));
    for name in std::iter::once(rb_name(path)).chain(SIDE_FILES.iter().map(|s| s.to_string())) {
        if folder.join(&name).is_file() {
            crate::write::copy2(&folder.join(&name), &dest.join(&name)).map_err(|e| io(format!("{e:?}")))?;
        }
    }
    std::fs::write(dest.join(SOURCE), resolved(path)?).map_err(io)?;
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir).map_err(io)?.filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir()).collect();
    all.sort_by_cached_key(|b| backup_order(b));
    let cut = all.len().saturating_sub(keep);
    for old in &all[..cut] {
        std::fs::remove_dir_all(old).map_err(io)?;
    }
    Ok(dest)
}

fn rb_name(path: &Path) -> String {
    // DB_NAME: the backup always copies "master.db" from the folder
    let _ = path;
    "master.db".to_string()
}

/// The mark undo checks: master.db's sha1 as we left it.
pub fn mark_written(saved: &Path, path: &Path) -> WRes<()> {
    let h = crate::write::sha1_file(path).map_err(|e| io(format!("{e:?}")))?;
    std::fs::write(saved.join(WRITTEN), h).map_err(io)
}

/// rekordbox._save_anlz: after a committed grid write, the ANLZ files it changes copied into the backup's anlz/
/// (`<i><suffix>`, files.json = {copy: original} as json.dumps(indent=1) writes it), then written.
pub fn save_anlz(saved: &Path, files: &[(PathBuf, Vec<u8>)]) -> WRes<()> {
    let keep = saved.join("anlz");
    std::fs::create_dir(&keep).map_err(io)?;
    let mut names = vec![];
    for (i, (f, _)) in files.iter().enumerate() {
        let suffix = f.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        let name = format!("{i}{suffix}");
        crate::write::copy2(f, &keep.join(&name)).map_err(|e| io(format!("{e:?}")))?;
        names.push(format!(" {}: {}", store::pyjson::dumps(&store::pyjson::Json::Str(name)),
                           store::pyjson::dumps(&store::pyjson::Json::Str(f.to_string_lossy().into_owned()))));
    }
    let text = if names.is_empty() { "{}".to_string() } else { format!("{{\n{}\n}}", names.join(",\n")) };
    std::fs::write(keep.join("files.json"), text).map_err(io)?;
    for (f, data) in files {
        std::fs::write(f, data).map_err(io)?;
    }
    Ok(())
}

/// undo: the latest backup put back (its name), the ANLZ files a grid write changed first.
pub fn undo(path: &Path, dir: &Path, force: bool) -> WRes<PathBuf> {
    let all = backups(path, dir)?;
    let Some(latest) = all.last().cloned() else {
        return Err(exit(format!("No Puppi3's Track Analyzer backups of {} in {}", path.display(), dir.display())));
    };
    let lname = latest.file_name().unwrap().to_string_lossy().into_owned();
    let pname = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !force {
        let mark = latest.join(WRITTEN);
        if !mark.exists() {
            return Err(exit(format!("Can't check whether Rekordbox changed {pname} since backup {lname} was made. \
                                     Restoring would lose anything Rekordbox saved since then. Run again with --force to \
                                     restore anyway.")));
        }
        let h = crate::write::sha1_file(path).map_err(|e| io(format!("{e:?}")))?;
        if std::fs::read_to_string(&mark).map_err(io)?.trim() != h {
            return Err(exit(format!("{pname} has changed since Puppi3's Track Analyzer wrote it (Rekordbox saved plays, \
                                     cues or edits). Restoring backup {lname} would lose those. Run again with --force to \
                                     restore anyway.")));
        }
    }
    let anlz = latest.join("anlz");
    if anlz.join("files.json").is_file() {
        let text = std::fs::read_to_string(anlz.join("files.json")).map_err(io)?;
        let store::pyjson::Json::Object(kv) = store::pyjson::loads(&text).map_err(val_err)? else {
            return Err(val_err("anlz/files.json isn't an object".into()));
        };
        for (name, orig) in kv {
            let store::pyjson::Json::Str(orig) = orig else { return Err(val_err("anlz/files.json: a path that isn't text".into())) };
            crate::write::copy2(&anlz.join(name), Path::new(&orig)).map_err(|e| io(format!("{e:?}")))?;
        }
    }
    let folder = path.parent().unwrap_or(Path::new("."));
    let mut staged = vec![];
    for name in SIDE_FILES.iter().copied().chain(["master.db"]) {
        if latest.join(name).is_file() {
            let tmp = folder.join(format!("{name}.undo-tmp"));
            crate::write::copy2(&latest.join(name), &tmp).map_err(|e| io(format!("{e:?}")))?;
            staged.push((tmp, folder.join(name)));
        }
    }
    for name in SIDE_FILES {
        if name != "masterPlaylists6.xml" && !latest.join(name).is_file() && folder.join(name).exists() {
            std::fs::remove_file(folder.join(name)).map_err(io)?;
        }
    }
    for (tmp, dest) in staged {
        std::fs::rename(tmp, dest).map_err(io)?;
    }
    std::fs::rename(&latest, dir.join(format!("{lname}.restored"))).map_err(io)?;
    Ok(latest)
}

/// running_state's decision from the process list: True/False, None when it can't tell.
pub fn running_from(windows: bool, code: i64, stdout: &str) -> Option<bool> {
    if windows {
        let names: Vec<&str> = splitlines(stdout).into_iter().filter(|l| l.starts_with('"'))
            .map(|l| l.split("\",\"").next().unwrap_or("").trim_matches('"')).collect();
        if code != 0 || names.is_empty() {
            return None;
        }
        return Some(names.iter().any(|n| n.to_lowercase() == "rekordbox.exe"));
    }
    match code {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}

pub use crate::py::splitlines;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_xml_as_elementtree_reads_it() {
        // expected: pyrekordbox's pretty_xml(ET.fromstring(src)) (Python 3.11)
        let src = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<!-- made by hand -->\n<DJ_PLAYLISTS Version=\"1.0.0\">\n  \
                   <?app hint?>\n  <PRODUCT Name=\"rekordbox\" Company=\"Café &amp; Co\"/>\n  <PLAYLISTS><!-- x -->\n    \
                   <NODE Id=\"1\" Name=\"a&gt;b > c&#10;d\te\" Attribute=\"0\" Timestamp=\"1\" Lib_Type=\"0\" CheckType=\"0\"/>\n  \
                   </PLAYLISTS>\n</DJ_PLAYLISTS>\n<!-- after -->\n";
        let want = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<DJ_PLAYLISTS Version=\"1.0.0\">\n    <PRODUCT Name=\"rekordbox\" \
                    Company=\"Café &amp; Co\"/>\n    <PLAYLISTS>\n        <NODE Id=\"1\" Name=\"a&gt;b &gt; c\nd e\" Attribute=\"0\" \
                    Timestamp=\"1\" Lib_Type=\"0\" CheckType=\"0\"/>\n    </PLAYLISTS>\n</DJ_PLAYLISTS>";
        assert_eq!(xml_text(&parse_xml(src.as_bytes()).unwrap()), want);
        // what expat refuses (ParseError), and the DOCTYPE this reader leaves out: each a message
        for bad in ["<a>&nope;</a>", "<a b=\"&#0;\"/>", "<!DOCTYPE a><a/>", "<a><!-- x -- y --></a>", "<?xml version=\"1.0\"?><a/><?xml x?>"] {
            assert!(matches!(parse_xml(bad.as_bytes()), Err(WErr::Unsupported(m)) if !crate::is_gap(&m)), "{bad}");
        }
    }

    /// tests/test_sync.py: eleven writes within one second are X, X-2 ... X-11, and the latest is X-11 (a name sort
    /// put X-10 first and X-9 last, so undo restored the wrong one); the prune keeps the newest ten.
    #[test]
    fn backups_in_time_order() {
        let tmp = std::env::temp_dir().join(format!("rb-backups-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let db = tmp.join("rb").join("master.db");
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        std::fs::write(&db, "x").unwrap();
        let bk = tmp.join("bk");
        let made: Vec<String> = (0..11).map(|_| backup(&db, &bk, "20261130-120000", 10).unwrap())
            .map(|b| b.file_name().unwrap().to_string_lossy().into_owned()).collect();
        let want: Vec<String> = std::iter::once("20261130-120000".to_string())
            .chain((2..12).map(|n| format!("20261130-120000-{n}"))).collect();
        assert_eq!(made, want);
        let kept: Vec<String> = backups(&db, &bk).unwrap().iter()
            .map(|b| b.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(kept, want[1..]); // the oldest pruned
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
