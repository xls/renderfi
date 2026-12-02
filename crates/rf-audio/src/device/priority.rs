//! Real-time priority for audio threads that the program makes itself.
//!
//! Threads that the sound system makes (PipeWire's data thread, CoreAudio's
//! IO thread, AAudio's callback thread) already run at real-time priority;
//! only our own threads need this (the ALSA and WASAPI hosts, and the null
//! host's thread).
//!
//! - **Linux**: `SCHED_FIFO` through `pthread_setschedparam` when the
//!   process may (an `RLIMIT_RTPRIO` above 0, or root); else rtkit over the
//!   system D-Bus (feature `rtkit`), as PipeWire and JACK clients do.
//! - **Windows**: MMCSS, the "Pro Audio" task (`avrt.dll`).
//! - **macOS and iOS**: the Mach time-constraint policy with the buffer's
//!   period.
//!
//! Every call is best effort: a refusal leaves the thread as it was, and
//! [`Promotion`] says what happened.

/// What [`promote_current_thread`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Promotion {
    /// The thread runs at real-time priority (and how: "SCHED_FIFO 70",
    /// "rtkit 20", "MMCSS Pro Audio", "time constraint").
    RealTime(String),
    /// The system said no, or this OS has no way: the thread keeps its
    /// normal priority. The text says why.
    Refused(String),
}

impl Promotion {
    pub fn is_real_time(&self) -> bool {
        matches!(self, Promotion::RealTime(_))
    }
}

/// A handle to undo the promotion when the thread ends (MMCSS needs it).
/// Dropping it reverts. Must be dropped on the thread that made it.
pub struct PromotionGuard {
    #[cfg(windows)]
    mmcss: Option<isize>,
}

impl Drop for PromotionGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Some(h) = self.mmcss.take() {
            win::revert(h);
        }
    }
}

/// Raises the calling thread to real-time priority for audio that runs
/// `buffer_frames` per callback at `sample_rate`. Call it at the start of
/// the audio thread, not from the callback.
pub fn promote_current_thread(sample_rate: u32, buffer_frames: u32) -> (Promotion, PromotionGuard) {
    let _period_ns = (buffer_frames.max(1) as u64 * 1_000_000_000) / sample_rate.max(1) as u64;
    #[cfg(target_os = "linux")]
    {
        (linux::promote(), PromotionGuard {})
    }
    #[cfg(windows)]
    {
        match win::promote() {
            Ok(h) => (Promotion::RealTime("MMCSS Pro Audio".into()), PromotionGuard { mmcss: Some(h) }),
            Err(e) => (Promotion::Refused(e), PromotionGuard { mmcss: None }),
        }
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        (mac::promote(_period_ns), PromotionGuard {})
    }
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos", target_os = "ios")))]
    {
        (Promotion::Refused("no real-time priority on this OS".into()), PromotionGuard {})
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::Promotion;
    use std::ffi::{c_int, c_long};

    #[repr(C)]
    struct SchedParam {
        priority: c_int,
    }

    #[repr(C)]
    struct Rlimit {
        cur: u64,
        max: u64,
    }

    const SCHED_FIFO: c_int = 1;
    const SCHED_RESET_ON_FORK: c_int = 0x4000_0000;
    const RLIMIT_RTPRIO: c_int = 14;
    const RLIMIT_RTTIME: c_int = 15;
    const SYS_GETTID: c_long = if cfg!(target_arch = "aarch64") { 178 } else { 186 };

    unsafe extern "C" {
        fn pthread_self() -> usize;
        fn pthread_setschedparam(thread: usize, policy: c_int, param: *const SchedParam) -> c_int;
        fn getrlimit(resource: c_int, rlim: *mut Rlimit) -> c_int;
        fn setrlimit(resource: c_int, rlim: *const Rlimit) -> c_int;
        fn syscall(n: c_long, ...) -> c_long;
    }

    /// The priority we ask for: high, but under the system's own threads
    /// (PipeWire's data thread uses 88 by default, JACK 70 to 80).
    const WANT: i32 = 70;

    pub fn promote() -> Promotion {
        let mut lim = Rlimit { cur: 0, max: 0 };
        // SAFETY: plain libc calls with valid pointers.
        let rtprio = if unsafe { getrlimit(RLIMIT_RTPRIO, &mut lim) } == 0 { lim.cur } else { 0 };
        let direct = WANT.min(if rtprio == u64::MAX { 99 } else { rtprio as i32 });
        if direct > 0 {
            let p = SchedParam { priority: direct };
            // SAFETY: the calling thread's own handle and a valid parameter.
            let r = unsafe { pthread_setschedparam(pthread_self(), SCHED_FIFO | SCHED_RESET_ON_FORK, &p) };
            if r == 0 {
                return Promotion::RealTime(format!("SCHED_FIFO {direct}"));
            }
        }
        rtkit()
    }

    #[cfg(feature = "rtkit")]
    fn rtkit() -> Promotion {
        use rf_dbus::{Connection, Message, Value};
        use std::time::Duration;
        const DEST: &str = "org.freedesktop.RealtimeKit1";
        const PATH: &str = "/org/freedesktop/RealtimeKit1";
        let t = Duration::from_millis(500);
        let mut c = match Connection::open("unix:path=/run/dbus/system_bus_socket") {
            Ok(c) => c,
            Err(e) => return Promotion::Refused(format!("no SCHED_FIFO limit and no system bus for rtkit: {e:?}")),
        };
        let max = c.get_property(DEST, PATH, DEST, "MaxRealtimePriority", t).ok().and_then(|v| v.unwrap_variant().as_i64()).unwrap_or(20);
        let rttime = c.get_property(DEST, PATH, DEST, "RTTimeUSecMax", t).ok().and_then(|v| v.unwrap_variant().as_i64()).unwrap_or(200_000);
        // rtkit only helps threads whose process has a CPU time limit for
        // real-time threads (so a stuck thread cannot hang the machine).
        let lim = Rlimit { cur: rttime as u64, max: rttime as u64 };
        // SAFETY: a valid pointer.
        unsafe { setrlimit(RLIMIT_RTTIME, &lim) };
        // SAFETY: gettid has no arguments.
        let tid = unsafe { syscall(SYS_GETTID) } as u64;
        let prio = (max as u32).min(WANT as u32);
        let msg = Message::call(Some(DEST), PATH, DEST, "MakeThreadRealtime").with_args(&[Value::U64(tid), Value::U32(prio)]);
        match c.call(msg, t) {
            Ok(_) => Promotion::RealTime(format!("rtkit {prio}")),
            Err(e) => Promotion::Refused(format!("rtkit said no: {e:?}")),
        }
    }

    #[cfg(not(feature = "rtkit"))]
    fn rtkit() -> Promotion {
        // keep the imports used
        let _ = (RLIMIT_RTTIME, SYS_GETTID, setrlimit as unsafe extern "C" fn(c_int, *const Rlimit) -> c_int, syscall as unsafe extern "C" fn(c_long, ...) -> c_long);
        Promotion::Refused("no RLIMIT_RTPRIO and the rtkit feature is off".into())
    }
}

#[cfg(windows)]
mod win {
    rf_syslib::syslib! {
        struct Avrt {
            dynamic: ["avrt.dll"],
            fn AvSetMmThreadCharacteristicsW(task: *const u16, index: *mut u32) -> isize;
            fn AvRevertMmThreadCharacteristics(handle: isize) -> i32;
        }
    }

    pub fn promote() -> Result<isize, String> {
        let avrt = Avrt::get()?;
        let task: Vec<u16> = "Pro Audio".encode_utf16().chain(Some(0)).collect();
        let mut index = 0u32;
        // SAFETY: a null-ended UTF-16 name and a valid out pointer.
        let h = unsafe { (avrt.AvSetMmThreadCharacteristicsW)(task.as_ptr(), &mut index) };
        if h == 0 { Err("AvSetMmThreadCharacteristicsW failed".into()) } else { Ok(h) }
    }

    pub fn revert(h: isize) {
        if let Ok(avrt) = Avrt::get() {
            // SAFETY: a handle from AvSetMmThreadCharacteristicsW on this thread.
            unsafe { (avrt.AvRevertMmThreadCharacteristics)(h) };
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod mac {
    use super::Promotion;

    #[repr(C)]
    struct TimeConstraint {
        period: u32,
        computation: u32,
        constraint: u32,
        preemptible: u32,
    }

    #[repr(C)]
    struct TimebaseInfo {
        numer: u32,
        denom: u32,
    }

    const THREAD_TIME_CONSTRAINT_POLICY: u32 = 2;
    const THREAD_TIME_CONSTRAINT_POLICY_COUNT: u32 = 4;

    unsafe extern "C" {
        fn mach_thread_self() -> u32;
        fn mach_timebase_info(info: *mut TimebaseInfo) -> i32;
        fn thread_policy_set(thread: u32, flavor: u32, policy: *const TimeConstraint, count: u32) -> i32;
    }

    /// The period of one buffer as a time-constraint policy: the thread
    /// needs about half the period of CPU time inside each period.
    pub fn promote(period_ns: u64) -> Promotion {
        let mut tb = TimebaseInfo { numer: 0, denom: 0 };
        // SAFETY: a valid out pointer.
        unsafe { mach_timebase_info(&mut tb) };
        if tb.numer == 0 {
            return Promotion::Refused("no Mach timebase".into());
        }
        let ticks = |ns: u64| (ns * tb.denom as u64 / tb.numer as u64).min(u32::MAX as u64) as u32;
        let policy = TimeConstraint { period: ticks(period_ns), computation: ticks(period_ns / 2), constraint: ticks(period_ns), preemptible: 1 };
        // SAFETY: the calling thread and a policy of the right size.
        let r = unsafe { thread_policy_set(mach_thread_self(), THREAD_TIME_CONSTRAINT_POLICY, &policy, THREAD_TIME_CONSTRAINT_POLICY_COUNT) };
        if r == 0 { Promotion::RealTime("time constraint".into()) } else { Promotion::Refused(format!("thread_policy_set: {r}")) }
    }
}
