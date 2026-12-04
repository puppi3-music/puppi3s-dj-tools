//! Ogg Vorbis and Ogg Opus as mutagen reads and writes them (`ogg.py`, `oggvorbis.py`, `oggopus.py`): pages and
//! their CRC, the comment packet's pages found and re-paginated (kept page for page when the packet lengths stay,
//! else cut into new pages and the stream's later pages renumbered), and the length from the last page's granule.

use crate::id3::default_padding;
use crate::vorbis::VComment;

type R<T> = Result<T, String>;

#[derive(Clone, Debug, Default)]
pub struct Page {
    pub version: u8,
    pub flags: u8,
    pub position: i64,
    pub serial: u32,
    pub sequence: i32,
    pub offset: usize,
    pub complete: bool,
    pub packets: Vec<Vec<u8>>,
}

/// Why OggPage(fileobj) failed: EOFError, or mutagen's ogg error.
#[derive(Debug)]
pub enum PageErr {
    Eof,
    Bad(String),
}

impl From<PageErr> for String {
    fn from(e: PageErr) -> String {
        match e {
            PageErr::Eof => "no appropriate stream found".into(),
            PageErr::Bad(m) => m,
        }
    }
}

const CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut r = (i as u32) << 24;
        let mut j = 0;
        while j < 8 {
            r = if r & 0x8000_0000 != 0 { (r << 1) ^ 0x04c1_1db7 } else { r << 1 };
            j += 1;
        }
        t[i] = r;
        i += 1;
    }
    t
};

/// The Ogg CRC (what mutagen gets from zlib.crc32 on bit-swapped bytes).
fn crc(data: &[u8]) -> u32 {
    data.iter().fold(0u32, |c, &b| (c << 8) ^ CRC_TABLE[((c >> 24) as u8 ^ b) as usize])
}

impl Page {
    fn new() -> Page {
        Page { complete: true, ..Default::default() }
    }

    /// OggPage(fileobj) at `*pos`, which moves past what was read.
    pub fn read(d: &[u8], pos: &mut usize) -> Result<Page, PageErr> {
        let offset = *pos;
        let header = &d[offset.min(d.len())..(offset + 27).min(d.len())];
        *pos += header.len();
        if header.len() < 27 && header.iter().all(|&b| b == 0) {
            return Err(PageErr::Eof);
        }
        if header.len() < 27 {
            return Err(PageErr::Bad("unable to read full header".into()));
        }
        if &header[..4] != b"OggS" {
            return Err(PageErr::Bad(format!("expected OggS at 0x{offset:x}")));
        }
        let version = header[4];
        if version != 0 {
            return Err(PageErr::Bad(format!("version {version} unsupported")));
        }
        let mut p = Page {
            version,
            flags: header[5],
            position: i64::from_le_bytes(header[6..14].try_into().expect("8")),
            serial: u32::from_le_bytes(header[14..18].try_into().expect("4")),
            sequence: i32::from_le_bytes(header[18..22].try_into().expect("4")),
            offset,
            complete: true,
            packets: Vec::new(),
        };
        let segments = header[26] as usize;
        let lacing = &d[(*pos).min(d.len())..(*pos + segments).min(d.len())];
        *pos += lacing.len();
        if lacing.len() != segments {
            return Err(PageErr::Bad(format!("unable to read {segments} lacing bytes")));
        }
        let mut lacings = Vec::new();
        let mut total = 0usize;
        for &c in lacing {
            total += c as usize;
            if c < 255 {
                lacings.push(total);
                total = 0;
            }
        }
        if total != 0 {
            lacings.push(total);
            p.complete = false;
        }
        let mut ok = true;
        for l in lacings {
            let b = &d[(*pos).min(d.len())..(*pos + l).min(d.len())];
            *pos += b.len();
            ok &= b.len() == l;
            p.packets.push(b.to_vec());
        }
        if !ok {
            return Err(PageErr::Bad("unable to read full data".into()));
        }
        Ok(p)
    }

    pub fn continued(&self) -> bool {
        self.flags & 1 != 0
    }

    pub fn first(&self) -> bool {
        self.flags & 2 != 0
    }

    pub fn last(&self) -> bool {
        self.flags & 4 != 0
    }

    fn set_flag(&mut self, bit: u8, v: bool) {
        if v {
            self.flags |= 1 << bit;
        } else {
            self.flags &= !(1 << bit);
        }
    }

    /// OggPage.write.
    pub fn write(&self) -> Vec<u8> {
        let mut out = b"OggS".to_vec();
        out.push(self.version);
        out.push(self.flags);
        out.extend_from_slice(&self.position.to_le_bytes());
        out.extend_from_slice(&self.serial.to_le_bytes());
        out.extend_from_slice(&self.sequence.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        let mut lacing = Vec::new();
        for p in &self.packets {
            lacing.extend(std::iter::repeat_n(255u8, p.len() / 255));
            lacing.push((p.len() % 255) as u8);
        }
        if !self.complete && lacing.last() == Some(&0) {
            lacing.pop();
        }
        out.push(lacing.len() as u8); // bchr: mutagen raises past 255, which its own paging never makes
        out.extend(lacing);
        for p in &self.packets {
            out.extend_from_slice(p);
        }
        let c = crc(&out);
        out[22..26].copy_from_slice(&c.to_le_bytes());
        out
    }

    /// OggPage.size.
    pub fn size(&self) -> usize {
        let mut size = 27;
        let mut rem = 0;
        for p in &self.packets {
            size += p.len() / 255 + 1;
            rem = p.len() % 255;
        }
        if !self.complete && rem == 0 {
            size -= 1;
        }
        size + self.packets.iter().map(Vec::len).sum::<usize>()
    }
}

/// OggPage.to_packets (not strict).
fn to_packets(pages: &[Page]) -> R<Vec<Vec<u8>>> {
    let serial = pages[0].serial;
    let mut sequence = pages[0].sequence;
    let mut packets: Vec<Vec<u8>> = Vec::new();
    if pages[0].continued() {
        packets.push(Vec::new());
    }
    for page in pages {
        if page.serial != serial {
            return Err("invalid serial number".into());
        } else if page.sequence != sequence {
            return Err("bad sequence number".into());
        }
        sequence = sequence.wrapping_add(1);
        if let Some(first) = page.packets.first() {
            if page.continued() {
                packets.last_mut().ok_or("list index out of range")?.extend_from_slice(first);
            } else {
                packets.push(first.clone());
            }
            packets.extend(page.packets[1..].iter().cloned());
        }
    }
    Ok(packets)
}

/// OggPage.from_packets.
fn from_packets(packets: &[Vec<u8>], sequence: i32) -> Vec<Page> {
    const DEFAULT: usize = 4096;
    const WIGGLE: usize = 2048;
    let chunk = DEFAULT / 255 * 255;
    let mut pages: Vec<Page> = Vec::new();
    let mut page = Page::new();
    page.sequence = sequence;
    for packet in packets {
        page.packets.push(Vec::new());
        let mut packet: &[u8] = packet;
        while !packet.is_empty() {
            let (data, rest) = packet.split_at(chunk.min(packet.len()));
            packet = rest;
            if page.size() < DEFAULT && page.packets.len() < 255 {
                page.packets.last_mut().expect("one").extend_from_slice(data);
            } else {
                if !page.packets.last().expect("one").is_empty() {
                    page.complete = false;
                    if page.packets.len() == 1 {
                        page.position = -1;
                    }
                } else {
                    page.packets.pop();
                }
                pages.push(page);
                page = Page::new();
                let prev = pages.last().expect("one");
                page.set_flag(0, !prev.complete);
                page.sequence = prev.sequence.wrapping_add(1);
                page.packets.push(data.to_vec());
            }
            if packet.len() < WIGGLE {
                page.packets.last_mut().expect("one").extend_from_slice(packet);
                packet = &[];
            }
        }
    }
    if !page.packets.is_empty() {
        pages.push(page);
    }
    pages
}

/// OggPage._from_packets_try_preserve.
fn from_packets_try_preserve(packets: &[Vec<u8>], old: &[Page]) -> R<Vec<Page>> {
    let old_packets = to_packets(old)?;
    if packets.iter().map(Vec::len).ne(old_packets.iter().map(Vec::len)) {
        return Ok(from_packets(packets, old[0].sequence));
    }
    let mut new_data: Vec<u8> = packets.concat();
    let mut rest: &[u8] = &new_data;
    let mut out = Vec::new();
    for o in old {
        let mut p = Page::new();
        p.sequence = o.sequence;
        p.complete = o.complete;
        p.set_flag(0, o.continued());
        p.position = o.position;
        for q in &o.packets {
            let (a, b) = rest.split_at(q.len().min(rest.len()));
            p.packets.push(a.to_vec());
            rest = b;
        }
        out.push(p);
    }
    new_data.clear();
    Ok(out)
}

/// resize_bytes + write.
fn resize_write(buf: &mut Vec<u8>, offset: usize, old: usize, data: &[u8]) -> R<()> {
    if data.len() != old {
        if offset + old > buf.len() {
            return Err("area outside of file".into());
        }
        buf.splice(offset..offset + old, data.iter().copied());
    } else {
        if buf.len() < offset + data.len() {
            buf.resize(offset + data.len(), 0);
        }
        buf[offset..offset + data.len()].copy_from_slice(data);
    }
    Ok(())
}

/// OggPage.renumber from `pos`. Err: a bad page (mutagen raises, the pages before it already rewritten).
fn renumber(buf: &mut Vec<u8>, mut pos: usize, serial: u32, start: i32) -> R<()> {
    let mut number = start;
    loop {
        let mut page = match Page::read(buf, &mut pos) {
            Ok(p) => p,
            Err(PageErr::Eof) => return Ok(()),
            Err(PageErr::Bad(m)) => return Err(m),
        };
        if page.serial != serial {
            continue;
        }
        page.sequence = number;
        let data = page.write();
        let at = page.offset;
        if buf.len() < at + data.len() {
            buf.resize(at + data.len(), 0);
        }
        buf[at..at + data.len()].copy_from_slice(&data);
        pos = page.offset + page.size();
        number = number.wrapping_add(1);
    }
}

/// OggPage.replace on the file's bytes. Err((changed, message)).
fn replace(buf: &mut Vec<u8>, old: &[Page], mut new: Vec<Page>) -> Result<(), (bool, String)> {
    if old.is_empty() || new.is_empty() {
        return Err((false, "empty pages list not allowed".into()));
    }
    let first = old[0].sequence;
    for (i, p) in new.iter_mut().enumerate() {
        p.sequence = first.wrapping_add(i as i32);
        p.serial = old[0].serial;
    }
    let (o0, ol) = (&old[0], old.last().expect("one"));
    new[0].set_flag(1, o0.first());
    new[0].set_flag(2, o0.last());
    new[0].set_flag(0, o0.continued());
    let nl = new.last_mut().expect("one");
    nl.set_flag(1, ol.first());
    nl.set_flag(2, ol.last());
    nl.complete = ol.complete;
    if !nl.complete && nl.packets.len() == 1 {
        nl.position = -1;
    }
    let mut data: Vec<Vec<u8>> = new.iter().map(Page::write).collect();
    if old.len() > data.len() {
        data.resize(old.len(), Vec::new());
    } else if old.len() < data.len() {
        let tail = data.split_off(old.len() - 1).concat();
        data.push(tail);
    }
    let mut adjust: i64 = 0;
    let mut end = 0usize;
    for (i, (o, d)) in old.iter().zip(&data).enumerate() {
        let offset = (o.offset as i64 + adjust) as usize;
        resize_write(buf, offset, o.size(), d).map_err(|e| (i > 0, e))?;
        end = offset + d.len();
        adjust += d.len() as i64 - o.size() as i64;
    }
    if old.len() != new.len() {
        let last = new.last().expect("one");
        renumber(buf, end, last.serial, last.sequence.wrapping_add(1)).map_err(|e| (true, e))?;
    }
    Ok(())
}

/// OggPage.find_last(fileobj, serial, finishing=True).
fn find_last(d: &[u8], serial: u32) -> Option<Page> {
    let tail = &d[d.len().saturating_sub(256 * 256)..];
    let index = tail.windows(4).rposition(|w| w == b"OggS")?; // mutagen raises here, which fails the load
    let valid = |p: &Page| p.position != -1;
    let mut best = None;
    let mut p0 = 0;
    if let Ok(page) = Page::read(&tail[index..], &mut p0) {
        if page.serial == serial && valid(&page) {
            if page.last() {
                return Some(page);
            }
            best = Some(page);
        }
    }
    let mut pos = 0;
    loop {
        let Ok(page) = Page::read(d, &mut pos) else { return best };
        if page.serial == serial {
            let last = page.last();
            if valid(&page) {
                best = Some(page);
            }
            if last {
                return best;
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Codec {
    Vorbis,
    Opus,
}

/// An Ogg Vorbis or Opus file as mutagen loads it.
#[derive(Clone, Debug)]
pub struct Ogg {
    pub codec: Codec,
    pub length: f64,
    pub tags: VComment,
    serial: u32,
    /// OggOpusVComment._pad_data: the bytes after the comment when the first has its low bit set (kept as is)
    pad_data: Vec<u8>,
}

fn first_packet(p: &Page) -> R<&[u8]> {
    p.packets.first().map(Vec::as_slice).ok_or_else(|| "list index out of range".into())
}

/// The pages of the comment packet from `pos`: the first whose first packet starts with `magic` (and of `serial`,
/// for Opus), then that stream's pages until one completes a packet or holds more than one.
fn comment_pages(d: &[u8], pos: &mut usize, serial: Option<u32>, magic: &[u8]) -> R<Vec<Page>> {
    let mut page = Page::read(d, pos)?;
    while serial.is_some_and(|s| s != page.serial) || !first_packet(&page)?.starts_with(magic) {
        page = Page::read(d, pos)?;
    }
    let mut pages = vec![page];
    loop {
        let last = pages.last().expect("one");
        if last.complete || last.packets.len() > 1 {
            break;
        }
        let page = Page::read(d, pos)?;
        if page.serial == pages[0].serial {
            pages.push(page);
        }
    }
    Ok(pages)
}

/// The Opus ID header (OggOpusInfo): (serial, pre-skip), the position after its page.
fn opus_head(d: &[u8], pos: &mut usize) -> R<(u32, u16)> {
    let mut page = Page::read(d, pos)?;
    while !first_packet(&page)?.starts_with(b"OpusHead") {
        page = Page::read(d, pos)?;
    }
    if !page.first() {
        return Err("page has ID header, but doesn't start a stream".into());
    }
    let h = crate::util::sl(&page.packets[0], 8, 19);
    if h.len() != 11 {
        return Err("unpack requires a buffer of 11 bytes".into());
    }
    if h[0] >> 4 != 0 {
        return Err(format!("version {} unsupported", h[0] >> 4));
    }
    Ok((page.serial, u16::from_le_bytes([h[2], h[3]])))
}

impl Ogg {
    pub fn load(d: &[u8], codec: Codec) -> R<Ogg> {
        let mut pos = 0usize;
        match codec {
            Codec::Vorbis => {
                let mut page = Page::read(d, &mut pos)?;
                if page.packets.is_empty() {
                    return Err("page has not packets".into());
                }
                while !first_packet(&page)?.starts_with(b"\x01vorbis") {
                    page = Page::read(d, &mut pos)?;
                }
                if !page.first() {
                    return Err("page has ID header, but doesn't start a stream".into());
                }
                let id = &page.packets[0];
                if id.len() < 28 {
                    return Err("page contains a packet too short to be valid".into());
                }
                let rate = u32::from_le_bytes(id[12..16].try_into().expect("4"));
                if rate == 0 {
                    return Err("sample rate can't be zero".into());
                }
                let serial = page.serial;
                // OggVCommentDict: this stream's pages until the comment packet is complete
                let mut pages = Vec::new();
                loop {
                    let page = Page::read(d, &mut pos)?;
                    if page.serial == serial {
                        let done = page.complete || page.packets.len() > 1;
                        pages.push(page);
                        if done {
                            break;
                        }
                    }
                }
                let packet = to_packets(&pages)?.into_iter().next().ok_or("list index out of range")?;
                let (tags, _) = VComment::load(crate::util::sl(&packet, 7, packet.len() as i128), true)?;
                let last = find_last(d, serial).ok_or("unable to find final Ogg page")?;
                Ok(Ogg { codec, length: last.position as f64 / f64::from(rate), tags, serial, pad_data: Vec::new() })
            }
            Codec::Opus => {
                let (serial, pre_skip) = opus_head(d, &mut pos)?;
                let pages = comment_pages(d, &mut pos, Some(serial), b"OpusTags")?;
                let packet = to_packets(&pages)?.into_iter().next().ok_or("list index out of range")?;
                let data = crate::util::sl(&packet, 8, packet.len() as i128);
                let (tags, size) = VComment::load(data, false)?;
                let rest = &data[size..];
                let pad_data = if rest.first().is_some_and(|b| b & 1 != 0) { rest.to_vec() } else { Vec::new() };
                let last = find_last(d, serial).ok_or("unable to find final Ogg page")?;
                let length = (last.position - i64::from(pre_skip)) as f64 / 48000.0;
                Ok(Ogg { codec, length, tags, serial, pad_data })
            }
        }
    }

    /// save(): the comment packet rewritten (mutagen's `_inject`). Err((partial, message)).
    pub fn save(&self, d: &[u8]) -> Result<Vec<u8>, (Option<Vec<u8>>, String)> {
        let fail = |e: String| (None, e);
        let mut pos = 0usize;
        let (old, packet) = match self.codec {
            Codec::Vorbis => {
                let old = comment_pages(d, &mut pos, None, b"\x03vorbis").map_err(fail)?;
                let mut v = b"\x03vorbis".to_vec();
                v.extend(self.tags.write(true));
                (old, v)
            }
            Codec::Opus => {
                opus_head(d, &mut pos).map_err(fail)?;
                let old = comment_pages(d, &mut pos, Some(self.serial), b"OpusTags").map_err(fail)?;
                let mut v = b"OpusTags".to_vec();
                v.extend(self.tags.write(false));
                (old, v)
            }
        };
        let mut packets = to_packets(&old).map_err(fail)?;
        let first_len = packets[0].len() as i64;
        packets[0] = if !self.pad_data.is_empty() {
            [packet, self.pad_data.clone()].concat()
        } else {
            let content = d.len() as i64 - first_len;
            let pad = default_padding(first_len - packet.len() as i64, content).max(0) as usize;
            [packet, vec![0; pad]].concat()
        };
        let new = from_packets_try_preserve(&packets, &old).map_err(fail)?;
        let mut buf = d.to_vec();
        match replace(&mut buf, &old, new) {
            Ok(()) => Ok(buf),
            Err((true, e)) => Err((Some(buf), e)),
            Err((false, e)) => Err((None, e)),
        }
    }
}
