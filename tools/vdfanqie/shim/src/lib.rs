// SPDX-License-Identifier: GPL-3.0-or-later
//! `libvdfanqie_shim.so` — In-process `LD_PRELOAD` Rust shim for 番茄免费小说 5.6.3.32 (`com.dragon.read`).
//!
//! Modeled on VeraDroid Mini's `vdshim_v4.c`, with zero external crate dependencies:
//!   1. `setpriority()` clamp + lock-free 64-slot atomic TID cache (prevents worker/network/decode
//!      pools from self-deprioritizing while pushing telemetry/APM/push/ad threads to nice 15/19).
//!   2. O(1) `getaddrinfo()` telemetry/ad/push domain blocker (`EAI_NONAME`), strictly preserving
//!      reading, bookshelf, bookstore, login, and image CDN domains.
//!   3. Skia CJK font cache tuner (`8 MB` / `16384` entries) via `dlsym(RTLD_DEFAULT, ...)`.
//!   4. Selective Fast-IO (`fsync` / `fdatasync` / `syncfs`): skips blocking eMMC fsync on `-wal`
//!      SQLite journals and log/APM/telemetry paths when `/dev/kfb/fastio` (or `VDFANQIE_FASTIO_FLAG`)
//!      is `1`, or all fds when `2`.
//!   5. Periodic 5s in-process thread tuner scanning `/proc/self/task`.

use std::ffi::{c_char, c_int, c_long, c_uint, c_void, CStr};
use std::fs;
use std::sync::atomic::{AtomicI32, AtomicI64, AtomicU32, Ordering};

const PRIO_PROCESS: c_int = 0;
const F_GETFD: c_int = 1;

#[cfg(target_os = "android")]
const EAI_NONAME: c_int = 8;
#[cfg(not(target_os = "android"))]
const EAI_NONAME: c_int = -2;

const RTLD_DEFAULT: *mut c_void = std::ptr::null_mut();
const RTLD_NEXT: *mut c_void = (-1isize) as *mut c_void;

pub const BLOCKED_TELEMETRY_DOMAINS: &[&str] = &[
    "log.snssdk.com",
    "log-lq.snssdk.com",
    "log-hl.snssdk.com",
    "mon.snssdk.com",
    "monsetting.toutiao.com",
    "apmplus.volces.com",
    "mcs.snssdk.com",
    "toblog.ctobsnssdk.com",
    "tobapplog.ctobsnssdk.com",
    "extlog.snssdk.com",
    "ulogs.umeng.com",
    "alog.umeng.com",
    "plbslog.umeng.com",
    "pangolin-sdk-toutiao.com",
    "pglstatp-toutiao.com",
    "ad.toutiao.com",
    "dm.toutiao.com",
    "frontier.snssdk.com",
    "ichannel.snssdk.com",
    "push.umeng.com",
    "xmpush.xiaomi.com",
];

// 0 = uninitialized, 1 = not fanqie, 2 = active fanqie
static G_PROC_STATE: AtomicI32 = AtomicI32::new(0);
static G_SKIA_TUNED: AtomicI32 = AtomicI32::new(0);
static G_THR_LAST_SEC: AtomicI64 = AtomicI64::new(-100);
static G_FASTIO_LAST_SEC: AtomicI64 = AtomicI64::new(-100);
static G_FASTIO_CACHED: AtomicI32 = AtomicI32::new(0);

// Lock-free 64-slot atomic TID classification cache:
// bits [31..2] = tid, bits [1..0] = code (1=normal/clamp, 2=nice 15, 3=nice 19)
const TID_CACHE_MASK: usize = 63;
static G_TID_PRIO_CACHE: [AtomicU32; 64] = [const { AtomicU32::new(0) }; 64];

#[repr(C)]
struct Timespec {
    tv_sec: c_long,
    tv_nsec: c_long,
}

extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn clock_gettime(clk_id: c_int, tp: *mut Timespec) -> c_int;
    fn getpid() -> c_int;
    fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
    fn syscall(num: c_long, ...) -> c_long;
}

#[cfg(target_arch = "x86_64")]
const SYS_GETTID: c_long = 186;
#[cfg(target_arch = "arm")]
const SYS_GETTID: c_long = 224;
#[cfg(target_arch = "aarch64")]
const SYS_GETTID: c_long = 178;

fn mono_sec() -> i64 {
    let mut ts = Timespec { tv_sec: 0, tv_nsec: 0 };
    const CLOCK_MONOTONIC: c_int = 1;
    if unsafe { clock_gettime(CLOCK_MONOTONIC, &mut ts) } == 0 {
        ts.tv_sec as i64
    } else {
        0
    }
}

/// Pure-Rust case-insensitive domain suffix matcher (zero heap allocation).
pub fn is_blocked_telemetry_host(host: &str) -> bool {
    let trimmed = host.trim_end_matches('.');
    if trimmed.is_empty() {
        return false;
    }
    let h_bytes = trimmed.as_bytes();
    for &sfx in BLOCKED_TELEMETRY_DOMAINS {
        let s_bytes = sfx.as_bytes();
        if h_bytes.len() < s_bytes.len() {
            continue;
        }
        if h_bytes.len() > s_bytes.len() && h_bytes[h_bytes.len() - s_bytes.len() - 1] != b'.' {
            continue;
        }
        let tail = &h_bytes[h_bytes.len() - s_bytes.len()..];
        if tail.eq_ignore_ascii_case(s_bytes) {
            return true;
        }
    }
    false
}

/// Thread classification for `com.dragon.read` internal threads.
/// Returns `Some(19)` for pure telemetry/APM/push/ad, `Some(15)` for background metrics/tinker/gecko,
/// and `None` for normal UI, RenderThread, network, and image/book decode pools.
pub fn match_thread_nice(comm: &str) -> Option<i32> {
    let lower = comm.to_ascii_lowercase();
    const NICE_19: &[&str] = &[
        "apm", "npth", "upload", "report", "umeng", "accs",
        "agoo", "mipush", "hms", "pangle", "csj", "luckydog",
    ];
    if NICE_19.iter().any(|p| lower.contains(p)) {
        return Some(19);
    }
    const NICE_15: &[&str] = &[
        "tinker", "gecko", "push_", "log_", "metrics", "tracker",
    ];
    if NICE_15.iter().any(|p| lower.contains(p)) {
        return Some(15);
    }
    None
}

/// Checks if a file path is a SQLite WAL journal or telemetry/log file safe to skip blocking fsync.
pub fn is_wal_or_log_path(path: &str) -> bool {
    if path.ends_with("-wal") {
        return true;
    }
    const PATS: &[&str] = &[
        "/log/", "/logs/", "/apm/", "/npth/", "/umeng/", "applog", "ttnet_log",
    ];
    PATS.iter().any(|p| path.contains(p))
}

fn is_fanqie_proc() -> bool {
    let cur = G_PROC_STATE.load(Ordering::Relaxed);
    if cur != 0 {
        return cur == 2;
    }
    let active = if std::env::var_os("VDFANQIE_SHIM_FORCE")
        .map(|v| v == "1")
        .unwrap_or(false)
    {
        true
    } else if let Ok(bytes) = fs::read("/proc/self/cmdline") {
        let cmd = bytes
            .split(|&b| b == 0)
            .next()
            .and_then(|s| std::str::from_utf8(s).ok())
            .unwrap_or("");
        !cmd.starts_with("zygote")
            && !cmd.starts_with("/system/bin/app_process")
            && !cmd.starts_with("-Xzygote")
            && cmd.starts_with("com.dragon.read")
    } else {
        false
    };
    G_PROC_STATE.store(if active { 2 } else { 1 }, Ordering::Relaxed);
    active
}

fn read_tid_comm(tid: i32) -> Option<String> {
    if tid <= 0 {
        return None;
    }
    let path = format!("/proc/self/task/{tid}/comm");
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

fn classify_thread_cached(tid: i32) -> Option<i32> {
    if tid > 0 && (tid as u32) < (1u32 << 30) {
        let idx = (tid as usize) & TID_CACHE_MASK;
        let entry = G_TID_PRIO_CACHE[idx].load(Ordering::Relaxed);
        if (entry >> 2) == (tid as u32) {
            return match entry & 3 {
                1 => None,
                2 => Some(15),
                3 => Some(19),
                _ => None,
            };
        }
    }
    let comm = read_tid_comm(tid)?;
    let cls = match_thread_nice(&comm);
    if tid > 0 && (tid as u32) < (1u32 << 30) {
        let code: u32 = match cls {
            Some(15) => 2,
            Some(19) => 3,
            _ => 1,
        };
        let idx = (tid as usize) & TID_CACHE_MASK;
        G_TID_PRIO_CACHE[idx].store(((tid as u32) << 2) | code, Ordering::Relaxed);
    }
    cls
}

unsafe fn real_setpriority(which: c_int, who: c_uint, prio: c_int) -> c_int {
    type FnType = unsafe extern "C" fn(c_int, c_uint, c_int) -> c_int;
    let sym = dlsym(RTLD_NEXT, b"setpriority\0".as_ptr() as *const c_char);
    if sym.is_null() {
        return -1;
    }
    let f: FnType = std::mem::transmute(sym);
    f(which, who, prio)
}

fn write_status_atomic(mb: usize) {
    let pid = unsafe { getpid() };
    let msg = format!("pid={pid} font_cache_mb={mb}\n");
    if let Ok(custom) = std::env::var("VDFANQIE_SHIM_STATUS") {
        let tmp = format!("{custom}.tmp.{pid}");
        if fs::write(&tmp, &msg).is_ok() {
            if fs::rename(&tmp, &custom).is_err() {
                let _ = fs::remove_file(&tmp);
            }
        }
        return;
    }
    for path in &[
        "/data/local/tmp/vdfanqie_shim.status",
        "/data/data/com.dragon.read/cache/vdfanqie_shim.status",
    ] {
        let tmp = format!("{path}.tmp.{pid}");
        if fs::write(&tmp, &msg).is_ok() {
            if fs::rename(&tmp, path).is_ok() {
                return;
            }
            let _ = fs::remove_file(&tmp);
        }
    }
}

fn tune_skia_once() {
    if G_SKIA_TUNED.load(Ordering::Acquire) != 0 {
        return;
    }
    let limit_sym = unsafe {
        dlsym(
            RTLD_DEFAULT,
            b"_ZN10SkGraphics17SetFontCacheLimitEj\0".as_ptr() as *const c_char,
        )
    };
    if limit_sym.is_null() {
        return;
    }
    if G_SKIA_TUNED
        .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let mb: usize = std::env::var("VDFANQIE_SKIA_CACHE_MB")
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .map(|v| v.clamp(2, 32))
        .unwrap_or(8);

    type SetLimitFn = unsafe extern "C" fn(usize);
    type SetCountFn = unsafe extern "C" fn(c_int);
    unsafe {
        let f_limit: SetLimitFn = std::mem::transmute(limit_sym);
        f_limit(mb * 1024 * 1024);
        let cnt_sym = dlsym(
            RTLD_DEFAULT,
            b"_ZN10SkGraphics22SetFontCacheCountLimitEi\0".as_ptr() as *const c_char,
        );
        if !cnt_sym.is_null() {
            let f_cnt: SetCountFn = std::mem::transmute(cnt_sym);
            f_cnt(16384);
        }
    }
    write_status_atomic(mb);
}

fn tune_threads_periodic(now_sec: i64) {
    let prev = G_THR_LAST_SEC.load(Ordering::Relaxed);
    if prev != -100 && now_sec >= prev && now_sec - prev < 5 {
        return;
    }
    if G_THR_LAST_SEC
        .compare_exchange(prev, now_sec, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    if let Ok(entries) = fs::read_dir("/proc/self/task") {
        for entry in entries.flatten() {
            let Some(tid) = entry.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else {
                continue;
            };
            if let Some(comm) = read_tid_comm(tid) {
                if let Some(target) = match_thread_nice(&comm) {
                    unsafe {
                        let _ = real_setpriority(PRIO_PROCESS, tid as c_uint, target);
                    }
                }
            }
        }
    }
}

fn fanqie_tick() {
    if !is_fanqie_proc() {
        return;
    }
    let now = mono_sec();
    tune_skia_once();
    tune_threads_periodic(now);
}

fn read_fastio_mode_from(path: &str) -> i32 {
    let Ok(s) = fs::read_to_string(path) else {
        return 0;
    };
    match s.as_bytes().first().copied() {
        Some(b'2') => 2,
        Some(b'1') => 1,
        _ => 0,
    }
}

fn fastio_mode() -> i32 {
    if let Ok(flag_path) = std::env::var("VDFANQIE_FASTIO_FLAG") {
        if !flag_path.is_empty() {
            return read_fastio_mode_from(&flag_path);
        }
    }
    let now = mono_sec();
    let prev = G_FASTIO_LAST_SEC.load(Ordering::Relaxed);
    if prev == -100 || now < prev || now - prev >= 10 {
        let mode = read_fastio_mode_from("/dev/kfb/fastio");
        G_FASTIO_CACHED.store(mode, Ordering::Relaxed);
        G_FASTIO_LAST_SEC.store(now, Ordering::Relaxed);
        return mode;
    }
    G_FASTIO_CACHED.load(Ordering::Relaxed)
}

fn fastio_should_skip(fd: c_int) -> bool {
    let mode = fastio_mode();
    if mode == 0 {
        return false;
    }
    if mode == 2 {
        return true;
    }
    if is_fanqie_proc() {
        if let Ok(link) = fs::read_link(format!("/proc/self/fd/{fd}")) {
            if let Some(p) = link.to_str() {
                return is_wal_or_log_path(p);
            }
        }
        return false;
    }
    true
}

fn fastio_check_fd(fd: c_int) -> c_int {
    if fd < 0 || unsafe { fcntl(fd, F_GETFD) } < 0 {
        -1
    } else {
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn setpriority(which: c_int, who: c_uint, mut prio: c_int) -> c_int {
    if which == PRIO_PROCESS && prio > 0 && is_fanqie_proc() {
        let tid = if who == 0 {
            syscall(SYS_GETTID) as i32
        } else {
            who as i32
        };
        if classify_thread_cached(tid).is_none() {
            prio = 0;
        }
    }
    real_setpriority(which, who, prio)
}

#[no_mangle]
pub unsafe extern "C" fn getaddrinfo(
    node: *const c_char,
    service: *const c_char,
    hints: *const c_void,
    res: *mut *mut c_void,
) -> c_int {
    if !node.is_null() && is_fanqie_proc() {
        if let Ok(host) = CStr::from_ptr(node).to_str() {
            if is_blocked_telemetry_host(host) {
                return EAI_NONAME;
            }
        }
    }
    type FnType =
        unsafe extern "C" fn(*const c_char, *const c_char, *const c_void, *mut *mut c_void) -> c_int;
    let sym = dlsym(RTLD_NEXT, b"getaddrinfo\0".as_ptr() as *const c_char);
    if sym.is_null() {
        return EAI_NONAME;
    }
    let f: FnType = std::mem::transmute(sym);
    f(node, service, hints, res)
}

#[no_mangle]
pub unsafe extern "C" fn fsync(fd: c_int) -> c_int {
    fanqie_tick();
    if fastio_should_skip(fd) {
        return fastio_check_fd(fd);
    }
    type FnType = unsafe extern "C" fn(c_int) -> c_int;
    let sym = dlsym(RTLD_NEXT, b"fsync\0".as_ptr() as *const c_char);
    if sym.is_null() {
        return -1;
    }
    let f: FnType = std::mem::transmute(sym);
    f(fd)
}

#[no_mangle]
pub unsafe extern "C" fn fdatasync(fd: c_int) -> c_int {
    fanqie_tick();
    if fastio_should_skip(fd) {
        return fastio_check_fd(fd);
    }
    type FnType = unsafe extern "C" fn(c_int) -> c_int;
    let sym = dlsym(RTLD_NEXT, b"fdatasync\0".as_ptr() as *const c_char);
    if sym.is_null() {
        return -1;
    }
    let f: FnType = std::mem::transmute(sym);
    f(fd)
}

#[no_mangle]
pub unsafe extern "C" fn syncfs(fd: c_int) -> c_int {
    if fastio_mode() != 0 {
        return fastio_check_fd(fd);
    }
    type FnType = unsafe extern "C" fn(c_int) -> c_int;
    let sym = dlsym(RTLD_NEXT, b"syncfs\0".as_ptr() as *const c_char);
    if sym.is_null() {
        return -1;
    }
    let f: FnType = std::mem::transmute(sym);
    f(fd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_blocked_vs_allowed_domains() {
        assert!(is_blocked_telemetry_host("log.snssdk.com"));
        assert!(is_blocked_telemetry_host("LOG-LQ.SNSSDK.COM."));
        assert!(is_blocked_telemetry_host("sub.apmplus.volces.com"));
        assert!(is_blocked_telemetry_host("ulogs.umeng.com"));
        assert!(is_blocked_telemetry_host("pangolin-sdk-toutiao.com"));
        assert!(is_blocked_telemetry_host("xmpush.xiaomi.com"));

        // Must preserve reading / bookstore / login / CDN domains
        assert!(!is_blocked_telemetry_host("reading.snssdk.com"));
        assert!(!is_blocked_telemetry_host("passport.snssdk.com"));
        assert!(!is_blocked_telemetry_host("api.fqnovel.com"));
        assert!(!is_blocked_telemetry_host("p3-novel.byteimg.com"));
        assert!(!is_blocked_telemetry_host("fanqienovel.com"));
        assert!(!is_blocked_telemetry_host("notlog.snssdk.com"));
    }

    #[test]
    fn test_thread_nice_classification() {
        assert_eq!(match_thread_nice("apm_memory_upload"), Some(19));
        assert_eq!(match_thread_nice("NPTH-Dump"), Some(19));
        assert_eq!(match_thread_nice("UmengWorker"), Some(19));
        assert_eq!(match_thread_nice("TinkerPatch"), Some(15));
        assert_eq!(match_thread_nice("gecko-io"), Some(15));
        assert_eq!(match_thread_nice("RenderThread"), None);
        assert_eq!(match_thread_nice("OkHttp Dispatcher"), None);
    }

    #[test]
    fn test_wal_and_log_paths() {
        assert!(is_wal_or_log_path("/data/data/com.dragon.read/databases/novel.db-wal"));
        assert!(is_wal_or_log_path("/data/data/com.dragon.read/files/apm/crash.dat"));
        assert!(is_wal_or_log_path("/data/data/com.dragon.read/files/applog_1.db"));
        assert!(!is_wal_or_log_path("/data/data/com.dragon.read/databases/novel.db"));
        assert!(!is_wal_or_log_path("/data/data/com.dragon.read/files/books/ch1.txt"));
    }

    #[test]
    fn test_atomic_tid_cache_roundtrip() {
        let tid = 424242i32;
        let idx = (tid as usize) & TID_CACHE_MASK;
        G_TID_PRIO_CACHE[idx].store(((tid as u32) << 2) | 3, Ordering::Relaxed);
        assert_eq!(classify_thread_cached(tid), Some(19));
        G_TID_PRIO_CACHE[idx].store(((tid as u32) << 2) | 1, Ordering::Relaxed);
        assert_eq!(classify_thread_cached(tid), None);
    }
}
