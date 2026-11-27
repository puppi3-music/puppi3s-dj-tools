//! WAV (RIFF) and AIFF (IFF) as mutagen's `_iff.py`, `_riff.py`, `wave.py` and `aiff.py` handle them: the ID3 tag
//! in an "id3 " / "ID3 " chunk, the chunk resized in place, and the length from the fmt/data or COMM chunk.

use crate::id3::{Id3, LoadErr};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Form {
    Wave,
    Aiff,
}

#[derive(Clone, Debug)]
struct Chunk {
    id: String,
    offset: usize,
    data_size: usize,
}

impl Chunk {
    fn data_offset(&self) -> usize {
        self.offset + 8
    }
    fn size(&self) -> usize {
        8 + self.data_size + self.data_size % 2
    }
}

/// The root chunk and its direct subchunks.
struct IffFile {
    form: Form,
    root: Chunk,
    subs: Vec<Chunk>,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 4 && id.chars().all(|c| (' '..='~').contains(&c))
}

fn read_u32(form: Form, b: &[u8]) -> usize {
    let a = [b[0], b[1], b[2], b[3]];
    (if form == Form::Wave { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) }) as usize
}

fn write_u32(form: Form, v: usize) -> [u8; 4] {
    if form == Form::Wave { (v as u32).to_le_bytes() } else { (v as u32).to_be_bytes() }
}

/// IffChunk.parse: the chunk at `at` (Err: EmptyChunk or InvalidChunk).
fn parse_chunk(form: Form, file: &[u8], at: usize) -> Result<Chunk, String> {
    let h = file.get(at..at + 8).ok_or("Header size < 8")?;
    let id = crate::util::ascii(&h[..4]).ok_or("invalid chunk id")?;
    // str.rstrip(): whitespace, which for ASCII includes \x0b to \x0d and \x1c to \x1f
    let id = id.trim_end_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r' | '\x1c'..='\x1f')).to_string();
    if !valid_id(&id) {
        return Err(format!("Invalid chunk ID {id:?}"));
    }
    let data_size = read_u32(form, &h[4..]);
    let container = match form {
        Form::Wave => id == "RIFF" || id == "LIST",
        Form::Aiff => id == "FORM",
    };
    if container && data_size < 4 {
        return Err("Container chunk data size < 4".into());
    }
    if container && file.get(at + 8..(at + 12).min(file.len())).is_some_and(|n| !n.is_ascii()) {
        // init_container raises a plain error here, which stops the whole load
        return Err("fatal: container name not ascii".into());
    }
    Ok(Chunk { id, offset: at, data_size })
}

impl IffFile {
    fn load(form: Form, file: &[u8]) -> Result<IffFile, String> {
        let root = parse_chunk(form, file, 0)?;
        let want = if form == Form::Wave { "RIFF" } else { "FORM" };
        if root.id != want {
            return Err(format!("Root chunk must be a {want} chunk, got {}", root.id));
        }
        let name = file.get(8..12).ok_or("not enough data")?;
        if form == Form::Wave && name != b"WAVE" {
            return Err("Expected RIFF/WAVE.".into());
        }
        if form == Form::Aiff && !name.is_ascii() {
            return Err("invalid name".into());
        }
        let mut subs = Vec::new();
        let mut next = root.data_offset() + 4;
        while next < root.offset + root.size() {
            let c = match parse_chunk(form, file, next) {
                Ok(c) => c,
                Err(e) if e.starts_with("fatal: ") => return Err(e[7..].to_string()),
                Err(_) => break,
            };
            next = c.offset + c.size();
            subs.push(c);
        }
        let mut f = IffFile { form, root, subs };
        if form == Form::Wave {
            if let Some(c) = f.subs.iter_mut().find(|c| c.id == "ID3") {
                c.id = "id3".into();
            }
        }
        Ok(f)
    }

    fn find(&self, id: &str) -> Option<usize> {
        self.subs.iter().position(|c| c.id == id)
    }

    fn tag_id(&self) -> &'static str {
        if self.form == Form::Wave { "id3" } else { "ID3" }
    }

    /// _get_actual_data_size: the data and pad byte, or as much of it as the file holds.
    fn actual_size(c: &Chunk, file_len: usize) -> usize {
        (c.data_size + c.data_size % 2).min(file_len.saturating_sub(c.data_offset()))
    }
}

/// The audio length (WaveStreamInfo / AIFFInfo).
pub fn length(form: Form, file: &[u8]) -> Result<f64, String> {
    let f = IffFile::load(form, file)?;
    let read = |c: &Chunk| &file[c.data_offset().min(file.len())..(c.data_offset() + c.data_size).min(file.len())];
    match form {
        Form::Wave => {
            let fmt = f.find("fmt").ok_or("'No \\'fmt\\' chunk found'")?;
            let d = read(&f.subs[fmt]);
            if d.len() < 16 {
                return Err("invalid fmt chunk".into());
            }
            let sample_rate = u32::from_le_bytes([d[4], d[5], d[6], d[7]]);
            let block_align = u16::from_le_bytes([d[12], d[13]]);
            let mut samples = 0.0;
            if block_align > 0 {
                if let Some(i) = f.find("data") {
                    samples = f.subs[i].data_size as f64 / f64::from(block_align);
                }
            }
            Ok(if sample_rate > 0 { samples / f64::from(sample_rate) } else { 0.0 })
        }
        Form::Aiff => {
            let comm = f.find("COMM").ok_or("'No \\'COMM\\' chunk found'")?;
            let d = read(&f.subs[comm]);
            if d.len() < 18 {
                return Err("invalid COMM chunk".into());
            }
            let frames = u32::from_be_bytes([d[2], d[3], d[4], d[5]]);
            let rate = read_float(&d[8..18])?;
            if rate < 0 {
                return Err("Invalid sample rate".into());
            }
            Ok(if rate != 0 { f64::from(frames) / rate as f64 } else { 0.0 })
        }
    }
}

/// aiff.read_float then int(): an 80-bit extended float, truncated.
fn read_float(b: &[u8]) -> Result<i64, String> {
    let mut expon = i64::from(i16::from_be_bytes([b[0], b[1]]));
    let himant = u64::from(u32::from_be_bytes([b[2], b[3], b[4], b[5]]));
    let lomant = u64::from(u32::from_be_bytes([b[6], b[7], b[8], b[9]]));
    let mut sign = 1.0;
    if expon < 0 {
        sign = -1.0;
        expon += 32768;
    }
    let f = if expon == 0 && himant == 0 && lomant == 0 {
        0.0
    } else if expon == 32767 {
        return Err("inf and nan not supported".into());
    } else {
        ((himant * 4294967296 + lomant) as f64) * 2f64.powf((expon - 16383 - 63) as f64)
    };
    let v = sign * f;
    if !v.is_finite() {
        return Err("Invalid sample rate".into());
    }
    Ok(v.trunc() as i64)
}

/// The ID3 tag in the file's tag chunk (None: no chunk or no tag in it).
pub fn load_id3(form: Form, file: &[u8]) -> Result<Option<Id3>, String> {
    let f = IffFile::load(form, file)?;
    let Some(i) = f.find(f.tag_id()) else { return Ok(None) };
    match Id3::load(file, f.subs[i].data_offset()) {
        Ok(t) => Ok(Some(t)),
        Err(LoadErr::NoHeader(_)) => Ok(None),
        Err(LoadErr::Other(e)) => Err(e),
    }
}

/// IffID3.save / _WaveID3.save: the new file's bytes.
pub fn save_id3(form: Form, id3: &Id3, file: &[u8]) -> Result<Vec<u8>, String> {
    let mut buf = file.to_vec();
    let mut f = IffFile::load(form, &buf)?;
    let tag_id = f.tag_id();
    if f.find(tag_id).is_none() {
        // insert_chunk: an empty chunk after the root's data, the root's size grown by its 8 bytes
        let next = f.root.data_offset() + IffFile::actual_size(&f.root, buf.len());
        let mut header = format!("{tag_id:<4}").into_bytes();
        header.extend_from_slice(&write_u32(form, 0));
        buf.splice(next..next, header);
        f.root.data_size += 8;
        let at = f.root.offset + 4;
        buf[at..at + 4].copy_from_slice(&write_u32(form, f.root.data_size));
        f.subs.push(Chunk { id: tag_id.into(), offset: next, data_size: 0 });
    }
    let i = f.find(tag_id).expect("there");
    let c = f.subs[i].clone();
    let data = id3.prepare(c.data_offset(), c.data_size, buf.len())?;
    // resize: the data (and pad byte) replaced, the chunk's and the root's sizes updated
    let old = IffFile::actual_size(&c, buf.len());
    let new_len = data.len() + data.len() % 2;
    let at = c.data_offset();
    let mut fill = data.clone();
    fill.resize(new_len, 0);
    buf.splice(at..at + old, fill);
    let old_total = c.size();
    let new_chunk = Chunk { data_size: data.len(), ..c.clone() };
    buf[c.offset + 4..c.offset + 8].copy_from_slice(&write_u32(form, new_chunk.data_size));
    f.root.data_size = (f.root.data_size as i64 + new_chunk.size() as i64 - old_total as i64) as usize;
    let at = f.root.offset + 4;
    buf[at..at + 4].copy_from_slice(&write_u32(form, f.root.data_size));
    Ok(buf)
}
