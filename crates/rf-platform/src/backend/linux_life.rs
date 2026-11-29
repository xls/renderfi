//! What the Linux system tells about the app's life, without the session
//! bus: the wake from sleep, low memory and the network. Each is one file
//! descriptor in the poll of the Wayland and X11 loops, so an idle app has
//! no wake-ups for it.
//!
//! - **Resume**: a `timerfd` on the wall clock with
//!   `TFD_TIMER_CANCEL_ON_SET`. The kernel cancels such a timer when the
//!   wall clock jumps, and it does so when the system wakes from sleep.
//!   The jump is a wake when `CLOCK_BOOTTIME` (which counts the sleep)
//!   moved away from `CLOCK_MONOTONIC` (which does not). The going to
//!   sleep is not told without logind (`PrepareForSleep` on the system
//!   bus), so Linux sends `Resume` without a `Freeze` before it.
//! - **Low memory**: a trigger on `/proc/pressure/memory` (PSI): the poll
//!   says `POLLPRI` when tasks waited for memory for 150 ms within 2 s.
//!   Kernels before 6.4 allow such triggers only to root: then nothing.
//! - **Online**: a netlink socket that hears of changes of links,
//!   addresses and routes. After a change the app is online when
//!   `/proc/net/route` or `/proc/net/ipv6_route` has a default route.

use std::ffi::{c_int, c_void};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

use super::linux_sys::{POLLIN, PollFd, Timespec};
use crate::{Event, Lifecycle, WindowId};

const POLLPRI: i16 = 0x2;
const CLOCK_REALTIME: c_int = 0;
const CLOCK_MONOTONIC: c_int = 1;
const CLOCK_BOOTTIME: c_int = 7;
const TFD_CLOEXEC: c_int = 0o2000000;
const TFD_NONBLOCK: c_int = 0o4000;
const TFD_TIMER_ABSTIME: c_int = 1;
const TFD_TIMER_CANCEL_ON_SET: c_int = 2;
const AF_NETLINK: c_int = 16;
const SOCK_RAW: c_int = 3;
const SOCK_CLOEXEC: c_int = 0o2000000;
const SOCK_NONBLOCK: c_int = 0o4000;
const NETLINK_ROUTE: c_int = 0;
const RTMGRP_LINK: u32 = 0x1;
const RTMGRP_IPV4_IFADDR: u32 = 0x10;
const RTMGRP_IPV4_ROUTE: u32 = 0x40;
const RTMGRP_IPV6_IFADDR: u32 = 0x100;
const RTMGRP_IPV6_ROUTE: u32 = 0x400;
const O_RDWR: c_int = 2;
const O_CLOEXEC: c_int = 0o2000000;
const O_NONBLOCK: c_int = 0o4000;

/// A sleep shorter than this is not told (the wall clock was only set).
const MIN_SLEEP_NS: i64 = 2_000_000_000;

#[repr(C)]
struct ITimerspec {
    interval: Timespec,
    value: Timespec,
}

#[repr(C)]
struct SockaddrNl {
    family: u16,
    pad: u16,
    pid: u32,
    groups: u32,
}

unsafe extern "C" {
    fn timerfd_create(clock: c_int, flags: c_int) -> c_int;
    fn timerfd_settime(fd: c_int, flags: c_int, new: *const ITimerspec, old: *mut ITimerspec) -> c_int;
    fn clock_gettime(clock: c_int, time: *mut Timespec) -> c_int;
    fn socket(domain: c_int, ty: c_int, protocol: c_int) -> c_int;
    fn bind(fd: c_int, addr: *const c_void, len: u32) -> c_int;
    fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
    fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
    fn open(path: *const std::ffi::c_char, flags: c_int, ...) -> c_int;
}

fn owned(fd: c_int) -> Option<OwnedFd> {
    // SAFETY: a fresh fd that nobody else owns.
    (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })
}

fn clock_ns(clock: c_int) -> i64 {
    let mut t = Timespec::default();
    // SAFETY: `t` is a valid timespec to write.
    unsafe { clock_gettime(clock, &mut t) };
    t.sec * 1_000_000_000 + t.nsec
}

/// How long the system slept so far: boot time minus monotonic time.
fn slept_ns() -> i64 {
    clock_ns(CLOCK_BOOTTIME) - clock_ns(CLOCK_MONOTONIC)
}

/// The fds and the last known state. See the module text.
pub struct SystemWatch {
    resume: Option<OwnedFd>,
    memory: Option<OwnedFd>,
    net: Option<OwnedFd>,
    slept: i64,
    online: bool,
    /// Where `fds` put the first of ours, and how many.
    at: usize,
    count: usize,
}

impl SystemWatch {
    /// Never fails: what the system does not allow is left out.
    pub fn new() -> SystemWatch {
        SystemWatch { resume: wall_clock_timer(), memory: memory_trigger(), net: netlink(), slept: slept_ns(), online: has_default_route(), at: 0, count: 0 }
    }

    /// True when the network can be reached, as far as known.
    pub fn online(&self) -> bool {
        self.online
    }

    /// Add the fds to a poll set. Call `take` with the same set after the poll.
    pub fn add_fds(&mut self, fds: &mut Vec<PollFd>) {
        self.at = fds.len();
        let ours = [(&self.resume, POLLIN), (&self.memory, POLLPRI), (&self.net, POLLIN)];
        for (fd, events) in ours {
            fds.push(PollFd { fd: fd.as_ref().map_or(-1, |f| f.as_raw_fd()), events, revents: 0 });
        }
        self.count = 3;
    }

    /// The events of what the poll found in our fds.
    pub fn take(&mut self, fds: &[PollFd], out: &mut Vec<Event>) {
        let Some(ours) = fds.get(self.at..self.at + self.count) else { return };
        let app = |change| Event::Lifecycle { window: WindowId::APP, change };
        if ours[0].revents != 0 {
            // the timer was cancelled: read (it says ECANCELED) and set it again
            if let Some(fd) = &self.resume {
                drain(fd);
                arm(fd);
            }
            let slept = slept_ns();
            if slept - self.slept >= MIN_SLEEP_NS {
                out.push(app(Lifecycle::Resume));
            }
            self.slept = slept;
        }
        if ours[1].revents & POLLPRI != 0 {
            out.push(app(Lifecycle::LowMemory));
        }
        if ours[1].revents & !POLLPRI != 0 {
            self.memory = None; // an error: the trigger is gone
        }
        if ours[2].revents != 0 {
            if let Some(fd) = &self.net {
                drain(fd);
            }
            let online = has_default_route();
            if online != self.online {
                self.online = online;
                out.push(app(if online { Lifecycle::Online } else { Lifecycle::Offline }));
            }
        }
    }
}

/// Read everything that waits on a non-blocking fd.
fn drain(fd: &OwnedFd) {
    let mut buf = [0u8; 4096];
    // SAFETY: reads into a buffer of its size; the fd is non-blocking.
    while unsafe { read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) } > 0 {}
}

fn wall_clock_timer() -> Option<OwnedFd> {
    // SAFETY: plain syscall.
    let fd = owned(unsafe { timerfd_create(CLOCK_REALTIME, TFD_CLOEXEC | TFD_NONBLOCK) })?;
    arm(&fd).then_some(fd)
}

/// Set the timer to a time far away: only a jump of the clock ends it.
fn arm(fd: &OwnedFd) -> bool {
    let far = Timespec { sec: (clock_ns(CLOCK_REALTIME) / 1_000_000_000 + 10 * 365 * 86400) as _, nsec: 0 };
    let spec = ITimerspec { interval: Timespec::default(), value: far };
    // SAFETY: valid fd and timer spec.
    unsafe { timerfd_settime(fd.as_raw_fd(), TFD_TIMER_ABSTIME | TFD_TIMER_CANCEL_ON_SET, &spec, std::ptr::null_mut()) == 0 }
}

fn memory_trigger() -> Option<OwnedFd> {
    // SAFETY: a valid C string; plain syscall.
    let fd = owned(unsafe { open(c"/proc/pressure/memory".as_ptr(), O_RDWR | O_CLOEXEC | O_NONBLOCK) })?;
    // 150 ms of stall within a window of 2 s (unprivileged triggers need a
    // window of whole seconds)
    let trigger = b"some 150000 2000000\0";
    // SAFETY: writes the bytes of the trigger, with its NUL, as the kernel wants.
    (unsafe { write(fd.as_raw_fd(), trigger.as_ptr().cast(), trigger.len()) } > 0).then_some(fd)
}

fn netlink() -> Option<OwnedFd> {
    // SAFETY: plain syscall.
    let fd = owned(unsafe { socket(AF_NETLINK, SOCK_RAW | SOCK_CLOEXEC | SOCK_NONBLOCK, NETLINK_ROUTE) })?;
    let groups = RTMGRP_LINK | RTMGRP_IPV4_IFADDR | RTMGRP_IPV4_ROUTE | RTMGRP_IPV6_IFADDR | RTMGRP_IPV6_ROUTE;
    let addr = SockaddrNl { family: AF_NETLINK as u16, pad: 0, pid: 0, groups };
    // SAFETY: a valid sockaddr_nl of its size.
    (unsafe { bind(fd.as_raw_fd(), (&raw const addr).cast(), size_of::<SockaddrNl>() as u32) } == 0).then_some(fd)
}

fn has_default_route() -> bool {
    let v4 = std::fs::read_to_string("/proc/net/route").unwrap_or_default();
    let v6 = std::fs::read_to_string("/proc/net/ipv6_route").unwrap_or_default();
    // no file (not Linux, a sandbox): as the web does without an answer, online
    if v4.is_empty() && v6.is_empty() {
        return true;
    }
    default_route_v4(&v4) || default_route_v6(&v6)
}

/// `/proc/net/route`: a line with the destination `00000000` on an
/// interface that is not the loopback, with the flag "up" (1).
fn default_route_v4(text: &str) -> bool {
    text.lines().skip(1).any(|line| {
        let f: Vec<&str> = line.split_whitespace().collect();
        f.len() > 3 && f[0] != "lo" && f[1] == "00000000" && u32::from_str_radix(f[3], 16).is_ok_and(|flags| flags & 1 != 0)
    })
}

/// `/proc/net/ipv6_route`: a line with the destination `::/0` on an
/// interface that is not the loopback, with the flag "up" (1).
fn default_route_v6(text: &str) -> bool {
    text.lines().any(|line| {
        let f: Vec<&str> = line.split_whitespace().collect();
        f.len() == 10 && f[0].bytes().all(|b| b == b'0') && f[1] == "00" && f[9] != "lo" && u32::from_str_radix(f[8], 16).is_ok_and(|flags| flags & 1 != 0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_routes_are_found() {
        let v4 = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n\
                  wlan0\t00000000\t0102A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\n\
                  wlan0\t0002A8C0\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0\n";
        assert!(default_route_v4(v4));
        let local = "Iface\tDestination\tGateway \tFlags\n wlan0\t0002A8C0\t00000000\t0001\n lo\t00000000\t00000000\t0001\n";
        assert!(!default_route_v4(local));
        let v6 = "00000000000000000000000000000000 00 00000000000000000000000000000000 00 fe800000000000000000000000000001 00000400 00000001 00000000 00000003 wlan0\n\
                  fe800000000000000000000000000000 40 00000000000000000000000000000000 00 00000000000000000000000000000000 00000100 00000001 00000000 00000001 wlan0\n";
        assert!(default_route_v6(v6));
        let lo = "00000000000000000000000000000000 00 00000000000000000000000000000000 00 00000000000000000000000000000000 ffffffff 00000001 00000000 00200001 lo\n";
        assert!(!default_route_v6(lo));
    }

    #[test]
    fn the_watch_reports_nothing_without_a_change() {
        let mut w = SystemWatch::new();
        let mut fds = vec![PollFd { fd: -1, events: POLLIN, revents: 0 }];
        w.add_fds(&mut fds);
        assert_eq!(fds.len(), 4);
        let mut out = Vec::new();
        w.take(&fds, &mut out);
        assert!(out.is_empty());
    }
}
