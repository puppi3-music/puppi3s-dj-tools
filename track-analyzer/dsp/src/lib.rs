//! Fast DSP for the track analyzer, written to give the same numbers as the Essentia code it replaces.
//!
//! Each function follows Essentia's own arithmetic: the same 32-bit float operations in the same order,
//! so the results match Essentia to the bit (checked over the test collection; see docs/WINDOWS.md).
//! The speed comes from running independent pieces (one loudness window each) on all cores, which
//! doesn't change any single result.
//!
//! A plain Rust library (until stage 15-9 also the Python module `track_analyzer_dsp`, through crates/py).

pub mod bpm;
mod bpm_tables;
pub mod fft4096;
mod fft512;
pub mod fftw;
mod fftw_codelets;
pub mod key;
mod key_tables;
pub mod loudness;
mod math;
mod mid_qual_coeffs;
pub mod musicnn;
mod musicnn_tables;
pub mod resample;
