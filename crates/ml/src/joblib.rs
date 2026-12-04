//! The 1.x `.joblib` bundles read in Rust (docs/RUST.md stage 15-2): a model trained before stage 7, or a starter
//! made from one, turned once into the JSON `ml.save` writes (`ml.load`'s `to_json(joblib.load(path))`), so nothing
//! has to be trained again and the picks stay the same.
//!
//! - The file: plain, or zlib / gzip as joblib's `compress=` writes it.
//! - The pickle: the opcodes protocols 2 to 5 use. Classes are never imported: an instance is its class's name, its
//!   constructor arguments and its `__setstate__` state, and only the ones below are read.
//! - joblib's `NumpyArrayWrapper`: after its BUILD come the array's bytes (a padding byte and padding first, when
//!   it has `numpy_array_alignment_bytes`), or, for an object array, a whole pickle of it.
//! - numpy: `dtype` (plain kinds, Unicode, structured), `scalar`, `_reconstruct` and `_frombuffer`.
//! - `ml._enc` and `ml.spec` on the result: the bundle's values, and per sklearn model the spec crates/ml reads
//!   (Pipeline, StandardScaler, colors.BlockWeights, PCA, Ridge(CV), LinearRegression, LogisticRegression(CV),
//!   KNeighborsRegressor, IsotonicRegression, HistGradientBoostingClassifier).
//!
//! Python's `ml.Unsupported` (something the JSON can't hold, so `ml.load` keeps joblib's objects) is
//! `Error::Unsupported`; a file joblib itself can't load is `Error::Invalid`.

use std::cell::RefCell;
use std::io::Read;
use std::rc::Rc;

use store::pyjson::{self, Json};

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// ml.Unsupported: a value ml.to_json can't write
    Unsupported(String),
    /// joblib.load raises (or ml.spec: an attribute the model lacks)
    Invalid(String),
}

type Res<T> = Result<T, Error>;

fn bad<T>(m: impl Into<String>) -> Res<T> {
    Err(Error::Invalid(m.into()))
}

fn unsup<T>(m: impl Into<String>) -> Res<T> {
    Err(Error::Unsupported(m.into()))
}

/// ml.to_json(joblib.load(file)): the JSON text ml.load writes beside a `.joblib`.
pub fn to_json(file: &[u8]) -> Res<String> {
    let bundle = load(file)?;
    let enc = enc(&bundle)?;
    Ok(pyjson::dumps_compact(&Json::Object(vec![("format".into(), Json::Int(1)), ("bundle".into(), enc)])))
}

/// joblib.load(file): the pickled object.
pub fn load(file: &[u8]) -> Res<V> {
    let data = decompress(file)?;
    let mut u = Unpickler { d: &data, pos: 0 };
    u.load()
}

/// joblib's _detect_compressor and its readers: zlib (`compress=` 1-9, the default) and gzip.
fn decompress(file: &[u8]) -> Res<Vec<u8>> {
    let mut out = vec![];
    if file.starts_with(b"\x78") {
        flate2::read::ZlibDecoder::new(file).read_to_end(&mut out).map_err(|e| Error::Invalid(format!("zlib: {e}")))?;
    } else if file.starts_with(b"\x1f\x8b") {
        flate2::read::MultiGzDecoder::new(file).read_to_end(&mut out).map_err(|e| Error::Invalid(format!("gzip: {e}")))?;
    } else if file.starts_with(b"\x80") {
        out = file.to_vec();
    } else {
        return bad("not a joblib file this version reads (compressed with bz2, lzma or lz4, or from joblib before 0.10)");
    }
    Ok(out)
}

// ---- the values ------------------------------------------------------------------------------------------------

/// A numpy dtype: kind (`f`, `i`, `u`, `b`, `U`, `S`, `O`, `V`), item size in bytes, byte order as `dtype.str`
/// writes it, and a structured dtype's fields (name, dtype, offset).
#[derive(Debug, Clone, PartialEq)]
pub struct Dtype {
    pub kind: char,
    pub size: usize,
    pub order: char,
    pub fields: Vec<(String, Dtype, usize)>,
}

impl Dtype {
    /// numpy.dtype(obj, align, copy) before its __setstate__: `obj` as numpy pickles it ('f8', 'U5', 'V9', 'O8').
    fn new(obj: &str) -> Res<Dtype> {
        let mut ch = obj.chars();
        let (order, kind) = match ch.next() {
            Some(c @ ('<' | '>' | '|' | '=')) => (c, ch.next().unwrap_or(' ')),
            Some(c) => ('=', c),
            None => return bad("an empty dtype"),
        };
        let kind = if kind == '?' { 'b' } else { kind };
        if !"fiubUSOV".contains(kind) {
            return unsup(format!("a numpy dtype {obj}"));
        }
        let n: usize = ch.as_str().parse().unwrap_or(0);
        let size = match kind {
            'U' => n * 4,
            'O' => 8,
            'b' => 1,
            _ => n,
        };
        Ok(Dtype { kind, size, order, fields: vec![] })
    }

    /// dtype.__setstate__((version, endian, subarray, names, fields, elsize, alignment, flags[, metadata])).
    fn set_state(&mut self, st: &V) -> Res<()> {
        let V::Tuple(t) = st else { return bad("dtype state") };
        if t.len() < 8 {
            return bad("dtype state");
        }
        if let V::Str(e) = &t[1] {
            self.order = e.chars().next().unwrap_or('=');
        }
        if !matches!(t[2], V::None) {
            return unsup("a numpy dtype with a subarray");
        }
        if let V::Int(n) = t[5]
            && n > 0
        {
            self.size = n as usize;
        }
        if let (V::Tuple(names), V::Dict(fields)) = (&t[3], &t[4]) {
            let fields = fields.borrow();
            for name in names.iter() {
                let V::Str(nm) = name else { return bad("dtype field name") };
                let Some((_, f)) = fields.iter().find(|(k, _)| matches!(k, V::Str(s) if s == nm)) else { return bad("dtype field") };
                let V::Tuple(f) = f else { return bad("dtype field") };
                let (Some(V::Dtype(d)), Some(V::Int(off))) = (f.first(), f.get(1)) else { return bad("dtype field") };
                self.fields.push((nm.clone(), d.borrow().clone(), *off as usize));
            }
        }
        Ok(())
    }

    /// dtype.str ('<f8', '|b1', '<U5', '|O' for objects; `_enc` writes "object" for those).
    pub fn str(&self) -> String {
        let order = match self.order {
            '=' => if self.size <= 1 || matches!(self.kind, 'S' | 'O' | 'V') { '|' } else { '<' },
            c => c,
        };
        let n = match self.kind {
            'U' => self.size / 4,
            'O' => return "|O".into(),
            _ => self.size,
        };
        format!("{order}{}{n}", self.kind)
    }

    fn has_object(&self) -> bool {
        self.kind == 'O' || self.fields.iter().any(|f| f.1.has_object())
    }

    /// One element from its bytes, as `.item()` / `.tolist()` gives it.
    fn item(&self, b: &[u8]) -> Res<V> {
        let big = self.order == '>';
        let fix = |b: &[u8]| -> Vec<u8> { if big { b.iter().rev().copied().collect() } else { b.to_vec() } };
        Ok(match (self.kind, self.size) {
            ('f', 2) => V::Float(f16(u16::from_le_bytes(fix(b).try_into().unwrap()))),
            ('f', 4) => V::Float(f32::from_le_bytes(fix(b).try_into().unwrap()) as f64),
            ('f', 8) => V::Float(f64::from_le_bytes(fix(b).try_into().unwrap())),
            ('i', 1 | 2 | 4 | 8) => {
                let mut x = [0u8; 8];
                let v = fix(b);
                x[..v.len()].copy_from_slice(&v);
                let sh = 64 - 8 * v.len() as u32;
                V::Int((i64::from_le_bytes(x) << sh) >> sh)
            }
            ('u', 1 | 2 | 4 | 8) => {
                let mut x = [0u8; 8];
                let v = fix(b);
                x[..v.len()].copy_from_slice(&v);
                let n = u64::from_le_bytes(x);
                V::Int(i64::try_from(n).map_err(|_| Error::Unsupported("an unsigned integer past i64".into()))?)
            }
            ('b', 1) => V::Bool(b[0] != 0),
            ('U', _) => {
                let mut s = String::new();
                for c in b.chunks(4) {
                    let n = if big { u32::from_be_bytes(c.try_into().unwrap()) } else { u32::from_le_bytes(c.try_into().unwrap()) };
                    s.push(char::from_u32(n).ok_or(Error::Unsupported("a lone surrogate".into()))?);
                }
                V::Str(s.trim_end_matches('\0').to_string())
            }
            ('S', _) => {
                let mut v = b.to_vec();
                while v.last() == Some(&0) {
                    v.pop();
                }
                V::Bytes(Rc::new(v))
            }
            ('V', _) if !self.fields.is_empty() => {
                let mut rec = vec![];
                for (n, d, off) in &self.fields {
                    rec.push((n.clone(), d.item(b.get(*off..off + d.size).ok_or(Error::Invalid("record".into()))?)?));
                }
                V::Record(Rc::new(rec))
            }
            _ => return unsup(format!("a numpy {}", self.str())),
        })
    }
}

/// An IEEE half as a double (exact).
fn f16(h: u16) -> f64 {
    let (s, e, m) = ((h >> 15) as i32, ((h >> 10) & 0x1f) as i32, (h & 0x3ff) as f64);
    let v = match e {
        0 => m * 2f64.powi(-24),
        31 => if m == 0.0 { f64::INFINITY } else { f64::NAN },
        _ => (1.0 + m / 1024.0) * 2f64.powi(e - 15),
    };
    if s == 1 { -v } else { v }
}

/// A numpy array: its dtype, shape and elements in C order.
#[derive(Debug, Clone)]
pub struct Array {
    pub dtype: Dtype,
    pub shape: Vec<usize>,
    pub items: Vec<V>,
}

impl Array {
    /// From raw bytes in `fortran` or C order.
    fn from_bytes(dtype: Dtype, shape: Vec<usize>, fortran: bool, raw: &[u8]) -> Res<Array> {
        let n: usize = shape.iter().product();
        if dtype.size == 0 && n > 0 || raw.len() != n * dtype.size {
            return bad("array data of the wrong size");
        }
        let mut items: Vec<V> = (0..n).map(|i| dtype.item(&raw[i * dtype.size..(i + 1) * dtype.size])).collect::<Res<_>>()?;
        if fortran && shape.len() > 1 {
            items = c_order(&items, &shape);
        }
        Ok(Array { dtype, shape, items })
    }
}

/// Elements stored in Fortran order, in C order.
fn c_order(f: &[V], shape: &[usize]) -> Vec<V> {
    let n = f.len();
    let mut out = Vec::with_capacity(n);
    let mut idx = vec![0usize; shape.len()];
    for _ in 0..n {
        let (mut off, mut stride) = (0, 1);
        for (k, &s) in shape.iter().enumerate() {
            off += idx[k] * stride;
            stride *= s;
        }
        out.push(f[off].clone());
        for k in (0..shape.len()).rev() {
            idx[k] += 1;
            if idx[k] < shape[k] {
                break;
            }
            idx[k] = 0;
        }
    }
    out
}

/// An instance: its class (module, name), constructor arguments and state.
#[derive(Debug, Clone)]
pub struct Obj {
    pub module: String,
    pub name: String,
    pub args: V,
    pub state: V,
    pub items: Vec<(V, V)>,
}

/// A pickled value.
#[derive(Debug, Clone)]
pub enum V {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Bytes(Rc<Vec<u8>>),
    List(Rc<RefCell<Vec<V>>>),
    Tuple(Rc<Vec<V>>),
    Dict(Rc<RefCell<Vec<(V, V)>>>),
    Set(Rc<RefCell<Vec<V>>>),
    Global(Rc<(String, String)>),
    Obj(Rc<RefCell<Obj>>),
    Dtype(Rc<RefCell<Dtype>>),
    /// a numpy scalar (np.generic)
    Scalar(Rc<(Dtype, V)>),
    Array(Rc<RefCell<Array>>),
    /// one element of a structured array
    Record(Rc<Vec<(String, V)>>),
    /// an int past i64 (only kept, never read)
    BigInt,
    Mark,
}

impl V {
    fn dict() -> V {
        V::Dict(Rc::new(RefCell::new(vec![])))
    }

    /// An attribute from an instance's state dict.
    pub fn attr(&self, k: &str) -> Option<V> {
        let V::Obj(o) = self else { return None };
        let o = o.borrow();
        let V::Dict(d) = &o.state else { return None };
        d.borrow().iter().find(|(n, _)| matches!(n, V::Str(s) if s == k)).map(|(_, v)| v.clone())
    }

    fn class_name(&self) -> String {
        match self {
            V::Obj(o) => o.borrow().name.clone(),
            V::None => "NoneType".into(),
            V::Bool(_) => "bool".into(),
            V::Int(_) => "int".into(),
            V::Float(_) => "float".into(),
            V::Str(_) => "str".into(),
            V::Bytes(_) => "bytes".into(),
            V::List(_) => "list".into(),
            V::Tuple(_) => "tuple".into(),
            V::Dict(_) => "dict".into(),
            V::Set(_) => "set".into(),
            V::Global(_) => "type".into(),
            V::Dtype(_) => "dtype".into(),
            V::Scalar(s) => s.0.str(),
            V::Array(_) => "ndarray".into(),
            V::Record(_) => "void".into(),
            V::BigInt => "int".into(),
            V::Mark => "mark".into(),
        }
    }

    /// Python's truth value (what `if x` / `not x` take), for the values the specs test.
    fn truthy(&self) -> Res<bool> {
        Ok(match self {
            V::None => false,
            V::Bool(b) => *b,
            V::Int(i) => *i != 0,
            V::Float(f) => *f != 0.0,
            V::Str(s) => !s.is_empty(),
            V::List(l) => !l.borrow().is_empty(),
            V::Tuple(t) => !t.is_empty(),
            V::Dict(d) => !d.borrow().is_empty(),
            V::Scalar(s) => s.1.truthy()?,
            _ => return bad(format!("the truth value of a {}", self.class_name())),
        })
    }
}

// ---- the unpickler ---------------------------------------------------------------------------------------------

struct Unpickler<'a> {
    d: &'a [u8],
    pos: usize,
}

fn is_numpy(m: &str, sub: &str) -> bool {
    m == format!("numpy.core.{sub}") || m == format!("numpy._core.{sub}")
}

impl Unpickler<'_> {
    fn take(&mut self, n: usize) -> Res<&[u8]> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.d.len()).ok_or(Error::Invalid("the file ends early".into()))?;
        let s = &self.d[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    fn u8(&mut self) -> Res<u8> {
        Ok(self.take(1)?[0])
    }

    fn le(&mut self, n: usize) -> Res<u64> {
        let b = self.take(n)?;
        let mut x = [0u8; 8];
        x[..n].copy_from_slice(b);
        Ok(u64::from_le_bytes(x))
    }

    fn line(&mut self) -> Res<String> {
        let rest = &self.d[self.pos..];
        let n = rest.iter().position(|&c| c == b'\n').ok_or(Error::Invalid("a line without its end".into()))?;
        let s = String::from_utf8(rest[..n].to_vec()).map_err(|_| Error::Invalid("a line that isn't UTF-8".into()))?;
        self.pos += n + 1;
        Ok(s)
    }

    fn text(&mut self, n: usize) -> Res<V> {
        let b = self.take(n)?.to_vec();
        String::from_utf8(b).map(V::Str).map_err(|_| Error::Unsupported("text that isn't UTF-8".into()))
    }

    /// One pickle, from PROTO to STOP.
    fn load(&mut self) -> Res<V> {
        let mut stack: Vec<V> = vec![];
        let mut marks: Vec<usize> = vec![];
        let mut memo: std::collections::HashMap<u64, V> = Default::default();
        fn pop(s: &mut Vec<V>) -> Res<V> {
            s.pop().ok_or(Error::Invalid("pickle stack underflow".into()))
        }
        fn pop_mark(s: &mut Vec<V>, m: &mut Vec<usize>) -> Res<Vec<V>> {
            let at = m.pop().ok_or(Error::Invalid("no mark".into()))?;
            if at > s.len() {
                return bad("mark past the stack");
            }
            Ok(s.split_off(at))
        }
        loop {
            let op = self.u8()?;
            match op {
                0x80 => {
                    let p = self.u8()?;
                    if p > 5 {
                        return bad(format!("pickle protocol {p}"));
                    }
                }
                0x95 => {
                    self.take(8)?; // FRAME: the frames hold whole opcodes, read in order
                }
                b'.' => return pop(&mut stack),
                b'(' => marks.push(stack.len()),
                b'0' => {
                    if stack.is_empty() {
                        pop_mark(&mut stack, &mut marks)?;
                    } else {
                        stack.pop();
                    }
                }
                b'1' => {
                    pop_mark(&mut stack, &mut marks)?;
                }
                b'2' => {
                    let v = stack.last().cloned().ok_or(Error::Invalid("DUP".into()))?;
                    stack.push(v);
                }
                b'N' => stack.push(V::None),
                0x88 => stack.push(V::Bool(true)),
                0x89 => stack.push(V::Bool(false)),
                b'J' => {
                    let v = self.le(4)? as u32 as i32;
                    stack.push(V::Int(v as i64));
                }
                b'K' => {
                    let v = self.u8()?;
                    stack.push(V::Int(v as i64));
                }
                b'M' => {
                    let v = self.le(2)?;
                    stack.push(V::Int(v as i64));
                }
                0x8a | 0x8b => {
                    let n = if op == 0x8a { self.u8()? as usize } else { self.le(4)? as usize };
                    let b = self.take(n)?;
                    if n > 8 {
                        stack.push(V::BigInt); // only random states hold these; _enc refuses one
                        continue;
                    }
                    let mut x = if b.last().is_some_and(|&l| l & 0x80 != 0) { [0xffu8; 8] } else { [0u8; 8] };
                    x[..n].copy_from_slice(b);
                    stack.push(V::Int(i64::from_le_bytes(x)));
                }
                b'G' => {
                    let b = self.take(8)?;
                    stack.push(V::Float(f64::from_be_bytes(b.try_into().unwrap())));
                }
                0x8c => {
                    let n = self.u8()? as usize;
                    let v = self.text(n)?;
                    stack.push(v);
                }
                b'X' => {
                    let n = self.le(4)? as usize;
                    let v = self.text(n)?;
                    stack.push(v);
                }
                0x8d => {
                    let n = self.le(8)? as usize;
                    let v = self.text(n)?;
                    stack.push(v);
                }
                b'C' | b'B' | 0x8e | 0x96 => {
                    let n = match op {
                        b'C' => self.u8()? as usize,
                        b'B' => self.le(4)? as usize,
                        _ => self.le(8)? as usize,
                    };
                    let b = self.take(n)?.to_vec();
                    stack.push(V::Bytes(Rc::new(b)));
                }
                b']' => stack.push(V::List(Rc::new(RefCell::new(vec![])))),
                b'l' => {
                    let items = pop_mark(&mut stack, &mut marks)?;
                    stack.push(V::List(Rc::new(RefCell::new(items))));
                }
                b'a' => {
                    let v = pop(&mut stack)?;
                    match stack.last() {
                        Some(V::List(l)) => l.borrow_mut().push(v),
                        _ => return bad("APPEND to a non-list"),
                    }
                }
                b'e' => {
                    let items = pop_mark(&mut stack, &mut marks)?;
                    match stack.last() {
                        Some(V::List(l)) => l.borrow_mut().extend(items),
                        _ => return bad("APPENDS to a non-list"),
                    }
                }
                b')' => stack.push(V::Tuple(Rc::new(vec![]))),
                b't' => {
                    let items = pop_mark(&mut stack, &mut marks)?;
                    stack.push(V::Tuple(Rc::new(items)));
                }
                0x85..=0x87 => {
                    let n = (op - 0x84) as usize;
                    if stack.len() < n {
                        return bad("TUPLE past the stack");
                    }
                    let items = stack.split_off(stack.len() - n);
                    stack.push(V::Tuple(Rc::new(items)));
                }
                b'}' => stack.push(V::dict()),
                b'd' => {
                    let items = pop_mark(&mut stack, &mut marks)?;
                    let d = V::dict();
                    set_items(&d, items)?;
                    stack.push(d);
                }
                b's' => {
                    let v = pop(&mut stack)?;
                    let k = pop(&mut stack)?;
                    set_items(stack.last().ok_or(Error::Invalid("SETITEM".into()))?, vec![k, v])?;
                }
                b'u' => {
                    let items = pop_mark(&mut stack, &mut marks)?;
                    set_items(stack.last().ok_or(Error::Invalid("SETITEMS".into()))?, items)?;
                }
                0x8f => stack.push(V::Set(Rc::new(RefCell::new(vec![])))),
                0x90 => {
                    let items = pop_mark(&mut stack, &mut marks)?;
                    match stack.last() {
                        Some(V::Set(s)) => s.borrow_mut().extend(items),
                        _ => return bad("ADDITEMS to a non-set"),
                    }
                }
                0x91 => {
                    let items = pop_mark(&mut stack, &mut marks)?;
                    stack.push(V::Set(Rc::new(RefCell::new(items))));
                }
                b'c' => {
                    let (m, n) = (self.line()?, self.line()?);
                    stack.push(V::Global(Rc::new((m, n))));
                }
                0x93 => {
                    let n = pop(&mut stack)?;
                    let m = pop(&mut stack)?;
                    let (V::Str(m), V::Str(n)) = (m, n) else { return bad("STACK_GLOBAL") };
                    stack.push(V::Global(Rc::new((m, n))));
                }
                b'R' => {
                    let args = pop(&mut stack)?;
                    let f = pop(&mut stack)?;
                    stack.push(reduce(f, args)?);
                }
                0x81 => {
                    let args = pop(&mut stack)?;
                    let cls = pop(&mut stack)?;
                    stack.push(new_obj(cls, args)?);
                }
                0x92 => {
                    let _kw = pop(&mut stack)?;
                    let args = pop(&mut stack)?;
                    let cls = pop(&mut stack)?;
                    stack.push(new_obj(cls, args)?);
                }
                b'b' => {
                    let st = pop(&mut stack)?;
                    let top = stack.last().cloned().ok_or(Error::Invalid("BUILD".into()))?;
                    build(&top, st)?;
                    // joblib's NumpyUnpickler.load_build: the wrapper's array follows in the file
                    if let V::Obj(o) = &top
                        && o.borrow().module == "joblib.numpy_pickle"
                        && o.borrow().name == "NumpyArrayWrapper"
                    {
                        stack.pop();
                        let a = self.read_array(&top)?;
                        stack.push(a);
                    }
                }
                0x94 => {
                    let v = stack.last().cloned().ok_or(Error::Invalid("MEMOIZE".into()))?;
                    memo.insert(memo.len() as u64, v);
                }
                b'q' | b'r' => {
                    let i = if op == b'q' { self.u8()? as u64 } else { self.le(4)? };
                    let v = stack.last().cloned().ok_or(Error::Invalid("PUT".into()))?;
                    memo.insert(i, v);
                }
                b'h' | b'j' => {
                    let i = if op == b'h' { self.u8()? as u64 } else { self.le(4)? };
                    stack.push(memo.get(&i).cloned().ok_or(Error::Invalid("a memo entry that isn't there".into()))?);
                }
                _ => return bad(format!("pickle opcode {op:#04x}")),
            }
        }
    }

    /// NumpyArrayWrapper.read_array.
    fn read_array(&mut self, w: &V) -> Res<V> {
        let shape: Vec<usize> = match w.attr("shape") {
            Some(V::Tuple(t)) => t.iter().map(|x| match x { V::Int(n) if *n >= 0 => Ok(*n as usize), _ => bad("array shape") }).collect::<Res<_>>()?,
            _ => return bad("array shape"),
        };
        let Some(V::Dtype(dt)) = w.attr("dtype") else { return bad("array dtype") };
        let dt = dt.borrow().clone();
        // ensure_native_byte_order: a big-endian array comes back little-endian (a structured one, '|', as it is)
        let native = |mut d: Dtype| {
            if d.order == '>' {
                d.order = '<';
            }
            d
        };
        if dt.has_object() {
            let mut inner = Unpickler { d: self.d, pos: self.pos };
            let a = inner.load()?;
            self.pos = inner.pos;
            return Ok(a);
        }
        if matches!(w.attr("numpy_array_alignment_bytes"), Some(V::Int(_))) {
            let pad = self.u8()? as usize;
            self.take(pad)?;
        }
        let n: usize = shape.iter().product();
        let raw = self.take(n * dt.size)?.to_vec();
        let fortran = matches!(w.attr("order"), Some(V::Str(o)) if o == "F");
        let mut a = Array::from_bytes(dt, shape, fortran, &raw)?;
        a.dtype = native(a.dtype);
        Ok(V::Array(Rc::new(RefCell::new(a))))
    }
}

fn set_items(d: &V, items: Vec<V>) -> Res<()> {
    if items.len() % 2 != 0 {
        return bad("SETITEMS with an odd count");
    }
    let target = match d {
        V::Dict(d) => d.clone(),
        V::Obj(o) => {
            let mut o = o.borrow_mut();
            let mut it = items.into_iter();
            while let (Some(k), Some(v)) = (it.next(), it.next()) {
                o.items.push((k, v));
            }
            return Ok(());
        }
        _ => return bad("SETITEMS on a non-dict"),
    };
    let mut t = target.borrow_mut();
    let mut it = items.into_iter();
    while let (Some(k), Some(v)) = (it.next(), it.next()) {
        match t.iter_mut().find(|(x, _)| key_eq(x, &k)) {
            Some(slot) => slot.1 = v,
            None => t.push((k, v)),
        }
    }
    Ok(())
}

/// Dict keys equal as Python's are (for the key types bundles have).
fn key_eq(a: &V, b: &V) -> bool {
    match (a, b) {
        (V::Str(x), V::Str(y)) => x == y,
        (V::Int(x), V::Int(y)) => x == y,
        (V::Bool(x), V::Bool(y)) => x == y,
        (V::Int(x), V::Bool(y)) | (V::Bool(y), V::Int(x)) => *x == *y as i64,
        (V::Float(x), V::Float(y)) => x == y,
        (V::Int(x), V::Float(y)) | (V::Float(y), V::Int(x)) => *x as f64 == *y,
        (V::None, V::None) => true,
        (V::Tuple(x), V::Tuple(y)) => x.len() == y.len() && x.iter().zip(y.iter()).all(|(a, b)| key_eq(a, b)),
        _ => false,
    }
}

fn args_of(args: &V) -> Res<Vec<V>> {
    match args {
        V::Tuple(t) => Ok(t.to_vec()),
        _ => bad("arguments that aren't a tuple"),
    }
}

/// cls.__new__(cls, *args) (NEWOBJ).
fn new_obj(cls: V, args: V) -> Res<V> {
    let V::Global(g) = cls else { return bad("NEWOBJ of a non-class") };
    if g.0 == "collections" && g.1 == "OrderedDict" || g.0 == "builtins" && g.1 == "dict" {
        return Ok(V::dict());
    }
    Ok(V::Obj(Rc::new(RefCell::new(Obj { module: g.0.clone(), name: g.1.clone(), args, state: V::None, items: vec![] }))))
}

/// f(*args) (REDUCE), for the callables numpy and the standard library pickle with; any other gives an instance.
fn reduce(f: V, args: V) -> Res<V> {
    let V::Global(g) = &f else { return bad("REDUCE of a non-callable") };
    let (m, n) = (g.0.as_str(), g.1.as_str());
    let a = args_of(&args)?;
    if m == "numpy" && n == "dtype" {
        let Some(V::Str(s)) = a.first() else { return bad("numpy.dtype's argument") };
        return Ok(V::Dtype(Rc::new(RefCell::new(Dtype::new(s)?))));
    }
    if is_numpy(m, "multiarray") && n == "scalar" {
        let Some(V::Dtype(d)) = a.first() else { return bad("numpy scalar") };
        let d = d.borrow().clone();
        let v = match a.get(1) {
            Some(V::Bytes(b)) if b.len() == d.size => d.item(b)?,
            Some(V::Str(s)) if d.kind != 'O' => d.item(&s.chars().map(|c| c as u32 as u8).collect::<Vec<_>>())?, // latin-1 as protocol 2 writes bytes
            Some(v) if d.kind == 'O' => v.clone(),
            _ => return bad("numpy scalar's data"),
        };
        return Ok(V::Scalar(Rc::new((d, v))));
    }
    if is_numpy(m, "multiarray") && n == "_reconstruct" {
        return Ok(V::Array(Rc::new(RefCell::new(Array { dtype: Dtype::new("f8")?, shape: vec![0], items: vec![] }))));
    }
    if is_numpy(m, "numeric") && n == "_frombuffer" {
        let (Some(V::Bytes(b)), Some(V::Dtype(d)), Some(V::Tuple(sh)), Some(V::Str(o))) = (a.first(), a.get(1), a.get(2), a.get(3)) else {
            return bad("numpy _frombuffer");
        };
        let shape = sh.iter().map(|x| match x { V::Int(n) if *n >= 0 => Ok(*n as usize), _ => bad("shape") }).collect::<Res<_>>()?;
        let arr = Array::from_bytes(d.borrow().clone(), shape, o == "F", b)?;
        return Ok(V::Array(Rc::new(RefCell::new(arr))));
    }
    // protocol 2's bytes: _codecs.encode(text, "latin1"), and bytes() for empty ones
    if m == "_codecs" && n == "encode" {
        let Some(V::Str(t)) = a.first() else { return bad("_codecs.encode") };
        return Ok(V::Bytes(Rc::new(t.chars().map(|c| c as u32 as u8).collect())));
    }
    if (m == "builtins" || m == "__builtin__") && n == "bytes" && a.is_empty() {
        return Ok(V::Bytes(Rc::new(vec![])));
    }
    if m == "collections" && n == "OrderedDict" || m == "builtins" && n == "dict" {
        let d = V::dict();
        if let Some(V::List(l)) = a.first() {
            for p in l.borrow().iter() {
                let V::Tuple(kv) = p else { return bad("OrderedDict items") };
                set_items(&d, kv.to_vec())?;
            }
        }
        return Ok(d);
    }
    if m == "collections" && n == "Counter" {
        return Ok(match a.into_iter().next() {
            Some(V::Dict(d)) => V::Dict(Rc::new(RefCell::new(d.borrow().clone()))),
            _ => V::dict(),
        });
    }
    if m == "copyreg" && n == "_reconstructor" {
        let Some(cls) = a.first().cloned() else { return bad("copyreg._reconstructor") };
        return new_obj(cls, V::Tuple(Rc::new(vec![])));
    }
    Ok(V::Obj(Rc::new(RefCell::new(Obj { module: m.into(), name: n.into(), args, state: V::None, items: vec![] }))))
}

/// obj.__setstate__(state), or its __dict__ updated (BUILD).
fn build(obj: &V, st: V) -> Res<()> {
    match obj {
        V::Dtype(d) => d.borrow_mut().set_state(&st),
        V::Array(a) => {
            // ndarray.__setstate__((version, shape, dtype, is_fortran, data))
            let V::Tuple(t) = &st else { return bad("ndarray state") };
            let t: &[V] = if t.len() == 5 { &t[1..] } else { &t[..] };
            let (Some(V::Tuple(sh)), Some(V::Dtype(d)), Some(f), Some(data)) = (t.first(), t.get(1), t.get(2), t.get(3)) else {
                return bad("ndarray state");
            };
            let shape: Vec<usize> = sh.iter().map(|x| match x { V::Int(n) if *n >= 0 => Ok(*n as usize), _ => bad("shape") }).collect::<Res<_>>()?;
            let d = d.borrow().clone();
            let fortran = f.truthy()?;
            let arr = match data {
                V::List(l) if d.kind == 'O' => {
                    let mut items = l.borrow().clone();
                    if fortran && shape.len() > 1 {
                        items = c_order(&items, &shape);
                    }
                    Array { dtype: d, shape, items }
                }
                V::Bytes(b) => Array::from_bytes(d, shape, fortran, b)?,
                V::Str(s) => Array::from_bytes(d, shape, fortran, &s.chars().map(|c| c as u32 as u8).collect::<Vec<_>>())?,
                _ => return bad("ndarray data"),
            };
            *a.borrow_mut() = arr;
            Ok(())
        }
        V::Obj(o) => {
            let mut o = o.borrow_mut();
            // (state, slotstate): both go into the instance's attributes
            let (state, slots) = match st {
                V::Tuple(t) if t.len() == 2 => (t[0].clone(), t[1].clone()),
                s => (s, V::None),
            };
            let merged = match (&o.state, &state) {
                (V::Dict(old), V::Dict(new)) => {
                    let m = V::Dict(Rc::new(RefCell::new(old.borrow().clone())));
                    set_items(&m, new.borrow().iter().flat_map(|(k, v)| [k.clone(), v.clone()]).collect())?;
                    m
                }
                (V::None, _) => state,
                _ => state,
            };
            o.state = merged;
            if let V::Dict(s) = slots
                && !s.borrow().is_empty()
            {
                if !matches!(o.state, V::Dict(_)) {
                    o.state = V::dict();
                }
                set_items(&o.state, s.borrow().iter().flat_map(|(k, v)| [k.clone(), v.clone()]).collect())?;
            }
            Ok(())
        }
        V::Dict(d) => {
            if let V::Dict(new) = st {
                let items: Vec<V> = new.borrow().iter().flat_map(|(k, v)| [k.clone(), v.clone()]).collect();
                set_items(&V::Dict(d.clone()), items)?;
            }
            Ok(())
        }
        _ => bad(format!("BUILD on a {}", obj.class_name())),
    }
}

// ---- ml._enc and ml.spec -----------------------------------------------------------------------------------------

const TAGS: [&str; 5] = ["__ndarray__", "__tuple__", "__dict__", "__np__", "__model__"];

fn one(k: &str, v: Json) -> Json {
    Json::Object(vec![(k.into(), v)])
}

fn plain_item(v: &V) -> Res<Json> {
    Ok(match v {
        V::Int(i) => Json::Int(*i),
        V::Float(f) => Json::Float(*f),
        V::Bool(b) => Json::Bool(*b),
        V::Str(s) => Json::Str(s.clone()),
        _ => return unsup(v.class_name()),
    })
}

/// A dict key Python takes as a `str` (np.str_ is one).
fn str_key(k: &V) -> Option<&str> {
    match k {
        V::Str(s) => Some(s),
        V::Scalar(s) if s.0.kind == 'U' => match &s.1 {
            V::Str(x) => Some(x),
            _ => None,
        },
        _ => None,
    }
}

/// ml._enc(o).
pub fn enc(o: &V) -> Res<Json> {
    Ok(match o {
        V::Scalar(s) => {
            if !"biufU".contains(s.0.kind) {
                return unsup(format!("a numpy {}", s.0.str()));
            }
            Json::Object(vec![("__np__".into(), Json::Str(s.0.str())), ("value".into(), plain_item(&s.1)?)])
        }
        V::None => Json::Null,
        V::Bool(b) => Json::Bool(*b),
        V::Int(i) => Json::Int(*i),
        V::Float(f) => Json::Float(*f),
        V::Str(s) => Json::Str(s.clone()),
        V::Array(a) => {
            let a = a.borrow();
            let k = a.dtype.kind;
            if !"biufUSO".contains(k) {
                return unsup(format!("an array of {}", a.dtype.str()));
            }
            if k == 'S' {
                return unsup("an array of bytes");
            }
            let data = if k == 'O' { a.items.iter().map(enc).collect::<Res<_>>()? } else { a.items.iter().map(plain_item).collect::<Res<_>>()? };
            one("__ndarray__", Json::Object(vec![
                ("dtype".into(), Json::Str(if k == 'O' { "object".into() } else { a.dtype.str() })),
                ("shape".into(), Json::List(a.shape.iter().map(|&n| Json::Int(n as i64)).collect())),
                ("data".into(), Json::List(data)),
            ]))
        }
        V::Tuple(t) => one("__tuple__", Json::List(t.iter().map(enc).collect::<Res<_>>()?)),
        V::List(l) => Json::List(l.borrow().iter().map(enc).collect::<Res<_>>()?),
        V::Dict(d) => {
            let d = d.borrow();
            if d.iter().all(|(k, _)| str_key(k).is_some_and(|s| !TAGS.contains(&s))) {
                Json::Object(d.iter().map(|(k, v)| Ok((str_key(k).unwrap().to_string(), enc(v)?))).collect::<Res<_>>()?)
            } else {
                one("__dict__", Json::List(d.iter().map(|(k, v)| Ok(Json::List(vec![enc(k)?, enc(v)?]))).collect::<Res<_>>()?))
            }
        }
        V::Obj(_) if is_estimator(o) => one("__model__", spec(o)?),
        V::BigInt => return unsup("an integer past i64"),
        _ => return unsup(o.class_name()),
    })
}

/// hasattr(o, "fit") and hasattr(o, "get_params"): sklearn's estimators and the app's BlockWeights.
fn is_estimator(o: &V) -> bool {
    let V::Obj(ob) = o else { return false };
    let ob = ob.borrow();
    ob.module.starts_with("sklearn.") && !ob.module.starts_with("sklearn._loss") && ob.name != "TreePredictor"
        || ob.module.starts_with("dj_track_analyzer.") && ob.name == "BlockWeights"
}

fn need(est: &V, k: &str) -> Res<V> {
    est.attr(k).ok_or_else(|| Error::Invalid(format!("'{}' object has no attribute '{k}'", est.class_name())))
}

/// The value of a numeric Python object as np.asarray(a, dtype=float64) takes it.
fn num(v: &V) -> Res<f64> {
    Ok(match v {
        V::Int(i) => *i as f64,
        V::Float(f) => *f,
        V::Bool(b) => *b as i64 as f64,
        V::Scalar(s) => num(&s.1)?,
        _ => return bad(format!("float() of a {}", v.class_name())),
    })
}

/// (shape, flat elements) of an array-like.
fn flat(v: &V) -> Res<(Vec<usize>, Vec<V>)> {
    Ok(match v {
        V::Array(a) => {
            let a = a.borrow();
            (a.shape.clone(), a.items.clone())
        }
        V::List(_) | V::Tuple(_) => {
            let items: Vec<V> = match v {
                V::List(l) => l.borrow().clone(),
                V::Tuple(t) => t.to_vec(),
                _ => unreachable!(),
            };
            let mut shape = vec![items.len()];
            let mut out = vec![];
            let mut inner: Option<Vec<usize>> = None;
            for x in &items {
                let (s, f) = match x {
                    V::List(_) | V::Tuple(_) | V::Array(_) => flat(x)?,
                    _ => (vec![], vec![x.clone()]),
                };
                if inner.as_ref().is_some_and(|i| *i != s) {
                    return bad("a ragged array");
                }
                inner = Some(s);
                out.extend(f);
            }
            shape.extend(inner.unwrap_or_default());
            (shape, out)
        }
        _ => (vec![], vec![v.clone()]),
    })
}

fn nest(shape: &[usize], items: &mut dyn Iterator<Item = Json>) -> Json {
    match shape.split_first() {
        None => items.next().unwrap_or(Json::Null),
        Some((&n, rest)) => Json::List((0..n).map(|_| nest(rest, items)).collect()),
    }
}

/// ml._f(a): np.asarray(a, dtype=np.float64).tolist().
fn f(a: &V) -> Res<Json> {
    let (shape, items) = flat(a)?;
    let vals: Vec<Json> = items.iter().map(|x| num(x).map(Json::Float)).collect::<Res<_>>()?;
    Ok(nest(&shape, &mut vals.into_iter()))
}

fn ndim(a: &V) -> Res<usize> {
    Ok(flat(a)?.0.len())
}

fn py_str(v: &V) -> Option<&str> {
    match v {
        V::Str(s) => Some(s),
        _ => None,
    }
}

fn int_list(a: &V) -> Res<Json> {
    Ok(Json::List(flat(a)?.1.iter().map(|x| match x {
        V::Int(i) => Ok(Json::Int(*i)),
        V::Bool(b) => Ok(Json::Int(*b as i64)),
        _ => bad("an integer field"),
    }).collect::<Res<_>>()?))
}

fn len_of(v: &V) -> Res<usize> {
    let (s, _) = flat(v)?;
    s.first().copied().ok_or(Error::Invalid("len() of an unsized object".into()))
}

/// ml.spec(est).
pub fn spec(est: &V) -> Res<Json> {
    let name = est.class_name();
    let s = |k: &str, v: Json| (k.to_string(), v);
    let ty = |t: &str| s("type", Json::Str(t.into()));
    Ok(Json::Object(match name.as_str() {
        "Pipeline" => {
            let steps = match need(est, "steps")? {
                V::List(l) => l.borrow().clone(),
                V::Tuple(t) => t.to_vec(),
                _ => return bad("Pipeline.steps"),
            };
            let mut kept = vec![];
            for st in steps {
                let V::Tuple(t) = st else { return bad("a pipeline step") };
                let e = t.get(1).cloned().ok_or(Error::Invalid("a pipeline step".into()))?;
                if matches!(e, V::None) || py_str(&e) == Some("passthrough") {
                    continue;
                }
                kept.push(e);
            }
            if let Some((_, init)) = kept.split_last() {
                for st in init {
                    let n = st.class_name();
                    if !["StandardScaler", "BlockWeights", "PCA"].contains(&n.as_str()) {
                        return unsup(format!("pipeline step {n}"));
                    }
                }
            }
            vec![ty("pipeline"), s("steps", Json::List(kept.iter().map(spec).collect::<Res<_>>()?))]
        }
        "StandardScaler" => {
            let (wm, ws) = (need(est, "with_mean")?.truthy()?, need(est, "with_std")?.truthy()?);
            if !(wm || ws) {
                return unsup("a StandardScaler that does nothing");
            }
            vec![ty("standard_scaler"),
                 s("mean", if wm { f(&need(est, "mean_")?)? } else { Json::Null }),
                 s("scale", if ws { f(&need(est, "scale_")?)? } else { Json::Null })]
        }
        "BlockWeights" => vec![ty("block_weights"), s("weights", f(&need(est, "weights")?)?)],
        "PCA" => {
            if need(est, "whiten")?.truthy()? {
                return unsup("PCA with whiten");
            }
            vec![ty("pca"), s("mean", f(&need(est, "mean_")?)?), s("components", f(&need(est, "components_")?)?)]
        }
        "Ridge" | "RidgeCV" | "LinearRegression" => {
            let coef = need(est, "coef_")?;
            if ndim(&coef)? != 1 {
                return unsup(format!("{name} with several targets"));
            }
            vec![ty("linear"), s("coef", f(&coef)?), s("intercept", Json::Float(scalar_f(&need(est, "intercept_")?)?))]
        }
        "LogisticRegression" | "LogisticRegressionCV" => {
            let mc = est.attr("multi_class").unwrap_or(V::Str("deprecated".into()));
            if !["auto", "deprecated", "multinomial"].iter().any(|m| py_str(&mc) == Some(m)) {
                return unsup(format!("{name} with multi_class={mc:?}"));
            }
            let classes = need(est, "classes_")?;
            vec![ty("logistic"), s("coef", f(&need(est, "coef_")?)?), s("intercept", f(&need(est, "intercept_")?)?),
                 s("n_classes", Json::Int(len_of(&classes)? as i64)), s("classes", enc(&classes)?)]
        }
        "KNeighborsRegressor" => {
            let w = need(est, "weights")?;
            let y = need(est, "_y")?;
            if py_str(&need(est, "effective_metric_")?) != Some("euclidean") || !matches!(py_str(&w), Some("uniform" | "distance")) || ndim(&y)? != 1 {
                return unsup("KNeighborsRegressor with another metric or weights");
            }
            let k = match need(est, "n_neighbors")? {
                V::Int(i) => i,
                V::Scalar(sc) => match sc.1 { V::Int(i) => i, _ => return bad("n_neighbors") },
                _ => return bad("n_neighbors"),
            };
            vec![ty("knn"), s("fit_x", f(&need(est, "_fit_X")?)?), s("y", f(&y)?), s("n_neighbors", Json::Int(k)), s("weights", Json::Str(py_str(&w).unwrap().into()))]
        }
        "IsotonicRegression" => {
            let oob = need(est, "out_of_bounds")?;
            let x = need(est, "X_thresholds_")?;
            if !matches!(py_str(&oob), Some("clip" | "nan")) || len_of(&x)? < 2 {
                return unsup("IsotonicRegression with out_of_bounds other than clip or nan");
            }
            vec![ty("isotonic"), s("x", f(&x)?), s("y", f(&need(est, "y_thresholds_")?)?),
                 s("x_min", Json::Float(scalar_f(&need(est, "X_min_")?)?)), s("x_max", Json::Float(scalar_f(&need(est, "X_max_")?)?)),
                 s("out_of_bounds", Json::Str(py_str(&oob).unwrap().into()))]
        }
        "HistGradientBoostingClassifier" => {
            if !matches!(need(est, "_preprocessor")?, V::None) || !matches!(need(est, "is_categorical_")?, V::None) {
                return unsup("HistGradientBoostingClassifier with categorical features");
            }
            let iters = match need(est, "_predictors")? {
                V::List(l) => l.borrow().clone(),
                _ => return bad("_predictors"),
            };
            let mut trees = vec![];
            for it in iters {
                let V::List(row) = it else { return bad("_predictors") };
                let mut out = vec![];
                for p in row.borrow().iter() {
                    let V::Array(nodes) = need(p, "nodes")? else { return bad("nodes") };
                    out.push(hgb_nodes(&nodes.borrow())?);
                }
                trees.push(Json::List(out));
            }
            let classes = need(est, "classes_")?;
            let nf = match need(est, "_n_features")? {
                V::Int(i) => i,
                V::Scalar(sc) => match sc.1 { V::Int(i) => i, _ => return bad("_n_features") },
                _ => return bad("_n_features"),
            };
            let base = f(&need(est, "_baseline_prediction")?)?;
            vec![ty("hgb"), s("n_classes", Json::Int(len_of(&classes)? as i64)), s("n_features", Json::Int(nf)),
                 s("baseline", Json::List(ravel(base))), s("trees", Json::List(trees)), s("classes", enc(&classes)?)]
        }
        _ => {
            let module = match est {
                V::Obj(o) => o.borrow().module.clone(),
                _ => String::new(),
            };
            return unsup(format!("{module}.{name}"));
        }
    }))
}

fn ravel(j: Json) -> Vec<Json> {
    match j {
        Json::List(l) => l.into_iter().flat_map(ravel).collect(),
        x => vec![x],
    }
}

/// float(x) of a number, a numpy scalar or a one-element array.
fn scalar_f(v: &V) -> Res<f64> {
    match v {
        V::Array(_) | V::List(_) => {
            let (_, items) = flat(v)?;
            if items.len() != 1 {
                return bad("only one-element arrays convert to float");
            }
            num(&items[0])
        }
        _ => num(v),
    }
}

/// One TreePredictor's nodes as ml.spec writes them.
fn hgb_nodes(a: &Array) -> Res<Json> {
    let col = |k: &str| -> Res<Vec<V>> {
        a.items.iter().map(|r| match r {
            V::Record(rec) => rec.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).ok_or(Error::Invalid(format!("no field {k}"))),
            _ => bad("nodes that aren't records"),
        }).collect()
    };
    let ints = |k: &str| -> Res<Json> { int_list(&V::List(Rc::new(RefCell::new(col(k)?)))) };
    let bools = |k: &str| -> Res<Json> { Ok(Json::List(col(k)?.iter().map(|v| Ok(Json::Bool(num(v)? != 0.0))).collect::<Res<_>>()?)) };
    let floats = |k: &str, plus0: bool| -> Res<Json> {
        Ok(Json::List(col(k)?.iter().map(|v| Ok(Json::Float(if plus0 { num(v)? + 0.0 } else { num(v)? }))).collect::<Res<_>>()?))
    };
    if col("is_categorical")?.iter().any(|v| num(v).is_ok_and(|x| x != 0.0)) {
        return unsup("a categorical split");
    }
    Ok(Json::Object(vec![
        ("feature".into(), ints("feature_idx")?),
        ("threshold".into(), floats("num_threshold", true)?),
        ("missing_left".into(), bools("missing_go_to_left")?),
        ("left".into(), ints("left")?),
        ("right".into(), ints("right")?),
        ("leaf".into(), bools("is_leaf")?),
        ("value".into(), floats("value", false)?),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_floats() {
        assert_eq!(f16(0x3c00), 1.0);
        assert_eq!(f16(0xc000), -2.0);
        assert_eq!(f16(0x0001), 2f64.powi(-24));
        assert!(f16(0x7e00).is_nan());
    }

    #[test]
    fn fortran_order() {
        let f: Vec<V> = [1, 4, 2, 5, 3, 6].iter().map(|&i| V::Int(i)).collect();
        let c: Vec<i64> = c_order(&f, &[2, 3]).iter().map(|v| match v { V::Int(i) => *i, _ => 0 }).collect();
        assert_eq!(c, vec![1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn dtype_str() {
        assert_eq!(Dtype::new("f8").unwrap().str(), "<f8");
        assert_eq!(Dtype::new("u1").unwrap().str(), "|u1");
        assert_eq!(Dtype::new("b1").unwrap().str(), "|b1");
        assert_eq!(Dtype::new("U5").unwrap().str(), "<U5");
    }
}
