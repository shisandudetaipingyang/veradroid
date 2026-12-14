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
fn prop_only_versioned_ad_activity_and_no_auth_disabled() {
    const AD: &str = "com.dragon.read.ad.openingscreenad.OpeningScreenADActivity";
    assert_eq!(SLIM_COMPONENTS.len(), 68);
    for name in ["com.taobao.accs.ChannelService", "com.taobao.accs.ChannelService$KernelService",
                 "com.taobao.accs.internal.AccsJobService"] {
        assert!(SLIM_COMPONENTS.iter().any(|c| c.name == name && c.kind == "service" && c.process == ":pushservice"));
    }
    assert_eq!(SLIM_COMPONENTS.iter().filter(|c| c.kind == "activity").map(|c| c.name).collect::<Vec<_>>(), [AD]);
    for c in SLIM_COMPONENTS {
        assert!(c.name == AD || !c.name.ends_with("Activity"), "Activity forbidden: {}", c.name);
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
    assert!(include_str!("../../../host/pw6/boot/appslim.conf").contains(&block));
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
fn prop_bug_pushservice_frozen_regardless_of_oom_adj_no_sigkill() {
    let tmp = TempDir::new("parasite_freeze");
    let mut rng = Xorshift64::new(0x3333_4444_5555_6666);
    let suffixes = [":push", ":pushservice", ":smp", ":miniapp0"];

    for i in 0..1_000 {
        let case_dir = tmp.0.join(format!("c{i}"));
        let proc_root = case_dir.join("proc");
        let work_dir = case_dir.join("work");
        fs::create_dir_all(&proc_root).unwrap();
        fs::create_dir_all(&work_dir).unwrap();
        write_mem(&proc_root, 200_000, 10);

        let sfx = suffixes[rng.usize_below(suffixes.len())];
        let cmd = format!("{PACKAGE}{sfx}");
        let adj = rng.i32_range(-100, 1000);
        let pid = 20000 + (i as i32);
        write_proc(&proc_root, pid, 10123, &cmd, adj, 'S', 20_000, &[]);

        let cfg = GuardConfig { proc_root, work_dir, ..Default::default() };
        let mut st = GuardState::new();
        let mut ops = MockOps::default();

        for t in 0..5 {
            st.tick(&cfg, (t as i64 + 1) * 250, &mut ops);
        }
        let kills = ops.signals.iter().filter(|&&(_, s)| s == SIGKILL).count();
        let stops = ops.signals.iter().filter(|&&(_, s)| s == SIGSTOP).count();
        assert_eq!(kills, 0, "case {i}: parasite {cmd} (adj={adj}) must NEVER be SIGKILLed");
        if sfx == ":pushservice" {
            // Live pw6 verified: Fanqie foreground SDK re-enables ChannelService, so SIGSTOPping
            // :pushservice triggers 20s ActivityManager bg ANR loops. Demote via SCHED_IDLE + IOPRIO_CLASS_IDLE only.
            assert_eq!(stops, 0, "case {i}: :pushservice (adj={adj}) must NOT be SIGSTOPped (causes bg ANR)");
            assert!(ops.sched_calls.contains(&(pid, vdfanqie::sys::SCHED_IDLE)));
            assert!(ops.ioprio_calls.contains(&(pid, vdfanqie::sys::IOPRIO_CLASS_IDLE, 0)));
            ops.signals.clear();
            st.shutdown(&mut ops);
            assert!(ops.signals.is_empty());
        } else {
            assert_eq!(stops, 1, "case {i}: parasite {cmd} (adj={adj}) must be SIGSTOPped exactly once");
            ops.signals.clear();
            st.shutdown(&mut ops);
            assert_eq!(ops.signals, vec![(pid, SIGCONT)]);
        }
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
    let n19 = ["apm_net", "NPTH-Worker", "UmengUpload", "PangleInit", "CSJ_Log", "gecko-io"];
    let n15 = ["TinkerLoader", "push_hb", "log_writer", "tracker_0"];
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
fn prop_real_56332_apk_component_coverage() {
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

#[test]
fn prop_bug_no_in_process_sched_idle_and_ui_wins_over_noise() {
    let tmp = TempDir::new("no_sched_idle");
    let mut rng = Xorshift64::new(0x7777_8888_9999_AAAA);
    let noise_names = ["TTAdSdk", "AdPlugin", "TTNet-Log", "Pangolin", "LogReaper", "looper_monitor", "MonitorExecutor3", "TuringVerifyThread", "apm_upload", "NPTH-Dump", "UmengWorker", "gecko-io"];
    for i in 0..500 {
        let dir = tmp.0.join(format!("c{i}"));
        let proc_root = dir.join("proc");
        let work_dir = dir.join("work");
        fs::create_dir_all(&proc_root).unwrap();
        fs::create_dir_all(&work_dir).unwrap();
        write_mem(&proc_root, 200_000, 0);
        let pid = 30000 + i as i32;
        let mut threads: Vec<(i32, &str, i32)> = vec![
            (pid, "com.dragon.read", 0),
            (pid + 1, "RenderThread", 0),
            (pid + 2, "hwuiTask0", 0),
        ];
        for k in 0..4 {
            let n = noise_names[rng.usize_below(noise_names.len())];
            threads.push((pid + 10 + k, n, 0));
        }
        write_proc(&proc_root, pid, 10010, PACKAGE, 0, 'S', 120_000, &threads);
        let cfg = GuardConfig { proc_root, work_dir, ..Default::default() };
        let mut st = GuardState::new();
        let mut ops = MockOps::default();
        st.tick(&cfg, 1000, &mut ops);
        for &(tid, pol) in &ops.sched_calls {
            assert_eq!(pol, SCHED_OTHER, "INV-3: in-process thread tid={tid} got policy {pol}, expected SCHED_OTHER");
        }
        for &(tid, nice) in &ops.nice_calls {
            assert!((-10..=19).contains(&nice), "INV-7: nice {nice} out of bounds for tid={tid}");
            if tid == pid || tid == pid + 1 || tid == pid + 2 {
                assert!(nice <= -8, "INV-4: UI-critical tid={tid} demoted to {nice}");
            }
        }
        for tid in pid+10..pid+14 {
            assert!(ops.nice_calls.contains(&(tid, 19)));
            assert!(ops.ioprio_calls.contains(&(tid, vdfanqie::sys::IOPRIO_CLASS_IDLE, 0)));
        }
        // Steady-state tick must be idempotent (0 redundant syscalls)
        ops.nice_calls.clear(); ops.sched_calls.clear(); ops.ioprio_calls.clear(); ops.signals.clear();
        st.tick(&cfg, 2000, &mut ops);
        assert!(ops.nice_calls.is_empty() && ops.sched_calls.is_empty() && ops.ioprio_calls.is_empty() && ops.signals.is_empty(), "INV-7: steady-state tick emitted redundant syscalls");
    }
}

#[test]
fn prop_bug_telemetry_blocklist_vs_core_api_disjoint() {
    let core_hosts = [
        "api3-normal-hl.fqnovel.com", "api5-normal-hl.fqnovel.com",
        "api3-normal-sinfonlineb.fqnovel.com", "api5-normal-sinfonlineb.fqnovel.com",
        "lf3-reading.fqnovelpic.com", "p3-novel.byteimg.com", "p6-novel.byteimg.com",
        "reading.snssdk.com", "vcs.zijieapi.com", "gecko5-zb.zijieapi.com",
        "mssdk3-normal-lf.zijieapi.com", "tnc0-aliec2.zijieapi.com",
    ];
    for h in core_hosts {
        assert!(!vdfanqie_shim::is_blocked_telemetry_host(h), "INV-5: core host {h} must NEVER be blocked");
        assert!(!vdfanqie_shim::is_blocked_telemetry_host(&h.to_uppercase()), "INV-5: uppercase core host {h} blocked");
        assert!(!vdfanqie_shim::is_blocked_telemetry_host(&format!("{h}.")), "INV-5: trailing-dot core host {h} blocked");
    }
    for &b in vdfanqie_shim::BLOCKED_TELEMETRY_DOMAINS {
        assert!(vdfanqie_shim::is_blocked_telemetry_host(b), "INV-5: blocklist host {b} not blocked");
        assert!(vdfanqie_shim::is_blocked_telemetry_host(&b.to_uppercase()), "INV-5: uppercase {b} not blocked");
        assert!(vdfanqie_shim::is_blocked_telemetry_host(&format!("sub.{b}.")), "INV-5: subdomain+dot {b} not blocked");
        assert!(!vdfanqie_shim::is_blocked_telemetry_host(&format!("evil{b}")), "INV-5: label-prefix spoof evil{b} wrongly blocked");
    }
}

#[test]
fn prop_bug_new_noise_threads_demoted_without_touching_main() {
    for name in ["LogReaper", "looper_monitor", "MonitorExecutor3", "TuringVerifyThread"] {
        assert!(is_noise_thread(name), "guard is_noise_thread missed {name}");
        assert!(vdfanqie_shim::match_thread_nice(name).is_some(), "shim match_thread_nice missed {name}");
        assert!(is_ui_critical_thread(100, 100, name), "INV-4: tid==pid must override noise {name}");
    }
}

#[test]
fn test_unit_guard_and_manifest_moved() {
    assert!(is_ui_critical_thread(100, 100, "com.dragon.read"));
    assert!(is_ui_critical_thread(100, 105, "RenderThread"));
    assert!(is_ui_critical_thread(100, 106, "hwuiTask1"));
    assert!(!is_ui_critical_thread(100, 107, "OkHttp Dispatcher"));
    assert!(is_parasite_subprocess("com.dragon.read:push"));
    assert!(is_parasite_subprocess("com.dragon.read:pushservice"));
    assert!(!is_parasite_subprocess("com.dragon.read"));
    assert!(!is_parasite_subprocess("com.dragon.read:downloader"));

    let block = emit_appslim_block();
    for host in ["pw6", "k49", "legacy"] {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../host/{host}/boot/appslim.conf"));
        let content = fs::read_to_string(&p).expect("read appslim.conf");
        assert!(content.contains(block.trim()), "host/{host}/boot/appslim.conf out of sync");
    }
}

#[test]
fn bench_hot_paths() {
    use std::time::Instant;
    let iters = 200_000u32;
    let t0 = Instant::now();
    let mut hits = 0u32;
    for i in 0..iters {
        let h = if i & 1 == 0 { "api3-normal-hl.fqnovel.com" } else { "log5-applog-hl.fqnovel.com" };
        if vdfanqie_shim::is_blocked_telemetry_host(h) { hits += 1; }
    }
    let ns_domain = t0.elapsed().as_nanos() as f64 / iters as f64;
    assert_eq!(hits, iters / 2);

    let t1 = Instant::now();
    let mut nice_hits = 0u32;
    for i in 0..iters {
        let c = if i & 1 == 0 { "RenderThread" } else { "LogReaper" };
        if vdfanqie_shim::match_thread_nice(c).is_some() { nice_hits += 1; }
    }
    let ns_thr = t1.elapsed().as_nanos() as f64 / iters as f64;
    assert_eq!(nice_hits, iters / 2);
    eprintln!("BENCH: is_blocked_telemetry_host={ns_domain:.1}ns/op match_thread_nice={ns_thr:.1}ns/op");
    assert!(ns_domain < 5_000.0 && ns_thr < 5_000.0);
}

#[test]
fn prop_bug_external_sigcont_on_parasite_is_refrozen() {
    let tmp = TempDir::new("ext_sigcont");
    let proc_root = tmp.0.join("proc");
    let work_dir = tmp.0.join("work");
    fs::create_dir_all(&proc_root).unwrap();
    fs::create_dir_all(&work_dir).unwrap();
    write_mem(&proc_root, 200_000, 0);
    let pid = 31610;
    write_proc(&proc_root, pid, 10010, "com.dragon.read:push", 800, 'S', 120_000, &[]);
    let cfg = GuardConfig { proc_root: proc_root.clone(), work_dir, ..Default::default() };
    let mut st = GuardState::new();
    let mut ops = MockOps::default();

    st.tick(&cfg, 1000, &mut ops);
    assert_eq!(ops.signals, vec![(pid, SIGSTOP)]);
    // Kernel transitions state to 'T'
    write_proc(&proc_root, pid, 10010, "com.dragon.read:push", 800, 'T', 120_000, &[]);
    ops.signals.clear();
    st.tick(&cfg, 3500, &mut ops);
    assert!(ops.signals.is_empty(), "must not re-SIGSTOP while state == 'T'");

    // External SIGCONT wakes parasite back to 'S'
    write_proc(&proc_root, pid, 10010, "com.dragon.read:push", 800, 'S', 120_000, &[]);
    st.tick(&cfg, 6000, &mut ops);
    assert_eq!(ops.signals, vec![(pid, SIGSTOP)], "must immediately re-SIGSTOP after external SIGCONT");
}

#[test]
fn prop_bug_mono_ms_monotonic_and_not_saturated() {
    let t0 = vdfanqie::sys::mono_ms();
    std::thread::sleep(std::time::Duration::from_millis(15));
    let t1 = vdfanqie::sys::mono_ms();
    assert!(t0 > 0 && t0 < i64::MAX / 2, "mono_ms() saturated or invalid: {t0}");
    assert!(t1 >= t0 + 10, "mono_ms() did not advance: t0={t0} t1={t1}");
}

#[test]
fn prop_prefault_fanqie_safe_and_counts() {
    let tmp = TempDir::new("prefault");
    assert_eq!(vdfanqie::guard::prefault_fanqie(&tmp.0.join("missing")), 0);
    fs::create_dir_all(tmp.0.join("oat/arm")).unwrap();
    fs::create_dir_all(tmp.0.join("lib/arm")).unwrap();
    fs::write(tmp.0.join("oat/arm/base.odex"), b"odex").unwrap();
    fs::write(tmp.0.join("oat/arm/base.art"), b"art").unwrap();
    fs::write(tmp.0.join("base.apk"), b"apk").unwrap();
    fs::write(tmp.0.join("lib/arm/libtest.so"), b"so").unwrap();
    fs::write(tmp.0.join("lib/arm/readme.txt"), b"txt").unwrap();
    assert_eq!(vdfanqie::guard::prefault_fanqie(&tmp.0), 4);
    fs::File::create(tmp.0.join("oat/arm/base.odex")).unwrap().set_len(218 * 1024 * 1024).unwrap();
    assert_eq!(vdfanqie::guard::prefault_fanqie(&tmp.0), 3);
}

#[test]
fn foreground_signal_wins_over_stale_profile_and_oom_adj() {
    let tmp = TempDir::new("foreground");
    let cfg = GuardConfig { proc_root: tmp.0.join("proc"), work_dir: tmp.0.join("work"), ..Default::default() };
    fs::create_dir_all(cfg.work_dir.join("kfb")).unwrap();
    let fg = cfg.work_dir.join("kfb/fg");
    let profile = cfg.work_dir.join("appprof.pkg");
    let mut guard = GuardState::new();
    let mut ops = MockOps::default();
    write_proc(&cfg.proc_root, 1000, 10123, PACKAGE, 900, 'S', 1234, &[(1000, "main", 0)]);
    fs::write(&profile, "home").unwrap();
    fs::write(&fg, PACKAGE).unwrap();
    assert_eq!(guard.tick(&cfg, 1000, &mut ops).boosted_count, 1);
    fs::write(&profile, PACKAGE).unwrap();
    fs::write(&fg, "home").unwrap();
    fs::write(cfg.proc_root.join("1000/oom_score_adj"), "0").unwrap();
    assert!(!guard.tick(&cfg, 2000, &mut ops).fanqie_fg);
    assert!(ops.nice_calls.contains(&(1000, 0)));
    fs::write(&fg, "").unwrap();
    assert!(guard.tick(&cfg, 3000, &mut ops).fanqie_fg);
}

#[test]
fn ad_prefixes_leave_shared_workers_alone() {
    for name in ["TTAdSdk-init", "Pangolin", "ttnet_log", "TTNet-Metrics", "AdPlugin", "OpenAdSDK", "Gecko-io"] {
        for comm in [name.to_lowercase(), name.to_uppercase()] {
            assert!(is_noise_thread(&comm));
            assert_eq!(match_thread_nice(&comm), Some(19));
        }
    }
    for name in ["TTNet", "TTNet-IO", "ChapterDownload", "PluginLoader", "ReaderThread", "Search", "Login"] {
        assert!(!is_noise_thread(name));
        assert_eq!(match_thread_nice(name), None);
    }
}

#[test]
fn shim_status_reads_only_live_main_namespace() {
    let tmp = TempDir::new("shim");
    write_mem(&tmp.0, 300_000, 0);
    write_proc(&tmp.0, 4321, 10010, PACKAGE, 0, 'S', 123, &[]);
    let path = tmp.0.join("4321/root/data/data/com.dragon.read/cache/ttnet/vdfanqie_shim.status");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let status = || {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_vdfanqie"))
            .args(["status", "--proc-root"]).arg(&tmp.0).output().unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap()
    };
    assert!(status().contains("shim: unavailable"));
    fs::write(&path, "pid=1234 dns_hits=999\n").unwrap();
    assert!(!status().contains("999"));
    fs::write(&path, "pid=4321 dns_hits=42\n").unwrap();
    assert!(status().contains("shim: pid=4321 dns_hits=42"));
    fs::write(tmp.0.join("4321/status"), "Uid:\t10010\nNSpid:\t4321 1234 1717\n").unwrap();
    for pid in [4321, 1717, 1234, 171, 17170, 4581] {
        fs::write(&path, format!("pid={pid} dns_hits=26\n")).unwrap();
        assert_eq!(status().contains("dns_hits=26"), matches!(pid, 4321 | 1717));
    }
}

#[test]
fn shim_info_reports_domains_and_handles_closed_pipe() {
    use std::process::Command;
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_vdfanqie"));
    cmd.arg("shim-info");
    let output = cmd.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    let mut lines = text.lines();
    assert!(lines.next().unwrap().contains("28 blocked telemetry domains"));
    for domain in vdfanqie_shim::BLOCKED_TELEMETRY_DOMAINS {
        assert_eq!(lines.next().unwrap(), format!("  block: {domain}"));
    }
    assert_eq!(lines.next(), None);
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    assert!(cmd.stdout(writer).status().unwrap().success());
}
