//! The C library's clock as Python's `time` module reads it: `localtime_r` / `gmtime_r` / `mktime` on POSIX, the
//! CRT's `_localtime64_s` / `_gmtime64_s` / `_mktime64` on Windows (what CPython calls there, so the same time zone
//! rules: TZ when set, else the system's zone).

/// `time.time()`'s whole seconds.
pub fn now() -> i64 {
    // SAFETY: time(NULL) only returns the clock
    unsafe { libc::time(std::ptr::null_mut()) as i64 }
}

/// `time.localtime(secs)`, or None where Python raises OSError (out of the C library's range).
pub fn local(secs: i64) -> Option<libc::tm> {
    let t = secs as libc::time_t;
    // SAFETY: tm is plain data; the call fills it or fails
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    #[cfg(unix)]
    let ok = unsafe { !libc::localtime_r(&t, &mut tm).is_null() };
    #[cfg(windows)]
    let ok = unsafe { libc::localtime_s(&mut tm, &t) == 0 };
    ok.then_some(tm)
}

/// `time.gmtime(secs)`, or None out of range.
pub fn gm(secs: i64) -> Option<libc::tm> {
    let t = secs as libc::time_t;
    // SAFETY: as in local
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    #[cfg(unix)]
    let ok = unsafe { !libc::gmtime_r(&t, &mut tm).is_null() };
    #[cfg(windows)]
    let ok = unsafe { libc::gmtime_s(&mut tm, &t) == 0 };
    ok.then_some(tm)
}

#[cfg(windows)]
unsafe extern "C" {
    fn _mktime64(tm: *mut libc::tm) -> i64;
}

/// `mktime(tm)` (normalises tm; -1 when it can't).
pub fn mktime(tm: &mut libc::tm) -> i64 {
    #[cfg(unix)]
    // SAFETY: tm is a valid, writable tm
    unsafe {
        libc::mktime(tm) as i64
    }
    #[cfg(windows)]
    // SAFETY: as above
    unsafe {
        _mktime64(tm)
    }
}

/// (year, month, day, hour, minute, second) of a tm.
pub fn fields(tm: &libc::tm) -> [i64; 6] {
    [tm.tm_year as i64 + 1900, tm.tm_mon as i64 + 1, tm.tm_mday as i64, tm.tm_hour as i64, tm.tm_min as i64,
     tm.tm_sec as i64]
}

/// `time.localtime()`'s fields now (the epoch's, which never fails, if the C library can't say).
pub fn local_now() -> [i64; 6] {
    local(now()).as_ref().map_or([1970, 1, 1, 0, 0, 0], fields)
}

#[cfg(test)]
mod tests {
    #[test]
    fn utc_fields() {
        let tm = super::gm(1_700_000_000).unwrap();
        assert_eq!(super::fields(&tm), [2023, 11, 14, 22, 13, 20]);
        let mut back = super::local(1_700_000_000).unwrap();
        back.tm_isdst = -1;
        assert_eq!(super::mktime(&mut back), 1_700_000_000);
    }
}
