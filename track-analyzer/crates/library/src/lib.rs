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

#[cfg(test)]
mod store_tests;
#[cfg(test)]
mod standalone_tests;

/// A `store::Sql` on an in-memory SQLite for the unit tests (Python's sqlite3 connection in the pytest ones).
#[cfg(test)]
pub(crate) mod testsql {
    use store::{BoxError, Value};

    pub struct Mem(pub rusqlite::Connection);

    impl Mem {
        pub fn new(setup: &str) -> Mem {
            let c = rusqlite::Connection::open_in_memory().unwrap();
            c.execute_batch(setup).unwrap();
            Mem(c)
        }
    }

    fn param(v: &Value) -> rusqlite::types::Value {
        use rusqlite::types::Value as V;
        match v {
            Value::Null => V::Null,
            Value::Int(i) => V::Integer(*i),
            Value::Real(x) => V::Real(*x),
            Value::Text(s) => V::Text(s.clone()),
            Value::Blob(b) => V::Blob(b.clone()),
        }
    }

    impl store::Sql for Mem {
        fn execute(&mut self, sql: &str, params: &[Value]) -> Result<(), BoxError> {
            self.query(sql, params).map(|_| ())
        }

        fn query(&mut self, sql: &str, params: &[Value]) -> Result<Vec<Vec<Value>>, BoxError> {
            use rusqlite::types::ValueRef;
            let mut st = self.0.prepare(sql)?;
            let n = st.column_count();
            let mut rows = st.query(rusqlite::params_from_iter(params.iter().map(param)))?;
            let mut out = vec![];
            while let Some(r) = rows.next()? {
                out.push((0..n).map(|i| Ok(match r.get_ref(i)? {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(i) => Value::Int(i),
                    ValueRef::Real(x) => Value::Real(x),
                    ValueRef::Text(t) => Value::Text(String::from_utf8(t.to_vec())?),
                    ValueRef::Blob(b) => Value::Blob(b.to_vec()),
                })).collect::<Result<_, BoxError>>()?);
            }
            Ok(out)
        }

        fn commit(&mut self) -> Result<(), BoxError> {
            Ok(())
        }
    }
}
