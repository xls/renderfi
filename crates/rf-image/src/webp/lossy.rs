//! VP8, the WebP lossy format (key frames).

use super::{FORMAT, bad};
use crate::image::Result;
use crate::provider::CancelToken;
use crate::util;

/// Width and height of a VP8 key frame.
pub(super) fn header(data: &[u8]) -> Result<(u32, u32)> {
    if data.len() < 10 || data[0] & 1 != 0 || data[3..6] != [0x9D, 0x01, 0x2A] {
        return Err(bad("bad VP8 frame header"));
    }
    let w = u32::from(util::le16(data, 6).unwrap_or(0) & 0x3FFF);
    let h = u32::from(util::le16(data, 8).unwrap_or(0) & 0x3FFF);
    util::check_size(w, h)?;
    Ok((w, h))
}

/// Decode a VP8 key frame to opaque 0xFFRRGGBB pixels.
pub(super) fn decode(data: &[u8], _cancel: &CancelToken) -> Result<(u32, u32, Vec<u32>)> {
    header(data)?;
    Err(util::unsupported(FORMAT, "lossy WebP"))
}
