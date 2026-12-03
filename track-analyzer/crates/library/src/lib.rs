//! The DJ apps' libraries (docs/RUST.md stages 9-10): so far Traktor's collection.nml, as traktor.py reads and edits
//! it, with Python's own rules where its code leans on them.

/// Starts the `Unsupported` message of a case the binary doesn't do yet (docs/RUST-handoffs.md, class C): the binary
/// hands those to the Python app until stage 15-4. Every other `Unsupported` is an error the binary words itself
/// (crates/app fail.rs). Found with `contains`, so a gap wrapped in another error's text still counts.
pub const GAP: &str = "not in Rust yet: ";

/// The `Unsupported` message of a class C case: [`GAP`] + what it is.
pub fn gap(what: &str) -> String {
    format!("{GAP}{what}")
}

/// Whether an `Unsupported` message is a class C case.
pub fn is_gap(m: &str) -> bool {
    m.contains(GAP)
}

pub mod anlz;
pub mod colledit;
pub mod collection;
pub mod clipcore;
pub mod cues;
pub mod find;
pub mod html;
pub mod hype;
pub mod jobs;
pub mod localtime;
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
pub mod setplan;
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
