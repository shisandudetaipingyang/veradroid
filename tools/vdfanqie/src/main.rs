// SPDX-License-Identifier: GPL-3.0-or-later
//! `vdfanqie` — VeraDroid Rust zero-jank & appslim adaptation tool for 番茄免费小说 5.6.3.32.

mod axml;
mod guard;
mod manifest;
mod procfs;
mod sys;

use std::env;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use guard::{GuardConfig, GuardState};
use manifest::{
    emit_appslim_block, is_parasite_subprocess, DISPLAY_PROFILE, PACKAGE, SLIM_COMPONENTS,
    TARGET_VERSION_CODE, TARGET_VERSION_NAME,
};
use procfs::{read_mem_snapshot, scan_android_procs};
use sys::{mono_ms, LinuxOps};

static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_sig(_sig: i32) {
    STOP_REQUESTED.store(true, Ordering::SeqCst);
}

extern "C" {
    fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
}

fn install_signal_handlers() {
    const SIGINT: i32 = 2;
    const SIGTERM: i32 = 15;
    unsafe {
        signal(SIGINT, handle_sig);
        signal(SIGTERM, handle_sig);
    }
}

fn usage() {
    eprintln!(
        "vdfanqie - VeraDroid Rust adaptation engine for {} {} ({})\n\
         Usage:\n  \
           vdfanqie inspect-apk <apk_path>\n  \
           vdfanqie emit-appslim\n  \
           vdfanqie guard [-w <work_dir>] [--proc-root <dir>] [--tick-ms <ms>] [--once]\n  \
           vdfanqie status [-w <work_dir>] [--proc-root <dir>]\n  \
           vdfanqie shim-info",
        PACKAGE, TARGET_VERSION_NAME, TARGET_VERSION_CODE
    );
}

fn cmd_inspect_apk(apk_path: &Path) -> i32 {
    match axml::inspect_apk(apk_path) {
        Ok(rep) => {
            println!("package:      {}", rep.package);
            println!("versionCode:  {}", rep.version_code);
            println!("versionName:  {}", rep.version_name);
            println!(
                "dex:          {} files ({:.1} MB)",
                rep.dex_count,
                rep.dex_bytes as f64 / (1024.0 * 1024.0)
            );
            println!("components:   {} total", rep.components.len());
            println!("display_prof: {}", DISPLAY_PROFILE);

            let mut missing = Vec::new();
            for spec in SLIM_COMPONENTS {
                if !rep.components.iter().any(|c| c.name == spec.name) {
                    missing.push(spec.name);
                }
            }
            println!(
                "slim_cov:     {}/{} matched",
                SLIM_COMPONENTS.len() - missing.len(),
                SLIM_COMPONENTS.len()
            );
            if !missing.is_empty() {
                for m in &missing {
                    eprintln!("MISSING_COMPONENT: {m}");
                }
                return 2;
            }
            0
        }
        Err(e) => {
            eprintln!("inspect-apk failed: {e}");
            1
        }
    }
}

fn cmd_status(cfg: &GuardConfig) -> i32 {
    let mem = read_mem_snapshot(&cfg.proc_root);
    let procs = scan_android_procs(&cfg.proc_root, false);
    println!(
        "mem: total={} kB avail={} kB swap_free={}/{} kB pgmajfault={}",
        mem.mem_total_kb, mem.mem_available_kb, mem.swap_free_kb, mem.swap_total_kb, mem.pgmajfault
    );
    let mut found = 0usize;
    for p in procs.iter().filter(|p| p.cmdline.starts_with(PACKAGE)) {
        found += 1;
        let kind = if p.cmdline == PACKAGE {
            "main"
        } else if is_parasite_subprocess(&p.cmdline) {
            "parasite"
        } else {
            "subproc"
        };
        println!(
            "  pid={} uid={} adj={} state={} rss={}kB kind={} cmd={}",
            p.pid, p.uid, p.oom_score_adj, p.state, p.rss_kb, kind, p.cmdline
        );
    }
    if found == 0 {
        println!("  (no running {} processes)", PACKAGE);
    }
    0
}

fn cmd_guard(cfg: &GuardConfig, once: bool) -> i32 {
    install_signal_handlers();
    let mut state = GuardState::new();
    let mut ops = LinuxOps;

    loop {
        let now = mono_ms();
        let stats = state.tick(cfg, now, &mut ops);
        if once {
            println!(
                "tick: fg={} sprint={} avail={}kB pgmaj_d={} boosted={} frozen={}",
                stats.fanqie_fg,
                stats.touch_sprint,
                stats.mem_avail_kb,
                stats.pgmajfault_delta,
                stats.boosted_count,
                stats.frozen_count
            );
            state.shutdown(&mut ops);
            break;
        }
        if STOP_REQUESTED.load(Ordering::SeqCst) {
            state.shutdown(&mut ops);
            break;
        }
        thread::sleep(Duration::from_millis(cfg.tick_ms));
        if STOP_REQUESTED.load(Ordering::SeqCst) {
            state.shutdown(&mut ops);
            break;
        }
    }
    0
}

fn parse_common_flags(args: &[String]) -> Result<(GuardConfig, bool), String> {
    let mut cfg = GuardConfig::default();
    if let Ok(csv) = env::var("VDMEMD_EXCLUDE") {
        for item in csv.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            cfg.excludes.insert(item.to_string());
        }
    }
    let mut once = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-w" | "--work-dir" => {
                i += 1;
                cfg.work_dir = PathBuf::from(args.get(i).ok_or("missing value for -w")?);
            }
            "--proc-root" => {
                i += 1;
                cfg.proc_root = PathBuf::from(args.get(i).ok_or("missing value for --proc-root")?);
            }
            "--tick-ms" => {
                i += 1;
                cfg.tick_ms = args
                    .get(i)
                    .ok_or("missing value for --tick-ms")?
                    .parse::<u64>()
                    .map_err(|_| "invalid --tick-ms")?;
            }
            "--once" => once = true,
            other => return Err(format!("unknown flag: {other}")),
        }
        i += 1;
    }
    Ok((cfg, once))
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let Some(sub) = args.get(1).map(String::as_str) else {
        usage();
        process::exit(1);
    };

    let code = match sub {
        "inspect-apk" => {
            let Some(p) = args.get(2) else {
                usage();
                process::exit(1);
            };
            cmd_inspect_apk(Path::new(p))
        }
        "shim-info" => {
            println!("libvdfanqie_shim.so: setpriority clamp + Skia 8MB/16384 + selective fastio + {} blocked telemetry domains", vdfanqie_shim::BLOCKED_TELEMETRY_DOMAINS.len());
            for d in vdfanqie_shim::BLOCKED_TELEMETRY_DOMAINS {
                println!("  block: {d}");
            }
            0
        }
        "emit-appslim" => {
            print!("{}", emit_appslim_block());
            0
        }
        "status" => match parse_common_flags(&args[2..]) {
            Ok((cfg, _)) => cmd_status(&cfg),
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        "guard" => match parse_common_flags(&args[2..]) {
            Ok((cfg, once)) => cmd_guard(&cfg, once),
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        "-h" | "--help" => {
            usage();
            0
        }
        _ => {
            usage();
            1
        }
    };
    process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn test_real_56332_apk_matches_all_slim_components() {
        let apk = Path::new("/mnt/e/web_downlod/upload37-com.dragon.read.56332.apk");
        if !apk.exists() {
            return;
        }
        let rep = axml::inspect_apk(apk).expect("inspect real 5.6.3.32 APK");
        assert_eq!(rep.package, PACKAGE);
        assert_eq!(rep.version_code, TARGET_VERSION_CODE);
        assert_eq!(rep.version_name, TARGET_VERSION_NAME);
        assert_eq!(rep.dex_count, 9);

        let manifest_names: HashSet<&str> =
            rep.components.iter().map(|c| c.name.as_str()).collect();
        for spec in SLIM_COMPONENTS {
            assert!(
                manifest_names.contains(spec.name),
                "component {} missing from 5.6.3.32 APK",
                spec.name
            );
        }
    }

    #[test]
    fn test_thread_and_subprocess_classifiers() {
        assert!(manifest::is_ui_critical_thread(100, 100, "com.dragon.read"));
        assert!(manifest::is_ui_critical_thread(100, 105, "RenderThread"));
        assert!(manifest::is_ui_critical_thread(100, 106, "hwuiTask1"));
        assert!(!manifest::is_ui_critical_thread(100, 107, "OkHttp Dispatcher"));

        assert!(manifest::is_noise_thread("apm_memory_upload"));
        assert!(manifest::is_noise_thread("NPTH-Dump"));
        assert!(manifest::is_noise_thread("UmengWorker"));
        assert!(!manifest::is_noise_thread("RenderThread"));
        assert!(!manifest::is_noise_thread("AudioTrack"));

        assert!(is_parasite_subprocess("com.dragon.read:push"));
        assert!(is_parasite_subprocess("com.dragon.read:pushservice"));
        assert!(is_parasite_subprocess("com.dragon.read:smp"));
        assert!(is_parasite_subprocess("com.dragon.read:miniapp0"));
        assert!(!is_parasite_subprocess("com.dragon.read"));
        assert!(!is_parasite_subprocess("com.dragon.read:downloader"));
        assert!(!is_parasite_subprocess("com.dragon.read:sandboxed_process1"));
    }
}

#[cfg(test)]
mod sync_tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_appslim_conf_synced_with_emit() {
        let block = emit_appslim_block();
        for host in ["pw6", "k49", "legacy"] {
            let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join(format!("../../host/{host}/boot/appslim.conf"));
            let content = fs::read_to_string(&p).expect("read appslim.conf");
            assert!(
                content.contains(block.trim()),
                "host/{host}/boot/appslim.conf is out of sync with vdfanqie emit-appslim"
            );
        }
    }
}
