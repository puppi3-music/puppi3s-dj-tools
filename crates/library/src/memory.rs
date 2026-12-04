//! How many analysis workers the memory holds (stage 15-9, step 22). Each scan, deep or tempo worker loads the
//! TensorFlow models and peaks near 4 GB: in the Docker test image (a 16 GB VM, 10 cores) the CPU rule's 4 workers
//! reached 15.6 GB and the system killed one, which lost its track ("the worker process stopped"). With one worker
//! the container peaked at 4.6 GB.

/// What one analysis worker may reach (3.9 GB measured, rounded up).
pub const WORKER_BYTES: u64 = 4 << 30;

/// The CPU rule's `cpu_rule` workers, no more than the memory holds, and one at least.
pub fn fit_workers(cpu_rule: usize) -> usize {
    fit_workers_of(cpu_rule, WORKER_BYTES)
}

/// fit_workers for workers that may each reach `each` bytes (smaller ones than the analysis workers: the CLI goldens'
/// pool, whose binary peaks near 18 MB a case).
pub fn fit_workers_of(cpu_rule: usize, each: u64) -> usize {
    workers_of(cpu_rule, memory_for_workers(), each)
}

/// fit_workers with the memory given (None: not known, the CPU rule stands).
pub fn workers_for(cpu_rule: usize, bytes: Option<u64>) -> usize {
    workers_of(cpu_rule, bytes, WORKER_BYTES)
}

fn workers_of(cpu_rule: usize, bytes: Option<u64>, each: u64) -> usize {
    match bytes {
        Some(b) => cpu_rule.min((b / each.max(1)).try_into().unwrap_or(usize::MAX)).max(1),
        None => cpu_rule.max(1),
    }
}

/// Linux: MemAvailable, and inside a container with a limit (cgroup v2) no more than the limit leaves.
#[cfg(target_os = "linux")]
fn memory_for_workers() -> Option<u64> {
    let avail = mem_available(&std::fs::read_to_string("/proc/meminfo").ok()?)?;
    let cg = |f: &str| std::fs::read_to_string(format!("/sys/fs/cgroup/{f}")).ok()?.trim().parse::<u64>().ok();
    // memory.max is "max" without a limit: no number, so MemAvailable alone
    Some(match (cg("memory.max"), cg("memory.current")) {
        (Some(max), Some(cur)) => avail.min(max.saturating_sub(cur)),
        _ => avail,
    })
}

/// /proc/meminfo's "MemAvailable:  123456 kB" in bytes.
#[cfg(any(target_os = "linux", test))]
fn mem_available(meminfo: &str) -> Option<u64> {
    let v = meminfo.lines().find_map(|l| l.strip_prefix("MemAvailable:"))?;
    v.trim().trim_end_matches("kB").trim().parse::<u64>().ok().map(|k| k * 1024)
}

/// macOS: the whole memory (it compresses and swaps rather than killing a worker, so what's free now says little).
#[cfg(target_os = "macos")]
fn memory_for_workers() -> Option<u64> {
    let mut v: u64 = 0;
    let mut n = std::mem::size_of::<u64>();
    // SAFETY: hw.memsize is a u64, and v and n describe one
    let r = unsafe {
        libc::sysctlbyname(c"hw.memsize".as_ptr(), (&raw mut v).cast(), &mut n, std::ptr::null_mut(), 0)
    };
    (r == 0 && v > 0).then_some(v)
}

/// Windows: the physical memory free now.
#[cfg(windows)]
fn memory_for_workers() -> Option<u64> {
    #[repr(C)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(m: *mut MemoryStatusEx) -> i32;
    }
    let mut m = MemoryStatusEx {
        length: std::mem::size_of::<MemoryStatusEx>() as u32,
        memory_load: 0,
        total_phys: 0,
        avail_phys: 0,
        total_page_file: 0,
        avail_page_file: 0,
        total_virtual: 0,
        avail_virtual: 0,
        avail_extended_virtual: 0,
    };
    // SAFETY: m is a MEMORYSTATUSEX with its length set, as the call asks
    (unsafe { GlobalMemoryStatusEx(&mut m) } != 0 && m.avail_phys > 0).then_some(m.avail_phys)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn memory_for_workers() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_memory_caps_the_cpu_rule() {
        let gb = 1u64 << 30;
        assert_eq!(workers_for(4, Some(16 * gb)), 4);
        assert_eq!(workers_for(4, Some(15 * gb)), 3); // the Docker VM: 4 workers lost a track
        assert_eq!(workers_for(5, Some(9 * gb)), 2);
        assert_eq!(workers_for(5, Some(gb)), 1); // one at least
        assert_eq!(workers_for(3, None), 3);
        assert_eq!(workers_for(0, None), 1);
        // smaller workers: as many as the memory holds of them
        assert_eq!(workers_of(8, Some(gb), 64 << 20), 8);
        assert_eq!(workers_of(8, Some(256 << 20), 64 << 20), 4);
        assert_eq!(workers_of(8, Some(1), 64 << 20), 1);
    }

    #[test]
    fn meminfo_gives_mem_available_in_bytes() {
        let m = "MemTotal:       16384000 kB\nMemFree:          100 kB\nMemAvailable:    8000000 kB\n";
        assert_eq!(mem_available(m), Some(8_000_000 * 1024));
        assert_eq!(mem_available("MemTotal: 1 kB\n"), None);
    }

    #[test]
    fn this_machine_has_a_number() {
        let n = fit_workers(5);
        assert!((1..=5).contains(&n));
    }
}
