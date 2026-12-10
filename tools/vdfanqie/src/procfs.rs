// SPDX-License-Identifier: GPL-3.0-or-later
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::Path;
#[derive(Debug, Clone, Default)]
pub struct MemSnapshot {
    pub mem_total_kb: u64, pub mem_available_kb: u64,
    pub swap_total_kb: u64, pub swap_free_kb: u64, pub pgmajfault: u64,
}
#[derive(Debug, Clone)]
pub struct ThreadInfo { pub tid: i32, pub comm: String, pub nice: i32 }
#[derive(Debug, Clone)]
pub struct ProcInfo {
    pub pid: i32, pub uid: u32, pub cmdline: String,
    pub oom_score_adj: i32, pub state: char, pub rss_kb: u64, pub threads: Vec<ThreadInfo>,
}
pub fn read_mem_snapshot(proc_root: &Path) -> MemSnapshot {
    let mut s = MemSnapshot::default();
    let (mut avail, mut free, mut buf, mut cached) = (false, 0, 0, 0);
    if let Ok(txt) = fs::read_to_string(proc_root.join("meminfo")) {
        for line in txt.lines() {
            let mut it = line.split_whitespace();
            let (Some(k), Some(v)) = (it.next(), it.next().and_then(|x| x.parse::<u64>().ok())) else { continue };
            match k {
                "MemTotal:" => s.mem_total_kb = v,
                "MemAvailable:" => { s.mem_available_kb = v; avail = true; }
                "MemFree:" => free = v, "Buffers:" => buf = v, "Cached:" => cached = v,
                "SwapTotal:" => s.swap_total_kb = v, "SwapFree:" => s.swap_free_kb = v,
                _ => {}
            }
        }
    }
    if !avail { s.mem_available_kb = free + buf + cached; }
    if let Ok(txt) = fs::read_to_string(proc_root.join("vmstat")) {
        for line in txt.lines() {
            let mut it = line.split_whitespace();
            if it.next() == Some("pgmajfault") {
                s.pgmajfault = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
                break;
            }
        }
    }
    s
}
pub fn parse_stat_state_and_nice(stat_str: &str) -> (char, i32) {
    let Some(rp) = stat_str.rfind(')') else { return ('?', 0); };
    let mut it = stat_str[rp + 1..].split_whitespace();
    let state = it.next().and_then(|s| s.chars().next()).unwrap_or('?');
    (state, it.nth(15).and_then(|s| s.parse().ok()).unwrap_or(0))
}
fn parse_uid_and_rss(status: &str) -> (u32, u64) {
    let (mut uid, mut rss) = (0, 0);
    for line in status.lines() {
        if let Some(r) = line.strip_prefix("Uid:") { uid = r.split_whitespace().next().and_then(|s| s.parse().ok()).unwrap_or(0); }
        else if let Some(r) = line.strip_prefix("VmRSS:") { rss = r.split_whitespace().next().and_then(|s| s.parse().ok()).unwrap_or(0); }
    }
    (uid, rss)
}
pub fn scan_android_procs(proc_root: &Path, read_threads_for_dragon: bool) -> Vec<ProcInfo> {
    let mut procs = Vec::new();
    let Ok(entries) = fs::read_dir(proc_root) else { return procs; };
    for entry in entries.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else { continue };
        let pdir = entry.path();
        #[cfg(unix)]
        if proc_root == Path::new("/proc") && fs::metadata(&pdir).is_ok_and(|m| m.uid() < 10000) {
            continue;
        }
        let Ok(status) = fs::read_to_string(pdir.join("status")) else { continue };
        let (uid, rss_kb) = parse_uid_and_rss(&status);
        if uid < 10000 { continue; }
        let Ok(cmd_b) = fs::read(pdir.join("cmdline")) else { continue };
        let cmdline = cmd_b.split(|&b| b == 0).next().map(|s| String::from_utf8_lossy(s).trim().to_string()).unwrap_or_default();
        if cmdline.is_empty() { continue; }
        let oom_score_adj = fs::read_to_string(pdir.join("oom_score_adj")).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
        let state = fs::read_to_string(pdir.join("stat")).ok().map_or('?', |s| parse_stat_state_and_nice(&s).0);
        let mut threads = Vec::new();
        if read_threads_for_dragon && cmdline == "com.dragon.read" {
            if let Ok(td) = fs::read_dir(pdir.join("task")) {
                for te in td.flatten() {
                    let Some(tid) = te.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else { continue };
                    let comm = fs::read_to_string(te.path().join("comm")).unwrap_or_default().trim().to_string();
                    let nice = fs::read_to_string(te.path().join("stat")).ok().map_or(0, |s| parse_stat_state_and_nice(&s).1);
                    threads.push(ThreadInfo { tid, comm, nice });
                }
            }
        }
        procs.push(ProcInfo { pid, uid, cmdline, oom_score_adj, state, rss_kb, threads });
    }
    procs
}

pub fn read_dragon_threads(proc_root: &Path, pid: i32) -> Option<Vec<ThreadInfo>> {
    let pdir = proc_root.join(pid.to_string());
    let cmd_b = fs::read(pdir.join("cmdline")).ok()?;
    let cmdline = cmd_b.split(|&b| b == 0).next().map(|s| String::from_utf8_lossy(s)).unwrap_or_default();
    if cmdline.trim() != "com.dragon.read" {
        return None;
    }
    let mut threads = Vec::new();
    let td = fs::read_dir(pdir.join("task")).ok()?;
    for te in td.flatten() {
        let Some(tid) = te.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else { continue };
        let comm = fs::read_to_string(te.path().join("comm")).unwrap_or_default().trim().to_string();
        let nice = fs::read_to_string(te.path().join("stat")).ok().map_or(0, |s| parse_stat_state_and_nice(&s).1);
        threads.push(ThreadInfo { tid, comm, nice });
    }
    Some(threads)
}
