//! The bindings of crates/tags (docs/RUST.md stage 5): mutagen's reads and writes as collection.py, traktor.py,
//! gridfix.py and analysis.py use them.

use pyo3::exceptions::{PyKeyError, PyOSError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyDict;
use std::path::PathBuf;
use std::sync::Mutex;

fn err(e: tags::Error) -> PyErr {
    match e {
        tags::Error::Io(e) => PyOSError::new_err(e.to_string()),
        // a type mutagen would pick that isn't in AUDIO_EXTS' formats (Ogg FLAC/Speex/Theora, AAC, APEv2, ...)
        tags::Error::Unsupported(k) => PyValueError::new_err(format!("{k} files are not supported")),
        tags::Error::Format(m) => match m.strip_prefix("KeyError: ") {
            Some(k) => PyKeyError::new_err(k.to_string()),
            None => PyValueError::new_err(m),
        },
    }
}

/// A file opened as mutagen.File(path, easy) opens it: `tags_open(path, easy)`, None where no type matches.
#[pyclass(name = "TagFile")]
pub struct TagFile {
    f: Mutex<tags::TagFile>,
    path: PathBuf,
}

#[pymethods]
impl TagFile {
    /// "easy" or "id3" (WAV/AIFF), as collection._open_tags names it.
    #[getter]
    fn mode(&self) -> &'static str {
        self.f.lock().expect("lock").mode()
    }

    /// The audio length (`f.info.length`).
    #[getter]
    fn length(&self) -> f64 {
        self.f.lock().expect("lock").length
    }

    /// The type mutagen.File picked ("MP3", "MP4", "OggVorbis", ...).
    #[getter]
    fn kind(&self) -> &'static str {
        self.f.lock().expect("lock").kind_name()
    }

    /// `(f.get(key) or [None])[0]` of the file opened without easy (ValueError: a key Vorbis comments can't hold).
    fn raw_first(&self, key: &str) -> PyResult<Option<String>> {
        self.f.lock().expect("lock").raw_first(key).map_err(err)
    }

    fn has_tags(&self) -> bool {
        self.f.lock().expect("lock").has_tags()
    }

    fn add_tags(&self) {
        self.f.lock().expect("lock").add_tags()
    }

    /// `not f.tags` (easy=True).
    fn easy_empty(&self) -> PyResult<bool> {
        self.f.lock().expect("lock").easy_empty().map_err(err)
    }

    /// `f.tags.get(key)[0]` of an easy key (None: missing).
    fn easy_first(&self, key: &str) -> Option<String> {
        self.f.lock().expect("lock").easy_first(key)
    }

    /// collection._get_tag.
    fn get(&self, key: &str) -> Option<String> {
        self.f.lock().expect("lock").get(key)
    }

    /// collection._set_tag (value None: remove). KeyError/ValueError where the format has no such field.
    #[pyo3(signature = (key, value))]
    fn set(&self, key: &str, value: Option<&str>) -> PyResult<()> {
        self.f.lock().expect("lock").set(key, value).map_err(err)
    }

    /// traktor.file_tags' dict (None: the file has no tags).
    fn file_tags<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        let Some(v) = self.f.lock().expect("lock").file_tags() else { return Ok(None) };
        let d = PyDict::new(py);
        for (k, v) in ["title", "artist", "album", "comment"].into_iter().zip(v) {
            d.set_item(k, v)?;
        }
        Ok(Some(d))
    }

    fn save(&self, py: Python<'_>) -> PyResult<()> {
        let path = self.path.clone();
        py.detach(|| self.f.lock().expect("lock").save(&path)).map_err(err)
    }
}

#[pyfunction]
#[pyo3(signature = (path, easy=true))]
fn tags_open(py: Python<'_>, path: PathBuf, easy: bool) -> PyResult<Option<TagFile>> {
    let f = py.detach(|| tags::TagFile::open(&path, easy)).map_err(err)?;
    Ok(f.map(|f| TagFile { f: Mutex::new(f), path }))
}

/// analysis._audio_length: None where mutagen fails (or the type isn't one crates/tags reads).
#[pyfunction]
fn audio_length(py: Python<'_>, path: PathBuf) -> Option<f64> {
    py.detach(|| tags::TagFile::open(&path, false)).ok().flatten().map(|f| f.length)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<TagFile>()?;
    m.add_function(wrap_pyfunction!(tags_open, m)?)?;
    m.add_function(wrap_pyfunction!(audio_length, m)?)?;
    Ok(())
}
