//! JSON text exactly as Python's `json.dumps` writes it with its defaults (`", "` and `": "` between items,
//! `ensure_ascii`, `allow_nan`), and read back as `json.loads` reads it, so cache.db's `moods`, `instruments` and
//! `extra` columns stay byte for byte what the Python app writes.

/// A JSON value. Objects keep their order (Python dicts are ordered).
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    /// Python's truth value: empty containers and strings, 0, 0.0, None and False are false.
    pub fn truthy(&self) -> bool {
        match self {
            Json::Null => false,
            Json::Bool(b) => *b,
            Json::Int(i) => *i != 0,
            Json::Float(f) => *f != 0.0,
            Json::Str(s) => !s.is_empty(),
            Json::List(v) => !v.is_empty(),
            Json::Object(v) => !v.is_empty(),
        }
    }
}

/// `repr(x)` of a Python float: the shortest digits that read back as `x`, in fixed notation unless the decimal
/// exponent is below -4 or at least 16 (CPython's `float_repr_style` "short", mode 'r'): `0.0001`, `1e-05`,
/// `1234567890123456.0`, `1e+16`, `nan`, `inf`.
pub fn float_repr(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0.0".into() } else { "0.0".into() };
    }
    // The number of digits from Rust's shortest round-trip form ("-1.2345e-5"); then, like CPython's dtoa, the
    // digits of that length nearest the exact value (when two of that length read back as x, the shortest form may
    // give the other one: -1258510170586117.2 vs .3), which exact formatting gives.
    let shortest = format!("{x:e}");
    let n_digits = shortest.split_once('e').expect("LowerExp has an exponent").0.chars().filter(char::is_ascii_digit).count();
    let e = format!("{x:.*e}", n_digits - 1);
    let (mant, exp) = e.split_once('e').expect("LowerExp has an exponent");
    let exp: i32 = exp.parse().expect("LowerExp exponent");
    let (sign, mant) = mant.strip_prefix('-').map_or(("", mant), |m| ("-", m));
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let n = digits.len() as i32;
    let decpt = exp + 1; // value = 0.d1d2... x 10^decpt
    let mut out = String::from(sign);
    if decpt <= -4 || decpt > 16 {
        out.push_str(&digits[..1]);
        if n > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push_str(&format!("e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs()));
    } else if decpt <= 0 {
        out.push_str("0.");
        out.push_str(&"0".repeat((-decpt) as usize));
        out.push_str(&digits);
    } else if decpt >= n {
        out.push_str(&digits);
        out.push_str(&"0".repeat((decpt - n) as usize));
        out.push_str(".0");
    } else {
        out.push_str(&digits[..decpt as usize]);
        out.push('.');
        out.push_str(&digits[decpt as usize..]);
    }
    out
}

fn push_str_ascii(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            _ => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{u:04x}"));
                }
            }
        }
    }
    out.push('"');
}

fn push_value(out: &mut String, v: &Json) {
    push_value_as(out, v, true)
}

fn push_value_as(out: &mut String, v: &Json, ascii: bool) {
    push_value_sep(out, v, ascii, ", ", ": ")
}

fn push_value_sep(out: &mut String, v: &Json, ascii: bool, item_sep: &str, key_sep: &str) {
    let text = |out: &mut String, s: &str| if ascii { push_str_ascii(out, s) } else { push_str_utf8(out, s) };
    match v {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Int(i) => out.push_str(&i.to_string()),
        Json::Float(f) => {
            if f.is_nan() {
                out.push_str("NaN")
            } else if f.is_infinite() {
                out.push_str(if *f > 0.0 { "Infinity" } else { "-Infinity" })
            } else {
                out.push_str(&float_repr(*f))
            }
        }
        Json::Str(s) => text(out, s),
        Json::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(item_sep);
                }
                push_value_sep(out, item, ascii, item_sep, key_sep);
            }
            out.push(']');
        }
        Json::Object(items) => {
            out.push('{');
            for (i, (k, item)) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(item_sep);
                }
                text(out, k);
                out.push_str(key_sep);
                push_value_sep(out, item, ascii, item_sep, key_sep);
            }
            out.push('}');
        }
    }
}

/// A string as `json.dumps(..., ensure_ascii=False)` writes it: only `"`, `\`, and the controls below U+0020 escaped.
fn push_str_utf8(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\0'..='\u{1f}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            _ => out.push(c),
        }
    }
    out.push('"');
}

fn push_indented(out: &mut String, v: &Json, ascii: bool, depth: usize) {
    push_indented_by(out, v, ascii, depth, 2)
}

fn push_indented_by(out: &mut String, v: &Json, ascii: bool, depth: usize, unit: usize) {
    let pad = |out: &mut String, d: usize| {
        out.push('\n');
        out.push_str(&" ".repeat(d * unit));
    };
    let key = |out: &mut String, k: &str| if ascii { push_str_ascii(out, k) } else { push_str_utf8(out, k) };
    match v {
        Json::Str(s) => key(out, s),
        Json::List(items) if !items.is_empty() => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                pad(out, depth + 1);
                push_indented_by(out, item, ascii, depth + 1, unit);
            }
            pad(out, depth);
            out.push(']');
        }
        Json::Object(items) if !items.is_empty() => {
            out.push('{');
            for (i, (k, item)) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                pad(out, depth + 1);
                key(out, k);
                out.push_str(": ");
                push_indented_by(out, item, ascii, depth + 1, unit);
            }
            pad(out, depth);
            out.push('}');
        }
        _ => push_value(out, v),
    }
}

/// `json.dumps(v, indent=2, ensure_ascii=ascii)`.
pub fn dumps_indent(v: &Json, ascii: bool) -> String {
    let mut out = String::new();
    push_indented(&mut out, v, ascii, 0);
    out
}

/// `json.dumps(v, indent=n, ensure_ascii=ascii)`.
pub fn dumps_indent_n(v: &Json, ascii: bool, n: usize) -> String {
    let mut out = String::new();
    push_indented_by(&mut out, v, ascii, 0, n);
    out
}

/// `json.dumps(v, ensure_ascii=False)`.
pub fn dumps_utf8(v: &Json) -> String {
    let mut out = String::new();
    push_value_as(&mut out, v, false);
    out
}

/// `json.dumps(v, separators=(",", ":"))` (ml.to_json).
pub fn dumps_compact(v: &Json) -> String {
    let mut out = String::new();
    push_value_sep(&mut out, v, true, ",", ":");
    out
}

/// Starlette's JSONResponse: `json.dumps(v, ensure_ascii=False, separators=(",", ":"))` (the web server).
pub fn dumps_web(v: &Json) -> String {
    let mut out = String::new();
    push_value_sep(&mut out, v, false, ",", ":");
    out
}

/// `json.dumps(v)`.
pub fn dumps(v: &Json) -> String {
    let mut out = String::new();
    push_value(&mut out, v);
    out
}

/// `json.loads(text)`: also `NaN`, `Infinity` and `-Infinity`; a repeated key keeps its first place and its last
/// value, as a dict does. Integers outside i64 are an error (none are stored).
/// The start of an error for JSON Python reads fine but `Json` can't hold (an int past i64, a lone surrogate): the
/// caller then lets Python read it.
pub const UNREPRESENTABLE: &str = "unrepresentable";

/// `json.JSONDecoder().raw_decode(text)`: the value at the start of `text` (no whitespace skipped before it), with
/// whatever follows it ignored.
pub fn raw_decode(text: &str) -> Result<Json, String> {
    Parser { s: text.as_bytes(), i: 0 }.value()
}

pub fn loads(text: &str) -> Result<Json, String> {
    let mut p = Parser { s: text.as_bytes(), i: 0 };
    p.ws();
    let v = p.value()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(format!("extra data at {}", p.i));
    }
    Ok(v)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    fn eat(&mut self, lit: &str) -> bool {
        if self.s[self.i..].starts_with(lit.as_bytes()) {
            self.i += lit.len();
            true
        } else {
            false
        }
    }

    fn err<T>(&self, what: &str) -> Result<T, String> {
        Err(format!("{what} at {}", self.i))
    }

    fn value(&mut self) -> Result<Json, String> {
        match self.s.get(self.i) {
            None => self.err("expected a value"),
            Some(b'{') => self.object(),
            Some(b'[') => self.list(),
            Some(b'"') => Ok(Json::Str(self.string()?)),
            _ if self.eat("null") => Ok(Json::Null),
            _ if self.eat("true") => Ok(Json::Bool(true)),
            _ if self.eat("false") => Ok(Json::Bool(false)),
            _ if self.eat("NaN") => Ok(Json::Float(f64::NAN)),
            _ if self.eat("Infinity") => Ok(Json::Float(f64::INFINITY)),
            _ if self.eat("-Infinity") => Ok(Json::Float(f64::NEG_INFINITY)),
            _ => self.number(),
        }
    }

    fn number(&mut self) -> Result<Json, String> {
        // json's NUMBER_RE: (-?(?:0|[1-9]\d*))(\.\d+)?([eE][-+]?\d+)?
        let start = self.i;
        let digits = |p: &mut Self| {
            let s = p.i;
            while p.i < p.s.len() && p.s[p.i].is_ascii_digit() {
                p.i += 1;
            }
            p.i - s
        };
        if self.s.get(self.i) == Some(&b'-') {
            self.i += 1;
        }
        match self.s.get(self.i) {
            Some(b'0') => self.i += 1,
            Some(b'1'..=b'9') => {
                digits(self);
            }
            _ => return self.err("expected a value"),
        }
        let mut float = false;
        if self.s.get(self.i) == Some(&b'.') && self.s.get(self.i + 1).is_some_and(u8::is_ascii_digit) {
            self.i += 1;
            digits(self);
            float = true;
        }
        if matches!(self.s.get(self.i), Some(b'e' | b'E')) {
            let save = self.i;
            self.i += 1;
            if matches!(self.s.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if digits(self) == 0 {
                self.i = save;
            } else {
                float = true;
            }
        }
        let t = std::str::from_utf8(&self.s[start..self.i]).expect("ascii");
        if float {
            t.parse::<f64>().map(Json::Float).map_err(|e| e.to_string())
        } else {
            t.parse::<i64>().map(Json::Int).map_err(|e| format!("{UNREPRESENTABLE}: {t}: {e}"))
        }
    }

    fn hex4(&mut self) -> Result<u32, String> {
        // four hex digits, as Python's C scanner checks them (from_str_radix alone would take a leading '+')
        let h = self.s.get(self.i..self.i + 4).filter(|h| h.iter().all(u8::is_ascii_hexdigit));
        let v = h.and_then(|h| u32::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match v {
            Some(v) => {
                self.i += 4;
                Ok(v)
            }
            None => self.err("invalid \\u escape"),
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.i += 1; // the opening quote
        let mut out = String::new();
        loop {
            let start = self.i;
            while self.i < self.s.len() && self.s[self.i] != b'"' && self.s[self.i] != b'\\' {
                if self.s[self.i] < 0x20 {
                    return self.err("invalid control character");
                }
                self.i += 1;
            }
            out.push_str(std::str::from_utf8(&self.s[start..self.i]).map_err(|e| e.to_string())?);
            match self.s.get(self.i) {
                None => return self.err("unterminated string"),
                Some(b'"') => {
                    self.i += 1;
                    return Ok(out);
                }
                _ => {}
            }
            self.i += 1; // the backslash
            let c = *self.s.get(self.i).ok_or("unterminated string")?;
            self.i += 1;
            match c {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'b' => out.push('\u{8}'),
                b'f' => out.push('\u{c}'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'u' => {
                    let mut u = self.hex4()?;
                    if (0xd800..0xdc00).contains(&u) && self.s[self.i..].starts_with(b"\\u") {
                        let save = self.i;
                        self.i += 2;
                        let lo = self.hex4()?;
                        if (0xdc00..0xe000).contains(&lo) {
                            u = 0x10000 + ((u - 0xd800) << 10) + (lo - 0xdc00);
                        } else {
                            self.i = save;
                        }
                    }
                    // a lone surrogate (Python keeps it) has no Rust char: refuse rather than change the text
                    out.push(char::from_u32(u).ok_or_else(|| format!("{UNREPRESENTABLE}: lone surrogate in a string"))?);
                }
                _ => return self.err("invalid escape"),
            }
        }
    }

    fn list(&mut self) -> Result<Json, String> {
        self.i += 1;
        let mut items = Vec::new();
        self.ws();
        if self.eat("]") {
            return Ok(Json::List(items));
        }
        loop {
            self.ws();
            items.push(self.value()?);
            self.ws();
            if self.eat("]") {
                return Ok(Json::List(items));
            }
            if !self.eat(",") {
                return self.err("expected ',' or ']'");
            }
        }
    }

    fn object(&mut self) -> Result<Json, String> {
        self.i += 1;
        let mut items: Vec<(String, Json)> = Vec::new();
        self.ws();
        if self.eat("}") {
            return Ok(Json::Object(items));
        }
        loop {
            self.ws();
            if self.s.get(self.i) != Some(&b'"') {
                return self.err("expected a key");
            }
            let k = self.string()?;
            self.ws();
            if !self.eat(":") {
                return self.err("expected ':'");
            }
            self.ws();
            let v = self.value()?;
            match items.iter_mut().find(|(have, _)| *have == k) {
                Some(slot) => slot.1 = v,
                None => items.push((k, v)),
            }
            self.ws();
            if self.eat("}") {
                return Ok(Json::Object(items));
            }
            if !self.eat(",") {
                return self.err("expected ',' or '}'");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repr_like_python() {
        for (x, want) in [
            (0.1, "0.1"), (1e-5, "1e-05"), (0.0001, "0.0001"), (1.5e-7, "1.5e-07"), (123.0, "123.0"),
            (1e16, "1e+16"), (1234567890123456.0, "1234567890123456.0"), (-0.5, "-0.5"), (1e300, "1e+300"),
            (0.062, "0.062"), (2.5e-100, "2.5e-100"), (-0.0, "-0.0"), (100.0, "100.0"), (1e22, "1e+22"),
            (-1258510170586117.2, "-1258510170586117.2"),
        ] {
            assert_eq!(float_repr(x), want, "{x}");
        }
    }

    #[test]
    fn dumps_like_python() {
        let v = Json::Object(vec![
            ("aggressive".into(), Json::Float(0.123)),
            ("a\"b\u{e9}\u{1f600}".into(), Json::List(vec![Json::Null, Json::Bool(true), Json::Int(-3)])),
            ("x".into(), Json::Float(f64::NAN)),
            ("e".into(), Json::Object(vec![])),
        ]);
        let s = dumps(&v);
        assert_eq!(s, r#"{"aggressive": 0.123, "a\"b\u00e9\ud83d\ude00": [null, true, -3], "x": NaN, "e": {}}"#);
        let back = loads(&s).unwrap();
        assert_eq!(dumps(&back), s);
        assert_eq!(loads(r#"{"a": 1, "b": 2, "a": 3}"#).unwrap(), Json::Object(vec![
            ("a".into(), Json::Int(3)), ("b".into(), Json::Int(2))]));
        assert_eq!(loads("1e5").unwrap(), Json::Float(1e5));
        assert!(loads(r#""\u+041""#).is_err(), "Python's scanner wants four hex digits");
        assert_eq!(loads(r#""\u0041""#).unwrap(), Json::Str("A".into()));
        assert!(loads("123456789012345678901234567890").unwrap_err().starts_with(UNREPRESENTABLE));
        assert!(loads(r#""\ud800""#).unwrap_err().starts_with(UNREPRESENTABLE));
        assert_eq!(raw_decode(r#"{"a": 1} trailing"#).unwrap(), Json::Object(vec![("a".into(), Json::Int(1))]));
        assert_eq!(loads(" -0 ").unwrap(), Json::Int(0));
    }
}
