//! ID3v1 (mutagen's `_id3v1.py`): found in the last 131 bytes, read as v2 frames, written from the v2 frames.

use super::frames::{Frame, Stamp, V};
use super::{genres, Tags};
use crate::util;

/// find_id3v1: the frames of the file's ID3v1 tag and how many bytes from the end it starts (None: no tag).
pub fn find(file: &[u8], v2_version: u8) -> Option<(Vec<Frame>, usize)> {
    let data = &file[file.len().saturating_sub(131)..];
    let idx = data.windows(3).position(|w| w == b"TAG")?;
    if let Some(ape) = data.windows(8).position(|w| w == b"APETAGEX") {
        if idx == ape + 3 {
            return None;
        }
    }
    let frames = parse(&data[idx..], v2_version)?;
    Some((frames, data.len() - idx))
}

fn fix(b: &[u8]) -> String {
    let b = b.split(|&c| c == 0).next().unwrap_or(&[]);
    // bytes.strip(): ASCII whitespace
    let start = b.iter().position(|c| !c.is_ascii_whitespace() && *c != 0x0b).unwrap_or(b.len());
    let end = b.iter().rposition(|c| !c.is_ascii_whitespace() && *c != 0x0b).map_or(start, |e| e + 1);
    util::latin1(&b[start..end.max(start)])
}

/// ParseID3v1.
fn parse(data: &[u8], v2_version: u8) -> Option<Vec<Frame>> {
    if data.len() > 128 || data.len() < 124 {
        return None;
    }
    let year_len = data.len() - 124;
    let title = &data[3..33];
    let artist = &data[33..63];
    let album = &data[63..93];
    let year = &data[93..93 + year_len];
    let mut comment = &data[93 + year_len..123 + year_len];
    let genre = data[123 + year_len];
    let mut track = 0u8;
    if comment[28] == 0 {
        track = comment[29];
        comment = &comment[..28];
    }
    let (title, artist, album, year, comment) = (fix(title), fix(artist), fix(album), fix(year), fix(comment));
    let mut out = Vec::new();
    if !title.is_empty() {
        out.push(Frame::text("TIT2", 0, vec![title]));
    }
    if !artist.is_empty() {
        out.push(Frame::text("TPE1", 0, vec![artist]));
    }
    if !album.is_empty() {
        out.push(Frame::text("TALB", 0, vec![album]));
    }
    if !year.is_empty() {
        if v2_version == 3 {
            out.push(Frame::text("TYER", 0, vec![year]));
        } else {
            // TDRC(text=year): a str splits on "," into timestamps
            let stamps = year.split(',').map(Stamp::parse).collect();
            out.push(Frame { id: "TDRC".into(), f: vec![V::U(0), V::Stamps(stamps)], opt: vec![], salt: String::new() });
        }
    }
    if !comment.is_empty() {
        out.push(Frame {
            id: "COMM".into(),
            f: vec![V::U(0), V::S("eng".into()), V::S("ID3v1 Comment".into()), V::Texts(vec![comment])],
            opt: vec![],
            salt: String::new(),
        });
    }
    if track != 0 {
        out.push(Frame::text("TRCK", 0, vec![track.to_string()]));
    }
    if genre != 255 {
        out.push(Frame::text("TCON", 0, vec![genre.to_string()]));
    }
    Some(out)
}

/// MakeID3v1: the 128-byte tag from the v2 frames.
pub fn make(tags: &Tags) -> Result<Vec<u8>, String> {
    let field = |id: &str| -> Result<Vec<u8>, String> {
        match tags.get(id) {
            Some(f) => {
                let v = f.values();
                let first = v.first().ok_or("list index out of range")?;
                let mut b = util::to_latin1_replace(first);
                b.truncate(30);
                Ok(b)
            }
            None => Ok(Vec::new()),
        }
    };
    let pad30 = |mut b: Vec<u8>| {
        b.resize(30, 0);
        b
    };
    let title = pad30(field("TIT2")?);
    let artist = pad30(field("TPE1")?);
    let album = pad30(field("TALB")?);
    // only a frame keyed exactly "COMM" counts, and COMM frames are keyed "COMM:desc:lang": always empty
    let mut comment = pad30(field("COMM")?);
    let mut track = Vec::new();
    if let Some(f) = tags.get("TRCK") {
        let v = f.values();
        let first = v.first().ok_or("list index out of range")?;
        if let Some(n) = util::py_int(first.split('/').next().unwrap_or("")).filter(|n| (0..256).contains(n)) {
            comment.truncate(28);
            track = vec![0, n as u8];
        }
    }
    let mut genre = 0xffu8;
    if let Some(f) = tags.get("TCON") {
        if let Some(g) = genres::parse(&f.values()).first() {
            if let Some(i) = genres::GENRES.iter().position(|x| x == g) {
                genre = i as u8;
            }
        }
    }
    let year_text = if let Some(f) = tags.get("TDRC") {
        Some(f.as_str())
    } else {
        tags.get("TYER").map(|f| f.as_str())
    };
    let mut year = match year_text {
        Some(t) => util::ascii(t.as_bytes()).ok_or("'ascii' codec can't encode")?.into_bytes(),
        None => Vec::new(),
    };
    year.extend_from_slice(&[0; 4]);
    year.truncate(4);
    let mut out = b"TAG".to_vec();
    for part in [title, artist, album, year, comment, track] {
        out.extend(part);
    }
    out.push(genre);
    Ok(out)
}
