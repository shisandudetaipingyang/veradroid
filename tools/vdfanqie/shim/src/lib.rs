// SPDX-License-Identifier: GPL-3.0-or-later
//! `libvdfanqie_shim.so` — In-process `LD_PRELOAD` Rust shim for 番茄免费小说 5.6.3.32 (`com.dragon.read`).
use std::ffi::{c_char, c_int, c_long, c_uint, c_void, CStr};
use std::fs;
use std::sync::atomic::{AtomicI32, AtomicI64, AtomicPtr, AtomicU32, Ordering};

const PRIO_PROCESS: c_int = 0;
const F_GETFD: c_int = 1;
const EBADF: c_int = 9;
const ENOSYS: c_int = 38;
#[cfg(target_os = "android")] const EAI_NONAME: c_int = 8;
#[cfg(not(target_os = "android"))] const EAI_NONAME: c_int = -2;
const RTLD_NEXT: *mut c_void = (-1isize) as *mut c_void;

pub const BLOCKED_TELEMETRY_DOMAINS: &[&str] = &[
    "log.snssdk.com", "log-lq.snssdk.com", "log-hl.snssdk.com", "extlog.snssdk.com",
    "toblog.ctobsnssdk.com", "tobapplog.ctobsnssdk.com", "apmplus.volces.com", "ulogs.umeng.com",
    "alog.umeng.com", "plbslog.umeng.com", "push.umeng.com", "pangolin-sdk-toutiao.com",
    "pglstatp-toutiao.com", "ad.toutiao.com", "dm.toutiao.com", "xmpush.xiaomi.com",
];

static G_PROC_STATE: AtomicI32 = AtomicI32::new(0);
static G_SKIA_TUNED: AtomicI32 = AtomicI32::new(0);
static G_THR_LAST_SEC: AtomicI64 = AtomicI64::new(-100);
static G_FASTIO_LAST_SEC: AtomicI64 = AtomicI64::new(-100);
static G_FASTIO_CACHED: AtomicI32 = AtomicI32::new(0);
const TID_CACHE_MASK: usize = 63;
static G_TID_PRIO_CACHE: [AtomicU32; 64] = [const { AtomicU32::new(0) }; 64];
static NEXT_SETPRIORITY: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static NEXT_GETADDRINFO: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static NEXT_FSYNC: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static NEXT_FDATASYNC: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static NEXT_SYNCFS: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

#[repr(C)] struct Timespec { tv_sec: c_long, tv_nsec: c_long }
#[cfg(target_os = "android")] const RTLD_LAZY: c_int = 1;
#[cfg(target_os = "android")] const RTLD_NOLOAD: c_int = 4;
#[cfg(target_os = "android")] static G_LIBC: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
extern "C" {
    #[cfg(target_os = "android")] fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn clock_gettime(clk_id: c_int, tp: *mut Timespec) -> c_int;
    fn getpid() -> c_int;
    fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
    fn syscall(num: c_long, ...) -> c_long;
    #[cfg(target_os = "android")] fn __errno() -> *mut c_int;
    #[cfg(not(target_os = "android"))] fn __errno_location() -> *mut c_int;
}
#[cfg(target_arch = "x86_64")] const SYS_GETTID: c_long = 186;
#[cfg(target_arch = "arm")] const SYS_GETTID: c_long = 224;
#[cfg(target_arch = "aarch64")] const SYS_GETTID: c_long = 178;

#[inline(always)] unsafe fn errno_ptr() -> *mut c_int {
    #[cfg(target_os = "android")] { __errno() }
    #[cfg(not(target_os = "android"))] { __errno_location() }
}
#[inline(always)] unsafe fn resolve_next(slot: &AtomicPtr<c_void>, sym: &'static [u8], self_fn: *const c_void) -> *mut c_void {
    let p = slot.load(Ordering::Acquire);
    if !p.is_null() { return p; }
    #[cfg(target_os = "android")]
    let mut r = {
        let mut h = G_LIBC.load(Ordering::Acquire);
        if h.is_null() {
            h = dlopen(b"libc.so\0".as_ptr() as *const c_char, RTLD_NOLOAD | RTLD_LAZY);
            if h.is_null() { h = dlopen(b"libc.so\0".as_ptr() as *const c_char, RTLD_LAZY); }
            if !h.is_null() { G_LIBC.store(h, Ordering::Release); }
        }
        if !h.is_null() { dlsym(h, sym.as_ptr() as *const c_char) } else { std::ptr::null_mut() }
    };
    #[cfg(not(target_os = "android"))]
    let r = dlsym(RTLD_NEXT, sym.as_ptr() as *const c_char);
    #[cfg(target_os = "android")]
    if r.is_null() || r == self_fn as *mut c_void { r = dlsym(RTLD_NEXT, sym.as_ptr() as *const c_char); }
    if r == self_fn as *mut c_void { return std::ptr::null_mut(); }
    if !r.is_null() { slot.store(r, Ordering::Release); }
    r
}
fn mono_sec() -> i64 {
    let mut ts = Timespec { tv_sec: 0, tv_nsec: 0 };
    if unsafe { clock_gettime(1, &mut ts) } == 0 { ts.tv_sec as i64 } else { 0 }
}

/// O(1) length/suffix-dispatched case-insensitive domain blocker (zero heap allocation).
pub fn is_blocked_telemetry_host(host: &str) -> bool {
    let h = host.trim_end_matches('.').as_bytes();
    let n = h.len();
    if n < 14 || !h[n - 4..].eq_ignore_ascii_case(b".com") { return false; }
    let list: &[&[u8]] = match h[n - 5].to_ascii_lowercase() {
        b's' => &[b"apmplus.volces.com"],
        b'i' => &[b"xmpush.xiaomi.com"],
        b'g' => &[b"alog.umeng.com", b"push.umeng.com", b"ulogs.umeng.com", b"plbslog.umeng.com"],
        b'o' => &[b"ad.toutiao.com", b"dm.toutiao.com", b"pglstatp-toutiao.com", b"pangolin-sdk-toutiao.com"],
        b'k' if h[n - 11] == b'.' => match h[n - 12].to_ascii_lowercase() {
            b'g' => &[b"log.snssdk.com", b"extlog.snssdk.com"],
            b'q' => &[b"log-lq.snssdk.com"],
            b'l' => &[b"log-hl.snssdk.com"],
            _ => return false,
        },
        b'k' if h[n - 11].eq_ignore_ascii_case(&b'b') => &[b"toblog.ctobsnssdk.com", b"tobapplog.ctobsnssdk.com"],
        _ => return false,
    };
    list.iter().any(|s| n >= s.len() && (n == s.len() || h[n - s.len() - 1] == b'.') && h[n - s.len()..].eq_ignore_ascii_case(s))
}

#[inline(always)] fn sw(hay: &[u8], n: &[u8]) -> bool { hay.len() >= n.len() && hay[..n.len()].eq_ignore_ascii_case(n) }

/// Zero-allocation thread classification for `com.dragon.read` internal threads.
pub fn match_thread_nice(comm: &str) -> Option<i32> {
    let b = comm.as_bytes();
    if b.len() < 3 { return None; }
    let mut nice15 = false;
    for i in 0..b.len() {
        let r = &b[i..];
        match b[i].to_ascii_lowercase() {
            b'a' if sw(r, b"apm") || sw(r, b"accs") || sw(r, b"agoo") => return Some(19),
            b'c' if sw(r, b"csj") => return Some(19),
            b'h' if sw(r, b"hms") => return Some(19),
            b'n' if sw(r, b"npth") => return Some(19),
            b'r' if sw(r, b"report") => return Some(19),
            b'u' if sw(r, b"upload") || sw(r, b"umeng") => return Some(19),
            b'l' => if sw(r, b"luckydog") { return Some(19); } else if sw(r, b"log_") { nice15 = true; },
            b'm' => if sw(r, b"mipush") { return Some(19); } else if sw(r, b"metrics") { nice15 = true; },
            b'p' => if sw(r, b"pangle") { return Some(19); } else if sw(r, b"push_") { nice15 = true; },
            b'g' if sw(r, b"gecko") => nice15 = true,
            b't' if sw(r, b"tinker") || sw(r, b"tracker") => nice15 = true,
            _ => {}
        }
    }
    if nice15 { Some(15) } else { None }
}

/// Checks if a file path is a SQLite WAL journal or telemetry/log file safe to skip blocking fsync.
pub fn is_wal_or_log_path(path: &str) -> bool {
    path.ends_with("-wal") || ["/log/", "/logs/", "/apm/", "/npth/", "/umeng/", "applog", "ttnet_log"].iter().any(|p| path.contains(p))
}

fn is_fanqie_proc() -> bool {
    let cur = G_PROC_STATE.load(Ordering::Relaxed);
    if cur != 0 { return cur == 2; }
    let active = std::env::var_os("VDFANQIE_SHIM_FORCE").is_some_and(|v| v == "1")
        || fs::read("/proc/self/cmdline").ok().is_some_and(|b| b.split(|&x| x == 0).next().and_then(|s| std::str::from_utf8(s).ok()).unwrap_or("").starts_with("com.dragon.read"));
    G_PROC_STATE.store(if active { 2 } else { 1 }, Ordering::Relaxed);
    active
}

fn classify_thread_cached(tid: i32) -> Option<i32> {
    let cacheable = tid > 0 && (tid as u32) < (1u32 << 30);
    let idx = (tid as usize) & TID_CACHE_MASK;
    if cacheable {
        let e = G_TID_PRIO_CACHE[idx].load(Ordering::Relaxed);
        if (e >> 2) == (tid as u32) { return match e & 3 { 2 => Some(15), 3 => Some(19), _ => None }; }
    }
    let comm = (tid > 0).then(|| fs::read_to_string(format!("/proc/self/task/{tid}/comm")).ok()).flatten()?;
    let cls = match_thread_nice(comm.trim());
    if cacheable { G_TID_PRIO_CACHE[idx].store(((tid as u32) << 2) | match cls { Some(15) => 2, Some(19) => 3, _ => 1 }, Ordering::Relaxed); }
    cls
}

fn fanqie_tick() {
    if !is_fanqie_proc() { return; }
    let now = mono_sec();
    if G_SKIA_TUNED.load(Ordering::Acquire) == 0 {
        let lim = unsafe { dlsym(std::ptr::null_mut(), b"_ZN10SkGraphics17SetFontCacheLimitEj\0".as_ptr() as *const c_char) };
        if !lim.is_null() && G_SKIA_TUNED.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            let mb = std::env::var("VDFANQIE_SKIA_CACHE_MB").ok().and_then(|s| s.trim().parse::<usize>().ok()).map_or(8, |v| v.clamp(2, 32));
            unsafe {
                std::mem::transmute::<_, unsafe extern "C" fn(usize)>(lim)(mb * 1024 * 1024);
                let cnt = dlsym(std::ptr::null_mut(), b"_ZN10SkGraphics22SetFontCacheCountLimitEi\0".as_ptr() as *const c_char);
                if !cnt.is_null() { std::mem::transmute::<_, unsafe extern "C" fn(c_int)>(cnt)(16384); }
            }
            let pid = unsafe { getpid() };
            let msg = format!("pid={pid} font_cache_mb={mb}\n");
            let custom = std::env::var("VDFANQIE_SHIM_STATUS").ok();
            for p in [custom.as_deref().unwrap_or("/data/local/tmp/vdfanqie_shim.status"), if custom.is_some() { "" } else { "/data/data/com.dragon.read/cache/vdfanqie_shim.status" }].into_iter().filter(|s| !s.is_empty()) {
                let tmp = format!("{p}.tmp.{pid}");
                if fs::write(&tmp, &msg).is_ok() { if fs::rename(&tmp, p).is_ok() { break; } let _ = fs::remove_file(&tmp); }
            }
        }
    }
    let prev = G_THR_LAST_SEC.load(Ordering::Relaxed);
    if (prev == -100 || now < prev || now - prev >= 5) && G_THR_LAST_SEC.compare_exchange(prev, now, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
        if let Ok(entries) = fs::read_dir("/proc/self/task") {
            for tid in entries.flatten().filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok()) {
                if let Some(target) = fs::read_to_string(format!("/proc/self/task/{tid}/comm")).ok().and_then(|c| match_thread_nice(c.trim())) {
                    unsafe { let p = resolve_next(&NEXT_SETPRIORITY, b"setpriority\0", setpriority as *const c_void); if !p.is_null() { let _ = std::mem::transmute::<_, unsafe extern "C" fn(c_int, c_uint, c_int) -> c_int>(p)(PRIO_PROCESS, tid as c_uint, target); } }
                }
            }
        }
    }
}

fn fastio_mode() -> i32 {
    let rd = |p: &str| match fs::read_to_string(p).ok().as_deref().and_then(|s| s.as_bytes().first().copied()) { Some(b'2') => 2, Some(b'1') => 1, _ => 0 };
    if let Ok(fp) = std::env::var("VDFANQIE_FASTIO_FLAG") { if !fp.is_empty() { return rd(&fp); } }
    let (now, prev) = (mono_sec(), G_FASTIO_LAST_SEC.load(Ordering::Relaxed));
    if prev == -100 || now < prev || now - prev >= 10 {
        let mode = rd("/dev/kfb/fastio");
        G_FASTIO_CACHED.store(mode, Ordering::Relaxed);
        G_FASTIO_LAST_SEC.store(now, Ordering::Relaxed);
        return mode;
    }
    G_FASTIO_CACHED.load(Ordering::Relaxed)
}

unsafe fn hook_fd_sync(fd: c_int, is_syncfs: bool, slot: &AtomicPtr<c_void>, sym: &'static [u8], self_fn: *const c_void) -> c_int {
    let saved = *errno_ptr();
    let skip = if is_syncfs { fastio_mode() != 0 } else {
        fanqie_tick();
        match fastio_mode() { 0 => false, 2 => true, _ => !is_fanqie_proc() || fs::read_link(format!("/proc/self/fd/{fd}")).ok().and_then(|p| p.to_str().map(is_wal_or_log_path)).unwrap_or(false) }
    };
    if skip {
        if fd < 0 || fcntl(fd, F_GETFD) < 0 { *errno_ptr() = EBADF; return -1; }
        *errno_ptr() = saved;
        return 0;
    }
    let p = resolve_next(slot, sym, self_fn);
    if p.is_null() { *errno_ptr() = ENOSYS; return -1; }
    *errno_ptr() = saved;
    std::mem::transmute::<_, unsafe extern "C" fn(c_int) -> c_int>(p)(fd)
}

#[no_mangle] pub unsafe extern "C" fn setpriority(which: c_int, who: c_uint, mut prio: c_int) -> c_int {
    let saved = *errno_ptr();
    if which == PRIO_PROCESS && prio > 0 && is_fanqie_proc() {
        let tid = if who == 0 { syscall(SYS_GETTID) as i32 } else { who as i32 };
        if classify_thread_cached(tid).is_none() { prio = 0; }
    }
    let p = resolve_next(&NEXT_SETPRIORITY, b"setpriority\0", setpriority as *const c_void);
    if p.is_null() { *errno_ptr() = ENOSYS; return -1; }
    *errno_ptr() = saved;
    std::mem::transmute::<_, unsafe extern "C" fn(c_int, c_uint, c_int) -> c_int>(p)(which, who, prio)
}
#[no_mangle] pub unsafe extern "C" fn getaddrinfo(node: *const c_char, service: *const c_char, hints: *const c_void, res: *mut *mut c_void) -> c_int {
    let saved = *errno_ptr();
    if !node.is_null() && is_fanqie_proc() {
        if let Ok(host) = CStr::from_ptr(node).to_str() { if is_blocked_telemetry_host(host) { *errno_ptr() = saved; return EAI_NONAME; } }
    }
    let p = resolve_next(&NEXT_GETADDRINFO, b"getaddrinfo\0", getaddrinfo as *const c_void);
    if p.is_null() { *errno_ptr() = saved; return EAI_NONAME; }
    *errno_ptr() = saved;
    std::mem::transmute::<_, unsafe extern "C" fn(*const c_char, *const c_char, *const c_void, *mut *mut c_void) -> c_int>(p)(node, service, hints, res)
}
#[no_mangle] pub unsafe extern "C" fn fsync(fd: c_int) -> c_int { hook_fd_sync(fd, false, &NEXT_FSYNC, b"fsync\0", fsync as *const c_void) }
#[no_mangle] pub unsafe extern "C" fn fdatasync(fd: c_int) -> c_int { hook_fd_sync(fd, false, &NEXT_FDATASYNC, b"fdatasync\0", fdatasync as *const c_void) }
#[no_mangle] pub unsafe extern "C" fn syncfs(fd: c_int) -> c_int { hook_fd_sync(fd, true, &NEXT_SYNCFS, b"syncfs\0", syncfs as *const c_void) }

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
        assert!(!is_blocked_telemetry_host("frontier.snssdk.com"));
        assert!(!is_blocked_telemetry_host("ichannel.snssdk.com"));
        assert!(!is_blocked_telemetry_host("mon.snssdk.com"));
        assert!(!is_blocked_telemetry_host("monsetting.toutiao.com"));
        assert!(!is_blocked_telemetry_host("mcs.snssdk.com"));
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
