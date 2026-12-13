// SPDX-License-Identifier: GPL-3.0-or-later
use std::{ffi::c_long, fs::File, os::unix::io::AsRawFd, path::Path, time::{SystemTime, UNIX_EPOCH}};
pub const PRIO_PROCESS: i32 = 0; pub const SCHED_OTHER: i32 = 0; pub const SCHED_IDLE: i32 = 5;
pub const IOPRIO_WHO_PROCESS: i32 = 1; pub const IOPRIO_CLASS_BE: i32 = 2; pub const IOPRIO_CLASS_IDLE: i32 = 3;
pub const SIGKILL: i32 = 9; pub const SIGSTOP: i32 = 19; pub const SIGCONT: i32 = 18;
#[cfg(target_arch = "x86_64")] const SYS_IOPRIO_SET: c_long = 251; #[cfg(target_arch = "arm")] const SYS_IOPRIO_SET: c_long = 314; #[cfg(target_arch = "aarch64")] const SYS_IOPRIO_SET: c_long = 30;
#[inline] pub fn ioprio_val(class: i32, data: i32) -> i32 { (class << 13) | (data & 0x1fff) }
pub trait SysOps { fn set_nice(&mut self, tid: i32, nice: i32) -> bool; fn set_sched(&mut self, tid: i32, policy: i32) -> bool; fn set_ioprio(&mut self, tid: i32, class: i32, data: i32) -> bool; fn send_signal(&mut self, pid: i32, sig: i32) -> bool; }
pub struct LinuxOps;
#[repr(C)] struct SchedParam { sched_priority: i32 }
#[repr(C)] struct Timespec { tv_sec: std::ffi::c_long, tv_nsec: std::ffi::c_long }
extern "C" { fn setpriority(w: i32, who: u32, p: i32) -> i32; fn sched_setscheduler(pid: i32, pol: i32, p: *const SchedParam) -> i32; fn kill(pid: i32, sig: i32) -> i32; fn syscall(num: c_long, ...) -> c_long; fn clock_gettime(c: i32, tp: *mut Timespec) -> i32; fn posix_fadvise(fd: i32, off: i64, len: i64, adv: i32) -> i32; }
// On ARMv7 an i64 syscall number shifts every variadic argument by one register.
#[cfg(test)]
const _: unsafe extern "C" fn(c_long, ...) -> c_long = syscall;

pub fn mono_ms() -> i64 {
    let mut ts = Timespec { tv_sec: 0, tv_nsec: 0 };
    if unsafe { clock_gettime(1, &mut ts) } == 0 { (ts.tv_sec as i64).saturating_mul(1000).saturating_add((ts.tv_nsec as i64) / 1_000_000) }
    else { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64) }
}
impl SysOps for LinuxOps {
    fn set_nice(&mut self, tid: i32, nice: i32) -> bool { unsafe { setpriority(PRIO_PROCESS, tid as u32, nice) == 0 } }
    fn set_sched(&mut self, tid: i32, policy: i32) -> bool { unsafe { sched_setscheduler(tid, policy, &SchedParam { sched_priority: 0 }) == 0 } }
    fn set_ioprio(&mut self, tid: i32, class: i32, data: i32) -> bool { unsafe { syscall(SYS_IOPRIO_SET, IOPRIO_WHO_PROCESS, tid, ioprio_val(class, data)) == 0 } }
    fn send_signal(&mut self, pid: i32, sig: i32) -> bool { unsafe { kill(pid, sig) == 0 } }
}

pub fn fadvise_willneed(p: &Path) -> bool { File::open(p).is_ok_and(|f| unsafe { posix_fadvise(f.as_raw_fd(), 0, 0, 3) == 0 }) }
