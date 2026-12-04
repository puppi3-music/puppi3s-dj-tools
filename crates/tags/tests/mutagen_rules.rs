//! mutagen's rules the byte-exact gate (dsp/check.py --steps tags) relies on, pinned on small cases.

use tags::id3::frames::{Frame, Stamp, V};
use tags::id3::{default_padding, Id3};
use tags::util::{decode_terminated, py_int, Enc};

#[test]
fn utf16_decodes_like_pythons_incremental_decoder() {
    // a BOM picks the order and is dropped; none means little-endian; the text ends at the first NUL
    assert_eq!(decode_terminated(b"\xfe\xff\0a\0\0rest", Enc::Utf16).unwrap(), ("a".into(), &b"rest"[..], true));
    assert_eq!(decode_terminated(b"a\0\0\0", Enc::Utf16).unwrap().0, "a");
    // a lone surrogate and an odd byte at the end are errors
    assert!(decode_terminated(b"\xff\xfe\x00\xdc\0\0", Enc::Utf16).is_err());
    assert!(decode_terminated(b"\xff\xfea\0b", Enc::Utf16).is_err());
}

#[test]
fn timestamps_normalise_as_id3timestamp() {
    assert_eq!(Stamp::parse("2020/1/2 3:4:5").text(), "2020-01-02 03:04:05");
    assert_eq!(Stamp::parse("2019-05").text(), "2019-05");
    assert_eq!(Stamp::parse("bad").text(), "");
    assert_eq!(py_int(" +1_0 "), Some(10));
    assert_eq!(py_int("1__0"), None);
}

#[test]
fn padding_is_mutagens_default() {
    assert_eq!(default_padding(100, 5_000_000), 100);
    assert_eq!(default_padding(70_000, 5_000_000), 1024 + 5000);
    assert_eq!(default_padding(60_000, 5_000_000), 60_000);
    assert_eq!(default_padding(-1, 5_000_000), 1024 + 5000);
}

#[test]
fn v23_dates_become_tdrc_and_genres_are_parsed() {
    let frame = |id: &[u8], text: &[u8]| -> Vec<u8> {
        let mut f = id.to_vec();
        f.extend_from_slice(&(text.len() as u32 + 1).to_be_bytes());
        f.extend_from_slice(&[0, 0, 0]);
        f.extend_from_slice(text);
        f
    };
    let mut body = [frame(b"TYER", b"2001"), frame(b"TDAT", b"0503"), frame(b"TIME", b"1207"), frame(b"TCON", b"(13)Rock")].concat();
    body.extend_from_slice(&[0; 20]);
    let mut file = b"ID3\x03\x00\x00".to_vec();
    let n = body.len();
    file.extend_from_slice(&[(n >> 21) as u8 & 127, (n >> 14) as u8 & 127, (n >> 7) as u8 & 127, n as u8 & 127]);
    file.extend(body);
    let id3 = Id3::load(&file, 0).unwrap();
    let t = &id3.tags;
    assert!(t.get("TYER").is_none() && t.get("TDAT").is_none() && t.get("TIME").is_none());
    assert_eq!(t.get("TDRC").unwrap().values(), vec!["2001-03-05 12:07:00".to_string()]);
    assert_eq!(t.get("TCON").unwrap().values(), vec!["Pop".to_string(), "Rock".to_string()]);
}

#[test]
fn same_desc_pictures_get_salted_keys() {
    let mut tags = tags::id3::Tags::default();
    let pic = |d: &[u8]| Frame { id: "APIC".into(), f: vec![V::U(0), V::S("image/png".into()), V::U(3), V::S(String::new()), V::B(d.to_vec())], opt: vec![], salt: String::new() };
    let mut file = b"ID3\x04\x00\x00".to_vec();
    let mut body = Vec::new();
    for d in [b"one", b"two"] {
        let data = pic(d).write_data().unwrap();
        body.extend_from_slice(b"APIC");
        body.extend_from_slice(&[0, 0, 0, data.len() as u8, 0, 0]);
        body.extend(data);
    }
    file.extend_from_slice(&[0, 0, 0, body.len() as u8]);
    file.extend(body);
    tags = Id3::load(&file, 0).map(|i| i.tags).unwrap_or(tags);
    let keys: Vec<&str> = tags.frames.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["APIC:", "APIC: "]);
}

#[test]
fn python_repr_as_mp4_item_order_uses_it() {
    use tags::util::{py_repr_bytes, py_repr_str};
    assert_eq!(py_repr_str("it's"), "\"it's\"");
    assert_eq!(py_repr_str("a'\"b"), "'a\\'\"b'");
    assert_eq!(py_repr_str("\x07\u{200b}ü\u{1f600}\n"), "'\\x07\\u200bü\u{1f600}\\n'");
    assert_eq!(py_repr_str("\u{85}\u{a0}\u{ad}"), "'\\x85\\xa0\\xad'");
    assert_eq!(py_repr_bytes(b"\x00'\\\x7f~"), "b\"\\x00'\\\\\\x7f~\"");
}

#[test]
fn easy_mp4_bpm_is_an_int_clamped_to_16_bits() {
    use tags::mp4::{Mp4Tags, Val};
    let mut t = Mp4Tags::default();
    t.easy_set("bpm", Some(" 128 ")).unwrap();
    assert_eq!(t.get("tmpo"), Some(&Val::Ints(vec![128])));
    t.easy_set("bpm", Some("99999")).unwrap();
    assert_eq!(t.easy_get("bpm"), Some(vec!["65535".to_string()]));
    assert!(t.easy_set("bpm", Some("127.5")).is_err());
    assert!(t.easy_set("nope", Some("x")).unwrap_err().starts_with("KeyError"));
    t.easy_set("bpm", None).unwrap();
    assert!(t.easy_empty());
}
