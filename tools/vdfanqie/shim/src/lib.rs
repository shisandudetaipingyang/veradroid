// SPDX-License-Identifier: GPL-3.0-or-later
#![allow(non_camel_case_types)]
use std::{ffi::{c_char, c_int, c_long, c_uint, c_void, CStr}, fs, sync::atomic::{AtomicI32, AtomicI64, AtomicPtr, AtomicU32, Ordering}};
const PRIO_PROCESS: c_int = 0; const F_GETFD: c_int = 1; const EBADF: c_int = 9; const ENOSYS: c_int = 38; const EAI_NONAME: c_int = -2;
const RTLD_NEXT: *mut c_void = (-1isize) as *mut c_void;
pub const BLOCKED_TELEMETRY_DOMAINS: &[&str] = &[
    "log.snssdk.com", "log-lq.snssdk.com", "log-hl.snssdk.com", "extlog.snssdk.com", "mon.snssdk.com",
    "toblog.ctobsnssdk.com", "tobapplog.ctobsnssdk.com", "apmplus.volces.com", "ulogs.umeng.com",
    "alog.umeng.com", "plbslog.umeng.com", "push.umeng.com", "pangolin-sdk-toutiao.com",
    "pglstatp-toutiao.com", "ad.toutiao.com", "dm.toutiao.com", "xmpush.xiaomi.com",
    "ads3-normal-hl.zijieapi.com", "ads5-normal-hl.zijieapi.com", "log0-applog.fqnovel.com",
    "log3-applog.fqnovel.com", "log3-applog-hl.fqnovel.com", "log5-applog-hl.fqnovel.com",
    "rtlog3-applog-hl.fqnovel.com", "rtlog5-applog-hl.fqnovel.com", "mon3-misc-hl.fqnovel.com",
    "mon11-misc-hl.fqnovel.com", "dig.bdurl.net",
];
static G_PROC_STATE: AtomicI32 = AtomicI32::new(0); static G_SKIA_TUNED: AtomicI32 = AtomicI32::new(0); static G_THR_LAST_SEC: AtomicI64 = AtomicI64::new(-100); static G_FASTIO_LAST_SEC: AtomicI64 = AtomicI64::new(-100); static G_FASTIO_CACHED: AtomicI32 = AtomicI32::new(0); const TID_CACHE_MASK: usize = 63;
static G_TID_PRIO_CACHE: [AtomicU32; 64] = [const { AtomicU32::new(0) }; 64];
static NEXT_SETPRIORITY: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut()); static NEXT_GETADDRINFO: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut()); static NEXT_FSYNC: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut()); static NEXT_FDATASYNC: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut()); static NEXT_SYNCFS: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
#[repr(C)] struct Timespec { tv_sec: c_long, tv_nsec: c_long }
#[cfg(target_os = "android")] const RTLD_LAZY: c_int = 1; #[cfg(target_os = "android")] const RTLD_NOLOAD: c_int = 4; #[cfg(target_os = "android")] static G_LIBC: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
extern "C" { #[cfg(target_os = "android")] fn dlopen(f: *const c_char, fl: c_int) -> *mut c_void; fn dlsym(h: *mut c_void, s: *const c_char) -> *mut c_void; fn clock_gettime(c: i32, tp: *mut Timespec) -> i32; fn getpid() -> c_int; fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int; fn syscall(num: c_long, ...) -> c_long; #[cfg(target_os = "android")] fn __errno() -> *mut c_int; #[cfg(not(target_os = "android"))] fn __errno_location() -> *mut c_int; }
#[cfg(target_arch = "x86_64")] const SYS_GETTID: c_long = 186; #[cfg(target_arch = "arm")] const SYS_GETTID: c_long = 224; #[cfg(target_arch = "aarch64")] const SYS_GETTID: c_long = 178;
#[inline(always)] unsafe fn errno_ptr() -> *mut c_int { #[cfg(target_os = "android")] { __errno() } #[cfg(not(target_os = "android"))] { __errno_location() } }
#[inline(always)] unsafe fn resolve_next(slot: &AtomicPtr<c_void>, sym: &'static [u8], self_fn: *const c_void) -> *mut c_void {
    let p = slot.load(Ordering::Acquire); if !p.is_null() { return p; }
    #[cfg(target_os = "android")] let mut r = {
        let mut h = G_LIBC.load(Ordering::Acquire);
        if h.is_null() {
            h = dlopen(b"libc.so\0".as_ptr() as *const c_char, RTLD_NOLOAD | RTLD_LAZY);
            if h.is_null() { h = dlopen(b"libc.so\0".as_ptr() as *const c_char, RTLD_LAZY); }
            if !h.is_null() { G_LIBC.store(h, Ordering::Release); }
        }
        if !h.is_null() { dlsym(h, sym.as_ptr() as *const c_char) } else { std::ptr::null_mut() }
    };
    #[cfg(not(target_os = "android"))] let r = dlsym(RTLD_NEXT, sym.as_ptr() as *const c_char);
    #[cfg(target_os = "android")] if r.is_null() || r == self_fn as *mut c_void { r = dlsym(RTLD_NEXT, sym.as_ptr() as *const c_char); }
    if r == self_fn as *mut c_void { return std::ptr::null_mut(); }
    if !r.is_null() { slot.store(r, Ordering::Release); }
    r
}
fn mono_sec() -> i64 { let mut ts = Timespec { tv_sec: 0, tv_nsec: 0 }; if unsafe { clock_gettime(1, &mut ts) } == 0 { ts.tv_sec as i64 } else { 0 } }
pub fn is_blocked_telemetry_host(host: &str) -> bool {
    let h = host.trim_end_matches('.').as_bytes(); let n = h.len();
    if n < 13 { return false; }
    let list: &[&[u8]] = if h[n - 4..].eq_ignore_ascii_case(b".net") { &[b"dig.bdurl.net"] }
    else if n >= 14 && h[n - 4..].eq_ignore_ascii_case(b".com") {
        match h[n - 5].to_ascii_lowercase() {
            b's' => &[b"apmplus.volces.com"],
            b'i' => match h[n - 6].to_ascii_lowercase() { b'm' => &[b"xmpush.xiaomi.com"], b'p' => &[b"ads3-normal-hl.zijieapi.com", b"ads5-normal-hl.zijieapi.com"], _ => return false },
            b'g' => &[b"alog.umeng.com", b"push.umeng.com", b"ulogs.umeng.com", b"plbslog.umeng.com"],
            b'o' => &[b"ad.toutiao.com", b"dm.toutiao.com", b"pglstatp-toutiao.com", b"pangolin-sdk-toutiao.com"],
            b'k' if h[n - 11] == b'.' => match h[n - 12].to_ascii_lowercase() {
                b'g' => &[b"log.snssdk.com", b"extlog.snssdk.com"], b'q' => &[b"log-lq.snssdk.com"],
                b'l' => &[b"log-hl.snssdk.com"], b'n' => &[b"mon.snssdk.com"], _ => return false,
            },
            b'k' if h[n - 11].eq_ignore_ascii_case(&b'b') => &[b"toblog.ctobsnssdk.com", b"tobapplog.ctobsnssdk.com"],
            b'l' => &[b"log0-applog.fqnovel.com", b"log3-applog.fqnovel.com", b"log3-applog-hl.fqnovel.com", b"log5-applog-hl.fqnovel.com", b"rtlog3-applog-hl.fqnovel.com", b"rtlog5-applog-hl.fqnovel.com", b"mon3-misc-hl.fqnovel.com", b"mon11-misc-hl.fqnovel.com"],
            _ => return false,
        }
    } else { return false; };
    list.iter().any(|s| n >= s.len() && (n == s.len() || h[n - s.len() - 1] == b'.') && h[n - s.len()..].eq_ignore_ascii_case(s))
}
#[inline(always)] fn sw(hay: &[u8], n: &[u8]) -> bool { hay.len() >= n.len() && hay[..n.len()].eq_ignore_ascii_case(n) }
// Shared networking and general plugin workers can serve chapter downloads.
pub fn is_ad_worker(comm: &str) -> bool {
    const PREFIXES: &[&[u8]] = &[b"pangolin", b"ttad", b"tt_ad", b"tt-ad", b"openadsdk", b"adsdk",
        b"adplugin", b"ad-plugin", b"plugin-ad-", b"ttnet-log", b"ttnet_log", b"ttnet-metrics", b"gecko"];
    PREFIXES.iter().any(|p| sw(comm.as_bytes(), p))
}
pub fn match_thread_nice(comm: &str) -> Option<i32> {
    if is_ad_worker(comm) { return Some(19); }
    let b = comm.as_bytes(); if b.len() < 3 { return None; }
    let mut nice15 = false;
    for i in 0..b.len() {
        let r = &b[i..];
        match b[i].to_ascii_lowercase() {
            b'a' if sw(r, b"apm") || sw(r, b"accs") || sw(r, b"agoo") => return Some(19),
            b'c' if sw(r, b"csj") => return Some(19), b'h' if sw(r, b"hms") => return Some(19),
            b'n' if sw(r, b"npth") => return Some(19), b'r' if sw(r, b"report") => return Some(19),
            b'u' if sw(r, b"upload") || sw(r, b"umeng") => return Some(19),
            b'l' => if sw(r, b"luckydog") || sw(r, b"logreaper") { return Some(19); } else if sw(r, b"log_") || sw(r, b"looper_monitor") { nice15 = true; },
            b'm' => if sw(r, b"mipush") { return Some(19); } else if sw(r, b"metrics") || sw(r, b"monitorexec") { nice15 = true; },
            b'p' => if sw(r, b"pangle") { return Some(19); } else if sw(r, b"push_") { nice15 = true; },
            b'g' if sw(r, b"gecko") => nice15 = true, b't' if sw(r, b"tinker") || sw(r, b"tracker") || sw(r, b"turing") => nice15 = true,
            _ => {}
        }
    }
    if nice15 { Some(15) } else { None }
}
pub fn is_wal_or_log_path(path: &str) -> bool { path.ends_with("-wal") || ["/log/", "/logs/", "/apm/", "/npth/", "/umeng/", "applog", "ttnet_log"].iter().any(|p| path.contains(p)) }
// Zygote forks before setting the child's final process name. Cache by PID
// and leave transitional names and failed reads uncached.
fn classify_process(pid: i32, cmdline: &[u8]) -> i32 {
    match cmdline.split(|&b| b == 0).next().unwrap_or_default() {
        b"com.dragon.read" => pid,
        b"" | b"zygote" | b"zygote64" | b"<pre-initialized>" => 0,
        name if name.contains(&b'/') => 0,
        _ => -pid,
    }
}
fn is_fanqie_proc() -> bool {
    let pid = unsafe { getpid() };
    let cached = G_PROC_STATE.load(Ordering::Relaxed);
    if cached.abs() == pid { return cached == pid; }
    let Ok(cmdline) = fs::read("/proc/self/cmdline") else { return false };
    let state = classify_process(pid, &cmdline);
    G_PROC_STATE.store(state, Ordering::Relaxed);
    state == pid
}
fn classify_thread_cached(tid: i32) -> Option<i32> {
    if tid <= 0 || tid >= (1 << 24) { return None; }
    let slot = &G_TID_PRIO_CACHE[(tid as usize) & TID_CACHE_MASK]; let packed = slot.load(Ordering::Relaxed);
    if (packed >> 8) == (tid as u32) { return match (packed & 0xff) as u8 { 1 => Some(19), 2 => Some(15), _ => None }; }
    let res = fs::read_to_string(format!("/proc/self/task/{tid}/comm")).ok().and_then(|c| match_thread_nice(c.trim()));
    slot.store(((tid as u32) << 8) | match res { Some(19) => 1, Some(_) => 2, None => 3 }, Ordering::Relaxed); res
}
pub const STATUS_PATH: &str = "/data/data/com.dragon.read/cache/ttnet/vdfanqie_shim.status";
static DNS_HITS: AtomicU32 = AtomicU32::new(0);
static SYNC_HITS: AtomicU32 = AtomicU32::new(0);
static NICE_HITS: AtomicU32 = AtomicU32::new(0);
fn write_status(path: &str, pid: i32, mb: i32) {
    let tmp = format!("{path}.tmp.{pid}");
    let line = format!("pid={pid} font_cache_mb={mb} dns_hits={} sync_hits={} nice_hits={}\n",
        DNS_HITS.load(Ordering::Relaxed), SYNC_HITS.load(Ordering::Relaxed), NICE_HITS.load(Ordering::Relaxed));
    if fs::write(&tmp, line).and_then(|_| fs::rename(&tmp, path)).is_err() { let _ = fs::remove_file(tmp); }
}
fn fanqie_tick() {
    let now = mono_sec();
    if G_SKIA_TUNED.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
        let mb = std::env::var("VDFANQIE_FONT_CACHE_MB").ok().and_then(|s| s.parse::<c_int>().ok()).unwrap_or(8).clamp(4, 32);
        unsafe {
            let f = dlsym(std::ptr::null_mut(), b"_ZN10SkGraphics17SetFontCacheLimitEj\0".as_ptr() as *const c_char);
            if !f.is_null() { std::mem::transmute::<_, unsafe extern "C" fn(usize)>(f)(mb as usize * 1024 * 1024); }
            let c = dlsym(std::ptr::null_mut(), b"_ZN10SkGraphics22SetFontCacheCountLimitEi\0".as_ptr() as *const c_char);
            if !c.is_null() { std::mem::transmute::<_, unsafe extern "C" fn(c_int)>(c)(16384); }
        }
        G_SKIA_TUNED.store(mb, Ordering::Release);
    }
    let mb = G_SKIA_TUNED.load(Ordering::Acquire);
    if mb < 4 { return; }
    let prev = G_THR_LAST_SEC.load(Ordering::Relaxed);
    if (prev == -100 || now < prev || now - prev >= 5) && G_THR_LAST_SEC.compare_exchange(prev, now, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
        let pid = unsafe { getpid() };
        let custom = std::env::var("VDFANQIE_SHIM_STATUS").ok();
        write_status(custom.as_deref().unwrap_or(STATUS_PATH), pid, mb);
        if let Ok(entries) = fs::read_dir("/proc/self/task") {
            for tid in entries.flatten().filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok()) {
                if tid == pid { continue; }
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
        let mode = rd("/dev/kfb/fastio"); G_FASTIO_CACHED.store(mode, Ordering::Relaxed); G_FASTIO_LAST_SEC.store(now, Ordering::Relaxed); return mode;
    }
    G_FASTIO_CACHED.load(Ordering::Relaxed)
}
fn skip_sync(mode: i32, fanqie: bool, syncfs: bool, low_value: impl FnOnce() -> bool) -> bool {
    fanqie && (mode == 2 || (mode == 1 && !syncfs && low_value()))
}
unsafe fn hook_fd_sync(fd: c_int, is_syncfs: bool, slot: &AtomicPtr<c_void>, sym: &'static [u8], self_fn: *const c_void) -> c_int {
    let saved = *errno_ptr();
    let fanqie = is_fanqie_proc();
    let skip = skip_sync(if fanqie { fastio_mode() } else { 0 }, fanqie, is_syncfs, || {
        fs::read_link(format!("/proc/self/fd/{fd}")).ok()
            .and_then(|p| p.to_str().map(is_wal_or_log_path)).unwrap_or(false)
    });
    if skip {
        if fd < 0 || fcntl(fd, F_GETFD) < 0 { *errno_ptr() = EBADF; return -1; }
        SYNC_HITS.fetch_add(1, Ordering::Relaxed);
    }
    if fanqie && !is_syncfs { fanqie_tick(); }
    if skip { *errno_ptr() = saved; return 0; }
    let p = resolve_next(slot, sym, self_fn); if p.is_null() { *errno_ptr() = ENOSYS; return -1; } *errno_ptr() = saved;
    std::mem::transmute::<_, unsafe extern "C" fn(c_int) -> c_int>(p)(fd)
}
#[no_mangle] pub unsafe extern "C" fn setpriority(which: c_int, who: c_uint, mut prio: c_int) -> c_int {
    let saved = *errno_ptr();
    if which == PRIO_PROCESS && prio > 0 && is_fanqie_proc() {
        let tid = if who == 0 { syscall(SYS_GETTID) as i32 } else { who as i32 };
        if classify_thread_cached(tid).is_none() { NICE_HITS.fetch_add(1, Ordering::Relaxed); prio = 0; }
    }
    let p = resolve_next(&NEXT_SETPRIORITY, b"setpriority\0", setpriority as *const c_void);
    if p.is_null() { *errno_ptr() = ENOSYS; return -1; } *errno_ptr() = saved;
    std::mem::transmute::<_, unsafe extern "C" fn(c_int, c_uint, c_int) -> c_int>(p)(which, who, prio)
}
#[no_mangle] pub unsafe extern "C" fn getaddrinfo(node: *const c_char, service: *const c_char, hints: *const c_void, res: *mut *mut c_void) -> c_int {
    let saved = *errno_ptr();
    if !node.is_null() && is_fanqie_proc() { if let Ok(host) = CStr::from_ptr(node).to_str() { if is_blocked_telemetry_host(host) { DNS_HITS.fetch_add(1, Ordering::Relaxed); *errno_ptr() = saved; return EAI_NONAME; } } }
    let p = resolve_next(&NEXT_GETADDRINFO, b"getaddrinfo\0", getaddrinfo as *const c_void);
    if p.is_null() { *errno_ptr() = saved; return EAI_NONAME; } *errno_ptr() = saved;
    std::mem::transmute::<_, unsafe extern "C" fn(*const c_char, *const c_char, *const c_void, *mut *mut c_void) -> c_int>(p)(node, service, hints, res)
}
#[no_mangle] pub unsafe extern "C" fn fsync(fd: c_int) -> c_int { hook_fd_sync(fd, false, &NEXT_FSYNC, b"fsync\0", fsync as *const c_void) } #[no_mangle] pub unsafe extern "C" fn fdatasync(fd: c_int) -> c_int { hook_fd_sync(fd, false, &NEXT_FDATASYNC, b"fdatasync\0", fdatasync as *const c_void) } #[no_mangle] pub unsafe extern "C" fn syncfs(fd: c_int) -> c_int { hook_fd_sync(fd, true, &NEXT_SYNCFS, b"syncfs\0", syncfs as *const c_void) }
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn process_specialization_and_sync_scope() {
        for name in [b"zygote".as_slice(), b"zygote64", b"<pre-initialized>", b""] {
            assert_eq!(classify_process(11, name), 0);
        }
        assert_eq!(classify_process(11, b"com.dragon.read\0arg"), 11);
        assert_eq!(classify_process(12, b"com.dragon.read:push"), -12);
        for mode in 0..=2 {
            for syncfs in [false, true] {
                assert!(!skip_sync(mode, false, syncfs, || true));
                assert_eq!(skip_sync(mode, true, syncfs, || false), mode == 2);
                assert_eq!(skip_sync(mode, true, syncfs, || true), mode == 2 || (mode == 1 && !syncfs));
            }
        }
    }
    #[test] fn test_atomic_tid_cache_roundtrip() {
        G_TID_PRIO_CACHE[7 & TID_CACHE_MASK].store((7 << 8) | 1, Ordering::Relaxed); assert_eq!(classify_thread_cached(7), Some(19));
        G_TID_PRIO_CACHE[8 & TID_CACHE_MASK].store((8 << 8) | 3, Ordering::Relaxed); assert_eq!(classify_thread_cached(8), None);
    }
}

#[test]
fn status_retries_and_replaces_counters() {
    let dir = std::env::temp_dir().join(format!("fq-status-{}", std::process::id()));
    let path = dir.join("status");
    let save = || write_status(path.to_str().unwrap(), 77, 8);
    save();
    fs::create_dir_all(&dir).unwrap();
    save();
    assert!(fs::read_to_string(&path).unwrap().starts_with("pid=77 font_cache_mb=8 "));
    DNS_HITS.fetch_add(1, Ordering::Relaxed);
    save();
    assert!(fs::read_to_string(&path).unwrap().contains("dns_hits=1 sync_hits=0 nice_hits=0"));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    fs::remove_dir_all(dir).unwrap();
}
