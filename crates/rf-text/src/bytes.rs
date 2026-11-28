//! Font file bytes: owned, or mapped from the file.

use std::ops::Deref;
use std::path::Path;

/// The bytes of a font file. Either owned, or a read-only memory map.
///
/// A map reads only the pages that are touched, so opening a big font to
/// look at a few tables is cheap.
///
/// The one risk of a map: when another program cuts the file short while it
/// is mapped, reading the lost pages kills the process (SIGBUS). Font
/// installers replace files (a new file under the old name) and do not cut
/// them, so this is rare. Use `FontBytes::from(std::fs::read(path)?)` when
/// the file can not be trusted to stay whole.
pub struct FontBytes {
    /// The bytes: the heap block of `owned`, or the mapping. Kept here so
    /// that reading them needs no look at which of the two it is (fonts
    /// are read in the hot loops of text layout).
    ptr: *const u8,
    len: usize,
    /// `Some`: the bytes are owned. `None`: a mapping that `drop` unmaps,
    /// or bytes of the program itself (`fixed`).
    owned: Option<Vec<u8>>,
    /// The bytes live as long as the program: nothing to free.
    fixed: bool,
}

// The mapped pages are read-only and never change owner: sharing is safe.
unsafe impl Send for FontBytes {}
unsafe impl Sync for FontBytes {}

#[cfg(unix)]
mod sys {
    use std::ffi::{c_int, c_void};

    /// `off_t`: `long` on Linux (this crate does not ask for the 64 bit
    /// file API on 32 bit systems), 64 bit on the other unix systems.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub type Off = std::ffi::c_long;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    pub type Off = i64;

    pub const PROT_READ: c_int = 1;
    pub const MAP_PRIVATE: c_int = 2;
    pub const MAP_FAILED: *mut c_void = !0usize as *mut c_void;

    unsafe extern "C" {
        pub fn mmap(addr: *mut c_void, len: usize, prot: c_int, flags: c_int, fd: c_int, off: Off) -> *mut c_void;
        pub fn munmap(addr: *mut c_void, len: usize) -> c_int;
    }
}

impl FontBytes {
    /// For memory reports: (bytes on the heap, bytes mapped from the file).
    /// Bytes of the program itself are neither.
    pub fn memory(&self) -> (usize, usize) {
        match (&self.owned, self.fixed) {
            (Some(v), _) => (v.capacity(), 0),
            (None, true) => (0, 0),
            (None, false) => (0, self.len),
        }
    }

    /// Open a font file. Maps it read-only on unix. Reads it into memory on
    /// other systems, for empty files, and when mapping fails.
    pub fn open(path: &Path) -> std::io::Result<FontBytes> {
        let mut file = std::fs::File::open(path)?;
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let len = file.metadata()?.len();
            if len > 0 && len <= isize::MAX as u64 {
                let len = len as usize;
                // SAFETY: a new private read-only mapping of an open file.
                // The kernel picks the address. The map outlives the fd.
                let ptr = unsafe {
                    sys::mmap(std::ptr::null_mut(), len, sys::PROT_READ, sys::MAP_PRIVATE, file.as_raw_fd(), 0)
                };
                if ptr != sys::MAP_FAILED && !ptr.is_null() {
                    return Ok(FontBytes { ptr: ptr as *const u8, len, owned: None, fixed: false });
                }
            }
        }
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut data)?;
        Ok(data.into())
    }

    /// Bytes that are part of the program (`include_bytes!`). Nothing is
    /// copied, and only the pages that are read get loaded.
    pub fn from_static(data: &'static [u8]) -> FontBytes {
        FontBytes { ptr: data.as_ptr(), len: data.len(), owned: None, fixed: true }
    }

    /// True when the bytes are a memory map of the file.
    pub fn is_mapped(&self) -> bool {
        self.owned.is_none() && !self.fixed
    }
}

impl From<Vec<u8>> for FontBytes {
    fn from(data: Vec<u8>) -> Self {
        // the heap block of a Vec does not move when the Vec does
        FontBytes { ptr: data.as_ptr(), len: data.len(), owned: Some(data), fixed: false }
    }
}

impl Deref for FontBytes {
    type Target = [u8];
    #[inline]
    fn deref(&self) -> &[u8] {
        // SAFETY: `ptr..ptr + len` is the block of `owned` (never changed
        // after `from`), or the live mapping made in `open`.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

impl AsRef<[u8]> for FontBytes {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

impl Drop for FontBytes {
    fn drop(&mut self) {
        #[cfg(unix)]
        if self.is_mapped() {
            // SAFETY: the mapping made in `open`, unmapped once.
            unsafe { sys::munmap(self.ptr as *mut _, self.len) };
        }
    }
}

impl std::fmt::Debug for FontBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontBytes").field("len", &self.len()).field("mapped", &self.is_mapped()).finish()
    }
}
