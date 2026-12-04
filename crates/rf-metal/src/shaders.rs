//! The shaders (shaders/msl/*.metal) and the pipelines made from them.
//!
//! - Without precompiled libraries the MSL sources are part of the program
//!   and are compiled when a renderer first needs them
//!   (`newLibraryWithSource`). A compiled library is kept for the device,
//!   so a second renderer does not compile again.
//! - With `shaders/msl/*.metallib` present at build time (made on a Mac by
//!   `scripts/compile_metal_shaders.sh`) those are part of the program
//!   instead and nothing is compiled at run time (`rf_metallib`, set by
//!   build.rs).
//!
//! `RF_METAL_FAST_MATH=0` compiles the sources with exact floating point
//! math (the default is Metal's: fast math). For chasing a difference
//! between this backend and the others; it has no effect on metallibs.

use crate::mtl::{Error, Gpu, made};
use rf_objc::{Id, NIL, Obj, class, msg, nsstring};
use std::sync::Mutex;

/// The shader libraries. The five UI ones are variants of one source
/// (see the head of shaders/msl/ui.metal). `Mesh3dMaterial` has the pixel
/// shader of 3D materials (made by rf-shadergen); its vertex shader is in
/// `Mesh3d`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Library {
    Ui,
    UiTransforms,
    UiEffects,
    UiFilters,
    UiLcd,
    Mesh3d,
    Mesh3dMaterial,
}

#[cfg(not(rf_metallib))]
impl Library {
    /// The `#define` lines of the variant and the source.
    fn source(self) -> (&'static str, &'static str) {
        const UI: &str = include_str!("../../../shaders/msl/ui.metal");
        const MESH3D: &str = include_str!("../../../shaders/msl/mesh3d.metal");
        const MATERIAL: &str = include_str!("../../../shaders/msl/mesh3d.material.metal");
        match self {
            Library::Ui => ("", UI),
            Library::UiTransforms => ("#define TRANSFORMS 1\n", UI),
            Library::UiEffects => ("#define EFFECTS 1\n", UI),
            Library::UiFilters => ("#define FILTERS 1\n", UI),
            Library::UiLcd => ("#define LCD 1\n", UI),
            Library::Mesh3d => ("", MESH3D),
            Library::Mesh3dMaterial => ("", MATERIAL),
        }
    }

    /// # Safety
    /// `device` is an `MTLDevice`.
    unsafe fn make(self, device: Id) -> Result<Obj, Error> {
        let (defines, source) = self.source();
        let source = nsstring(&format!("{defines}{source}"));
        unsafe {
            let options = Obj::owned(msg![Id: msg![Id: class!("MTLCompileOptions"), "alloc"], "init"]);
            if let Some(options) = &options
                && rf_util::env::flag("RF_METAL_FAST_MATH") == Some(false)
            {
                msg![(): options.id(), "setFastMathEnabled:", false => bool];
            }
            let mut error = NIL;
            let library = msg![Id: device, "newLibraryWithSource:options:error:",
                source.id() => Id, options.as_ref().map_or(NIL, Obj::id) => Id, &mut error => *mut Id];
            made("newLibraryWithSource", library, error)
        }
    }
}

#[cfg(rf_metallib)]
impl Library {
    fn data(self) -> &'static [u8] {
        match self {
            Library::Ui => include_bytes!("../../../shaders/msl/ui.metallib"),
            Library::UiTransforms => include_bytes!("../../../shaders/msl/ui.transform.metallib"),
            Library::UiEffects => include_bytes!("../../../shaders/msl/ui.effects.metallib"),
            // (not in the program without the feature `svg-filters` of rf-render)
            Library::UiFilters if rf_render::SVG_FILTERS => include_bytes!("../../../shaders/msl/ui.filters.metallib"),
            Library::UiFilters => &[],
            Library::UiLcd => include_bytes!("../../../shaders/msl/ui.lcd.metallib"),
            Library::Mesh3d => include_bytes!("../../../shaders/msl/mesh3d.metallib"),
            Library::Mesh3dMaterial => include_bytes!("../../../shaders/msl/mesh3d.material.metallib"),
        }
    }

    /// # Safety
    /// `device` is an `MTLDevice`.
    unsafe fn make(self, device: Id) -> Result<Obj, Error> {
        use std::ffi::c_void;
        unsafe extern "C" {
            // libdispatch (part of libSystem). No queue and no destructor:
            // the data is copied.
            fn dispatch_data_create(buffer: *const c_void, size: usize, queue: *mut c_void, destructor: *mut c_void) -> Id;
            fn dispatch_release(object: Id);
        }
        let bytes = self.data();
        unsafe {
            let data = dispatch_data_create(bytes.as_ptr().cast(), bytes.len(), std::ptr::null_mut(), std::ptr::null_mut());
            let mut error = NIL;
            let library = msg![Id: device, "newLibraryWithData:error:", data => Id, &mut error => *mut Id];
            dispatch_release(data);
            made("newLibraryWithData", library, error)
        }
    }
}

/// The libraries made so far: (device, which, library). A library keeps its
/// device alive, so the device pointer stays the device's.
static LIBRARIES: Mutex<Vec<(usize, Library, Obj)>> = Mutex::new(Vec::new());

/// The shader library `which` for the device of `gpu`.
pub fn library(gpu: &Gpu, which: Library) -> Result<Obj, Error> {
    let device = gpu.device.id();
    let mut libraries = LIBRARIES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, _, library)) = libraries.iter().find(|(d, w, _)| (*d, *w) == (device as usize, which)) {
        return Ok(library.clone());
    }
    rf_trace::zone!("mtl.compile_shaders");
    let library = unsafe { which.make(device) }?;
    libraries.push((device as usize, which, library.clone()));
    Ok(library)
}

/// The function `name` of a library.
pub fn function(library: &Obj, name: &'static str) -> Result<Obj, Error> {
    let string = nsstring(name);
    unsafe {
        let function = msg![Id: library.id(), "newFunctionWithName:", string.id() => Id];
        Obj::owned(function).ok_or_else(|| Error::Metal { call: "newFunctionWithName", message: format!("the shader library has no function '{name}'") })
    }
}

/// What a render pipeline is made of.
pub struct PipelineInfo<'a> {
    /// The library of the vertex function.
    pub library: &'a Obj,
    /// The library of the fragment function, when it is another one.
    pub fragment_library: Option<&'a Obj>,
    pub vertex: &'static str,
    pub fragment: &'static str,
    /// `MTLPixelFormat` of the color attachment.
    pub format: usize,
    /// The blend per color channel (dual-source), for LCD text.
    pub lcd: bool,
    /// False: no blending, the shader writes the final pixel
    /// (`PipelineKind::Replace`).
    pub blend: bool,
    /// Samples per pixel.
    pub samples: usize,
    /// `MTLPixelFormat` of the depth attachment, if there is one.
    pub depth_format: Option<usize>,
}

/// Make a render pipeline state. Blending is premultiplied source-over, for
/// color and alpha. With `lcd` the shader's second output says how much of
/// the target each channel loses (see `rf_render::gpu`, "LCD text").
pub fn pipeline(gpu: &Gpu, info: &PipelineInfo) -> Result<Obj, Error> {
    // MTLBlendFactor
    const ONE: usize = 1;
    const ONE_MINUS_SOURCE_ALPHA: usize = 5;
    const ONE_MINUS_SOURCE1_COLOR: usize = 16;
    const ONE_MINUS_SOURCE1_ALPHA: usize = 18;
    let (color_factor, alpha_factor) = if info.lcd { (ONE_MINUS_SOURCE1_COLOR, ONE_MINUS_SOURCE1_ALPHA) } else { (ONE_MINUS_SOURCE_ALPHA, ONE_MINUS_SOURCE_ALPHA) };
    let vertex = function(info.library, info.vertex)?;
    let fragment = function(info.fragment_library.unwrap_or(info.library), info.fragment)?;
    unsafe {
        let d = made("MTLRenderPipelineDescriptor", msg![Id: msg![Id: class!("MTLRenderPipelineDescriptor"), "alloc"], "init"], NIL)?;
        msg![(): d.id(), "setVertexFunction:", vertex.id() => Id];
        msg![(): d.id(), "setFragmentFunction:", fragment.id() => Id];
        msg![(): d.id(), "setRasterSampleCount:", info.samples => usize];
        if let Some(depth) = info.depth_format {
            msg![(): d.id(), "setDepthAttachmentPixelFormat:", depth => usize];
        }
        let attachments = msg![Id: d.id(), "colorAttachments"];
        let color = msg![Id: attachments, "objectAtIndexedSubscript:", 0 => usize];
        msg![(): color, "setPixelFormat:", info.format => usize];
        msg![(): color, "setBlendingEnabled:", info.blend => bool];
        msg![(): color, "setSourceRGBBlendFactor:", ONE => usize];
        msg![(): color, "setDestinationRGBBlendFactor:", color_factor => usize];
        msg![(): color, "setSourceAlphaBlendFactor:", ONE => usize];
        msg![(): color, "setDestinationAlphaBlendFactor:", alpha_factor => usize];
        let mut error = NIL;
        let state = msg![Id: gpu.device.id(), "newRenderPipelineStateWithDescriptor:error:", d.id() => Id, &mut error => *mut Id];
        made("newRenderPipelineStateWithDescriptor", state, error)
    }
}
