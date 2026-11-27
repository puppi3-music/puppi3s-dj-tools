//! Audio file tags read and written as mutagen 1.48.1 does, byte for byte (docs/RUST.md stage 5), for the formats the
//! track analyzer reads (`AUDIO_EXTS`): MP3 and WAV/AIFF (ID3), FLAC (Vorbis comments), MP4 (M4A and Traktor's
//! .stem.mp4), Ogg Vorbis and Opus, ASF (WMA), and their audio length as mutagen computes it. The type of a file is chosen as `mutagen.File` chooses it: every type's score, the highest
//! wins, ties to the last name in sort order; a winner this crate doesn't port is reported as unsupported.
//!
//! The API follows the Python app's use of mutagen (collection.py `_open_tags`/`_get_tag`/`_set_tag`, `read_tags`,
//! traktor.py `file_tags`, analysis.py `_audio_length`): `easy` keys (genre, bpm, initialkey, artist, title, album)
//! as mutagen's Easy classes map them, or ID3 frames directly for WAV/AIFF ("id3" mode).

pub mod flac;
pub mod id3;
pub mod iff;
pub mod mp3;
pub mod mp4;
pub mod ogg;
pub mod asf;
pub mod printable;
pub mod util;
pub mod vorbis;

use id3::frames::{Frame, V};
use id3::{Id3, LoadErr};
use iff::Form;
use std::path::Path;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// what mutagen raises (its message, roughly)
    Format(String),
    /// a type mutagen.File would pick that this crate doesn't port
    Unsupported(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Format(m) => write!(f, "{m}"),
            Error::Unsupported(k) => write!(f, "{k} files are not supported by the Rust tags"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

impl From<String> for Error {
    fn from(m: String) -> Self {
        Error::Format(m)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// The type mutagen.File picks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Mp3,
    Flac,
    Wave,
    Aiff,
    Mp4,
    OggVorbis,
    OggOpus,
    Asf,
    Other(&'static str),
}

const ASF_GUID: [u8; 16] = [0x30, 0x26, 0xb2, 0x75, 0x8e, 0x66, 0xcf, 0x11, 0xa6, 0xd9, 0x00, 0xaa, 0x00, 0x62, 0xce, 0x6c];

/// mutagen.File's choice: each type's score from the file name and first 128 bytes (APEv2 also looks at the last
/// 160), the highest above 0, ties to the name that sorts last. None: no type scores.
pub fn detect(name: &str, file: &[u8], easy: bool) -> Option<Kind> {
    let h = &file[..file.len().min(128)];
    let lower = name.to_lowercase();
    let ends = |e: &str| lower.ends_with(e) as i64;
    let starts = |p: &[u8]| h.starts_with(p) as i64;
    let has = |p: &[u8]| h.windows(p.len()).any(|w| w == p) as i64;
    let ogg = starts(b"OggS");
    let footer = &file[file.len().saturating_sub(160)..];
    let ape = footer.windows(8).any(|w| w == b"APETAGEX") as i64;
    let mp3_start = [&b"ID3"[..], b"\xff\xf2", b"\xff\xf3", b"\xff\xfa", b"\xff\xfb"].iter().any(|p| h.starts_with(p)) as i64;
    let (mp3, tta, mp4, id3f) =
        if easy { ("EasyMP3", "EasyTrueAudio", "EasyMP4", "EasyID3FileType") } else { ("MP3", "TrueAudio", "MP4", "ID3FileType") };
    let scores: Vec<(i64, &'static str)> = vec![
        (mp3_start * 2 + ends(".mp3") + ends(".mp2") + ends(".mpg") + ends(".mpeg"), mp3),
        (starts(b"ID3") + starts(b"TTA") + ends(".tta") * 2, tta),
        (ogg * (has(b"\x80theora") + has(b"\x81theora")) * 2, "OggTheora"),
        (ogg * has(b"Speex   "), "OggSpeex"),
        (ogg * has(b"\x01vorbis"), "OggVorbis"),
        (ogg * (has(b"FLAC") + has(b"fLaC")), "OggFLAC"),
        (starts(b"fLaC") + ends(".flac") * 3, "FLAC"),
        (starts(b"FORM") * 2 + ends(".aif") + ends(".aiff") + ends(".aifc"), "AIFF"),
        (ape - starts(b"ID3"), "APEv2File"),
        (has(b"ftyp") + has(b"mp4"), mp4),
        (starts(b"ID3"), id3f),
        (starts(b"wvpk") * 2, "WavPack"),
        (starts(b"MP+") + starts(b"MPCK") + ends(".mpc"), "Musepack"),
        (starts(b"MAC ") + ends(".ape"), "MonkeysAudio"),
        (starts(b"OFR") + ends(".ofr") + ends(".ofs"), "OptimFROG"),
        (starts(&ASF_GUID) * 2, "ASF"),
        (ogg * has(b"OpusHead"), "OggOpus"),
        ((ends(".aac") | ends(".adts") | ends(".adif")) + has(b"ADIF"), "AAC"),
        (starts(b"\x0b\x77") * 2 + (ends(".ac3") | ends(".eac3")), "AC3"),
        (starts(b"MThd") & (ends(".mid") | ends(".midi")), "SMF"),
        (starts(b"tBaK") + ends(".tak"), "TAK"),
        (starts(b"DSD ") * 2 + ends(".dsf"), "DSF"),
        (starts(b"FRM8") * 2 + name.ends_with(".dff") as i64, "DSDIFF"),
        (starts(b"RIFF") + (h.get(8..12) == Some(b"WAVE")) as i64 + ends(".wav") + ends(".wave"), "WAVE"),
    ];
    let (score, best) = scores.into_iter().max_by(|a, b| a.cmp(b))?;
    if score <= 0 {
        return None;
    }
    Some(match best {
        "EasyMP3" | "MP3" => Kind::Mp3,
        "FLAC" => Kind::Flac,
        "WAVE" => Kind::Wave,
        "AIFF" => Kind::Aiff,
        "EasyMP4" | "MP4" => Kind::Mp4,
        "OggVorbis" => Kind::OggVorbis,
        "OggOpus" => Kind::OggOpus,
        "ASF" => Kind::Asf,
        other => Kind::Other(other),
    })
}

/// The tags of a loaded file.
#[derive(Clone, Debug)]
pub enum Tags {
    Id3(Option<Id3>),
    Flac(flac::Flac),
    Mp4(Option<mp4::Mp4Tags>),
    Ogg(ogg::Ogg),
    Asf(asf::Asf),
}

/// A file as mutagen.File(path, easy) loads it.
#[derive(Clone, Debug)]
pub struct TagFile {
    pub kind: Kind,
    pub tags: Tags,
    pub length: f64,
    data: Vec<u8>,
}

/// The EasyID3 keys that map straight to a text frame (and "initialkey", which collection.py registers).
const EASY_TEXT: &[(&str, &str)] = &[
    ("album", "TALB"), ("bpm", "TBPM"), ("compilation", "TCMP"), ("composer", "TCOM"), ("copyright", "TCOP"),
    ("encodedby", "TENC"), ("lyricist", "TEXT"), ("length", "TLEN"), ("media", "TMED"), ("mood", "TMOO"),
    ("grouping", "TIT1"), ("title", "TIT2"), ("version", "TIT3"), ("artist", "TPE1"), ("albumartist", "TPE2"),
    ("conductor", "TPE3"), ("arranger", "TPE4"), ("discnumber", "TPOS"), ("organization", "TPUB"),
    ("tracknumber", "TRCK"), ("author", "TOLY"), ("albumartistsort", "TSO2"), ("albumsort", "TSOA"),
    ("composersort", "TSOC"), ("artistsort", "TSOP"), ("titlesort", "TSOT"), ("isrc", "TSRC"),
    ("discsubtitle", "TSST"), ("language", "TLAN"), ("initialkey", "TKEY"),
];

/// EasyID3's TXXX keys: the descriptions.
const EASY_TXXX: &[&str] = &[
    "MusicBrainz Artist Id", "MusicBrainz Album Id", "MusicBrainz Album Artist Id", "MusicBrainz TRM Id",
    "MusicIP PUID", "MusicMagic Fingerprint", "MusicBrainz Album Status", "MusicBrainz Album Type",
    "MusicBrainz Album Release Country", "MusicBrainz Disc Id", "ASIN", "PERFORMER", "BARCODE", "CATALOGNUMBER",
    "MusicBrainz Release Track Id", "MusicBrainz Release Group Id", "MusicBrainz Work Id", "Acoustid Fingerprint",
    "Acoustid Id",
];

/// collection._FRAMES: the frames of "id3" mode (WAV/AIFF).
fn id3_frame(key: &str) -> Option<&'static str> {
    Some(match key {
        "genre" => "TCON",
        "bpm" => "TBPM",
        "initialkey" => "TKEY",
        "artist" => "TPE1",
        "title" => "TIT2",
        _ => return None,
    })
}

fn easy_frame(key: &str) -> Option<&'static str> {
    if key == "genre" {
        return Some("TCON");
    }
    EASY_TEXT.iter().find(|(k, _)| *k == key).map(|(_, f)| *f)
}

impl TagFile {
    /// mutagen.File(path, easy=easy). Ok(None): no type scores.
    pub fn open(path: &Path, easy: bool) -> Result<Option<TagFile>> {
        let data = std::fs::read(path)?;
        let name = path.to_string_lossy();
        let Some(kind) = detect(&name, &data, easy) else { return Ok(None) };
        let (tags, length) = match kind {
            Kind::Mp3 => {
                let tags = match Id3::load(&data, 0) {
                    Ok(t) => Some(t),
                    Err(LoadErr::NoHeader(_)) => None,
                    Err(LoadErr::Other(e)) => return Err(Error::Format(e)),
                };
                (Tags::Id3(tags), mp3::length(&data)?)
            }
            Kind::Wave => {
                let length = iff::length(Form::Wave, &data)?;
                (Tags::Id3(iff::load_id3(Form::Wave, &data)?), length)
            }
            Kind::Aiff => {
                let tags = iff::load_id3(Form::Aiff, &data)?;
                (Tags::Id3(tags), iff::length(Form::Aiff, &data)?)
            }
            Kind::Flac => {
                let f = flac::Flac::load(&data)?;
                let l = f.length;
                (Tags::Flac(f), l)
            }
            Kind::Mp4 => {
                let (l, t) = mp4::load(&data)?;
                (Tags::Mp4(t), l)
            }
            Kind::OggVorbis | Kind::OggOpus => {
                let codec = if kind == Kind::OggVorbis { ogg::Codec::Vorbis } else { ogg::Codec::Opus };
                let o = ogg::Ogg::load(&data, codec)?;
                let l = o.length;
                (Tags::Ogg(o), l)
            }
            Kind::Asf => {
                let a = asf::Asf::load(&data)?;
                let l = a.length;
                (Tags::Asf(a), l)
            }
            Kind::Other(k) => return Err(Error::Unsupported(k.to_string())),
        };
        Ok(Some(TagFile { kind, tags, length, data }))
    }

    /// collection._open_tags' mode: "id3" for WAV/AIFF (tags that are an ID3 object), else "easy".
    pub fn mode(&self) -> &'static str {
        match self.kind {
            Kind::Wave | Kind::Aiff => "id3",
            _ => "easy",
        }
    }

    /// `f.tags is not None`.
    pub fn has_tags(&self) -> bool {
        match &self.tags {
            Tags::Id3(t) => t.is_some(),
            Tags::Flac(f) => f.tags.is_some(),
            Tags::Mp4(t) => t.is_some(),
            Tags::Ogg(_) | Tags::Asf(_) => true,
        }
    }

    /// add_tags(): empty tags where there are none.
    pub fn add_tags(&mut self) {
        match &mut self.tags {
            Tags::Id3(t @ None) => *t = Some(Id3::new()),
            Tags::Flac(f) => {
                f.tags_mut();
            }
            Tags::Mp4(t @ None) => *t = Some(mp4::Mp4Tags::default()),
            _ => {}
        }
    }

    /// `not f.tags` with easy=True: no tags, or none of the keys the Easy class lists.
    pub fn easy_empty(&self) -> Result<bool> {
        match &self.tags {
            Tags::Id3(None) => Ok(true),
            Tags::Id3(Some(id3)) => {
                let t = &id3.tags;
                if self.mode() == "id3" {
                    return Ok(t.frames.is_empty());
                }
                if let Some(f) = t.get("UFID:http://musicbrainz.org") {
                    if !f.f[1].bytes().is_ascii() {
                        return Err(Error::Format("'ascii' codec can't decode".into()));
                    }
                    return Ok(false);
                }
                let any = EASY_TEXT.iter().any(|(_, id)| t.contains(id))
                    || ["TCON", "TDRC", "TDOR", "RVA2:*"].iter().any(|k| t.contains(k))
                    || t.get("TMCL").is_some_and(|f| matches!(&f.f[1], V::Pairs(p) if !p.is_empty()))
                    || !t.getall("WOAR").is_empty()
                    || !t.getall("RVA2").is_empty()
                    || EASY_TXXX.iter().any(|d| t.contains(&format!("TXXX:{d}")));
                Ok(!any)
            }
            Tags::Flac(f) => Ok(f.tags().is_none_or(|vc| vc.items.is_empty())),
            Tags::Mp4(t) => Ok(t.as_ref().is_none_or(|t| t.easy_empty())),
            Tags::Ogg(o) => Ok(o.tags.items.is_empty()),
            Tags::Asf(a) => Ok(a.tags.is_empty()),
        }
    }

    /// The first value of an easy key (`f.tags.get(key)[0]`), None where it's missing or the key isn't one.
    pub fn easy_first(&self, key: &str) -> Option<String> {
        if self.mode() == "id3" {
            return None; // WAV/AIFF tags are a plain ID3 object: keyed by frame id, so no easy key is found
        }
        match &self.tags {
            Tags::Id3(None) => None,
            Tags::Id3(Some(id3)) => {
                let f = id3.tags.get(easy_frame(key)?)?;
                if key == "genre" {
                    id3::genres_of(f).into_iter().next()
                } else {
                    f.values().into_iter().next()
                }
            }
            Tags::Flac(f) => f.tags()?.get(key)?.into_iter().next(),
            Tags::Mp4(t) => t.as_ref()?.easy_get(key)?.into_iter().next(),
            Tags::Ogg(o) => o.tags.get(key)?.into_iter().next(),
            Tags::Asf(a) => a.get(key).map(|v| v[0].to_str()),
        }
    }

    /// collection._get_tag(f, mode, key).
    pub fn get(&self, key: &str) -> Option<String> {
        if self.mode() == "id3" {
            let Tags::Id3(Some(id3)) = &self.tags else { return None };
            return id3.tags.get(id3_frame(key)?)?.values().into_iter().next();
        }
        self.easy_first(key)
    }

    /// collection._set_tag(f, mode, key, value): set one tag, or with None remove it. Err(KeyError message) where
    /// the format has no such field. The tags must be there (add_tags).
    pub fn set(&mut self, key: &str, value: Option<&str>) -> Result<()> {
        let mode = self.mode();
        match &mut self.tags {
            Tags::Id3(None) => Err(Error::Format("no tags".into())),
            Tags::Id3(Some(id3)) => {
                let t = &mut id3.tags;
                if mode == "id3" {
                    let id = id3_frame(key).ok_or_else(|| Error::Format(format!("KeyError: {key:?}")))?;
                    t.delall(id);
                    if let Some(v) = value {
                        t.add(Frame::text(id, 3, vec![v.to_string()]));
                    }
                    return Ok(());
                }
                let id = easy_frame(key).ok_or_else(|| Error::Format(format!("KeyError: {key:?} is not a valid key")))?;
                match value {
                    None => {
                        t.pop(id);
                    }
                    Some(v) => match t.get_mut(id) {
                        Some(f) => {
                            f.f[0] = V::U(3);
                            if let Some(texts) = f.texts_mut() {
                                *texts = vec![v.to_string()];
                            }
                        }
                        None => t.add(Frame::text(id, 3, vec![v.to_string()])),
                    },
                }
                Ok(())
            }
            Tags::Flac(f) => {
                let vc = f.tags_mut();
                vc.set(key, value).map_err(Error::Format)
            }
            Tags::Mp4(None) => Err(Error::Format("no tags".into())),
            Tags::Mp4(Some(t)) => t.easy_set(key, value).map_err(Error::Format),
            Tags::Ogg(o) => o.tags.set(key, value).map_err(Error::Format),
            Tags::Asf(a) => {
                a.set(key, value);
                Ok(())
            }
        }
    }

    /// traktor.file_tags: title, artist, album and comment the way it reads them (mutagen.File without easy).
    pub fn file_tags(&self) -> Option<[Option<String>; 4]> {
        match &self.tags {
            Tags::Id3(None) => None,
            Tags::Id3(Some(id3)) => {
                let t = &id3.tags;
                let first = |id: &str| t.get(id).and_then(|f| f.values().into_iter().next());
                let comm = t.getall("COMM").into_iter().find(|f| f.f[2].s().is_empty() && !f.values().is_empty());
                Some([first("TIT2"), first("TPE1"), first("TALB"), comm.and_then(|f| f.values().into_iter().next())])
            }
            Tags::Flac(f) => {
                let vc = f.tags()?;
                let first = |k: &str| vc.get(k).and_then(|v| v.into_iter().next());
                Some([first("title"), first("artist"), first("album"), first("comment").or_else(|| first("description"))])
            }
            Tags::Mp4(t) => {
                let t = t.as_ref()?;
                let first = |k: &str| t.get(k).and_then(|v| v.first_str());
                Some([first("\u{a9}nam"), first("\u{a9}ART"), first("\u{a9}alb"), first("\u{a9}cmt")])
            }
            Tags::Ogg(o) => {
                let first = |k: &str| o.tags.get(k).and_then(|v| v.into_iter().next());
                Some([first("title"), first("artist"), first("album"), first("comment").or_else(|| first("description"))])
            }
            Tags::Asf(a) => {
                let first = |k: &str| a.get(k).map(|v| v[0].to_str());
                Some([first("title"), first("artist"), first("album"), first("comment").or_else(|| first("description"))])
            }
        }
    }

    /// `((mutagen.File(path) or {}).get(key) or [None])[0]` without easy (gridfix's .stem.mp4 index reads the MP4 keys
    /// "\u{a9}ART" and "\u{a9}nam"): None where the key is missing. Err: the ValueError a Vorbis comment raises for
    /// a key it can't hold.
    pub fn raw_first(&self, key: &str) -> Result<Option<String>> {
        Ok(match &self.tags {
            Tags::Id3(_) => None, // ID3 keys are frame ids
            Tags::Mp4(t) => t.as_ref().and_then(|t| t.get(key)).and_then(|v| v.first_str()),
            // `mutagen.File(f) or {}`: a file whose tags have no keys is falsy, so nothing is looked up
            Tags::Flac(f) => match f.tags() {
                None => None,
                Some(vc) if vc.items.is_empty() => None,
                Some(_) if !vorbis::valid_key(key) => return Err(Error::Format(format!("{key:?} is not a valid key"))),
                Some(vc) => vc.get(key).and_then(|v| v.into_iter().next()),
            },
            Tags::Ogg(o) if o.tags.items.is_empty() => None,
            Tags::Ogg(o) => {
                if !vorbis::valid_key(key) {
                    return Err(Error::Format(format!("{key:?} is not a valid key")));
                }
                o.tags.get(key).and_then(|v| v.into_iter().next())
            }
            Tags::Asf(a) => a.get(key).map(|v| v[0].to_str()),
        })
    }

    /// The name of the type mutagen.File picked.
    pub fn kind_name(&self) -> &'static str {
        match self.kind {
            Kind::Mp3 => "MP3",
            Kind::Flac => "FLAC",
            Kind::Wave => "WAVE",
            Kind::Aiff => "AIFF",
            Kind::Mp4 => "MP4",
            Kind::OggVorbis => "OggVorbis",
            Kind::OggOpus => "OggOpus",
            Kind::Asf => "ASF",
            Kind::Other(k) => k,
        }
    }

    /// f.save(): the file rewritten in place.
    pub fn save(&mut self, path: &Path) -> Result<()> {
        let new = match (&self.tags, self.kind) {
            (Tags::Id3(Some(id3)), Kind::Mp3) => id3.save_start(&self.data)?,
            (Tags::Id3(Some(id3)), Kind::Wave) => iff::save_id3(Form::Wave, id3, &self.data)?,
            (Tags::Id3(Some(id3)), Kind::Aiff) => iff::save_id3(Form::Aiff, id3, &self.data)?,
            (Tags::Flac(f), _) => f.save(&self.data)?,
            (Tags::Mp4(Some(t)), _) => partial(path, t.save(&self.data))?,
            (Tags::Ogg(o), _) => partial(path, o.save(&self.data))?,
            (Tags::Asf(a), _) => {
                let mut a = a.clone();
                let new = a.save(&self.data)?;
                self.tags = Tags::Asf(a);
                new
            }
            _ => return Err(Error::Format("no tags to save".into())),
        };
        write_in_place(path, &new)?;
        self.data = new;
        Ok(())
    }
}

/// A save that mutagen can fail half-way through: the file gets what mutagen had written by then.
fn partial(path: &Path, r: std::result::Result<Vec<u8>, (Option<Vec<u8>>, String)>) -> Result<Vec<u8>> {
    match r {
        Ok(v) => Ok(v),
        Err((Some(written), e)) => {
            write_in_place(path, &written)?;
            Err(Error::Format(e))
        }
        Err((None, e)) => Err(Error::Format(e)),
    }
}

/// Write the new bytes into the same file (as mutagen does: same inode, so links, permissions and extended
/// attributes stay).
fn write_in_place(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
    f.seek(SeekFrom::Start(0))?;
    f.write_all(data)?;
    f.set_len(data.len() as u64)?;
    f.flush()
}

/// analysis._audio_length: mutagen.File(p).info.length, None where mutagen fails or no type scores.
pub fn audio_length(path: &Path) -> Option<f64> {
    TagFile::open(path, false).ok().flatten().map(|f| f.length)
}
