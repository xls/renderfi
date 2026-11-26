//! Bounds-checked big-endian readers. Every read returns `None` past the end.

#[inline]
pub(crate) fn u8_at(d: &[u8], o: usize) -> Option<u8> {
    d.get(o).copied()
}

#[inline]
pub(crate) fn i8_at(d: &[u8], o: usize) -> Option<i8> {
    d.get(o).map(|&b| b as i8)
}

#[inline]
pub(crate) fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    let b = d.get(o..o.checked_add(2)?)?;
    Some(u16::from_be_bytes([b[0], b[1]]))
}

#[inline]
pub(crate) fn i16_at(d: &[u8], o: usize) -> Option<i16> {
    u16_at(d, o).map(|v| v as i16)
}

#[inline]
pub(crate) fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    let b = d.get(o..o.checked_add(4)?)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

#[inline]
pub(crate) fn tag_at(d: &[u8], o: usize) -> Option<[u8; 4]> {
    let b = d.get(o..o.checked_add(4)?)?;
    Some([b[0], b[1], b[2], b[3]])
}

/// A 24 bit offset.
#[inline]
pub(crate) fn u24_at(d: &[u8], o: usize) -> Option<u32> {
    let b = d.get(o..o.checked_add(3)?)?;
    Some(u32::from_be_bytes([0, b[0], b[1], b[2]]))
}

/// F2Dot14 fixed point.
#[inline]
pub(crate) fn f2dot14_at(d: &[u8], o: usize) -> Option<f32> {
    i16_at(d, o).map(|v| v as f32 / 16384.0)
}

/// Sub-slice `[off, off+len)` or `None` when out of range.
#[inline]
pub(crate) fn slice(d: &[u8], off: usize, len: usize) -> Option<&[u8]> {
    d.get(off..off.checked_add(len)?)
}
