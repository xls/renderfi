//! Blit copies: the copy step between pool textures of effect layers
//! (rf-render/src/gpu/layers.rs), and pixels into a buffer the CPU reads.
//!
//! A pool texture is a color target the UI pipeline also reads. It lives
//! in GPU memory only. A texture that goes away needs no wait: the command
//! buffers that still use it keep it alive.

use rf_objc::{Id, msg};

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

/// `Step::Copy`: the texels `rect` (x0 y0 x1 y1) of the pool texture
/// `from` into `to` at `at`.
///
/// # Safety
/// `command_buffer` is an `MTLCommandBuffer` with no encoder open; the
/// textures are `MTLTexture`s of one format.
pub(crate) unsafe fn copy(command_buffer: Id, from: Id, to: Id, rect: [u32; 4], at: [u32; 2]) {
    let origin = Origin { x: rect[0] as usize, y: rect[1] as usize, z: 0 };
    let size = Size { width: (rect[2] - rect[0]) as usize, height: (rect[3] - rect[1]) as usize, depth: 1 };
    let to_origin = Origin { x: at[0] as usize, y: at[1] as usize, z: 0 };
    unsafe {
        let blit = msg![Id: command_buffer, "blitCommandEncoder"];
        msg![(): blit, "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:",
            from => Id, 0 => usize, 0 => usize, origin => Origin, size => Size,
            to => Id, 0 => usize, 0 => usize, to_origin => Origin];
        msg![(): blit, "endEncoding"];
    }
}

/// Atlas uploads: for each (offset, bytes per row, texels x0 y0 x1 y1,
/// texture), the rows in `buffer` from `offset` into the texture, all in
/// one blit encoder.
///
/// # Safety
/// `command_buffer` is an `MTLCommandBuffer` with no encoder open;
/// `buffer` is an `MTLBuffer` that holds the rows; each texture is an
/// `MTLTexture` the rectangle fits in.
pub(crate) unsafe fn copy_from_buffer(command_buffer: Id, buffer: Id, uploads: impl Iterator<Item = (usize, usize, [u32; 4], Id)>) {
    unsafe {
        let blit = msg![Id: command_buffer, "blitCommandEncoder"];
        for (offset, pitch, [x0, y0, x1, y1], texture) in uploads {
            let size = Size { width: (x1 - x0) as usize, height: (y1 - y0) as usize, depth: 1 };
            let origin = Origin { x: x0 as usize, y: y0 as usize, z: 0 };
            msg![(): blit, "copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:",
                buffer => Id, offset => usize, pitch => usize, pitch * size.height => usize, size => Size,
                texture => Id, 0 => usize, 0 => usize, origin => Origin];
        }
        msg![(): blit, "endEncoding"];
    }
}

/// Copy the texels `rect` (x, y, width, height) of the first mip level of
/// `texture` into `buffer`, rows `pitch` bytes apart.
///
/// # Safety
/// `command_buffer` is an `MTLCommandBuffer` with no encoder open;
/// `buffer` is an `MTLBuffer` large enough.
pub(crate) unsafe fn copy_to_buffer(command_buffer: Id, texture: Id, rect: [u32; 4], buffer: Id, pitch: usize) {
    let origin = Origin { x: rect[0] as usize, y: rect[1] as usize, z: 0 };
    let size = Size { width: rect[2] as usize, height: rect[3] as usize, depth: 1 };
    unsafe {
        let blit = msg![Id: command_buffer, "blitCommandEncoder"];
        msg![(): blit, "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:",
            texture => Id, 0 => usize, 0 => usize, origin => Origin, size => Size,
            buffer => Id, 0 => usize, pitch => usize, pitch * rect[3] as usize => usize];
        msg![(): blit, "endEncoding"];
    }
}
