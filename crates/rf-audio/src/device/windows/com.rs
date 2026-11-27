//! COM by hand for the WASAPI host: a reference-counted pointer, typed
//! wrappers for the interfaces we call, and our own
//! `IMMNotificationClient` object.
//!
//! A COM object is a pointer to a struct whose first field points to a
//! table of functions (the vtable). Every vtable starts with the three
//! functions of `IUnknown`.
//!
//! Threads: we use the multithreaded apartment (MTA). The MMDevice and
//! WASAPI objects are free-threaded (their class says "Both"), so their
//! pointers may be used from any thread, also when the opening thread is
//! a single-threaded apartment (a UI thread with OLE). The audio thread
//! joins the MTA itself.

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::{NonNull, null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use super::ffi::*;
use crate::device::{DeviceEvent, Direction, EventQueue};

/// `Err` for a failed `HRESULT`.
pub fn check(hr: HRESULT) -> Result<(), HRESULT> {
    if hr >= 0 { Ok(()) } else { Err(hr) }
}

/// Joins this thread to the MTA once (if it is in no apartment yet). A
/// thread that is already a single-threaded apartment keeps it: the
/// objects we use work from there too. We never leave: the host may be
/// used from any thread at any time.
pub fn ensure_com() -> Result<(), HRESULT> {
    thread_local! {
        static DONE: Cell<bool> = const { Cell::new(false) };
    }
    if DONE.with(|d| d.get()) {
        return Ok(());
    }
    // SAFETY: the reserved argument must be null.
    let hr = unsafe { CoInitializeEx(null_mut(), COINIT_MULTITHREADED) };
    if hr < 0 && hr != RPC_E_CHANGED_MODE {
        return Err(hr);
    }
    DONE.with(|d| d.set(true));
    Ok(())
}

/// One reference to a COM object. Clone adds a reference, drop releases
/// it.
pub struct Com(NonNull<c_void>);

// SAFETY: the objects we hold are free-threaded (see the module comment),
// and COM reference counts are atomic in them.
unsafe impl Send for Com {}
// SAFETY: as above; the methods we call may run from several threads.
unsafe impl Sync for Com {}

impl Com {
    /// Takes over a reference that a COM call returned. `None` for null.
    ///
    /// # Safety
    /// `p` must be null or a live COM object whose reference the caller
    /// owns and hands over.
    pub unsafe fn from_raw(p: *mut c_void) -> Option<Com> {
        NonNull::new(p).map(Com)
    }

    pub fn as_ptr(&self) -> *mut c_void {
        self.0.as_ptr()
    }

    /// The vtable seen as `V`.
    ///
    /// # Safety
    /// The object must implement the interface of `V`.
    pub unsafe fn vtable<V>(&self) -> &V {
        // SAFETY: a COM object starts with a pointer to its vtable; the
        // caller says it is a `V`.
        unsafe { &**self.0.as_ptr().cast::<*const V>() }
    }

    /// Asks the object for another interface.
    pub fn query(&self, iid: &GUID) -> Result<Com, HRESULT> {
        let mut out = null_mut();
        // SAFETY: every COM object has IUnknown; `out` is a valid out pointer.
        check(unsafe { (self.vtable::<IUnknownVtbl>().QueryInterface)(self.as_ptr(), iid, &mut out) })?;
        // SAFETY: QueryInterface gave us one reference.
        unsafe { Com::from_raw(out) }.ok_or(E_POINTER)
    }
}

impl Clone for Com {
    fn clone(&self) -> Com {
        // SAFETY: a live object; we keep the new reference in the clone.
        unsafe { (self.vtable::<IUnknownVtbl>().AddRef)(self.as_ptr()) };
        Com(self.0)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: we own one reference.
        unsafe { (self.vtable::<IUnknownVtbl>().Release)(self.as_ptr()) };
    }
}

/// Calls method `m` of vtable `V` on the `Com` in `$s.0`.
macro_rules! call {
    ($s:expr, $V:ty, $m:ident ( $($arg:expr),* )) => {{
        let c: &Com = &$s.0;
        // SAFETY: each wrapper type only holds objects of its interface
        // (checked where it is made), and the arguments are valid for the
        // call (see each method).
        unsafe { (c.vtable::<$V>().$m)(c.as_ptr() $(, $arg)*) }
    }};
}

/// Runs a COM call that returns a new object through an out pointer.
fn out_object(f: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<Com, HRESULT> {
    let mut out = null_mut();
    check(f(&mut out))?;
    // SAFETY: the call gave us one reference.
    unsafe { Com::from_raw(out) }.ok_or(E_POINTER)
}

/// A string that COM gave us: UTF-16, null-ended, freed with
/// `CoTaskMemFree`.
///
/// # Safety
/// `p` must be null or such a string; it is freed here.
unsafe fn take_co_string(p: *mut u16) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: by the contract above.
    let s = unsafe { wide_to_string(p) };
    // SAFETY: COM allocated it with CoTaskMemAlloc.
    unsafe { CoTaskMemFree(p.cast()) };
    s
}

/// A null-ended UTF-16 string as a `String`.
///
/// # Safety
/// `p` must be null or point to a null-ended UTF-16 string.
pub unsafe fn wide_to_string(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    // SAFETY: the string ends with a 0, so every read up to it is in bounds.
    while unsafe { *p.add(n) } != 0 {
        n += 1;
    }
    // SAFETY: the n units before the 0.
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) })
}

pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub struct Enumerator(Com);

impl Enumerator {
    pub fn new() -> Result<Enumerator, HRESULT> {
        // SAFETY: valid ids and out pointer.
        let com = out_object(|out| unsafe { CoCreateInstance(&CLSID_MMDeviceEnumerator, null_mut(), CLSCTX_ALL, &IID_IMMDeviceEnumerator, out) })?;
        Ok(Enumerator(com))
    }

    /// The active devices of a flow (`eRender`, `eCapture`, `eAll`).
    pub fn active(&self, flow: u32) -> Result<Vec<Device>, HRESULT> {
        let coll = out_object(|out| call!(self, IMMDeviceEnumeratorVtbl, EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE, out)))?;
        // SAFETY: EnumAudioEndpoints gives an IMMDeviceCollection.
        let v: &IMMDeviceCollectionVtbl = unsafe { coll.vtable() };
        let mut count = 0;
        // SAFETY: a valid out pointer.
        check(unsafe { (v.GetCount)(coll.as_ptr(), &mut count) })?;
        let mut list = Vec::with_capacity(count as usize);
        for i in 0..count {
            // SAFETY: an index under the count and a valid out pointer.
            if let Ok(d) = out_object(|out| unsafe { (v.Item)(coll.as_ptr(), i, out) }) {
                list.push(Device(d));
            }
        }
        Ok(list)
    }

    /// The default device of a flow, in the "console" role: the device the
    /// Sound settings show as the default (the "multimedia" role is the
    /// same device on every Windows we know).
    pub fn default(&self, flow: u32) -> Result<Device, HRESULT> {
        out_object(|out| call!(self, IMMDeviceEnumeratorVtbl, GetDefaultAudioEndpoint(flow, eConsole, out))).map(Device)
    }

    pub fn device(&self, id: &str) -> Result<Device, HRESULT> {
        let w = to_wide(id);
        out_object(|out| call!(self, IMMDeviceEnumeratorVtbl, GetDevice(w.as_ptr(), out))).map(Device)
    }

    pub fn register(&self, client: &Com) -> Result<(), HRESULT> {
        check(call!(self, IMMDeviceEnumeratorVtbl, RegisterEndpointNotificationCallback(client.as_ptr())))
    }

    pub fn unregister(&self, client: &Com) {
        call!(self, IMMDeviceEnumeratorVtbl, UnregisterEndpointNotificationCallback(client.as_ptr()));
    }
}

pub struct Device(Com);

impl Device {
    pub fn id(&self) -> Result<String, HRESULT> {
        let mut p = null_mut();
        check(call!(self, IMMDeviceVtbl, GetId(&mut p)))?;
        // SAFETY: GetId gives a CoTaskMem string.
        Ok(unsafe { take_co_string(p) })
    }

    /// The name for people; `None` when the device has none.
    pub fn friendly_name(&self) -> Option<String> {
        let store = out_object(|out| call!(self, IMMDeviceVtbl, OpenPropertyStore(STGM_READ, out))).ok()?;
        let mut pv = PROPVARIANT { vt: 0, reserved: [0; 3], data: [0; 2] };
        // SAFETY: OpenPropertyStore gives an IPropertyStore; valid key and out pointer.
        let hr = unsafe { (store.vtable::<IPropertyStoreVtbl>().GetValue)(store.as_ptr(), &PKEY_Device_FriendlyName, &mut pv) };
        let name = if hr >= 0 && pv.vt == VT_LPWSTR {
            // SAFETY: a VT_LPWSTR value holds a null-ended string pointer first.
            Some(unsafe { wide_to_string(pv.data[0] as *const u16) })
        } else {
            None
        };
        // SAFETY: frees what GetValue put in the value (also fine when empty).
        unsafe { PropVariantClear(&mut pv) };
        name.filter(|n| !n.is_empty())
    }

    pub fn direction(&self) -> Result<Direction, HRESULT> {
        let ep = self.0.query(&IID_IMMEndpoint)?;
        let mut flow = 0;
        // SAFETY: the object said it is an IMMEndpoint; valid out pointer.
        check(unsafe { (ep.vtable::<IMMEndpointVtbl>().GetDataFlow)(ep.as_ptr(), &mut flow) })?;
        Ok(if flow == eCapture { Direction::Input } else { Direction::Output })
    }

    /// A new, not yet initialized audio client of this device.
    pub fn activate(&self) -> Result<AudioClient, HRESULT> {
        out_object(|out| call!(self, IMMDeviceVtbl, Activate(&IID_IAudioClient, CLSCTX_ALL, null(), out))).map(AudioClient)
    }
}

/// A wave format that WASAPI allocated (`GetMixFormat`), freed on drop.
pub struct MixFormat(NonNull<WAVEFORMATEX>);

impl MixFormat {
    pub fn as_ptr(&self) -> *const WAVEFORMATEX {
        self.0.as_ptr()
    }

    pub fn header(&self) -> WAVEFORMATEX {
        // SAFETY: GetMixFormat gives at least a WAVEFORMATEX.
        unsafe { self.0.as_ptr().read_unaligned() }
    }

    /// The valid bits and sub format, when it is the extensible form.
    pub fn extensible(&self) -> Option<(u16, GUID)> {
        let h = self.header();
        if h.wFormatTag != WAVE_FORMAT_EXTENSIBLE || h.cbSize < 22 {
            return None;
        }
        // SAFETY: the tag and size say the extensible part is there.
        let x = unsafe { self.0.as_ptr().cast::<WAVEFORMATEXTENSIBLE>().read_unaligned() };
        Some((x.wValidBitsPerSample, x.SubFormat))
    }
}

impl Drop for MixFormat {
    fn drop(&mut self) {
        // SAFETY: WASAPI allocated it with CoTaskMemAlloc.
        unsafe { CoTaskMemFree(self.0.as_ptr().cast()) };
    }
}

/// `IAudioClient`.
#[derive(Clone)]
pub struct AudioClient(Com);

impl AudioClient {
    pub fn mix_format(&self) -> Result<MixFormat, HRESULT> {
        let mut p = null_mut();
        check(call!(self, IAudioClientVtbl, GetMixFormat(&mut p)))?;
        NonNull::new(p).map(MixFormat).ok_or(E_POINTER)
    }

    /// The default and the smallest period, in 100 ns units.
    pub fn device_period(&self) -> Result<(i64, i64), HRESULT> {
        let (mut d, mut m) = (0, 0);
        check(call!(self, IAudioClientVtbl, GetDevicePeriod(&mut d, &mut m)))?;
        Ok((d, m))
    }

    /// `format` must point to a valid wave format.
    pub fn supports_exclusive(&self, format: *const WAVEFORMATEX) -> bool {
        call!(self, IAudioClientVtbl, IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, format, null_mut())) == S_OK
    }

    /// `format` must point to a valid wave format.
    pub fn initialize(&self, mode: u32, flags: u32, buffer: i64, period: i64, format: *const WAVEFORMATEX) -> Result<(), HRESULT> {
        check(call!(self, IAudioClientVtbl, Initialize(mode, flags, buffer, period, format, null())))
    }

    /// The `IAudioClient3` engine periods for `format` (default,
    /// fundamental, min, max frames) and the interface; `None` before
    /// Windows 10.
    pub fn engine_periods(&self, format: *const WAVEFORMATEX) -> Option<(Com, [u32; 4])> {
        let c3 = self.0.query(&IID_IAudioClient3).ok()?;
        let mut p = [0u32; 4];
        let [a, b, c, d] = &mut p;
        // SAFETY: the object said it is an IAudioClient3; valid pointers.
        let hr = unsafe { (c3.vtable::<IAudioClient3Vtbl>().GetSharedModeEnginePeriod)(c3.as_ptr(), format, a, b, c, d) };
        (hr >= 0).then_some((c3, p))
    }

    /// `IAudioClient3::InitializeSharedAudioStream`; `c3` from
    /// [`AudioClient::engine_periods`].
    pub fn initialize_shared_small(c3: &Com, flags: u32, period: u32, format: *const WAVEFORMATEX) -> Result<(), HRESULT> {
        // SAFETY: `c3` is an IAudioClient3; the format pointer is valid.
        check(unsafe { (c3.vtable::<IAudioClient3Vtbl>().InitializeSharedAudioStream)(c3.as_ptr(), flags, period, format, null()) })
    }

    pub fn buffer_size(&self) -> Result<u32, HRESULT> {
        let mut n = 0;
        check(call!(self, IAudioClientVtbl, GetBufferSize(&mut n)))?;
        Ok(n)
    }

    pub fn stream_latency(&self) -> Result<i64, HRESULT> {
        let mut n = 0;
        check(call!(self, IAudioClientVtbl, GetStreamLatency(&mut n)))?;
        Ok(n)
    }

    pub fn padding(&self) -> Result<u32, HRESULT> {
        let mut n = 0;
        check(call!(self, IAudioClientVtbl, GetCurrentPadding(&mut n)))?;
        Ok(n)
    }

    pub fn set_event(&self, event: HANDLE) -> Result<(), HRESULT> {
        check(call!(self, IAudioClientVtbl, SetEventHandle(event)))
    }

    pub fn start(&self) -> Result<(), HRESULT> {
        check(call!(self, IAudioClientVtbl, Start()))
    }

    pub fn stop(&self) {
        call!(self, IAudioClientVtbl, Stop());
    }

    fn service(&self, iid: &GUID) -> Result<Com, HRESULT> {
        out_object(|out| call!(self, IAudioClientVtbl, GetService(iid, out)))
    }

    pub fn render_client(&self) -> Result<RenderClient, HRESULT> {
        self.service(&IID_IAudioRenderClient).map(RenderClient)
    }

    pub fn capture_client(&self) -> Result<CaptureClient, HRESULT> {
        self.service(&IID_IAudioCaptureClient).map(CaptureClient)
    }

    pub fn clock(&self) -> Result<Clock, HRESULT> {
        self.service(&IID_IAudioClock).map(Clock)
    }
}

/// `IAudioRenderClient`.
pub struct RenderClient(Com);

impl RenderClient {
    /// Room for `frames` frames in the device buffer, ours until
    /// [`RenderClient::release`].
    pub fn get(&self, frames: u32) -> Result<*mut u8, HRESULT> {
        let mut p = null_mut();
        check(call!(self, IAudioRenderClientVtbl, GetBuffer(frames, &mut p)))?;
        if p.is_null() { Err(E_POINTER) } else { Ok(p) }
    }

    pub fn release(&self, frames: u32, flags: u32) -> Result<(), HRESULT> {
        check(call!(self, IAudioRenderClientVtbl, ReleaseBuffer(frames, flags)))
    }
}

/// One packet of captured audio.
pub struct Packet {
    pub data: *const u8,
    pub frames: u32,
    pub flags: u32,
    /// When the first frame was recorded, in 100 ns units of the
    /// performance counter.
    pub qpc_hns: u64,
}

/// `IAudioCaptureClient`.
pub struct CaptureClient(Com);

impl CaptureClient {
    pub fn next_packet_size(&self) -> Result<u32, HRESULT> {
        let mut n = 0;
        check(call!(self, IAudioCaptureClientVtbl, GetNextPacketSize(&mut n)))?;
        Ok(n)
    }

    pub fn get(&self) -> Result<Packet, HRESULT> {
        let (mut data, mut frames, mut flags, mut pos, mut qpc) = (null_mut(), 0, 0, 0, 0);
        check(call!(self, IAudioCaptureClientVtbl, GetBuffer(&mut data, &mut frames, &mut flags, &mut pos, &mut qpc)))?;
        Ok(Packet { data, frames, flags, qpc_hns: qpc })
    }

    pub fn release(&self, frames: u32) -> Result<(), HRESULT> {
        check(call!(self, IAudioCaptureClientVtbl, ReleaseBuffer(frames)))
    }
}

/// `IAudioClock`.
pub struct Clock(Com);

impl Clock {
    pub fn frequency(&self) -> Result<u64, HRESULT> {
        let mut f = 0;
        check(call!(self, IAudioClockVtbl, GetFrequency(&mut f)))?;
        Ok(f)
    }

    /// The device position (in frequency units) and when it was there
    /// (100 ns units of the performance counter).
    pub fn position(&self) -> Result<(u64, u64), HRESULT> {
        let (mut pos, mut qpc) = (0, 0);
        check(call!(self, IAudioClockVtbl, GetPosition(&mut pos, &mut qpc)))?;
        Ok((pos, qpc))
    }
}

// ---- IMMNotificationClient ----

/// Our `IMMNotificationClient`: Windows calls it on its own threads when
/// devices change, and it puts events in the host's queue.
#[repr(C)]
struct Notifier {
    /// Must be the first field: COM reads the vtable pointer from the
    /// start of the object.
    vtbl: &'static IMMNotificationClientVtbl,
    refs: AtomicU32,
    events: Arc<EventQueue>,
}

static NOTIFIER_VTBL: IMMNotificationClientVtbl = IMMNotificationClientVtbl {
    base: IUnknownVtbl { QueryInterface: n_query, AddRef: n_add_ref, Release: n_release },
    OnDeviceStateChanged: n_state_changed,
    OnDeviceAdded: n_added,
    OnDeviceRemoved: n_removed,
    OnDefaultDeviceChanged: n_default_changed,
    OnPropertyValueChanged: n_property_changed,
};

/// A new notification client with one reference (held by the `Com`).
pub fn notifier(events: Arc<EventQueue>) -> Com {
    let p = Box::into_raw(Box::new(Notifier { vtbl: &NOTIFIER_VTBL, refs: AtomicU32::new(1), events }));
    // SAFETY: a live object with one reference, which we hand over.
    unsafe { Com::from_raw(p.cast()) }.expect("Box::into_raw is never null")
}

/// # Safety
/// `this` must be a live `Notifier`.
unsafe fn notifier_ref<'a>(this: *mut c_void) -> &'a Notifier {
    // SAFETY: by the contract above.
    unsafe { &*this.cast::<Notifier>() }
}

/// Pushes an event; a panic in the app's waker must not cross into
/// Windows.
fn push(this: *mut c_void, e: DeviceEvent) -> HRESULT {
    // SAFETY: Windows only calls us with our own live object.
    let n = unsafe { notifier_ref(this) };
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| n.events.push(e)));
    S_OK
}

unsafe extern "system" fn n_query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() || iid.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM passes valid pointers and our own object.
    unsafe {
        if *iid == IID_IUnknown || *iid == IID_IMMNotificationClient {
            notifier_ref(this).refs.fetch_add(1, Ordering::Relaxed);
            *out = this;
            S_OK
        } else {
            *out = null_mut();
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn n_add_ref(this: *mut c_void) -> u32 {
    // SAFETY: COM passes our own live object.
    unsafe { notifier_ref(this) }.refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn n_release(this: *mut c_void) -> u32 {
    // SAFETY: COM passes our own live object.
    let left = unsafe { notifier_ref(this) }.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 {
        // SAFETY: the last reference is gone, so nobody can reach the
        // object any more; it came from Box::into_raw in `notifier`.
        drop(unsafe { Box::from_raw(this.cast::<Notifier>()) });
    }
    left
}

unsafe extern "system" fn n_state_changed(this: *mut c_void, _id: *const u16, _state: u32) -> HRESULT {
    push(this, DeviceEvent::DevicesChanged)
}

unsafe extern "system" fn n_added(this: *mut c_void, _id: *const u16) -> HRESULT {
    push(this, DeviceEvent::DevicesChanged)
}

unsafe extern "system" fn n_removed(this: *mut c_void, _id: *const u16) -> HRESULT {
    push(this, DeviceEvent::DevicesChanged)
}

unsafe extern "system" fn n_default_changed(this: *mut c_void, flow: u32, role: u32, _id: *const u16) -> HRESULT {
    // Windows sends one call per role; we follow the console role only
    // (the one `Enumerator::default` uses).
    if role != eConsole {
        return S_OK;
    }
    let dir = if flow == eCapture { Direction::Input } else { Direction::Output };
    push(this, DeviceEvent::DefaultChanged(dir))
}

unsafe extern "system" fn n_property_changed(this: *mut c_void, _id: *const u16, key: PROPERTYKEY) -> HRESULT {
    // Many properties change all the time (volume, jack info); only the
    // name and the engine format change what `devices()` returns.
    if key == PKEY_Device_FriendlyName || key == PKEY_AudioEngine_DeviceFormat {
        return push(this, DeviceEvent::DevicesChanged);
    }
    S_OK
}
