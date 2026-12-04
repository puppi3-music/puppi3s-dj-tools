//! MPEG audio length as mutagen's MPEGInfo computes it (`mutagen/mp3/`): the first frame it trusts after mutagen's
//! sync search, then the Xing/Info (with LAME's delay and padding) or VBRI frame count, else the CBR estimate.

const BITRATE_V1: [[u32; 15]; 3] = [
    [0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
    [0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
    [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
];
const BITRATE_V2: [[u32; 15]; 2] = [
    [0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256],
    [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
];

#[derive(Clone, Debug)]
struct MpegFrame {
    offset: usize,
    frame_length: usize,
    bitrate: u32,
    length: Option<f64>,
    sketchy: bool,
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

/// MPEGFrame(fileobj) at `pos`: Err is HeaderNotFoundError.
fn frame_at(file: &[u8], pos: usize) -> Result<MpegFrame, ()> {
    let h = file.get(pos..pos + 4).ok_or(())?;
    let v = be32(h);
    if v >> 21 != 2047 {
        return Err(());
    }
    let version_bits = (v >> 19) & 3;
    let layer_bits = (v >> 17) & 3;
    let bitrate_idx = ((v >> 12) & 15) as usize;
    let rate_idx = ((v >> 10) & 3) as usize;
    let padding = ((v >> 9) & 1) as usize;
    let mode = (v >> 6) & 3;
    if version_bits == 1 || layer_bits == 0 || rate_idx == 3 || bitrate_idx == 15 || bitrate_idx == 0 {
        return Err(());
    }
    // version: 1, 2 or 2.5 (as 25)
    let version = [25u32, 0, 2, 1][version_bits as usize];
    let layer = 4 - layer_bits as usize;
    let kbps = if version == 1 { BITRATE_V1[layer - 1][bitrate_idx] } else { BITRATE_V2[(layer == 1) as usize ^ 1][bitrate_idx] };
    let bitrate = kbps * 1000;
    let sample_rate = match version {
        1 => [44100, 48000, 32000][rate_idx],
        2 => [22050, 24000, 16000][rate_idx],
        _ => [11025, 12000, 8000][rate_idx],
    };
    let (frame_size, slot) = if layer == 1 {
        (384usize, 4usize)
    } else if version != 1 && layer == 3 {
        (576, 1)
    } else {
        (1152, 1)
    };
    let frame_length = ((frame_size / 8 * bitrate as usize) / sample_rate as usize + padding) * slot;
    let mut frame = MpegFrame { offset: pos, frame_length, bitrate, length: None, sketchy: true };
    if layer == 3 {
        vbr_header(file, &mut frame, version, mode, frame_size, sample_rate);
    }
    Ok(frame)
}

/// _parse_vbr_header: Xing/Info, else VBRI.
fn vbr_header(file: &[u8], frame: &mut MpegFrame, version: u32, mode: u32, frame_size: usize, sample_rate: u32) {
    let xing_offset = match (version == 1, mode != 3) {
        (true, true) => 36,
        (true, false) => 21,
        (false, true) => 21,
        (false, false) => 13,
    };
    if let Some((frames, lame)) = xing(file, frame.offset + xing_offset) {
        frame.sketchy = false;
        if let Some(frames) = frames {
            let mut samples = frame_size as i64 * i64::from(frames);
            if let Some((delay, pad)) = lame {
                samples -= i64::from(delay) + i64::from(pad);
            }
            if samples < 0 {
                samples = 0;
            }
            frame.length = Some(samples as f64 / f64::from(sample_rate));
        }
        return;
    }
    if let Some(frames) = vbri(file, frame.offset + 36) {
        frame.sketchy = false;
        frame.length = Some((frame_size as u64 * u64::from(frames)) as f64 / f64::from(sample_rate));
    }
}

/// XingHeader: the frame count (None: not given) and LAME's (delay, padding) when its header is there.
fn xing(file: &[u8], pos: usize) -> Option<(Option<u32>, Option<(u32, u32)>)> {
    let d = file.get(pos..pos + 8)?;
    if &d[..4] != b"Xing" && &d[..4] != b"Info" {
        return None;
    }
    let flags = be32(&d[4..]);
    let mut p = pos + 8;
    let mut frames = None;
    if flags & 1 != 0 {
        frames = Some(be32(file.get(p..p + 4)?));
        p += 4;
    }
    if flags & 2 != 0 {
        file.get(p..p + 4)?;
        p += 4;
    }
    if flags & 4 != 0 {
        file.get(p..p + 100)?;
        p += 100;
    }
    if flags & 8 != 0 {
        file.get(p..p + 4)?;
        p += 4;
    }
    Some((frames, lame(file, p)))
}

/// LAMEHeader.parse_version, then the header's delay and padding (None on LAMEError).
fn lame(file: &[u8], p: usize) -> Option<(u32, u32)> {
    let data = file.get(p..p + 20)?;
    if !data.starts_with(b"LAME") && !data.starts_with(b"L3.99") {
        return None;
    }
    let mut d: &[u8] = data;
    while let Some((&c, rest)) = d.split_first() {
        if matches!(c, b'E' | b'M' | b'A' | b'L') {
            d = rest;
        } else {
            break;
        }
    }
    let major = d.first().copied()?;
    let mut rest = &d[1.min(d.len())..];
    while let Some((&b'.', r)) = rest.split_first() {
        rest = r;
    }
    let n_minor = rest.iter().take_while(|c| c.is_ascii_digit()).count();
    if !major.is_ascii_digit() || n_minor == 0 {
        return None;
    }
    let major = u32::from(major - b'0');
    let minor: u64 = std::str::from_utf8(&rest[..n_minor]).ok()?.parse().ok()?;
    let after = &rest[n_minor..];
    let old = (major, minor) < (3, 90) || ((major, minor) == (3, 90) && after.len() >= 11 && after[after.len() - 11] == b'(');
    if old {
        return None; // a version string without a header
    }
    if after.len() < 11 {
        return None;
    }
    // the header follows the 9-byte version string: seek(-11) from the end of the 20 bytes read
    let h = file.get(p + 9..p + 9 + 27)?;
    if h[0] >> 4 != 0 {
        return None; // unsupported revision
    }
    let delay = (u32::from(h[12]) << 4) | (u32::from(h[13]) >> 4);
    let pad = ((u32::from(h[13]) & 15) << 8) | u32::from(h[14]);
    Some((delay, pad))
}

/// VBRIHeader: the frame count.
fn vbri(file: &[u8], pos: usize) -> Option<u32> {
    let d = file.get(pos..pos + 26)?;
    if !d.starts_with(b"VBRI") {
        return None;
    }
    if u16::from_be_bytes([d[4], d[5]]) != 1 {
        return None;
    }
    let frames = be32(&d[14..18]);
    let entries = u16::from_be_bytes([d[18], d[19]]) as usize;
    let entry_size = u16::from_be_bytes([d[22], d[23]]) as usize;
    file.get(pos + 26..pos + 26 + entry_size * entries)?;
    if entry_size != 2 && entry_size != 4 {
        return None;
    }
    Some(frames)
}

/// skip_id3: past the ID3v2 tags at the start.
fn skip_id3(file: &[u8]) -> usize {
    let mut pos = 0;
    loop {
        let Some(h) = file.get(pos..pos + 10) else { return pos };
        let size = h[6..10].iter().fold(0usize, |v, &c| (v << 7) | usize::from(c & 0x7f));
        if &h[..3] == b"ID3" && size > 0 {
            pos += 10 + size;
        } else {
            return pos;
        }
    }
}

/// MPEGInfo's length. Err: "can't sync to MPEG frame".
pub fn length(file: &[u8]) -> Result<f64, String> {
    let start = skip_id3(file).min(file.len());
    let end = (start + 1024 * 1024).min(file.len());
    let mut max_syncs = 1500;
    let mut first: Option<MpegFrame> = None;
    let mut p = start;
    while p + 1 < end {
        if !(file[p] == 0xff && file[p + 1] & 0xe0 == 0xe0) {
            p += 1;
            continue;
        }
        max_syncs -= 1;
        if max_syncs <= 0 {
            break;
        }
        let mut frames: Vec<MpegFrame> = Vec::new();
        let mut pos = p;
        for _ in 0..4 {
            let Ok(f) = frame_at(file, pos) else { break };
            pos = f.offset + f.frame_length;
            let sketchy = f.sketchy;
            frames.push(f);
            if !sketchy {
                break;
            }
        }
        if frames.len() >= 2 && first.is_none() {
            first = Some(frames[0].clone());
        }
        if frames.last().is_some_and(|f| !f.sketchy) {
            first = frames.pop();
            break;
        }
        if frames.len() >= 4 {
            first = Some(frames[0].clone());
            break;
        }
        p += 1;
    }
    let first = first.ok_or("can't sync to MPEG frame")?;
    Ok(match first.length {
        Some(l) => l,
        None => 8.0 * (file.len() - first.offset) as f64 / f64::from(first.bitrate),
    })
}
