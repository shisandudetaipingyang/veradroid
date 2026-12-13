// SPDX-License-Identifier: GPL-3.0-or-later
use std::{env, io::{self, Write}, path::{Path, PathBuf}, process, sync::atomic::{AtomicBool, Ordering}, thread, time::Duration};
use vdfanqie::{axml, guard::{prefault_fanqie, GuardConfig, GuardState}, manifest::{emit_appslim_block, is_parasite_subprocess, DISPLAY_PROFILE, PACKAGE, SLIM_COMPONENTS, TARGET_VERSION_CODE, TARGET_VERSION_NAME}, procfs::{read_mem_snapshot, scan_android_procs}, sys::{mono_ms, LinuxOps}};
static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);
extern "C" fn handle_sig(_: i32) { STOP_REQUESTED.store(true, Ordering::SeqCst); }
extern "C" { fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize; }
fn usage() {
    eprintln!("vdfanqie - VeraDroid Rust adaptation engine for {PACKAGE} {TARGET_VERSION_NAME} ({TARGET_VERSION_CODE})\nUsage:\n  vdfanqie inspect-apk <apk_path>\n  vdfanqie emit-appslim\n  vdfanqie guard [-w <work_dir>] [--proc-root <dir>] [--tick-ms <ms>] [--once]\n  vdfanqie status [-w <work_dir>] [--proc-root <dir>]\n  vdfanqie shim-info");
}
fn cmd_inspect_apk(apk_path: &Path) -> i32 {
    let Ok(r) = axml::inspect_apk(apk_path) else { eprintln!("inspect-apk failed"); return 1; };
    println!("package:      {}\nversionCode:  {}\nversionName:  {}\ndex:          {} files ({:.1} MB)\ncomponents:   {} total\ndisplay_prof: {DISPLAY_PROFILE}",
        r.package, r.version_code, r.version_name, r.dex_count, r.dex_bytes as f64 / 1048576.0, r.components.len());
    let missing: Vec<_> = SLIM_COMPONENTS.iter().filter(|s| !r.components.iter().any(|c| c.name == s.name)).map(|s| s.name).collect();
    println!("slim_cov:     {}/{} matched", SLIM_COMPONENTS.len() - missing.len(), SLIM_COMPONENTS.len());
    for m in &missing { eprintln!("MISSING_COMPONENT: {m}"); }
    if missing.is_empty() { 0 } else { 2 }
}
fn cmd_status(cfg: &GuardConfig) -> i32 {
    let (mem, procs) = (read_mem_snapshot(&cfg.proc_root), scan_android_procs(&cfg.proc_root, false));
    println!("mem: total={} kB avail={} kB swap_free={}/{} kB pgmajfault={}", mem.mem_total_kb, mem.mem_available_kb, mem.swap_free_kb, mem.swap_total_kb, mem.pgmajfault);
    let mut found = 0usize;
    for p in procs.iter().filter(|p| p.cmdline.starts_with(PACKAGE)) {
        found += 1;
        if p.cmdline == PACKAGE {
            // Follow the app mount namespace so tmpfs is visible from the host.
            let path = cfg.proc_root.join(format!("{}/root{}", p.pid, vdfanqie_shim::STATUS_PATH));
            let mut buf = [0; 256];
            let line = std::fs::File::open(path).and_then(|mut f| std::io::Read::read(&mut f, &mut buf)).ok()
                .and_then(|n| std::str::from_utf8(&buf[..n]).ok()).map(str::trim)
                .filter(|s| !s.contains(char::is_control))
                .filter(|s| s.starts_with(&format!("pid={} ", p.pid))
                    || p.ns_pid.is_some_and(|pid| s.starts_with(&format!("pid={pid} "))));
            println!("  shim: {}", line.unwrap_or("unavailable"));
        }
        let kind = if p.cmdline == PACKAGE { "main" } else if is_parasite_subprocess(&p.cmdline) { "parasite" } else { "subproc" };
        println!("  pid={} uid={} adj={} state={} rss={}kB kind={} cmd={}", p.pid, p.uid, p.oom_score_adj, p.state, p.rss_kb, kind, p.cmdline);
    }
    if found == 0 { println!("  (no running {PACKAGE} processes)"); }
    0
}
fn cmd_guard(cfg: &GuardConfig, once: bool) -> i32 {
    unsafe { signal(2, handle_sig); signal(15, handle_sig); }
    let _ = prefault_fanqie(Path::new("/mnt/base-us/system/veradroid/data/app/com.dragon.read-1"));
    let (mut state, mut ops) = (GuardState::new(), LinuxOps);
    loop {
        let s = state.tick(cfg, mono_ms(), &mut ops);
        if once {
            println!("tick: fg={} sprint={} avail={}kB pgmaj_d={} boosted={} frozen={}", s.fanqie_fg, s.touch_sprint, s.mem_avail_kb, s.pgmajfault_delta, s.boosted_count, s.frozen_count);
            state.shutdown(&mut ops); return 0;
        }
        if STOP_REQUESTED.load(Ordering::SeqCst) { state.shutdown(&mut ops); return 0; }
        thread::sleep(Duration::from_millis(cfg.tick_ms));
        if STOP_REQUESTED.load(Ordering::SeqCst) { state.shutdown(&mut ops); return 0; }
    }
}
fn parse_common_flags(args: &[String]) -> Result<(GuardConfig, bool), String> {
    let mut cfg = GuardConfig::default();
    if let Ok(csv) = env::var("VDMEMD_EXCLUDE") { cfg.excludes.extend(csv.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)); }
    let (mut once, mut i) = (false, 0);
    while i < args.len() {
        match args[i].as_str() {
            "-w" | "--work-dir" => { i += 1; cfg.work_dir = PathBuf::from(args.get(i).ok_or("missing value for -w")?); }
            "--proc-root" => { i += 1; cfg.proc_root = PathBuf::from(args.get(i).ok_or("missing value for --proc-root")?); }
            "--tick-ms" => { i += 1; cfg.tick_ms = args.get(i).ok_or("missing value for --tick-ms")?.parse().map_err(|_| "invalid --tick-ms")?; }
            "--once" => once = true,
            other => return Err(format!("unknown flag: {other}")),
        }
        i += 1;
    }
    Ok((cfg, once))
}
// println! panics on a closed output pipe, which aborts release builds.
fn write_shim_info(mut out: impl Write) -> io::Result<()> {
    let domains = vdfanqie_shim::BLOCKED_TELEMETRY_DOMAINS;
    writeln!(out, "libvdfanqie_shim.so: setpriority clamp + Skia 8MB/16384 + selective fastio + {} blocked telemetry domains", domains.len())?;
    for d in domains { writeln!(out, "  block: {d}")?; }
    out.flush()
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let code = match args.get(1).map(String::as_str) {
        Some("inspect-apk") => args.get(2).map_or_else(|| { usage(); 1 }, |p| cmd_inspect_apk(Path::new(p))),
        Some("shim-info") => match write_shim_info(io::stdout().lock()) {
            Ok(()) => 0,
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => 0,
            Err(e) => { let _ = writeln!(io::stderr(), "shim-info: {e}"); 1 }
        },
        Some("emit-appslim") => { print!("{}", emit_appslim_block()); 0 }
        Some("guard") => parse_common_flags(&args[2..]).map_or_else(|e| { eprintln!("error: {e}"); 1 }, |(c, o)| cmd_guard(&c, o)),
        Some("status") => parse_common_flags(&args[2..]).map_or_else(|e| { eprintln!("error: {e}"); 1 }, |(c, _)| cmd_status(&c)),
        _ => { usage(); 1 }
    };
    process::exit(code);
}
