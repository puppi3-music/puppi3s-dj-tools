//! ID3v2 frames as mutagen's `_frames.py` and `_specs.py` define them: each frame class is a list of specs, read in
//! order from the frame's data and written back from the values (always as ID3v2.4, the only version this writes).

use super::{Hdr, Tags};
use crate::util::{self, Enc};

/// A spec (mutagen's `*Spec` classes).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Spec {
    Byte,
    Encoding,
    Integer,
    Sized(usize),
    Str(usize),
    Rva(bool),
    Binary,
    Text,
    Latin1,
    /// MultiSpec of EncodedTextSpec
    Texts,
    /// MultiSpec of TimeStampSpec
    Stamps,
    /// MultiSpec of two EncodedTextSpecs (involvement, person)
    Pairs,
    VolAdj,
    VolPeak,
    SyncText,
    KeyEvents,
    VolAdjs,
    AspiIndex,
    Frames,
    Latin1List,
}

/// ID3v2.4 date and time (mutagen's `ID3TimeStamp`): the year, month, day, hour, minute and second its text parses to.
#[derive(Clone, Debug, PartialEq)]
pub struct Stamp(pub [Option<i128>; 6]);

impl Stamp {
    pub fn parse(text: &str) -> Stamp {
        // splitre: [-T:/.]|\s+ over text + ":::::", the first six pieces, int() of each
        let padded = format!("{text}:::::");
        let mut pieces: Vec<String> = Vec::new();
        let mut cur = String::new();
        let mut chars = padded.chars().peekable();
        while let Some(c) = chars.next() {
            if matches!(c, '-' | 'T' | ':' | '/' | '.') {
                pieces.push(std::mem::take(&mut cur));
            } else if c.is_whitespace() {
                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                    chars.next();
                }
                pieces.push(std::mem::take(&mut cur));
            } else {
                cur.push(c);
            }
        }
        pieces.push(cur);
        let mut parts = [None; 6];
        for (i, p) in pieces.iter().take(6).enumerate() {
            parts[i] = util::py_int(p);
        }
        Stamp(parts)
    }

    pub fn text(&self) -> String {
        let seps = ['-', '-', ' ', ':', ':', 'x'];
        let mut out = String::new();
        for (i, part) in self.0.iter().enumerate() {
            let Some(v) = part else { break };
            if i == 0 {
                out.push_str(&format!("{v:04}"));
            } else {
                out.push_str(&format!("{v:02}"));
            }
            out.push(seps[i]);
        }
        out.pop();
        out
    }
}

/// A spec's value.
#[derive(Clone, Debug, PartialEq)]
pub enum V {
    U(u64),
    /// IntegerSpec: any length, big-endian without leading zeros
    Big(Vec<u8>),
    S(String),
    B(Vec<u8>),
    Texts(Vec<String>),
    Stamps(Vec<Stamp>),
    Pairs(Vec<(String, String)>),
    I16(i16),
    F(f64),
    Sync(Vec<(String, u32)>),
    Events(Vec<(i8, u32)>),
    Adjs(Vec<(u16, i16)>),
    Idx(Vec<u32>),
    Tags(Box<Tags>),
    List(Vec<String>),
    Rva,
}

impl V {
    pub fn u(&self) -> u64 {
        match self {
            V::U(v) => *v,
            _ => 0,
        }
    }
    pub fn s(&self) -> &str {
        match self {
            V::S(s) => s,
            _ => "",
        }
    }
    pub fn bytes(&self) -> &[u8] {
        match self {
            V::B(b) => b,
            _ => &[],
        }
    }
}

/// The base class a frame class derives from, where that decides how it behaves.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Text,
    Stamp,
    Url,
    UrlU,
    Paired,
    Other,
}

/// The ID3v2.3/2.4 frame classes (mutagen's `Frames`) and the base each derives from.
const FRAMES: &[(&str, Kind)] = &[
    ("AENC", Kind::Other), ("APIC", Kind::Other), ("ASPI", Kind::Other), ("CHAP", Kind::Other), ("COMM", Kind::Other),
    ("COMR", Kind::Other), ("CTOC", Kind::Other), ("ENCR", Kind::Other), ("EQU2", Kind::Other), ("ETCO", Kind::Other),
    ("GEOB", Kind::Other), ("GRID", Kind::Other), ("GRP1", Kind::Text), ("IPLS", Kind::Paired), ("LINK", Kind::Other),
    ("MCDI", Kind::Other), ("MLLT", Kind::Other), ("MVIN", Kind::Text), ("MVNM", Kind::Text), ("OWNE", Kind::Other),
    ("PCNT", Kind::Other), ("PCST", Kind::Other), ("POPM", Kind::Other), ("POSS", Kind::Other), ("PRIV", Kind::Other),
    ("RBUF", Kind::Other), ("RVA2", Kind::Other), ("RVAD", Kind::Other), ("RVRB", Kind::Other), ("SEEK", Kind::Other),
    ("SIGN", Kind::Other), ("SYLT", Kind::Other), ("SYTC", Kind::Other), ("TALB", Kind::Text), ("TBPM", Kind::Text),
    ("TCAT", Kind::Text), ("TCMP", Kind::Text), ("TCOM", Kind::Text), ("TCON", Kind::Text), ("TCOP", Kind::Text),
    ("TDAT", Kind::Text), ("TDEN", Kind::Stamp), ("TDES", Kind::Text), ("TDLY", Kind::Text), ("TDOR", Kind::Stamp),
    ("TDRC", Kind::Stamp), ("TDRL", Kind::Stamp), ("TDTG", Kind::Stamp), ("TENC", Kind::Text), ("TEXT", Kind::Text),
    ("TFLT", Kind::Text), ("TGID", Kind::Text), ("TIME", Kind::Text), ("TIPL", Kind::Paired), ("TIT1", Kind::Text),
    ("TIT2", Kind::Text), ("TIT3", Kind::Text), ("TKEY", Kind::Text), ("TKWD", Kind::Text), ("TLAN", Kind::Text),
    ("TLEN", Kind::Text), ("TMCL", Kind::Paired), ("TMED", Kind::Text), ("TMOO", Kind::Text), ("TOAL", Kind::Text),
    ("TOFN", Kind::Text), ("TOLY", Kind::Text), ("TOPE", Kind::Text), ("TORY", Kind::Text), ("TOWN", Kind::Text),
    ("TPE1", Kind::Text), ("TPE2", Kind::Text), ("TPE3", Kind::Text), ("TPE4", Kind::Text), ("TPOS", Kind::Text),
    ("TPRO", Kind::Text), ("TPUB", Kind::Text), ("TRCK", Kind::Text), ("TRDA", Kind::Text), ("TRSN", Kind::Text),
    ("TRSO", Kind::Text), ("TSIZ", Kind::Text), ("TSO2", Kind::Text), ("TSOA", Kind::Text), ("TSOC", Kind::Text),
    ("TSOP", Kind::Text), ("TSOT", Kind::Text), ("TSRC", Kind::Text), ("TSSE", Kind::Text), ("TSST", Kind::Text),
    ("TXXX", Kind::Other), ("TYER", Kind::Text), ("UFID", Kind::Other), ("USER", Kind::Other), ("USLT", Kind::Other),
    ("WCOM", Kind::UrlU), ("WCOP", Kind::Url), ("WFED", Kind::Url), ("WOAF", Kind::Url), ("WOAR", Kind::UrlU),
    ("WOAS", Kind::Url), ("WORS", Kind::Url), ("WPAY", Kind::Url), ("WPUB", Kind::Url), ("WXXX", Kind::Other),
];

/// The ID3v2.2 frame classes (mutagen's `Frames_2_2`) and the v2.3/2.4 class each upgrades to ("" for CRM, which
/// derives from Frame itself and is dropped).
const FRAMES_22: &[(&str, &str)] = &[
    ("BUF", "RBUF"), ("CNT", "PCNT"), ("COM", "COMM"), ("CRA", "AENC"), ("CRM", ""), ("ETC", "ETCO"), ("GEO", "GEOB"),
    ("GP1", "GRP1"), ("IPL", "IPLS"), ("LNK", "LINK"), ("MCI", "MCDI"), ("MLL", "MLLT"), ("MVI", "MVIN"),
    ("MVN", "MVNM"), ("PIC", "APIC"), ("POP", "POPM"), ("REV", "RVRB"), ("RVA", "RVAD"), ("SLT", "SYLT"),
    ("STC", "SYTC"), ("TAL", "TALB"), ("TBP", "TBPM"), ("TCM", "TCOM"), ("TCO", "TCON"), ("TCP", "TCMP"),
    ("TCR", "TCOP"), ("TDA", "TDAT"), ("TDY", "TDLY"), ("TEN", "TENC"), ("TFT", "TFLT"), ("TIM", "TIME"),
    ("TKE", "TKEY"), ("TLA", "TLAN"), ("TLE", "TLEN"), ("TMT", "TMED"), ("TOA", "TOPE"), ("TOF", "TOFN"),
    ("TOL", "TOLY"), ("TOR", "TORY"), ("TOT", "TOAL"), ("TP1", "TPE1"), ("TP2", "TPE2"), ("TP3", "TPE3"),
    ("TP4", "TPE4"), ("TPA", "TPOS"), ("TPB", "TPUB"), ("TRC", "TSRC"), ("TRD", "TRDA"), ("TRK", "TRCK"),
    ("TS2", "TSO2"), ("TSA", "TSOA"), ("TSC", "TSOC"), ("TSI", "TSIZ"), ("TSP", "TSOP"), ("TSS", "TSSE"),
    ("TST", "TSOT"), ("TT1", "TIT1"), ("TT2", "TIT2"), ("TT3", "TIT3"), ("TXT", "TEXT"), ("TXX", "TXXX"),
    ("TYE", "TYER"), ("UFI", "UFID"), ("ULT", "USLT"), ("WAF", "WOAF"), ("WAR", "WOAR"), ("WAS", "WOAS"),
    ("WCM", "WCOM"), ("WCP", "WCOP"), ("WPB", "WPUB"), ("WXX", "WXXX"),
];

pub fn is_frame(id: &str) -> bool {
    FRAMES.iter().any(|(k, _)| *k == id)
}

pub fn v22_base(id: &str) -> Option<&'static str> {
    FRAMES_22.iter().find(|(k, _)| *k == id).map(|(_, v)| *v)
}

pub fn kind(id: &str) -> Kind {
    if id.len() == 3 {
        return v22_base(id).filter(|b| !b.is_empty()).map_or(Kind::Other, kind);
    }
    FRAMES.iter().find(|(k, _)| *k == id).map_or(Kind::Other, |(_, k)| *k)
}

/// The classes derived from TextFrame: their values merge, and an empty one isn't written.
pub fn is_text_frame(id: &str) -> bool {
    matches!(kind(id), Kind::Text | Kind::Stamp) || matches!(id, "TXXX" | "COMM" | "TXX" | "COM")
}

/// (framespec, optionalspec) of a frame class.
pub fn specs(id: &str) -> (&'static [Spec], &'static [Spec]) {
    use Spec::*;
    match id {
        "TXXX" | "TXX" => (&[Encoding, Text, Texts], &[]),
        "WXXX" | "WXX" => (&[Encoding, Text, Latin1], &[]),
        "MCDI" | "MCI" => (&[Binary], &[]),
        "ETCO" | "ETC" => (&[Byte, KeyEvents], &[]),
        "MLLT" | "MLL" => (&[Sized(2), Sized(3), Sized(3), Byte, Byte, Binary], &[]),
        "SYTC" | "STC" => (&[Byte, Binary], &[]),
        "USLT" | "ULT" => (&[Encoding, Str(3), Text, Text], &[]),
        "SYLT" | "SLT" => (&[Encoding, Str(3), Byte, Byte, Text, SyncText], &[]),
        "COMM" | "COM" => (&[Encoding, Str(3), Text, Texts], &[]),
        "RVA2" => (&[Latin1, Byte, VolAdj, VolPeak], &[]),
        "EQU2" => (&[Byte, Latin1, VolAdjs], &[]),
        "RVAD" => (&[Rva(false)], &[]),
        "RVA" => (&[Rva(true)], &[]),
        "RVRB" | "REV" => (&[Sized(2), Sized(2), Byte, Byte, Byte, Byte, Byte, Byte, Byte, Byte], &[]),
        "APIC" => (&[Encoding, Latin1, Byte, Text, Binary], &[]),
        "PIC" => (&[Encoding, Str(3), Byte, Text, Binary], &[]),
        "PCNT" | "CNT" | "PCST" | "SEEK" => (&[Integer], &[]),
        "POPM" | "POP" => (&[Latin1, Byte], &[Integer]),
        "GEOB" | "GEO" => (&[Encoding, Latin1, Text, Text, Binary], &[]),
        "RBUF" | "BUF" => (&[Sized(3)], &[Byte, Sized(4)]),
        "AENC" | "CRA" => (&[Latin1, Sized(2), Sized(2), Binary], &[]),
        "LINK" => (&[Str(4), Latin1, Binary], &[]),
        "LNK" => (&[Str(3), Latin1, Binary], &[]),
        "POSS" => (&[Byte, Integer], &[]),
        "UFID" | "UFI" => (&[Latin1, Binary], &[]),
        "USER" => (&[Encoding, Str(3), Text], &[]),
        "OWNE" => (&[Encoding, Latin1, Str(8), Text], &[]),
        "COMR" => (&[Encoding, Latin1, Str(8), Latin1, Byte, Text, Text], &[Latin1, Binary]),
        "ENCR" | "GRID" => (&[Latin1, Byte, Binary], &[]),
        "CRM" => (&[Latin1, Latin1, Binary], &[]),
        "PRIV" => (&[Latin1, Binary], &[]),
        "SIGN" => (&[Byte, Binary], &[]),
        "ASPI" => (&[Sized(4), Sized(4), Sized(2), Byte, AspiIndex], &[]),
        "CHAP" => (&[Latin1, Sized(4), Sized(4), Sized(4), Sized(4), Frames], &[]),
        "CTOC" => (&[Latin1, Byte, Latin1List, Frames], &[]),
        _ => match kind(id) {
            Kind::Text => (&[Encoding, Texts], &[]),
            Kind::Stamp => (&[Encoding, Stamps], &[]),
            Kind::Url | Kind::UrlU => (&[Latin1], &[]),
            Kind::Paired => (&[Encoding, Pairs], &[]),
            Kind::Other => (&[], &[]),
        },
    }
}

/// A frame: its class name, its framespec values, the optionalspec values present, and APIC's salt.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub id: String,
    pub f: Vec<V>,
    pub opt: Vec<V>,
    pub salt: String,
}

/// Why a frame couldn't be read: Junk drops it (mutagen's ID3JunkFrameError); Fatal fails the whole load (an
/// exception mutagen doesn't catch, e.g. struct.error from a 1-byte RVA2 gain).
#[derive(Debug)]
pub enum ReadErr {
    Junk,
    Fatal(String),
}

impl Frame {
    pub fn text(id: &str, enc: u8, text: Vec<String>) -> Frame {
        Frame { id: id.into(), f: vec![V::U(enc.into()), V::Texts(text)], opt: vec![], salt: String::new() }
    }

    pub fn enc(&self) -> Enc {
        Enc::from_byte(self.f.first().map_or(0, |v| v.u()) as u8).unwrap_or(Enc::Utf16)
    }

    /// The text values of a TextFrame-derived frame.
    pub fn texts(&self) -> Option<&Vec<String>> {
        self.f.iter().find_map(|v| if let V::Texts(t) = v { Some(t) } else { None })
    }

    pub fn texts_mut(&mut self) -> Option<&mut Vec<String>> {
        self.f.iter_mut().find_map(|v| if let V::Texts(t) = v { Some(t) } else { None })
    }

    /// The values as strings, as TextFrame iterates them (timestamps as their text).
    pub fn values(&self) -> Vec<String> {
        for v in &self.f {
            match v {
                V::Texts(t) => return t.clone(),
                V::Stamps(s) => return s.iter().map(Stamp::text).collect(),
                _ => {}
            }
        }
        vec![]
    }

    /// `str(frame)` of a TextFrame-derived frame.
    pub fn as_str(&self) -> String {
        if kind(&self.id) == Kind::Stamp {
            self.values().join(",")
        } else {
            self.values().join("\0")
        }
    }

    pub fn hash_key(&self) -> String {
        let id = &self.id;
        let s = |i: usize| self.f.get(i).map_or("", |v| v.s()).to_string();
        let b = |i: usize| util::latin1(self.f.get(i).map_or(&[][..], |v| v.bytes()));
        match id.as_str() {
            "TXXX" | "WXXX" => format!("{id}:{}", s(1)),
            "COMM" | "USLT" | "SYLT" => format!("{id}:{}:{}", s(if id == "SYLT" { 4 } else { 2 }), s(1)),
            "RVA2" => format!("{id}:{}", s(0)),
            "EQU2" => format!("{id}:{}", s(1)),
            "APIC" => format!("{id}:{}{}", s(3), self.salt),
            "POPM" | "AENC" | "UFID" | "ENCR" | "CHAP" | "CTOC" => format!("{id}:{}", s(0)),
            "GEOB" => format!("{id}:{}", s(3)),
            "LINK" => format!("{id}:{}:{}:{}", s(0), s(1), b(2)),
            "USER" => format!("{id}:{}", s(1)),
            "COMR" => format!("{id}:{}", util::latin1(&self.write_data().unwrap_or_default())),
            "GRID" => format!("{id}:{}", self.f.get(1).map_or(0, |v| v.u())),
            "PRIV" => format!("{id}:{}:{}", s(0), b(1)),
            "SIGN" => format!("{id}:{}:{}", self.f.first().map_or(0, |v| v.u()), b(1)),
            _ if kind(id) == Kind::UrlU => format!("{id}:{}", s(0)),
            _ => id.clone(),
        }
    }

    /// Frame._fromData + _readData: the frame's values from its (flag-decoded) data.
    pub fn from_data(id: &str, hdr: &Hdr, flags: u16, data: &[u8]) -> Result<Frame, ReadErr> {
        let data = decode_flags(hdr, flags, data)?;
        let (fspec, ospec) = specs(id);
        let mut frame = Frame { id: id.into(), f: Vec::new(), opt: Vec::new(), salt: String::new() };
        let mut rest: Vec<u8> = data;
        for spec in fspec {
            if rest.is_empty() && !handles_nodata(*spec) {
                return Err(ReadErr::Junk);
            }
            let (v, r) = read_spec(*spec, hdr, &frame.f, &rest)?;
            frame.f.push(v);
            rest = r;
        }
        for spec in ospec {
            if rest.is_empty() && !handles_nodata(*spec) {
                break;
            }
            let (v, r) = read_spec(*spec, hdr, &frame.f, &rest)?;
            frame.opt.push(v);
            rest = r;
        }
        Ok(frame)
    }

    /// _writeData for ID3v2.4. Err where mutagen raises (text that doesn't fit the encoding, a value out of range).
    pub fn write_data(&self) -> Result<Vec<u8>, String> {
        let (fspec, ospec) = specs(&self.id);
        let enc = self.enc();
        let mut out = Vec::new();
        for (spec, v) in fspec.iter().zip(&self.f).chain(ospec.iter().zip(&self.opt)) {
            write_spec(*spec, enc, &self.f, v, &mut out)?;
        }
        Ok(out)
    }
}

fn handles_nodata(spec: Spec) -> bool {
    matches!(spec, Spec::Binary | Spec::Frames)
}

const FLAG23_COMPRESS: u16 = 0x80;
const FLAG23_ENCRYPT: u16 = 0x40;
const FLAG24_COMPRESS: u16 = 0x08;
const FLAG24_ENCRYPT: u16 = 0x04;
const FLAG24_UNSYNCH: u16 = 0x02;
const FLAG24_DATALEN: u16 = 0x01;

/// The frame flags' effect on its data. Ok(None)-like cases: an encrypted frame is Fatal("encrypted"), which the
/// caller keeps as an unknown frame.
fn decode_flags(hdr: &Hdr, flags: u16, data: &[u8]) -> Result<Vec<u8>, ReadErr> {
    let mut data = data.to_vec();
    if hdr.version >= 4 {
        let mut datalen = Vec::new();
        if flags & (FLAG24_COMPRESS | FLAG24_DATALEN) != 0 {
            let n = data.len().min(4);
            datalen = data[..n].to_vec();
            data = data[n..].to_vec();
        }
        if flags & FLAG24_UNSYNCH != 0 || hdr.unsynch {
            if let Ok(d) = unsynch_decode(&data) {
                data = d;
            }
        }
        if flags & FLAG24_ENCRYPT != 0 {
            return Err(ReadErr::Fatal("encrypted".into()));
        }
        if flags & FLAG24_COMPRESS != 0 {
            data = match zlib(&data) {
                Some(d) => d,
                None => {
                    let mut with = datalen;
                    with.extend_from_slice(&data);
                    zlib(&with).ok_or(ReadErr::Junk)?
                }
            };
        }
    } else if hdr.version == 3 {
        if flags & FLAG23_COMPRESS != 0 {
            if data.len() < 4 {
                return Err(ReadErr::Junk);
            }
            data = data[4..].to_vec();
        }
        if flags & FLAG23_ENCRYPT != 0 {
            return Err(ReadErr::Fatal("encrypted".into()));
        }
        if flags & FLAG23_COMPRESS != 0 {
            data = zlib(&data).ok_or(ReadErr::Junk)?;
        }
    }
    Ok(data)
}

/// Python's zlib.decompress: a whole zlib stream (data after its end is ignored).
fn zlib(data: &[u8]) -> Option<Vec<u8>> {
    use miniz_oxide::inflate::core::{decompress, inflate_flags, DecompressorOxide};
    use miniz_oxide::inflate::TINFLStatus;
    let mut st = DecompressorOxide::new();
    let mut out = vec![0u8; data.len().max(64) * 4];
    let mut in_pos = 0;
    let mut out_pos = 0;
    loop {
        let flags = inflate_flags::TINFL_FLAG_PARSE_ZLIB_HEADER | inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
        let (status, read, written) = decompress(&mut st, &data[in_pos..], &mut out, out_pos, flags);
        in_pos += read;
        out_pos += written;
        match status {
            TINFLStatus::Done => {
                out.truncate(out_pos);
                return Some(out);
            }
            TINFLStatus::HasMoreOutput => {
                let n = out.len() * 2;
                out.resize(n, 0);
            }
            _ => return None,
        }
    }
}

/// mutagen's `unsynch.decode`.
pub fn unsynch_decode(value: &[u8]) -> Result<Vec<u8>, ()> {
    let frags: Vec<&[u8]> = value.split(|&b| b == 0xff).collect();
    if frags.len() > 1 && frags.last().is_some_and(|f| f.is_empty()) {
        return Err(());
    }
    let mut out = Vec::with_capacity(value.len());
    for (i, f) in frags.iter().enumerate() {
        if i == 0 {
            out.extend_from_slice(f);
            continue;
        }
        if f.is_empty() || f[0] >= 224 {
            return Err(());
        }
        out.push(0xff);
        out.extend_from_slice(if f[0] == 0 { &f[1..] } else { f });
    }
    Ok(out)
}

/// EncodedTextSpec.read: the text with mutagen's fix-ups for UTF-16 data missing a byte or a BOM.
fn read_text(hdr: &Hdr, enc: Enc, data: &[u8]) -> Result<(String, Vec<u8>), ReadErr> {
    let mut tries: Vec<Vec<u8>> = vec![data.to_vec()];
    match enc {
        Enc::Utf16Be => tries.push([data, b"\0"].concat()),
        Enc::Utf16 => {
            tries.push([data, b"\0"].concat());
            tries.push([&[0xff, 0xfe][..], data].concat());
            tries.push([&[0xff, 0xfe][..], data, b"\0"].concat());
        }
        _ => {}
    }
    for t in &tries {
        if let Ok((value, rest, _)) = util::decode_terminated(t, enc) {
            let mut rest = rest.to_vec();
            if hdr.version < 4 && rest.iter().all(|&b| b == 0) {
                rest.clear();
            }
            return Ok((value, rest));
        }
    }
    Err(ReadErr::Junk)
}

fn read_spec(spec: Spec, hdr: &Hdr, f: &[V], data: &[u8]) -> Result<(V, Vec<u8>), ReadErr> {
    let enc = || Enc::from_byte(f.first().map_or(0, |v| v.u()) as u8).unwrap_or(Enc::Utf16);
    let own = |v: V, rest: Vec<u8>| (v, rest);
    Ok(match spec {
        Spec::Byte => (V::U(data[0].into()), data[1..].to_vec()),
        Spec::Encoding => {
            if data[0] > 3 {
                return Err(ReadErr::Junk);
            }
            (V::U(data[0].into()), data[1..].to_vec())
        }
        Spec::Integer => {
            let start = data.iter().position(|&b| b != 0).unwrap_or(data.len());
            (V::Big(data[start..].to_vec()), data[data.len()..].to_vec())
        }
        Spec::Sized(n) => {
            let n = n.min(data.len());
            (V::U(util::be_uint(&data[..n])), data[n..].to_vec())
        }
        Spec::Str(n) => {
            let n = n.min(data.len());
            (V::S(util::ascii(&data[..n]).ok_or(ReadErr::Junk)?), data[n..].to_vec())
        }
        Spec::Rva(stereo_only) => {
            let max_values = if stereo_only { 4 } else { 12 };
            let _flags = data[0];
            let rest = &data[1..];
            if rest.is_empty() {
                return Err(ReadErr::Junk);
            }
            let bits = rest[0] as usize;
            if bits == 0 {
                return Err(ReadErr::Junk);
            }
            let per = bits.div_ceil(8);
            let mut rest = &rest[1..];
            let mut n = 0;
            while rest.len() >= per && n < max_values {
                rest = &rest[per..];
                n += 1;
            }
            if n < 2 {
                return Err(ReadErr::Junk);
            }
            (V::Rva, rest.to_vec())
        }
        Spec::Binary => (V::B(data.to_vec()), data[data.len()..].to_vec()),
        Spec::Text => {
            let (s, rest) = read_text(hdr, enc(), data)?;
            own(V::S(s), rest)
        }
        Spec::Latin1 => match data.iter().position(|&b| b == 0) {
            Some(i) => (V::S(util::latin1(&data[..i])), data[i + 1..].to_vec()),
            None => (V::S(util::latin1(data)), data[data.len()..].to_vec()),
        },
        Spec::Texts | Spec::Stamps => {
            let mut values = Vec::new();
            let mut rest = data.to_vec();
            while !rest.is_empty() {
                let (s, r) = read_text(hdr, enc(), &rest)?;
                values.push(s);
                rest = r;
            }
            let v = if spec == Spec::Texts {
                V::Texts(values)
            } else {
                V::Stamps(values.iter().map(|s| Stamp::parse(s)).collect())
            };
            own(v, rest)
        }
        Spec::Pairs => {
            let mut values = Vec::new();
            let mut rest = data.to_vec();
            while !rest.is_empty() {
                let (a, r) = read_text(hdr, enc(), &rest)?;
                let (b, r) = read_text(hdr, enc(), &r)?;
                values.push((a, b));
                rest = r;
            }
            own(V::Pairs(values), rest)
        }
        Spec::VolAdj => {
            if data.len() < 2 {
                return Err(ReadErr::Fatal("unpack requires a buffer of 2 bytes".into()));
            }
            (V::I16(i16::from_be_bytes([data[0], data[1]])), data[2..].to_vec())
        }
        Spec::VolPeak => {
            let bits = data[0] as u32;
            let vol_bytes = 4.min((bits + 7) >> 3) as usize;
            if vol_bytes + 1 > data.len() {
                return Err(ReadErr::Junk);
            }
            let shift = ((8 - (bits & 7)) & 7) + (4 - vol_bytes as u32) * 8;
            let peak = util::be_uint(&data[1..1 + vol_bytes]) << shift;
            (V::F(peak as f64 / 2147483647.0), data[1 + vol_bytes..].to_vec())
        }
        Spec::SyncText => {
            let mut texts = Vec::new();
            let mut rest = data;
            while !rest.is_empty() {
                // strict: no terminator is an error
                let (s, r, found) = util::decode_terminated(rest, enc()).map_err(|_| ReadErr::Junk)?;
                if !found {
                    return Err(ReadErr::Junk);
                }
                if r.len() < 4 {
                    return Err(ReadErr::Junk);
                }
                texts.push((s, u32::from_be_bytes([r[0], r[1], r[2], r[3]])));
                rest = &r[4..];
            }
            (V::Sync(texts), data[data.len()..].to_vec())
        }
        Spec::KeyEvents => {
            let mut ev = Vec::new();
            let mut rest = data;
            while rest.len() >= 5 {
                ev.push((rest[0] as i8, u32::from_be_bytes([rest[1], rest[2], rest[3], rest[4]])));
                rest = &rest[5..];
            }
            (V::Events(ev), rest.to_vec())
        }
        Spec::VolAdjs => {
            let mut adj: Vec<(u16, i16)> = Vec::new();
            let mut rest = data;
            while rest.len() >= 4 {
                let freq = u16::from_be_bytes([rest[0], rest[1]]);
                let a = i16::from_be_bytes([rest[2], rest[3]]);
                match adj.iter_mut().find(|(f, _)| *f == freq) {
                    Some(e) => e.1 = a,
                    None => adj.push((freq, a)),
                }
                rest = &rest[4..];
            }
            adj.sort_by(|x, y| x.0.cmp(&y.0));
            (V::Adjs(adj), rest.to_vec())
        }
        Spec::AspiIndex => {
            let n = f.get(2).map_or(0, |v| v.u()) as usize;
            let size = match f.get(3).map_or(0, |v| v.u()) {
                16 => 2,
                8 => 1,
                _ => return Err(ReadErr::Junk),
            };
            if data.len() < n * size {
                return Err(ReadErr::Junk);
            }
            let idx = data[..n * size].chunks(size).map(|c| util::be_uint(c) as u32).collect();
            (V::Idx(idx), data[n * size..].to_vec())
        }
        Spec::Frames => {
            let mut tags = Tags::default();
            let rest = tags.read(hdr, data)?;
            own(V::Tags(Box::new(tags)), rest)
        }
        Spec::Latin1List => {
            let count = data[0] as usize;
            let mut rest = &data[1..];
            let mut entries = Vec::new();
            for _ in 0..count {
                let (v, r) = match rest.iter().position(|&b| b == 0) {
                    Some(i) => (util::latin1(&rest[..i]), &rest[i + 1..]),
                    None => (util::latin1(rest), &rest[rest.len()..]),
                };
                entries.push(v);
                rest = r;
            }
            (V::List(entries), rest.to_vec())
        }
    })
}

fn put_text(s: &str, enc: Enc, out: &mut Vec<u8>) -> Result<(), String> {
    out.extend(util::encode(s, enc).ok_or_else(|| format!("'latin-1' codec can't encode {s:?}"))?);
    out.extend_from_slice(util::terminator(enc));
    Ok(())
}

fn write_spec(spec: Spec, enc: Enc, f: &[V], v: &V, out: &mut Vec<u8>) -> Result<(), String> {
    match (spec, v) {
        (Spec::Byte | Spec::Encoding, V::U(x)) => out.push(u8::try_from(*x).map_err(|_| "byte must be in range(0, 256)")?),
        (Spec::Integer, V::Big(b)) => {
            out.extend(std::iter::repeat_n(0u8, 4usize.saturating_sub(b.len())));
            out.extend_from_slice(b);
        }
        (Spec::Sized(n), V::U(x)) => {
            if n < 8 && *x >> (8 * n) != 0 {
                return Err(format!("Value too wide (>{n} bytes)"));
            }
            out.extend_from_slice(&x.to_be_bytes()[8 - n..]);
        }
        (Spec::Str(n), V::S(s)) => {
            let mut b = util::ascii(s.as_bytes()).ok_or("not ascii")?.into_bytes();
            b.resize(n.max(b.len()), 0);
            b.truncate(n);
            out.extend(b);
        }
        (Spec::Binary, V::B(b)) => out.extend_from_slice(b),
        (Spec::Text, V::S(s)) => put_text(s, enc, out)?,
        (Spec::Latin1, V::S(s)) => {
            out.extend(util::to_latin1(s).ok_or("'latin-1' codec can't encode")?);
            out.push(0);
        }
        (Spec::Texts, V::Texts(t)) => {
            for s in t {
                put_text(s, enc, out)?;
            }
        }
        (Spec::Stamps, V::Stamps(t)) => {
            for s in t {
                put_text(&s.text().replace(' ', "T"), enc, out)?;
            }
        }
        (Spec::Pairs, V::Pairs(p)) => {
            for (a, b) in p {
                put_text(a, enc, out)?;
                put_text(b, enc, out)?;
            }
        }
        (Spec::VolAdj, V::I16(x)) => out.extend_from_slice(&x.to_be_bytes()),
        (Spec::VolPeak, V::F(x)) => {
            let n = util::intround(x * 32768.0);
            if !(0..=65535).contains(&n) {
                return Err("not in range".into());
            }
            out.push(0x10);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        (Spec::SyncText, V::Sync(t)) => {
            for (s, time) in t {
                put_text(s, enc, out)?;
                out.extend_from_slice(&time.to_be_bytes());
            }
        }
        (Spec::KeyEvents, V::Events(e)) => {
            for (a, b) in e {
                out.push(*a as u8);
                out.extend_from_slice(&b.to_be_bytes());
            }
        }
        (Spec::VolAdjs, V::Adjs(a)) => {
            for (freq, adj) in a {
                out.extend_from_slice(&freq.to_be_bytes());
                out.extend_from_slice(&adj.to_be_bytes());
            }
        }
        (Spec::AspiIndex, V::Idx(idx)) => {
            let n = f.get(2).map_or(0, |v| v.u()) as usize;
            let b = f.get(3).map_or(0, |v| v.u());
            if (b != 8 && b != 16) || idx.len() != n {
                return Err("invalid ASPI".into());
            }
            for &x in idx {
                if b == 16 {
                    out.extend_from_slice(&u16::try_from(x).map_err(|_| "ushort format requires 0 <= number <= 65535")?.to_be_bytes());
                } else {
                    out.push(u8::try_from(x).map_err(|_| "ubyte format requires 0 <= number <= 255")?);
                }
            }
        }
        (Spec::Frames, V::Tags(t)) => out.extend(t.write()?),
        (Spec::Latin1List, V::List(l)) => {
            out.push(u8::try_from(l.len()).map_err(|_| "byte must be in range(0, 256)")?);
            for s in l {
                out.extend(util::to_latin1(s).ok_or("'latin-1' codec can't encode")?);
                out.push(0);
            }
        }
        (Spec::Rva(_), _) => return Err("RVAD frames are not written".into()),
        _ => return Err(format!("bad value for {spec:?}")),
    }
    Ok(())
}
