//! The pool textures of effect layers (rf-render/src/gpu/layers.rs) and
//! the copy step between them.
//!
//! A pool texture is a color target the UI pipeline also reads. It lives
//! in GPU memory only. A texture that goes away needs no wait: the command
//! buffers that still use it keep it alive.

use crate::mtl::{Error, STORAGE_PRIVATE, USAGE_RENDER_TARGET, USAGE_SHADER_READ};
use crate::{MetalRenderer, TARGET_FORMAT};
use rf_objc::{Id, Obj, msg};
use rf_render::gpu::{LayerTexture, LayerTextures};

/// `MTLOrigin`: a corner of a box of texels.
#[repr(C)]
#[derive(Clone, Copy)]
struct Origin {
    x: usize,
    y: usize,
    z: usize,
}

/// `MTLSize`: the size of a box of texels.
#[repr(C)]
#[derive(Clone, Copy)]
struct Size {
    width: usize,
    height: usize,
    depth: usize,
}

#[derive(Default)]
pub(crate) struct Layers {
    pub textures: LayerTextures<Obj>,
    /// Scratch list: the sizes the frame wants (`Frame::layers`).
    sizes: Vec<LayerTexture>,
}

impl MetalRenderer {
    /// Make the pool textures the frame needs (`Frame::layers`) and free
    /// the ones it gave up. Nothing happens in a steady frame.
    pub(crate) fn prepare_layers(&mut self) -> Result<(), Error> {
        let mut wanted = std::mem::take(&mut self.layers.sizes);
        wanted.clear();
        wanted.extend_from_slice(self.builder.frame().layers);
        let gpu = &self.gpu;
        let usage = USAGE_RENDER_TARGET | USAGE_SHADER_READ;
        let made = self.layers.textures.sync(&wanted, |width, height| gpu.texture(TARGET_FORMAT, width, height, usage, 1, Some(STORAGE_PRIVATE)), drop);
        self.layers.sizes = wanted;
        made
    }
}

/// `Step::Copy`: the texels `rect` of the pool texture `from` into `to` at `at`.
///
/// # Safety
/// `command_buffer` is an `MTLCommandBuffer` with no encoder open.
pub(crate) unsafe fn copy(command_buffer: Id, textures: &LayerTextures<Obj>, from: u32, to: u32, rect: [u32; 4], at: [u32; 2]) {
    let (Some(source), Some(target)) = (textures.get(from as usize), textures.get(to as usize)) else { return };
    let origin = Origin { x: rect[0] as usize, y: rect[1] as usize, z: 0 };
    let size = Size { width: (rect[2] - rect[0]) as usize, height: (rect[3] - rect[1]) as usize, depth: 1 };
    let to_origin = Origin { x: at[0] as usize, y: at[1] as usize, z: 0 };
    unsafe {
        let blit = msg![Id: command_buffer, "blitCommandEncoder"];
        msg![(): blit, "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:",
            source.id() => Id, 0 => usize, 0 => usize, origin => Origin, size => Size,
            target.id() => Id, 0 => usize, 0 => usize, to_origin => Origin];
        msg![(): blit, "endEncoding"];
    }
}
