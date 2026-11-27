use super::super::*;

pub(crate) fn host(_events: Arc<EventQueue>) -> Result<Box<dyn HostImpl>, Error> {
    Err(Error::unavailable("not written yet"))
}
