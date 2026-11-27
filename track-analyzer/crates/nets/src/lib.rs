//! The model graphs on the TensorFlow 2.15 C library (docs/RUST.md stage 2): a frozen graph (`.pb`) imported with no
//! name prefix into a session with default options, as `analysis._session` does on Python TensorFlow. Probes A and B
//! showed that this gives the same bits as Python TF 2.15 on the same machine. The C API is called directly (about 20
//! functions, no crate): it is all the analyzer needs.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;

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

#[link(name = "tensorflow")]
unsafe extern "C" {
    fn TF_Version() -> *const c_char;
    fn TF_NewStatus() -> *mut TfStatus;
    fn TF_DeleteStatus(s: *mut TfStatus);
    fn TF_GetCode(s: *const TfStatus) -> c_int;
    fn TF_Message(s: *const TfStatus) -> *const c_char;
    fn TF_NewBufferFromString(proto: *const c_void, len: usize) -> *mut TfBuffer;
    fn TF_DeleteBuffer(b: *mut TfBuffer);
    fn TF_NewGraph() -> *mut TfGraph;
    fn TF_DeleteGraph(g: *mut TfGraph);
    fn TF_NewImportGraphDefOptions() -> *mut TfImportOptions;
    fn TF_DeleteImportGraphDefOptions(o: *mut TfImportOptions);
    fn TF_GraphImportGraphDef(g: *mut TfGraph, def: *const TfBuffer, o: *const TfImportOptions, s: *mut TfStatus);
    fn TF_GraphOperationByName(g: *mut TfGraph, name: *const c_char) -> *mut TfOperation;
    fn TF_OperationNumOutputs(op: *mut TfOperation) -> c_int;
    fn TF_NewSessionOptions() -> *mut TfSessionOptions;
    fn TF_DeleteSessionOptions(o: *mut TfSessionOptions);
    fn TF_NewSession(g: *mut TfGraph, o: *const TfSessionOptions, s: *mut TfStatus) -> *mut TfSession;
    fn TF_CloseSession(sess: *mut TfSession, s: *mut TfStatus);
    fn TF_DeleteSession(sess: *mut TfSession, s: *mut TfStatus);
    fn TF_SessionRun(
        sess: *mut TfSession, run_options: *const TfBuffer,
        inputs: *const TfOutput, input_values: *const *mut TfTensor, ninputs: c_int,
        outputs: *const TfOutput, output_values: *mut *mut TfTensor, noutputs: c_int,
        targets: *const *const TfOperation, ntargets: c_int, run_metadata: *mut TfBuffer, s: *mut TfStatus,
    );
    fn TF_AllocateTensor(dtype: c_int, dims: *const i64, ndims: c_int, len: usize) -> *mut TfTensor;
    fn TF_DeleteTensor(t: *mut TfTensor);
    fn TF_TensorType(t: *const TfTensor) -> c_int;
    fn TF_NumDims(t: *const TfTensor) -> c_int;
    fn TF_Dim(t: *const TfTensor, i: c_int) -> i64;
    fn TF_TensorByteSize(t: *const TfTensor) -> usize;
    fn TF_TensorData(t: *const TfTensor) -> *mut c_void;
}

#[derive(Debug)]
pub enum Error {
    /// the .pb file isn't there
    NotFound(String),
    /// anything else: an unreadable graph, a name the graph doesn't have, a wrong input
    Other(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotFound(s) | Error::Other(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for Error {}

/// The TensorFlow C library's version ("2.15.0").
pub fn version() -> String {
    unsafe { CStr::from_ptr(TF_Version()) }.to_string_lossy().into_owned()
}

struct Status(*mut TfStatus);

impl Status {
    fn new() -> Status {
        Status(unsafe { TF_NewStatus() })
    }

    fn check(&self, what: &str) -> Result<(), Error> {
        unsafe {
            if TF_GetCode(self.0) == 0 {
                return Ok(());
            }
            Err(Error::Other(format!("{what}: {}", CStr::from_ptr(TF_Message(self.0)).to_string_lossy())))
        }
    }
}

impl Drop for Status {
    fn drop(&mut self) {
        unsafe { TF_DeleteStatus(self.0) }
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
        unsafe {
            let s = Status::new();
            let graph = TF_NewGraph();
            let buf = TF_NewBufferFromString(bytes.as_ptr().cast(), bytes.len());
            let opts = TF_NewImportGraphDefOptions();
            TF_GraphImportGraphDef(graph, buf, opts, s.0);
            TF_DeleteImportGraphDefOptions(opts);
            TF_DeleteBuffer(buf);
            if let Err(e) = s.check("not a graph TensorFlow can import") {
                TF_DeleteGraph(graph);
                return Err(e);
            }
            let opts = TF_NewSessionOptions();
            let sess = TF_NewSession(graph, opts, s.0);
            TF_DeleteSessionOptions(opts);
            if let Err(e) = s.check("session") {
                TF_DeleteGraph(graph);
                return Err(e);
            }
            Ok(Session { graph, sess })
        }
    }

    /// "name" or "name:index", as `analysis._tensor` reads it (index 0 when there is none).
    fn endpoint(&self, name: &str) -> Result<TfOutput, Error> {
        let (op, index) = match name.rsplit_once(':') {
            Some((op, i)) => (op, i.parse::<c_int>().map_err(|_| Error::Other(format!("bad tensor name {name:?}")))?),
            None => (name, 0),
        };
        let c = CString::new(op).map_err(|_| Error::Other(format!("bad tensor name {name:?}")))?;
        let oper = unsafe { TF_GraphOperationByName(self.graph, c.as_ptr()) };
        if oper.is_null() {
            return Err(Error::Other(format!("the graph has no operation {op:?}")));
        }
        if index < 0 || index >= unsafe { TF_OperationNumOutputs(oper) } {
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
        unsafe {
            let tensors: Vec<*mut TfTensor> = feeds.iter().map(|(_, shape, data)| {
                let t = TF_AllocateTensor(TF_FLOAT, shape.as_ptr(), shape.len() as c_int, data.len() * 4);
                std::ptr::copy_nonoverlapping(data.as_ptr(), TF_TensorData(t).cast::<f32>(), data.len());
                t
            }).collect();
            let mut vals = vec![std::ptr::null_mut::<TfTensor>(); outs.len()];
            let s = Status::new();
            TF_SessionRun(self.sess, std::ptr::null(), ins.as_ptr(), tensors.as_ptr(), ins.len() as c_int,
                          outs.as_ptr(), vals.as_mut_ptr(), outs.len() as c_int, std::ptr::null(), 0,
                          std::ptr::null_mut(), s.0);
            for t in tensors {
                TF_DeleteTensor(t);
            }
            let ran = s.check("run");
            let mut got = Vec::with_capacity(vals.len());
            for (&v, name) in vals.iter().zip(outputs) {
                if v.is_null() {
                    continue;
                }
                if TF_TensorType(v) != TF_FLOAT {
                    let dtype = TF_TensorType(v);
                    TF_DeleteTensor(v);
                    got.push(Err(Error::Other(format!("output {name} has TensorFlow type {dtype}, not float32"))));
                    continue;
                }
                let shape = (0..TF_NumDims(v)).map(|i| TF_Dim(v, i)).collect();
                let n = TF_TensorByteSize(v) / 4;
                let data = std::slice::from_raw_parts(TF_TensorData(v).cast::<f32>(), n).to_vec();
                TF_DeleteTensor(v);
                got.push(Ok(Tensor { shape, data }));
            }
            ran?;
            got.into_iter().collect()
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            let s = Status::new();
            TF_CloseSession(self.sess, s.0);
            TF_DeleteSession(self.sess, s.0);
            TF_DeleteGraph(self.graph);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn graph() -> Session {
        let mut g = node("x", "Placeholder", &[], "dtype");
        g.extend(node("y", "Placeholder", &[], "dtype"));
        g.extend(node("sq", "Square", &["x"], "T"));
        g.extend(node("sum", "AddV2", &["x", "y"], "T"));
        Session::from_graph_def(&g).unwrap()
    }

    #[test]
    fn version_is_2_15() {
        assert_eq!(version(), "2.15.0");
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
    }
}
