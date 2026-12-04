//! The ANLZ beat grid writes (rekordbox.write_grids / shift_grids): the .DAT's PQTZ section swapped for a new one and
//! the .EXT's PQT2 sections taken out, every other byte of the file kept as it is. pyrekordbox's parse + build gives
//! the same bytes on every real file (it rebuilds each section from its parse, which round-trips them), but it would
//! unmask a garbled PSSI and drop header bytes past its 28; this splice does neither, and rekordbox.py does the same.

fn u32_at(d: &[u8], i: usize) -> u32 {
    u32::from_be_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]])
}

/// The sections of an ANLZ file: (start, length, tag). None when it isn't one this splice can rebuild exactly
/// (no PMAI, a header other than 28 bytes, a section running past the end).
pub fn sections(d: &[u8]) -> Option<Vec<(usize, usize, [u8; 4])>> {
    if d.len() < 28 || &d[0..4] != b"PMAI" || u32_at(d, 4) != 28 {
        return None;
    }
    let len_file = u32_at(d, 8) as usize;
    let (mut i, mut out) = (28usize, vec![]);
    while i < len_file {
        if i + 12 > d.len() {
            return None;
        }
        let n = u32_at(d, i + 8) as usize;
        if n < 12 || i.checked_add(n)? > d.len() {
            return None;
        }
        out.push((i, n, [d[i], d[i + 1], d[i + 2], d[i + 3]]));
        i += n;
    }
    Some(out)
}

/// The first PQTZ's beats (beat, tempo, time ms). None when there's no readable one (a 24-byte header, the 0x80000
/// mark, its entries inside the section).
pub fn pqtz(d: &[u8], secs: &[(usize, usize, [u8; 4])]) -> Option<Vec<(u16, u16, u32)>> {
    let &(s, n, _) = secs.iter().find(|x| &x.2 == b"PQTZ")?;
    if n < 24 || u32_at(d, s + 4) != 24 || u32_at(d, s + 16) != 0x80000 {
        return None;
    }
    let count = u32_at(d, s + 20) as usize;
    if 24 + 8 * count > n {
        return None;
    }
    Some((0..count).map(|k| {
        let e = s + 24 + 8 * k;
        (u16::from_be_bytes([d[e], d[e + 1]]), u16::from_be_bytes([d[e + 2], d[e + 3]]), u32_at(d, e + 4))
    }).collect())
}

/// A .DAT's beats, or None (no file, unreadable, no PQTZ).
pub fn read_grid(path: &std::path::Path) -> Option<Vec<(u16, u16, u32)>> {
    let d = std::fs::read(path).ok()?;
    pqtz(&d, &sections(&d)?)
}

/// The file rebuilt: header with the new length, then each section (`swap` gives a section's new bytes, or None to
/// leave it out; sections it isn't asked about are kept).
fn rebuild(d: &[u8], secs: &[(usize, usize, [u8; 4])], swap: impl Fn(usize, &[u8; 4]) -> Option<Option<Vec<u8>>>) -> Vec<u8> {
    let mut body = vec![];
    for (k, &(s, n, tag)) in secs.iter().enumerate() {
        match swap(k, &tag) {
            Some(Some(b)) => body.extend_from_slice(&b),
            Some(None) => {}
            None => body.extend_from_slice(&d[s..s + n]),
        }
    }
    let mut out = d[0..28].to_vec();
    out[8..12].copy_from_slice(&((28 + body.len()) as u32).to_be_bytes());
    out.extend(body);
    out
}

/// The files a grid write changes: [(path, new bytes)], the .DAT with these beats as its PQTZ, then the .EXT without
/// its PQT2 when it has one. Err for a file it can't rebuild (rekordbox.py raises the same ValueError).
pub fn set_grid(dat: &std::path::Path, beats: &[(i64, i64, i64)]) -> Result<Vec<(std::path::PathBuf, Vec<u8>)>, String> {
    let d = std::fs::read(dat).map_err(|e| format!("{}: {e}", dat.display()))?;
    let bad = || format!("{}: not an ANLZ file this can rewrite", dat.display());
    let secs = sections(&d).ok_or_else(bad)?;
    let at = secs.iter().position(|x| &x.2 == b"PQTZ").ok_or_else(bad)?;
    let mut q = vec![];
    q.extend_from_slice(b"PQTZ");
    q.extend_from_slice(&24u32.to_be_bytes());
    q.extend_from_slice(&((24 + 8 * beats.len()) as u32).to_be_bytes());
    q.extend_from_slice(&[0, 0, 0, 0]);
    q.extend_from_slice(&0x80000u32.to_be_bytes());
    q.extend_from_slice(&(beats.len() as u32).to_be_bytes());
    for &(b, t, ms) in beats {
        let (Ok(b), Ok(t), Ok(ms)) = (u16::try_from(b), u16::try_from(t), u32::try_from(ms)) else {
            return Err(format!("{}: a beat out of range ({b}, {t}, {ms})", dat.display()));
        };
        q.extend_from_slice(&b.to_be_bytes());
        q.extend_from_slice(&t.to_be_bytes());
        q.extend_from_slice(&ms.to_be_bytes());
    }
    let mut out = vec![(dat.to_path_buf(), rebuild(&d, &secs, |k, _| (k == at).then(|| Some(q.clone()))))];
    let ext = dat.with_extension("EXT");
    if ext.is_file() {
        let e = std::fs::read(&ext).map_err(|x| format!("{}: {x}", ext.display()))?;
        let es = sections(&e).ok_or_else(|| format!("{}: not an ANLZ file this can rewrite", ext.display()))?;
        if es.iter().any(|x| &x.2 == b"PQT2") {
            out.push((ext, rebuild(&e, &es, |_, tag| (tag == b"PQT2").then_some(None))));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(secs: &[Vec<u8>]) -> Vec<u8> {
        let body: Vec<u8> = secs.concat();
        let mut d = b"PMAI".to_vec();
        d.extend_from_slice(&28u32.to_be_bytes());
        d.extend_from_slice(&((28 + body.len()) as u32).to_be_bytes());
        d.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 4]);
        d.extend(body);
        d
    }

    fn sec(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut s = tag.to_vec();
        s.extend_from_slice(&12u32.to_be_bytes());
        s.extend_from_slice(&((12 + body.len()) as u32).to_be_bytes());
        s.extend_from_slice(body);
        s
    }

    #[test]
    fn splice_keeps_the_rest() {
        let mut q = b"PQTZ".to_vec();
        for v in [24u32, 32, 7, 0x80000, 1] {
            q.extend_from_slice(&v.to_be_bytes());
        }
        q.extend_from_slice(&[0, 1, 0x30, 0x39, 0, 0, 0, 9]);
        let dir = std::env::temp_dir().join(format!("anlz-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dat = dir.join("ANLZ0000.DAT");
        std::fs::write(&dat, file(&[sec(b"PPTH", b"abc"), q, sec(b"PWAV", b"xyz")])).unwrap();
        std::fs::write(dir.join("ANLZ0000.EXT"), file(&[sec(b"PQT2", b"12"), sec(b"PWV3", b"w")])).unwrap();
        assert_eq!(read_grid(&dat), Some(vec![(1, 12345, 9)]));
        let out = set_grid(&dat, &[(1, 12600, 0), (2, 12600, 476)]).unwrap();
        assert_eq!(out.len(), 2);
        let d = &out[0].1;
        assert_eq!(pqtz(d, &sections(d).unwrap()), Some(vec![(1, 12600, 0), (2, 12600, 476)]));
        assert_eq!(&d[12..28], &[0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 4]); // header kept
        assert_eq!(&d[28..43], &sec(b"PPTH", b"abc")[..]);
        assert_eq!(out[1].1, file(&[sec(b"PWV3", b"w")]));
        assert!(set_grid(&dat, &[(1, 12600, -1)]).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// test_anlz_splice.py's unreadable_anlz_is_not_analysed: a header past 28 bytes (pyrekordbox's build cut it
    /// short) is no grid and refuses a write, rather than a file rebuilt wrong.
    #[test]
    fn unreadable_anlz_is_not_analysed() {
        let mut q = b"PQTZ".to_vec();
        for v in [24u32, 32, 0, 0x80000, 1] {
            q.extend_from_slice(&v.to_be_bytes());
        }
        q.extend_from_slice(&[0, 1, 0x2e, 0xe0, 0, 0, 0, 5]);
        let mut d = b"PMAI".to_vec();
        d.extend_from_slice(&32u32.to_be_bytes());
        d.extend_from_slice(&((32 + q.len()) as u32).to_be_bytes());
        d.extend((1u8..=20).collect::<Vec<_>>());
        d.extend(&q);
        let dir = std::env::temp_dir().join(format!("anlz-odd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dat = dir.join("ANLZ0000.DAT");
        std::fs::write(&dat, &d).unwrap();
        assert_eq!(read_grid(&dat), None);
        assert!(set_grid(&dat, &[(1, 12000, 0)]).unwrap_err().contains("not an ANLZ file this can rewrite"));
        std::fs::write(&dat, file(&[q])).unwrap(); // the same grid under a 28-byte header reads
        assert_eq!(read_grid(&dat), Some(vec![(1, 12000, 5)]));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
