//! collection.nml's backups made within one second: a name undo freed is not taken again, and undo restores the
//! newest ("-10" after "-9"), so the next undo puts back the right file (tests/test_backup_names.py ported,
//! docs/RUST-tests.md).

mod common;
use common::*;
use std::path::Path;

/// `time.strftime("%Y%m%d-%H%M%S")` of now + `ahead` seconds, local time.
fn stamp(ahead: i64) -> String {
    let tm = library::localtime::local(library::localtime::now() + ahead).unwrap();
    let [y, mo, d, h, mi, s] = library::localtime::fields(&tm);
    format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}")
}

fn names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(BACKUP_PREFIX)).collect()
}

/// pytest froze the clock; here every second of the next minute has the stamp's name freed by an undo
/// (".restored") and its "-2" taken, so the write's backup is "-3" whichever second it lands in.
#[test]
fn a_name_undo_freed_is_skipped() {
    let lib = library();
    if traktor_running() {
        eprintln!("skipped: Traktor is running on this computer");
        return;
    }
    lib.scan();
    let dir = lib.nml.parent().unwrap();
    for k in -1..60 {
        let p = format!("{BACKUP_PREFIX}{}", stamp(k));
        std::fs::write(dir.join(format!("{p}.restored")), "a").unwrap();
        std::fs::write(dir.join(format!("{p}-2")), "b").unwrap();
    }
    let before = names(dir);
    lib.cli(&["edit", lib.files[0].to_str().unwrap(), "--colour", "Red"]);
    let new: Vec<String> = names(dir).into_iter().filter(|n| !before.contains(n) && !n.contains(".written")).collect();
    assert_eq!(new.len(), 1, "{new:?}");
    assert!(new[0].ends_with("-3") && !new[0].ends_with("-2-3"), "{}", new[0]);
}

/// Undo takes the newest by its "-n" as a number: -10 after -9 (a name sort put -10 between "" and -2).
#[test]
fn undo_orders_same_second_backups_by_number() {
    let lib = library();
    if traktor_running() {
        eprintln!("skipped: Traktor is running on this computer");
        return;
    }
    let dir = lib.nml.parent().unwrap();
    let text = std::fs::read_to_string(&lib.nml).unwrap();
    let stamp = "20261128-120000";
    let made: Vec<String> = ["-10", "", "-9", "-2"].iter().map(|s| format!("{stamp}{s}"))
        .chain(["20261128-115959-3".to_string()]).collect();
    for m in &made {
        std::fs::write(dir.join(format!("{BACKUP_PREFIX}{m}")), format!("{text}<!-- {m} -->\n")).unwrap();
    }
    let mut got = vec![];
    for _ in &made {
        lib.cli(&["traktor", "--undo", "--force"]);
        let t = std::fs::read_to_string(&lib.nml).unwrap();
        got.push(t.rsplit("<!-- ").next().unwrap().trim_end().trim_end_matches(" -->").to_string());
    }
    assert_eq!(got, [format!("{stamp}-10"), format!("{stamp}-9"), format!("{stamp}-2"), stamp.to_string(),
                     "20261128-115959-3".to_string()]);
    assert!(lib.run(&["traktor", "--undo", "--force"]).both().contains("No Puppi3's Track Analyzer backups"));
}
