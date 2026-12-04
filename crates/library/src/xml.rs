//! collection.nml as `xml.etree.ElementTree` sees it: the elements and their attributes as expat reports them
//! (line ends made "\n", tabs and newlines in attribute values made spaces, the five entities and character
//! references), and the well-formedness checks expat makes. What the app's NML never has is a message
//! (`Unsupported`): a DOCTYPE, an encoding other than UTF-8, non-ASCII or namespaced names.

use std::fmt;

#[derive(Debug)]
pub enum XmlError {
    /// expat would raise ParseError (message close to expat's, not the same).
    Parse(String),
    /// outside what this reader does: a message saying so.
    Unsupported(String),
}

impl fmt::Display for XmlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            XmlError::Parse(m) | XmlError::Unsupported(m) => f.write_str(m),
        }
    }
}

pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<usize>,
}

impl Element {
    pub fn get(&self, k: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
    }
}

pub struct Doc {
    pub els: Vec<Element>,
    pub root: usize,
}

impl Doc {
    /// `e.find(name)`: the first child of that name.
    pub fn find(&self, e: usize, name: &str) -> Option<usize> {
        self.els[e].children.iter().copied().find(|&c| self.els[c].name == name)
    }

    /// `e.findall(name)`.
    pub fn findall<'a>(&'a self, e: usize, name: &'a str) -> impl Iterator<Item = usize> + 'a {
        self.els[e].children.iter().copied().filter(move |&c| self.els[c].name == name)
    }

    /// `e.iter(name)`: e and its descendants of that name, in document order.
    pub fn iter(&self, e: usize, name: &str) -> Vec<usize> {
        let mut out = Vec::new();
        let mut stack = vec![e];
        while let Some(x) = stack.pop() {
            if self.els[x].name == name {
                out.push(x);
            }
            stack.extend(self.els[x].children.iter().rev().copied());
        }
        out
    }
}

fn is_char(c: char) -> bool {
    matches!(c as u32, 0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF)
}

struct P<'a> {
    s: &'a str,
    b: &'a [u8],
    i: usize,
    line: usize,
}

type R<T> = Result<T, XmlError>;

impl<'a> P<'a> {
    fn err<T>(&self, what: &str) -> R<T> {
        let line = 1 + self.s[..self.i.min(self.s.len())].matches('\n').count() + self.line;
        Err(XmlError::Parse(format!("{what}: line {line}")))
    }
    fn starts(&self, p: &str) -> bool {
        self.s[self.i..].starts_with(p)
    }
    fn space(&mut self) -> bool {
        let st = self.i;
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
        self.i > st
    }
    fn name(&mut self) -> R<String> {
        let st = self.i;
        while self.i < self.b.len() {
            let c = self.b[self.i];
            let start = self.i == st;
            if c.is_ascii_alphabetic() || c == b'_' || (!start && (c.is_ascii_digit() || c == b'.' || c == b'-')) {
                self.i += 1;
            } else if c == b':' {
                return Err(XmlError::Unsupported("XML with a namespaced name: this version doesn't read it".into()));
            } else if c >= 0x80 {
                return Err(XmlError::Unsupported("XML with a non-ASCII element or attribute name: this version doesn't read it".into()));
            } else {
                break;
            }
        }
        if self.i == st {
            return self.err("not well-formed (invalid token)");
        }
        Ok(self.s[st..self.i].to_string())
    }
    /// A reference after "&": the text it stands for.
    fn reference(&mut self) -> R<String> {
        self.i += 1;
        if self.starts("#") {
            self.i += 1;
            let hex = self.starts("x");
            if hex {
                self.i += 1;
            }
            let st = self.i;
            while self.i < self.b.len() && (if hex { self.b[self.i].is_ascii_hexdigit() } else { self.b[self.i].is_ascii_digit() }) {
                self.i += 1;
            }
            if st == self.i || !self.starts(";") {
                return self.err("not well-formed (invalid token)");
            }
            let n = u32::from_str_radix(&self.s[st..self.i], if hex { 16 } else { 10 }).ok();
            self.i += 1;
            return match n.and_then(char::from_u32).filter(|&c| is_char(c)) {
                Some(c) => Ok(c.to_string()),
                None => self.err("reference to invalid character number"),
            };
        }
        let n = self.name()?;
        if !self.starts(";") {
            return self.err("not well-formed (invalid token)");
        }
        self.i += 1;
        Ok(match n.as_str() {
            "lt" => "<",
            "gt" => ">",
            "amp" => "&",
            "quot" => "\"",
            "apos" => "'",
            _ => return self.err("undefined entity"),
        }
        .to_string())
    }
    fn chars_ok(&self, t: &str) -> R<()> {
        if t.chars().all(is_char) { Ok(()) } else { self.err("not well-formed (invalid token)") }
    }
    fn comment(&mut self) -> R<()> {
        self.i += 4;
        match self.s[self.i..].find("--") {
            Some(k) if self.s[self.i + k..].starts_with("-->") => {
                self.chars_ok(&self.s[self.i..self.i + k])?;
                self.i += k + 3;
                Ok(())
            }
            _ => self.err("not well-formed (invalid token)"),
        }
    }
    fn pi(&mut self) -> R<()> {
        self.i += 2;
        let n = self.name()?;
        if n.eq_ignore_ascii_case("xml") {
            return self.err("XML or text declaration not at start of entity");
        }
        match self.s[self.i..].find("?>") {
            Some(k) => {
                let body = &self.s[self.i..self.i + k];
                if !body.is_empty() && !body.starts_with([' ', '\t', '\n', '\r']) {
                    return self.err("not well-formed (invalid token)");
                }
                self.chars_ok(body)?;
                self.i += k + 2;
                Ok(())
            }
            None => self.err("unclosed token"),
        }
    }
    fn misc(&mut self) -> R<()> {
        loop {
            self.space();
            if self.starts("<!--") {
                self.comment()?;
            } else if self.starts("<?") {
                self.pi()?;
            } else {
                return Ok(());
            }
        }
    }
    fn element(&mut self, els: &mut Vec<Element>) -> R<usize> {
        // iterative, so deep nesting can't overflow the stack
        let mut stack: Vec<usize> = Vec::new();
        let mut top = None;
        loop {
            if stack.is_empty() && top.is_some() {
                return Ok(top.unwrap());
            }
            if self.i >= self.b.len() {
                return self.err("no element found");
            }
            if !stack.is_empty() && self.b[self.i] != b'<' {
                // character data up to the next markup
                let k = self.s[self.i..].find(['<', '&']).map_or(self.b.len(), |k| self.i + k);
                let t = &self.s[self.i..k];
                if t.contains("]]>") {
                    return self.err("not well-formed (invalid token)");
                }
                self.chars_ok(t)?;
                self.i = k;
                if self.starts("&") {
                    self.reference()?;
                }
                continue;
            }
            if self.b[self.i] != b'<' {
                return self.err("syntax error");
            }
            if self.starts("</") {
                if stack.is_empty() {
                    return self.err("syntax error");
                }
                self.i += 2;
                let n = self.name()?;
                self.space();
                if !self.starts(">") {
                    return self.err("not well-formed (invalid token)");
                }
                self.i += 1;
                let open = stack.pop().unwrap();
                if els[open].name != n {
                    return self.err("mismatched tag");
                }
                continue;
            }
            if self.starts("<!--") {
                if stack.is_empty() {
                    return self.err("syntax error");
                }
                self.comment()?;
                continue;
            }
            if self.starts("<![CDATA[") {
                if stack.is_empty() {
                    return self.err("syntax error");
                }
                self.i += 9;
                match self.s[self.i..].find("]]>") {
                    Some(k) => {
                        self.chars_ok(&self.s[self.i..self.i + k])?;
                        self.i += k + 3;
                    }
                    None => return self.err("unclosed CDATA section"),
                }
                continue;
            }
            if self.starts("<?") {
                if stack.is_empty() {
                    return self.err("syntax error");
                }
                self.pi()?;
                continue;
            }
            if self.starts("<!") {
                return self.err("syntax error");
            }
            self.i += 1;
            let name = self.name()?;
            let mut attrs: Vec<(String, String)> = Vec::new();
            loop {
                let sp = self.space();
                if self.starts("/>") || self.starts(">") {
                    break;
                }
                if !sp {
                    return self.err("not well-formed (invalid token)");
                }
                let an = self.name()?;
                if an == "xmlns" || an.starts_with("xmlns") && an.len() == 5 {
                    return Err(XmlError::Unsupported("XML with a namespace declaration: this version doesn't read it".into()));
                }
                self.space();
                if !self.starts("=") {
                    return self.err("not well-formed (invalid token)");
                }
                self.i += 1;
                self.space();
                let q = match self.b.get(self.i) {
                    Some(&q @ (b'"' | b'\'')) => q as char,
                    _ => return self.err("not well-formed (invalid token)"),
                };
                self.i += 1;
                let mut v = String::new();
                loop {
                    let Some(c) = self.s[self.i..].chars().next() else {
                        return self.err("unclosed token");
                    };
                    if c == q {
                        self.i += 1;
                        break;
                    }
                    match c {
                        '<' => return self.err("not well-formed (invalid token)"),
                        '&' => v.push_str(&self.reference()?),
                        '\t' | '\n' | '\r' => {
                            v.push(' ');
                            self.i += 1;
                        }
                        c if !is_char(c) => return self.err("not well-formed (invalid token)"),
                        c => {
                            v.push(c);
                            self.i += c.len_utf8();
                        }
                    }
                }
                if attrs.iter().any(|(n, _)| *n == an) {
                    return self.err("duplicate attribute");
                }
                attrs.push((an, v));
            }
            let empty = self.starts("/>");
            self.i += if empty { 2 } else { 1 };
            let id = els.len();
            els.push(Element { name, attrs, children: Vec::new() });
            match stack.last() {
                Some(&p) => els[p].children.push(id),
                None => top = Some(id),
            }
            if !empty {
                stack.push(id);
            }
        }
    }
}

/// `ET.parse(file)` / `ET.fromstring(bytes)`: the tree, or the error.
pub fn parse(bytes: &[u8]) -> Result<Doc, XmlError> {
    let mut b = bytes;
    if b.starts_with(b"\xEF\xBB\xBF") {
        b = &b[3..];
    } else if b.starts_with(b"\xFE\xFF") || b.starts_with(b"\xFF\xFE") || b.starts_with(b"\0") || b.get(1) == Some(&0) {
        return Err(XmlError::Unsupported("XML in UTF-16: this version reads UTF-8 only".into()));
    }
    // the declared encoding first: a file in another one isn't UTF-8 either
    if b.starts_with(b"<?xml") {
        let head = String::from_utf8_lossy(&b[..b.len().min(256)]);
        if let Some(e) = head.split("?>").next().and_then(|d| d.find("encoding").map(|k| d[k + 8..].to_string())) {
            let v = e.trim_start_matches([' ', '=', '\t', '\n', '\r']).trim_start_matches(['"', '\'']);
            let v = v.split(['"', '\'']).next().unwrap_or("").to_ascii_lowercase();
            if v != "utf-8" && v != "utf8" {
                return Err(XmlError::Unsupported(format!("XML in encoding {v}: this version reads UTF-8 only")));
            }
        }
    }
    let s = match std::str::from_utf8(b) {
        Ok(s) => s,
        Err(e) => {
            let line = 1 + b[..e.valid_up_to()].iter().filter(|&&c| c == b'\n').count();
            return Err(XmlError::Parse(format!("not well-formed (invalid token): line {line}")));
        }
    };
    // expat's line ends: "\r\n" and a lone "\r" are "\n"
    let norm;
    let s = if s.contains('\r') {
        norm = s.replace("\r\n", "\n").replace('\r', "\n");
        norm.as_str()
    } else {
        s
    };
    let mut p = P { s, b: s.as_bytes(), i: 0, line: 0 };
    if p.starts("<?xml") && p.b.get(5).is_some_and(|c| matches!(c, b' ' | b'\t' | b'\n')) {
        let Some(k) = s.find("?>") else { return p.err("unclosed token") };
        let decl = &s[5..k];
        if !decl.trim_start().starts_with("version") {
            return Err(XmlError::Unsupported("an XML declaration without version first: this version doesn't read it".into()));
        }
        p.chars_ok(decl)?;
        p.i = k + 2;
    }
    p.misc()?;
    if p.starts("<!DOCTYPE") {
        return Err(XmlError::Unsupported("XML with a DOCTYPE: this version doesn't read it".into()));
    }
    if p.i >= p.b.len() {
        return p.err("no element found");
    }
    let mut els = Vec::new();
    let root = p.element(&mut els)?;
    p.misc()?;
    if p.i < p.b.len() {
        return p.err("junk after document element");
    }
    Ok(Doc { els, root })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attrs() {
        let d = parse(b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\" ?>\r\n<A x=\"a&amp;&#10;b\tc\r\nd\"><B/><!-- c --><B y='1'>t</B></A>\n").unwrap();
        let a = &d.els[d.root];
        assert_eq!(a.get("x"), Some("a&\nb c d"));
        assert_eq!(d.findall(d.root, "B").count(), 2);
        assert!(parse(b"<A><B></A>").is_err());
        assert!(parse(b"<A x=\"1\" x=\"2\"/>").is_err());
        assert!(parse(b"<A x=\"&foo;\"/>").is_err());
        assert!(parse(b"<A/><B/>").is_err());
        assert!(parse(b"<A x=\"\x01\"/>").is_err());
    }
}
