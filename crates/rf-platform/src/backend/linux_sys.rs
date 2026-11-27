//! Small pieces of libc that the Linux backends share: dlopen, poll,
//! eventfd, non-blocking fds and shared memory. Declared by hand because the crate has no
//! dependencies. glibc and musl both export all of these.

use std::ffi::{CStr, CString, c_char, c_int, c_long, c_void};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::Arc;
use std::time::Duration;

use super::WakeImpl;
use crate::Error;

#[repr(C)]
pub struct PollFd {
    pub fd: c_int,
    pub events: i16,
    pub revents: i16,
}

pub const POLLIN: i16 = 0x1;
pub const POLLOUT: i16 = 0x4;
pub const POLLERR: i16 = 0x8;
pub const POLLHUP: i16 = 0x10;

const RTLD_NOW: c_int = 2;
const EFD_CLOEXEC: c_int = 0o2000000;
const EFD_NONBLOCK: c_int = 0o4000;
const MFD_CLOEXEC: u32 = 1;
const PROT_READ: c_int = 1;
const PROT_WRITE: c_int = 2;
const MAP_SHARED: c_int = 1;
const MAP_PRIVATE: c_int = 2;
const MAP_FAILED: *mut c_void = !0usize as *mut c_void;
const F_GETFL: c_int = 3;
const F_SETFL: c_int = 4;
const O_NONBLOCK: c_int = 0o4000;
pub const LC_CTYPE: c_int = 0;

unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlerror() -> *mut c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
    fn ppoll(fds: *mut PollFd, nfds: std::ffi::c_ulong, timeout: *const Timespec, sigmask: *const c_void) -> c_int;
    fn clock_gettime(clock: c_int, time: *mut Timespec) -> c_int;
    fn eventfd(initval: u32, flags: c_int) -> c_int;
    fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
    fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
    fn memfd_create(name: *const c_char, flags: u32) -> c_int;
    fn ftruncate(fd: c_int, length: c_long) -> c_int;
    fn mmap(addr: *mut c_void, len: usize, prot: c_int, flags: c_int, fd: c_int, offset: c_long) -> *mut c_void;
    fn munmap(addr: *mut c_void, len: usize) -> c_int;
    fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
    pub fn setlocale(category: c_int, locale: *const c_char) -> *mut c_char;
}

/// A shared library opened with dlopen. Closed on drop.
pub struct Library {
    handle: *mut c_void,
    name: String,
}

impl Library {
    /// Opens the first library of `names` that loads.
    pub fn open(names: &[&str]) -> Result<Library, Error> {
        let mut reason = String::new();
        for name in names {
            let c = CString::new(*name).map_err(|_| Error(format!("bad library name {name:?}")))?;
            // SAFETY: `c` is a valid C string. dlopen has no other needs.
            let handle = unsafe { dlopen(c.as_ptr(), RTLD_NOW) };
            if !handle.is_null() {
                return Ok(Library { handle, name: (*name).to_string() });
            }
            // SAFETY: dlerror returns null or a C string that stays valid
            // until the next dl* call on this thread. We copy it at once.
            let msg = unsafe { dlerror() };
            if !msg.is_null() {
                reason = unsafe { CStr::from_ptr(msg) }.to_string_lossy().into_owned();
            }
        }
        Err(Error(format!("cannot load {}: {reason}", names.join(" or "))))
    }

    /// Address of a symbol (function or data).
    pub fn symbol(&self, name: &CStr) -> Result<*mut c_void, Error> {
        // SAFETY: the handle is open and `name` is a valid C string.
        let p = unsafe { dlsym(self.handle, name.as_ptr()) };
        if p.is_null() {
            return Err(Error(format!("{} has no symbol {} (library too old?)", self.name, name.to_string_lossy())));
        }
        Ok(p)
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: the handle came from dlopen and is closed only here. The
        // owner drops all function pointers of the library together with it.
        unsafe { dlclose(self.handle) };
    }
}

/// Declares a struct of C function pointers and a `load` function that
/// fills it with dlsym.
///
/// The types written here are trusted: they must match the C headers.
macro_rules! dylib {
    ($(#[$meta:meta])* pub struct $name:ident { $(fn $f:ident($($args:tt)*) $(-> $ret:ty)?;)* }) => {
        $(#[$meta])*
        #[allow(non_snake_case, dead_code)]
        pub struct $name {
            $(pub $f: unsafe extern "C" fn($($args)*) $(-> $ret)?,)*
            /// Keeps the library loaded. Declared last, so dropped last.
            pub lib: $crate::backend::linux_sys::Library,
        }
        impl $name {
            pub fn load(names: &[&str]) -> Result<Self, $crate::Error> {
                let lib = $crate::backend::linux_sys::Library::open(names)?;
                Ok($name {
                    $($f: {
                        let p = lib.symbol(
                            std::ffi::CStr::from_bytes_with_nul(concat!(stringify!($f), "\0").as_bytes()).unwrap())?;
                        // SAFETY: `p` is the non-null address of this C
                        // function. A function pointer has the size of a
                        // data pointer on all targets we build for.
                        unsafe { std::mem::transmute::<*mut std::ffi::c_void, unsafe extern "C" fn($($args)*) $(-> $ret)?>(p) }
                    },)*
                    lib,
                })
            }
        }
    };
}
pub(crate) use dylib;

/// Waits for one of `fds`. `None` waits forever. Returns false on timeout
/// or when a signal interrupted the wait.
///
/// The timeout is exact to the nanosecond (`ppoll`): frame timers must
/// not be rounded to whole milliseconds.
pub fn poll_fds(fds: &mut [PollFd], timeout: Option<Duration>) -> bool {
    let time = timeout.map(|t| Timespec { sec: t.as_secs().min(c_long::MAX as u64) as c_long, nsec: t.subsec_nanos() as c_long });
    let time = time.as_ref().map_or(std::ptr::null(), |t| t as *const Timespec);
    // SAFETY: `fds` is a valid array of `fds.len()` entries and `time` is
    // null or a valid timespec, both for the whole call. No signal mask.
    unsafe { ppoll(fds.as_mut_ptr(), fds.len() as _, time, std::ptr::null()) > 0 }
}

/// `struct timespec` (64 bit Linux).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Timespec {
    pub sec: c_long,
    pub nsec: c_long,
}

/// `CLOCK_MONOTONIC`: the clock of `Instant`.
pub const CLOCK_MONOTONIC: c_int = 1;

/// A time of the system clock `clock` (a `clockid_t`) as an `Instant`.
/// Window systems give the times of display frames this way. `None`: the
/// clock cannot be read, or the time is not near now (more than a minute
/// away: not a frame time).
pub fn instant_of(clock: c_int, sec: u64, nsec: u32) -> Option<rf_util::time::Instant> {
    let mut now = Timespec::default();
    // SAFETY: `now` is a valid timespec to write.
    if unsafe { clock_gettime(clock, &mut now) } != 0 {
        return None;
    }
    let here = rf_util::time::Instant::now();
    let now_ns = now.sec as i128 * 1_000_000_000 + now.nsec as i128;
    let ns = sec as i128 * 1_000_000_000 + nsec as i128 - now_ns;
    if ns.abs() > 60_000_000_000 {
        return None;
    }
    if ns >= 0 { here.checked_add(Duration::from_nanos(ns as u64)) } else { here.checked_sub(Duration::from_nanos((-ns) as u64)) }
}

/// Makes reads and writes on `fd` return at once instead of waiting.
pub fn set_nonblocking(fd: &impl AsRawFd) -> Result<(), Error> {
    let fd = fd.as_raw_fd();
    // SAFETY: plain syscalls on an fd the caller owns.
    let ok = unsafe {
        let flags = fcntl(fd, F_GETFL);
        flags >= 0 && fcntl(fd, F_SETFL, flags | O_NONBLOCK) == 0
    };
    if ok { Ok(()) } else { Err(Error(format!("fcntl failed: {}", std::io::Error::last_os_error()))) }
}

/// An eventfd that wakes a `poll` from any thread.
pub struct WakeFd {
    fd: OwnedFd,
}

impl WakeFd {
    pub fn new() -> Result<Arc<WakeFd>, Error> {
        // SAFETY: plain syscall; we take ownership of the new fd right away.
        let fd = unsafe { eventfd(0, EFD_CLOEXEC | EFD_NONBLOCK) };
        if fd < 0 {
            return Err(Error(format!("eventfd failed: {}", std::io::Error::last_os_error())));
        }
        // SAFETY: `fd` is a fresh fd that nobody else owns.
        Ok(Arc::new(WakeFd { fd: unsafe { OwnedFd::from_raw_fd(fd) } }))
    }

    pub fn raw(&self) -> RawFd {
        self.fd.as_raw_fd()
    }

    /// Clears the wake state. Call after `poll` reported the fd readable.
    pub fn drain(&self) {
        let mut count = 0u64;
        // SAFETY: reads 8 bytes into a u64, as eventfd requires. The fd is
        // non-blocking, so this returns at once.
        unsafe { read(self.raw(), (&raw mut count).cast(), 8) };
    }
}

impl WakeImpl for WakeFd {
    fn wake(&self) {
        let one = 1u64;
        // SAFETY: writes 8 bytes from a u64, as eventfd requires. An error
        // (counter full) means a wake is already pending, which is fine.
        unsafe { write(self.raw(), (&raw const one).cast(), 8) };
    }
}

/// A shared memory block (memfd + mmap). Unmapped on drop.
pub struct ShmMap {
    ptr: *mut c_void,
    len: usize,
}

impl ShmMap {
    /// Makes a zeroed block of `len` bytes. Returns the mapping and the fd
    /// to send to the display server.
    pub fn new(len: usize) -> Result<(ShmMap, OwnedFd), Error> {
        let os_err = |what: &str| Error(format!("{what} failed: {}", std::io::Error::last_os_error()));
        // SAFETY: the name is a valid C string.
        let fd = unsafe { memfd_create(c"rf-platform-shm".as_ptr(), MFD_CLOEXEC) };
        if fd < 0 {
            return Err(os_err("memfd_create"));
        }
        // SAFETY: fresh fd, owned by nobody else. Closed on every error path.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        // SAFETY: plain syscall on our own fd.
        if unsafe { ftruncate(fd.as_raw_fd(), len as c_long) } != 0 {
            return Err(os_err("ftruncate"));
        }
        // SAFETY: maps `len` bytes of a file that is `len` bytes long.
        let ptr = unsafe { mmap(std::ptr::null_mut(), len, PROT_READ | PROT_WRITE, MAP_SHARED, fd.as_raw_fd(), 0) };
        if ptr == MAP_FAILED {
            return Err(os_err("mmap"));
        }
        Ok((ShmMap { ptr, len }, fd))
    }

    pub fn as_mut_ptr(&self) -> *mut u8 {
        self.ptr.cast()
    }

    pub fn len(&self) -> usize {
        self.len
    }
}

impl Drop for ShmMap {
    fn drop(&mut self) {
        // SAFETY: `ptr`/`len` are exactly what mmap returned; unmapped once.
        unsafe { munmap(self.ptr, self.len) };
    }
}

/// Reads a whole fd of known size through a private read-only mapping.
/// Used for the keymap that the compositor sends.
pub fn read_mapped(fd: &OwnedFd, len: usize) -> Result<Vec<u8>, Error> {
    if len == 0 {
        return Ok(Vec::new());
    }
    // SAFETY: maps `len` bytes read-only. A failure is checked below.
    let ptr = unsafe { mmap(std::ptr::null_mut(), len, PROT_READ, MAP_PRIVATE, fd.as_raw_fd(), 0) };
    if ptr == MAP_FAILED {
        return Err(Error(format!("mmap of keymap failed: {}", std::io::Error::last_os_error())));
    }
    // SAFETY: the mapping is `len` readable bytes. We copy and unmap at once.
    let data = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) }.to_vec();
    unsafe { munmap(ptr, len) };
    Ok(data)
}
