// SPDX-License-Identifier: GPL-3.0-or-later
use std::{collections::{HashMap, HashSet}, fs, path::{Path, PathBuf}, time::UNIX_EPOCH};
use crate::manifest::{is_noise_thread, is_parasite_subprocess, is_ui_critical_thread, PACKAGE};
use crate::procfs::{read_dragon_threads, read_mem_snapshot, scan_android_procs, ProcInfo, ThreadInfo};
use crate::sys::{SysOps, IOPRIO_CLASS_BE, IOPRIO_CLASS_IDLE, SCHED_IDLE, SCHED_OTHER, SIGCONT, SIGKILL, SIGSTOP};
#[derive(Debug, Clone)]
pub struct GuardConfig {
    pub proc_root: PathBuf, pub work_dir: PathBuf, pub tick_ms: u64, pub touch_sprint_ms: i64,
    pub low_mem_kb: u64, pub emerg_mem_kb: u64, pub pgmajfault_spike: u64, pub parasite_max_kills: u32,
    pub excludes: HashSet<String>,
}
impl Default for GuardConfig {
    fn default() -> Self {
        Self {
            proc_root: PathBuf::from("/proc"), work_dir: PathBuf::from("/dev/shm/veradroid"),
            tick_ms: 250, touch_sprint_ms: 600, low_mem_kb: 48_000, emerg_mem_kb: 24_000,
            pgmajfault_spike: 64, parasite_max_kills: 3, excludes: HashSet::new(),
        }
    }
}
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
        self.last_restart_ms = Some(now_ms);
        self.burst += 1;
        if self.burst >= 3 { self.cooldown_until_ms = now_ms.saturating_add(30_000); self.burst = 0; }
        true
    }
}
#[derive(Debug, Default)]
pub struct GuardState {
    boosted_threads: HashMap<i32, (i32, ThreadRole)>,
    frozen_pids: HashSet<i32>,
    parasite_kills: HashMap<String, u32>,
    demoted_parasites: HashSet<i32>,
    prev_pgmajfault: Option<u64>,
    fg_since_ms: Option<i64>,
    last_compact_hint_ms: Option<i64>,
    pub compact_hints: u64,
    cached_dragon_pid: Option<i32>,
    last_full_scan_ms: Option<i64>,
    last_thread_scan_ms: Option<i64>,
    prev_touch_sprint: bool,
}
#[derive(Debug, Default, Clone)]
pub struct TickStats {
    pub fanqie_fg: bool, pub touch_sprint: bool, pub mem_avail_kb: u64,
    pub pgmajfault_delta: u64, pub boosted_count: usize, pub frozen_count: usize,
}
pub fn is_protected_pkg(pkg: &str, excludes: &HashSet<String>) -> bool {
    let base = pkg.split(":").next().unwrap_or(pkg);
    base == PACKAGE || base == "android" || base.starts_with("android.")
        || base.starts_with("com.android.") || base.starts_with("com.veradroid.")
        || excludes.contains(base) || excludes.contains(pkg)
}
fn is_touch_sprint(work_dir: &Path, now_ms: i64, sprint_ms: i64) -> bool {
    let lasttouch = work_dir.join("kfb/lasttouch");
    if let Ok(Ok(mtime)) = fs::metadata(&lasttouch).map(|m| m.modified()) {
        if let Ok(el) = mtime.elapsed() {
            if el.as_millis() <= sprint_ms.max(0) as u128 { return true; }
        }
    }
    let kfb = work_dir.join("kfb/touch_ts");
    if let Ok(bytes) = fs::read(&kfb) {
        if let Some(arr) = bytes.get(..8).and_then(|b| <[u8; 8]>::try_from(b).ok()) {
            if let Ok(ts) = i64::try_from(u64::from_le_bytes(arr)) {
                return ts <= now_ms && now_ms.saturating_sub(ts) <= sprint_ms;
            }
        }
        return false;
    }
    for name in ["touch_ts", "last_input_ms"] {
        let p = work_dir.join(name);
        if let Ok(ts) = fs::read_to_string(&p).and_then(|s| s.trim().parse::<i64>().map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))) {
            if ts <= now_ms && now_ms.saturating_sub(ts) <= sprint_ms { return true; }
        }
        if let Ok(Ok(mtime)) = fs::metadata(&p).map(|m| m.modified()) {
            if let Ok(el) = mtime.elapsed() {
                if el.as_millis() <= sprint_ms.max(0) as u128 { return true; }
            } else { let _ = mtime.duration_since(UNIX_EPOCH); }
        }
    }
    false
}

fn is_vdmemd_active(work_dir: &Path, proc_root: &Path) -> bool {
    fs::read_to_string(work_dir.join("vdmemd.pid")).ok()
        .and_then(|s| s.trim().parse::<i32>().ok())
        .is_some_and(|pid| pid > 0 && proc_root.join(pid.to_string()).exists())
}
fn is_fanqie_foreground(work_dir: &Path, procs: &[ProcInfo]) -> bool {
    fs::read_to_string(work_dir.join("appprof.pkg")).is_ok_and(|s| s.trim() == PACKAGE)
        || procs.iter().any(|p| p.cmdline == PACKAGE && p.oom_score_adj <= 100)
}
impl GuardState {
    pub fn new() -> Self { Self::default() }
    fn apply_dragon_threads(&mut self, pid: i32, threads: &[ThreadInfo], target_nice: i32, ops: &mut dyn SysOps) {
        let mut active = HashSet::new();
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
                    ops.set_sched(th.tid, SCHED_OTHER); ops.set_nice(th.tid, 15); ops.set_ioprio(th.tid, IOPRIO_CLASS_IDLE, 0);
                    self.boosted_threads.insert(th.tid, (th.nice, ThreadRole::Noise));
                }
            }
        }
        self.boosted_threads.retain(|tid, _| active.contains(tid));
    }

    pub fn tick(&mut self, cfg: &GuardConfig, now_ms: i64, ops: &mut dyn SysOps) -> TickStats {
        let mem = read_mem_snapshot(&cfg.proc_root);
        let pgmaj_delta = self.prev_pgmajfault.map_or(0, |p| mem.pgmajfault.saturating_sub(p));
        self.prev_pgmajfault = Some(mem.pgmajfault);
        let touch_sprint = is_touch_sprint(&cfg.work_dir, now_ms, cfg.touch_sprint_ms);
        let vdmemd_active = is_vdmemd_active(&cfg.work_dir, &cfg.proc_root);
        let under_low = mem.mem_available_kb > 0 && mem.mem_available_kb < cfg.low_mem_kb;
        let under_emerg = mem.mem_available_kb > 0 && mem.mem_available_kb < cfg.emerg_mem_kb;
        let thrashing = pgmaj_delta >= cfg.pgmajfault_spike;

        let fg_pkg = fs::read_to_string(cfg.work_dir.join("kfb/fg")).ok()
            .or_else(|| fs::read_to_string(cfg.work_dir.join("appprof.pkg")).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let is_real_proc = cfg.proc_root == Path::new("/proc");
        if is_real_proc
            && fg_pkg.as_deref().is_some_and(|s| s != PACKAGE)
            && vdmemd_active
            && self.last_full_scan_ms.is_some_and(|t| now_ms.saturating_sub(t) < 3_000)
        {
            if !self.boosted_threads.is_empty() {
                self.restore_all_threads(ops);
            }
            self.fg_since_ms = None;
            self.prev_touch_sprint = touch_sprint;
            return TickStats {
                fanqie_fg: false, touch_sprint, mem_avail_kb: mem.mem_available_kb,
                pgmajfault_delta: pgmaj_delta, boosted_count: 0, frozen_count: self.frozen_pids.len(),
            };
        }

        let need_full_scan = !is_real_proc
            || self.last_full_scan_ms.is_none_or(|t| now_ms.saturating_sub(t) >= 2_000)
            || (fg_pkg.as_deref() == Some(PACKAGE) && self.cached_dragon_pid.is_none())
            || (!vdmemd_active && (under_low || thrashing));

        if !need_full_scan && fg_pkg.as_deref() == Some(PACKAGE) {
            if let Some(dpid) = self.cached_dragon_pid {
                self.fg_since_ms.get_or_insert(now_ms);
                let target_nice = if touch_sprint { -10 } else { -8 };
                if touch_sprint != self.prev_touch_sprint {
                    for (&tid, (_, role)) in &mut self.boosted_threads {
                        if let ThreadRole::UiCritical { nice } = role {
                            if *nice != target_nice {
                                ops.set_nice(tid, target_nice);
                                *nice = target_nice;
                            }
                        }
                    }
                }
                if self.last_thread_scan_ms.is_none_or(|t| now_ms.saturating_sub(t) >= 1_500) {
                    if let Some(threads) = read_dragon_threads(&cfg.proc_root, dpid) {
                        self.apply_dragon_threads(dpid, &threads, target_nice, ops);
                        self.last_thread_scan_ms = Some(now_ms);
                    } else {
                        self.cached_dragon_pid = None;
                    }
                }
                if !touch_sprint && self.fg_since_ms.is_some_and(|s| now_ms.saturating_sub(s) >= 5_000)
                    && self.last_compact_hint_ms.is_none_or(|p| now_ms.saturating_sub(p) >= 180_000)
                {
                    self.last_compact_hint_ms = Some(now_ms);
                    self.compact_hints += 1;
                }
                self.prev_touch_sprint = touch_sprint;
                return TickStats {
                    fanqie_fg: true, touch_sprint, mem_avail_kb: mem.mem_available_kb,
                    pgmajfault_delta: pgmaj_delta, boosted_count: self.boosted_threads.len(), frozen_count: self.frozen_pids.len(),
                };
            }
        }

        let procs = scan_android_procs(&cfg.proc_root, true);
        self.last_full_scan_ms = Some(now_ms);
        self.last_thread_scan_ms = Some(now_ms);
        self.cached_dragon_pid = procs.iter().find(|p| p.cmdline == PACKAGE).map(|p| p.pid);
        self.prev_touch_sprint = touch_sprint;
        let fanqie_fg = is_fanqie_foreground(&cfg.work_dir, &procs);
        let alive: HashSet<i32> = procs.iter().map(|p| p.pid).collect();
        self.frozen_pids.retain(|pid| alive.contains(pid));
        self.demoted_parasites.retain(|pid| alive.contains(pid));
        if fanqie_fg {
            self.fg_since_ms.get_or_insert(now_ms);
            let target_nice = if touch_sprint { -10 } else { -8 };
            if let Some(p) = procs.iter().find(|p| p.cmdline == PACKAGE) {
                self.apply_dragon_threads(p.pid, &p.threads, target_nice, ops);
            } else {
                self.boosted_threads.clear();
            }
        } else {
            self.fg_since_ms = None;
            self.restore_all_threads(ops);
        }
        for p in procs.iter().filter(|p| is_parasite_subprocess(&p.cmdline)) {
            if self.demoted_parasites.insert(p.pid) {
                ops.set_sched(p.pid, SCHED_IDLE); ops.set_ioprio(p.pid, IOPRIO_CLASS_IDLE, 0);
            }
            if p.oom_score_adj >= 900 {
                let kills = self.parasite_kills.get(&p.cmdline).copied().unwrap_or(0);
                if kills < cfg.parasite_max_kills {
                    if ops.send_signal(p.pid, SIGKILL) { self.parasite_kills.insert(p.cmdline.clone(), kills + 1); }
                } else if p.state != 'T' && !self.frozen_pids.contains(&p.pid) && ops.send_signal(p.pid, SIGSTOP) {
                    self.frozen_pids.insert(p.pid);
                }
            }
        }
        let to_thaw: Vec<i32> = procs.iter()
            .filter(|p| self.frozen_pids.contains(&p.pid) && !is_parasite_subprocess(&p.cmdline)
                && (p.oom_score_adj < 900 || is_protected_pkg(&p.cmdline, &cfg.excludes)))
            .map(|p| p.pid).collect();
        for pid in to_thaw { if ops.send_signal(pid, SIGCONT) { self.frozen_pids.remove(&pid); } }
        if fanqie_fg && !touch_sprint && self.fg_since_ms.is_some_and(|s| now_ms.saturating_sub(s) >= 5_000)
            && self.last_compact_hint_ms.is_none_or(|p| now_ms.saturating_sub(p) >= 180_000)
        {
            self.last_compact_hint_ms = Some(now_ms);
            self.compact_hints += 1;
        }
        if !vdmemd_active && (under_low || thrashing) {
            for p in &procs {
                if p.oom_score_adj >= 900 && p.state != 'T' && !is_protected_pkg(&p.cmdline, &cfg.excludes)
                    && !self.frozen_pids.contains(&p.pid) && ops.send_signal(p.pid, SIGSTOP) {
                    self.frozen_pids.insert(p.pid);
                }
            }
        }
        if !vdmemd_active && under_emerg && thrashing {
            if let Some(v) = procs.iter().filter(|p| p.oom_score_adj >= 500 && !is_protected_pkg(&p.cmdline, &cfg.excludes))
                .max_by_key(|p| (p.oom_score_adj, p.rss_kb)) {
                ops.send_signal(v.pid, SIGKILL);
                self.frozen_pids.remove(&v.pid);
            }
        }
        TickStats {
            fanqie_fg, touch_sprint, mem_avail_kb: mem.mem_available_kb,
            pgmajfault_delta: pgmaj_delta, boosted_count: self.boosted_threads.len(), frozen_count: self.frozen_pids.len(),
        }
    }
    fn restore_all_threads(&mut self, ops: &mut dyn SysOps) {
        for (tid, (orig, _)) in self.boosted_threads.drain() {
            ops.set_sched(tid, SCHED_OTHER); ops.set_nice(tid, orig); ops.set_ioprio(tid, IOPRIO_CLASS_BE, 4);
        }
    }
    pub fn shutdown(&mut self, ops: &mut dyn SysOps) {
        for pid in self.frozen_pids.drain() { ops.send_signal(pid, SIGCONT); }
        self.restore_all_threads(ops);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[derive(Default)]
    struct MockOps {
        nice_calls: Vec<(i32, i32)>,
        sched_calls: Vec<(i32, i32)>,
        ioprio_calls: Vec<(i32, i32, i32)>,
        signals: Vec<(i32, i32)>,
    }

    impl SysOps for MockOps {
        fn set_nice(&mut self, tid: i32, nice: i32) -> bool {
            self.nice_calls.push((tid, nice));
            true
        }
        fn set_sched(&mut self, tid: i32, policy: i32) -> bool {
            self.sched_calls.push((tid, policy));
            true
        }
        fn set_ioprio(&mut self, tid: i32, class: i32, data: i32) -> bool {
            self.ioprio_calls.push((tid, class, data));
            true
        }
        fn send_signal(&mut self, pid: i32, sig: i32) -> bool {
            self.signals.push((pid, sig));
            true
        }
    }

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let ns = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let p = std::env::temp_dir().join(format!("vdfanqie_test_{tag}_{ns}"));
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_proc(
        proc_root: &PathBuf,
        pid: i32,
        uid: u32,
        cmd: &str,
        adj: i32,
        state: char,
        rss_kb: u64,
        threads: &[(i32, &str, i32)],
    ) {
        let p = proc_root.join(pid.to_string());
        fs::create_dir_all(p.join("task")).unwrap();
        fs::write(p.join("status"), format!("Name:\tapp\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\nVmRSS:\t{rss_kb} kB\n")).unwrap();
        fs::write(p.join("cmdline"), format!("{cmd}\0")).unwrap();
        fs::write(p.join("oom_score_adj"), format!("{adj}\n")).unwrap();
        fs::write(p.join("stat"), format!("{pid} (app) {state} 1 1 1 0 -1 0 0 0 0 0 0 0 0 20 0 1 0 1 0 0\n")).unwrap();
        for (tid, comm, nice) in threads {
            let tp = p.join("task").join(tid.to_string());
            fs::create_dir_all(&tp).unwrap();
            fs::write(tp.join("comm"), format!("{comm}\n")).unwrap();
            fs::write(tp.join("stat"), format!("{tid} ({comm}) R 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 {nice} 1 0 1 0 0\n")).unwrap();
        }
    }

    fn write_mem(proc_root: &PathBuf, avail_kb: u64, pgmajfault: u64) {
        fs::write(
            proc_root.join("meminfo"),
            format!("MemTotal: 524288 kB\nMemAvailable: {avail_kb} kB\nSwapTotal: 262144 kB\nSwapFree: 200000 kB\n"),
        ).unwrap();
        fs::write(proc_root.join("vmstat"), format!("pgmajfault {pgmajfault}\n")).unwrap();
    }

    #[test]
    fn test_ui_boost_touch_sprint_and_noise_throttle() {
        let tmp = TempDir::new("qos");
        let proc_root = tmp.0.join("proc");
        let work_dir = tmp.0.join("work");
        fs::create_dir_all(&proc_root).unwrap();
        fs::create_dir_all(&work_dir).unwrap();

        write_mem(&proc_root, 120_000, 100);
        write_proc(
            &proc_root,
            1000,
            10123,
            "com.dragon.read",
            0,
            'R',
            180_000,
            &[
                (1000, "com.dragon.read", 0),
                (1001, "RenderThread", 0),
                (1002, "apm_upload", 0),
            ],
        );

        let cfg = GuardConfig {
            proc_root: proc_root.clone(),
            work_dir: work_dir.clone(),
            ..Default::default()
        };
        let mut st = GuardState::new();
        let mut ops = MockOps::default();

        let stats = st.tick(&cfg, 10_000, &mut ops);
        assert!(stats.fanqie_fg);
        assert!(!stats.touch_sprint);
        assert!(ops.nice_calls.contains(&(1000, -8)));
        assert!(ops.nice_calls.contains(&(1001, -8)));
        assert!(ops.nice_calls.contains(&(1002, 15)));
        assert!(ops.sched_calls.contains(&(1002, SCHED_OTHER)));

        // Trigger touch sprint via real 8-byte binary kfb/touch_ts
        ops.nice_calls.clear();
        fs::create_dir_all(&proc_root).unwrap();
        fs::create_dir_all(work_dir.join("kfb")).unwrap();
        fs::write(work_dir.join("kfb/touch_ts"), &10_100u64.to_le_bytes()).unwrap();
        let stats2 = st.tick(&cfg, 10_250, &mut ops);
        assert!(stats2.touch_sprint);
        assert!(ops.nice_calls.contains(&(1000, -10)));
        assert!(ops.nice_calls.contains(&(1001, -10)));

        // Shutdown restores original nice (0)
        ops.nice_calls.clear();
        st.shutdown(&mut ops);
        assert!(ops.nice_calls.contains(&(1000, 0)));
        assert!(ops.nice_calls.contains(&(1001, 0)));
        assert!(ops.nice_calls.contains(&(1002, 0)));
    }

    #[test]
    fn test_parasite_kill_cap_switches_to_sigstop() {
        let tmp = TempDir::new("parasite");
        let proc_root = tmp.0.join("proc");
        let work_dir = tmp.0.join("work");
        fs::create_dir_all(&proc_root).unwrap();
        fs::create_dir_all(&work_dir).unwrap();

        write_mem(&proc_root, 120_000, 100);
        write_proc(&proc_root, 2000, 10123, "com.dragon.read:push", 900, 'S', 40_000, &[]);
        write_proc(&proc_root, 2001, 10123, "com.dragon.read:pushservice", 200, 'S', 30_000, &[]);

        let cfg = GuardConfig {
            proc_root: proc_root.clone(),
            work_dir,
            parasite_max_kills: 2,
            ..Default::default()
        };
        let mut st = GuardState::new();
        let mut ops = MockOps::default();

        st.tick(&cfg, 1000, &mut ops);
        st.tick(&cfg, 1250, &mut ops);
        st.tick(&cfg, 1500, &mut ops);
        assert_eq!(
            ops.signals,
            vec![(2000, SIGKILL), (2000, SIGKILL), (2000, SIGSTOP)]
        );

        ops.signals.clear();
        st.shutdown(&mut ops);
        assert_eq!(ops.signals, vec![(2000, SIGCONT)]);
    }

    #[test]
    fn test_3level_swap_thrashing_freeze_and_emerg_kill() {
        let tmp = TempDir::new("mem");
        let proc_root = tmp.0.join("proc");
        let work_dir = tmp.0.join("work");
        fs::create_dir_all(&proc_root).unwrap();
        fs::create_dir_all(&work_dir).unwrap();

        write_mem(&proc_root, 40_000, 100);
        write_proc(&proc_root, 1000, 10123, "com.dragon.read", 0, 'R', 180_000, &[]);
        write_proc(&proc_root, 3001, 10124, "com.other.cached", 900, 'S', 60_000, &[]);
        write_proc(&proc_root, 3002, 10125, "com.other.prev", 700, 'S', 90_000, &[]);

        let cfg = GuardConfig {
            proc_root: proc_root.clone(),
            work_dir,
            ..Default::default()
        };
        let mut st = GuardState::new();
        let mut ops = MockOps::default();

        // Low mem freezes cached 900 but keeps prev 700 and com.dragon.read untouched
        st.tick(&cfg, 1000, &mut ops);
        assert_eq!(ops.signals, vec![(3001, SIGSTOP)]);

        // Emergency mem + pgmajfault spike kills highest adj (3001)
        ops.signals.clear();
        write_mem(&proc_root, 18_000, 200);
        st.tick(&cfg, 1250, &mut ops);
        assert_eq!(ops.signals, vec![(3001, SIGKILL)]);
    }

    #[test]
    fn test_vdmemd_coexistence_skips_3rd_party_freeze_and_kill() {
        let tmp = TempDir::new("vdmemd");
        let proc_root = tmp.0.join("proc");
        let work_dir = tmp.0.join("work");
        fs::create_dir_all(proc_root.join("999")).unwrap();
        fs::create_dir_all(&work_dir).unwrap();
        fs::write(work_dir.join("vdmemd.pid"), "999\n").unwrap();

        write_mem(&proc_root, 18_000, 100);
        write_proc(&proc_root, 1000, 10123, "com.dragon.read", 0, 'R', 180_000, &[(1000, "com.dragon.read", 0)]);
        write_proc(&proc_root, 2000, 10123, "com.dragon.read:push", 900, 'S', 40_000, &[]);
        write_proc(&proc_root, 3001, 10124, "com.other.cached", 900, 'S', 60_000, &[]);

        let cfg = GuardConfig { proc_root: proc_root.clone(), work_dir, ..Default::default() };
        let mut st = GuardState::new();
        let mut ops = MockOps::default();

        st.tick(&cfg, 1000, &mut ops);
        write_mem(&proc_root, 18_000, 200);
        ops.signals.clear();
        st.tick(&cfg, 1250, &mut ops);
        assert_eq!(ops.signals, vec![(2000, SIGKILL)]);
        assert!(ops.nice_calls.contains(&(1000, -8)));
    }

    #[test]
    fn test_sup_budget_sliding_window_recovery() {
        let mut b = SupBudget::new();
        assert!(b.allow(1_000));
        assert!(b.allow(2_000));
        assert!(b.allow(3_000));
        assert!(!b.allow(4_000));
        assert!(b.allow(34_000));
    }

    #[test]
    fn test_kfb_lasttouch_mtime_triggers_sprint_and_read_dragon_threads() {
        let tmp = TempDir::new("lasttouch");
        let proc_root = tmp.0.join("proc");
        let work_dir = tmp.0.join("work");
        fs::create_dir_all(&proc_root).unwrap();
        fs::create_dir_all(work_dir.join("kfb")).unwrap();
        write_mem(&proc_root, 120_000, 100);
        write_proc(&proc_root, 1000, 10123, "com.dragon.read", 0, 'R', 180_000, &[(1000, "com.dragon.read", 0)]);
        write_proc(&proc_root, 1001, 10124, "com.other.app", 0, 'S', 50_000, &[]);

        assert!(read_dragon_threads(&proc_root, 1000).is_some());
        assert!(read_dragon_threads(&proc_root, 1001).is_none());

        fs::write(work_dir.join("kfb/lasttouch"), b"1").unwrap();
        let cfg = GuardConfig { proc_root, work_dir, ..Default::default() };
        let mut st = GuardState::new();
        let mut ops = MockOps::default();
        let stats = st.tick(&cfg, 5_000, &mut ops);
        assert!(stats.touch_sprint);
        assert!(ops.nice_calls.contains(&(1000, -10)));
    }
}
