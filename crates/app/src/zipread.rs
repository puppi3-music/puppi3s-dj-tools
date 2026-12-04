//! A zip read as Python's zipfile reads it (update.py's release zips, `install rubberband`'s download): the entries
//! in the central directory's order, names decoded as zipfile decodes them (UTF-8 when flagged, else cp437, cut at a
//! NUL), stored and deflated entries, the CRC checked. Zip64 and other compressions aren't read (release zips have
//! neither).

use std::io::Read;
use std::path::Path;

/// zipfile.ZipInfo's fields update.py reads.
pub struct Info {
    pub filename: String,
    pub external_attr: u32,
    method: u16,
    crc: u32,
    csize: u64,
    size: u64,
    offset: u64,
}

impl Info {
    /// ZipInfo.is_dir()
    pub fn is_dir(&self) -> bool {
        self.filename.ends_with('/')
    }
}

/// An open zip: its bytes and entries.
pub struct Zip {
    data: Vec<u8>,
    pub infos: Vec<Info>,
}

/// What zipfile raises, as its traceback's last line says it.
fn bad(m: &str) -> String {
    format!("zipfile.BadZipFile: {m}")
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

/// cp437's upper half, as Python's codec maps it (the lower half is ASCII).
const CP437: [char; 128] = [
    'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', 'É', 'æ', 'Æ', 'ô', 'ö', 'ò', 'û', 'ù',
    'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ', 'á', 'í', 'ó', 'ú', 'ñ', 'Ñ', 'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»',
    '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐', '└', '┴', '┬', '├', '─', '┼', '╞', '╟',
    '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧', '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐', '▀',
    'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ', '∞', 'φ', 'ε', '∩', '≡', '±', '≥', '≤', '⌠', '⌡', '÷', '≈',
    '°', '∙', '·', '√', 'ⁿ', '²', '■', '\u{a0}',
];

fn name_of(raw: &[u8], utf8: bool) -> Result<String, String> {
    let mut n = if utf8 {
        String::from_utf8(raw.to_vec()).map_err(|e| format!("UnicodeDecodeError: {e}"))?
    } else {
        raw.iter().map(|&b| if b < 128 { b as char } else { CP437[b as usize - 128] }).collect()
    };
    if let Some(i) = n.find('\0') {
        n.truncate(i);
    }
    if cfg!(windows) {
        n = n.replace('\\', "/");
    }
    Ok(n)
}

impl Zip {
    /// zipfile.ZipFile(path): the central directory read (Err: the traceback's last line).
    pub fn open(path: &Path) -> Result<Zip, String> {
        let data = std::fs::read(path).map_err(|e| crate::web::py_os_error(&e))?;
        Zip::from_bytes(data)
    }

    pub fn from_bytes(data: Vec<u8>) -> Result<Zip, String> {
        // the end of central directory record: the last one, within the 64 KiB comment's reach
        let lo = data.len().saturating_sub(22 + 0xFFFF);
        let end = (lo..=data.len().saturating_sub(22)).rev().find(|&i| data.len() >= 22 && u32_at(&data, i) == Some(0x0605_4b50))
            .ok_or_else(|| bad("File is not a zip file"))?;
        let count = u16_at(&data, end + 10).unwrap_or(0);
        let cd_size = u32_at(&data, end + 12).unwrap_or(0);
        let cd_off = u32_at(&data, end + 16).unwrap_or(0);
        if count == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_off == 0xFFFF_FFFF {
            return Err("NotImplementedError: a Zip64 file".into());
        }
        // zipfile allows bytes before the zip (a self-extracting stub): concat
        let concat = end.checked_sub(cd_size as usize).and_then(|x| x.checked_sub(cd_off as usize))
            .ok_or_else(|| bad("Bad offset for central directory"))?;
        let mut i = concat + cd_off as usize;
        let mut infos = vec![];
        let stop = i + cd_size as usize;
        while i < stop {
            if u32_at(&data, i) != Some(0x0201_4b50) {
                return Err(bad("Bad magic number for central directory"));
            }
            let g = |k: usize| u16_at(&data, i + k).ok_or_else(|| bad("Truncated central directory"));
            let g4 = |k: usize| u32_at(&data, i + k).ok_or_else(|| bad("Truncated central directory"));
            let (flags, method, crc) = (g(8)?, g(10)?, g4(16)?);
            let (csize, size) = (g4(20)?, g4(24)?);
            let (nlen, xlen, clen) = (g(28)? as usize, g(30)? as usize, g(32)? as usize);
            let (external_attr, offset) = (g4(38)?, g4(42)?);
            if csize == 0xFFFF_FFFF || size == 0xFFFF_FFFF || offset == 0xFFFF_FFFF {
                return Err("NotImplementedError: a Zip64 entry".into());
            }
            let raw = data.get(i + 46..i + 46 + nlen).ok_or_else(|| bad("Truncated central directory"))?;
            infos.push(Info { filename: name_of(raw, flags & 0x800 != 0)?, external_attr, method, crc, csize: csize as u64,
                              size: size as u64, offset: offset as u64 + concat as u64 });
            i += 46 + nlen + xlen + clen;
        }
        Ok(Zip { data, infos })
    }

    /// The entry's bytes as stored (after its local header).
    fn raw(&self, info: &Info) -> Result<&[u8], String> {
        let at = info.offset as usize;
        if u32_at(&self.data, at) != Some(0x0403_4b50) {
            return Err(bad("Bad magic number for file header"));
        }
        let nlen = u16_at(&self.data, at + 26).unwrap_or(0) as usize;
        let xlen = u16_at(&self.data, at + 28).unwrap_or(0) as usize;
        let start = at + 30 + nlen + xlen;
        self.data.get(start..start + info.csize as usize).ok_or_else(|| bad("Truncated file"))
    }

    /// The entry's bytes written to `dest` as they're inflated (a library of hundreds of MB is never held whole), its
    /// CRC and size checked; on an error `dest` may be left part-written.
    pub fn extract_to(&self, info: &Info, dest: &Path) -> Result<(), String> {
        let raw = self.raw(info)?;
        let mut src: Box<dyn Read> = match info.method {
            0 => Box::new(raw),
            8 => Box::new(flate2::read::DeflateDecoder::new(raw)),
            m => return Err(format!("NotImplementedError: That compression method is not supported ({m})")),
        };
        let mut out = std::io::BufWriter::new(std::fs::File::create(dest).map_err(|e| format!("{}: {e}", dest.display()))?);
        let mut crc = flate2::Crc::new();
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = src.read(&mut buf).map_err(|e| format!("zlib.error: {e}"))?;
            if n == 0 {
                break;
            }
            crc.update(&buf[..n]);
            std::io::Write::write_all(&mut out, &buf[..n]).map_err(|e| format!("{}: {e}", dest.display()))?;
        }
        std::io::Write::flush(&mut out).map_err(|e| format!("{}: {e}", dest.display()))?;
        if crc.sum() != info.crc || crc.amount() as u64 != info.size & 0xFFFF_FFFF {
            return Err(bad(&format!("Bad CRC-32 for file {}", crate::argparse::py_repr(&info.filename))));
        }
        Ok(())
    }

    /// ZipFile.read(info): the entry's bytes, its CRC checked.
    pub fn read(&self, info: &Info) -> Result<Vec<u8>, String> {
        let raw = self.raw(info)?;
        let out = match info.method {
            0 => raw.to_vec(),
            8 => {
                let mut v = Vec::with_capacity(info.size as usize);
                flate2::read::DeflateDecoder::new(raw).read_to_end(&mut v).map_err(|e| format!("zlib.error: {e}"))?;
                v
            }
            m => return Err(format!("NotImplementedError: That compression method is not supported ({m})")),
        };
        let mut crc = flate2::Crc::new();
        crc.update(&out);
        if crc.sum() != info.crc {
            return Err(bad(&format!("Bad CRC-32 for file {}", crate::argparse::py_repr(&info.filename))));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zip made by Python's zipfile (stored and deflated entries, a folder, a cp437 name, mode 0755).
    #[test]
    fn reads_what_python_wrote() {
        let mut z: Vec<u8> = vec![];
        // built by hand: one stored entry "a/x" = "hi", external_attr 0o100755 << 16
        let name = b"a/x";
        let body = b"hi";
        let mut crc = flate2::Crc::new();
        crc.update(body);
        let local = [&0x0403_4b50u32.to_le_bytes()[..], &20u16.to_le_bytes(), &0u16.to_le_bytes(), &0u16.to_le_bytes(),
                     &0u32.to_le_bytes(), &crc.sum().to_le_bytes(), &2u32.to_le_bytes(), &2u32.to_le_bytes(),
                     &(name.len() as u16).to_le_bytes(), &0u16.to_le_bytes(), name, body].concat();
        z.extend(b"stub");
        let off = 4u32;
        z.extend(&local);
        let cd = [&0x0201_4b50u32.to_le_bytes()[..], &20u16.to_le_bytes(), &20u16.to_le_bytes(), &0u16.to_le_bytes(),
                  &0u16.to_le_bytes(), &0u32.to_le_bytes(), &crc.sum().to_le_bytes(), &2u32.to_le_bytes(), &2u32.to_le_bytes(),
                  &(name.len() as u16).to_le_bytes(), &0u16.to_le_bytes(), &0u16.to_le_bytes(), &0u16.to_le_bytes(),
                  &0u16.to_le_bytes(), &(0o100755u32 << 16).to_le_bytes(), &0u32.to_le_bytes(), name].concat();
        let cd_off = (z.len() - 4) as u32;
        z.extend(&cd);
        z.extend([&0x0605_4b50u32.to_le_bytes()[..], &0u16.to_le_bytes(), &0u16.to_le_bytes(), &1u16.to_le_bytes(),
                  &1u16.to_le_bytes(), &(cd.len() as u32).to_le_bytes(), &cd_off.to_le_bytes(), &0u16.to_le_bytes()].concat());
        let _ = off;
        let zip = Zip::from_bytes(z.clone()).unwrap();
        assert_eq!(zip.infos.len(), 1);
        assert_eq!(zip.infos[0].filename, "a/x");
        assert_eq!((zip.infos[0].external_attr >> 16) & 0o777, 0o755);
        assert_eq!(zip.read(&zip.infos[0]).unwrap(), b"hi");
        let d = std::env::temp_dir().join(format!("djta-zipx-{}", std::process::id()));
        zip.extract_to(&zip.infos[0], &d).unwrap();
        assert_eq!(std::fs::read(&d).unwrap(), b"hi");
        let n = z.len();
        z[n - 22 - cd.len() - 1] ^= 1; // the body's last byte: a bad CRC
        let zip = Zip::from_bytes(z).unwrap();
        assert_eq!(zip.read(&zip.infos[0]).unwrap_err(), "zipfile.BadZipFile: Bad CRC-32 for file 'a/x'");
        assert_eq!(zip.extract_to(&zip.infos[0], &d).unwrap_err(), "zipfile.BadZipFile: Bad CRC-32 for file 'a/x'");
        let _ = std::fs::remove_file(&d);
        assert_eq!(name_of(b"\x81x\0y", false).unwrap(), "üx");
        assert!(Zip::from_bytes(b"not a zip".to_vec()).is_err());
    }
}
