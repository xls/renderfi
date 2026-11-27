//! The Windows types, ids and functions that the WASAPI host needs, by
//! hand (no crates). Names follow the Windows headers so they are easy to
//! look up; vtable slots we never call are plain `usize`.

#![allow(non_snake_case, non_camel_case_types, non_upper_case_globals, clippy::upper_case_acronyms, dead_code)]

use std::ffi::c_void;

pub type HRESULT = i32;
pub type HANDLE = *mut c_void;
pub type BOOL = i32;
/// A time in 100 ns units.
pub type REFERENCE_TIME = i64;
type This = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

const fn guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> GUID {
    GUID { data1, data2, data3, data4 }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PROPERTYKEY {
    pub fmtid: GUID,
    pub pid: u32,
}

/// A `PROPVARIANT`: a type tag and 16 bytes (8 on 32-bit) of value. We
/// only read `VT_LPWSTR`, whose string pointer is the first word.
#[repr(C)]
pub struct PROPVARIANT {
    pub vt: u16,
    pub reserved: [u16; 3],
    pub data: [usize; 2],
}

/// `WAVEFORMATEX`. The Windows headers pack it to 1 byte (18 bytes long).
#[repr(C, packed)]
#[derive(Clone, Copy, Debug)]
pub struct WAVEFORMATEX {
    pub wFormatTag: u16,
    pub nChannels: u16,
    pub nSamplesPerSec: u32,
    pub nAvgBytesPerSec: u32,
    pub nBlockAlign: u16,
    pub wBitsPerSample: u16,
    /// Bytes of extra data after this struct (22 for the extensible form).
    pub cbSize: u16,
}

/// `WAVEFORMATEXTENSIBLE` (40 bytes, packed like `WAVEFORMATEX`).
#[repr(C, packed)]
#[derive(Clone, Copy, Debug)]
pub struct WAVEFORMATEXTENSIBLE {
    pub Format: WAVEFORMATEX,
    /// `wValidBitsPerSample` (the union's only member we use).
    pub wValidBitsPerSample: u16,
    pub dwChannelMask: u32,
    pub SubFormat: GUID,
}

pub const WAVE_FORMAT_PCM: u16 = 1;
pub const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
pub const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

pub const KSDATAFORMAT_SUBTYPE_PCM: GUID = guid(0x0000_0001, 0x0000, 0x0010, [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71]);
pub const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID = guid(0x0000_0003, 0x0000, 0x0010, [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71]);

pub const CLSID_MMDeviceEnumerator: GUID = guid(0xBCDE_0395, 0xE52F, 0x467C, [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E]);
pub const IID_IUnknown: GUID = guid(0x0000_0000, 0x0000, 0x0000, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
pub const IID_IMMDeviceEnumerator: GUID = guid(0xA956_64D2, 0x9614, 0x4F35, [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6]);
pub const IID_IMMNotificationClient: GUID = guid(0x7991_EEC9, 0x7E89, 0x4D85, [0x83, 0x90, 0x6C, 0x70, 0x3C, 0xEC, 0x60, 0xC0]);
pub const IID_IMMEndpoint: GUID = guid(0x1BE0_9788, 0x6894, 0x4089, [0x85, 0x86, 0x9A, 0x2A, 0x6C, 0x26, 0x5A, 0xC5]);
pub const IID_IAudioClient: GUID = guid(0x1CB9_AD4C, 0xDBFA, 0x4C32, [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2]);
pub const IID_IAudioClient3: GUID = guid(0x7ED4_EE07, 0x8E67, 0x4CD4, [0x8C, 0x1A, 0x2B, 0x7A, 0x59, 0x87, 0xAD, 0x42]);
pub const IID_IAudioRenderClient: GUID = guid(0xF294_ACFC, 0x3146, 0x4483, [0xA7, 0xBF, 0xAD, 0xDC, 0xA7, 0xC2, 0x60, 0xE2]);
pub const IID_IAudioCaptureClient: GUID = guid(0xC8AD_BD64, 0xE71E, 0x48A0, [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17]);
pub const IID_IAudioClock: GUID = guid(0xCD63_314F, 0x3FBA, 0x4A1B, [0x81, 0x2C, 0xEF, 0x96, 0x35, 0x87, 0x28, 0xE7]);

pub const PKEY_Device_FriendlyName: PROPERTYKEY =
    PROPERTYKEY { fmtid: guid(0xA45C_254E, 0xDF1C, 0x4EFD, [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0]), pid: 14 };
/// The format the audio engine runs a device at (its mix format).
pub const PKEY_AudioEngine_DeviceFormat: PROPERTYKEY =
    PROPERTYKEY { fmtid: guid(0xF19F_064D, 0x082C, 0x4E27, [0xBC, 0x73, 0x68, 0x82, 0xA1, 0xBB, 0x8E, 0x4C]), pid: 0 };

pub const S_OK: HRESULT = 0;
pub const S_FALSE: HRESULT = 1;
pub const E_FAIL: HRESULT = 0x8000_4005_u32 as i32;
pub const E_NOINTERFACE: HRESULT = 0x8000_4002_u32 as i32;
pub const E_POINTER: HRESULT = 0x8000_4003_u32 as i32;
pub const E_INVALIDARG: HRESULT = 0x8007_0057_u32 as i32;
pub const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;
/// `HRESULT_FROM_WIN32(ERROR_NOT_FOUND)`.
pub const E_NOTFOUND: HRESULT = 0x8007_0490_u32 as i32;
pub const RPC_E_CHANGED_MODE: HRESULT = 0x8001_0106_u32 as i32;
pub const REGDB_E_CLASSNOTREG: HRESULT = 0x8004_0154_u32 as i32;

const fn audclnt_err(n: u32) -> HRESULT {
    (0x8889_0000 | n) as i32
}
pub const AUDCLNT_E_NOT_INITIALIZED: HRESULT = audclnt_err(0x001);
pub const AUDCLNT_E_WRONG_ENDPOINT_TYPE: HRESULT = audclnt_err(0x003);
pub const AUDCLNT_E_DEVICE_INVALIDATED: HRESULT = audclnt_err(0x004);
pub const AUDCLNT_E_UNSUPPORTED_FORMAT: HRESULT = audclnt_err(0x008);
pub const AUDCLNT_E_INVALID_SIZE: HRESULT = audclnt_err(0x009);
pub const AUDCLNT_E_DEVICE_IN_USE: HRESULT = audclnt_err(0x00A);
pub const AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED: HRESULT = audclnt_err(0x00E);
pub const AUDCLNT_E_ENDPOINT_CREATE_FAILED: HRESULT = audclnt_err(0x00F);
pub const AUDCLNT_E_SERVICE_NOT_RUNNING: HRESULT = audclnt_err(0x010);
pub const AUDCLNT_E_EXCLUSIVE_MODE_ONLY: HRESULT = audclnt_err(0x012);
pub const AUDCLNT_E_BUFDURATION_PERIOD_NOT_EQUAL: HRESULT = audclnt_err(0x013);
pub const AUDCLNT_E_INCORRECT_BUFFER_SIZE: HRESULT = audclnt_err(0x015);
pub const AUDCLNT_E_BUFFER_SIZE_ERROR: HRESULT = audclnt_err(0x016);
pub const AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED: HRESULT = audclnt_err(0x019);
pub const AUDCLNT_E_INVALID_DEVICE_PERIOD: HRESULT = audclnt_err(0x020);
pub const AUDCLNT_E_RESOURCES_INVALIDATED: HRESULT = audclnt_err(0x026);

pub const AUDCLNT_SHAREMODE_SHARED: u32 = 0;
pub const AUDCLNT_SHAREMODE_EXCLUSIVE: u32 = 1;
pub const AUDCLNT_STREAMFLAGS_EVENTCALLBACK: u32 = 0x0004_0000;
pub const AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM: u32 = 0x8000_0000;
pub const AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY: u32 = 0x0800_0000;
pub const AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY: u32 = 1;
pub const AUDCLNT_BUFFERFLAGS_SILENT: u32 = 2;
pub const AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR: u32 = 4;

pub const CLSCTX_ALL: u32 = 1 | 2 | 4 | 16;
pub const COINIT_MULTITHREADED: u32 = 0;
pub const DEVICE_STATE_ACTIVE: u32 = 1;
pub const STGM_READ: u32 = 0;
pub const VT_LPWSTR: u16 = 31;

/// `EDataFlow`.
pub const eRender: u32 = 0;
pub const eCapture: u32 = 1;
pub const eAll: u32 = 2;
/// `ERole`.
pub const eConsole: u32 = 0;

pub const WAIT_OBJECT_0: u32 = 0;
pub const WAIT_TIMEOUT: u32 = 0x102;

#[repr(C)]
pub struct IUnknownVtbl {
    pub QueryInterface: unsafe extern "system" fn(this: This, iid: *const GUID, out: *mut *mut c_void) -> HRESULT,
    pub AddRef: unsafe extern "system" fn(this: This) -> u32,
    pub Release: unsafe extern "system" fn(this: This) -> u32,
}

#[repr(C)]
pub struct IMMDeviceEnumeratorVtbl {
    pub base: IUnknownVtbl,
    pub EnumAudioEndpoints: unsafe extern "system" fn(this: This, flow: u32, state_mask: u32, out: *mut *mut c_void) -> HRESULT,
    pub GetDefaultAudioEndpoint: unsafe extern "system" fn(this: This, flow: u32, role: u32, out: *mut *mut c_void) -> HRESULT,
    pub GetDevice: unsafe extern "system" fn(this: This, id: *const u16, out: *mut *mut c_void) -> HRESULT,
    pub RegisterEndpointNotificationCallback: unsafe extern "system" fn(this: This, client: *mut c_void) -> HRESULT,
    pub UnregisterEndpointNotificationCallback: unsafe extern "system" fn(this: This, client: *mut c_void) -> HRESULT,
}

#[repr(C)]
pub struct IMMDeviceCollectionVtbl {
    pub base: IUnknownVtbl,
    pub GetCount: unsafe extern "system" fn(this: This, count: *mut u32) -> HRESULT,
    pub Item: unsafe extern "system" fn(this: This, index: u32, out: *mut *mut c_void) -> HRESULT,
}

#[repr(C)]
pub struct IMMDeviceVtbl {
    pub base: IUnknownVtbl,
    pub Activate: unsafe extern "system" fn(this: This, iid: *const GUID, ctx: u32, params: *const PROPVARIANT, out: *mut *mut c_void) -> HRESULT,
    pub OpenPropertyStore: unsafe extern "system" fn(this: This, access: u32, out: *mut *mut c_void) -> HRESULT,
    pub GetId: unsafe extern "system" fn(this: This, id: *mut *mut u16) -> HRESULT,
    pub GetState: unsafe extern "system" fn(this: This, state: *mut u32) -> HRESULT,
}

#[repr(C)]
pub struct IMMEndpointVtbl {
    pub base: IUnknownVtbl,
    pub GetDataFlow: unsafe extern "system" fn(this: This, flow: *mut u32) -> HRESULT,
}

#[repr(C)]
pub struct IPropertyStoreVtbl {
    pub base: IUnknownVtbl,
    pub GetCount: usize,
    pub GetAt: usize,
    pub GetValue: unsafe extern "system" fn(this: This, key: *const PROPERTYKEY, value: *mut PROPVARIANT) -> HRESULT,
    pub SetValue: usize,
    pub Commit: usize,
}

#[repr(C)]
pub struct IMMNotificationClientVtbl {
    pub base: IUnknownVtbl,
    pub OnDeviceStateChanged: unsafe extern "system" fn(this: This, id: *const u16, state: u32) -> HRESULT,
    pub OnDeviceAdded: unsafe extern "system" fn(this: This, id: *const u16) -> HRESULT,
    pub OnDeviceRemoved: unsafe extern "system" fn(this: This, id: *const u16) -> HRESULT,
    pub OnDefaultDeviceChanged: unsafe extern "system" fn(this: This, flow: u32, role: u32, id: *const u16) -> HRESULT,
    pub OnPropertyValueChanged: unsafe extern "system" fn(this: This, id: *const u16, key: PROPERTYKEY) -> HRESULT,
}

#[repr(C)]
pub struct IAudioClientVtbl {
    pub base: IUnknownVtbl,
    pub Initialize: unsafe extern "system" fn(
        this: This,
        mode: u32,
        flags: u32,
        buffer: REFERENCE_TIME,
        period: REFERENCE_TIME,
        format: *const WAVEFORMATEX,
        session: *const GUID,
    ) -> HRESULT,
    pub GetBufferSize: unsafe extern "system" fn(this: This, frames: *mut u32) -> HRESULT,
    pub GetStreamLatency: unsafe extern "system" fn(this: This, latency: *mut REFERENCE_TIME) -> HRESULT,
    pub GetCurrentPadding: unsafe extern "system" fn(this: This, frames: *mut u32) -> HRESULT,
    pub IsFormatSupported: unsafe extern "system" fn(this: This, mode: u32, format: *const WAVEFORMATEX, closest: *mut *mut WAVEFORMATEX) -> HRESULT,
    pub GetMixFormat: unsafe extern "system" fn(this: This, format: *mut *mut WAVEFORMATEX) -> HRESULT,
    pub GetDevicePeriod: unsafe extern "system" fn(this: This, default: *mut REFERENCE_TIME, min: *mut REFERENCE_TIME) -> HRESULT,
    pub Start: unsafe extern "system" fn(this: This) -> HRESULT,
    pub Stop: unsafe extern "system" fn(this: This) -> HRESULT,
    pub Reset: unsafe extern "system" fn(this: This) -> HRESULT,
    pub SetEventHandle: unsafe extern "system" fn(this: This, event: HANDLE) -> HRESULT,
    pub GetService: unsafe extern "system" fn(this: This, iid: *const GUID, out: *mut *mut c_void) -> HRESULT,
}

#[repr(C)]
pub struct IAudioClient3Vtbl {
    pub base: IAudioClientVtbl,
    /// `IAudioClient2`: IsOffloadCapable, SetClientProperties, GetBufferSizeLimits.
    pub client2: [usize; 3],
    pub GetSharedModeEnginePeriod: unsafe extern "system" fn(
        this: This,
        format: *const WAVEFORMATEX,
        default: *mut u32,
        fundamental: *mut u32,
        min: *mut u32,
        max: *mut u32,
    ) -> HRESULT,
    pub GetCurrentSharedModeEnginePeriod: usize,
    pub InitializeSharedAudioStream: unsafe extern "system" fn(this: This, flags: u32, period: u32, format: *const WAVEFORMATEX, session: *const GUID) -> HRESULT,
}

#[repr(C)]
pub struct IAudioRenderClientVtbl {
    pub base: IUnknownVtbl,
    pub GetBuffer: unsafe extern "system" fn(this: This, frames: u32, data: *mut *mut u8) -> HRESULT,
    pub ReleaseBuffer: unsafe extern "system" fn(this: This, frames: u32, flags: u32) -> HRESULT,
}

#[repr(C)]
pub struct IAudioCaptureClientVtbl {
    pub base: IUnknownVtbl,
    pub GetBuffer: unsafe extern "system" fn(this: This, data: *mut *mut u8, frames: *mut u32, flags: *mut u32, device_pos: *mut u64, qpc_pos: *mut u64) -> HRESULT,
    pub ReleaseBuffer: unsafe extern "system" fn(this: This, frames: u32) -> HRESULT,
    pub GetNextPacketSize: unsafe extern "system" fn(this: This, frames: *mut u32) -> HRESULT,
}

#[repr(C)]
pub struct IAudioClockVtbl {
    pub base: IUnknownVtbl,
    pub GetFrequency: unsafe extern "system" fn(this: This, freq: *mut u64) -> HRESULT,
    pub GetPosition: unsafe extern "system" fn(this: This, pos: *mut u64, qpc_pos: *mut u64) -> HRESULT,
    pub GetCharacteristics: usize,
}

#[link(name = "ole32")]
unsafe extern "system" {
    pub fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> HRESULT;
    pub fn CoUninitialize();
    pub fn CoCreateInstance(clsid: *const GUID, outer: *mut c_void, ctx: u32, iid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    pub fn CoTaskMemFree(p: *mut c_void);
    pub fn PropVariantClear(value: *mut PROPVARIANT) -> HRESULT;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn CreateEventW(attributes: *const c_void, manual_reset: BOOL, initial: BOOL, name: *const u16) -> HANDLE;
    pub fn SetEvent(event: HANDLE) -> BOOL;
    pub fn CloseHandle(handle: HANDLE) -> BOOL;
    pub fn WaitForMultipleObjects(count: u32, handles: *const HANDLE, wait_all: BOOL, ms: u32) -> u32;
}
