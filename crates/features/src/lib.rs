//! The track analyzer's audio features that were librosa and numpy (docs/RUST.md stage 3):
//! - `keycnn`: MusicalKeyCNN's key, from librosa's CQT (`cqt`) through KeyNet;
//! - `groove`: groove_genre's features of one window, from librosa's STFT, HPSS and chroma.
//!
//! Each step follows its librosa / numpy original operation for operation, but in f64 where those run in float32
//! (more exact; the checks hold the results within 1e-5 of the Python ones). Design constants (filter banks) are
//! rounded where librosa rounds them, so the filters are the ones the models were trained with.

pub mod chroma;
pub mod cqt;
pub mod groove;
pub mod halve;
pub mod hpss;
pub mod keycnn;
pub mod spectral;
