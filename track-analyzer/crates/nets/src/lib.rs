//! The model graphs on the TensorFlow 2.15 C library (docs/RUST.md stage 2): a frozen graph (`.pb`) imported with no
//! name prefix into a session with default options, as `analysis._session` does on Python TensorFlow. Probes A and B
//! showed that this gives the same bits as Python TF 2.15 on the same machine. The C API is called directly (27
//! functions, no crate): it is all the analyzer needs. The library isn't linked (docs/RUST.md stage 15-5a): `load`
//! opens it at run time (dlopen, LoadLibrary), so a binary starts and does all but the analysis without it.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

#[repr(C)]
struct Opaque([u8; 0]);
type TfStatus = Opaque;
type TfGraph = Opaque;
type TfImportOptions = Opaque;
type TfSessionOptions = Opaque;
type TfSession = Opaque;
type TfOperation = Opaque;
type TfTensor = Opaque;

#[repr(C)]
struct TfBuffer {
    data: *const c_void,
    length: usize,
    dealloc: Option<extern "C" fn(*mut c_void, usize)>,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TfOutput {
    oper: *mut TfOperation,
    index: c_int,
}

const TF_FLOAT: c_int = 1;

// The 27 functions of the C API the analyzer calls, looked up by name in the library `load` opens.
macro_rules! api {
    ($($name:ident: fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct Api { $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* }

        impl Api {
            fn resolve(lib: &libloading::Library) -> Result<Api, String> {
                // SAFETY: each symbol is the C API function of that name, with the signature of tensorflow/c/c_api.h
                unsafe {
                    Ok(Api { $($name: *lib.get(concat!(stringify!($name), "\0").as_bytes())
                        .map_err(|e| format!("no {}: {e}", stringify!($name)))?,)* })
                }
            }
        }
    };
}

api! {
    TF_Version: fn() -> *const c_char;
    TF_NewStatus: fn() -> *mut TfStatus;
    TF_DeleteStatus: fn(*mut TfStatus);
    TF_GetCode: fn(*const TfStatus) -> c_int;
    TF_Message: fn(*const TfStatus) -> *const c_char;
    TF_NewBufferFromString: fn(*const c_void, usize) -> *mut TfBuffer;
    TF_DeleteBuffer: fn(*mut TfBuffer);
    TF_NewGraph: fn() -> *mut TfGraph;
    TF_DeleteGraph: fn(*mut TfGraph);
    TF_NewImportGraphDefOptions: fn() -> *mut TfImportOptions;
    TF_DeleteImportGraphDefOptions: fn(*mut TfImportOptions);
    TF_GraphImportGraphDef: fn(*mut TfGraph, *const TfBuffer, *const TfImportOptions, *mut TfStatus);
    TF_GraphOperationByName: fn(*mut TfGraph, *const c_char) -> *mut TfOperation;
    TF_OperationNumOutputs: fn(*mut TfOperation) -> c_int;
    TF_NewSessionOptions: fn() -> *mut TfSessionOptions;
    TF_DeleteSessionOptions: fn(*mut TfSessionOptions);
    TF_NewSession: fn(*mut TfGraph, *const TfSessionOptions, *mut TfStatus) -> *mut TfSession;
    TF_CloseSession: fn(*mut TfSession, *mut TfStatus);
    TF_DeleteSession: fn(*mut TfSession, *mut TfStatus);
    TF_SessionRun: fn(*mut TfSession, *const TfBuffer, *const TfOutput, *const *mut TfTensor, c_int,
                      *const TfOutput, *mut *mut TfTensor, c_int, *const *const TfOperation, c_int, *mut TfBuffer,
                      *mut TfStatus);
    TF_AllocateTensor: fn(c_int, *const i64, c_int, usize) -> *mut TfTensor;
    TF_DeleteTensor: fn(*mut TfTensor);
    TF_TensorType: fn(*const TfTensor) -> c_int;
    TF_NumDims: fn(*const TfTensor) -> c_int;
    TF_Dim: fn(*const TfTensor, c_int) -> i64;
    TF_TensorByteSize: fn(*const TfTensor) -> usize;
    TF_TensorData: fn(*const TfTensor) -> *mut c_void;
}

/// The library file that exports the C API, as the pinned wheels ship it: tensorflow-macos's and tensorflow's
/// libtensorflow_cc, tensorflow-intel's extension module (which imports python311.dll).
pub const LIBRARY: &str = if cfg!(target_os = "macos") {
    "libtensorflow_cc.2.dylib"
} else if cfg!(windows) {
    "_pywrap_tensorflow_internal.pyd"
} else {
    "libtensorflow_cc.so.2"
};

/// Where a tensorflow wheel installed in the virtual environment `venv` keeps LIBRARY, if it is there.
pub fn venv_library(venv: &Path) -> Option<PathBuf> {
    if cfg!(windows) {
        return Some(venv.join("Lib/site-packages/tensorflow/python").join(LIBRARY)).filter(|p| p.is_file());
    }
    let mut libs: Vec<PathBuf> = std::fs::read_dir(venv.join("lib")).ok()?.flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("python"))
        .map(|e| e.path().join("site-packages/tensorflow").join(LIBRARY))
        .filter(|p| p.is_file()).collect();
    libs.sort();
    libs.pop()
}

struct Loaded {
    api: Api,
    path: PathBuf,
    _lib: libloading::Library,
}

static LOADED: OnceLock<Loaded> = OnceLock::new();
static LOADING: Mutex<()> = Mutex::new(());

/// Opens the library at `path` (LIBRARY, with libtensorflow_framework beside it) for the rest of the process: it is
/// never closed. Once one is loaded, later calls change nothing.
pub fn load(path: &Path) -> Result<(), Error> {
    let _one = LOADING.lock().unwrap_or_else(|e| e.into_inner());
    if LOADED.get().is_some() {
        return Ok(());
    }
    let fail = |e: String| Error::NotLoaded(format!("TensorFlow's library {}: {e}", path.display()));
    if !path.is_file() {
        return Err(fail("no such file".into()));
    }
    let lib = open(path).map_err(|e| fail(e.to_string()))?;
    let api = Api::resolve(&lib).map_err(fail)?;
    let _ = LOADED.set(Loaded { api, path: path.to_path_buf(), _lib: lib });
    Ok(())
}

// SAFETY (both): loading runs the library's initialisers; the file is a TensorFlow build named by the caller
#[cfg(unix)]
fn open(path: &Path) -> Result<libloading::Library, libloading::Error> {
    // RTLD_GLOBAL, as a linked library is loaded: Python TensorFlow imported after it (the py module's tests) binds
    // its weak symbols to this copy, which macOS doesn't do with an RTLD_LOCAL one
    use libloading::os::unix::{Library, RTLD_GLOBAL, RTLD_LAZY};
    unsafe { Library::open(Some(path), RTLD_LAZY | RTLD_GLOBAL) }.map(Into::into)
}

#[cfg(windows)]
fn open(path: &Path) -> Result<libloading::Library, libloading::Error> {
    // its own folder first for the DLLs it imports, then the usual places. A DLL already loaded under the same name is
    // used whatever folder it came from, so the ones it needs that aren't in either are loaded first by full path
    // (stage 15-5d), and kept for the process:
    // - the VC++ 2015-2022 runtime Google's tensorflow.dll imports, shipped beside the binary (bin/windows-x86_64/),
    //   for computers without Microsoft's redistributable installed;
    // - python311.dll for tensorflow-intel's .pyd in a virtual environment (a checkout's .venv): the folder its
    //   pyvenv.cfg names as `home`.
    use libloading::os::windows::{Library, LOAD_WITH_ALTERED_SEARCH_PATH};
    let mut first: Vec<PathBuf> = vec![];
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        first.extend(VC_RUNTIME.iter().map(|n| dir.join(n)));
    }
    if path.file_name().is_some_and(|n| n == "_pywrap_tensorflow_internal.pyd") {
        first.extend(venv_python_dll(path));
    }
    for p in first {
        let name = p.file_name().unwrap_or_default();
        if unsafe { Library::open_already_loaded(name) }.is_err() && p.is_file() {
            if let Ok(l) = unsafe { Library::load_with_flags(&p, LOAD_WITH_ALTERED_SEARCH_PATH) } {
                std::mem::forget(l);
            }
        }
    }
    unsafe { Library::load_with_flags(path, LOAD_WITH_ALTERED_SEARCH_PATH) }.map(Into::into)
}

/// The VC++ 2015-2022 runtime's DLLs that Google's Windows tensorflow.dll imports (read from its PE imports).
pub const VC_RUNTIME: [&str; 3] = ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"];

/// python311.dll in the folder the virtual environment's pyvenv.cfg names as `home`, for a .pyd at
/// `<venv>/Lib/site-packages/tensorflow/python/`.
pub fn venv_python_dll(pyd: &Path) -> Option<PathBuf> {
    let venv = pyd.ancestors().nth(5)?;
    let cfg = std::fs::read_to_string(venv.join("pyvenv.cfg")).ok()?;
    let home = cfg.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == "home").then(|| v.trim().to_string())
    })?;
    Some(Path::new(&home).join("python311.dll"))
}

/// The library `load` opened, if one is.
pub fn loaded() -> Option<&'static Path> {
    LOADED.get().map(|l| l.path.as_path())
}

fn api() -> Result<&'static Api, Error> {
    LOADED.get().map(|l| &l.api).ok_or_else(|| Error::NotLoaded("TensorFlow's library isn't loaded".into()))
}

#[derive(Debug)]
pub enum Error {
    /// the .pb file isn't there
    NotFound(String),
    /// the TensorFlow library isn't loaded: none given, not there, or not one with the C API
    NotLoaded(String),
    /// anything else: an unreadable graph, a name the graph doesn't have, a wrong input
    Other(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotFound(s) | Error::NotLoaded(s) | Error::Other(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for Error {}

/// The loaded TensorFlow C library's version ("2.15.0").
pub fn version() -> Result<String, Error> {
    Ok(unsafe { CStr::from_ptr((api()?.TF_Version)()) }.to_string_lossy().into_owned())
}

struct Status(&'static Api, *mut TfStatus);

impl Status {
    fn new(tf: &'static Api) -> Status {
        Status(tf, unsafe { (tf.TF_NewStatus)() })
    }

    fn check(&self, what: &str) -> Result<(), Error> {
        unsafe {
            if (self.0.TF_GetCode)(self.1) == 0 {
                return Ok(());
            }
            Err(Error::Other(format!("{what}: {}", CStr::from_ptr((self.0.TF_Message)(self.1)).to_string_lossy())))
        }
    }
}

impl Drop for Status {
    fn drop(&mut self) {
        unsafe { (self.0.TF_DeleteStatus)(self.1) }
    }
}

/// An output of the session run.
#[derive(Debug, Clone, PartialEq)]
pub struct Tensor {
    pub shape: Vec<i64>,
    pub data: Vec<f32>,
}

/// A frozen graph and its session.
pub struct Session {
    tf: &'static Api,
    graph: *mut TfGraph,
    sess: *mut TfSession,
}

// The graph is not changed after the import, and TF_SessionRun may be called from several threads at once.
unsafe impl Send for Session {}
unsafe impl Sync for Session {}

impl Session {
    /// The graph in a frozen `.pb` file.
    pub fn load(pb: &Path) -> Result<Session, Error> {
        let bytes = std::fs::read(pb).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Error::NotFound(format!("{}: no such file", pb.display())),
            _ => Error::Other(format!("{}: {e}", pb.display())),
        })?;
        Session::from_graph_def(&bytes).map_err(|e| Error::Other(format!("{}: {e}", pb.display())))
    }

    /// A serialized GraphDef, imported with no name prefix, in a session with default options.
    pub fn from_graph_def(bytes: &[u8]) -> Result<Session, Error> {
        let tf = api()?;
        unsafe {
            let s = Status::new(tf);
            let graph = (tf.TF_NewGraph)();
            let buf = (tf.TF_NewBufferFromString)(bytes.as_ptr().cast(), bytes.len());
            let opts = (tf.TF_NewImportGraphDefOptions)();
            (tf.TF_GraphImportGraphDef)(graph, buf, opts, s.1);
            (tf.TF_DeleteImportGraphDefOptions)(opts);
            (tf.TF_DeleteBuffer)(buf);
            if let Err(e) = s.check("not a graph TensorFlow can import") {
                (tf.TF_DeleteGraph)(graph);
                return Err(e);
            }
            let opts = (tf.TF_NewSessionOptions)();
            let sess = (tf.TF_NewSession)(graph, opts, s.1);
            (tf.TF_DeleteSessionOptions)(opts);
            if let Err(e) = s.check("session") {
                (tf.TF_DeleteGraph)(graph);
                return Err(e);
            }
            Ok(Session { tf, graph, sess })
        }
    }

    /// "name" or "name:index", as `analysis._tensor` reads it (index 0 when there is none).
    fn endpoint(&self, name: &str) -> Result<TfOutput, Error> {
        let tf = self.tf;
        let (op, index) = match name.rsplit_once(':') {
            Some((op, i)) => (op, i.parse::<c_int>().map_err(|_| Error::Other(format!("bad tensor name {name:?}")))?),
            None => (name, 0),
        };
        let c = CString::new(op).map_err(|_| Error::Other(format!("bad tensor name {name:?}")))?;
        let oper = unsafe { (tf.TF_GraphOperationByName)(self.graph, c.as_ptr()) };
        if oper.is_null() {
            return Err(Error::Other(format!("the graph has no operation {op:?}")));
        }
        if index < 0 || index >= unsafe { (tf.TF_OperationNumOutputs)(oper) } {
            return Err(Error::Other(format!("operation {op:?} has no output {index}")));
        }
        Ok(TfOutput { oper, index })
    }

    /// One session run: each feed is (tensor name, shape, float32 values), and each output a float32 tensor.
    pub fn run(&self, feeds: &[(&str, &[i64], &[f32])], outputs: &[&str]) -> Result<Vec<Tensor>, Error> {
        let ins = feeds.iter().map(|f| self.endpoint(f.0)).collect::<Result<Vec<_>, _>>()?;
        let outs = outputs.iter().map(|o| self.endpoint(o)).collect::<Result<Vec<_>, _>>()?;
        for (name, shape, data) in feeds {
            let n = shape.iter().try_fold(1i64, |a, &d| if d < 0 { None } else { a.checked_mul(d) });
            if n != Some(data.len() as i64) {
                return Err(Error::Other(format!("feed {name}: shape {shape:?} doesn't hold {} values", data.len())));
            }
        }
        let tf = self.tf;
        unsafe {
            let tensors: Vec<*mut TfTensor> = feeds.iter().map(|(_, shape, data)| {
                let t = (tf.TF_AllocateTensor)(TF_FLOAT, shape.as_ptr(), shape.len() as c_int, data.len() * 4);
                std::ptr::copy_nonoverlapping(data.as_ptr(), (tf.TF_TensorData)(t).cast::<f32>(), data.len());
                t
            }).collect();
            let mut vals = vec![std::ptr::null_mut::<TfTensor>(); outs.len()];
            let s = Status::new(tf);
            (tf.TF_SessionRun)(self.sess, std::ptr::null(), ins.as_ptr(), tensors.as_ptr(), ins.len() as c_int,
                          outs.as_ptr(), vals.as_mut_ptr(), outs.len() as c_int, std::ptr::null(), 0,
                          std::ptr::null_mut(), s.1);
            for t in tensors {
                (tf.TF_DeleteTensor)(t);
            }
            let ran = s.check("run");
            let mut got = Vec::with_capacity(vals.len());
            for (&v, name) in vals.iter().zip(outputs) {
                if v.is_null() {
                    continue;
                }
                if (tf.TF_TensorType)(v) != TF_FLOAT {
                    let dtype = (tf.TF_TensorType)(v);
                    (tf.TF_DeleteTensor)(v);
                    got.push(Err(Error::Other(format!("output {name} has TensorFlow type {dtype}, not float32"))));
                    continue;
                }
                let shape = (0..(tf.TF_NumDims)(v)).map(|i| (tf.TF_Dim)(v, i)).collect();
                let n = (tf.TF_TensorByteSize)(v) / 4;
                let data = std::slice::from_raw_parts((tf.TF_TensorData)(v).cast::<f32>(), n).to_vec();
                (tf.TF_DeleteTensor)(v);
                got.push(Ok(Tensor { shape, data }));
            }
            ran?;
            got.into_iter().collect()
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let tf = self.tf;
        unsafe {
            let s = Status::new(tf);
            (tf.TF_CloseSession)(self.sess, s.1);
            (tf.TF_DeleteSession)(self.sess, s.1);
            (tf.TF_DeleteGraph)(self.graph);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_dll_from_pyvenv_cfg() {
        let venv = std::env::temp_dir().join(format!("nets-venv-{}", std::process::id()));
        let pyd = venv.join("Lib/site-packages/tensorflow/python/_pywrap_tensorflow_internal.pyd");
        std::fs::create_dir_all(pyd.parent().unwrap()).unwrap();
        assert_eq!(venv_python_dll(&pyd), None);
        std::fs::write(venv.join("pyvenv.cfg"), "home = C:\\Py311 \ninclude-system-site-packages = false\n").unwrap();
        assert_eq!(venv_python_dll(&pyd), Some(Path::new("C:\\Py311").join("python311.dll")));
        std::fs::remove_dir_all(&venv).unwrap();
    }

    // A GraphDef written out by hand (protobuf): x and y float32 placeholders, sq = Square(x), sum = AddV2(x, y).
    fn field(n: u32, bytes: &[u8]) -> Vec<u8> {
        let mut out = vec![(n << 3 | 2) as u8];
        let mut len = bytes.len();
        while len >= 0x80 {
            out.push((len as u8) | 0x80);
            len >>= 7;
        }
        out.push(len as u8);
        out.extend_from_slice(bytes);
        out
    }

    fn node(name: &str, op: &str, inputs: &[&str], type_attr: &str) -> Vec<u8> {
        let mut n = field(1, name.as_bytes());
        n.extend(field(2, op.as_bytes()));
        for i in inputs {
            n.extend(field(3, i.as_bytes()));
        }
        let mut entry = field(1, type_attr.as_bytes());
        entry.extend(field(2, &[6 << 3, 1])); // AttrValue.type = DT_FLOAT
        n.extend(field(5, &entry));
        field(1, &n)
    }

    // the TensorFlow library: TRACK_ANALYZER_TENSORFLOW, else the checkout's .venv
    fn tf() {
        let lib = std::env::var_os("TRACK_ANALYZER_TENSORFLOW").map(PathBuf::from)
            .or_else(|| venv_library(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.venv")))
            .expect("no TensorFlow library: set TRACK_ANALYZER_TENSORFLOW or install the .venv");
        load(&lib).unwrap();
    }

    fn graph() -> Session {
        tf();
        let mut g = node("x", "Placeholder", &[], "dtype");
        g.extend(node("y", "Placeholder", &[], "dtype"));
        g.extend(node("sq", "Square", &["x"], "T"));
        g.extend(node("sum", "AddV2", &["x", "y"], "T"));
        Session::from_graph_def(&g).unwrap()
    }

    #[test]
    fn version_is_2_15() {
        tf();
        assert_eq!(version().unwrap(), "2.15.0");
        assert!(loaded().unwrap().ends_with(LIBRARY));
    }

    #[test]
    fn runs_a_graph() {
        let g = graph();
        let x = [1.0f32, -2.0, 3.5, 0.25, 4.0, 5.0];
        let got = g.run(&[("x", &[2, 3], &x)], &["sq"]).unwrap();
        assert_eq!(got, vec![Tensor { shape: vec![2, 3], data: x.iter().map(|v| v * v).collect() }]);
        let y = [10.0f32, 20.0, 30.0, 40.0, 50.0, 60.0];
        let got = g.run(&[("x:0", &[6], &x), ("y", &[6], &y)], &["sum:0", "sq"]).unwrap();
        assert_eq!(got[0].data, x.iter().zip(&y).map(|(a, b)| a + b).collect::<Vec<_>>());
        assert_eq!(got[1].shape, vec![6]);
    }

    #[test]
    fn errors() {
        let g = graph();
        let x = [1.0f32, 2.0];
        let msg = |r: Result<Vec<Tensor>, Error>| r.unwrap_err().to_string();
        assert!(msg(g.run(&[("nope", &[2], &x)], &["sq"])).contains("no operation \"nope\""));
        assert!(msg(g.run(&[("x", &[2], &x)], &["sq:1"])).contains("no output 1"));
        assert!(msg(g.run(&[("x", &[3], &x)], &["sq"])).contains("doesn't hold 2 values"));
        assert!(msg(g.run(&[("x", &[2], &x)], &["sum"])).starts_with("run: ")); // y not fed
        assert!(Session::from_graph_def(b"not a graph").is_err());
        assert!(matches!(Session::load(Path::new("/no/such/model.pb")), Err(Error::NotFound(_))));
        // once one is loaded, another path changes nothing
        assert!(load(Path::new("/no/such/libtensorflow")).is_ok());
        assert!(loaded().unwrap().ends_with(LIBRARY));
    }
}
