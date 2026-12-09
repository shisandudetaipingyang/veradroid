// SPDX-License-Identifier: GPL-3.0-or-later
//! Zero-fork `/proc` scanner parameterized by `proc_root` for deterministic unit tests.

use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Default)]
pub struct MemSnapshot {
    pub mem_total_kb: u64,
    pub mem_available_kb: u64,
    pub swap_total_kb: u64,
    pub swap_free_kb: u64,
    pub pgmajfault: u64,
}

#[derive(Debug, Clone)]
pub struct ThreadInfo {
    pub tid: i32,
    pub comm: String,
    pub nice: i32,
}

#[derive(Debug, Clone)]
pub struct ProcInfo {
    pub pid: i32,
    pub uid: u32,
    pub cmdline: String,
    pub oom_score_adj: i32,
    pub state: char,
    pub rss_kb: u64,
    pub threads: Vec<ThreadInfo>,
}

pub fn read_mem_snapshot(proc_root: &Path) -> MemSnapshot {
    let mut snap = MemSnapshot::default();
    let mut saw_avail = false;
    let mut mem_free = 0u64;
    let mut buffers = 0u64;
    let mut cached = 0u64;

    if let Ok(meminfo) = fs::read_to_string(proc_root.join("meminfo")) {
        for line in meminfo.lines() {
            let mut it = line.split_whitespace();
            let Some(key) = it.next() else { continue };
            let Some(val) = it.next().and_then(|v| v.parse::<u64>().ok()) else { continue };
            match key {
                "MemTotal:" => snap.mem_total_kb = val,
                "MemAvailable:" => {
                    snap.mem_available_kb = val;
                    saw_avail = true;
                }
                "MemFree:" => mem_free = val,
                "Buffers:" => buffers = val,
                "Cached:" => cached = val,
                "SwapTotal:" => snap.swap_total_kb = val,
                "SwapFree:" => snap.swap_free_kb = val,
                _ => {}
            }
        }
    }
    if !saw_avail {
        snap.mem_available_kb = mem_free + buffers + cached;
    }

    if let Ok(vmstat) = fs::read_to_string(proc_root.join("vmstat")) {
        for line in vmstat.lines() {
            let mut it = line.split_whitespace();
            if it.next() == Some("pgmajfault") {
                if let Some(val) = it.next().and_then(|v| v.parse::<u64>().ok()) {
                    snap.pgmajfault = val;
                }
                break;
            }
        }
    }

    snap
}

fn parse_stat_state_and_nice(stat_str: &str) -> (char, i32) {
    let Some(rp) = stat_str.rfind(')') else {
        return ('?', 0);
    };
    let rest = stat_str.get(rp + 2..).unwrap_or("");
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let state = fields.first().and_then(|s| s.chars().next()).unwrap_or('?');
    // Field 19 in /proc/<pid>/stat is nice (index 16 after state, since state is field 3)
    let nice = fields.get(16).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
    (state, nice)
}

fn parse_uid_and_rss(status_str: &str) -> (u32, u64) {
    let mut uid = 0u32;
    let mut rss = 0u64;
    for line in status_str.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            uid = rest.split_whitespace().next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("VmRSS:") {
            rss = rest.split_whitespace().next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        }
    }
    (uid, rss)
}

pub fn scan_android_procs(proc_root: &Path, read_threads_for_dragon: bool) -> Vec<ProcInfo> {
    let mut procs = Vec::new();
    let Ok(entries) = fs::read_dir(proc_root) else {
        return procs;
    };

    for entry in entries.flatten() {
        let fname = entry.file_name();
        let Some(pid_str) = fname.to_str() else { continue };
        let Ok(pid) = pid_str.parse::<i32>() else { continue };
        let pdir = entry.path();

        let Ok(status_str) = fs::read_to_string(pdir.join("status")) else { continue };
        let (uid, rss_kb) = parse_uid_and_rss(&status_str);
        if uid < 10000 {
            continue;
        }

        let Ok(cmd_bytes) = fs::read(pdir.join("cmdline")) else { continue };
        let cmdline = cmd_bytes
            .split(|&b| b == 0)
            .next()
            .map(|s| String::from_utf8_lossy(s).trim().to_string())
            .unwrap_or_default();
        if cmdline.is_empty() {
            continue;
        }

        let oom_score_adj = fs::read_to_string(pdir.join("oom_score_adj"))
            .ok()
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(0);

        let state = fs::read_to_string(pdir.join("stat"))
            .ok()
            .map(|s| parse_stat_state_and_nice(&s).0)
            .unwrap_or('?');

        let mut threads = Vec::new();
        if read_threads_for_dragon && cmdline == "com.dragon.read" {
            if let Ok(task_dir) = fs::read_dir(pdir.join("task")) {
                for tentry in task_dir.flatten() {
                    let Some(tid_str) = tentry.file_name().to_str().map(|s| s.to_string()) else {
                        continue;
                    };
                    let Ok(tid) = tid_str.parse::<i32>() else { continue };
                    let comm = fs::read_to_string(tentry.path().join("comm"))
                        .unwrap_or_default()
                        .trim()
                        .to_string();
                    let nice = fs::read_to_string(tentry.path().join("stat"))
                        .ok()
                        .map(|s| parse_stat_state_and_nice(&s).1)
                        .unwrap_or(0);
                    threads.push(ThreadInfo { tid, comm, nice });
                }
            }
        }

        procs.push(ProcInfo {
            pid,
            uid,
            cmdline,
            oom_score_adj,
            state,
            rss_kb,
            threads,
        });
    }

    procs
}
