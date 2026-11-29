//! The DJ apps' libraries (docs/RUST.md stages 9-10): so far Traktor's collection.nml, as traktor.py reads and edits
//! it, with Python's own rules where its code leans on them.

pub mod anlz;
pub mod colledit;
pub mod collection;
pub mod cues;
pub mod find;
pub mod html;
pub mod jobs;
pub mod names;
pub mod keys;
pub mod edit;
pub mod mygenres;
pub mod pathpy;
pub mod lexicon;
pub mod mixes;
pub mod mixtools;
pub mod model_files;
pub mod warnlog;
pub mod plans;
pub mod standalone;
pub mod standalone_find;
pub mod tempo;
mod nfc;
pub mod text;
mod html5;
pub mod py;
pub mod rbwrite;
pub mod rekordbox;
pub mod scanloop;
mod pytables;
pub mod tracks;
pub mod traktor;
pub mod write;
pub mod xml;
