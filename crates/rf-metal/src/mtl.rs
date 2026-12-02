//! The Metal device, and the few kinds of objects the renderer makes with
//! it: buffers, textures, command buffers. Also the numbers of the Metal
//! headers that are used (enum values are part of the public API).

use rf_objc::{Id, Obj, class, error_text, msg, string_from};
use std::ffi::c_void;

#[link(name = "Metal", kind = "framework")]
unsafe extern "C" {
    fn MTLCreateSystemDefaultDevice() -> Id;
}

// A command line program on macOS only gets a default device when
// CoreGraphics is linked (see the documentation of
// MTLCreateSystemDefaultDevice). Apps link it anyway.
#[cfg(target_os = "macos")]
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {}

// MTLPixelFormat
pub const FORMAT_R8: usize = 10;
pub const FORMAT_BGRA8: usize = 80;
pub const FORMAT_DEPTH32: usize = 252;
// MTLTextureUsage
pub const USAGE_SHADER_READ: usize = 1;
pub const USAGE_RENDER_TARGET: usize = 4;
// MTLStorageMode
pub const STORAGE_PRIVATE: usize = 2;
#[cfg(target_os = "ios")]
pub const STORAGE_MEMORYLESS: usize = 3;
// MTLTextureType
const TEXTURE_2D_MULTISAMPLE: usize = 4;
// MTLResourceOptions: shared storage, write-combined CPU cache
const BUFFER_SHARED_WRITE_COMBINED: usize = 1;
// MTLLoadAction, MTLStoreAction
pub const LOAD_LOAD: usize = 1;
pub const LOAD_CLEAR: usize = 2;
pub const STORE_DONT_CARE: usize = 0;
pub const STORE_STORE: usize = 1;
pub const STORE_RESOLVE: usize = 2;
// MTLPrimitiveType
pub const TRIANGLES: usize = 3;
pub const TRIANGLE_STRIP: usize = 4;
// MTLCommandBufferStatus
pub const STATUS_COMPLETED: usize = 4;

/// `MTLRegion`: origin and size of a box of texels.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Region {
    pub x: usize,
    pub y: usize,
    pub z: usize,
    pub width: usize,
    pub height: usize,
    pub depth: usize,
}

impl Region {
    pub fn new(x: u32, y: u32, width: u32, height: u32) -> Region {
        Region { x: x as usize, y: y as usize, z: 0, width: width as usize, height: height as usize, depth: 1 }
    }
}

/// `MTLClearColor`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ClearColor {
    pub red: f64,
    pub green: f64,
    pub blue: f64,
    pub alpha: f64,
}

impl From<[f32; 4]> for ClearColor {
    fn from([r, g, b, a]: [f32; 4]) -> ClearColor {
        ClearColor { red: r as f64, green: g as f64, blue: b as f64, alpha: a as f64 }
    }
}

#[derive(Debug)]
pub enum Error {
    /// The system has no Metal device (a virtual machine without a GPU).
    NoDevice,
    /// A Metal call failed.
    Metal { call: &'static str, message: String },
    Unsupported(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NoDevice => write!(f, "this system has no Metal device"),
            Error::Metal { call, message } if message.is_empty() => write!(f, "{call} failed"),
            Error::Metal { call, message } => write!(f, "{call} failed: {message}"),
            Error::Unsupported(what) => write!(f, "{what}"),
        }
    }
}

impl std::error::Error for Error {}

/// The object a `new...` call returned, or the error when it is nil.
/// `error` is the `NSError` the call filled in (or nil).
///
/// # Safety
/// `id` is nil or an object the caller owns; `error` is nil or an `NSError`.
pub unsafe fn made(call: &'static str, id: Id, error: Id) -> Result<Obj, Error> {
    unsafe { Obj::owned(id).ok_or_else(|| Error::Metal { call, message: error_text(error) }) }
}

/// A buffer the CPU writes and the GPU reads. Apple GPUs share memory with
/// the CPU, so this is the memory the GPU reads: there is no second copy.
pub struct Buffer {
    buffer: Option<Obj>,
    /// Where the bytes are.
    contents: *mut u8,
    pub size: usize,
}

// SAFETY: the pointer is the buffer's own memory; used through `&mut` only.
unsafe impl Send for Buffer {}

impl Buffer {
    pub const EMPTY: Buffer = Buffer { buffer: None, contents: std::ptr::null_mut(), size: 0 };

    /// The `MTLBuffer` (nil while empty).
    pub fn id(&self) -> Id {
        self.buffer.as_ref().map_or(std::ptr::null_mut(), Obj::id)
    }

    /// The bytes of the buffer (after the GPU finished writing them).
    pub fn bytes(&self) -> &[u8] {
        if self.contents.is_null() {
            return &[];
        }
        // SAFETY: the contents are `size` bytes and live as long as the buffer.
        unsafe { std::slice::from_raw_parts(self.contents, self.size) }
    }

    /// The bytes of the buffer, to write.
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        if self.contents.is_null() {
            return &mut [];
        }
        // SAFETY: the contents are `size` bytes and live as long as the
        // buffer; `&mut self` makes this the only view.
        unsafe { std::slice::from_raw_parts_mut(self.contents, self.size) }
    }

    pub fn write(&mut self, offset: usize, data: &[u8]) {
        assert!(offset + data.len() <= self.size, "write past the end of a Metal buffer");
        // SAFETY: the range is inside the buffer, checked above.
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), self.contents.add(offset), data.len()) };
    }
}

/// The device and its command queue. A clone names the same two objects.
#[derive(Clone)]
pub struct Gpu {
    /// `id<MTLDevice>`
    pub device: Obj,
    /// `id<MTLCommandQueue>`
    pub queue: Obj,
    pub name: String,
}

/// What the Metal device says it has allocated for this process
/// (`currentAllocatedSize`): buffers, textures, render targets.
static ALLOCATED: rf_util::mem::Counter = rf_util::mem::Counter::new("gpu/metal/device allocated");
static DEVICE: std::sync::Mutex<Option<rf_util::mem::Gauge>> = std::sync::Mutex::new(None);

impl Gpu {
    /// Set the memory counter from the device (once someone looks at memory).
    pub fn report_memory(&self) {
        let bytes = unsafe { msg![usize: self.device.id(), "currentAllocatedSize"] };
        let mut gauge = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
        gauge.get_or_insert_with(|| rf_util::mem::Gauge::new(&ALLOCATED)).set(bytes, 1);
    }

    /// The bytes of GPU memory the app can use before the system gets
    /// slow or stops it: `recommendedMaxWorkingSetSize` (macOS, and iOS
    /// from version 16), else the memory of the machine (on Apple's own
    /// chips the GPU shares it).
    pub fn memory_size(&self) -> Option<u64> {
        unsafe {
            if rf_objc::responds_to(self.device.id(), rf_objc::sel!("recommendedMaxWorkingSetSize")) {
                let bytes = msg![u64: self.device.id(), "recommendedMaxWorkingSetSize"];
                if bytes > 0 {
                    return Some(bytes);
                }
            }
            let info = msg![Id: class!("NSProcessInfo"), "processInfo"];
            if info.is_null() {
                return None;
            }
            let bytes = msg![u64: info, "physicalMemory"];
            (bytes > 0).then_some(bytes)
        }
    }

    /// The system's default GPU and a command queue. Needs no window.
    pub fn new() -> Result<Gpu, Error> {
        unsafe {
            let device = Obj::owned(MTLCreateSystemDefaultDevice()).ok_or(Error::NoDevice)?;
            let queue = made("newCommandQueue", msg![Id: device.id(), "newCommandQueue"], std::ptr::null_mut())?;
            let name = string_from(msg![Id: device.id(), "name"]);
            Ok(Gpu { device, queue, name })
        }
    }

    /// A buffer of `size` bytes that the CPU writes.
    pub fn buffer(&self, size: usize) -> Result<Buffer, Error> {
        self.buffer_with(size, BUFFER_SHARED_WRITE_COMBINED)
    }

    /// A buffer of `size` bytes that the CPU reads (pixels copied back):
    /// shared memory with the CPU's cache, which is fast to read.
    pub fn read_buffer(&self, size: usize) -> Result<Buffer, Error> {
        self.buffer_with(size, 0)
    }

    /// A buffer with these `MTLResourceOptions`.
    fn buffer_with(&self, size: usize, options: usize) -> Result<Buffer, Error> {
        let size = size.max(4);
        unsafe {
            let id = msg![Id: self.device.id(), "newBufferWithLength:options:", size => usize, options => usize];
            let buffer = made("newBufferWithLength", id, std::ptr::null_mut())?;
            let contents = msg![*mut c_void: buffer.id(), "contents"] as *mut u8;
            Ok(Buffer { buffer: Some(buffer), contents, size })
        }
    }

    /// Make `buffer` hold at least `size` bytes. A new buffer is larger than
    /// asked for, so growing is rare; its old content is not kept. (A frame
    /// that still reads the old buffer keeps it alive: command buffers hold
    /// a reference to what they use.)
    pub fn grow(&self, buffer: &mut Buffer, size: usize) -> Result<(), Error> {
        if buffer.size < size.max(1) {
            *buffer = self.buffer(size.next_power_of_two().max(4096))?;
        }
        Ok(())
    }

    /// A 2D texture with one mip level. `samples` > 1 makes it
    /// multisampled. `storage`: a `MTLStorageMode`, or `None` for the
    /// system's default (shared with the CPU on Apple GPUs, managed on
    /// Intel Macs).
    pub fn texture(&self, format: usize, width: u32, height: u32, usage: usize, samples: usize, storage: Option<usize>) -> Result<Obj, Error> {
        self.texture_with(format, width, height, usage, samples, storage, false)
    }

    /// `texture`; with `mipmapped` it has all mip levels down to one pixel.
    #[allow(clippy::too_many_arguments)]
    pub fn texture_with(&self, format: usize, width: u32, height: u32, usage: usize, samples: usize, storage: Option<usize>, mipmapped: bool) -> Result<Obj, Error> {
        unsafe {
            let d = msg![Id: class!("MTLTextureDescriptor"), "texture2DDescriptorWithPixelFormat:width:height:mipmapped:",
                format => usize, width as usize => usize, height as usize => usize, mipmapped => bool];
            msg![(): d, "setUsage:", usage => usize];
            if samples > 1 {
                msg![(): d, "setTextureType:", TEXTURE_2D_MULTISAMPLE => usize];
                msg![(): d, "setSampleCount:", samples => usize];
            }
            if let Some(storage) = storage {
                msg![(): d, "setStorageMode:", storage => usize];
            }
            made("newTextureWithDescriptor", msg![Id: self.device.id(), "newTextureWithDescriptor:", d => Id], std::ptr::null_mut())
        }
    }

    /// Copy `bytes` (rows of `bytes_per_row`) into a region of a texture.
    ///
    /// # Safety
    /// `bytes` holds `region.height` rows of the texture's format.
    pub unsafe fn replace_region(texture: Id, region: Region, bytes: *const u8, bytes_per_row: usize) {
        unsafe {
            msg![(): texture, "replaceRegion:mipmapLevel:withBytes:bytesPerRow:",
                region => Region, 0 => usize, bytes.cast() => *const c_void, bytes_per_row => usize];
        }
    }

    /// A new command buffer of the queue.
    pub fn command_buffer(&self) -> Result<Obj, Error> {
        unsafe { Obj::retained(msg![Id: self.queue.id(), "commandBuffer"]).ok_or(Error::Metal { call: "commandBuffer", message: String::new() }) }
    }
}

/// `MTLViewport`: the part of the target a pass draws into.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Viewport {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub near: f64,
    pub far: f64,
}

impl Viewport {
    /// The top left `width x height` pixels of a target.
    pub fn new(width: u32, height: u32) -> Viewport {
        Viewport { x: 0.0, y: 0.0, width: width as f64, height: height as f64, near: 0.0, far: 1.0 }
    }
}

/// A render pass descriptor with one color attachment. `clear`: the color
/// it is cleared to; `None` keeps what the texture holds.
/// `resolve`: the texture the samples of a multisampled `texture` are
/// averaged into (then the samples themselves are not kept).
///
/// # Safety
/// The ids are textures. The result lives until the autorelease pool ends.
pub unsafe fn color_pass(texture: Id, clear: Option<ClearColor>, resolve: Option<Id>) -> Id {
    unsafe {
        let pass = msg![Id: class!("MTLRenderPassDescriptor"), "renderPassDescriptor"];
        let attachments = msg![Id: pass, "colorAttachments"];
        let color = msg![Id: attachments, "objectAtIndexedSubscript:", 0 => usize];
        msg![(): color, "setTexture:", texture => Id];
        match clear {
            Some(clear) => {
                msg![(): color, "setLoadAction:", LOAD_CLEAR => usize];
                msg![(): color, "setClearColor:", clear => ClearColor];
            }
            None => msg![(): color, "setLoadAction:", LOAD_LOAD => usize],
        }
        match resolve {
            Some(resolve) => {
                msg![(): color, "setResolveTexture:", resolve => Id];
                msg![(): color, "setStoreAction:", STORE_RESOLVE => usize];
            }
            None => msg![(): color, "setStoreAction:", STORE_STORE => usize],
        }
        pass
    }
}
