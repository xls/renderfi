//! WASAPI host (Windows), with COM by hand and no crates.
//!
//! - Devices come from `IMMDeviceEnumerator`: every active endpoint, its
//!   name, direction, mix format and periods. The default device is the
//!   one of the "console" role (what the Sound settings show).
//! - An `IMMNotificationClient` of our own tells the app when devices come
//!   and go or the default changes (see [`com`]).
//! - Streams are event driven, on an audio thread of our own with MMCSS
//!   "Pro Audio" priority (see [`stream`]). Shared mode uses the engine's
//!   mix format (and small `IAudioClient3` periods when asked and
//!   possible), or lets the engine convert rate and channels. Exclusive
//!   mode finds a format the device takes (float32, int32, int24 in 32,
//!   int24, int16) and aligns the period the way the driver wants.
//!
//! Threads: we join the multithreaded apartment where no apartment is set
//! yet. See [`com`] for why the pointers may cross threads.

mod com;
mod ffi;
mod logic;
mod stream;

use super::*;
use com::{Com, Device, Enumerator, ensure_com};
use ffi::*;
use logic::{error_kind, frames_from_hns, hr_message};

/// An [`Error`] for a failed call, with its kind from the `HRESULT`.
fn err(what: &str, hr: HRESULT) -> Error {
    Error::new(error_kind(hr), hr_message(what, hr))
}

fn com_init() -> Result<(), Error> {
    ensure_com().map_err(|hr| Error::unavailable(hr_message("CoInitializeEx", hr)))
}

struct WasapiHost {
    enumerator: Enumerator,
    /// Our `IMMNotificationClient`, registered while the host lives.
    notifier: Com,
    registered: bool,
    events: Arc<EventQueue>,
}

pub(crate) fn host(events: Arc<EventQueue>) -> Result<Box<dyn HostImpl>, Error> {
    com_init()?;
    let enumerator = Enumerator::new().map_err(|hr| Error::unavailable(hr_message("CoCreateInstance(MMDeviceEnumerator)", hr)))?;
    let notifier = com::notifier(events.clone());
    // Without the callback the host still works; it only misses events.
    let registered = enumerator.register(&notifier).is_ok();
    Ok(Box::new(WasapiHost { enumerator, notifier, registered, events }))
}

impl Drop for WasapiHost {
    fn drop(&mut self) {
        if self.registered && com_init().is_ok() {
            self.enumerator.unregister(&self.notifier);
        }
    }
}

/// One device as a [`DeviceInfo`]; `None` when it fails (it may go away
/// while we list).
fn device_info(dev: &Device, default_out: Option<&str>, default_in: Option<&str>) -> Option<DeviceInfo> {
    let id = dev.id().ok()?;
    let direction = dev.direction().ok()?;
    let client = dev.activate().ok()?;
    let mix = client.mix_format().ok()?.header();
    let rate = mix.nSamplesPerSec;
    let channels = mix.nChannels;
    let buffer_range = client
        .device_period()
        .ok()
        .map(|(_, min)| (frames_from_hns(min, rate), frames_from_hns(logic::MAX_EXCLUSIVE_HNS, rate)));
    let default = if direction == Direction::Output { default_out } else { default_in };
    Some(DeviceInfo {
        name: dev.friendly_name().unwrap_or_else(|| id.clone()),
        is_default: default == Some(id.as_str()),
        id: DeviceId(id),
        direction,
        channels,
        // shared mode converts any rate
        sample_rates: Vec::new(),
        default_rate: rate,
        buffer_range,
        exclusive: true,
    })
}

impl HostImpl for WasapiHost {
    fn kind(&self) -> HostKind {
        HostKind::Wasapi
    }

    fn devices(&self) -> Result<Vec<DeviceInfo>, Error> {
        com_init()?;
        let list = self.enumerator.active(eAll).map_err(|hr| err("EnumAudioEndpoints", hr))?;
        let default_id = |flow| self.enumerator.default(flow).and_then(|d| d.id()).ok();
        let (out, inp) = (default_id(eRender), default_id(eCapture));
        Ok(list.iter().filter_map(|d| device_info(d, out.as_deref(), inp.as_deref())).collect())
    }

    fn open_output(&self, config: &StreamConfig, make: MakeOutput<'_>) -> Result<Box<dyn StreamImpl>, Error> {
        com_init()?;
        stream::open(&self.enumerator, &self.events, config, stream::Make::Output(make))
    }

    fn open_input(&self, config: &StreamConfig, make: MakeInput<'_>) -> Result<Box<dyn StreamImpl>, Error> {
        com_init()?;
        stream::open(&self.enumerator, &self.events, config, stream::Make::Input(make))
    }
}
