//! FLAC as mutagen's `flac.py` loads and saves it: every metadata block re-serialised from what it parsed, the
//! Vorbis comment (the first one is the tags), then one padding block sized by mutagen's default.

use crate::id3::default_padding;
use crate::vorbis::VComment;

const MAX_SIZE: usize = (1 << 24) - 1;

#[derive(Clone, Debug)]
pub enum Block {
    StreamInfo { min_bs: u64, max_bs: u64, min_fs: u64, max_fs: u64, rate: u64, channels: u64, bps: u64, total: u64, md5: [u8; 16] },
    Padding,
    SeekTable(Vec<[u8; 18]>),
    Comment { vc: VComment, overflow: Option<usize> },
    CueSheet(Vec<u8>),
    Picture { data: Vec<u8>, overflow: Option<usize> },
    Raw(Vec<u8>),
}

#[derive(Clone, Debug)]
pub struct Flac {
    /// (code, block) in file order
    pub blocks: Vec<(u8, Block)>,
    /// the index of the tags' block (the first Vorbis comment)
    pub tags: Option<usize>,
    pub length: f64,
}

fn be(b: &[u8]) -> u64 {
    crate::util::be_uint(b)
}

/// __check_header: where the "fLaC" marker ends (4, or past an ID3v2 tag before it).
fn check_header(file: &[u8]) -> Result<usize, String> {
    if file.get(..4) == Some(b"fLaC") {
        return Ok(4);
    }
    if file.get(..3) == Some(b"ID3") {
        if let Some(h) = file.get(6..10) {
            let size = 14 + h.iter().fold(0usize, |v, &c| (v << 7) | usize::from(c & 0x7f));
            if file.get(size - 4..size) == Some(b"fLaC") {
                return Ok(size);
            }
        }
    }
    Err("not a valid FLAC file".into())
}

/// A Picture block parsed from the stream (its size field isn't trusted): its bytes as mutagen writes them back.
fn picture(file: &[u8], p: usize) -> Result<(Vec<u8>, usize), String> {
    let short = || "not enough data".to_string();
    let get = |a: usize, n: usize| file.get(a..a + n).ok_or_else(short);
    let mut q = p;
    let head = get(q, 8)?;
    let mime_len = be(&head[4..8]) as usize;
    let ty = be(&head[..4]);
    q += 8;
    let mime = crate::util::utf8_replace(get(q, mime_len)?);
    q += mime_len;
    let desc_len = be(get(q, 4)?) as usize;
    q += 4;
    let desc = crate::util::utf8_replace(get(q, desc_len)?);
    q += desc_len;
    let dims = get(q, 20)?.to_vec();
    q += 20;
    let data_len = be(&dims[16..20]) as usize;
    let data = get(q, data_len)?;
    q += data_len;
    let mut out = Vec::new();
    out.extend_from_slice(&(ty as u32).to_be_bytes());
    out.extend_from_slice(&(mime.len() as u32).to_be_bytes());
    out.extend_from_slice(mime.as_bytes());
    out.extend_from_slice(&(desc.len() as u32).to_be_bytes());
    out.extend_from_slice(desc.as_bytes());
    out.extend_from_slice(&dims);
    out.extend_from_slice(data);
    Ok((out, q - p))
}

/// CueSheet.load then write: the block as mutagen writes it back.
fn cuesheet(data: &[u8]) -> Result<Vec<u8>, String> {
    let short = || "not enough data".to_string();
    let h = data.get(..396).ok_or_else(short)?;
    let mut mcn = h[..128].to_vec();
    while mcn.last() == Some(&0) {
        mcn.pop();
    }
    let lead_in = &h[128..136];
    let cd = h[136] & 128 != 0;
    let n_tracks = h[395] as usize;
    let mut out = Vec::new();
    mcn.resize(128, 0);
    out.extend_from_slice(&mcn);
    out.extend_from_slice(lead_in);
    out.push(if cd { 128 } else { 0 });
    out.extend_from_slice(&[0; 258]);
    out.push(n_tracks as u8);
    let mut p = 396;
    for _ in 0..n_tracks {
        let t = data.get(p..p + 36).ok_or_else(short)?;
        p += 36;
        let mut isrc = t[9..21].to_vec();
        while isrc.last() == Some(&0) {
            isrc.pop();
        }
        if isrc.is_empty() {
            isrc.push(0); // `track.isrc or b"\x00"`
        }
        isrc.resize(12, 0);
        let flags = t[21];
        let n_idx = t[35] as usize;
        out.extend_from_slice(&t[..9]);
        out.extend_from_slice(&isrc[..12]);
        out.push((((flags & 128) >> 7) & 1) << 7 | if flags & 64 != 0 { 64 } else { 0 });
        out.extend_from_slice(&[0; 13]);
        out.push(n_idx as u8);
        for _ in 0..n_idx {
            let x = data.get(p..p + 12).ok_or_else(short)?;
            p += 12;
            out.extend_from_slice(&x[..9]);
            out.extend_from_slice(&[0; 3]);
        }
    }
    Ok(out)
}

impl Flac {
    pub fn load(file: &[u8]) -> Result<Flac, String> {
        let mut p = check_header(file)?;
        let mut blocks = Vec::new();
        let mut tags = None;
        let (mut cues, mut seeks) = (0, 0);
        loop {
            let h = file.get(p..p + 4).ok_or("not enough data")?;
            let code = h[0] & 127;
            let last = h[0] & 128 != 0;
            let size = be(&h[1..4]) as usize;
            p += 4;
            let block = match code {
                4 => {
                    let (vc, n) = VComment::load(&file[p..], false)?;
                    p += n;
                    Block::Comment { vc, overflow: (n > MAX_SIZE).then_some(size) }
                }
                6 => {
                    let (data, n) = picture(file, p)?;
                    p += n;
                    Block::Picture { data, overflow: (n > MAX_SIZE).then_some(size) }
                }
                _ => {
                    let data = file.get(p..p + size).ok_or("not enough data")?;
                    p += size;
                    match code {
                        0 => {
                            let d = data.get(..34).ok_or("not enough data")?;
                            let sample_first = be(&d[10..12]);
                            let scb = u64::from(d[12]);
                            let bps_total = be(&d[13..18]);
                            let rate = (sample_first << 4) + (scb >> 4);
                            if rate == 0 {
                                return Err("A sample rate value of 0 is invalid".into());
                            }
                            let mut md5 = [0u8; 16];
                            md5.copy_from_slice(&d[18..34]);
                            Block::StreamInfo {
                                min_bs: be(&d[0..2]),
                                max_bs: be(&d[2..4]),
                                min_fs: be(&d[4..7]),
                                max_fs: be(&d[7..10]),
                                rate,
                                channels: ((scb >> 1) & 7) + 1,
                                bps: ((scb & 1) << 4) + (bps_total >> 36) + 1,
                                total: bps_total & 0xf_ffff_ffff,
                                md5,
                            }
                        }
                        1 => Block::Padding,
                        3 => {
                            seeks += 1;
                            Block::SeekTable(data.chunks_exact(18).map(|c| c.try_into().expect("18")).collect())
                        }
                        5 => {
                            cues += 1;
                            Block::CueSheet(cuesheet(data)?)
                        }
                        _ => Block::Raw(data.to_vec()),
                    }
                }
            };
            if code == 4 && tags.is_none() {
                tags = Some(blocks.len());
            }
            if cues > 1 {
                return Err("> 1 CueSheet block found".into());
            }
            if seeks > 1 {
                return Err("> 1 SeekTable block found".into());
            }
            blocks.push((code, block));
            if last {
                break;
            }
        }
        let length = blocks
            .iter()
            .find_map(|(_, b)| if let Block::StreamInfo { rate, total, .. } = b { Some(*total as f64 / *rate as f64) } else { None })
            .ok_or("Stream info block not found")?;
        Ok(Flac { blocks, tags, length })
    }

    pub fn tags(&self) -> Option<&VComment> {
        match self.tags.map(|i| &self.blocks[i].1) {
            Some(Block::Comment { vc, .. }) => Some(vc),
            _ => None,
        }
    }

    /// The tags, added (an empty comment at the end) when there are none: add_tags.
    pub fn tags_mut(&mut self) -> &mut VComment {
        if self.tags.is_none() {
            self.tags = Some(self.blocks.len());
            self.blocks.push((4, Block::Comment { vc: VComment::default(), overflow: None }));
        }
        match &mut self.blocks[self.tags.expect("set")].1 {
            Block::Comment { vc, .. } => vc,
            _ => unreachable!(),
        }
    }

    fn write_block(code: u8, b: &Block, last: bool, padding: usize) -> Result<Vec<u8>, String> {
        let (datum, overflow) = match b {
            Block::StreamInfo { min_bs, max_bs, min_fs, max_fs, rate, channels, bps, total, md5 } => {
                let mut f = Vec::new();
                f.extend_from_slice(&(*min_bs as u32).to_be_bytes()[2..]);
                f.extend_from_slice(&(*max_bs as u32).to_be_bytes()[2..]);
                f.extend_from_slice(&(*min_fs as u32).to_be_bytes()[1..]);
                f.extend_from_slice(&(*max_fs as u32).to_be_bytes()[1..]);
                f.extend_from_slice(&((*rate >> 4) as u32).to_be_bytes()[2..]);
                f.push((((rate & 15) << 4) + (((channels - 1) & 7) << 1) + (((bps - 1) >> 4) & 1)) as u8);
                f.push(((((bps - 1) & 15) << 4) + ((total >> 32) & 15)) as u8);
                f.extend_from_slice(&((total & 0xffff_ffff) as u32).to_be_bytes());
                f.extend_from_slice(md5);
                (f, None)
            }
            Block::Padding => (vec![0; padding], None),
            Block::SeekTable(points) => (points.concat(), None),
            Block::Comment { vc, overflow } => (vc.write(false), *overflow),
            Block::CueSheet(d) | Block::Raw(d) => (d.clone(), None),
            Block::Picture { data, overflow } => (data.clone(), *overflow),
        };
        let mut size = datum.len();
        if size > MAX_SIZE {
            size = overflow.ok_or("block is too long to write")?;
        }
        let mut out = vec![if last { code | 128 } else { code }];
        out.extend_from_slice(&(size as u32).to_be_bytes()[1..]);
        out.extend(datum);
        Ok(out)
    }

    /// FLAC.save(): the new file's bytes.
    pub fn save(&self, file: &[u8]) -> Result<Vec<u8>, String> {
        let header = check_header(file)?;
        // __find_audio_offset: the blocks walked again as they are in the file
        let mut p = header;
        loop {
            let h = file.get(p..p + 4).ok_or("not enough data")?;
            let code = h[0] & 127;
            let size = be(&h[1..4]) as usize;
            p += 4;
            p += match code {
                4 => VComment::load(&file[p..], false)?.1,
                6 => picture(file, p)?.1,
                _ => {
                    file.get(p..p + size).ok_or("not enough data")?;
                    size
                }
            };
            if h[0] & 128 != 0 {
                break;
            }
        }
        let audio_offset = p;
        let available = audio_offset - header;
        let content_size = file.len() - audio_offset;
        let mut data = Vec::new();
        for (code, b) in &self.blocks {
            if matches!(b, Block::Padding) {
                continue;
            }
            data.extend(Self::write_block(*code, b, false, 0)?);
        }
        let blockssize = data.len() + 4;
        let pad = default_padding(available as i64 - blockssize as i64, content_size as i64).min(MAX_SIZE as i64);
        data.extend(Self::write_block(1, &Block::Padding, true, pad as usize)?);
        let mut out = file[..header - 4].to_vec();
        out.extend_from_slice(b"fLaC");
        out.extend(data);
        out.extend_from_slice(&file[audio_offset..]);
        Ok(out)
    }
}
