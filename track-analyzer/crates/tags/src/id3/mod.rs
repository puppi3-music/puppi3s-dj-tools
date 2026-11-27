//! ID3v2 tags as mutagen 1.48.1 loads and saves them (`mutagen/id3/`): loading reads v2.2 to v2.4, merges an ID3v1
//! tag in and translates to v2.4 (`update_to_v24`); saving writes v2.4 with mutagen's frame order and padding, and
//! updates (never adds) an ID3v1 tag.

pub mod frames;
mod genres;
pub mod v1;

use crate::util;
use frames::{Frame, Kind, ReadErr, Stamp, V};
pub use genres::GENRES;

/// What the frames need from the tag header.
#[derive(Clone, Copy, Debug)]
pub struct Hdr {
    pub version: u8,
    pub unsynch: bool,
}

/// mutagen's ID3Tags: frames keyed by HashKey in insertion order (a Python dict), plus the frames it doesn't know,
/// kept as raw bytes and written back only into a tag of the same version.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tags {
    pub frames: Vec<(String, Frame)>,
    pub unknown: Vec<Vec<u8>>,
    pub unknown_version: u8,
}

fn syncsafe(b: &[u8]) -> u64 {
    b.iter().fold(0u64, |v, &c| (v << 7) | u64::from(c & 0x7f))
}

fn syncsafe_bytes(v: usize) -> Result<[u8; 4], String> {
    if v >> 28 != 0 {
        return Err("Value too wide (>4 bytes)".into());
    }
    Ok([(v >> 21) as u8 & 0x7f, (v >> 14) as u8 & 0x7f, (v >> 7) as u8 & 0x7f, v as u8 & 0x7f])
}

/// determine_bpi: whether a v2.4 tag's frame sizes are syncsafe (as they must be) or plain ints (iTunes' bug).
fn sizes_plain(data: &[u8]) -> bool {
    let walk = |syncsafe_sizes: bool| -> (i64, i64) {
        let mut o = 0usize;
        let mut hits = 0;
        while data.len() > 10 && o < data.len() - 10 {
            let part = &data[o..o + 10];
            if part == [0u8; 10] {
                return (hits, -(((data.len() - o) % 10) as i64));
            }
            let raw = u32::from_be_bytes([part[4], part[5], part[6], part[7]]);
            let size = if syncsafe_sizes { syncsafe(&part[4..8]) } else { u64::from(raw) };
            o += 10 + size as usize;
            if let Some(name) = util::ascii(&part[..4]) {
                if frames::is_frame(&name) {
                    hits += 1;
                }
            }
        }
        (hits, o as i64 - data.len() as i64)
    };
    let (asbpi, bpioff) = walk(true);
    let (asint, intoff) = walk(false);
    asint > asbpi || (asint == asbpi && bpioff >= 1 && intoff <= 1)
}

fn valid_frame_id(id: &str) -> bool {
    // str.isalnum() and str.isupper(): alphanumeric, with at least one letter and no lower-case one
    !id.is_empty()
        && id.chars().all(|c| c.is_alphanumeric())
        && id.chars().any(|c| c.is_uppercase())
        && !id.chars().any(|c| c.is_lowercase())
}

impl Tags {
    pub fn get(&self, key: &str) -> Option<&Frame> {
        self.frames.iter().find(|(k, _)| k == key).map(|(_, f)| f)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Frame> {
        self.frames.iter_mut().find(|(k, _)| k == key).map(|(_, f)| f)
    }

    pub fn contains(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// `self[key] = frame`: replaced in place, or appended.
    pub fn set(&mut self, key: String, frame: Frame) {
        match self.frames.iter_mut().find(|(k, _)| *k == key) {
            Some(e) => e.1 = frame,
            None => self.frames.push((key, frame)),
        }
    }

    pub fn pop(&mut self, key: &str) -> Option<Frame> {
        let i = self.frames.iter().position(|(k, _)| k == key)?;
        Some(self.frames.remove(i).1)
    }

    pub fn getall(&self, key: &str) -> Vec<&Frame> {
        if let Some(f) = self.get(key) {
            return vec![f];
        }
        let prefix = format!("{key}:");
        self.frames.iter().filter(|(k, _)| k.starts_with(&prefix)).map(|(_, f)| f).collect()
    }

    pub fn delall(&mut self, key: &str) {
        if self.pop(key).is_some() {
            return;
        }
        let prefix = format!("{key}:");
        self.frames.retain(|(k, _)| !k.starts_with(&prefix));
    }

    /// `add(frame)` (strict): stored under its HashKey, replacing any frame there.
    pub fn add(&mut self, frame: Frame) {
        let key = frame.hash_key();
        self.set(key, frame);
    }

    /// `_add(frame, strict=False)`, as frames are loaded: same keys merge (TextFrames join their values, APIC
    /// salts its key, others replace).
    fn add_loaded(&mut self, frame: Frame) {
        let Some(frame) = upgrade(frame) else { return };
        let mut key = frame.hash_key();
        if !self.contains(&key) {
            self.frames.push((key, frame));
            return;
        }
        let mut frame = frame;
        loop {
            let old = self.get_mut(&key).expect("present");
            if frames::is_text_frame(&old.id) {
                let new_values = frame.values();
                let new_enc = frame.f[0].u();
                let mut appended = false;
                if let Some(t) = old.texts_mut() {
                    for v in new_values {
                        if !t.contains(&v) {
                            t.push(v);
                            appended = true;
                        }
                    }
                } else if let (Some(V::Stamps(t)), Some(V::Stamps(n))) = (old.f.get_mut(1), frame.f.get(1)) {
                    for v in n {
                        if !t.iter().any(|s| s.text() == v.text()) {
                            t.push(v.clone());
                            appended = true;
                        }
                    }
                }
                if appended {
                    old.f[0] = V::U(old.f[0].u().max(new_enc));
                }
                return;
            }
            if old.id == "APIC" {
                frame.salt.push(' ');
                let new_key = frame.hash_key();
                if !self.contains(&new_key) {
                    self.frames.push((new_key, frame));
                    return;
                }
                key = new_key;
                continue;
            }
            *old = frame;
            return;
        }
    }

    /// _read / read_frames: the frames of a tag's data. Returns the data after the last frame (the padding).
    pub fn read(&mut self, hdr: &Hdr, data: &[u8]) -> Result<Vec<u8>, ReadErr> {
        let mut data = data.to_vec();
        if hdr.version < 4 && hdr.unsynch {
            if let Ok(d) = frames::unsynch_decode(&data) {
                data = d;
            }
        }
        let mut found = Vec::new();
        let mut unknown = Vec::new();
        let mut d: &[u8] = &data;
        if hdr.version >= 3 {
            let plain = hdr.version < 4 || sizes_plain(&data);
            while !d.is_empty() {
                if d.len() < 10 {
                    break;
                }
                let header = &d[..10];
                if header[..4].iter().all(|&b| b == 0) {
                    break;
                }
                let raw = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
                let size = if plain { raw as usize } else { syncsafe(&header[4..8]) as usize };
                let flags = u16::from_be_bytes([header[8], header[9]]);
                let end = (10 + size).min(d.len());
                let framedata = &d[10..end];
                let raw_frame = [header, framedata].concat();
                d = &d[end..];
                if size == 0 {
                    continue;
                }
                let Some(mut name) = util::ascii(&header[..4]) else { continue };
                if name.ends_with('\0') {
                    match frames::v22_base(&name[..3]) {
                        Some(base) if !base.is_empty() => name = base.to_string(),
                        _ => {
                            continue; // not a frame mutagen knows, and "XYZ\0" isn't a valid frame id
                        }
                    }
                }
                if !frames::is_frame(&name) {
                    if valid_frame_id(&name) {
                        unknown.push(raw_frame);
                    }
                    continue;
                }
                match Frame::from_data(&name, hdr, flags, framedata) {
                    Ok(f) => found.push(f),
                    Err(ReadErr::Junk) => {}
                    Err(ReadErr::Fatal(e)) if e == "encrypted" => unknown.push(raw_frame),
                    Err(e) => return Err(e),
                }
            }
        } else if hdr.version == 2 {
            while !d.is_empty() {
                if d.len() < 6 {
                    break;
                }
                let header = &d[..6];
                if header[..3].iter().all(|&b| b == 0) {
                    break;
                }
                let size = util::be_uint(&header[3..6]) as usize;
                let end = (6 + size).min(d.len());
                let framedata = &d[6..end];
                let raw_frame = [header, framedata].concat();
                d = &d[end..];
                if size == 0 {
                    continue;
                }
                let Some(name) = util::ascii(&header[..3]) else { continue };
                if frames::v22_base(&name).is_none() {
                    if valid_frame_id(&name) {
                        unknown.push(raw_frame);
                    }
                    continue;
                }
                match Frame::from_data(&name, hdr, 0, framedata) {
                    Ok(f) => found.push(f),
                    Err(ReadErr::Junk) => {}
                    Err(ReadErr::Fatal(e)) if e == "encrypted" => unknown.push(raw_frame),
                    Err(e) => return Err(e),
                }
            }
        }
        let rest = d.to_vec();
        for f in found {
            self.add_loaded(f);
        }
        self.unknown = unknown;
        self.unknown_version = hdr.version;
        Ok(rest)
    }

    /// _write for ID3v2.4: every frame (sorted as mutagen sorts them), then the unknown frames of a v2.4 tag.
    pub fn write(&self) -> Result<Vec<u8>, String> {
        const ORDER: [&str; 7] = ["TIT2", "TPE1", "TRCK", "TALB", "TPOS", "TDRC", "TCON"];
        let mut items = Vec::new();
        for (i, (_, f)) in self.frames.iter().enumerate() {
            let data = save_frame(f)?;
            let prio = ORDER.iter().position(|o| *o == f.id).unwrap_or(if f.id == "APIC" { 8 } else { 7 });
            let secondary = if f.id == "APIC" { i } else { data.len() };
            items.push((prio, secondary, f.hash_key(), data));
        }
        items.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
        let mut out: Vec<u8> = items.into_iter().flat_map(|x| x.3).collect();
        if self.unknown_version == 4 {
            for u in &self.unknown {
                if u.len() > 10 {
                    out.extend_from_slice(u);
                }
            }
        }
        Ok(out)
    }

    /// update_to_v24 (with __update_common): what mutagen does to every tag it loads.
    pub fn update_to_v24(&mut self) {
        if let Some(f) = self.get_mut("TCON") {
            let g = genres::parse(&f.values());
            if let Some(t) = f.texts_mut() {
                *t = g;
            }
        }
        let pics: Vec<Frame> = self.getall("APIC").into_iter().cloned().collect();
        for pic in pics {
            let mime = match pic.f[1].s() {
                "PNG" => "image/png",
                "JPG" => "image/jpeg",
                _ => continue,
            };
            let mut new = pic.clone();
            new.f[1] = V::S(mime.into());
            new.salt = String::new();
            self.add(new);
        }
        let old: Vec<Vec<String>> =
            ["TYER", "TDAT", "TIME"].iter().map(|n| self.pop(n).map(|f| f.values()).unwrap_or_default()).collect();
        let n = old.iter().map(Vec::len).max().unwrap_or(0);
        let mut stamps = Vec::new();
        for i in 0..n {
            let get = |k: usize| old[k].get(i).map_or("", String::as_str);
            let (tyer, tdat, time) = (get(0), get(1), get(2));
            let mut ts = String::new();
            if let Some((year, md)) = match_year(tyer) {
                ts.push_str(&year);
                let mut month_day = md;
                if let Some((a, b)) = match_2x2(tdat) {
                    month_day = Some(format!("-{b}-{a}"));
                }
                if let Some(md) = month_day {
                    ts.push_str(&md);
                    if let Some((h, m)) = match_2x2(time) {
                        ts.push_str(&format!("T{h}:{m}:00"));
                    }
                }
            }
            if !ts.is_empty() {
                stamps.push(ts);
            }
        }
        if !stamps.is_empty() && !self.contains("TDRC") {
            self.add(stamp_frame("TDRC", 0, &stamps));
        }
        if let Some(f) = self.pop("TORY") {
            if !self.contains("TDOR") {
                // TDOR(encoding=0, text=str(f)): the joined text, split on "," as the timestamp list's separator
                let text = f.as_str();
                let parts: Vec<String> = text.split(',').map(str::to_string).collect();
                self.add(stamp_frame("TDOR", 0, &parts));
            }
        }
        if let Some(f) = self.pop("IPLS") {
            if !self.contains("TIPL") {
                let mut tipl = f.clone();
                tipl.id = "TIPL".into();
                self.add(tipl);
            }
        }
        for key in ["RVAD", "EQUA", "TRDA", "TSIZ", "TDAT", "TIME"] {
            self.pop(key);
        }
        for (_, f) in self.frames.iter_mut() {
            if f.id == "CHAP" || f.id == "CTOC" {
                if let Some(V::Tags(t)) = f.f.last_mut() {
                    t.update_to_v24();
                }
            }
        }
    }
}

fn stamp_frame(id: &str, enc: u8, texts: &[String]) -> Frame {
    Frame {
        id: id.into(),
        f: vec![V::U(enc.into()), V::Stamps(texts.iter().map(|t| Stamp::parse(t)).collect())],
        opt: vec![],
        salt: String::new(),
    }
}

/// `re.match('([0-9]{4})(-[0-9]{2}-[0-9]{2})?\Z', s)`
fn match_year(s: &str) -> Option<(String, Option<String>)> {
    let b = s.as_bytes();
    let d = |r: std::ops::Range<usize>| b.get(r.clone()).is_some_and(|x| x.iter().all(u8::is_ascii_digit));
    if b.len() == 4 && d(0..4) {
        return Some((s.to_string(), None));
    }
    if b.len() == 10 && d(0..4) && b[4] == b'-' && d(5..7) && b[7] == b'-' && d(8..10) {
        return Some((s[..4].to_string(), Some(s[4..].to_string())));
    }
    None
}

/// `re.match('([0-9]{2})([0-9]{2})\Z', s)`
fn match_2x2(s: &str) -> Option<(String, String)> {
    (s.len() == 4 && s.bytes().all(|c| c.is_ascii_digit())).then(|| (s[..2].to_string(), s[2..].to_string()))
}

/// Frame._upgrade_frame: a v2.2 frame as its v2.3/2.4 class (None: dropped).
fn upgrade(mut f: Frame) -> Option<Frame> {
    if f.id.len() != 3 {
        return Some(f);
    }
    let base = frames::v22_base(&f.id)?;
    if base.is_empty() {
        return None;
    }
    if f.id == "LNK" {
        // the linked frame's id: its v2.3/2.4 name, or padded to 4
        let id = f.f[0].s().to_string();
        let new = match frames::v22_base(&id) {
            Some(b) if !b.is_empty() => b.to_string(),
            Some(_) => "Frame".to_string(),
            None => format!("{id:<4}"),
        };
        f.f[0] = V::S(new);
    }
    f.id = base.to_string();
    Some(f)
}

/// save_frame for v2.4: header and data; an empty TextFrame writes nothing.
fn save_frame(f: &Frame) -> Result<Vec<u8>, String> {
    if frames::is_text_frame(&f.id) && f.as_str().is_empty() {
        return Ok(Vec::new());
    }
    let data = f.write_data()?;
    let mut out = Vec::with_capacity(data.len() + 10);
    out.extend_from_slice(f.id.as_bytes());
    out.extend_from_slice(&syncsafe_bytes(data.len())?);
    out.extend_from_slice(&[0, 0]);
    out.extend(data);
    Ok(out)
}

/// A tag header (ID3Header): the version, flags, size (with the 10-byte header) and extended header.
#[derive(Clone, Debug)]
pub struct Header {
    pub hdr: Hdr,
    pub size: usize,
    pub ext_len: Option<usize>,
}

#[derive(Debug)]
pub enum HeaderErr {
    /// ID3NoHeaderError and ID3UnsupportedVersionError: the caller may fall back to an ID3v1 tag
    NoHeader(String),
    Unsupported(String),
    Bad(String),
}

/// ID3Header(fileobj) at `data` (the bytes from the tag's offset to the end of the file).
pub fn parse_header(data: &[u8]) -> Result<Header, HeaderErr> {
    if data.len() < 10 {
        return Err(HeaderErr::NoHeader("too small".into()));
    }
    let (vmaj, flags, size) = (data[3], data[5], &data[6..10]);
    if &data[..3] != b"ID3" {
        return Err(HeaderErr::NoHeader("doesn't start with an ID3 tag".into()));
    }
    if !(2..=4).contains(&vmaj) {
        return Err(HeaderErr::Unsupported(format!("ID3v2.{vmaj} not supported")));
    }
    if size.iter().any(|b| b & 0x80 != 0) {
        return Err(HeaderErr::Bad("Header size not synchsafe".into()));
    }
    if (vmaj == 4 && flags & 15 != 0) || (vmaj == 3 && flags & 31 != 0) {
        return Err(HeaderErr::Bad(format!("has invalid flags {flags:#04x}")));
    }
    let mut hdr = Header { hdr: Hdr { version: vmaj, unsynch: flags & 128 != 0 }, size: syncsafe(size) as usize + 10, ext_len: None };
    if flags & 64 != 0 {
        let Some(ext) = data.get(10..14) else { return Err(HeaderErr::Bad("not enough data".into())) };
        let id = util::latin1(ext);
        if frames::is_frame(&id) {
            // iTunes sets the flag without an extended header
        } else {
            let extsize: i64 = if vmaj == 4 {
                if ext.iter().any(|b| b & 0x80 != 0) {
                    return Err(HeaderErr::Bad("Extended header size not synchsafe".into()));
                }
                syncsafe(ext) as i64 - 4
            } else {
                i64::from(u32::from_be_bytes([ext[0], ext[1], ext[2], ext[3]]))
            };
            if extsize < 0 {
                return Err(HeaderErr::Bad("invalid extended header size".into()));
            }
            if data.len() < 14 + extsize as usize {
                return Err(HeaderErr::Bad("not enough data".into()));
            }
            hdr.ext_len = Some(extsize as usize);
        }
    }
    Ok(hdr)
}

/// A loaded ID3 tag: the frames and the header it was read with (None: a new tag, or one made from ID3v1 alone).
#[derive(Clone, Debug)]
pub struct Id3 {
    pub tags: Tags,
    pub header: Option<Header>,
}

#[derive(Debug)]
pub enum LoadErr {
    NoHeader(String),
    Other(String),
}

impl Id3 {
    pub fn new() -> Id3 {
        Id3 { tags: Tags { unknown_version: 4, ..Tags::default() }, header: None }
    }

    /// ID3.load(translate=True, v2_version=4, load_v1=True): the tag at `offset` of `file`, the file's ID3v1 tag
    /// merged in.
    pub fn load(file: &[u8], offset: usize) -> Result<Id3, LoadErr> {
        let mut id3 = Id3::new();
        match parse_header(file.get(offset..).unwrap_or(&[])) {
            Err(HeaderErr::Bad(e)) => return Err(LoadErr::Other(e)),
            Err(e @ (HeaderErr::NoHeader(_) | HeaderErr::Unsupported(_))) => {
                let Some((frames, _)) = v1::find(file, 4) else {
                    return Err(match e {
                        HeaderErr::NoHeader(m) => LoadErr::NoHeader(m),
                        HeaderErr::Unsupported(m) | HeaderErr::Bad(m) => LoadErr::Other(m),
                    });
                };
                for f in frames {
                    if id3.tags.getall(&f.hash_key()).is_empty() {
                        id3.tags.add(f);
                    }
                }
            }
            Ok(h) => {
                let mut size = h.size - 10;
                let mut start = offset + 10;
                if let Some(ext) = h.ext_len {
                    size = size.checked_sub(4 + ext).ok_or_else(|| LoadErr::Other("negative size".into()))?;
                    start += 4 + ext;
                }
                let data = file.get(start..start + size).ok_or_else(|| LoadErr::Other("not enough data".into()))?;
                id3.tags.read(&h.hdr, data).map_err(|e| match e {
                    ReadErr::Fatal(m) => LoadErr::Other(m),
                    ReadErr::Junk => LoadErr::Other("junk".into()),
                })?;
                let v = if h.hdr.version == 4 { 4 } else { 3 };
                if let Some((frames, _)) = v1::find(file, v) {
                    for f in frames {
                        if id3.tags.getall(&f.hash_key()).is_empty() {
                            id3.tags.add(f);
                        }
                    }
                }
                id3.header = Some(h);
            }
        }
        id3.tags.update_to_v24();
        Ok(id3)
    }

    /// _prepare_data: the new tag (header, frames, padding) for a spot of `available` bytes at `start`, in a file of
    /// `file_len` bytes.
    pub fn prepare(&self, start: usize, available: usize, file_len: usize) -> Result<Vec<u8>, String> {
        let framedata = self.tags.write()?;
        let needed = framedata.len() + 10;
        let padding = default_padding(available as i64 - needed as i64, (file_len - start) as i64);
        let new_size = needed + padding as usize;
        let mut out = Vec::with_capacity(new_size);
        out.extend_from_slice(b"ID3\x04\x00\x00");
        out.extend_from_slice(&syncsafe_bytes(new_size - 10)?);
        out.extend(framedata);
        out.resize(new_size, 0);
        Ok(out)
    }

    /// ID3.save(v1=1, v2_version=4) of a file whose tag sits at its start (MP3): the new file's bytes.
    pub fn save_start(&self, file: &[u8]) -> Result<Vec<u8>, String> {
        let old_size = match parse_header(file) {
            Ok(h) => h.size,
            Err(HeaderErr::NoHeader(_)) => 0,
            Err(HeaderErr::Unsupported(m) | HeaderErr::Bad(m)) => return Err(m),
        };
        let data = self.prepare(0, old_size, file.len())?;
        let mut out = data;
        out.extend_from_slice(file.get(old_size..).unwrap_or(&[]));
        // __save_v1(v1=UPDATE): rewrite an ID3v1 tag that is there, add none
        if let Some((_, offset)) = v1::find(&out, 4) {
            let at = out.len() - offset;
            out.truncate(at);
            out.extend(v1::make(&self.tags)?);
        }
        Ok(out)
    }
}

impl Default for Id3 {
    fn default() -> Self {
        Id3::new()
    }
}

/// PaddingInfo.get_default_padding.
pub fn default_padding(padding: i64, size: i64) -> i64 {
    let high = 1024 * 10 + size.div_euclid(100);
    let low = 1024 + size.div_euclid(1000);
    if padding >= 0 {
        if padding > high { low } else { padding }
    } else {
        low
    }
}

/// TCON.genres of a frame.
pub fn genres_of(f: &Frame) -> Vec<String> {
    genres::parse(&f.values())
}

/// The frame kinds the Python names map to (collection._FRAMES and EasyID3's keys).
pub fn frame_kind(id: &str) -> Kind {
    frames::kind(id)
}
