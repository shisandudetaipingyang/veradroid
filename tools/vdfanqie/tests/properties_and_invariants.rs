// SPDX-License-Identifier: GPL-3.0-or-later
//! Deterministic xorshift64 property & invariant tests for `vdfanqie` and `vdfanqie_shim`.
//! Zero external crates; 1,000+ cases per property.

use std::collections::HashSet;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use vdfanqie::axml::inspect_apk;
use vdfanqie::guard::{is_protected_pkg, GuardConfig, GuardState, SupBudget};
use vdfanqie::manifest::{
    emit_appslim_block, is_noise_thread, is_parasite_subprocess, is_ui_critical_thread, PACKAGE,
    SLIM_COMPONENTS, TARGET_VERSION_CODE,
};
use vdfanqie::procfs::scan_android_procs;
use vdfanqie::sys::{
    SysOps, IOPRIO_CLASS_BE, SCHED_OTHER, SIGCONT, SIGKILL, SIGSTOP,
};
use vdfanqie_shim::{
    is_blocked_telemetry_host, is_wal_or_log_path, match_thread_nice, BLOCKED_TELEMETRY_DOMAINS,
};

struct Xorshift64(u64);

impl Xorshift64 {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9e3779b97f4a7c15 } else { seed })
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn usize_below(&mut self, n: usize) -> usize {
        (self.next() % (n as u64)) as usize
    }
    fn i32_range(&mut self, lo: i32, hi: i32) -> i32 {
        let span = (hi - lo + 1) as u64;
        lo + ((self.next() % span) as i32)
    }
    fn bool(&mut self) -> bool {
        (self.next() & 1) == 1
    }
}

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("vdfanqie_prop_{tag}_{}_{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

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

fn write_mem(proc_root: &Path, avail_kb: u64, pgmajfault: u64) {
    fs::write(
        proc_root.join("meminfo"),
        format!("MemTotal: 524288 kB\nMemAvailable: {avail_kb} kB\n"),
    )
    .unwrap();
    fs::write(proc_root.join("vmstat"), format!("pgmajfault {pgmajfault}\n")).unwrap();
}

fn write_proc(
    proc_root: &Path,
    pid: i32,
    uid: u32,
    cmdline: &str,
    adj: i32,
    state: char,
    rss_kb: u64,
    threads: &[(i32, &str, i32)],
) {
    let pdir = proc_root.join(pid.to_string());
    fs::create_dir_all(pdir.join("task")).unwrap();
    fs::write(pdir.join("status"), format!("Uid:\t{uid}\t{uid}\nVmRSS:\t{rss_kb} kB\n")).unwrap();
    fs::write(pdir.join("cmdline"), format!("{cmdline}\0")).unwrap();
    fs::write(pdir.join("oom_score_adj"), format!("{adj}\n")).unwrap();
    fs::write(
        pdir.join("stat"),
        format!("{pid} (proc) {state} 1 1 1 0 -1 0 0 0 0 0 0 0 0 20 0 1 0 100 0 0\n"),
    )
    .unwrap();
    for &(tid, comm, nice) in threads {
        let tdir = pdir.join("task").join(tid.to_string());
        fs::create_dir_all(&tdir).unwrap();
        fs::write(tdir.join("comm"), format!("{comm}\n")).unwrap();
        fs::write(
            tdir.join("stat"),
            format!("{tid} ({comm}) {state} 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 {nice} 1 0 100 0 0\n"),
        )
        .unwrap();
    }
}

#[test]
fn prop_activity_and_auth_never_disabled() {
    assert_eq!(SLIM_COMPONENTS.len(), 62);
    for c in SLIM_COMPONENTS {
        assert!(!c.name.ends_with("Activity"), "Activity forbidden: {}", c.name);
        assert!(!c.name.contains(".account."), "account forbidden: {}", c.name);
        assert!(!c.name.contains("Login"), "Login forbidden: {}", c.name);
        assert!(!c.name.contains("Authenticator"), "Authenticator forbidden: {}", c.name);
        assert!(
            !(c.process == "<main>" && c.kind == "provider"),
            "main-process provider forbidden: {}",
            c.name
        );
        assert!(
            c.process != ":downloader"
                && !c.process.starts_with(":sandboxed_process")
                && !c.process.starts_with(":privileged_process"),
            "essential process forbidden: {} ({})",
            c.name,
            c.process
        );
    }

    let block = emit_appslim_block();
    assert!(block.contains("com.dragon.read 56332 @default=on"));

    let mut rng = Xorshift64::new(0x1111_2222_3333_4444);
    let safe_procs = ["", ":downloader", ":sandboxed_process0", ":privileged_process0"];
    for _ in 0..1_000 {
        let sfx = safe_procs[rng.usize_below(safe_procs.len())];
        let cmd = format!("{PACKAGE}{sfx}");
        assert!(!is_parasite_subprocess(&cmd), "safe proc marked parasite: {cmd}");
    }
}

#[test]
fn prop_stat_field19_nice_with_parens_in_comm() {
    let tmp = TempDir::new("stat19");
    let proc_root = tmp.0.join("proc");
    let mut rng = Xorshift64::new(0x2222_3333_4444_5555);
    let states = ['R', 'S', 'D', 'T', 'Z'];
    let comms = ["a)b", "Binder:123_4)", "(foo) (bar)", "x ) y )", "RenderThread)"];

    for i in 0..1_000 {
        let p_sub = proc_root.join(format!("case_{i}"));
        let pid = 10000 + (i as i32);
        let tid = pid + 1;
        let state = states[rng.usize_below(states.len())];
        let nice = rng.i32_range(-20, 19);
        let comm = comms[rng.usize_below(comms.len())];
        write_proc(&p_sub, pid, 10123, PACKAGE, 0, state, 50_000, &[(tid, comm, nice)]);
        let procs = scan_android_procs(&p_sub, true);
        assert_eq!(procs.len(), 1);
        assert_eq!(procs[0].state, state, "state mismatch for comm={comm}");
        assert_eq!(procs[0].threads.len(), 1);
        assert_eq!(procs[0].threads[0].nice, nice, "nice mismatch for comm={comm}");
    }
}

#[test]
fn prop_parasite_kill_cap_transitions_to_sigstop() {
    let tmp = TempDir::new("parasite_cap");
    let mut rng = Xorshift64::new(0x3333_4444_5555_6666);
    let suffixes = [":push", ":pushservice", ":smp", ":miniapp0"];

    for i in 0..1_000 {
        let case_dir = tmp.0.join(format!("c{i}"));
        let proc_root = case_dir.join("proc");
        let work_dir = case_dir.join("work");
        fs::create_dir_all(&proc_root).unwrap();
        fs::create_dir_all(&work_dir).unwrap();
        write_mem(&proc_root, 200_000, 10);

        let max_kills = rng.i32_range(1, 5) as u32;
        let sfx = suffixes[rng.usize_below(suffixes.len())];
        let cmd = format!("{PACKAGE}{sfx}");
        let adj = rng.i32_range(900, 1000);
        let pid = 20000 + (i as i32);
        write_proc(&proc_root, pid, 10123, &cmd, adj, 'S', 20_000, &[]);

        let cfg = GuardConfig {
            proc_root,
            work_dir,
            parasite_max_kills: max_kills,
            ..Default::default()
        };
        let mut st = GuardState::new();
        let mut ops = MockOps::default();

        for t in 0..(max_kills + 3) {
            st.tick(&cfg, (t as i64 + 1) * 250, &mut ops);
        }
        let kills = ops.signals.iter().filter(|&&(_, s)| s == SIGKILL).count() as u32;
        let stops = ops.signals.iter().filter(|&&(_, s)| s == SIGSTOP).count();
        assert_eq!(kills, max_kills, "case {i}: expected {max_kills} kills");
        assert_eq!(stops, 1, "case {i}: expected exactly 1 SIGSTOP after cap");

        ops.signals.clear();
        st.shutdown(&mut ops);
        assert_eq!(ops.signals, vec![(pid, SIGCONT)]);

        // Perceptible/fg-service parasite (adj < 900) must NEVER be killed or stopped
        let low_adj = rng.i32_range(0, 899);
        write_proc(&cfg.proc_root, pid + 1, 10123, &cmd, low_adj, 'S', 20_000, &[]);
        ops.signals.clear();
        st.tick(&cfg, 10_000, &mut ops);
        assert!(!ops.signals.iter().any(|&(p, _)| p == pid + 1), "adj < 900 parasite {cmd} ({low_adj}) was signaled");
    }
}

#[test]
fn prop_shutdown_sigcont_thaw_and_nice_restore() {
    let tmp = TempDir::new("shutdown_restore");
    let mut rng = Xorshift64::new(0x4444_5555_6666_7777);

    for i in 0..1_000 {
        let case_dir = tmp.0.join(format!("c{i}"));
        let proc_root = case_dir.join("proc");
        let work_dir = case_dir.join("work");
        fs::create_dir_all(&proc_root).unwrap();
        fs::create_dir_all(&work_dir).unwrap();
        write_mem(&proc_root, 30_000, 10); // low mem -> freezes cached bg

        let ui_nice = rng.i32_range(-20, 19);
        let rt_nice = rng.i32_range(-20, 19);
        let noise_nice = rng.i32_range(-20, 19);
        let bg_pid = 40000 + (i as i32);

        write_proc(
            &proc_root,
            1000,
            10123,
            PACKAGE,
            0,
            'R',
            150_000,
            &[
                (1000, PACKAGE, ui_nice),
                (1001, "RenderThread", rt_nice),
                (1002, "apm_upload", noise_nice),
            ],
        );
        write_proc(&proc_root, bg_pid, 10200, "com.other.cached", 900, 'S', 40_000, &[]);

        let cfg = GuardConfig {
            proc_root,
            work_dir: work_dir.clone(),
            ..Default::default()
        };
        let mut st = GuardState::new();
        let mut ops = MockOps::default();

        st.tick(&cfg, 10_000, &mut ops);
        if rng.bool() {
            fs::write(work_dir.join("touch_ts"), "10100").unwrap();
            st.tick(&cfg, 10_200, &mut ops);
        }

        ops.nice_calls.clear();
        ops.sched_calls.clear();
        ops.ioprio_calls.clear();
        ops.signals.clear();
        st.shutdown(&mut ops);

        assert!(ops.signals.contains(&(bg_pid, SIGCONT)));
        assert!(ops.nice_calls.contains(&(1000, ui_nice)));
        assert!(ops.nice_calls.contains(&(1001, rt_nice)));
        assert!(ops.nice_calls.contains(&(1002, noise_nice)));
        assert!(ops.sched_calls.contains(&(1000, SCHED_OTHER)));
        assert!(ops.ioprio_calls.contains(&(1000, IOPRIO_CLASS_BE, 4)));
    }
}

#[test]
fn prop_protected_pkgs_never_frozen_or_killed() {
    let tmp = TempDir::new("protected");
    let mut rng = Xorshift64::new(0x5555_6666_7777_8888);
    let protected = [
        "com.dragon.read",
        "com.android.systemui",
        "android",
        "com.veradroid.home",
        "com.custom.keep",
    ];

    for i in 0..1_000 {
        let case_dir = tmp.0.join(format!("c{i}"));
        let proc_root = case_dir.join("proc");
        let work_dir = case_dir.join("work");
        fs::create_dir_all(&proc_root).unwrap();
        fs::create_dir_all(&work_dir).unwrap();

        let pkg = protected[rng.usize_below(protected.len())];
        let pid = 50000 + (i as i32);
        write_mem(&proc_root, 10_000, 100);
        write_proc(&proc_root, pid, 10123, pkg, 950, 'S', 90_000, &[]);

        let mut excludes = HashSet::new();
        excludes.insert("com.custom.keep".to_string());
        let cfg = GuardConfig {
            proc_root: proc_root.clone(),
            work_dir,
            excludes,
            ..Default::default()
        };
        let mut st = GuardState::new();
        let mut ops = MockOps::default();

        st.tick(&cfg, 1000, &mut ops);
        write_mem(&proc_root, 10_000, 300); // emerg + thrashing
        st.tick(&cfg, 1250, &mut ops);

        assert!(
            ops.signals.is_empty(),
            "protected pkg {pkg} received signals: {:?}",
            ops.signals
        );
    }
}

#[test]
fn prop_domain_suffix_boundary() {
    let mut rng = Xorshift64::new(0x6666_7777_8888_9999);
    let allowed = [
        "reading.snssdk.com",
        "passport.snssdk.com",
        "api.fqnovel.com",
        "p3-novel.byteimg.com",
        "fanqienovel.com",
        "frontier.snssdk.com",
        "ichannel.snssdk.com",
        "mon.snssdk.com",
        "monsetting.toutiao.com",
        "mcs.snssdk.com",
    ];

    let randomize_case = |s: &str, r: &mut Xorshift64| -> String {
        s.bytes()
            .map(|b| {
                if b.is_ascii_alphabetic() && r.bool() {
                    b.to_ascii_uppercase() as char
                } else {
                    b as char
                }
            })
            .collect()
    };

    for _ in 0..2_000 {
        let blk = BLOCKED_TELEMETRY_DOMAINS[rng.usize_below(BLOCKED_TELEMETRY_DOMAINS.len())];
        let dot_trail = if rng.bool() { "." } else { "" };

        // Exact or subdomain with '.' boundary -> MUST block
        let sub = if rng.bool() {
            format!("s{}.{blk}{dot_trail}", rng.next() % 100)
        } else {
            format!("{blk}{dot_trail}")
        };
        let cased = randomize_case(&sub, &mut rng);
        assert!(is_blocked_telemetry_host(&cased), "missed blocked: {cased}");

        // Sibling without '.' boundary -> MUST NOT block
        let prefix_ch = (b'a' + (rng.next() % 26) as u8) as char;
        let sibling = format!("{prefix_ch}{blk}{dot_trail}");
        assert!(!is_blocked_telemetry_host(&sibling), "over-blocked sibling: {sibling}");

        // Allowed core domains -> MUST NOT block
        let ok = allowed[rng.usize_below(allowed.len())];
        let ok_sub = if rng.bool() { format!("cdn.{ok}{dot_trail}") } else { format!("{ok}{dot_trail}") };
        assert!(!is_blocked_telemetry_host(&ok_sub), "blocked allowed: {ok_sub}");
    }
}

#[test]
fn prop_shim_thread_nice_and_wal_paths() {
    let mut rng = Xorshift64::new(0x7777_8888_9999_aaaa);
    let n19 = ["apm_net", "NPTH-Worker", "UmengUpload", "PangleInit", "CSJ_Log"];
    let n15 = ["TinkerLoader", "gecko-io", "push_hb", "log_writer", "tracker_0"];
    let normal = ["RenderThread", "OkHttp Dispatcher", "fanqie-decode", "UIThread", "main"];

    for _ in 0..1_000 {
        let a = n19[rng.usize_below(n19.len())];
        assert_eq!(match_thread_nice(a), Some(19));
        let b = n15[rng.usize_below(n15.len())];
        assert_eq!(match_thread_nice(b), Some(15));
        let c = normal[rng.usize_below(normal.len())];
        assert_eq!(match_thread_nice(c), None);

        let id = rng.next() % 1000;
        assert!(is_wal_or_log_path(&format!("/data/data/com.dragon.read/databases/d{id}.db-wal")));
        assert!(is_wal_or_log_path(&format!("/data/data/com.dragon.read/files/apm/f{id}.bin")));
        assert!(!is_wal_or_log_path(&format!("/data/data/com.dragon.read/files/books/b{id}.txt")));
    }
}

#[test]
fn prop_three_host_appslim_identity() {
    let root = Path::new("/root/veradroid/host");
    if !root.exists() {
        return;
    }
    let pw6_conf = fs::read(root.join("pw6/boot/appslim.conf")).unwrap();
    let pw6_sh = fs::read(root.join("pw6/boot/lib/appslim.sh")).unwrap();
    for h in ["k49", "legacy"] {
        assert_eq!(pw6_conf, fs::read(root.join(h).join("boot/appslim.conf")).unwrap(), "{h} appslim.conf differs");
        assert_eq!(pw6_sh, fs::read(root.join(h).join("boot/lib/appslim.sh")).unwrap(), "{h} appslim.sh differs");
    }
}

#[test]
fn prop_real_56332_apk_62_of_62_coverage() {
    let apk = Path::new("/mnt/e/web_downlod/upload37-com.dragon.read.56332.apk");
    if !apk.exists() {
        return;
    }
    let rep = inspect_apk(apk).expect("inspect_apk failed on real 56332 APK");
    assert_eq!(rep.package, PACKAGE);
    assert_eq!(rep.version_code, TARGET_VERSION_CODE);
    assert_eq!(rep.dex_count, 9);

    let present: HashSet<(&str, &str)> = rep
        .components
        .iter()
        .map(|c| (c.name.as_str(), c.process.as_str()))
        .collect();
    for spec in SLIM_COMPONENTS {
        assert!(
            present.contains(&(spec.name, spec.process)),
            "missing SLIM_COMPONENT in real APK: {} ({})",
            spec.name,
            spec.process
        );
    }
}

#[test]
fn prop_sup_budget_recovery() {
    let mut rng = Xorshift64::new(0x8888_9999_aaaa_bbbb);
    for _ in 0..1_000 {
        let mut b = SupBudget::new();
        let mut t = (rng.next() % 1_000_000) as i64 + 1_000;
        let mut allowed_in_burst = 0u32;
        for _ in 0..20 {
            let dt = (rng.next() % 10_000) as i64 + 1;
            t += dt;
            if b.allow(t) {
                allowed_in_burst += 1;
            } else {
                // Must recover after 30_000 ms cooldown
                t += 30_000;
                assert!(b.allow(t), "SupBudget failed to recover after 30s at t={t}");
                allowed_in_burst = 1;
            }
            assert!(allowed_in_burst <= 3);
        }
    }
}

fn build_stored_zip(entry_name: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    // Local file header
    out.extend_from_slice(&0x04034b50u32.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes()); // ver
    out.extend_from_slice(&0u16.to_le_bytes()); // flags
    out.extend_from_slice(&0u16.to_le_bytes()); // method = store
    out.extend_from_slice(&0u32.to_le_bytes()); // time/date
    out.extend_from_slice(&0u32.to_le_bytes()); // crc
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&(entry_name.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // extra
    out.extend_from_slice(entry_name);
    out.extend_from_slice(payload);

    let cd_off = out.len() as u32;
    out.extend_from_slice(&0x02014b50u32.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&(entry_name.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // local_off = 0
    out.extend_from_slice(entry_name);
    let cd_size = (out.len() as u32) - cd_off;

    // EOCD
    out.extend_from_slice(&0x06054b50u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[test]
fn prop_malformed_axml_no_panic() {
    let tmp = TempDir::new("axml_fuzz");
    let path = tmp.0.join("fuzz.apk");
    let mut rng = Xorshift64::new(0x9999_aaaa_bbbb_cccc);

    for i in 0..1_000 {
        let len = (rng.next() % 128) as usize;
        let mut axml = vec![0u8; len];
        for b in &mut axml {
            *b = (rng.next() & 0xff) as u8;
        }
        // Inject AXML-like chunk headers on half the trials to hit string-pool & attr paths
        if i % 2 == 0 && axml.len() >= 40 {
            axml[0..4].copy_from_slice(&0x00080003u32.to_le_bytes());
            let ctype = if i % 4 == 0 { 0x0001u16 } else { 0x0102u16 };
            axml[8..10].copy_from_slice(&ctype.to_le_bytes());
            axml[10..12].copy_from_slice(&28u16.to_le_bytes());
            let rem = (axml.len() - 8) as u32;
            axml[12..16].copy_from_slice(&rem.to_le_bytes());
        }
        let zip = build_stored_zip(b"AndroidManifest.xml", &axml);
        fs::write(&path, zip).unwrap();
        let res = catch_unwind(AssertUnwindSafe(|| inspect_apk(&path)));
        assert!(res.is_ok(), "inspect_apk panicked on fuzz case {i}");
    }
}

#[test]
fn prop_ui_critical_and_noise_disjoint() {
    let mut rng = Xorshift64::new(0xaaaa_bbbb_cccc_dddd);
    let ui_comms = [PACKAGE, "RenderThread", "UIThread", "hwuiTask0", "hwuiTask1"];
    for _ in 0..1_000 {
        let pid = rng.i32_range(100, 9999);
        let comm = ui_comms[rng.usize_below(ui_comms.len())];
        assert!(is_ui_critical_thread(pid, pid, comm));
        assert!(!is_noise_thread(comm), "UI comm matched noise: {comm}");
    }
}

#[test]
fn prop_android_prefix_boundary_and_compact_hints_liveness() {
    let mut rng = Xorshift64::new(0xbbbb_cccc_dddd_eeee);
    let empty = HashSet::new();
    for _ in 0..1_000 {
        let idx = rng.next() % 1000;
        assert!(is_protected_pkg("android", &empty));
        assert!(is_protected_pkg(&format!("android.sys{idx}"), &empty));
        assert!(is_protected_pkg(&format!("com.android.app{idx}"), &empty));
        assert!(is_protected_pkg(&format!("com.veradroid.m{idx}"), &empty));
        assert!(!is_protected_pkg(&format!("androidapp{idx}"), &empty));
        assert!(!is_protected_pkg(&format!("android_bloat_{idx}"), &empty));
    }

    let tmp = TempDir::new("compact_hints");
    let proc_root = tmp.0.join("proc");
    let work_dir = tmp.0.join("work");
    fs::create_dir_all(&proc_root).unwrap();
    fs::create_dir_all(&work_dir).unwrap();
    write_mem(&proc_root, 120_000, 10);
    write_proc(&proc_root, 1000, 10123, PACKAGE, 0, 'R', 150_000, &[]);
    let cfg = GuardConfig { proc_root, work_dir, ..Default::default() };
    let mut st = GuardState::new();
    let mut ops = MockOps::default();
    st.tick(&cfg, 1_000, &mut ops);
    st.tick(&cfg, 7_000, &mut ops);
    assert!(st.compact_hints >= 1, "compact_hints should increment after >=5s fg");
}

#[test]
fn prop_binary_kfb_touch_ts_sprint_window() {
    let tmp = TempDir::new("kfb_touch");
    let proc_root = tmp.0.join("proc");
    let work_dir = tmp.0.join("work");
    fs::create_dir_all(&proc_root).unwrap();
    fs::create_dir_all(work_dir.join("kfb")).unwrap();
    write_mem(&proc_root, 120_000, 10);
    write_proc(
        &proc_root,
        1000,
        10123,
        PACKAGE,
        0,
        'R',
        150_000,
        &[(1000, PACKAGE, 0), (1001, "RenderThread", 0)],
    );

    let cfg = GuardConfig {
        proc_root,
        work_dir: work_dir.clone(),
        ..Default::default()
    };
    let mut rng = Xorshift64::new(0xcccc_dddd_eeee_ffff);
    let touch_path = work_dir.join("kfb/touch_ts");

    for i in 0..1_000 {
        let now_ms = 100_000i64 + ((rng.next() % 1_000_000) as i64);
        let mode = i % 3;
        let (ts, expect_sprint): (u64, bool) = match mode {
            0 => {
                // Within 600ms sprint window: now_ms - ts <= 600
                let delta = (rng.next() % 601) as i64;
                ((now_ms - delta) as u64, true)
            }
            1 => {
                // Expired: now_ms - ts > 600
                let delta = 601 + (rng.next() % 10_000) as i64;
                ((now_ms - delta) as u64, false)
            }
            _ => {
                // Future timestamp: ts > now_ms
                let delta = 1 + (rng.next() % 10_000) as i64;
                ((now_ms + delta) as u64, false)
            }
        };
        fs::write(&touch_path, ts.to_le_bytes()).unwrap();
        let mut st = GuardState::new();
        let mut ops = MockOps::default();
        let stats = st.tick(&cfg, now_ms, &mut ops);
        assert_eq!(stats.touch_sprint, expect_sprint, "case {i}: mode={mode}, now={now_ms}, ts={ts}");
        let expected_nice = if expect_sprint { -10 } else { -8 };
        assert!(ops.nice_calls.contains(&(1000, expected_nice)));
        assert!(ops.nice_calls.contains(&(1001, expected_nice)));
    }
}

#[test]
fn prop_vdmemd_coexistence_skips_3rd_party_freeze_and_kill() {
    let tmp = TempDir::new("vdmemd_coex");
    let mut rng = Xorshift64::new(0xdddd_eeee_ffff_1111);

    for i in 0..1_000 {
        let case_dir = tmp.0.join(format!("c{i}"));
        let proc_root = case_dir.join("proc");
        let work_dir = case_dir.join("work");
        fs::create_dir_all(&proc_root).unwrap();
        fs::create_dir_all(&work_dir).unwrap();

        let vdmemd_pid = 8000 + (i as i32);
        // Live vdmemd process in proc_root + pidfile in work_dir
        fs::create_dir_all(proc_root.join(vdmemd_pid.to_string())).unwrap();
        fs::write(work_dir.join("vdmemd.pid"), format!("{vdmemd_pid}
")).unwrap();

        // Emergency memory + pgmajfault spike
        write_mem(&proc_root, 10_000, 100);
        write_proc(&proc_root, 1000, 10123, PACKAGE, 0, 'R', 150_000, &[]);
        let third_party_pid = 9000 + (i as i32);
        let adj = rng.i32_range(500, 1000);
        write_proc(&proc_root, third_party_pid, 10200, "com.other.thirdparty", adj, 'S', 80_000, &[]);

        let cfg = GuardConfig {
            proc_root: proc_root.clone(),
            work_dir,
            ..Default::default()
        };
        let mut st = GuardState::new();
        let mut ops = MockOps::default();

        st.tick(&cfg, 1000, &mut ops);
        write_mem(&proc_root, 10_000, 300); // pgmajfault spike
        st.tick(&cfg, 1250, &mut ops);

        assert!(
            !ops.signals.iter().any(|&(p, s)| p == third_party_pid && (s == SIGSTOP || s == SIGKILL)),
            "case {i}: 3rd-party pkg signaled while vdmemd alive: {:?}",
            ops.signals
        );
    }
}
