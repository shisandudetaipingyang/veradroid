// SPDX-License-Identifier: GPL-3.0-or-later
use std::{collections::{HashMap, HashSet}, fs, path::{Path, PathBuf}, time::UNIX_EPOCH};
use crate::manifest::{is_noise_thread, is_parasite_subprocess, is_pushservice_process, is_ui_critical_thread, PACKAGE};
use crate::procfs::{read_dragon_threads, read_mem_snapshot, scan_android_procs, ThreadInfo};
use crate::sys::{fadvise_willneed, SysOps, IOPRIO_CLASS_BE, IOPRIO_CLASS_IDLE, SCHED_IDLE, SCHED_OTHER, SIGCONT, SIGKILL, SIGSTOP};
#[derive(Debug, Clone)]
pub struct GuardConfig {
    pub proc_root: PathBuf, pub work_dir: PathBuf, pub tick_ms: u64, pub touch_sprint_ms: i64,
    pub low_mem_kb: u64, pub emerg_mem_kb: u64, pub pgmajfault_spike: u64, pub parasite_max_kills: u32,
    pub excludes: HashSet<String>,
}
impl Default for GuardConfig { fn default() -> Self { Self { proc_root: "/proc".into(), work_dir: "/dev/shm/veradroid".into(), tick_ms: 250, touch_sprint_ms: 600, low_mem_kb: 48_000, emerg_mem_kb: 24_000, pgmajfault_spike: 64, parasite_max_kills: 3, excludes: HashSet::new() } } }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ThreadRole { UiCritical { nice: i32 }, Noise }
#[derive(Debug, Clone)]
pub struct SupBudget { burst: u32, last_restart_ms: Option<i64>, cooldown_until_ms: i64 }
impl Default for SupBudget { fn default() -> Self { Self::new() } }
impl SupBudget {
    pub fn new() -> Self { Self { burst: 0, last_restart_ms: None, cooldown_until_ms: i64::MIN } }
    pub fn allow(&mut self, now_ms: i64) -> bool {
        if now_ms < self.cooldown_until_ms { return false; }
        if self.last_restart_ms.is_none_or(|p| now_ms.saturating_sub(p) >= 120_000) { self.burst = 0; }
        self.last_restart_ms = Some(now_ms); self.burst += 1;
        if self.burst >= 3 { self.cooldown_until_ms = now_ms.saturating_add(30_000); self.burst = 0; }
        true
    }
}
#[derive(Debug, Default)]
pub struct GuardState {
    boosted_threads: HashMap<i32, (i32, ThreadRole)>, frozen_pids: HashSet<i32>, seen_stopped: HashSet<i32>, demoted_parasites: HashSet<i32>,
    prev_pgmajfault: Option<u64>, fg_since_ms: Option<i64>, last_compact_hint_ms: Option<i64>, pub compact_hints: u64,
    cached_dragon_pid: Option<i32>, last_full_scan_ms: Option<i64>, last_thread_scan_ms: Option<i64>, prev_touch_sprint: bool,
}
#[derive(Debug, Default, Clone)]
pub struct TickStats { pub fanqie_fg: bool, pub touch_sprint: bool, pub mem_avail_kb: u64, pub pgmajfault_delta: u64, pub boosted_count: usize, pub frozen_count: usize }
pub fn is_protected_pkg(pkg: &str, excludes: &HashSet<String>) -> bool {
    let base = pkg.split(':').next().unwrap_or(pkg);
    base == PACKAGE || base == "android" || base.starts_with("android.") || base.starts_with("com.android.") || base.starts_with("com.veradroid.") || excludes.contains(base) || excludes.contains(pkg)
}
fn mtime_recent(p: &Path, sprint_ms: i64) -> bool {
    let Ok(Ok(mt)) = fs::metadata(p).map(|m| m.modified()) else { return false };
    if let Ok(el) = mt.elapsed() { el.as_millis() <= sprint_ms.max(0) as u128 } else { let _ = mt.duration_since(UNIX_EPOCH); false }
}
fn is_touch_sprint(work_dir: &Path, now_ms: i64, sprint_ms: i64) -> bool {
    if mtime_recent(&work_dir.join("kfb/lasttouch"), sprint_ms) { return true; }
    if let Ok(bytes) = fs::read(work_dir.join("kfb/touch_ts")) {
        return bytes.get(..8).and_then(|b| <[u8; 8]>::try_from(b).ok()).and_then(|a| i64::try_from(u64::from_le_bytes(a)).ok())
            .is_some_and(|ts| ts <= now_ms && now_ms.saturating_sub(ts) <= sprint_ms);
    }
    ["touch_ts", "last_input_ms"].iter().any(|name| {
        let p = work_dir.join(name);
        fs::read_to_string(&p).ok().and_then(|s| s.trim().parse::<i64>().ok()).is_some_and(|ts| ts <= now_ms && now_ms.saturating_sub(ts) <= sprint_ms) || mtime_recent(&p, sprint_ms)
    })
}
fn is_vdmemd_active(work_dir: &Path, proc_root: &Path) -> bool {
    fs::read_to_string(work_dir.join("vdmemd.pid")).ok().and_then(|s| s.trim().parse::<i32>().ok()).is_some_and(|pid| pid > 0 && proc_root.join(pid.to_string()).exists())
}
impl GuardState {
    pub fn new() -> Self { Self::default() }
    pub fn restore_all_threads(&mut self, ops: &mut dyn SysOps) { for (tid, (orig, _)) in self.boosted_threads.drain() { ops.set_sched(tid, SCHED_OTHER); ops.set_nice(tid, orig); ops.set_ioprio(tid, IOPRIO_CLASS_BE, 4); } }
    pub fn shutdown(&mut self, ops: &mut dyn SysOps) { self.restore_all_threads(ops); for pid in self.frozen_pids.drain() { ops.send_signal(pid, SIGCONT); } }
    fn apply_dragon_threads(&mut self, pid: i32, threads: &[ThreadInfo], target_nice: i32, ops: &mut dyn SysOps) {
        let mut active = HashSet::with_capacity(threads.len());
        for th in threads {
            if is_ui_critical_thread(pid, th.tid, &th.comm) {
                active.insert(th.tid);
                if !matches!(self.boosted_threads.get(&th.tid), Some((_, ThreadRole::UiCritical { nice })) if *nice == target_nice) {
                    let orig = self.boosted_threads.get(&th.tid).map_or(th.nice, |(o, _)| *o);
                    ops.set_sched(th.tid, SCHED_OTHER); ops.set_nice(th.tid, target_nice); ops.set_ioprio(th.tid, IOPRIO_CLASS_BE, 0);
                    self.boosted_threads.insert(th.tid, (orig, ThreadRole::UiCritical { nice: target_nice }));
                }
            } else if is_noise_thread(&th.comm) {
                active.insert(th.tid);
                if !self.boosted_threads.contains_key(&th.tid) {
                    ops.set_sched(th.tid, SCHED_OTHER); ops.set_nice(th.tid, 19); ops.set_ioprio(th.tid, IOPRIO_CLASS_IDLE, 0);
                    self.boosted_threads.insert(th.tid, (th.nice, ThreadRole::Noise));
                }
            }
        }
        self.boosted_threads.retain(|tid, _| active.contains(tid));
    }
    fn maybe_compact_hint(&mut self, fg: bool, sprint: bool, now_ms: i64) {
        if fg && !sprint && self.fg_since_ms.is_some_and(|s| now_ms.saturating_sub(s) >= 5_000) && self.last_compact_hint_ms.is_none_or(|p| now_ms.saturating_sub(p) >= 180_000) {
            self.last_compact_hint_ms = Some(now_ms); self.compact_hints += 1;
        }
    }
    pub fn tick(&mut self, cfg: &GuardConfig, now_ms: i64, ops: &mut dyn SysOps) -> TickStats {
        let mem = read_mem_snapshot(&cfg.proc_root);
        let pgmaj_delta = self.prev_pgmajfault.map_or(0, |p| mem.pgmajfault.saturating_sub(p));
        self.prev_pgmajfault = Some(mem.pgmajfault);
        let (touch_sprint, vdmemd_active) = (is_touch_sprint(&cfg.work_dir, now_ms, cfg.touch_sprint_ms), is_vdmemd_active(&cfg.work_dir, &cfg.proc_root));
        let (under_low, under_emerg, thrashing) = (mem.mem_available_kb > 0 && mem.mem_available_kb < cfg.low_mem_kb, mem.mem_available_kb > 0 && mem.mem_available_kb < cfg.emerg_mem_kb, pgmaj_delta >= cfg.pgmajfault_spike);
        let fg_pkg = ["kfb/fg", "appprof.pkg"].iter().find_map(|name| {
            fs::read_to_string(cfg.work_dir.join(name)).ok()
                .map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
        });
        let is_real_proc = cfg.proc_root == Path::new("/proc");
        if is_real_proc && fg_pkg.as_deref().is_some_and(|s| s != PACKAGE) && vdmemd_active && self.last_full_scan_ms.is_some_and(|t| now_ms.saturating_sub(t) < 3_000) {
            if !self.boosted_threads.is_empty() { self.restore_all_threads(ops); }
            self.fg_since_ms = None; self.prev_touch_sprint = touch_sprint;
            return TickStats { fanqie_fg: false, touch_sprint, mem_avail_kb: mem.mem_available_kb, pgmajfault_delta: pgmaj_delta, boosted_count: 0, frozen_count: self.frozen_pids.len() };
        }
        let need_full_scan = !is_real_proc || self.last_full_scan_ms.is_none_or(|t| now_ms.saturating_sub(t) >= 2_000)
            || (fg_pkg.as_deref() == Some(PACKAGE) && self.cached_dragon_pid.is_none()) || (!vdmemd_active && (under_low || thrashing));
        if !need_full_scan && fg_pkg.as_deref() == Some(PACKAGE) {
            if let Some(dpid) = self.cached_dragon_pid {
                self.fg_since_ms.get_or_insert(now_ms);
                let target_nice = if touch_sprint { -10 } else { -8 };
                if touch_sprint != self.prev_touch_sprint {
                    for (&tid, (_, role)) in &mut self.boosted_threads {
                        if let ThreadRole::UiCritical { nice } = role { if *nice != target_nice { ops.set_nice(tid, target_nice); *nice = target_nice; } }
                    }
                }
                if self.last_thread_scan_ms.is_none_or(|t| now_ms.saturating_sub(t) >= 1_500) {
                    if let Some(threads) = read_dragon_threads(&cfg.proc_root, dpid) { self.apply_dragon_threads(dpid, &threads, target_nice, ops); self.last_thread_scan_ms = Some(now_ms); }
                    else { self.cached_dragon_pid = None; }
                }
                self.maybe_compact_hint(true, touch_sprint, now_ms); self.prev_touch_sprint = touch_sprint;
                return TickStats { fanqie_fg: true, touch_sprint, mem_avail_kb: mem.mem_available_kb, pgmajfault_delta: pgmaj_delta, boosted_count: self.boosted_threads.len(), frozen_count: self.frozen_pids.len() };
            }
        }
        let procs = scan_android_procs(&cfg.proc_root, true);
        self.last_full_scan_ms = Some(now_ms); self.last_thread_scan_ms = Some(now_ms);
        self.cached_dragon_pid = procs.iter().find(|p| p.cmdline == PACKAGE).map(|p| p.pid);
        self.prev_touch_sprint = touch_sprint;
        let fanqie_fg = fg_pkg.as_deref().map_or_else(
            || procs.iter().any(|p| p.cmdline == PACKAGE && p.oom_score_adj <= 100),
            |pkg| pkg == PACKAGE,
        );
        let alive: HashSet<i32> = procs.iter().map(|p| p.pid).collect();
        self.frozen_pids.retain(|pid| alive.contains(pid)); self.seen_stopped.retain(|pid| alive.contains(pid)); self.demoted_parasites.retain(|pid| alive.contains(pid));
        if fanqie_fg {
            self.fg_since_ms.get_or_insert(now_ms);
            let target_nice = if touch_sprint { -10 } else { -8 };
            if let Some(p) = procs.iter().find(|p| p.cmdline == PACKAGE) { self.apply_dragon_threads(p.pid, &p.threads, target_nice, ops); } else { self.boosted_threads.clear(); }
        } else { self.fg_since_ms = None; self.restore_all_threads(ops); }
        for p in procs.iter().filter(|p| is_parasite_subprocess(&p.cmdline)) {
            if self.demoted_parasites.insert(p.pid) { ops.set_sched(p.pid, SCHED_IDLE); ops.set_ioprio(p.pid, IOPRIO_CLASS_IDLE, 0); }
            if p.state == 'T' { self.seen_stopped.insert(p.pid); } else if self.seen_stopped.remove(&p.pid) { self.frozen_pids.remove(&p.pid); }
            if !is_pushservice_process(&p.cmdline) && p.state != 'T' && !self.frozen_pids.contains(&p.pid) && ops.send_signal(p.pid, SIGSTOP) { self.frozen_pids.insert(p.pid); }
        }
        let to_thaw: Vec<i32> = procs.iter().filter(|p| self.frozen_pids.contains(&p.pid) && !is_parasite_subprocess(&p.cmdline) && (p.oom_score_adj < 900 || is_protected_pkg(&p.cmdline, &cfg.excludes))).map(|p| p.pid).collect();
        for pid in to_thaw { if ops.send_signal(pid, SIGCONT) { self.frozen_pids.remove(&pid); } }
        self.maybe_compact_hint(fanqie_fg, touch_sprint, now_ms);
        if !vdmemd_active && (under_low || thrashing) {
            for p in &procs {
                if p.oom_score_adj >= 900 && p.state != 'T' && !is_protected_pkg(&p.cmdline, &cfg.excludes) && !self.frozen_pids.contains(&p.pid) && ops.send_signal(p.pid, SIGSTOP) { self.frozen_pids.insert(p.pid); }
            }
        }
        if !vdmemd_active && under_emerg && thrashing {
            if let Some(v) = procs.iter().filter(|p| p.oom_score_adj >= 500 && !is_protected_pkg(&p.cmdline, &cfg.excludes)).max_by_key(|p| (p.oom_score_adj, p.rss_kb)) {
                ops.send_signal(v.pid, SIGKILL); self.frozen_pids.remove(&v.pid);
            }
        }
        TickStats { fanqie_fg, touch_sprint, mem_avail_kb: mem.mem_available_kb, pgmajfault_delta: pgmaj_delta, boosted_count: self.boosted_threads.len(), frozen_count: self.frozen_pids.len() }
    }
}

pub fn prefault_fanqie(app_dir: &Path) -> usize {
    let mut n = ["oat/arm/base.odex", "oat/arm/base.art", "base.apk"].iter().filter(|r| {
        let p = app_dir.join(r);
        p.metadata().is_ok_and(|m| m.len() <= 96 * 1024 * 1024) && fadvise_willneed(&p)
    }).count();
    if let Ok(rd) = fs::read_dir(app_dir.join("lib/arm")) { for e in rd.flatten() { if e.path().extension().is_some_and(|x| x == "so") && fadvise_willneed(&e.path()) { n += 1; } } }
    n
}
