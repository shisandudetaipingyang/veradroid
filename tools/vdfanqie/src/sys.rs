// SPDX-License-Identifier: GPL-3.0-or-later
//! Safe Linux syscall wrappers and testable `SysOps` abstraction.

use std::time::{SystemTime, UNIX_EPOCH};

pub const PRIO_PROCESS: i32 = 0;
pub const SCHED_OTHER: i32 = 0;
pub const SCHED_IDLE: i32 = 5;

pub const IOPRIO_WHO_PROCESS: i32 = 1;
pub const IOPRIO_CLASS_BE: i32 = 2;
pub const IOPRIO_CLASS_IDLE: i32 = 3;

pub const SIGKILL: i32 = 9;
pub const SIGSTOP: i32 = 19;
pub const SIGCONT: i32 = 18;

#[cfg(target_arch = "x86_64")]
const SYS_IOPRIO_SET: i64 = 251;
#[cfg(target_arch = "arm")]
const SYS_IOPRIO_SET: i64 = 314;
#[cfg(target_arch = "aarch64")]
const SYS_IOPRIO_SET: i64 = 30;

#[inline]
pub fn ioprio_val(class: i32, data: i32) -> i32 {
    (class << 13) | (data & 0x1fff)
}

pub trait SysOps {
    fn set_nice(&mut self, tid: i32, nice: i32) -> bool;
    fn set_sched(&mut self, tid: i32, policy: i32) -> bool;
    fn set_ioprio(&mut self, tid: i32, class: i32, data: i32) -> bool;
    fn send_signal(&mut self, pid: i32, sig: i32) -> bool;
}

pub struct LinuxOps;

#[repr(C)]
struct SchedParam {
    sched_priority: i32,
}

#[repr(C)]
struct Timespec {
    tv_sec: i64,
    tv_nsec: i64,
}

extern "C" {
    fn setpriority(which: i32, who: u32, prio: i32) -> i32;
    fn sched_setscheduler(pid: i32, policy: i32, param: *const SchedParam) -> i32;
    fn kill(pid: i32, sig: i32) -> i32;
    fn syscall(num: i64, ...) -> i64;
    fn clock_gettime(clk_id: i32, tp: *mut Timespec) -> i32;
}

pub fn mono_ms() -> i64 {
    let mut ts = Timespec { tv_sec: 0, tv_nsec: 0 };
    const CLOCK_MONOTONIC: i32 = 1;
    let rc = unsafe { clock_gettime(CLOCK_MONOTONIC, &mut ts) };
    if rc == 0 {
        ts.tv_sec.saturating_mul(1000).saturating_add(ts.tv_nsec / 1_000_000)
    } else {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }
}

impl SysOps for LinuxOps {
    fn set_nice(&mut self, tid: i32, nice: i32) -> bool {
        unsafe { setpriority(PRIO_PROCESS, tid as u32, nice) == 0 }
    }

    fn set_sched(&mut self, tid: i32, policy: i32) -> bool {
        let param = SchedParam { sched_priority: 0 };
        unsafe { sched_setscheduler(tid, policy, &param) == 0 }
    }

    fn set_ioprio(&mut self, tid: i32, class: i32, data: i32) -> bool {
        let val = ioprio_val(class, data);
        unsafe { syscall(SYS_IOPRIO_SET, IOPRIO_WHO_PROCESS, tid, val) == 0 }
    }

    fn send_signal(&mut self, pid: i32, sig: i32) -> bool {
        unsafe { kill(pid, sig) == 0 }
    }
}
