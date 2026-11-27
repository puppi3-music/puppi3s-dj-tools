//! Probe A (docs/RUST.md stage 0), the Rust half: feed every tensor dump.py recorded to the same frozen graphs
//! through the TensorFlow 2.15 C library (raw C API, no crate), and compare the outputs with Python TF's, byte
//! for byte.
//!
//!     tf-c-probe <dump dir> <models dir>

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::time::Instant;

#[repr(C)]
struct Opaque([u8; 0]);
type Status = Opaque;
type Graph = Opaque;
type ImportOptions = Opaque;
type SessionOptions = Opaque;
type Session = Opaque;
type Operation = Opaque;
type Tensor = Opaque;

#[repr(C)]
struct Buffer {
    data: *const c_void,
    length: usize,
    dealloc: Option<extern "C" fn(*mut c_void, usize)>,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Output {
    oper: *mut Operation,
    index: c_int,
}

const TF_FLOAT: c_int = 1;

#[link(name = "tensorflow")]
extern "C" {
    fn TF_Version() -> *const c_char;
    fn TF_NewStatus() -> *mut Status;
    fn TF_GetCode(s: *const Status) -> c_int;
    fn TF_Message(s: *const Status) -> *const c_char;
    fn TF_NewBufferFromString(proto: *const c_void, len: usize) -> *mut Buffer;
    fn TF_DeleteBuffer(b: *mut Buffer);
    fn TF_NewGraph() -> *mut Graph;
    fn TF_NewImportGraphDefOptions() -> *mut ImportOptions;
    fn TF_GraphImportGraphDef(g: *mut Graph, def: *const Buffer, o: *const ImportOptions, s: *mut Status);
    fn TF_GraphOperationByName(g: *mut Graph, name: *const c_char) -> *mut Operation;
    fn TF_NewSessionOptions() -> *mut SessionOptions;
    fn TF_NewSession(g: *mut Graph, o: *const SessionOptions, s: *mut Status) -> *mut Session;
    fn TF_SessionRun(
        sess: *mut Session, run_options: *const Buffer,
        inputs: *const Output, input_values: *const *mut Tensor, ninputs: c_int,
        outputs: *const Output, output_values: *mut *mut Tensor, noutputs: c_int,
        targets: *const *const Operation, ntargets: c_int, run_metadata: *mut Buffer, s: *mut Status,
    );
    fn TF_AllocateTensor(dtype: c_int, dims: *const i64, ndims: c_int, len: usize) -> *mut Tensor;
    fn TF_DeleteTensor(t: *mut Tensor);
    fn TF_TensorType(t: *const Tensor) -> c_int;
    fn TF_NumDims(t: *const Tensor) -> c_int;
    fn TF_Dim(t: *const Tensor, i: c_int) -> i64;
    fn TF_TensorByteSize(t: *const Tensor) -> usize;
    fn TF_TensorData(t: *const Tensor) -> *mut c_void;
}

fn check(s: *mut Status, what: &str) {
    unsafe {
        if TF_GetCode(s) != 0 {
            panic!("{what}: {}", CStr::from_ptr(TF_Message(s)).to_string_lossy());
        }
    }
}

/// A frozen graph and its session, as analysis._session makes them (imported with no name prefix, default options).
struct Model {
    graph: *mut Graph,
    sess: *mut Session,
}

impl Model {
    fn load(pb: &Path) -> Model {
        let bytes = std::fs::read(pb).unwrap_or_else(|e| panic!("{}: {e}", pb.display()));
        unsafe {
            let s = TF_NewStatus();
            let graph = TF_NewGraph();
            let buf = TF_NewBufferFromString(bytes.as_ptr().cast(), bytes.len());
            TF_GraphImportGraphDef(graph, buf, TF_NewImportGraphDefOptions(), s);
            TF_DeleteBuffer(buf);
            check(s, "import");
            let sess = TF_NewSession(graph, TF_NewSessionOptions(), s);
            check(s, "session");
            Model { graph, sess }
        }
    }

    /// "name" or "name:i" as Python's _tensor reads it
    fn output(&self, name: &str) -> Output {
        let (op, index) = match name.rsplit_once(':') {
            Some((op, i)) => (op, i.parse().unwrap()),
            None => (name, 0),
        };
        let c = CString::new(op).unwrap();
        let oper = unsafe { TF_GraphOperationByName(self.graph, c.as_ptr()) };
        assert!(!oper.is_null(), "no operation {op}");
        Output { oper, index }
    }

    /// One session run: (shape, bytes) of each output, and the seconds inside TF_SessionRun.
    fn run(&self, input: &str, shape: &[i64], data: &[u8], outputs: &[&str]) -> (Vec<(Vec<i64>, Vec<u8>)>, f64) {
        unsafe {
            let t = TF_AllocateTensor(TF_FLOAT, shape.as_ptr(), shape.len() as c_int, data.len());
            assert_eq!(TF_TensorByteSize(t), data.len());
            std::ptr::copy_nonoverlapping(data.as_ptr(), TF_TensorData(t).cast::<u8>(), data.len());
            let ins = [self.output(input)];
            let outs: Vec<Output> = outputs.iter().map(|o| self.output(o)).collect();
            let mut vals = vec![std::ptr::null_mut::<Tensor>(); outs.len()];
            let s = TF_NewStatus();
            let start = Instant::now();
            TF_SessionRun(self.sess, std::ptr::null(), ins.as_ptr(), [t].as_ptr(), 1, outs.as_ptr(),
                          vals.as_mut_ptr(), outs.len() as c_int, std::ptr::null(), 0, std::ptr::null_mut(), s);
            let secs = start.elapsed().as_secs_f64();
            check(s, "run");
            TF_DeleteTensor(t);
            let got = vals.iter().map(|&v| {
                assert_eq!(TF_TensorType(v), TF_FLOAT);
                let dims = (0..TF_NumDims(v)).map(|i| TF_Dim(v, i)).collect();
                let n = TF_TensorByteSize(v);
                let bytes = std::slice::from_raw_parts(TF_TensorData(v).cast::<u8>(), n).to_vec();
                TF_DeleteTensor(v);
                (dims, bytes)
            }).collect();
            (got, secs)
        }
    }
}

fn shape(s: &str) -> Vec<i64> {
    if s.is_empty() { vec![] } else { s.split(',').map(|d| d.parse().unwrap()).collect() }
}

fn max_diff(a: &[u8], b: &[u8]) -> f32 {
    let f = |x: &[u8]| x.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect::<Vec<_>>();
    f(a).iter().zip(f(b)).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (dump, models) = (Path::new(&args[1]), Path::new(&args[2]));
    println!("TensorFlow C {}", unsafe { CStr::from_ptr(TF_Version()) }.to_string_lossy());
    let files = [("effnet", "discogs-effnet-bs64-1.pb"), ("styles", "genre_discogs400-discogs-effnet-1.pb"),
                 ("maest", "discogs-maest-30s-pw-519l-2.pb")];
    let mut loaded = HashMap::new();
    for (key, file) in files {
        let t = Instant::now();
        loaded.insert(key, Model::load(&models.join(file)));
        println!("loaded {key} in {:.1} s", t.elapsed().as_secs_f64());
    }
    let mut dirs: Vec<_> = std::fs::read_dir(dump).unwrap().map(|e| e.unwrap().path())
        .filter(|p| p.join("calls.txt").exists()).collect();
    dirs.sort();
    let (mut runs, mut differ) = (0, 0);
    let mut total: HashMap<&str, (f64, f64)> = HashMap::new();
    for (i, d) in dirs.iter().enumerate() {
        let python: HashMap<String, f64> = std::fs::read_to_string(d.join("python_seconds")).unwrap()
            .split_whitespace().map(|kv| { let (k, v) = kv.split_once('=').unwrap(); (k.into(), v.parse().unwrap()) })
            .collect();
        let mut rust: HashMap<&str, f64> = HashMap::new();
        let mut bad = Vec::new();
        let calls = std::fs::read_to_string(d.join("calls.txt")).unwrap();
        for line in calls.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            let key = files.iter().find(|(k, _)| *k == f[0]).unwrap().0;
            let model = &loaded[key];
            let data = std::fs::read(d.join(f[2])).unwrap();
            let names: Vec<&str> = f[4..].chunks(3).map(|o| o[0]).collect();
            let (got, secs) = model.run(f[1], &shape(f[3]), &data, &names);
            *rust.entry(key).or_default() += secs;
            runs += 1;
            let before = bad.len();
            for (o, (dims, bytes)) in f[4..].chunks(3).zip(got) {
                let want = std::fs::read(d.join(o[1])).unwrap();
                if dims != shape(o[2]) || bytes != want {
                    let md = if bytes.len() == want.len() { max_diff(&bytes, &want) } else { f32::NAN };
                    bad.push(format!("{} {} {:?} vs {} max diff {md:e}", key, o[0], dims, o[2]));
                }
            }
            if bad.len() > before {
                differ += 1;
            }
        }
        let track = std::fs::read_to_string(d.join("track")).unwrap();
        let name = Path::new(track.trim()).file_name().unwrap().to_string_lossy().into_owned();
        let times: Vec<String> = files.iter().map(|(k, _)| {
            let (r, p) = (rust.get(k).copied().unwrap_or(0.0), python.get(*k).copied().unwrap_or(0.0));
            let e = total.entry(k).or_default();
            e.0 += r;
            e.1 += p;
            format!("{k} {r:.1}/{p:.1} s")
        }).collect();
        let verdict = if bad.is_empty() { "identical".to_string() } else { format!("{} outputs differ", bad.len()) };
        println!("[{}/{}] {name}: {} runs {verdict}; C/Python {}", i + 1, dirs.len(), calls.lines().count(),
                 times.join(", "));
        for b in bad.iter().take(3) {
            println!("    {b}");
        }
    }
    let times: Vec<String> = files.iter().map(|(k, _)| {
        let (r, p) = total.get(k).copied().unwrap_or_default();
        format!("{k} {:.2}/{:.2} s", r / dirs.len() as f64, p / dirs.len() as f64)
    }).collect();
    println!("{} tracks, {runs} runs: {}; per track C/Python {}", dirs.len(),
             if differ == 0 { "ALL IDENTICAL".to_string() } else { format!("{differ} runs differ") }, times.join(", "));
}
