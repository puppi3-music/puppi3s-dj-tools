//! The DJ apps' libraries (docs/RUST.md stages 9-10): so far Traktor's collection.nml, as traktor.py reads and edits
//! it, with Python's own rules where its code leans on them.

pub mod cues;
pub mod html;
mod nfc;
pub mod text;
mod html5;
pub mod py;
mod pytables;
pub mod tracks;
pub mod traktor;
pub mod write;
pub mod xml;
