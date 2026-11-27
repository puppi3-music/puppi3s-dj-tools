//! Vorbis comments as mutagen's VComment/VCommentDict (`mutagen/_vorbis.py`) read and write them.

use crate::util;

pub const VENDOR: &str = "Mutagen 1.48.1";

#[derive(Clone, Debug, PartialEq)]
pub struct VComment {
    pub vendor: String,
    pub items: Vec<(String, String)>,
}

/// is_valid_key: printable ASCII from space to "}", no "=", not empty.
pub fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.chars().all(|c| (' '..='}').contains(&c) && c != '=')
}

impl Default for VComment {
    fn default() -> Self {
        VComment { vendor: VENDOR.into(), items: Vec::new() }
    }
}

impl VComment {
    /// VComment.load(errors="replace"): the comment from `data`, and how many bytes it took. `framing` reads the
    /// framing bit after it (Ogg Vorbis), which must be set. Err where mutagen raises (data running out).
    pub fn load(data: &[u8], framing: bool) -> Result<(VComment, usize), String> {
        let mut p = 0usize;
        let take = |p: &mut usize, n: usize| -> Result<&[u8], String> {
            let b = data.get(*p..*p + n).ok_or("file is not a valid Vorbis comment")?;
            *p += n;
            Ok(b)
        };
        let u32le = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize;
        let n = u32le(take(&mut p, 4)?);
        let vendor = util::utf8_replace(take(&mut p, n)?);
        let count = u32le(take(&mut p, 4)?);
        let mut items = Vec::new();
        for i in 0..count {
            let n = u32le(take(&mut p, 4)?);
            let s = util::utf8_replace(take(&mut p, n)?);
            let (tag, value) = match s.split_once('=') {
                Some((t, v)) => (t.to_string(), v.to_string()),
                None => (format!("unknown{i}"), s),
            };
            let tag: String = tag.chars().map(|c| if c.is_ascii() { c } else { '?' }).collect();
            if valid_key(&tag) {
                items.push((tag, value));
            }
        }
        if framing {
            let b = take(&mut p, 1)?;
            if b[0] & 1 == 0 {
                return Err("framing bit was unset".into());
            }
        }
        Ok((VComment { vendor, items }, p))
    }

    pub fn write(&self, framing: bool) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(self.vendor.len() as u32).to_le_bytes());
        out.extend_from_slice(self.vendor.as_bytes());
        out.extend_from_slice(&(self.items.len() as u32).to_le_bytes());
        for (k, v) in &self.items {
            out.extend_from_slice(&((k.len() + 1 + v.len()) as u32).to_le_bytes());
            out.extend_from_slice(k.as_bytes());
            out.push(b'=');
            out.extend_from_slice(v.as_bytes());
        }
        if framing {
            out.push(1);
        }
        out
    }

    /// VCommentDict[key]: the values of every case-insensitive match (None: KeyError, or an invalid key).
    pub fn get(&self, key: &str) -> Option<Vec<String>> {
        if !valid_key(key) {
            return None;
        }
        let key = key.to_ascii_lowercase();
        let v: Vec<String> = self.items.iter().filter(|(k, _)| k.to_ascii_lowercase() == key).map(|(_, v)| v.clone()).collect();
        (!v.is_empty()).then_some(v)
    }

    /// VCommentDict[key] = value (None: `del`, when present). Err: an invalid key (ValueError).
    pub fn set(&mut self, key: &str, value: Option<&str>) -> Result<(), String> {
        if !valid_key(key) {
            return Err(format!("{key:?} is not a valid key"));
        }
        let lower = key.to_ascii_lowercase();
        self.items.retain(|(k, _)| k.to_ascii_lowercase() != lower);
        if let Some(v) = value {
            self.items.push((key.to_string(), v.to_string()));
        }
        Ok(())
    }
}
