//! ASF/WMA as mutagen's `asf` package reads and writes it: the header objects (content description, extended
//! content description, the metadata and metadata library inside the header extension, the length from the file
//! properties), and the save, which sorts every attribute into the object mutagen picks for it and rewrites the
//! whole header with new padding. There is no Easy class: the app's keys ("genre", "title", ...) are attribute
//! names as they are.

use crate::id3::default_padding;
use crate::util;

type R<T> = Result<T, String>;

fn guid(s: &str) -> [u8; 16] {
    let h = |a: usize, b: usize| u64::from_str_radix(&s[a..b], 16).expect("hex");
    let mut g = [0u8; 16];
    g[..4].copy_from_slice(&(h(0, 8) as u32).to_le_bytes());
    g[4..6].copy_from_slice(&(h(9, 13) as u16).to_le_bytes());
    g[6..8].copy_from_slice(&(h(14, 18) as u16).to_le_bytes());
    g[8..10].copy_from_slice(&(h(19, 23) as u16).to_be_bytes());
    g[10..].copy_from_slice(&h(24, 36).to_be_bytes()[2..]);
    g
}

struct Guids {
    header: [u8; 16],
    content: [u8; 16],
    extended: [u8; 16],
    file_props: [u8; 16],
    stream_props: [u8; 16],
    codec_list: [u8; 16],
    padding: [u8; 16],
    header_ext: [u8; 16],
    metadata: [u8; 16],
    library: [u8; 16],
}

fn g() -> Guids {
    Guids {
        header: guid("75B22630-668E-11CF-A6D9-00AA0062CE6C"),
        content: guid("75B22633-668E-11CF-A6D9-00AA0062CE6C"),
        extended: guid("D2D0A440-E307-11D2-97F0-00A0C95EA850"),
        file_props: guid("8CABDCA1-A947-11CF-8EE4-00C00C205365"),
        stream_props: guid("B7DC0791-A9B7-11CF-8EE6-00C00C205365"),
        codec_list: guid("86D15240-311D-11D0-A3A4-00A0C90348F6"),
        padding: guid("1806D474-CADF-4509-A4BA-9AABCB96AAE8"),
        header_ext: guid("5FBF03B5-A92E-11CF-8EE3-00C00C205365"),
        metadata: guid("C5F8CBEA-5BAF-4877-8467-AA8C44FA4CCA"),
        library: guid("44231C94-9498-49D1-A141-1D134E457054"),
    }
}

const NAMES: [&str; 5] = ["Title", "Author", "Copyright", "Description", "Rating"];

#[derive(Clone, Debug, PartialEq)]
pub enum AVal {
    Unicode(String),
    Bytes(Vec<u8>),
    Bool(bool),
    DWord(u32),
    QWord(u64),
    Word(u16),
    Guid(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attr {
    pub v: AVal,
    pub language: Option<u16>,
    pub stream: Option<u16>,
}

impl Attr {
    pub fn unicode(s: &str) -> Attr {
        Attr { v: AVal::Unicode(s.to_string()), language: None, stream: None }
    }

    fn type_id(&self) -> u16 {
        match self.v {
            AVal::Unicode(_) => 0,
            AVal::Bytes(_) => 1,
            AVal::Bool(_) => 2,
            AVal::DWord(_) => 3,
            AVal::QWord(_) => 4,
            AVal::Word(_) => 5,
            AVal::Guid(_) => 6,
        }
    }

    /// ASFBaseAttribute._get_type(type)(data=...): Err where mutagen raises.
    fn parse(t: u16, d: &[u8], dword: bool) -> R<AVal> {
        let exact = |n: usize| if d.len() == n { Ok(util::be_uint(&d.iter().rev().copied().collect::<Vec<_>>())) } else { Err(format!("unpack requires a buffer of {n} bytes")) };
        Ok(match t {
            0 => AVal::Unicode(strip_nul(&util::utf16le_strict(d).ok_or("'utf-16-le' codec can't decode")?)),
            1 => AVal::Bytes(d.to_vec()),
            2 => AVal::Bool(exact(if dword { 4 } else { 2 })? == 1),
            3 => AVal::DWord(exact(4)? as u32),
            4 => AVal::QWord(exact(8)?),
            5 => AVal::Word(exact(2)? as u16),
            6 => AVal::Guid(d.to_vec()),
            _ => return Err(format!("KeyError: {t}")),
        })
    }

    fn render_value(&self, dword: bool) -> Vec<u8> {
        match &self.v {
            AVal::Unicode(s) => [util::utf16le(s), vec![0, 0]].concat(),
            AVal::Bytes(b) | AVal::Guid(b) => b.clone(),
            AVal::Bool(b) => if dword { u32::from(*b).to_le_bytes().to_vec() } else { u16::from(*b).to_le_bytes().to_vec() },
            AVal::DWord(v) => v.to_le_bytes().to_vec(),
            AVal::QWord(v) => v.to_le_bytes().to_vec(),
            AVal::Word(v) => v.to_le_bytes().to_vec(),
        }
    }

    fn data_size(&self) -> usize {
        match &self.v {
            AVal::Bool(_) => 4,
            _ => self.render_value(true).len(),
        }
    }

    /// str(attribute).
    pub fn to_str(&self) -> String {
        match &self.v {
            AVal::Unicode(s) => s.clone(),
            AVal::Bytes(b) => format!("[binary data ({} bytes)]", b.len()),
            AVal::Bool(b) => if *b { "True" } else { "False" }.into(),
            AVal::DWord(v) => v.to_string(),
            AVal::QWord(v) => v.to_string(),
            AVal::Word(v) => v.to_string(),
            AVal::Guid(b) => util::py_repr_bytes(b),
        }
    }

    fn name_bytes(name: &str) -> R<Vec<u8>> {
        let n = [util::utf16le(name), vec![0, 0]].concat();
        if n.len() > 0xffff {
            return Err("ushort format requires 0 <= number <= 65535".into());
        }
        Ok(n)
    }

    /// render (extended content description).
    fn render(&self, name: &str) -> R<Vec<u8>> {
        let n = Self::name_bytes(name)?;
        let d = self.render_value(true);
        if d.len() > 0xffff {
            return Err("ushort format requires 0 <= number <= 65535".into());
        }
        let mut out = (n.len() as u16).to_le_bytes().to_vec();
        out.extend(n);
        out.extend_from_slice(&self.type_id().to_le_bytes());
        out.extend_from_slice(&(d.len() as u16).to_le_bytes());
        out.extend(d);
        Ok(out)
    }

    /// render_m / render_ml.
    fn render_m(&self, name: &str, first: u16) -> R<Vec<u8>> {
        let n = Self::name_bytes(name)?;
        let d = self.render_value(false);
        let mut out = first.to_le_bytes().to_vec();
        out.extend_from_slice(&self.stream.unwrap_or(0).to_le_bytes());
        out.extend_from_slice(&(n.len() as u16).to_le_bytes());
        out.extend_from_slice(&self.type_id().to_le_bytes());
        out.extend_from_slice(&u32::try_from(d.len()).map_err(|_| "out of range")?.to_le_bytes());
        out.extend(n);
        out.extend(d);
        Ok(out)
    }
}

fn strip_nul(s: &str) -> String {
    s.trim_matches('\0').to_string()
}

/// A header object: its GUID, its payload as read, and (header extension) the objects inside.
#[derive(Clone, Debug)]
struct Obj {
    guid: [u8; 16],
    data: Vec<u8>,
    children: Vec<Obj>,
}

/// Where parsed attributes go before load gathers them (asf._tags, by object GUID) and the length.
#[derive(Default)]
struct State {
    content: Vec<(String, Attr)>,
    extended: Vec<(String, Attr)>,
    metadata: Vec<(String, Attr)>,
    library: Vec<(String, Attr)>,
    length: f64,
}

fn le16(d: &[u8], p: usize) -> R<u16> {
    d.get(p..p + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(|| "truncated".into())
}

fn le32(d: &[u8], p: usize) -> R<u32> {
    d.get(p..p + 4).map(|b| u32::from_le_bytes(b.try_into().expect("4"))).ok_or_else(|| "truncated".into())
}

fn le64(d: &[u8], p: usize) -> R<u64> {
    d.get(p..p + 8).map(|b| u64::from_le_bytes(b.try_into().expect("8"))).ok_or_else(|| "truncated".into())
}

fn name_at(d: &[u8], p: usize, n: usize) -> R<String> {
    let b = util::sl(d, p as i128, (p + n) as i128);
    Ok(strip_nul(&util::utf16le_strict(b).ok_or("'utf-16-le' codec can't decode")?))
}

/// obj.parse(asf, data) for each object type mutagen registers.
fn parse_obj(id: &[u8; 16], d: &[u8], st: &mut State) -> R<Obj> {
    let g = g();
    let mut children = Vec::new();
    if *id == g.header {
        return Err("NotImplementedError".into());
    } else if *id == g.content {
        let mut pos = 10usize;
        let lengths: Vec<usize> = (0..5).map(|i| le16(d, i * 2).map(usize::from)).collect::<R<_>>()?;
        for (name, l) in NAMES.iter().zip(lengths) {
            if l > 0 {
                let t = name_at(d, pos, l)?;
                st.content.push((name.to_string(), Attr::unicode(&t)));
            }
            pos += l;
        }
    } else if *id == g.extended {
        let n = le16(d, 0)?;
        let mut pos = 2;
        for _ in 0..n {
            let nl = usize::from(le16(d, pos)?);
            pos += 2;
            let name = name_at(d, pos, nl)?;
            pos += nl;
            let (t, vl) = (le16(d, pos)?, usize::from(le16(d, pos + 2)?));
            pos += 4;
            let v = util::sl(d, pos as i128, (pos + vl) as i128);
            pos += vl;
            st.extended.push((name, Attr { v: Attr::parse(t, v, true)?, language: None, stream: None }));
        }
    } else if *id == g.metadata || *id == g.library {
        let n = le16(d, 0)?;
        let mut pos = 2;
        for _ in 0..n {
            if d.len() < pos + 12 {
                return Err("truncated".into());
            }
            let (lang, stream, nl, t) = (le16(d, pos)?, le16(d, pos + 2)?, usize::from(le16(d, pos + 4)?), le16(d, pos + 6)?);
            let vl = le32(d, pos + 8)? as usize;
            pos += 12;
            let name = name_at(d, pos, nl)?;
            pos += nl;
            let v = util::sl(d, pos as i128, (pos + vl) as i128);
            pos += vl;
            let v = Attr::parse(t, v, false)?;
            if *id == g.metadata {
                st.metadata.push((name, Attr { v, language: None, stream: Some(stream) }));
            } else {
                st.library.push((name, Attr { v, language: Some(lang), stream: Some(stream) }));
            }
        }
    } else if *id == g.file_props {
        if d.len() < 64 {
            return Err("invalid field property entry".into());
        }
        let (length, preroll) = (le64(d, 40)?, le64(d, 56)?);
        st.length = (length as f64 / 10_000_000.0 - preroll as f64 / 1000.0).max(0.0);
    } else if *id == g.stream_props {
        if d.len() < 66 {
            return Err("truncated".into());
        }
    } else if *id == g.codec_list {
        let count = le32(d, 16)?;
        let mut off = 20usize;
        for _ in 0..count {
            let t = le16(d, off)?;
            off += 2;
            let units = usize::from(le16(d, off)?);
            off += 2 + units * 2;
            let units = usize::from(le16(d, off)?);
            off += 2 + units * 2;
            let bytes = usize::from(le16(d, off)?);
            off += 2;
            if bytes == 2 {
                le16(d, off)?;
            }
            off += bytes;
            if t == 2 {
                break;
            }
        }
    } else if *id == g.header_ext {
        let size = le32(d, 18)? as usize;
        let mut dp = 0usize;
        while dp < size {
            let at = 22 + dp;
            if d.len() < at + 24 {
                return Err("truncated".into());
            }
            let cid: [u8; 16] = d[at..at + 16].try_into().expect("16");
            let csize = le64(d, at + 16)?;
            if csize < 1 {
                return Err("invalid size in header extension".into());
            }
            let body = util::sl(d, (at + 24) as i128, at as i128 + i128::from(csize));
            children.push(parse_obj(&cid, body, st)?);
            dp = dp.checked_add(usize::try_from(csize).map_err(|_| "too large")?).ok_or("too large")?;
        }
    }
    Ok(Obj { guid: *id, data: d.to_vec(), children })
}

#[derive(Clone, Debug)]
pub struct Asf {
    pub length: f64,
    pub tags: Vec<(String, Attr)>,
    header: Vec<Obj>,
}

/// HeaderObject.parse_size: (header size, object count).
fn parse_size(d: &[u8]) -> R<(u64, u32)> {
    if d.len() < 30 || d[..16] != g().header {
        return Err("Not an ASF file.".into());
    }
    Ok((le64(d, 16)?, le32(d, 24)?))
}

impl Asf {
    pub fn load(d: &[u8]) -> R<Asf> {
        let (size, n) = parse_size(d)?;
        let mut remaining = i128::from(size) - 30;
        let mut pos = 30usize;
        let mut st = State::default();
        let mut header = Vec::new();
        for _ in 0..n {
            if remaining < 24 {
                return Err("invalid header size".into());
            }
            if d.len() < pos + 24 {
                return Err("truncated".into());
            }
            remaining -= 24;
            let id: [u8; 16] = d[pos..pos + 16].try_into().expect("16");
            let payload = i128::from(le64(d, pos + 16)?) - 24;
            pos += 24;
            if remaining < payload {
                return Err("invalid object size".into());
            }
            remaining -= payload;
            if payload < 0 || d.len() as i128 - (pos as i128) < payload {
                return Err("truncated".into());
            }
            let body = &d[pos..pos + payload as usize];
            pos += payload as usize;
            header.push(parse_obj(&id, body, &mut st)?);
        }
        let mut tags = st.content;
        tags.extend(st.extended);
        tags.extend(st.metadata);
        tags.extend(st.library);
        Ok(Asf { length: st.length, tags, header })
    }

    /// `tags.get(key)`: the values named exactly `key` (None: KeyError).
    pub fn get(&self, key: &str) -> Option<Vec<&Attr>> {
        let v: Vec<&Attr> = self.tags.iter().filter(|(k, _)| k == key).map(|(_, a)| a).collect();
        (!v.is_empty()).then_some(v)
    }

    /// `tags[key] = value` (a Unicode attribute, after the others) or, with None, `del tags[key]` when present.
    pub fn set(&mut self, key: &str, value: Option<&str>) {
        self.tags.retain(|(k, _)| k != key);
        if let Some(v) = value {
            self.tags.push((key.to_string(), Attr::unicode(v)));
        }
    }

    /// ASF.save on the file's bytes.
    pub fn save(&mut self, d: &[u8]) -> R<Vec<u8>> {
        let gd = g();
        let mut content: Vec<(&str, &Attr)> = Vec::new();
        let mut extended: Vec<(&str, &Attr)> = Vec::new();
        let mut metadata: Vec<(&str, &Attr)> = Vec::new();
        let mut library: Vec<(&str, &Attr)> = Vec::new();
        let has = |v: &Vec<(&str, &Attr)>, n: &str| v.iter().any(|(k, _)| *k == n);
        for (name, a) in &self.tags {
            let name = name.as_str();
            let library_only = a.data_size() > 65535 || a.type_id() == 6;
            if library_only || a.language.is_some() {
                library.push((name, a));
            } else if a.stream.is_some() {
                if !has(&metadata, name) { metadata.push((name, a)) } else { library.push((name, a)) }
            } else if NAMES.contains(&name) {
                if !has(&content, name) && a.type_id() == 0 { content.push((name, a)) } else { library.push((name, a)) }
            } else if !has(&extended, name) {
                extended.push((name, a));
            } else {
                library.push((name, a));
            }
        }
        let new = |id: [u8; 16]| Obj { guid: id, data: Vec::new(), children: Vec::new() };
        if !self.header.iter().any(|o| o.guid == gd.content) {
            self.header.push(new(gd.content));
        }
        if !self.header.iter().any(|o| o.guid == gd.extended) {
            self.header.push(new(gd.extended));
        }
        if !self.header.iter().any(|o| o.guid == gd.header_ext) {
            self.header.push(new(gd.header_ext));
        }
        let ext = self.header.iter_mut().find(|o| o.guid == gd.header_ext).expect("added");
        if !ext.children.iter().any(|o| o.guid == gd.metadata) {
            ext.children.push(new(gd.metadata));
        }
        if !ext.children.iter().any(|o| o.guid == gd.library) {
            ext.children.push(new(gd.library));
        }
        let (old_size, _) = parse_size(d)?;
        let render = |o: &Obj| -> R<Vec<u8>> {
            let mut out = o.guid.to_vec();
            let attrs = |v: &[(&str, &Attr)], f: &dyn Fn(&Attr, &str) -> R<Vec<u8>>| -> R<Vec<u8>> {
                let mut body = Vec::new();
                for (n, a) in v {
                    body.extend(f(a, n)?);
                }
                let mut h = (26 + body.len() as u64).to_le_bytes().to_vec();
                h.extend_from_slice(&u16::try_from(v.len()).map_err(|_| "out of range")?.to_le_bytes());
                h.extend(body);
                Ok(h)
            };
            if o.guid == gd.content {
                let texts: Vec<Vec<u8>> = NAMES
                    .iter()
                    .map(|n| match content.iter().find(|(k, _)| k == n) {
                        Some((_, a)) => [util::utf16le(&a.to_str()), vec![0, 0]].concat(),
                        None => Vec::new(),
                    })
                    .collect();
                let mut body = Vec::new();
                for t in &texts {
                    body.extend_from_slice(&u16::try_from(t.len()).map_err(|_| "out of range")?.to_le_bytes());
                }
                body.extend(texts.concat());
                out.extend_from_slice(&(24 + body.len() as u64).to_le_bytes());
                out.extend(body);
            } else if o.guid == gd.extended {
                out.extend(attrs(&extended, &|a, n| a.render(n))?);
            } else if o.guid == gd.metadata {
                out.extend(attrs(&metadata, &|a, n| a.render_m(n, 0))?);
            } else if o.guid == gd.library {
                out.extend(attrs(&library, &|a, n| a.render_m(n, a.language.unwrap_or(0)))?);
            } else {
                out.extend_from_slice(&(o.data.len() as u64 + 24).to_le_bytes());
                out.extend_from_slice(&o.data);
            }
            Ok(out)
        };
        let mut data = Vec::new();
        let mut count = 0u32;
        for o in &self.header {
            if o.guid == gd.padding {
                continue;
            }
            if o.guid == gd.header_ext {
                let mut inner = Vec::new();
                for c in &o.children {
                    if c.guid != gd.padding {
                        inner.extend(render(c)?);
                    }
                }
                data.extend_from_slice(&o.guid);
                data.extend_from_slice(&(24 + 16 + 6 + inner.len() as u64).to_le_bytes());
                data.extend_from_slice(b"\x11\xd2\xd3\xab\xba\xa9\xcf\x11\x8e\xe6\x00\xc0\x0c Se\x06\x00");
                data.extend_from_slice(&(inner.len() as u32).to_le_bytes());
                data.extend(inner);
            } else {
                data.extend(render(o)?);
            }
            count += 1;
        }
        let needed = data.len() as i64 + 30 + 24;
        let content_size = d.len() as i64 - old_size as i64;
        if content_size < 0 {
            return Err("truncated content".into());
        }
        let pad = default_padding(old_size as i64 - needed, content_size).max(0) as usize;
        data.extend_from_slice(&gd.padding);
        data.extend_from_slice(&(pad as u64 + 24).to_le_bytes());
        data.extend(std::iter::repeat_n(0u8, pad));
        count += 1;
        let mut out = gd.header.to_vec();
        out.extend_from_slice(&(data.len() as u64 + 30).to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(b"\x01\x02");
        out.extend(data);
        out.extend_from_slice(&d[old_size as usize..]);
        Ok(out)
    }
}
