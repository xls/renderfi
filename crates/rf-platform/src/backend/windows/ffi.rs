//! Win32 declarations, written by hand (no crates). Only what the backend
//! uses. Names, types and values follow the Windows SDK headers, so the
//! Microsoft documentation of each name applies as it is.
//!
//! The functions are in the system DLLs that every Windows 10 has. The
//! per-monitor DPI functions need Windows 10 version 1703.

#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms)]

use std::ffi::c_void;

// Handles are pointer sized integers here (the SDK uses pointers): they
// are only ever passed back to Windows, and integers can live in `Cell`s
// and cross threads without wrappers.
pub type HANDLE = isize;
pub type HWND = isize;
pub type HINSTANCE = isize;
pub type HCURSOR = isize;
pub type HDC = isize;
pub type HIMC = isize;
pub type HMONITOR = isize;
pub type HGLOBAL = isize;
pub type HKEY = isize;
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type BOOL = i32;
pub type HRESULT = i32;
pub type WNDPROC = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
pub struct WNDCLASSEXW {
    pub cbSize: u32,
    pub style: u32,
    pub lpfnWndProc: Option<WNDPROC>,
    pub cbClsExtra: i32,
    pub cbWndExtra: i32,
    pub hInstance: HINSTANCE,
    pub hIcon: isize,
    pub hCursor: HCURSOR,
    pub hbrBackground: isize,
    pub lpszMenuName: *const u16,
    pub lpszClassName: *const u16,
    pub hIconSm: isize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: u32,
    pub wParam: WPARAM,
    pub lParam: LPARAM,
    pub time: u32,
    pub pt: POINT,
}

/// Asks for raw input of one kind of device (`RegisterRawInputDevices`).
#[repr(C)]
pub struct RAWINPUTDEVICE {
    pub usUsagePage: u16,
    pub usUsage: u16,
    pub dwFlags: u32,
    pub hwndTarget: HWND,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RAWINPUTHEADER {
    pub dwType: u32,
    pub dwSize: u32,
    pub hDevice: HANDLE,
    pub wParam: WPARAM,
}

/// `RAWMOUSE`. The SDK has a union for the buttons; this is its form
/// with two 16-bit fields.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RAWMOUSE {
    pub usFlags: u16,
    /// The union starts on a 4-byte boundary.
    pub _align: u16,
    pub usButtonFlags: u16,
    pub usButtonData: u16,
    pub ulRawButtons: u32,
    pub lLastX: i32,
    pub lLastY: i32,
    pub ulExtraInformation: u32,
}

/// `RAWINPUT` in its mouse form (the SDK has a union with the keyboard
/// and other devices, none larger than the mouse part for one report of
/// ours: only the mouse is registered).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RAWINPUT {
    pub header: RAWINPUTHEADER,
    pub mouse: RAWMOUSE,
}
const _: () = assert!(size_of::<RAWMOUSE>() == 24 && size_of::<RAWINPUT>() == size_of::<RAWINPUTHEADER>() + 24);

#[repr(C)]
pub struct TRACKMOUSEEVENT {
    pub cbSize: u32,
    pub dwFlags: u32,
    pub hwndTrack: HWND,
    pub dwHoverTime: u32,
}

#[repr(C)]
#[derive(Default)]
pub struct MONITORINFOEXW {
    pub cbSize: u32,
    pub rcMonitor: RECT,
    pub rcWork: RECT,
    pub dwFlags: u32,
    pub szDevice: [u16; 32],
}

/// `DEVMODEW` in its display form (the SDK has unions for printers).
/// 220 bytes.
#[repr(C)]
pub struct DEVMODEW {
    pub dmDeviceName: [u16; 32],
    pub dmSpecVersion: u16,
    pub dmDriverVersion: u16,
    pub dmSize: u16,
    pub dmDriverExtra: u16,
    pub dmFields: u32,
    pub dmPosition: POINT,
    pub dmDisplayOrientation: u32,
    pub dmDisplayFixedOutput: u32,
    pub dmColor: i16,
    pub dmDuplex: i16,
    pub dmYResolution: i16,
    pub dmTTOption: i16,
    pub dmCollate: i16,
    pub dmFormName: [u16; 32],
    pub dmLogPixels: u16,
    pub dmBitsPerPel: u32,
    pub dmPelsWidth: u32,
    pub dmPelsHeight: u32,
    pub dmDisplayFlags: u32,
    pub dmDisplayFrequency: u32,
    pub dmICMMethod: u32,
    pub dmICMIntent: u32,
    pub dmMediaType: u32,
    pub dmDitherType: u32,
    pub dmReserved1: u32,
    pub dmReserved2: u32,
    pub dmPanningWidth: u32,
    pub dmPanningHeight: u32,
}
const _: () = assert!(size_of::<DEVMODEW>() == 220);

#[repr(C)]
pub struct BITMAPINFOHEADER {
    pub biSize: u32,
    pub biWidth: i32,
    pub biHeight: i32,
    pub biPlanes: u16,
    pub biBitCount: u16,
    pub biCompression: u32,
    pub biSizeImage: u32,
    pub biXPelsPerMeter: i32,
    pub biYPelsPerMeter: i32,
    pub biClrUsed: u32,
    pub biClrImportant: u32,
}
const _: () = assert!(size_of::<BITMAPINFOHEADER>() == 40);

/// `BITMAPINFO` for 32 bit pixels: the header and one (unused) color.
#[repr(C)]
pub struct BITMAPINFO {
    pub bmiHeader: BITMAPINFOHEADER,
    pub bmiColors: [u32; 1],
}

#[repr(C)]
pub struct COMPOSITIONFORM {
    pub dwStyle: u32,
    pub ptCurrentPos: POINT,
    pub rcArea: RECT,
}

#[repr(C)]
pub struct CANDIDATEFORM {
    pub dwIndex: u32,
    pub dwStyle: u32,
    pub ptCurrentPos: POINT,
    pub rcArea: RECT,
}

#[repr(C)]
pub struct HIGHCONTRASTW {
    pub cbSize: u32,
    pub dwFlags: u32,
    pub lpszDefaultScheme: *mut u16,
}

// ---- window classes, styles, creation ----
pub const CW_USEDEFAULT: i32 = 0x8000_0000_u32 as i32;
/// Parent of windows that only receive messages (never shown).
pub const HWND_MESSAGE: HWND = -3;
pub const WS_OVERLAPPED: u32 = 0;
pub const WS_CAPTION: u32 = 0x00C0_0000;
pub const WS_SYSMENU: u32 = 0x0008_0000;
pub const WS_THICKFRAME: u32 = 0x0004_0000;
pub const WS_MINIMIZEBOX: u32 = 0x0002_0000;
pub const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
pub const WS_CLIPCHILDREN: u32 = 0x0200_0000;
pub const WS_POPUP: u32 = 0x8000_0000;
pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
/// The window has no surface of its own that the desktop shows: only what
/// DirectComposition puts on it (a swapchain with alpha). GDI drawing into
/// such a window is not shown.
pub const WS_EX_NOREDIRECTIONBITMAP: u32 = 0x0020_0000;
/// The window never becomes the active window (menus, tooltips).
pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
pub const GWLP_USERDATA: i32 = -21;
pub const SW_SHOW: i32 = 5;
pub const SW_SHOWNOACTIVATE: i32 = 4;
pub const SWP_NOMOVE: u32 = 0x0002;
pub const SWP_NOZORDER: u32 = 0x0004;
pub const SWP_NOACTIVATE: u32 = 0x0010;
pub const SWP_NOSIZE: u32 = 0x0001;
pub const SWP_FRAMECHANGED: u32 = 0x0020;
pub const SW_HIDE: i32 = 0;
pub const SW_MAXIMIZE: i32 = 3;
pub const SW_RESTORE: i32 = 9;
/// `MONITORINFOEXW::dwFlags`: the main monitor.
pub const MONITORINFOF_PRIMARY: u32 = 1;
/// `GetDpiForMonitor`: the DPI the user set (with the scale).
pub const MDT_EFFECTIVE_DPI: u32 = 0;
pub const WM_QUERYENDSESSION: u32 = 0x0011;
pub const WM_ENDSESSION: u32 = 0x0016;
pub const WM_POWERBROADCAST: u32 = 0x0218;
/// `WM_POWERBROADCAST`: the system goes to sleep.
pub const PBT_APMSUSPEND: WPARAM = 0x0004;
/// `WM_POWERBROADCAST`: the system woke up (by itself or by the user).
pub const PBT_APMRESUMEAUTOMATIC: WPARAM = 0x0012;
pub const PBT_APMRESUMESUSPEND: WPARAM = 0x0007;
pub const GWL_STYLE: i32 = -16;
pub const WM_GETMINMAXINFO: u32 = 0x0024;

/// `lparam` of `WM_GETMINMAXINFO`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct MINMAXINFO {
    pub ptReserved: POINT,
    pub ptMaxSize: POINT,
    pub ptMaxPosition: POINT,
    pub ptMinTrackSize: POINT,
    pub ptMaxTrackSize: POINT,
}
pub const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;

// ---- messages ----
pub const WM_DESTROY: u32 = 0x0002;
pub const WM_MOVE: u32 = 0x0003;
pub const WM_SIZE: u32 = 0x0005;
pub const WM_SETFOCUS: u32 = 0x0007;
pub const WM_KILLFOCUS: u32 = 0x0008;
pub const WM_PAINT: u32 = 0x000F;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_SYSCOLORCHANGE: u32 = 0x0015;
pub const WM_SETTINGCHANGE: u32 = 0x001A;
pub const WM_ACTIVATEAPP: u32 = 0x001C;
pub const WM_SETCURSOR: u32 = 0x0020;
pub const WM_MOUSEACTIVATE: u32 = 0x0021;
pub const WM_DISPLAYCHANGE: u32 = 0x007E;
pub const WM_NCDESTROY: u32 = 0x0082;
pub const WM_NCLBUTTONDOWN: u32 = 0x00A1;
pub const WM_NCRBUTTONDOWN: u32 = 0x00A4;
pub const WM_INPUT: u32 = 0x00FF;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_KEYUP: u32 = 0x0101;
pub const WM_CHAR: u32 = 0x0102;
pub const WM_SYSKEYDOWN: u32 = 0x0104;
pub const WM_SYSKEYUP: u32 = 0x0105;
pub const WM_SYSCHAR: u32 = 0x0106;
pub const WM_UNICHAR: u32 = 0x0109;
pub const WM_IME_STARTCOMPOSITION: u32 = 0x010D;
pub const WM_IME_ENDCOMPOSITION: u32 = 0x010E;
pub const WM_IME_COMPOSITION: u32 = 0x010F;
pub const WM_SYSCOMMAND: u32 = 0x0112;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_MBUTTONDOWN: u32 = 0x0207;
pub const WM_MBUTTONUP: u32 = 0x0208;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
pub const WM_XBUTTONDOWN: u32 = 0x020B;
pub const WM_XBUTTONUP: u32 = 0x020C;
pub const WM_MOUSEHWHEEL: u32 = 0x020E;
pub const WM_ENTERMENULOOP: u32 = 0x0211;
pub const WM_EXITMENULOOP: u32 = 0x0212;
pub const WM_CAPTURECHANGED: u32 = 0x0215;
pub const WM_ENTERSIZEMOVE: u32 = 0x0231;
pub const WM_EXITSIZEMOVE: u32 = 0x0232;
pub const WM_IME_SETCONTEXT: u32 = 0x0281;
pub const WM_MOUSELEAVE: u32 = 0x02A3;
pub const WM_DPICHANGED: u32 = 0x02E0;
pub const WM_THEMECHANGED: u32 = 0x031A;
pub const WM_DWMCOLORIZATIONCOLORCHANGED: u32 = 0x0320;
/// First message number that an app may use for itself.
pub const WM_APP: u32 = 0x8000;

/// `WM_UNICHAR` asks with this value whether we take `WM_UNICHAR`.
pub const UNICODE_NOCHAR: WPARAM = 0xFFFF;
pub const SIZE_MINIMIZED: WPARAM = 1;
pub const MA_NOACTIVATE: LRESULT = 3;
/// `WM_SETCURSOR`: the pointer is over the client area.
pub const HTCLIENT: u32 = 1;
/// `WM_SYSCOMMAND`: a key opens the window menu (Alt alone, Alt+Space).
pub const SC_KEYMENU: WPARAM = 0xF100;
/// `WM_MOUSEWHEEL`: the delta of one wheel notch.
pub const WHEEL_DELTA: f32 = 120.0;
pub const XBUTTON1: u32 = 1;

// ---- raw input (the pointer lock) ----
/// `GetRawInputData`: the whole packet, not only its header.
pub const RID_INPUT: u32 = 0x1000_0003;
/// `RAWINPUTHEADER::dwType` of a mouse.
pub const RIM_TYPEMOUSE: u32 = 0;
/// `RAWINPUTDEVICE::dwFlags`: stop the raw input of this kind of device.
pub const RIDEV_REMOVE: u32 = 1;
/// HID usage page 1 (generic desktop), usage 2 (mouse).
pub const HID_USAGE_PAGE_GENERIC: u16 = 1;
pub const HID_USAGE_GENERIC_MOUSE: u16 = 2;
/// `GetSystemMetrics`: the size of the primary monitor and of the whole
/// desktop, in device pixels.
pub const SM_CXSCREEN: i32 = 0;
pub const SM_CYSCREEN: i32 = 1;
pub const SM_CXVIRTUALSCREEN: i32 = 78;
pub const SM_CYVIRTUALSCREEN: i32 = 79;
/// Non-zero when a mouse is there.
pub const SM_MOUSEPRESENT: i32 = 19;
/// The touch and pen digitizers: `NID_*` bits.
pub const SM_DIGITIZER: i32 = 94;
pub const NID_INTEGRATED_TOUCH: i32 = 0x01;
pub const NID_EXTERNAL_TOUCH: i32 = 0x02;
pub const NID_READY: i32 = 0x80;

// ---- the message loop ----
pub const PM_NOREMOVE: u32 = 0;
pub const PM_REMOVE: u32 = 1;
pub const QS_ALLINPUT: u32 = 0x04FF;
/// Also return for input that an earlier `PeekMessage` saw but left.
pub const MWMO_INPUTAVAILABLE: u32 = 0x0004;
pub const INFINITE: u32 = 0xFFFF_FFFF;
pub const WAIT_FAILED: u32 = 0xFFFF_FFFF;
/// A timer that fires within about a millisecond (Windows 10 1803).
pub const CREATE_WAITABLE_TIMER_HIGH_RESOLUTION: u32 = 0x0002;
pub const TIMER_ALL_ACCESS: u32 = 0x001F_0003;

// ---- keyboard and mouse ----
/// `MapVirtualKeyW`: virtual key to the unshifted character.
pub const MAPVK_VK_TO_CHAR: u32 = 2;
pub const TME_LEAVE: u32 = 0x0002;
pub const MK_LBUTTON: WPARAM = 0x0001;
pub const MK_RBUTTON: WPARAM = 0x0002;
pub const MK_MBUTTON: WPARAM = 0x0010;
pub const MK_XBUTTON1: WPARAM = 0x0020;
pub const MK_XBUTTON2: WPARAM = 0x0040;

// ---- cursors (`LoadCursorW` with a null module) ----
pub const IDC_ARROW: usize = 32512;
pub const IDC_IBEAM: usize = 32513;
pub const IDC_CROSS: usize = 32515;
pub const IDC_SIZENWSE: usize = 32642;
pub const IDC_SIZENESW: usize = 32643;
pub const IDC_SIZEWE: usize = 32644;
pub const IDC_SIZENS: usize = 32645;
pub const IDC_SIZEALL: usize = 32646;
pub const IDC_NO: usize = 32648;
pub const IDC_HAND: usize = 32649;

// ---- DPI, monitors ----
/// Per-monitor DPI awareness, version 2 (a handle value, not a number).
pub const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: isize = -4;
/// The DPI at scale 1.
pub const USER_DEFAULT_SCREEN_DPI: u32 = 96;
pub const MONITOR_DEFAULTTONEAREST: u32 = 2;
pub const ENUM_CURRENT_SETTINGS: u32 = 0xFFFF_FFFF;
pub const DMDO_90: u32 = 1;
pub const DMDO_180: u32 = 2;
pub const DMDO_270: u32 = 3;

// ---- system settings ----
pub const SPI_GETHIGHCONTRAST: u32 = 0x0042;
pub const SPI_GETFONTSMOOTHING: u32 = 0x004A;
pub const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
pub const SPI_GETFONTSMOOTHINGTYPE: u32 = 0x200A;
pub const SPI_GETFONTSMOOTHINGORIENTATION: u32 = 0x2012;
pub const FE_FONTSMOOTHINGCLEARTYPE: u32 = 2;
pub const FE_FONTSMOOTHINGORIENTATIONBGR: u32 = 0;
pub const FE_FONTSMOOTHINGORIENTATIONRGB: u32 = 1;
pub const HCF_HIGHCONTRASTON: u32 = 1;
pub const HKEY_CURRENT_USER: HKEY = 0x8000_0001_u32 as i32 as isize;
/// `RegGetValueW`: only accept a 32 bit number.
pub const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
/// Dark title bar. Windows 10 before version 2004 used the number 19.
pub const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
pub const DWMWA_USE_IMMERSIVE_DARK_MODE_OLD: u32 = 19;
/// The material the desktop draws behind the window (Windows 11 version
/// 22H2 and later; older versions give an error for it).
pub const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
/// Values of `DWMWA_SYSTEMBACKDROP_TYPE`: none, Mica, Acrylic.
pub const DWMSBT_NONE: i32 = 1;
pub const DWMSBT_MAINWINDOW: i32 = 2;
pub const DWMSBT_TRANSIENTWINDOW: i32 = 3;

/// How far the window frame reaches into the client area
/// (`DwmExtendFrameIntoClientArea`). -1 everywhere: all of it.
#[repr(C)]
pub struct MARGINS {
    pub left: i32,
    pub right: i32,
    pub top: i32,
    pub bottom: i32,
}

// ---- GDI ----
pub const BI_RGB: u32 = 0;
pub const DIB_RGB_COLORS: u32 = 0;

// ---- IME (IMM32) ----
/// `WM_IME_SETCONTEXT`: the system may show its own composition window.
pub const ISC_SHOWUICOMPOSITIONWINDOW: LPARAM = 0x8000_0000_u32 as i32 as LPARAM;
/// `ImmAssociateContextEx`: give the window its default input context back.
pub const IACE_DEFAULT: u32 = 0x0010;
pub const GCS_COMPSTR: u32 = 0x0008;
pub const GCS_COMPATTR: u32 = 0x0010;
pub const GCS_CURSORPOS: u32 = 0x0080;
pub const GCS_RESULTSTR: u32 = 0x0800;
/// `GCS_COMPATTR` values of the clause the user is converting now.
pub const ATTR_TARGET_CONVERTED: u8 = 1;
pub const ATTR_TARGET_NOTCONVERTED: u8 = 3;
pub const CFS_POINT: u32 = 0x0002;
pub const CFS_EXCLUDE: u32 = 0x0080;
pub const NI_COMPOSITIONSTR: u32 = 0x0015;
pub const CPS_CANCEL: u32 = 0x0004;

// ---- clipboard, global memory ----
pub const CF_UNICODETEXT: u32 = 13;
pub const CF_HDROP: u32 = 15;
pub const GMEM_MOVEABLE: u32 = 0x0002;

// ---- COM and OLE drag and drop ----
pub const S_OK: HRESULT = 0;
pub const E_NOTIMPL: HRESULT = 0x8000_4001_u32 as i32;
pub const E_NOINTERFACE: HRESULT = 0x8000_4002_u32 as i32;
pub const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;
/// `IDataObject`: we do not have data in the asked format.
pub const DV_E_FORMATETC: HRESULT = 0x8004_0064_u32 as i32;
/// `IDataObject::DAdvise`: we do not tell about changes.
pub const OLE_E_ADVISENOTSUPPORTED: HRESULT = 0x8004_0003_u32 as i32;
/// `OleInitialize`: the thread already uses COM in the multi-threaded way.
pub const RPC_E_CHANGED_MODE: HRESULT = 0x8001_0106_u32 as i32;
/// `IDropSource::QueryContinueDrag`: drop now / stop the drag.
pub const DRAGDROP_S_DROP: HRESULT = 0x0004_0100;
pub const DRAGDROP_S_CANCEL: HRESULT = 0x0004_0101;
/// `IDropSource::GiveFeedback`: Windows shows its own drag cursors.
pub const DRAGDROP_S_USEDEFAULTCURSORS: HRESULT = 0x0004_0102;
pub const DROPEFFECT_NONE: u32 = 0;
pub const DROPEFFECT_COPY: u32 = 1;
pub const DROPEFFECT_MOVE: u32 = 2;
pub const DROPEFFECT_LINK: u32 = 4;
pub const DVASPECT_CONTENT: u32 = 1;
pub const TYMED_HGLOBAL: u32 = 1;
pub const DATADIR_GET: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

/// The interface ids of OLE all look like {000001xx-0000-0000-C000-000000000046}.
const fn ole_iid(data1: u32) -> GUID {
    GUID { data1, data2: 0, data3: 0, data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46] }
}
pub const IID_IUNKNOWN: GUID = ole_iid(0x000);
pub const IID_IDATAOBJECT: GUID = ole_iid(0x10E);
pub const IID_IDROPSOURCE: GUID = ole_iid(0x121);
pub const IID_IDROPTARGET: GUID = ole_iid(0x122);

/// A clipboard format and how its data is stored.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FORMATETC {
    pub cfFormat: u16,
    pub ptd: *mut c_void,
    pub dwAspect: u32,
    pub lindex: i32,
    pub tymed: u32,
}

/// Data from an `IDataObject`. For `TYMED_HGLOBAL`, `data` is an `HGLOBAL`.
#[repr(C)]
pub struct STGMEDIUM {
    pub tymed: u32,
    pub data: isize,
    pub pUnkForRelease: *mut c_void,
}

// COM vtables. `this` is the object: a pointer to a struct whose first
// field points to the vtable. The order of the entries is the order in
// the SDK headers and must not change.

/// The first three entries of every COM vtable.
#[repr(C)]
pub struct IUnknownVtbl {
    pub QueryInterface: unsafe extern "system" fn(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT,
    pub AddRef: unsafe extern "system" fn(this: *mut c_void) -> u32,
    pub Release: unsafe extern "system" fn(this: *mut c_void) -> u32,
}

/// A window that takes drops. We provide it.
#[repr(C)]
pub struct IDropTargetVtbl {
    pub base: IUnknownVtbl,
    pub DragEnter: unsafe extern "system" fn(this: *mut c_void, data: *mut c_void, keys: u32, pt: POINT, effect: *mut u32) -> HRESULT,
    pub DragOver: unsafe extern "system" fn(this: *mut c_void, keys: u32, pt: POINT, effect: *mut u32) -> HRESULT,
    pub DragLeave: unsafe extern "system" fn(this: *mut c_void) -> HRESULT,
    pub Drop: unsafe extern "system" fn(this: *mut c_void, data: *mut c_void, keys: u32, pt: POINT, effect: *mut u32) -> HRESULT,
}

/// The source of a drag: decides when the drag ends. We provide it.
#[repr(C)]
pub struct IDropSourceVtbl {
    pub base: IUnknownVtbl,
    pub QueryContinueDrag: unsafe extern "system" fn(this: *mut c_void, escape_pressed: BOOL, keys: u32) -> HRESULT,
    pub GiveFeedback: unsafe extern "system" fn(this: *mut c_void, effect: u32) -> HRESULT,
}

/// Dragged data. We call the one of another app (a drop on us) and
/// provide one (a drag out of us).
#[repr(C)]
pub struct IDataObjectVtbl {
    pub base: IUnknownVtbl,
    pub GetData: unsafe extern "system" fn(this: *mut c_void, format: *const FORMATETC, medium: *mut STGMEDIUM) -> HRESULT,
    pub GetDataHere: unsafe extern "system" fn(this: *mut c_void, format: *const FORMATETC, medium: *mut STGMEDIUM) -> HRESULT,
    pub QueryGetData: unsafe extern "system" fn(this: *mut c_void, format: *const FORMATETC) -> HRESULT,
    pub GetCanonicalFormatEtc: unsafe extern "system" fn(this: *mut c_void, format: *const FORMATETC, out: *mut FORMATETC) -> HRESULT,
    pub SetData: unsafe extern "system" fn(this: *mut c_void, format: *const FORMATETC, medium: *const STGMEDIUM, release: BOOL) -> HRESULT,
    pub EnumFormatEtc: unsafe extern "system" fn(this: *mut c_void, direction: u32, out: *mut *mut c_void) -> HRESULT,
    pub DAdvise: unsafe extern "system" fn(this: *mut c_void, format: *const FORMATETC, flags: u32, sink: *mut c_void, connection: *mut u32) -> HRESULT,
    pub DUnadvise: unsafe extern "system" fn(this: *mut c_void, connection: u32) -> HRESULT,
    pub EnumDAdvise: unsafe extern "system" fn(this: *mut c_void, out: *mut *mut c_void) -> HRESULT,
}

/// The list of formats of an `IDataObject`. We only call it.
#[repr(C)]
pub struct IEnumFORMATETCVtbl {
    pub base: IUnknownVtbl,
    /// Returns `S_OK` while it gave `count` formats, 1 (`S_FALSE`) at the end.
    pub Next: unsafe extern "system" fn(this: *mut c_void, count: u32, out: *mut FORMATETC, fetched: *mut u32) -> HRESULT,
    pub Skip: usize,
    pub Reset: usize,
    pub Clone: usize,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn GetModuleHandleW(name: *const u16) -> HINSTANCE;
    pub fn GetLastError() -> u32;
    pub fn GlobalAlloc(flags: u32, bytes: usize) -> HGLOBAL;
    pub fn GlobalFree(mem: HGLOBAL) -> HGLOBAL;
    pub fn GlobalLock(mem: HGLOBAL) -> *mut c_void;
    pub fn GlobalUnlock(mem: HGLOBAL) -> BOOL;
    pub fn GlobalSize(mem: HGLOBAL) -> usize;
    pub fn CloseHandle(handle: HANDLE) -> BOOL;
    pub fn CreateWaitableTimerExW(attributes: *const c_void, name: *const u16, flags: u32, access: u32) -> HANDLE;
    /// `due`: a negative number is a time from now in 100 ns units.
    pub fn SetWaitableTimer(timer: HANDLE, due: *const i64, period: i32, routine: *const c_void, arg: *const c_void, resume: BOOL) -> BOOL;
    // Fibers: two stacks on one thread, see `fiber.rs`.
    pub fn ConvertThreadToFiber(param: *mut c_void) -> *mut c_void;
    pub fn CreateFiber(stack_size: usize, start: unsafe extern "system" fn(*mut c_void), param: *mut c_void) -> *mut c_void;
    pub fn SwitchToFiber(fiber: *mut c_void);
    pub fn DeleteFiber(fiber: *mut c_void);
}

#[link(name = "user32")]
unsafe extern "system" {
    pub fn RegisterClassExW(class: *const WNDCLASSEXW) -> u16;
    pub fn CreateWindowExW(
        ex_style: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: HWND,
        menu: isize,
        instance: HINSTANCE,
        param: *mut c_void,
    ) -> HWND;
    pub fn DestroyWindow(hwnd: HWND) -> BOOL;
    pub fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    pub fn ShowWindow(hwnd: HWND, cmd: i32) -> BOOL;
    pub fn IsZoomed(hwnd: HWND) -> BOOL;
    pub fn EnumDisplayMonitors(dc: HDC, clip: *const RECT, callback: unsafe extern "system" fn(HMONITOR, HDC, *mut RECT, LPARAM) -> BOOL, data: LPARAM) -> BOOL;
    /// Log off and shut down wait and show `reason` while it is set.
    pub fn ShutdownBlockReasonCreate(hwnd: HWND, reason: *const u16) -> BOOL;
    pub fn ShutdownBlockReasonDestroy(hwnd: HWND) -> BOOL;
    pub fn SetForegroundWindow(hwnd: HWND) -> BOOL;
    pub fn SetWindowLongPtrW(hwnd: HWND, index: i32, value: isize) -> isize;
    pub fn GetWindowLongPtrW(hwnd: HWND, index: i32) -> isize;
    pub fn SetWindowTextW(hwnd: HWND, text: *const u16) -> BOOL;
    pub fn SetWindowPos(hwnd: HWND, after: HWND, x: i32, y: i32, width: i32, height: i32, flags: u32) -> BOOL;
    pub fn GetClientRect(hwnd: HWND, rect: *mut RECT) -> BOOL;
    pub fn GetWindowRect(hwnd: HWND, rect: *mut RECT) -> BOOL;
    pub fn ClientToScreen(hwnd: HWND, point: *mut POINT) -> BOOL;
    pub fn ScreenToClient(hwnd: HWND, point: *mut POINT) -> BOOL;
    pub fn AdjustWindowRectExForDpi(rect: *mut RECT, style: u32, menu: BOOL, ex_style: u32, dpi: u32) -> BOOL;
    pub fn ValidateRect(hwnd: HWND, rect: *const RECT) -> BOOL;
    pub fn GetDC(hwnd: HWND) -> HDC;
    pub fn ReleaseDC(hwnd: HWND, dc: HDC) -> i32;

    pub fn PeekMessageW(msg: *mut MSG, hwnd: HWND, min: u32, max: u32, remove: u32) -> BOOL;
    pub fn TranslateMessage(msg: *const MSG) -> BOOL;
    pub fn DispatchMessageW(msg: *const MSG) -> LRESULT;
    pub fn PostMessageW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> BOOL;
    pub fn MsgWaitForMultipleObjectsEx(count: u32, handles: *const HANDLE, milliseconds: u32, wake_mask: u32, flags: u32) -> u32;
    pub fn GetMessageTime() -> i32;
    pub fn SetTimer(hwnd: HWND, id: usize, milliseconds: u32, callback: *const c_void) -> usize;
    pub fn KillTimer(hwnd: HWND, id: usize) -> BOOL;

    pub fn LoadCursorW(instance: HINSTANCE, name: *const u16) -> HCURSOR;
    pub fn SetCursor(cursor: HCURSOR) -> HCURSOR;
    pub fn SetCapture(hwnd: HWND) -> HWND;
    pub fn ReleaseCapture() -> BOOL;
    pub fn GetCapture() -> HWND;
    /// The extra word of the last message: tells mouse messages that
    /// Windows made from a touch or a pen (`MI_WP_SIGNATURE`).
    pub fn GetMessageExtraInfo() -> LPARAM;
    pub fn TrackMouseEvent(event: *mut TRACKMOUSEEVENT) -> BOOL;
    /// The device of a pointer message's pointer (`PT_TOUCH`, `PT_PEN`, ...).
    /// Windows 8 and later.
    pub fn GetPointerType(pointer_id: u32, pointer_type: *mut u32) -> BOOL;
    pub fn GetKeyState(vk: i32) -> i16;
    pub fn GetFocus() -> HWND;
    pub fn GetCursorPos(point: *mut POINT) -> BOOL;
    pub fn SetCursorPos(x: i32, y: i32) -> BOOL;
    pub fn ClipCursor(rect: *const RECT) -> BOOL;
    pub fn GetSystemMetrics(index: i32) -> i32;
    pub fn RegisterRawInputDevices(devices: *const RAWINPUTDEVICE, count: u32, size: u32) -> BOOL;
    pub fn GetRawInputData(input: LPARAM, command: u32, data: *mut c_void, size: *mut u32, header_size: u32) -> u32;
    pub fn MapVirtualKeyW(code: u32, map_type: u32) -> u32;

    pub fn SetProcessDpiAwarenessContext(context: isize) -> BOOL;
    pub fn GetDpiForWindow(hwnd: HWND) -> u32;
    pub fn MonitorFromWindow(hwnd: HWND, flags: u32) -> HMONITOR;
    pub fn MonitorFromPoint(point: POINT, flags: u32) -> HMONITOR;
    pub fn GetMonitorInfoW(monitor: HMONITOR, info: *mut MONITORINFOEXW) -> BOOL;
    pub fn EnumDisplaySettingsW(device: *const u16, mode: u32, out: *mut DEVMODEW) -> BOOL;
    pub fn SystemParametersInfoW(action: u32, param: u32, data: *mut c_void, update: u32) -> BOOL;

    pub fn OpenClipboard(owner: HWND) -> BOOL;
    pub fn CloseClipboard() -> BOOL;
    pub fn EmptyClipboard() -> BOOL;
    pub fn GetClipboardData(format: u32) -> HANDLE;
    pub fn SetClipboardData(format: u32, mem: HANDLE) -> HANDLE;
    pub fn EnumClipboardFormats(format: u32) -> u32;
    pub fn RegisterClipboardFormatW(name: *const u16) -> u32;
    pub fn GetClipboardFormatNameW(format: u32, name: *mut u16, max: i32) -> i32;
}

#[link(name = "shcore")]
unsafe extern "system" {
    pub fn GetDpiForMonitor(monitor: HMONITOR, kind: u32, x: *mut u32, y: *mut u32) -> HRESULT;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    pub fn SetDIBitsToDevice(
        dc: HDC,
        x_dest: i32,
        y_dest: i32,
        width: u32,
        height: u32,
        x_src: i32,
        y_src: i32,
        start_scan: u32,
        lines: u32,
        bits: *const c_void,
        info: *const BITMAPINFO,
        color_use: u32,
    ) -> i32;
}

#[link(name = "imm32")]
unsafe extern "system" {
    pub fn ImmGetContext(hwnd: HWND) -> HIMC;
    pub fn ImmReleaseContext(hwnd: HWND, himc: HIMC) -> BOOL;
    pub fn ImmAssociateContextEx(hwnd: HWND, himc: HIMC, flags: u32) -> BOOL;
    /// Returns the length in bytes (also for the `W` form), or the value
    /// itself for `GCS_CURSORPOS`. Negative: an error.
    pub fn ImmGetCompositionStringW(himc: HIMC, index: u32, buf: *mut c_void, len: u32) -> i32;
    pub fn ImmSetCompositionWindow(himc: HIMC, form: *const COMPOSITIONFORM) -> BOOL;
    pub fn ImmSetCandidateWindow(himc: HIMC, form: *const CANDIDATEFORM) -> BOOL;
    pub fn ImmNotifyIME(himc: HIMC, action: u32, index: u32, value: u32) -> BOOL;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    pub fn DwmSetWindowAttribute(hwnd: HWND, attribute: u32, value: *const c_void, size: u32) -> HRESULT;
    pub fn DwmExtendFrameIntoClientArea(hwnd: HWND, margins: *const MARGINS) -> HRESULT;
    /// `color` is 0xAARRGGBB.
    pub fn DwmGetColorizationColor(color: *mut u32, opaque: *mut BOOL) -> HRESULT;
    /// A null window: the compositor's own timing.
    pub fn DwmGetCompositionTimingInfo(hwnd: HWND, info: *mut DWM_TIMING_INFO) -> HRESULT;
}

/// `DWM_TIMING_INFO` (the header packs it to 1 byte; 292 bytes). Only
/// the first fields are named: the display's refresh.
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct DWM_TIMING_INFO {
    pub cbSize: u32,
    /// The monitor's refresh rate as a fraction.
    pub rateRefresh: [u32; 2],
    /// The time between two frames, in performance counter ticks.
    pub qpcRefreshPeriod: u64,
    pub rateCompose: [u32; 2],
    /// The performance counter at the last vertical blank.
    pub qpcVBlank: u64,
    /// The count of the display's frames.
    pub cRefresh: u64,
    pub rest: [u8; 248],
}

impl Default for DWM_TIMING_INFO {
    fn default() -> Self {
        DWM_TIMING_INFO { cbSize: 0, rateRefresh: [0; 2], qpcRefreshPeriod: 0, rateCompose: [0; 2], qpcVBlank: 0, cRefresh: 0, rest: [0; 248] }
    }
}

const _: () = assert!(size_of::<DWM_TIMING_INFO>() == 292);

/// The first handle of `MsgWaitForMultipleObjectsEx` was signaled; the
/// handle at index `i` gives `WAIT_OBJECT_0 + i`.
pub const WAIT_OBJECT_0: u32 = 0;

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn QueryPerformanceCounter(count: *mut i64) -> BOOL;
    pub fn QueryPerformanceFrequency(per_second: *mut i64) -> BOOL;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    pub fn RegGetValueW(key: HKEY, subkey: *const u16, value: *const u16, flags: u32, kind: *mut u32, data: *mut c_void, size: *mut u32) -> i32;
}

#[link(name = "ole32")]
unsafe extern "system" {
    pub fn OleInitialize(reserved: *mut c_void) -> HRESULT;
    pub fn RegisterDragDrop(hwnd: HWND, target: *mut c_void) -> HRESULT;
    pub fn RevokeDragDrop(hwnd: HWND) -> HRESULT;
    /// Runs until the user drops or cancels. `effect`: what the target did.
    pub fn DoDragDrop(data: *mut c_void, source: *mut c_void, ok_effects: u32, effect: *mut u32) -> HRESULT;
    pub fn ReleaseStgMedium(medium: *mut STGMEDIUM);
    pub fn CoTaskMemFree(mem: *mut c_void);
}

#[link(name = "shell32")]
unsafe extern "system" {
    /// A ready-made format list for our own `IDataObject`.
    pub fn SHCreateStdEnumFmtEtc(count: u32, formats: *const FORMATETC, out: *mut *mut c_void) -> HRESULT;
}

/// The low 16 bits of a message parameter.
pub fn loword(v: usize) -> u32 {
    (v & 0xFFFF) as u32
}

/// Bits 16 to 31 of a message parameter.
pub fn hiword(v: usize) -> u32 {
    ((v >> 16) & 0xFFFF) as u32
}

/// The x of a mouse message's `lParam`: signed, a captured pointer can be
/// left of the window.
pub fn x_lparam(l: LPARAM) -> i32 {
    (l & 0xFFFF) as u16 as i16 as i32
}

pub fn y_lparam(l: LPARAM) -> i32 {
    ((l >> 16) & 0xFFFF) as u16 as i16 as i32
}
