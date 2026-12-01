//! The decoders of this platform, in the order they are asked.
//!
//! The built-in decoder is first: it knows its files by their first bytes
//! and leaves every other source to the platform's decoder.

use crate::decoder::Provider;
use std::sync::Arc;

pub(crate) fn providers() -> Vec<Arc<dyn Provider>> {
    #[allow(unused_mut)]
    let mut list: Vec<Arc<dyn Provider>> = vec![Arc::new(crate::avi::AviProvider)];
    #[cfg(all(target_os = "linux", feature = "gstreamer"))]
    list.push(Arc::new(crate::gstreamer::GstProvider));
    list
}
