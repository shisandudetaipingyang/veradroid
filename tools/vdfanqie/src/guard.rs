// SPDX-License-Identifier: GPL-3.0-or-later
//! Real-time Anti-Lag / Zero-Jank Guardian State Machine for Fanqie Novel 5.6.3.32.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use crate::manifest::{is_noise_thread, is_parasite_subprocess, is_ui_critical_thread, PACKAGE};
use crate::procfs::{read_mem_snapshot, scan_android_procs, MemSnapshot, ProcInfo};
use crate::sys::{
    SysOps, IOPRIO_CLASS_BE, IOPRIO_CLASS_IDLE, SCHED_IDLE, SCHED_OTHER, SIGCONT, SIGKILL, SIGSTOP,
};

#[derive(Debug, Clone)]
pub struct GuardConfig {
    pub proc_root: PathBuf,
    pub work_dir: PathBuf,
    pub tick_ms: u64,
    pub touch_sprint_ms: i64,
    pub low_mem_kb: u64,
    pub emerg_mem_kb: u64,
    pub pgmajfault_spike: u64,
    pub parasite_max_kills: u32,
    pub excludes: HashSet<String>,
}

impl Default for GuardConfig {
    fn default() -> Self {
        Self {
            proc_root: PathBuf::from("/proc"),
            work_dir: PathBuf::from("/dev/shm/veradroid"),
            tick_ms: 250,
            touch_sprint_ms: 600,
            low_mem_kb: 48_000,
            emerg_mem_kb: 24_000,
            pgmajfault_spike: 64,
            parasite_max_kills: 3,
            excludes: HashSet::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ThreadRole {
    UiCritical { nice: i32 },
    Noise,
}


/// Sliding-window supervisor restart budget (3 bursts / 120s -> 30s cooldown -> auto-recovery).
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct SupBudget {
    burst: u32,
    last_restart_ms: i64,
    cooldown_until_ms: i64,
}

impl SupBudget {
    pub fn new() -> Self {
        Self {
            burst: 0,
            last_restart_ms: -1_000_000,
            cooldown_until_ms: 0,
        }
    }

    pub fn allow(&mut self, now_ms: i64) -> bool {
        if now_ms < self.cooldown_until_ms {
            return false;
        }
        if now_ms - self.last_restart_ms >= 120_000 {
            self.burst = 0;
        }
        self.last_restart_ms = now_ms;
        self.burst += 1;
        if self.burst >= 3 {
            self.cooldown_until_ms = now_ms + 30_000;
            self.burst = 0;
        }
        true
    }
}

#[derive(Debug, Default)]
pub struct GuardState {
    boosted_threads: HashMap<i32, (i32, ThreadRole)>, // tid -> (orig_nice, role)
    frozen_pids: HashSet<i32>,
    parasite_kills: HashMap<String, u32>,
    demoted_parasites: HashSet<i32>,
    prev_pgmajfault: Option<u64>,
    last_fg_ms: i64,
    last_compact_hint_ms: i64,
    pub compact_hints: u64,
}

#[derive(Debug, Default, Clone)]
pub struct TickStats {
    pub fanqie_fg: bool,
    pub touch_sprint: bool,
    pub mem_avail_kb: u64,
    pub pgmajfault_delta: u64,
    pub boosted_count: usize,
    pub frozen_count: usize,
}

fn is_protected_pkg(pkg: &str, excludes: &HashSet<String>) -> bool {
    let base = pkg.split(':').next().unwrap_or(pkg);
    if base == PACKAGE
        || base.starts_with("com.android.")
        || base.starts_with("android")
        || base.starts_with("com.veradroid.")
    {
        return true;
    }
    excludes.contains(base) || excludes.contains(pkg)
}

fn is_touch_sprint(work_dir: &PathBuf, now_ms: i64, sprint_ms: i64) -> bool {
    for name in &["touch_ts", "last_input_ms"] {
        let p = work_dir.join(name);
        if let Ok(raw) = fs::read_to_string(&p) {
            if let Ok(ts) = raw.trim().parse::<i64>() {
                if ts <= now_ms && now_ms - ts <= sprint_ms {
                    return true;
                }
            }
        }
        if let Ok(meta) = fs::metadata(&p) {
            if let Ok(mtime) = meta.modified() {
                if let Ok(elapsed) = mtime.elapsed() {
                    if (elapsed.as_millis() as i64) <= sprint_ms {
                        return true;
                    }
                } else if let Ok(dur) = mtime.duration_since(UNIX_EPOCH) {
                    let _ = dur;
                }
            }
        }
    }
    false
}

fn is_fanqie_foreground(work_dir: &PathBuf, procs: &[ProcInfo]) -> bool {
    if let Ok(pkg) = fs::read_to_string(work_dir.join("appprof.pkg")) {
        if pkg.trim() == PACKAGE {
            return true;
        }
    }
    procs
        .iter()
        .any(|p| p.cmdline == PACKAGE && p.oom_score_adj <= 100)
}

impl GuardState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tick(&mut self, cfg: &GuardConfig, now_ms: i64, ops: &mut dyn SysOps) -> TickStats {
        let mem: MemSnapshot = read_mem_snapshot(&cfg.proc_root);
        let pgmaj_delta = match self.prev_pgmajfault {
            Some(prev) => mem.pgmajfault.saturating_sub(prev),
            None => 0,
        };
        self.prev_pgmajfault = Some(mem.pgmajfault);

        let procs = scan_android_procs(&cfg.proc_root, true);
        let fanqie_fg = is_fanqie_foreground(&cfg.work_dir, &procs);
        let touch_sprint = is_touch_sprint(&cfg.work_dir, now_ms, cfg.touch_sprint_ms);

        let alive_pids: HashSet<i32> = procs.iter().map(|p| p.pid).collect();
        self.frozen_pids.retain(|pid| alive_pids.contains(pid));
        self.demoted_parasites.retain(|pid| alive_pids.contains(pid));

        // 1. Thread-level QoS for com.dragon.read main process
        if fanqie_fg {
            self.last_fg_ms = now_ms;
            let target_ui_nice = if touch_sprint { -10 } else { -8 };
            let mut active_tids = HashSet::new();

            for proc_info in procs.iter().filter(|p| p.cmdline == PACKAGE) {
                for th in &proc_info.threads {
                    if is_ui_critical_thread(proc_info.pid, th.tid, &th.comm) {
                        active_tids.insert(th.tid);
                        let need_apply = match self.boosted_threads.get(&th.tid) {
                            Some((_, ThreadRole::UiCritical { nice })) => *nice != target_ui_nice,
                            _ => true,
                        };
                        if need_apply {
                            let orig = self
                                .boosted_threads
                                .get(&th.tid)
                                .map(|(o, _)| *o)
                                .unwrap_or(th.nice);
                            ops.set_sched(th.tid, SCHED_OTHER);
                            ops.set_nice(th.tid, target_ui_nice);
                            ops.set_ioprio(th.tid, IOPRIO_CLASS_BE, 0);
                            self.boosted_threads
                                .insert(th.tid, (orig, ThreadRole::UiCritical { nice: target_ui_nice }));
                        }
                    } else if is_noise_thread(&th.comm) {
                        active_tids.insert(th.tid);
                        if !self.boosted_threads.contains_key(&th.tid) {
                            ops.set_nice(th.tid, 15);
                            ops.set_sched(th.tid, SCHED_IDLE);
                            ops.set_ioprio(th.tid, IOPRIO_CLASS_IDLE, 0);
                            self.boosted_threads.insert(th.tid, (th.nice, ThreadRole::Noise));
                        }
                    }
                }
            }

            // Restore any threads that disappeared
            let stale: Vec<i32> = self
                .boosted_threads
                .keys()
                .copied()
                .filter(|tid| !active_tids.contains(tid))
                .collect();
            for tid in stale {
                self.boosted_threads.remove(&tid);
            }
        } else {
            self.restore_all_threads(ops);
        }

        // 2. Parasite subprocess containment for com.dragon.read:*
        for p in procs.iter().filter(|p| is_parasite_subprocess(&p.cmdline)) {
            if !self.demoted_parasites.contains(&p.pid) {
                ops.set_sched(p.pid, SCHED_IDLE);
                ops.set_ioprio(p.pid, IOPRIO_CLASS_IDLE, 0);
                self.demoted_parasites.insert(p.pid);
            }
            let is_push_sub = p.cmdline.starts_with("com.dragon.read:push")
                || p.cmdline.starts_with("com.dragon.read:smp");
            if p.oom_score_adj >= 900 || is_push_sub {
                let kills = self.parasite_kills.get(&p.cmdline).copied().unwrap_or(0);
                if kills < cfg.parasite_max_kills {
                    if ops.send_signal(p.pid, SIGKILL) {
                        self.parasite_kills.insert(p.cmdline.clone(), kills + 1);
                    }
                } else if p.state != 'T' && !self.frozen_pids.contains(&p.pid) {
                    if ops.send_signal(p.pid, SIGSTOP) {
                        self.frozen_pids.insert(p.pid);
                    }
                }
            }
        }

        // 3. Thaw any previously frozen process that became foreground / non-cached
        let to_thaw: Vec<i32> = procs
            .iter()
            .filter(|p| {
                self.frozen_pids.contains(&p.pid)
                    && !is_parasite_subprocess(&p.cmdline)
                    && (p.oom_score_adj < 900 || is_protected_pkg(&p.cmdline, &cfg.excludes))
            })
            .map(|p| p.pid)
            .collect();
        for pid in to_thaw {
            if ops.send_signal(pid, SIGCONT) {
                self.frozen_pids.remove(&pid);
            }
        }

        // 4. 3-level memory & swap-thrashing guard
        let under_low_mem = mem.mem_available_kb > 0 && mem.mem_available_kb < cfg.low_mem_kb;
        let under_emerg_mem = mem.mem_available_kb > 0 && mem.mem_available_kb < cfg.emerg_mem_kb;
        let thrashing = pgmaj_delta >= cfg.pgmajfault_spike;

        if fanqie_fg && !touch_sprint && (now_ms - self.last_fg_ms >= 5_000) {
            if now_ms - self.last_compact_hint_ms >= 180_000 {
                self.last_compact_hint_ms = now_ms;
                self.compact_hints += 1;
            }
        }

        if under_low_mem || thrashing {
            for p in &procs {
                if p.oom_score_adj >= 900
                    && p.state != 'T'
                    && !is_protected_pkg(&p.cmdline, &cfg.excludes)
                    && !self.frozen_pids.contains(&p.pid)
                {
                    if ops.send_signal(p.pid, SIGSTOP) {
                        self.frozen_pids.insert(p.pid);
                    }
                }
            }
        }

        if under_emerg_mem && thrashing {
            if let Some(victim) = procs
                .iter()
                .filter(|p| p.oom_score_adj >= 500 && !is_protected_pkg(&p.cmdline, &cfg.excludes))
                .max_by_key(|p| (p.oom_score_adj, p.rss_kb))
            {
                ops.send_signal(victim.pid, SIGKILL);
                self.frozen_pids.remove(&victim.pid);
            }
        }

        TickStats {
            fanqie_fg,
            touch_sprint,
            mem_avail_kb: mem.mem_available_kb,
            pgmajfault_delta: pgmaj_delta,
            boosted_count: self.boosted_threads.len(),
            frozen_count: self.frozen_pids.len(),
        }
    }

    fn restore_all_threads(&mut self, ops: &mut dyn SysOps) {
        let entries: Vec<(i32, i32)> = self
            .boosted_threads
            .drain()
            .map(|(tid, (orig_nice, _))| (tid, orig_nice))
            .collect();
        for (tid, orig_nice) in entries {
            ops.set_sched(tid, SCHED_OTHER);
            ops.set_nice(tid, orig_nice);
            ops.set_ioprio(tid, IOPRIO_CLASS_BE, 4);
        }
    }

    pub fn shutdown(&mut self, ops: &mut dyn SysOps) {
        let pids: Vec<i32> = self.frozen_pids.drain().collect();
        for pid in pids {
            ops.send_signal(pid, SIGCONT);
        }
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
        assert!(ops.sched_calls.contains(&(1002, SCHED_IDLE)));

        // Trigger touch sprint
        ops.nice_calls.clear();
        fs::write(work_dir.join("touch_ts"), "10100").unwrap();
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
        write_proc(&proc_root, 2000, 10123, "com.dragon.read:push", 200, 'S', 40_000, &[]);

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
    fn test_sup_budget_sliding_window_recovery() {
        let mut b = SupBudget::new();
        assert!(b.allow(1_000));
        assert!(b.allow(2_000));
        assert!(b.allow(3_000));
        assert!(!b.allow(4_000));
        assert!(b.allow(34_000));
    }
}
