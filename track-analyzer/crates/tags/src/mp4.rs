//! MP4 as mutagen's `mp4` package reads and writes it (`_atom.py`, `__init__.py`, `_as_entry.py`, `easymp4.py`):
//! the atom tree, MP4Tags (each ilst atom parsed by its name's parser, the ones that fail kept as raw bytes), the
//! save (ilst re-rendered in mutagen's item order, the free atom next to it as padding, the parents' sizes and the
//! stco/co64/tfhd offsets moved), MP4Info's length (with the sample entry parse, whose errors fail the load), and
//! the checks MP4Chapters makes on load.

use crate::id3::{default_padding, GENRES};
use crate::util::{self, sl};

/// An error of a file mutagen can't load or save.
type R<T> = Result<T, String>;

const CONTAINERS: [&[u8; 4]; 10] = [b"moov", b"udta", b"trak", b"mdia", b"meta", b"ilst", b"stbl", b"minf", b"moof", b"traf"];

#[derive(Clone, Debug)]
pub struct Atom {
    pub offset: i128,
    pub length: i128,
    pub name: [u8; 4],
    pub data_offset: i128,
    pub children: Option<Vec<Atom>>,
}

fn read_at(d: &[u8], pos: i128, n: i128) -> &[u8] {
    if n < 0 { sl(d, pos, d.len() as i128) } else { sl(d, pos, pos + n) }
}

fn be(b: &[u8]) -> u64 {
    util::be_uint(b)
}

impl Atom {
    /// Atom(fileobj, level) with the file position `pos`.
    fn parse(d: &[u8], pos: &mut i128, level: u32) -> R<Atom> {
        let offset = *pos;
        let h = read_at(d, *pos, 8);
        *pos += h.len() as i128;
        if h.len() < 8 {
            return Err("truncated data".into());
        }
        let mut length = i128::from(be(&h[..4]));
        let name: [u8; 4] = h[4..8].try_into().expect("4 bytes");
        let mut data_offset = offset + 8;
        if length == 1 {
            let q = read_at(d, *pos, 8);
            *pos += q.len() as i128;
            if q.len() < 8 {
                return Err("truncated data".into());
            }
            length = i128::from(be(q));
            data_offset += 8;
            if length < 16 {
                return Err("64 bit atom length can only be 16 and higher".into());
            }
        } else if length == 0 {
            if level != 0 {
                return Err("only a top-level atom can have zero length".into());
            }
            length = d.len() as i128 - offset;
            *pos = offset + 8;
        } else if length < 8 {
            return Err("atom length can only be 0, 1 or 8 and higher".into());
        }
        let children = if CONTAINERS.contains(&&name) {
            let mut c = Vec::new();
            if &name == b"meta" {
                *pos += 4;
            }
            while *pos < offset + length {
                c.push(Atom::parse(d, pos, level + 1)?);
            }
            Some(c)
        } else {
            *pos = offset + length;
            None
        };
        Ok(Atom { offset, length, name, data_offset, children })
    }

    pub fn datalength(&self) -> i128 {
        self.length - (self.data_offset - self.offset)
    }

    /// Atom.read: (all there, the data).
    pub fn read<'a>(&self, d: &'a [u8]) -> (bool, &'a [u8]) {
        let b = read_at(d, self.data_offset, self.datalength());
        (b.len() as i128 == self.datalength(), b)
    }

    fn child(&self, name: &[u8; 4]) -> Option<&Atom> {
        self.children.as_ref()?.iter().find(|c| &c.name == name)
    }

    /// atom[names]: None where a name is missing or an atom on the way isn't a container.
    fn get(&self, names: &[&[u8; 4]]) -> Option<&Atom> {
        names.iter().try_fold(self, |a, n| a.child(n))
    }

    /// findall(name, recursive=True), in mutagen's order.
    fn findall<'a>(&'a self, name: &[u8; 4], out: &mut Vec<&'a Atom>) {
        for c in self.children.iter().flatten() {
            if &c.name == name {
                out.push(c);
            }
            c.findall(name, out);
        }
    }
}

/// Atom.render.
pub fn render(name: &[u8], data: &[u8]) -> Vec<u8> {
    let size = data.len() as u64 + 8;
    let mut out = Vec::with_capacity(data.len() + 16);
    if size <= u64::from(u32::MAX) {
        out.extend_from_slice(&(size as u32).to_be_bytes());
        out.extend_from_slice(name);
    } else {
        out.extend_from_slice(&1u32.to_be_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(&(size + 8).to_be_bytes());
    }
    out.extend_from_slice(data);
    out
}

/// Atoms(fileobj): the top-level atoms.
pub fn atoms(d: &[u8]) -> R<Vec<Atom>> {
    let mut out = Vec::new();
    let mut pos = 0i128;
    while pos + 8 <= d.len() as i128 {
        out.push(Atom::parse(d, &mut pos, 0)?);
    }
    Ok(out)
}

/// Atoms.path(*names): every atom on the path, None where one is missing.
fn path<'a>(top: &'a [Atom], names: &[&[u8; 4]]) -> Option<Vec<&'a Atom>> {
    let mut out = vec![top.iter().find(|a| &a.name == names[0])?];
    for n in &names[1..] {
        let next = out.last().expect("one").child(n)?;
        out.push(next);
    }
    Some(out)
}

// ----------------------------------------------------------------------------------------------------------------
// Values
// ----------------------------------------------------------------------------------------------------------------

/// A freeform value: MP4FreeForm(data, dataformat, version), or (form None) the plain bytes an easy setter stores.
#[derive(Clone, Debug, PartialEq)]
pub struct Free {
    pub data: Vec<u8>,
    pub form: Option<(u32, u8)>,
}

/// An MP4Tags value, as the parser of its atom gives it.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Text(Vec<String>),
    Ints(Vec<i64>),
    Bool(bool),
    Pairs(Vec<(i64, i64)>),
    Covers(Vec<(Vec<u8>, u32)>),
    Free(Vec<Free>),
}

const TYPE_NAMES: &[(u32, &str)] = &[
    (0, "IMPLICIT"), (1, "UTF8"), (2, "UTF16"), (3, "SJIS"), (6, "HTML"), (7, "XML"), (8, "UUID"), (9, "ISRC"),
    (10, "MI3P"), (12, "GIF"), (13, "JPEG"), (14, "PNG"), (15, "URL"), (16, "DURATION"), (17, "DATETIME"),
    (18, "GENRES"), (21, "INTEGER"), (24, "RIAA_PA"), (25, "UPC"), (27, "BMP"),
];

/// repr(AtomDataType(v)).
fn type_repr(v: u32) -> String {
    match TYPE_NAMES.iter().find(|(n, _)| *n == v) {
        Some((n, name)) => format!("<AtomDataType.{name}: {n}>"),
        None => v.to_string(),
    }
}

fn list<T>(items: &[T], f: impl Fn(&T) -> String) -> String {
    format!("[{}]", items.iter().map(f).collect::<Vec<_>>().join(", "))
}

impl Val {
    /// Python's repr of the value (mutagen sorts the items by it).
    pub fn repr(&self) -> String {
        match self {
            Val::Text(v) => list(v, |s| util::py_repr_str(s)),
            Val::Ints(v) => list(v, |i| i.to_string()),
            Val::Bool(b) => if *b { "True" } else { "False" }.into(),
            Val::Pairs(v) => list(v, |(a, b)| format!("({a}, {b})")),
            Val::Covers(v) => list(v, |(d, f)| format!("MP4Cover({}, {})", util::py_repr_bytes(d), type_repr(*f))),
            Val::Free(v) => list(v, |f| match f.form {
                Some((fmt, _)) => format!("MP4FreeForm({}, {})", util::py_repr_bytes(&f.data), type_repr(fmt)),
                None => util::py_repr_bytes(&f.data),
            }),
        }
    }

    fn extend(&mut self, other: Val) {
        match (self, other) {
            (Val::Text(a), Val::Text(b)) => a.extend(b),
            (Val::Ints(a), Val::Ints(b)) => a.extend(b),
            (Val::Pairs(a), Val::Pairs(b)) => a.extend(b),
            (Val::Covers(a), Val::Covers(b)) => a.extend(b),
            (Val::Free(a), Val::Free(b)) => a.extend(b),
            (s, o) => *s = o, // not reached: each key has one parser
        }
    }

    /// `str(v[0])` of the value's list (None: empty, or not a list).
    pub fn first_str(&self) -> Option<String> {
        match self {
            Val::Text(v) => v.first().cloned(),
            Val::Ints(v) => v.first().map(|i| i.to_string()),
            Val::Pairs(v) => v.first().map(|(a, b)| format!("({a}, {b})")),
            Val::Covers(v) => v.first().map(|(d, _)| util::py_repr_bytes(d)),
            Val::Free(v) => v.first().map(|f| util::py_repr_bytes(&f.data)),
            Val::Bool(_) => None,
        }
    }
}

// ----------------------------------------------------------------------------------------------------------------
// Parsing the ilst atoms
// ----------------------------------------------------------------------------------------------------------------

/// MP4MetadataError (the atom is kept raw) or any other exception (the load fails).
enum PErr {
    Failed,
    Hard(String),
}

#[derive(Clone, Copy)]
enum P {
    Free,
    Pair,
    PairNoTrailing,
    Genre,
    Int(u8),
    Bool,
    Cover,
    Text(bool),
}

/// MP4Tags.__atoms: the parser and renderer of an atom name (None: text, not implicit).
fn kind(name: &[u8]) -> Option<P> {
    Some(match name {
        b"----" => P::Free,
        b"trkn" => P::Pair,
        b"disk" => P::PairNoTrailing,
        b"gnre" => P::Genre,
        b"plID" => P::Int(8),
        b"cnID" | b"geID" | b"atID" | b"sfID" | b"cmID" | b"tvsn" | b"tves" => P::Int(4),
        b"akID" | b"shwm" | b"stik" | b"hdvd" | b"rtng" => P::Int(1),
        b"tmpo" | b"\xa9mvi" | b"\xa9mvc" => P::Int(2),
        b"cpil" | b"pgap" | b"pcst" => P::Bool,
        b"covr" => P::Cover,
        b"purl" | b"egid" => P::Text(true),
        b"\xa9nam" | b"\xa9alb" | b"\xa9ART" | b"aART" | b"\xa9wrt" | b"\xa9day" | b"\xa9cmt" | b"desc" | b"purd"
        | b"\xa9grp" | b"\xa9gen" | b"\xa9lyr" | b"catg" | b"keyw" | b"\xa9too" | b"cprt" | b"soal" | b"soaa"
        | b"soar" | b"sonm" | b"soco" | b"sosn" | b"tvsh" => P::Text(true),
        _ => return None,
    })
}

/// The data atoms of an item (MP4Tags.__parse_data), each given to `f` as (version, flags, data).
fn parse_data(atom_len: i128, data: &[u8], mut f: impl FnMut(u8, u32, &[u8]) -> Result<(), PErr>) -> Result<(), PErr> {
    let mut pos = 0i128;
    while pos < atom_len - 8 {
        let head = sl(data, pos, pos + 12);
        if head.len() != 12 {
            return Err(PErr::Failed);
        }
        let length = i128::from(be(&head[..4]));
        if length < 1 {
            return Err(PErr::Failed);
        }
        if &head[4..8] != b"data" {
            return Err(PErr::Failed);
        }
        let chunk = sl(data, pos + 16, pos + length);
        if chunk.len() as i128 != length - 16 {
            return Err(PErr::Failed);
        }
        f(head[8], be(&head[9..12]) as u32, chunk)?;
        pos += length;
    }
    Ok(())
}

fn hard(m: &str) -> PErr {
    PErr::Hard(m.into())
}

/// The tags of an MP4 file (MP4Tags): items in dict order, and the atoms that failed to parse, raw.
#[derive(Clone, Debug, Default)]
pub struct Mp4Tags {
    pub items: Vec<(String, Val)>,
    pub failed: Vec<(String, Vec<Vec<u8>>)>,
}

impl Mp4Tags {
    pub fn get(&self, key: &str) -> Option<&Val> {
        self.items.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn contains(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// `tags[key] = value` (a key already there keeps its place).
    pub fn set(&mut self, key: &str, v: Val) {
        match self.items.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1 = v,
            None => self.items.push((key.to_string(), v)),
        }
    }

    pub fn del(&mut self, key: &str) {
        self.items.retain(|(k, _)| k != key);
    }

    fn add(&mut self, key: &str, v: Val) {
        match self.items.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1.extend(v),
            None => self.items.push((key.to_string(), v)),
        }
    }

    /// MP4Tags.load.
    fn load(ilst: &Atom, d: &[u8]) -> R<Mp4Tags> {
        let mut t = Mp4Tags::default();
        for atom in ilst.children.iter().flatten() {
            let (ok, data) = atom.read(d);
            if !ok {
                return Err("Not enough data".into());
            }
            match t.parse(atom, data) {
                Ok(()) => {}
                Err(PErr::Failed) => {
                    let key = util::latin1(&atom.name);
                    match t.failed.iter_mut().find(|(k, _)| *k == key) {
                        Some(slot) => slot.1.push(data.to_vec()),
                        None => t.failed.push((key, vec![data.to_vec()])),
                    }
                }
                Err(PErr::Hard(e)) => return Err(e),
            }
        }
        Ok(t)
    }

    fn parse(&mut self, atom: &Atom, data: &[u8]) -> Result<(), PErr> {
        let key = util::latin1(&atom.name);
        let len = atom.length;
        match kind(&atom.name) {
            Some(P::Free) => self.parse_freeform(atom, data),
            Some(P::Pair | P::PairNoTrailing) => {
                let mut v = Vec::new();
                parse_data(len, data, |_, _, d| {
                    let p = sl(d, 2, 6);
                    if p.len() != 4 {
                        return Err(hard("unpack requires a buffer of 4 bytes"));
                    }
                    v.push((be(&p[..2]) as i64, be(&p[2..]) as i64));
                    Ok(())
                })?;
                self.add(&key, Val::Pairs(v));
                Ok(())
            }
            Some(P::Genre) => {
                let mut v = Vec::new();
                parse_data(len, data, |_, _, d| {
                    if d.len() != 2 {
                        return Err(PErr::Failed);
                    }
                    let mut i = i64::from(i16::from_be_bytes([d[0], d[1]])) - 1;
                    if i < 0 {
                        i += GENRES.len() as i64; // Python's negative index
                    }
                    let g = usize::try_from(i).ok().and_then(|i| GENRES.get(i)).ok_or(PErr::Failed)?;
                    v.push(g.to_string());
                    Ok(())
                })?;
                self.add("\u{a9}gen", Val::Text(v));
                Ok(())
            }
            Some(P::Int(_)) => {
                let mut v = Vec::new();
                parse_data(len, data, |version, flags, d| {
                    if version != 0 || !(flags == 0 || flags == 21) {
                        return Err(PErr::Failed);
                    }
                    v.push(match d.len() {
                        1 => i64::from(d[0] as i8),
                        2 => i64::from(i16::from_be_bytes([d[0], d[1]])),
                        3 => i64::from(i32::from_be_bytes([d[0], d[1], d[2], 0]) >> 8),
                        4 => i64::from(i32::from_be_bytes([d[0], d[1], d[2], d[3]])),
                        8 => i64::from_be_bytes(d.try_into().expect("8 bytes")),
                        _ => return Err(PErr::Failed),
                    });
                    Ok(())
                })?;
                self.add(&key, Val::Ints(v));
                Ok(())
            }
            Some(P::Bool) => parse_data(len, data, |_, _, d| {
                if d.len() != 1 {
                    return Err(PErr::Failed);
                }
                self.set(&key, Val::Bool(d[0] != 0));
                Ok(())
            }),
            Some(P::Cover) => {
                let mut v = Vec::new();
                let mut pos = 0i128;
                while pos < len - 8 {
                    let h = sl(data, pos, pos + 12);
                    if h.len() != 12 {
                        return Err(hard("unpack requires a buffer of 12 bytes"));
                    }
                    let length = i128::from(be(&h[..4]));
                    if &h[4..8] != b"data" {
                        if &h[4..8] == b"name" {
                            if length == 0 {
                                return Err(hard("a zero-length name atom (mutagen loops forever)"));
                            }
                            pos += length;
                            continue;
                        }
                        return Err(PErr::Failed);
                    }
                    if length < 1 {
                        return Err(PErr::Failed);
                    }
                    let mut fmt = be(&h[8..12]) as u32;
                    if fmt != 13 && fmt != 14 {
                        fmt = 13;
                    }
                    v.push((sl(data, pos + 16, pos + length).to_vec(), fmt));
                    pos += length;
                }
                self.add(&key, Val::Covers(v));
                Ok(())
            }
            Some(P::Text(implicit)) => self.parse_text(atom, data, implicit),
            None => self.parse_text(atom, data, false),
        }
    }

    fn parse_text(&mut self, atom: &Atom, data: &[u8], implicit: bool) -> Result<(), PErr> {
        let mut v = Vec::new();
        parse_data(atom.length, data, |_, flags, d| {
            if if implicit { !(flags == 0 || flags == 1) } else { flags != 1 } {
                return Err(PErr::Failed);
            }
            v.push(String::from_utf8(d.to_vec()).map_err(|_| PErr::Failed)?);
            Ok(())
        })?;
        self.add(&util::latin1(&atom.name), Val::Text(v));
        Ok(())
    }

    fn parse_freeform(&mut self, atom: &Atom, data: &[u8]) -> Result<(), PErr> {
        let u32_at = |p: i128| -> Result<i128, PErr> {
            let b = sl(data, p, p + 4);
            if b.len() != 4 {
                return Err(hard("unpack requires a buffer of 4 bytes"));
            }
            Ok(i128::from(be(b)))
        };
        let length = u32_at(0)?;
        let mean = sl(data, 12, length).to_vec();
        let mut pos = length;
        let length = u32_at(pos)?;
        let name = sl(data, pos + 12, pos + length).to_vec();
        pos += length;
        let mut v = Vec::new();
        while pos < atom.length - 8 {
            let h = sl(data, pos, pos + 8);
            if h.len() != 8 {
                return Err(hard("unpack requires a buffer of 8 bytes"));
            }
            let length = i128::from(be(&h[..4]));
            if &h[4..8] != b"data" {
                return Err(PErr::Failed);
            }
            if length < 1 {
                return Err(PErr::Failed);
            }
            let version = *sl(data, pos + 8, pos + 9).first().ok_or_else(|| hard("ord() of empty bytes"))?;
            let flags = sl(data, pos + 9, pos + 12);
            if flags.len() != 3 {
                return Err(hard("unpack requires a buffer of 4 bytes"));
            }
            v.push(Free { data: sl(data, pos + 16, pos + length).to_vec(), form: Some((be(flags) as u32, version)) });
            pos += length;
        }
        let mut key = atom.name.to_vec();
        key.push(b':');
        key.extend_from_slice(&mean);
        key.push(b':');
        key.extend_from_slice(&name);
        self.add(&util::latin1(&key), Val::Free(v));
        Ok(())
    }

    // ------------------------------------------------------------------------------------------------------------
    // Rendering and saving
    // ------------------------------------------------------------------------------------------------------------

    fn render_data(name: &[u8], version: u8, flags: u32, values: &[Vec<u8>]) -> Vec<u8> {
        let mut inner = Vec::new();
        for v in values {
            let mut d = ((u32::from(version) << 24) | flags).to_be_bytes().to_vec();
            d.extend_from_slice(&[0; 4]);
            d.extend_from_slice(v);
            inner.extend(render(b"data", &d));
        }
        render(name, &inner)
    }

    /// MP4Tags._render: the item's atom. Err: mutagen's TypeError/ValueError.
    fn render_item(key: &str, v: &Val) -> R<Vec<u8>> {
        let name = util::to_latin1(key).ok_or("key not latin-1")?;
        let bad = || Err(format!("can't render {key:?}"));
        match (kind(&name[..name.len().min(4)]), v) {
            (Some(P::Free), Val::Free(vals)) => {
                let parts: Vec<&[u8]> = name.splitn(3, |&c| c == b':').collect();
                if parts.len() != 3 {
                    return Err("not enough values to unpack".into());
                }
                let mut d = Vec::new();
                for (tag, part) in [(b"mean", parts[1]), (b"name", parts[2])] {
                    d.extend_from_slice(&(part.len() as u32 + 12).to_be_bytes());
                    d.extend_from_slice(tag);
                    d.extend_from_slice(&[0; 4]);
                    d.extend_from_slice(part);
                }
                for f in vals {
                    let (flags, version) = f.form.unwrap_or((1, 0));
                    d.extend_from_slice(&(f.data.len() as u32 + 16).to_be_bytes());
                    d.extend_from_slice(b"data");
                    d.extend_from_slice(&((u32::from(version) << 24) | flags).to_be_bytes());
                    d.extend_from_slice(&[0; 4]);
                    d.extend_from_slice(&f.data);
                }
                Ok(render(b"----", &d))
            }
            (Some(P::Pair), Val::Pairs(p)) | (Some(P::PairNoTrailing), Val::Pairs(p)) => {
                let trailing = matches!(kind(&name[..4]), Some(P::Pair));
                let mut data = Vec::new();
                for &(a, b) in p {
                    if !(0..1 << 16).contains(&a) || !(0..1 << 16).contains(&b) {
                        return Err(format!("invalid numeric pair ({a}, {b})"));
                    }
                    let mut d = vec![0, 0];
                    d.extend_from_slice(&(a as u16).to_be_bytes());
                    d.extend_from_slice(&(b as u16).to_be_bytes());
                    if trailing {
                        d.extend_from_slice(&[0, 0]);
                    }
                    data.push(d);
                }
                Ok(Self::render_data(&name, 0, 0, &data))
            }
            (Some(P::Int(min)), Val::Ints(vals)) => {
                let mut data = Vec::new();
                for &v in vals {
                    data.push(if i8::try_from(v).is_ok() && min <= 1 {
                        (v as i8).to_be_bytes().to_vec()
                    } else if i16::try_from(v).is_ok() && min <= 2 {
                        (v as i16).to_be_bytes().to_vec()
                    } else if i32::try_from(v).is_ok() && min <= 4 {
                        (v as i32).to_be_bytes().to_vec()
                    } else {
                        v.to_be_bytes().to_vec()
                    });
                }
                Ok(Self::render_data(&name, 0, 21, &data))
            }
            (Some(P::Bool), Val::Bool(b)) => Ok(Self::render_data(&name, 0, 21, &[vec![u8::from(*b)]])),
            (Some(P::Cover), Val::Covers(c)) => {
                let mut inner = Vec::new();
                for (d, fmt) in c {
                    let mut b = fmt.to_be_bytes().to_vec();
                    b.extend_from_slice(&[0; 4]);
                    b.extend_from_slice(d);
                    inner.extend(render(b"data", &b));
                }
                Ok(render(&name, &inner))
            }
            (Some(P::Genre), _) => Err("'NoneType' object is not callable".into()),
            (Some(P::Text(_)) | None, Val::Text(t)) => {
                Ok(Self::render_data(&name, 0, 1, &t.iter().map(|s| s.as_bytes().to_vec()).collect::<Vec<_>>()))
            }
            _ => bad(),
        }
    }

    /// The new ilst atom: the items in mutagen's order, then the failed atoms as they were.
    fn render_ilst(&self) -> R<Vec<u8>> {
        const ORDER: [&str; 17] = [
            "\u{a9}nam", "\u{a9}ART", "\u{a9}wrt", "\u{a9}alb", "\u{a9}gen", "gnre", "trkn", "disk", "\u{a9}day", "cpil",
            "pgap", "pcst", "tmpo", "\u{a9}too", "----", "covr", "\u{a9}lyr",
        ];
        let mut items: Vec<(usize, usize, String, &str, &Val)> = self
            .items
            .iter()
            .map(|(k, v)| {
                let head: String = k.chars().take(4).collect();
                let r = v.repr();
                (ORDER.iter().position(|o| *o == head).unwrap_or(ORDER.len()), r.chars().count(), r, k.as_str(), v)
            })
            .collect();
        items.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
        let mut out = Vec::new();
        for (_, _, _, k, v) in items {
            out.extend(Self::render_item(k, v)?);
        }
        for (k, datas) in &self.failed {
            if self.contains(k) {
                continue;
            }
            for d in datas {
                out.extend(render(&util::to_latin1(k).unwrap_or_default(), d));
            }
        }
        Ok(render(b"ilst", &out))
    }

    /// MP4Tags.save on the file's bytes. Err((partial, message)): mutagen raised, after writing `partial` to the
    /// file when it is Some.
    pub fn save(&self, file: &[u8]) -> Result<Vec<u8>, (Option<Vec<u8>>, String)> {
        let ilst = self.render_ilst().map_err(|e| (None, e))?;
        let top = atoms(file).map_err(|e| (None, e))?;
        let mut buf = file.to_vec();
        let res = match path(&top, &[b"moov", b"udta", b"meta", b"ilst"]) {
            Some(p) => save_existing(&mut buf, &top, &p, ilst),
            None => save_new(&mut buf, &top, ilst),
        };
        match res {
            Ok(()) => Ok(buf),
            Err((true, e)) => Err((Some(buf), e)),
            Err((false, e)) => Err((None, e)),
        }
    }
}

/// An error while saving: (the file was already changed, message).
type SR = Result<(), (bool, String)>;

fn write_at(buf: &mut Vec<u8>, pos: usize, data: &[u8]) {
    if buf.len() < pos + data.len() {
        buf.resize(pos + data.len(), 0);
    }
    buf[pos..pos + data.len()].copy_from_slice(data);
}

/// resize_bytes + write: `data` in place of `old` bytes at `offset`.
fn resize_write(buf: &mut Vec<u8>, offset: usize, old: usize, data: Vec<u8>) -> SR {
    if data.len() != old {
        if offset + old > buf.len() {
            return Err((false, "area outside of file".into()));
        }
        buf.splice(offset..offset + old, data);
    } else {
        write_at(buf, offset, &data);
    }
    Ok(())
}

fn find_padding<'a>(meta: &'a Atom, ilst: &Atom) -> Option<&'a Atom> {
    let c = meta.children.as_ref()?;
    let i = c.iter().position(|a| a.offset == ilst.offset)?;
    let prev = if i == 0 { c.last() } else { c.get(i - 1) }; // children[index - 1], -1 being the last
    if let Some(p) = prev.filter(|p| &p.name == b"free") {
        return Some(p);
    }
    c.get(i + 1).filter(|n| &n.name == b"free")
}

fn padding(padding: i128, content: i128) -> usize {
    default_padding(padding as i64, content as i64).clamp(0, i64::from(u32::MAX)) as usize
}

fn save_existing(buf: &mut Vec<u8>, top: &[Atom], path: &[&Atom], ilst_data: Vec<u8>) -> SR {
    let ilst = path[3];
    let (mut offset, mut length) = (ilst.offset, ilst.length);
    if let Some(free) = find_padding(path[2], ilst) {
        offset = offset.min(free.offset);
        length += free.length;
    }
    let content = buf.len() as i128 - (offset + length);
    let pad = padding(length - (ilst_data.len() as i128 + 8), content);
    let mut data = ilst_data;
    data.extend(render(b"free", &vec![0; pad]));
    let delta = data.len() as i128 - length;
    resize_write(buf, offset as usize, length as usize, data)?;
    update_parents(buf, &path[..3], delta)?;
    update_offsets(buf, top, delta, offset)
}

fn save_new(buf: &mut Vec<u8>, top: &[Atom], ilst_data: Vec<u8>) -> SR {
    let mut hdlr = vec![0u8; 8];
    hdlr.extend_from_slice(b"mdirappl");
    hdlr.extend_from_slice(&[0; 9]);
    let mut meta_data = vec![0u8; 4];
    meta_data.extend(render(b"hdlr", &hdlr));
    meta_data.extend(ilst_data);
    let p = path(top, &[b"moov", b"udta"])
        .or_else(|| path(top, &[b"moov"]))
        .ok_or((false, "'moov' not found".to_string()))?;
    let last = p.last().expect("one");
    let offset = last.data_offset;
    let pad = padding(-(meta_data.len() as i128), buf.len() as i128 - offset);
    let mut m = meta_data;
    m.extend(render(b"free", &vec![0; pad]));
    let meta = render(b"meta", &m);
    let data = if &last.name != b"udta" { render(b"udta", &meta) } else { meta };
    if offset > buf.len() as i128 {
        return Err((false, "insert past the end".into()));
    }
    let n = data.len() as i128;
    buf.splice(offset as usize..offset as usize, data);
    update_parents(buf, &p, n)?;
    update_offsets(buf, top, n, offset)
}

fn partial(m: &str) -> (bool, String) {
    (true, m.into())
}

fn update_parents(buf: &mut Vec<u8>, path: &[&Atom], delta: i128) -> SR {
    if delta == 0 {
        return Ok(());
    }
    for a in path {
        let at = a.offset as usize;
        let s = sl(buf, a.offset, a.offset + 4);
        if s.len() != 4 {
            return Err(partial("unpack requires a buffer of 4 bytes"));
        }
        let size = i128::from(be(s));
        if size == 1 {
            let q = sl(buf, a.offset + 8, a.offset + 16);
            if q.len() != 8 {
                return Err(partial("unpack requires a buffer of 8 bytes"));
            }
            let v = u64::try_from(i128::from(be(q)) + delta).map_err(|_| partial("argument out of range"))?;
            write_at(buf, at + 8, &v.to_be_bytes());
        } else {
            let v = u32::try_from(size + delta).map_err(|_| partial("argument out of range"))?;
            write_at(buf, at, &v.to_be_bytes());
        }
    }
    Ok(())
}

fn update_offsets(buf: &mut Vec<u8>, top: &[Atom], delta: i128, offset: i128) -> SR {
    if delta == 0 {
        return Ok(());
    }
    let Some(moov) = top.iter().find(|a| &a.name == b"moov") else {
        return Err(partial("'moov' not found"));
    };
    for (name, width) in [(b"stco", 4usize), (b"co64", 8)] {
        let mut found = Vec::new();
        moov.findall(name, &mut found);
        for a in found {
            let ao = if a.offset > offset { a.offset + delta } else { a.offset };
            let data = read_at(buf, ao + 12, a.length - 12).to_vec();
            if data.len() < 4 {
                return Err(partial("unpack requires a buffer of 4 bytes"));
            }
            let count = be(&data[..4]) as usize;
            let body = &data[4..];
            if body.len() != count * width {
                return Err(partial("wrong offset inside stco/co64"));
            }
            let mut out = Vec::with_capacity(body.len());
            for c in body.chunks(width) {
                let o = i128::from(be(c));
                let o = if offset < o { o + delta } else { o };
                if width == 4 {
                    out.extend_from_slice(&u32::try_from(o).map_err(|_| partial("argument out of range"))?.to_be_bytes());
                } else {
                    out.extend_from_slice(&u64::try_from(o).map_err(|_| partial("argument out of range"))?.to_be_bytes());
                }
            }
            write_at(buf, (ao + 16) as usize, &out);
        }
    }
    if let Some(moof) = top.iter().find(|a| &a.name == b"moof") {
        let mut found = Vec::new();
        moof.findall(b"tfhd", &mut found);
        for a in found {
            let ao = if a.offset > offset { a.offset + delta } else { a.offset };
            let data = read_at(buf, ao + 9, a.length - 9).to_vec();
            if data.len() < 3 {
                return Err(partial("unpack requires a buffer of 4 bytes"));
            }
            if be(&data[..3]) & 1 != 0 {
                let q = sl(&data, 7, 15);
                if q.len() != 8 {
                    return Err(partial("unpack requires a buffer of 8 bytes"));
                }
                let mut o = i128::from(be(q));
                if o > offset {
                    o += delta;
                }
                let v = u64::try_from(o).map_err(|_| partial("argument out of range"))?;
                write_at(buf, (ao + 16) as usize, &v.to_be_bytes());
            }
        }
    }
    Ok(())
}

// ----------------------------------------------------------------------------------------------------------------
// Stream info (MP4Info) and the chapters' load checks
// ----------------------------------------------------------------------------------------------------------------

/// mutagen's BitReader over a byte cursor: the readers mutagen makes one after another on one file object.
struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
    start: usize,
    buf: u64,
    n: u32,
}

impl<'a> Bits<'a> {
    fn new(d: &'a [u8]) -> Self {
        Bits { d, pos: 0, start: 0, buf: 0, n: 0 }
    }

    /// A new BitReader at the file's current position.
    fn fresh(&mut self) {
        self.start = self.pos;
        self.buf = 0;
        self.n = 0;
    }

    fn bits(&mut self, count: u32) -> R<u64> {
        if count > self.n {
            let nb = (count - self.n).div_ceil(8) as usize;
            if self.pos + nb > self.d.len() {
                return Err("not enough data".into());
            }
            for &b in &self.d[self.pos..self.pos + nb] {
                self.buf = (self.buf << 8) | u64::from(b);
            }
            self.pos += nb;
            self.n += nb as u32 * 8;
        }
        self.n -= count;
        let v = self.buf >> self.n;
        self.buf &= (1u64 << self.n) - 1;
        Ok(v)
    }

    fn skip(&mut self, count: u32) -> R<()> {
        if count <= self.n {
            self.bits(count)?;
        } else {
            let count = count - self.align();
            self.pos += (count / 8) as usize;
            self.bits(count % 8)?;
        }
        Ok(())
    }

    fn align(&mut self) -> u32 {
        let n = self.n;
        self.buf = 0;
        self.n = 0;
        n
    }

    fn bytes(&mut self, count: usize) -> R<()> {
        if self.n == 0 {
            if self.pos + count > self.d.len() {
                return Err("not enough data".into());
            }
            self.pos += count;
            return Ok(());
        }
        for _ in 0..count {
            self.bits(8)?;
        }
        Ok(())
    }

    fn position(&self) -> i64 {
        (self.pos as i64 - self.start as i64) * 8 - i64::from(self.n)
    }

    /// BaseDescriptor._parse_desc_length_file (a read on the file object itself).
    fn desc_length(&mut self) -> R<u64> {
        let mut v = 0u64;
        for _ in 0..4 {
            let b = *self.d.get(self.pos).ok_or("not enough data")?;
            self.pos += 1;
            v = (v << 7) | u64::from(b & 127);
            if b >> 7 == 0 {
                return Ok(v);
            }
        }
        Err("invalid descriptor length".into())
    }
}

/// parse_full_atom: (version, the rest).
fn full_atom(d: &[u8]) -> R<(u8, &[u8])> {
    if d.len() < 4 {
        return Err("not enough data".into());
    }
    Ok((d[0], &d[4..]))
}

/// ES_Descriptor.parse and what it reads below it (only whether it fails matters: the values are unused).
fn parse_esds(d: &[u8]) -> R<()> {
    let (version, data) = full_atom(d)?;
    if version != 0 {
        return Err(format!("Unsupported version {version}"));
    }
    let mut r = Bits::new(data);
    if r.bits(8)? != 3 {
        return Err("unexpected descriptor".into());
    }
    // ES_Descriptor
    r.desc_length()?;
    r.fresh();
    r.bits(16)?;
    let dep = r.bits(1)?;
    let url = r.bits(1)?;
    let ocr = r.bits(1)?;
    r.bits(5)?;
    if dep != 0 {
        r.bits(16)?;
    }
    if url != 0 {
        let n = r.bits(8)?;
        r.bytes(n as usize)?;
    }
    if ocr != 0 {
        r.bits(16)?;
    }
    if r.bits(8)? != 4 {
        return Err("unexpected DecoderConfigDescrTag".into());
    }
    // DecoderConfigDescriptor
    let length = r.desc_length()?;
    r.fresh();
    let oti = r.bits(8)?;
    let st = r.bits(6)?;
    r.bits(1)?;
    r.bits(1)?;
    r.bits(24)?;
    r.bits(32)?;
    r.bits(32)?;
    if (oti, st) != (64, 5) || length as i64 * 8 == r.position() {
        return Ok(());
    }
    if r.bits(8)? != 5 {
        return Ok(());
    }
    // DecoderSpecificInfo
    let length = r.desc_length()? as i64;
    r.fresh();
    decoder_specific(&mut r, length)
}

fn aot(r: &mut Bits) -> R<u64> {
    let a = r.bits(5)?;
    Ok(if a == 31 { 32 + r.bits(6)? } else { a })
}

fn freq(r: &mut Bits) -> R<()> {
    if r.bits(4)? == 15 {
        r.bits(24)?;
    }
    Ok(())
}

fn decoder_specific(r: &mut Bits, length: i64) -> R<()> {
    let mut a = aot(r)?;
    freq(r)?;
    let channel_conf = r.bits(4)?;
    let mut ext_aot = 0;
    if a == 5 || a == 29 {
        ext_aot = 5;
        freq(r)?;
        a = aot(r)?;
        if a == 22 {
            r.bits(4)?;
        }
    }
    if [1, 2, 3, 4, 6, 7, 17, 19, 20, 21, 22, 23].contains(&a) {
        // GASpecificConfig
        r.skip(1)?;
        if r.bits(1)? != 0 {
            r.skip(14)?;
        }
        let ext = r.bits(1)?;
        if channel_conf == 0 {
            program_config(r)?;
        }
        if a == 6 || a == 20 {
            r.skip(3)?;
        }
        if ext != 0 {
            if a == 22 {
                r.skip(5 + 11)?;
            }
            if [17, 19, 20, 23].contains(&a) {
                r.skip(3)?;
            }
            if r.bits(1)? != 0 {
                return Ok(()); // NotImplementedError('extensionFlag3 set'), caught
            }
        }
    } else {
        return Ok(());
    }
    if [17, 19, 20, 21, 22, 23, 24, 25, 26, 27, 39].contains(&a) && [2, 3].contains(&r.bits(2)?) {
        return Ok(());
    }
    let left = |r: &Bits| length * 8 - r.position();
    if ext_aot != 5 && left(r) >= 16 && r.bits(11)? == 695 {
        let ext = aot(r)?;
        if ext == 5 {
            if r.bits(1)? == 1 {
                freq(r)?;
                if left(r) >= 12 && r.bits(11)? == 1352 {
                    r.bits(1)?;
                }
            }
        }
        if ext == 22 {
            if r.bits(1)? == 1 {
                freq(r)?;
            }
            r.bits(4)?;
        }
    }
    Ok(())
}

/// aac.ProgramConfigElement.
fn program_config(r: &mut Bits) -> R<()> {
    r.bits(4)?;
    r.bits(2)?;
    r.bits(4)?;
    let front = r.bits(4)?;
    let side = r.bits(4)?;
    let back = r.bits(4)?;
    let lfe = r.bits(2)?;
    let assoc = r.bits(3)?;
    let cc = r.bits(4)?;
    for skip in [4, 4, 3] {
        // mono mixdown, stereo mixdown, matrix mixdown index
        if r.bits(1)? == 1 {
            r.skip(skip)?;
        }
    }
    for _ in 0..front + side + back {
        r.bits(1)?;
        r.skip(4)?;
    }
    r.skip(4 * lfe as u32)?;
    r.skip(4 * assoc as u32)?;
    r.skip(5 * cc as u32)?;
    r.align();
    let n = r.bits(8)?;
    r.skip(8 * n as u32)
}

/// AudioSampleEntry: whether it parses.
fn sample_entry(entry: &Atom, d: &[u8]) -> R<()> {
    let (ok, data) = entry.read(d);
    if !ok {
        return Err("too short atom".into());
    }
    if data.len() < 28 {
        return Err("not enough data".into());
    }
    let mut pos = 28i128;
    let extra = Atom::parse(data, &mut pos, 0)?;
    let (ok, x) = extra.read(data);
    match (&entry.name, &extra.name) {
        (b"mp4a", b"esds") => {
            if !ok {
                return Err("truncated esds atom".into());
            }
            parse_esds(x)
        }
        (b"alac", b"alac") => {
            if !ok {
                return Err("truncated alac atom".into());
            }
            let (version, x) = full_atom(x)?;
            if version != 0 {
                return Err(format!("Unsupported version {version}"));
            }
            let mut r = Bits::new(x);
            r.skip(32)?;
            if r.bits(8)? != 0 {
                return Ok(());
            }
            r.bits(8)?;
            r.skip(24)?;
            r.bits(8)?;
            r.skip(48)?;
            r.bits(32)?;
            r.bits(32)?;
            Ok(())
        }
        (b"ac-3", b"dac3") => {
            if !ok {
                return Err("truncated dac3 atom".into());
            }
            let mut r = Bits::new(x);
            r.skip(10)?;
            r.bits(3)?;
            r.bits(1)?;
            r.bits(5)?;
            r.skip(5)
        }
        _ => Ok(()),
    }
}

fn parse_stsd(stsd: &Atom, d: &[u8]) -> R<()> {
    let (ok, data) = stsd.read(d);
    if !ok {
        return Err("Invalid stsd".into());
    }
    let (version, data) = full_atom(data)?;
    if version != 0 {
        return Err("Unsupported stsd version".into());
    }
    if data.len() < 4 {
        return Err("not enough data".into());
    }
    if be(&data[..4]) == 0 {
        return Ok(());
    }
    let entries = &data[4..];
    let mut pos = 0i128;
    let entry = Atom::parse(entries, &mut pos, 0)?;
    sample_entry(&entry, entries)
}

/// MP4Info._parse_mvhd's length (no audio track).
fn mvhd_length(mvhd: &Atom, d: &[u8]) -> R<f64> {
    let (ok, data) = mvhd.read(d);
    if !ok {
        return Err("Invalid mvhd".into());
    }
    let (version, data) = full_atom(data)?;
    let (scale, duration) = match version {
        0 => {
            let b = sl(data, 8, 16);
            if b.len() != 8 {
                return Err("unpack requires a buffer of 8 bytes".into());
            }
            (be(&b[..4]), be(&b[4..]))
        }
        1 => {
            let b = sl(data, 16, 28);
            if b.len() != 12 {
                return Err("unpack requires a buffer of 12 bytes".into());
            }
            (be(&b[..4]), be(&b[4..]))
        }
        _ => return Ok(0.0),
    };
    if scale == 0 {
        return Err("division by zero".into());
    }
    Ok(py_div(duration, scale))
}

/// Python's `a / b` of two ints: the correctly rounded quotient (f64 division is that while both fit in 53 bits).
fn py_div(a: u64, b: u64) -> f64 {
    if a < 1 << 53 {
        return a as f64 / b as f64;
    }
    let (q, r) = (a / b, a % b);
    q as f64 + r as f64 / b as f64 // an approximation only for durations past 2^53 units, which no file has
}

/// MP4Info.load: the length.
fn info_length(top: &[Atom], d: &[u8]) -> R<f64> {
    let moov = top.iter().find(|a| &a.name == b"moov").ok_or("not a MP4 file")?;
    let mut sound = None;
    for trak in moov.children.iter().flatten().filter(|a| &a.name == b"trak") {
        let hdlr = trak.get(&[b"mdia", b"hdlr"]).ok_or("'hdlr' not found")?;
        let (ok, data) = hdlr.read(d);
        if !ok {
            return Err("Not enough data".into());
        }
        if sl(data, 8, 12) == b"soun" {
            sound = Some(trak);
            break;
        }
    }
    let Some(trak) = sound else {
        return match moov.child(b"mvhd") {
            Some(m) => mvhd_length(m, d),
            None => Ok(0.0), // MP4NoTrackError, which load lets pass
        };
    };
    let mdhd = trak.get(&[b"mdia", b"mdhd"]).ok_or("'mdhd' not found")?;
    let (ok, data) = mdhd.read(d);
    if !ok {
        return Err("Not enough data".into());
    }
    let (version, data) = full_atom(data)?;
    let (unit, length) = match version {
        0 => {
            let b = sl(data, 8, 16);
            if b.len() != 8 {
                return Err("unpack requires a buffer of 8 bytes".into());
            }
            (be(&b[..4]), be(&b[4..]))
        }
        1 => {
            let b = sl(data, 16, 28);
            if b.len() != 12 {
                return Err("unpack requires a buffer of 12 bytes".into());
            }
            (be(&b[..4]), be(&b[4..]))
        }
        v => return Err(format!("Unknown mdhd version {v}")),
    };
    let len = if unit == 0 { 0.0 } else { length as f64 / unit as f64 };
    if let Some(stsd) = trak.get(&[b"mdia", b"minf", b"stbl", b"stsd"]) {
        parse_stsd(stsd, d)?;
    }
    Ok(len)
}

/// MP4Chapters' load, which fails the file's load where it raises.
fn check_chapters(top: &[Atom], d: &[u8]) -> R<()> {
    let (Some(chpl), Some(mvhd)) = (path(top, &[b"moov", b"udta", b"chpl"]), path(top, &[b"moov", b"mvhd"])) else {
        return Ok(());
    };
    let (ok, data) = mvhd[1].read(d);
    if !ok {
        return Err("Invalid mvhd".into());
    }
    let version = *data.first().ok_or("index out of range")?;
    let i32_at = |p: i128| -> R<i64> {
        let b = sl(data, p, p + 4);
        if b.len() != 4 {
            return Err("unpack requires a buffer of 4 bytes".into());
        }
        Ok(i64::from(i32::from_be_bytes(b.try_into().expect("4"))))
    };
    let scale = match version {
        0 => {
            let s = i32_at(12)?;
            i32_at(16)?;
            s
        }
        1 => {
            let s = i32_at(20)?;
            if sl(data, 24, 32).len() != 8 {
                return Err("unpack requires a buffer of 8 bytes".into());
            }
            s
        }
        _ => 0,
    };
    if scale == 0 {
        return Err("Unable to get timescale".into());
    }
    let (ok, data) = chpl[2].read(d);
    if !ok {
        return Err("Invalid atom".into());
    }
    let n = *data.get(8).ok_or("index out of range")?;
    let mut pos = 9usize;
    for i in 0..n {
        if data.len() < pos + 8 {
            return Err("unpack requires a buffer of 8 bytes".into());
        }
        pos += 8;
        let tl = *data.get(pos).ok_or("index out of range")? as usize;
        pos += 1;
        std::str::from_utf8(sl(data, pos as i128, (pos + tl) as i128)).map_err(|e| format!("chapter {i} title: {e}"))?;
        pos += tl;
    }
    Ok(())
}

/// An MP4 file as MP4.load reads it: the length and the tags (None: no moov.udta.meta.ilst).
pub fn load(d: &[u8]) -> R<(f64, Option<Mp4Tags>)> {
    let top = atoms(d)?;
    let length = info_length(&top, d)?;
    let tags = match path(&top, &[b"moov", b"udta", b"meta", b"ilst"]) {
        Some(p) => Some(Mp4Tags::load(p[3], d)?),
        None => None,
    };
    check_chapters(&top, d)?;
    Ok((length, tags))
}

// ----------------------------------------------------------------------------------------------------------------
// EasyMP4's keys
// ----------------------------------------------------------------------------------------------------------------

pub enum Easy {
    Text(&'static str),
    Free(String),
    Int,
    Pair(&'static str),
}

/// EasyMP4Tags' registered keys (with "initialkey", which collection.py registers as freeform).
pub fn easy_key(key: &str) -> Option<Easy> {
    let text = [
        ("title", "\u{a9}nam"), ("album", "\u{a9}alb"), ("artist", "\u{a9}ART"), ("albumartist", "aART"),
        ("date", "\u{a9}day"), ("comment", "\u{a9}cmt"), ("description", "desc"), ("grouping", "\u{a9}grp"),
        ("genre", "\u{a9}gen"), ("copyright", "cprt"), ("albumsort", "soal"), ("albumartistsort", "soaa"),
        ("artistsort", "soar"), ("titlesort", "sonm"), ("composersort", "soco"),
    ];
    let free = [
        ("musicbrainz_artistid", "MusicBrainz Artist Id"), ("musicbrainz_trackid", "MusicBrainz Track Id"),
        ("musicbrainz_albumid", "MusicBrainz Album Id"), ("musicbrainz_albumartistid", "MusicBrainz Album Artist Id"),
        ("musicip_puid", "MusicIP PUID"), ("musicbrainz_albumstatus", "MusicBrainz Album Status"),
        ("musicbrainz_albumtype", "MusicBrainz Album Type"), ("releasecountry", "MusicBrainz Release Country"),
        ("initialkey", "initialkey"),
    ];
    let key = key.to_lowercase();
    if let Some((_, a)) = text.iter().find(|(k, _)| *k == key) {
        return Some(Easy::Text(a));
    }
    if let Some((_, n)) = free.iter().find(|(k, _)| *k == key) {
        return Some(Easy::Free(format!("----:com.apple.iTunes:{n}")));
    }
    match key.as_str() {
        "bpm" => Some(Easy::Int),
        "tracknumber" => Some(Easy::Pair("trkn")),
        "discnumber" => Some(Easy::Pair("disk")),
        _ => None,
    }
}

/// Every key EasyMP4Tags lists (for `not f.tags`): the atoms they read.
pub fn easy_atoms() -> Vec<String> {
    let mut v: Vec<String> = [
        "title", "album", "artist", "albumartist", "date", "comment", "description", "grouping", "genre", "copyright",
        "albumsort", "albumartistsort", "artistsort", "titlesort", "composersort", "musicbrainz_artistid",
        "musicbrainz_trackid", "musicbrainz_albumid", "musicbrainz_albumartistid", "musicip_puid",
        "musicbrainz_albumstatus", "musicbrainz_albumtype", "releasecountry", "initialkey", "bpm", "tracknumber",
        "discnumber",
    ]
    .iter()
    .map(|k| match easy_key(k).expect("registered") {
        Easy::Text(a) | Easy::Pair(a) => a.to_string(),
        Easy::Free(a) => a,
        Easy::Int => "tmpo".into(),
    })
    .collect();
    v.dedup();
    v
}

impl Mp4Tags {
    /// EasyMP4Tags[key] (None: KeyError).
    pub fn easy_get(&self, key: &str) -> Option<Vec<String>> {
        Some(match easy_key(key)? {
            Easy::Text(a) => match self.get(a)? {
                Val::Text(t) => t.clone(),
                v => vec![v.first_str()?],
            },
            Easy::Free(a) => match self.get(&a)? {
                Val::Free(f) => f.iter().map(|f| util::utf8_replace(&f.data)).collect(),
                _ => return None,
            },
            Easy::Int => match self.get("tmpo")? {
                Val::Ints(i) => i.iter().map(|i| i.to_string()).collect(),
                _ => return None,
            },
            Easy::Pair(a) => match self.get(a)? {
                Val::Pairs(p) => p.iter().map(|&(t, n)| if n != 0 { format!("{t}/{n}") } else { t.to_string() }).collect(),
                _ => return None,
            },
        })
    }

    /// EasyMP4Tags[key] = [value] / del (value None, the key present). Err: "KeyError: ..." for a key that isn't
    /// registered, or the ValueError of a BPM that isn't an integer.
    pub fn easy_set(&mut self, key: &str, value: Option<&str>) -> R<()> {
        let e = easy_key(key).ok_or_else(|| format!("KeyError: {:?} is not a valid key", key.to_lowercase()))?;
        let atom = match &e {
            Easy::Text(a) | Easy::Pair(a) => a.to_string(),
            Easy::Free(a) => a.clone(),
            Easy::Int => "tmpo".into(),
        };
        let Some(v) = value else {
            if self.easy_get(key).is_some() {
                self.del(&atom);
            }
            return Ok(());
        };
        let val = match e {
            Easy::Text(_) => Val::Text(vec![v.to_string()]),
            Easy::Free(_) => Val::Free(vec![Free { data: v.as_bytes().to_vec(), form: None }]),
            Easy::Int => {
                let n = util::py_int(v).ok_or_else(|| format!("invalid literal for int() with base 10: {v:?}"))?;
                Val::Ints(vec![n.clamp(0, 65535) as i64])
            }
            Easy::Pair(_) => {
                let clamp = |x: i128| x.clamp(0, 65535) as i64;
                let int = |s: &str| util::py_int(s).ok_or_else(|| format!("invalid literal for int() with base 10: {s:?}"));
                let pair = match v.split('/').collect::<Vec<_>>()[..] {
                    [a, b] => match (int(a), int(b)) {
                        (Ok(a), Ok(b)) => Some((clamp(a), clamp(b))),
                        _ => None,
                    },
                    _ => None,
                };
                Val::Pairs(vec![match pair {
                    Some(p) => p,
                    None => (clamp(int(v)?), 0),
                }])
            }
        };
        self.set(&atom, val);
        Ok(())
    }

    /// `not f.tags` of EasyMP4: none of the registered keys there.
    pub fn easy_empty(&self) -> bool {
        !easy_atoms().iter().any(|a| self.contains(a))
    }
}
