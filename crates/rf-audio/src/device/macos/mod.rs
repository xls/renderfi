//! CoreAudio host (macOS). Written in a later step of this milestone.

use super::*;

pub(crate) fn host(_events: Arc<EventQueue>) -> Result<Box<dyn HostImpl>, Error> {
    Err(Error::unavailable("CoreAudio host not written yet"))
}
