// SPDX-License-Identifier: GPL-3.0-or-later
use std::{fs::{self, File}, io::Read, path::Path};
#[cfg(unix)] use std::os::unix::fs::MetadataExt;
#[derive(Debug, Clone, Default)]
pub struct MemSnapshot { pub mem_total_kb: u64, pub mem_available_kb: u64, pub swap_total_kb: u64, pub swap_free_kb: u64, pub pgmajfault: u64 }
#[derive(Debug, Clone)]
pub struct ThreadInfo { pub tid: i32, pub comm: String, pub nice: i32 }
#[derive(Debug, Clone)]
pub struct ProcInfo { pub pid: i32, pub ns_pid: Option<i32>, pub uid: u32, pub cmdline: String, pub oom_score_adj: i32, pub state: char, pub rss_kb: u64, pub threads: Vec<ThreadInfo> }
fn read_stack<'a>(path: &Path, buf: &'a mut [u8]) -> Option<&'a str> {
    let n = File::open(path).ok()?.read(buf).ok()?;
    std::str::from_utf8(&buf[..n]).ok()
}
pub fn read_mem_snapshot(proc_root: &Path) -> MemSnapshot {
    let (mut s, mut avail, mut free, mut buf, mut cached, mut raw) = (MemSnapshot::default(), false, 0, 0, 0, [0u8; 4096]);
    if let Some(txt) = read_stack(&proc_root.join("meminfo"), &mut raw) {
        for line in txt.lines() {
            let mut it = line.split_whitespace();
            let (Some(k), Some(v)) = (it.next(), it.next().and_then(|x| x.parse::<u64>().ok())) else { continue };
            match k {
                "MemTotal:" => s.mem_total_kb = v, "MemAvailable:" => { s.mem_available_kb = v; avail = true; }
                "MemFree:" => free = v, "Buffers:" => buf = v, "Cached:" => cached = v,
                "SwapTotal:" => s.swap_total_kb = v, "SwapFree:" => s.swap_free_kb = v, _ => {}
            }
        }
    }
    if !avail { s.mem_available_kb = free + buf + cached; }
    if let Some(txt) = read_stack(&proc_root.join("vmstat"), &mut raw) {
        if let Some(v) = txt.lines().find_map(|l| { let mut it = l.split_whitespace(); (it.next() == Some("pgmajfault")).then(|| it.next()?.parse().ok()).flatten() }) {
            s.pgmajfault = v;
        }
    }
    s
}
pub fn parse_stat_state_and_nice(stat_str: &str) -> (char, i32) {
    let Some(rp) = stat_str.rfind(')') else { return ('?', 0); }; let mut it = stat_str[rp + 1..].split_whitespace();
    (it.next().and_then(|s| s.chars().next()).unwrap_or('?'), it.nth(15).and_then(|s| s.parse().ok()).unwrap_or(0))
}
fn innermost_pid(status: &str, host: i32) -> Option<i32> {
    let field = status.lines().find_map(|line| line.strip_prefix("NSpid:"))?;
    let mut ids = field.split_ascii_whitespace().map(|s| s.parse::<i32>().ok().filter(|&p| p > 0));
    if ids.next()?? != host { return None; }
    ids.try_fold(host, |_, pid| pid)
}

#[test]
fn namespace_pid_chain() {
    for depth in 1..=32 {
        let chain = (1..=depth).map(|id| id.to_string()).collect::<Vec<_>>().join("\t ");
        assert_eq!(innermost_pid(&format!("Pid: 1\nNSpid:\t{chain}\nUid: 10000"), 1), Some(depth));
    }
    for bad in ["", "NStgid: 1 2", "NSpid:", "NSpid: 2 3", "NSpid: 1 x 3", "NSpid: 1 0", "NSpid: 1 2147483648"] {
        assert_eq!(innermost_pid(bad, 1), None);
    }
}

fn parse_uid_and_rss(status: &str) -> (u32, u64) {
    let (mut uid, mut rss) = (0, 0);
    for line in status.lines() {
        if let Some(r) = line.strip_prefix("Uid:") { uid = r.split_whitespace().next().and_then(|s| s.parse().ok()).unwrap_or(0); }
        else if let Some(r) = line.strip_prefix("VmRSS:") { rss = r.split_whitespace().next().and_then(|s| s.parse().ok()).unwrap_or(0); }
    }
    (uid, rss)
}
fn read_threads_dir(pdir: &Path) -> Option<Vec<ThreadInfo>> {
    let (mut out, mut b1, mut b2) = (Vec::new(), [0u8; 64], [0u8; 512]);
    for te in fs::read_dir(pdir.join("task")).ok()?.flatten() {
        let Some(tid) = te.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else { continue };
        let tp = te.path();
        let comm = read_stack(&tp.join("comm"), &mut b1).unwrap_or("").trim().to_string();
        let nice = read_stack(&tp.join("stat"), &mut b2).map_or(0, |s| parse_stat_state_and_nice(s).1);
        out.push(ThreadInfo { tid, comm, nice });
    }
    Some(out)
}
pub fn scan_android_procs(proc_root: &Path, read_threads_for_dragon: bool) -> Vec<ProcInfo> {
    let (mut procs, mut sb, mut cb, mut ob, mut stb) = (Vec::new(), [0u8; 2048], [0u8; 256], [0u8; 32], [0u8; 512]);
    let Ok(entries) = fs::read_dir(proc_root) else { return procs; };
    for entry in entries.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else { continue };
        let pdir = entry.path();
        #[cfg(unix)] if proc_root == Path::new("/proc") && fs::metadata(&pdir).is_ok_and(|m| m.uid() < 10000) { continue; }
        let Some(status) = read_stack(&pdir.join("status"), &mut sb) else { continue };
        let (uid, rss_kb) = parse_uid_and_rss(status);
        if uid < 10000 { continue; }
        let Ok(n) = File::open(pdir.join("cmdline")).and_then(|mut f| f.read(&mut cb)) else { continue };
        let cmdline = cb[..n].split(|&b| b == 0).next().map(|s| String::from_utf8_lossy(s).trim().to_string()).unwrap_or_default();
        if cmdline.is_empty() { continue; }
        let oom_score_adj = read_stack(&pdir.join("oom_score_adj"), &mut ob).and_then(|s| s.trim().parse().ok()).unwrap_or(0);
        let state = read_stack(&pdir.join("stat"), &mut stb).map_or('?', |s| parse_stat_state_and_nice(s).0);
        let threads = if read_threads_for_dragon && cmdline == "com.dragon.read" { read_threads_dir(&pdir).unwrap_or_default() } else { Vec::new() };
        let ns_pid = if cmdline == "com.dragon.read" { innermost_pid(status, pid) } else { None };
        procs.push(ProcInfo { pid, ns_pid, uid, cmdline, oom_score_adj, state, rss_kb, threads });
    }
    procs
}
pub fn read_dragon_threads(proc_root: &Path, pid: i32) -> Option<Vec<ThreadInfo>> {
    let pdir = proc_root.join(pid.to_string()); let mut cb = [0u8; 128];
    let n = File::open(pdir.join("cmdline")).ok()?.read(&mut cb).ok()?;
    let cmd = cb[..n].split(|&b| b == 0).next().map(|s| String::from_utf8_lossy(s)).unwrap_or_default();
    if cmd.trim() != "com.dragon.read" { return None; }
    read_threads_dir(&pdir)
}
