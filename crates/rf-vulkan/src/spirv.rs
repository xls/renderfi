//! The SPIR-V of the shaders, packed by `build.rs` (its top says how) and
//! unpacked here when a shader module is made. The words are freed after
//! the call: the driver keeps its own copy.

use crate::gpu::{Error, Gpu, check};
use crate::vk::*;
use std::ptr::null;

/// A packed shader of `shaders/`, by its file name without `.spv`.
macro_rules! packed_spirv {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".spv.z")).as_slice()
    };
}
pub(crate) use packed_spirv;

/// The words of a packed shader.
fn unpack(packed: &[u8]) -> Result<Vec<u32>, Error> {
    let bad = || Error::Unsupported("a built-in shader is damaged".into());
    let (head, stream) = packed.split_first_chunk::<4>().ok_or_else(bad)?;
    let bytes = u32::from_le_bytes(*head) as usize;
    let planes = rf_image::inflate::deflate(stream, bytes, bytes).map_err(|_| bad())?;
    let words = bytes / 4;
    if planes.len() != bytes || !bytes.is_multiple_of(4) {
        return Err(bad());
    }
    Ok((0..words).map(|i| u32::from_le_bytes([planes[i], planes[words + i], planes[2 * words + i], planes[3 * words + i]])).collect())
}

/// Make a shader module from a packed shader.
pub(crate) fn module(gpu: &Gpu, packed: &[u8], module: &mut VkShaderModule) -> Result<(), Error> {
    let code = unpack(packed)?;
    let info = VkShaderModuleCreateInfo { codeSize: code.len() * 4, pCode: code.as_ptr(), ..Default::default() };
    check("vkCreateShaderModule", unsafe { (gpu.fns.vkCreateShaderModule)(gpu.device, &info, null(), module) })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_packed_shader_unpacks_to_its_file() {
        for (packed, file) in [
            (packed_spirv!("ui.vert"), include_bytes!("../../../shaders/ui.vert.spv").as_slice()),
            (packed_spirv!("ui.effects.frag"), include_bytes!("../../../shaders/ui.effects.frag.spv").as_slice()),
            (packed_spirv!("ui.filters.frag"), include_bytes!("../../../shaders/ui.filters.frag.spv").as_slice()),
            (packed_spirv!("mesh3d.frag"), include_bytes!("../../../shaders/mesh3d.frag.spv").as_slice()),
        ] {
            let words = super::unpack(packed).expect("unpack");
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            assert_eq!(bytes, file);
        }
        assert!(super::unpack(&[1, 2, 3]).is_err());
        assert!(super::unpack(&[8, 0, 0, 0, 0xff, 0xff]).is_err());
    }
}
