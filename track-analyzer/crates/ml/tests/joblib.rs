//! ml::joblib on a small synthetic bundle (made by joblib.dump; its JSON from ml.to_json(joblib.load(f))): an
//! isotonic model, counts with a tag-named key and a numpy int, a Unicode array, a Fortran-order float32 array, a
//! tuple with a half float, an OrderedDict. Saved with compress=3 (zlib, protocol 5) and plain with protocol 2.

#[test]
fn zlib_protocol_5() {
    let want = include_str!("data/bundle.json");
    assert_eq!(ml::joblib::to_json(include_bytes!("data/bundle-zlib.joblib")).unwrap(), want);
}

#[test]
fn plain_protocol_2() {
    let want = include_str!("data/bundle.json");
    assert_eq!(ml::joblib::to_json(include_bytes!("data/bundle-p2.joblib")).unwrap(), want);
}

#[test]
fn not_a_joblib() {
    assert!(matches!(ml::joblib::to_json(b"BZh91AY"), Err(ml::joblib::Error::Invalid(_))));
    assert!(matches!(ml::joblib::to_json(b"\x80\x05\x95"), Err(ml::joblib::Error::Invalid(_))));
}
