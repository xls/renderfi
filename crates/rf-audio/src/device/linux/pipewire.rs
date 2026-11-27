//! PipeWire host: libpipewire-0.3, opened at run time (or linked with the
//! `pipewire-linked` feature), no crates.
//!
//! - **Streams** are `pw_stream`s with `RT_PROCESS`: the callback runs on
//!   PipeWire's own data thread, which PipeWire already runs at real-time
//!   priority (through rtkit or its own limits). We ask for interleaved
//!   f32 at our rate; PipeWire converts rate, format and channels for the
//!   device, and moves a stream with no target when the default changes.
//! - **Devices** come from a monitor: a thread loop that listens to the
//!   registry (nodes with `media.class` `Audio/Sink` and `Audio/Source`)
//!   and to the "default" metadata (`default.audio.sink` and
//!   `default.audio.source`). Changes become [`DeviceEvent`]s.
//!
//! The C structs, flags and the format POD are written by hand from the
//! PipeWire 1.x headers (checked against them: see `docs/audio.md`).
//! Several PipeWire calls are inline functions in the headers that call
//! through method tables (`pw_core_get_registry`, `pw_registry_bind`, ...);
//! [`method`] does the same.

use super::super::*;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr;
use std::sync::Weak;

rf_syslib::syslib! {
    struct Pw {
        dynamic: ["libpipewire-0.3.so.0", "libpipewire-0.3.so"],
        linked_if: feature = "pipewire-linked",
        link: "pipewire-0.3",
        fn pw_init(argc: *mut c_int, argv: *mut *mut *mut c_char);
        fn pw_thread_loop_new(name: *const c_char, props: *const c_void) -> *mut c_void;
        fn pw_thread_loop_destroy(l: *mut c_void);
        fn pw_thread_loop_start(l: *mut c_void) -> c_int;
        fn pw_thread_loop_stop(l: *mut c_void);
        fn pw_thread_loop_lock(l: *mut c_void);
        fn pw_thread_loop_unlock(l: *mut c_void);
        fn pw_thread_loop_wait(l: *mut c_void);
        fn pw_thread_loop_timed_wait(l: *mut c_void, secs: c_int) -> c_int;
        fn pw_thread_loop_signal(l: *mut c_void, wait_for_accept: bool);
        fn pw_thread_loop_get_loop(l: *mut c_void) -> *mut c_void;
        fn pw_context_new(main_loop: *mut c_void, props: *mut c_void, user_data_size: usize) -> *mut c_void;
        fn pw_context_destroy(c: *mut c_void);
        fn pw_context_connect(c: *mut c_void, props: *mut c_void, user_data_size: usize) -> *mut c_void;
        fn pw_core_disconnect(core: *mut c_void) -> c_int;
        fn pw_proxy_destroy(proxy: *mut c_void);
        fn pw_properties_new(key: *const c_char, ...) -> *mut c_void;
        fn pw_properties_set(p: *mut c_void, key: *const c_char, value: *const c_char) -> c_int;
        fn pw_stream_new_simple(l: *mut c_void, name: *const c_char, props: *mut c_void, events: *const StreamEvents, data: *mut c_void) -> *mut c_void;
        fn pw_stream_connect(s: *mut c_void, direction: u32, target: u32, flags: u32, params: *mut *const u8, n: u32) -> c_int;
        fn pw_stream_disconnect(s: *mut c_void) -> c_int;
        fn pw_stream_destroy(s: *mut c_void);
        fn pw_stream_dequeue_buffer(s: *mut c_void) -> *mut PwBuffer;
        fn pw_stream_queue_buffer(s: *mut c_void, b: *mut PwBuffer) -> c_int;
    }
}

// ---- C layouts (PipeWire 1.x, 64-bit; sizes checked in tests) ----

const PW_DIRECTION_INPUT: u32 = 0;
const PW_DIRECTION_OUTPUT: u32 = 1;
const PW_ID_ANY: u32 = u32::MAX;
const FLAG_AUTOCONNECT: u32 = 1;
const FLAG_MAP_BUFFERS: u32 = 4;
const FLAG_RT_PROCESS: u32 = 16;
const STATE_ERROR: c_int = -1;
const STATE_UNCONNECTED: c_int = 0;
const STATE_STREAMING: c_int = 3;
const VERSION_STREAM_EVENTS: u32 = 2;
const VERSION_REGISTRY: u32 = 3;
const VERSION_METADATA: u32 = 3;

type Cb = Option<unsafe extern "C" fn()>;

#[repr(C)]
pub struct StreamEvents {
    version: u32,
    destroy: Cb,
    state_changed: Option<unsafe extern "C" fn(data: *mut c_void, old: c_int, state: c_int, error: *const c_char)>,
    control_info: Cb,
    io_changed: Cb,
    param_changed: Cb,
    add_buffer: Cb,
    remove_buffer: Cb,
    process: Option<unsafe extern "C" fn(data: *mut c_void)>,
    drained: Cb,
    command: Cb,
    trigger_done: Cb,
}

#[repr(C)]
pub struct PwBuffer {
    buffer: *mut SpaBuffer,
    user_data: *mut c_void,
    size: u64,
    requested: u64,
    time: u64,
}

#[repr(C)]
struct SpaBuffer {
    n_metas: u32,
    n_datas: u32,
    metas: *mut c_void,
    datas: *mut SpaData,
}

#[repr(C)]
struct SpaData {
    kind: u32,
    flags: u32,
    fd: i64,
    mapoffset: u32,
    maxsize: u32,
    data: *mut c_void,
    chunk: *mut SpaChunk,
}

#[repr(C)]
struct SpaChunk {
    offset: u32,
    size: u32,
    stride: i32,
    flags: i32,
}

/// `struct spa_hook`: 48 bytes the library links into its lists. Must not
/// move while registered.
#[repr(C)]
struct Hook([u64; 6]);

#[repr(C)]
struct SpaDictItem {
    key: *const c_char,
    value: *const c_char,
}

#[repr(C)]
struct SpaDict {
    flags: u32,
    n_items: u32,
    items: *const SpaDictItem,
}

#[repr(C)]
struct RegistryEvents {
    version: u32,
    global: Option<unsafe extern "C" fn(data: *mut c_void, id: u32, perms: u32, kind: *const c_char, version: u32, props: *const SpaDict)>,
    global_remove: Option<unsafe extern "C" fn(data: *mut c_void, id: u32)>,
}

#[repr(C)]
struct CoreEvents {
    version: u32,
    info: Cb,
    done: Option<unsafe extern "C" fn(data: *mut c_void, id: u32, seq: c_int)>,
    ping: Cb,
    error: Cb,
    remove_id: Cb,
    bound_id: Cb,
    add_mem: Cb,
    remove_mem: Cb,
    bound_props: Cb,
}

#[repr(C)]
struct MetadataEvents {
    version: u32,
    property: Option<unsafe extern "C" fn(data: *mut c_void, subject: u32, key: *const c_char, kind: *const c_char, value: *const c_char) -> c_int>,
}

/// The address of entry `offset` (bytes) of an interface's method table,
/// and the data pointer to call it with (`spa_interface_call`).
///
/// # Safety
/// `iface` must point to a live `struct spa_interface`.
unsafe fn method(iface: *mut c_void, offset: usize) -> (*const c_void, *mut c_void) {
    // struct spa_interface { const char *type; uint32_t version; struct spa_callbacks cb; }
    // cb = { const void *funcs; void *data; } at offset 16
    unsafe {
        let funcs = *(iface.cast::<u8>().add(16) as *const *const u8);
        let data = *(iface.cast::<u8>().add(24) as *const *mut c_void);
        (*(funcs.add(offset) as *const *const c_void), data)
    }
}

// ---- the format POD ----

/// The EnumFormat POD for interleaved f32 at `rate` with `channels`
/// (what `spa_format_audio_raw_build` makes). Channel positions: mono,
/// FL FR, then AUX0... for more.
fn format_pod(rate: u32, channels: u32) -> Vec<u8> {
    let mut props: Vec<u32> = Vec::new();
    let mut id_prop = |key: u32, ty: u32, value: u32| props.extend([key, 0, 4, ty, value, 0]);
    id_prop(1, 3, 1); // mediaType = audio
    id_prop(2, 3, 1); // mediaSubtype = raw
    id_prop(0x10001, 3, 283); // format = F32_LE
    id_prop(0x10003, 4, rate); // rate (Int)
    id_prop(0x10004, 4, channels); // channels (Int)
    // position: an Array of Id
    let pos: Vec<u32> = match channels {
        1 => vec![2],
        n => (0..n).map(|i| if i < 2 { 3 + i } else { 0x1000 + i - 2 }).collect(),
    };
    let array_size = 8 + 4 * pos.len() as u32;
    props.extend([0x10005, 0, array_size, 13, 4, 3]);
    props.extend(&pos);
    if pos.len() % 2 == 1 {
        props.push(0); // pad to 8 bytes
    }
    let body_size = 8 + 4 * props.len() as u32;
    let mut words = vec![body_size, 15, 0x40003, 3];
    words.extend(props);
    words.iter().flat_map(|w| w.to_ne_bytes()).collect()
}

fn cstr(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

fn pw() -> Result<&'static Pw, Error> {
    let pw = Pw::get().map_err(Error::unavailable)?;
    static INIT: std::sync::Once = std::sync::Once::new();
    // SAFETY: pw_init with no arguments is allowed and may be called once.
    INIT.call_once(|| unsafe { (pw.pw_init)(ptr::null_mut(), ptr::null_mut()) });
    Ok(pw)
}

// ---- the monitor: devices, defaults, events ----

#[derive(Default)]
struct Nodes {
    /// (registry id, device)
    list: Vec<(u32, DeviceInfo)>,
    default_sink: String,
    default_source: String,
    /// The registry's first listing is done.
    synced: bool,
}

/// What the monitor's callbacks reach (lives in a Box that does not move).
struct MonitorData {
    pw: &'static Pw,
    lp: *mut c_void,
    registry: *mut c_void,
    nodes: Mutex<Nodes>,
    events: Weak<EventQueue>,
    metadata: Mutex<Option<(*mut c_void, Box<Hook>)>>,
    sync_seq: Mutex<c_int>,
    /// The last round trip came back.
    done: std::sync::atomic::AtomicBool,
}

struct Monitor {
    lp: *mut c_void,
    context: *mut c_void,
    core: *mut c_void,
    data: Box<MonitorData>,
    _core_hook: Box<Hook>,
    _reg_hook: Box<Hook>,
}

// SAFETY: the loop, context, core and proxies are used only with the
// thread loop's lock held (or after the loop stopped), as PipeWire wants.
unsafe impl Send for Monitor {}
unsafe impl Sync for Monitor {}

fn dict_get(d: *const SpaDict, key: &str) -> Option<String> {
    if d.is_null() {
        return None;
    }
    // SAFETY: PipeWire gives a valid dict for the call's duration.
    let d = unsafe { &*d };
    for i in 0..d.n_items as usize {
        // SAFETY: n_items entries with C strings.
        let it = unsafe { &*d.items.add(i) };
        if it.key.is_null() || it.value.is_null() {
            continue;
        }
        let k = unsafe { CStr::from_ptr(it.key) };
        if k.to_bytes() == key.as_bytes() {
            return Some(unsafe { CStr::from_ptr(it.value) }.to_string_lossy().into_owned());
        }
    }
    None
}

static REGISTRY_EVENTS: RegistryEvents = RegistryEvents { version: 0, global: Some(on_global), global_remove: Some(on_global_remove) };
static CORE_EVENTS: CoreEvents = CoreEvents { version: 0, info: None, done: Some(on_done), ping: None, error: None, remove_id: None, bound_id: None, add_mem: None, remove_mem: None, bound_props: None };
static METADATA_EVENTS: MetadataEvents = MetadataEvents { version: 0, property: Some(on_property) };

fn push_event(d: &MonitorData, e: DeviceEvent) {
    if let Some(q) = d.events.upgrade()
        && d.nodes.lock().map(|n| n.synced).unwrap_or(false)
    {
        q.push(e);
    }
}

unsafe extern "C" fn on_global(data: *mut c_void, id: u32, _perms: u32, kind: *const c_char, _version: u32, props: *const SpaDict) {
    // SAFETY: `data` is our MonitorData; `kind` is a C string.
    let d = unsafe { &*(data as *const MonitorData) };
    let kind = unsafe { CStr::from_ptr(kind) }.to_bytes();
    if kind == b"PipeWire:Interface:Metadata" {
        if dict_get(props, "metadata.name").as_deref() == Some("default") {
            bind_metadata(d, id);
        }
        return;
    }
    if kind != b"PipeWire:Interface:Node" {
        return;
    }
    let class = dict_get(props, "media.class").unwrap_or_default();
    let dirs: &[Direction] = match class.as_str() {
        "Audio/Sink" => &[Direction::Output],
        "Audio/Source" | "Audio/Source/Virtual" => &[Direction::Input],
        "Audio/Duplex" => &[Direction::Output, Direction::Input],
        _ => return,
    };
    let Some(name) = dict_get(props, "node.name") else { return };
    let desc = dict_get(props, "node.description").or_else(|| dict_get(props, "node.nick")).unwrap_or_else(|| name.clone());
    let channels = dict_get(props, "audio.channels").and_then(|v| v.parse().ok()).unwrap_or(0);
    let rate = dict_get(props, "audio.rate").and_then(|v| v.parse().ok()).unwrap_or(0);
    if let Ok(mut n) = d.nodes.lock() {
        n.list.retain(|(i, _)| *i != id);
        for &dir in dirs {
            let is_default = if dir == Direction::Output { n.default_sink == name } else { n.default_source == name };
            n.list.push((id, DeviceInfo { id: DeviceId(name.clone()), name: desc.clone(), direction: dir, is_default, channels, sample_rates: Vec::new(), default_rate: rate, buffer_range: None, exclusive: false }));
        }
    }
    push_event(d, DeviceEvent::DevicesChanged);
}

unsafe extern "C" fn on_global_remove(data: *mut c_void, id: u32) {
    // SAFETY: `data` is our MonitorData.
    let d = unsafe { &*(data as *const MonitorData) };
    let removed = d.nodes.lock().map(|mut n| {
        let before = n.list.len();
        n.list.retain(|(i, _)| *i != id);
        before != n.list.len()
    });
    if removed.unwrap_or(false) {
        push_event(d, DeviceEvent::DevicesChanged);
    }
}

unsafe extern "C" fn on_done(data: *mut c_void, _id: u32, seq: c_int) {
    // SAFETY: `data` is our MonitorData.
    let d = unsafe { &*(data as *const MonitorData) };
    if d.sync_seq.lock().map(|s| *s == seq).unwrap_or(false) {
        d.done.store(true, Ordering::Release);
        // SAFETY: called on the loop's thread.
        unsafe { (d.pw.pw_thread_loop_signal)(d.lp, false) };
    }
}

/// The node name in a metadata value: `{ "name": "alsa_output..." }`.
fn json_name(v: &str) -> Option<String> {
    let at = v.find("\"name\"")?;
    let rest = &v[at + 6..];
    let start = rest.find('"')? + 1;
    let end = rest[start..].find('"')? + start;
    Some(rest[start..end].to_string())
}

unsafe extern "C" fn on_property(data: *mut c_void, _subject: u32, key: *const c_char, _kind: *const c_char, value: *const c_char) -> c_int {
    // SAFETY: `data` is our MonitorData.
    let d = unsafe { &*(data as *const MonitorData) };
    if key.is_null() {
        return 0;
    }
    let key = unsafe { CStr::from_ptr(key) }.to_bytes();
    let value = if value.is_null() { String::new() } else { unsafe { CStr::from_ptr(value) }.to_string_lossy().into_owned() };
    let dir = match key {
        b"default.audio.sink" => Direction::Output,
        b"default.audio.source" => Direction::Input,
        _ => return 0,
    };
    let name = json_name(&value).unwrap_or_default();
    if let Ok(mut n) = d.nodes.lock() {
        if dir == Direction::Output {
            n.default_sink = name.clone();
        } else {
            n.default_source = name.clone();
        }
        for (_, dev) in n.list.iter_mut().filter(|(_, x)| x.direction == dir) {
            dev.is_default = dev.id.0 == name;
        }
    }
    push_event(d, DeviceEvent::DefaultChanged(dir));
    0
}

fn bind_metadata(d: &MonitorData, id: u32) {
    let Ok(mut slot) = d.metadata.lock() else { return };
    if slot.is_some() {
        return;
    }
    let ty = c"PipeWire:Interface:Metadata";
    // SAFETY: on the loop's thread; pw_registry_methods.bind is at offset 16:
    // void *(*bind)(void *object, uint32_t id, const char *type, uint32_t version, size_t user_data_size)
    unsafe {
        let (f, obj) = method(d.registry, 16);
        let bind: unsafe extern "C" fn(*mut c_void, u32, *const c_char, u32, usize) -> *mut c_void = std::mem::transmute(f);
        let proxy = bind(obj, id, ty.as_ptr(), VERSION_METADATA, 0);
        if proxy.is_null() {
            return;
        }
        let hook = Box::new(Hook([0; 6]));
        // pw_metadata_methods.add_listener at offset 8
        let (f, obj) = method(proxy, 8);
        let add: unsafe extern "C" fn(*mut c_void, *mut Hook, *const MetadataEvents, *mut c_void) -> c_int = std::mem::transmute(f);
        add(obj, &*hook as *const Hook as *mut Hook, &METADATA_EVENTS, d as *const MonitorData as *mut c_void);
        *slot = Some((proxy, hook));
    }
}

impl Monitor {
    fn start(events: &Arc<EventQueue>) -> Result<Monitor, Error> {
        let pw = pw()?;
        // SAFETY: plain PipeWire calls; every pointer is checked.
        unsafe {
            let lp = (pw.pw_thread_loop_new)(c"rf-audio monitor".as_ptr(), ptr::null());
            if lp.is_null() {
                return Err(Error::unavailable("pw_thread_loop_new failed"));
            }
            let context = (pw.pw_context_new)((pw.pw_thread_loop_get_loop)(lp), ptr::null_mut(), 0);
            if context.is_null() {
                (pw.pw_thread_loop_destroy)(lp);
                return Err(Error::unavailable("pw_context_new failed"));
            }
            if (pw.pw_thread_loop_start)(lp) < 0 {
                (pw.pw_context_destroy)(context);
                (pw.pw_thread_loop_destroy)(lp);
                return Err(Error::unavailable("pw_thread_loop_start failed"));
            }
            (pw.pw_thread_loop_lock)(lp);
            let core = (pw.pw_context_connect)(context, ptr::null_mut(), 0);
            if core.is_null() {
                (pw.pw_thread_loop_unlock)(lp);
                (pw.pw_thread_loop_stop)(lp);
                (pw.pw_context_destroy)(context);
                (pw.pw_thread_loop_destroy)(lp);
                return Err(Error::unavailable("no PipeWire daemon (pw_context_connect failed)"));
            }
            // pw_core_methods.get_registry at offset 48
            let (f, obj) = method(core, 48);
            let get_registry: unsafe extern "C" fn(*mut c_void, u32, usize) -> *mut c_void = std::mem::transmute(f);
            let registry = get_registry(obj, VERSION_REGISTRY, 0);
            let data = Box::new(MonitorData { pw, lp, registry, nodes: Mutex::new(Nodes::default()), events: Arc::downgrade(events), metadata: Mutex::new(None), sync_seq: Mutex::new(-1), done: std::sync::atomic::AtomicBool::new(false) });
            let dp = &*data as *const MonitorData as *mut c_void;
            let reg_hook = Box::new(Hook([0; 6]));
            let core_hook = Box::new(Hook([0; 6]));
            // pw_registry_methods.add_listener at offset 8
            let (f, obj) = method(registry, 8);
            let add: unsafe extern "C" fn(*mut c_void, *mut Hook, *const RegistryEvents, *mut c_void) -> c_int = std::mem::transmute(f);
            add(obj, &*reg_hook as *const Hook as *mut Hook, &REGISTRY_EVENTS, dp);
            // pw_core_methods.add_listener at offset 8, sync at offset 24
            let (f, obj) = method(core, 8);
            let add: unsafe extern "C" fn(*mut c_void, *mut Hook, *const CoreEvents, *mut c_void) -> c_int = std::mem::transmute(f);
            add(obj, &*core_hook as *const Hook as *mut Hook, &CORE_EVENTS, dp);
            // Round trips: the first lists the nodes and the metadata
            // object; the second brings the metadata's values (the
            // defaults). At most 2 seconds each.
            let (f, obj) = method(core, 24);
            let sync: unsafe extern "C" fn(*mut c_void, u32, c_int) -> c_int = std::mem::transmute(f);
            for _ in 0..2 {
                data.done.store(false, Ordering::Release);
                let seq = sync(obj, 0, 0);
                if let Ok(mut s) = data.sync_seq.lock() {
                    *s = seq;
                }
                for _ in 0..2 {
                    if data.done.load(Ordering::Acquire) {
                        break;
                    }
                    (pw.pw_thread_loop_timed_wait)(lp, 1);
                }
            }
            if let Ok(mut n) = data.nodes.lock() {
                n.synced = true;
            }
            (pw.pw_thread_loop_unlock)(lp);
            Ok(Monitor { lp, context, core, data, _core_hook: core_hook, _reg_hook: reg_hook })
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        let pw = self.data.pw;
        // SAFETY: stop the loop first (no more callbacks), then free in
        // the order PipeWire wants.
        unsafe {
            (pw.pw_thread_loop_stop)(self.lp);
            if let Ok(mut m) = self.data.metadata.lock()
                && let Some((proxy, _hook)) = m.take()
            {
                (pw.pw_proxy_destroy)(proxy);
            }
            if !self.data.registry.is_null() {
                (pw.pw_proxy_destroy)(self.data.registry);
            }
            (pw.pw_core_disconnect)(self.core);
            (pw.pw_context_destroy)(self.context);
            (pw.pw_thread_loop_destroy)(self.lp);
        }
    }
}

struct PipeWireHost {
    monitor: Monitor,
    events: Arc<EventQueue>,
}

pub(crate) fn host(events: Arc<EventQueue>) -> Result<Box<dyn HostImpl>, Error> {
    let monitor = Monitor::start(&events)?;
    Ok(Box::new(PipeWireHost { monitor, events }))
}

impl HostImpl for PipeWireHost {
    fn kind(&self) -> HostKind {
        HostKind::PipeWire
    }

    fn devices(&self) -> Result<Vec<DeviceInfo>, Error> {
        let n = self.monitor.data.nodes.lock().map_err(|_| Error::system("monitor lock"))?;
        let mut v: Vec<DeviceInfo> = n.list.iter().map(|(_, d)| d.clone()).collect();
        v.sort_by(|a, b| (a.direction as u8, &a.name).cmp(&(b.direction as u8, &b.name)));
        Ok(v)
    }

    fn open_output(&self, config: &StreamConfig, make: MakeOutput<'_>) -> Result<Box<dyn StreamImpl>, Error> {
        open(self, config, Direction::Output, Make::Output(make))
    }

    fn open_input(&self, config: &StreamConfig, make: MakeInput<'_>) -> Result<Box<dyn StreamImpl>, Error> {
        open(self, config, Direction::Input, Make::Input(make))
    }
}

// ---- streams ----

enum Make<'a> {
    Output(MakeOutput<'a>),
    Input(MakeInput<'a>),
}

enum Cbk {
    Output(Box<dyn OutputCallback>),
    Input(Box<dyn InputCallback>),
}

/// What the stream callbacks reach. In a Box that lives until the stream
/// is destroyed.
struct StreamData {
    cb: Cbk,
    stream: *mut c_void,
    pw: &'static Pw,
    channels: usize,
    max_frames: usize,
    position: u64,
    status: Arc<StreamStatus>,
    events: Weak<EventQueue>,
    device: DeviceId,
    streaming: std::sync::atomic::AtomicBool,
}

static STREAM_EVENTS: StreamEvents = StreamEvents {
    version: VERSION_STREAM_EVENTS,
    destroy: None,
    state_changed: Some(on_state),
    control_info: None,
    io_changed: None,
    param_changed: None,
    add_buffer: None,
    remove_buffer: None,
    process: Some(on_process),
    drained: None,
    command: None,
    trigger_done: None,
};

/// On the loop's thread (not the real-time one): locking is fine here.
unsafe extern "C" fn on_state(data: *mut c_void, _old: c_int, state: c_int, error: *const c_char) {
    // SAFETY: `data` is our StreamData. This thread only reads the fields
    // the real-time thread does not write (it writes `cb` and `position`).
    let d = unsafe { &*(data as *const StreamData) };
    if state == STATE_STREAMING {
        d.streaming.store(true, Ordering::Relaxed);
    }
    let lost = state == STATE_ERROR || (state == STATE_UNCONNECTED && d.streaming.load(Ordering::Relaxed));
    if lost {
        let reason = if error.is_null() { "the stream was disconnected".to_string() } else { unsafe { CStr::from_ptr(error) }.to_string_lossy().into_owned() };
        d.status.fail(reason.clone());
        if let Some(q) = d.events.upgrade() {
            q.push(DeviceEvent::StreamLost { device: d.device.clone(), reason });
        }
    }
}

/// On PipeWire's real-time data thread: no allocation, locks or prints.
unsafe extern "C" fn on_process(data: *mut c_void) {
    // SAFETY: `data` is our StreamData; only this thread touches `cb` and
    // `position` while the stream runs, and it takes them by raw pointer so
    // the loop thread's shared reads of other fields do not overlap.
    let p = data as *mut StreamData;
    let (cb, position) = unsafe { (&mut (*p).cb, &mut (*p).position) };
    let d = unsafe { &*p };
    let b = unsafe { (d.pw.pw_stream_dequeue_buffer)(d.stream) };
    if b.is_null() {
        d.status.xrun();
        return;
    }
    // SAFETY: a dequeued buffer with mapped data (MAP_BUFFERS).
    unsafe {
        let sb = &*(*b).buffer;
        if sb.n_datas == 0 || sb.datas.is_null() {
            (d.pw.pw_stream_queue_buffer)(d.stream, b);
            return;
        }
        let sd = &mut *sb.datas;
        let ch = d.channels;
        let stride = 4 * ch;
        if sd.data.is_null() || sd.chunk.is_null() {
            (d.pw.pw_stream_queue_buffer)(d.stream, b);
            return;
        }
        match cb {
            Cbk::Output(cb) => {
                let mut frames = sd.maxsize as usize / stride;
                if (*b).requested > 0 {
                    frames = frames.min((*b).requested as usize);
                }
                let buf = std::slice::from_raw_parts_mut(sd.data as *mut f32, frames * ch);
                let mut done = 0;
                while done < frames {
                    let n = (frames - done).min(d.max_frames);
                    let info = CallbackInfo { position: *position, host_time_ns: 0 };
                    let part = &mut buf[done * ch..(done + n) * ch];
                    part.fill(0.0);
                    cb.process(part, ch, &info);
                    *position += n as u64;
                    done += n;
                }
                let chunk = &mut *sd.chunk;
                chunk.offset = 0;
                chunk.stride = stride as i32;
                chunk.size = (frames * stride) as u32;
            }
            Cbk::Input(cb) => {
                let chunk = &*sd.chunk;
                let off = (chunk.offset as usize).min(sd.maxsize as usize);
                let size = (chunk.size as usize).min(sd.maxsize as usize - off);
                let frames = size / stride;
                let base = (sd.data as *const u8).add(off) as *const f32;
                let buf = std::slice::from_raw_parts(base, frames * ch);
                let mut done = 0;
                while done < frames {
                    let n = (frames - done).min(d.max_frames);
                    let info = CallbackInfo { position: *position, host_time_ns: 0 };
                    cb.capture(&buf[done * ch..(done + n) * ch], ch, &info);
                    *position += n as u64;
                    done += n;
                }
            }
        }
        d.status.tick();
        (d.pw.pw_stream_queue_buffer)(d.stream, b);
    }
}

struct PwStream {
    info: StreamInfo,
    status: Arc<StreamStatus>,
    lp: *mut c_void,
    stream: *mut c_void,
    data: *mut StreamData,
    pw: &'static Pw,
}

// SAFETY: the stream and loop are only touched with the loop's lock held or
// after the loop stopped; the callback data is freed only after both.
unsafe impl Send for PwStream {}

impl StreamImpl for PwStream {
    fn info(&self) -> &StreamInfo {
        &self.info
    }
    fn status(&self) -> Arc<StreamStatus> {
        self.status.clone()
    }
}

impl Drop for PwStream {
    fn drop(&mut self) {
        let pw = self.pw;
        // SAFETY: disconnect and destroy with the lock held (no callback
        // runs after pw_stream_destroy returns), stop the loop, then free.
        unsafe {
            (pw.pw_thread_loop_lock)(self.lp);
            (pw.pw_stream_disconnect)(self.stream);
            (pw.pw_stream_destroy)(self.stream);
            (pw.pw_thread_loop_unlock)(self.lp);
            (pw.pw_thread_loop_stop)(self.lp);
            (pw.pw_thread_loop_destroy)(self.lp);
            drop(Box::from_raw(self.data));
        }
    }
}

/// The most frames we pass one callback; bigger PipeWire buffers (up to
/// its quantum limit) are cut into pieces of this size.
const MAX_FRAMES: u32 = 2048;

fn open(host: &PipeWireHost, config: &StreamConfig, dir: Direction, make: Make<'_>) -> Result<Box<dyn StreamImpl>, Error> {
    let pw = pw()?;
    let rate = config.sample_rate.unwrap_or_else(|| {
        // the device's rate when we know it, else PipeWire's usual one
        let devs = host.devices().unwrap_or_default();
        let want = config.device.as_ref();
        devs.iter().find(|d| d.direction == dir && (Some(&d.id) == want || (want.is_none() && d.is_default))).map(|d| d.default_rate).filter(|r| *r > 0).unwrap_or(48_000)
    });
    let channels = config.channel_count() as u32;
    let buffer = config.buffer_frames.unwrap_or(256).clamp(16, MAX_FRAMES);
    let device = config.device.clone().unwrap_or_else(|| {
        let n = host.monitor.data.nodes.lock();
        DeviceId(n.map(|n| if dir == Direction::Output { n.default_sink.clone() } else { n.default_source.clone() }).unwrap_or_default())
    });
    let info = StreamInfo {
        host: HostKind::PipeWire,
        direction: dir,
        device: device.clone(),
        sample_rate: rate,
        channels: channels as u16,
        buffer_frames: buffer,
        max_frames: MAX_FRAMES,
        // our quantum plus PipeWire's own (about one more quantum)
        latency_frames: buffer * 2,
        format: SampleFormat::F32,
        exclusive: false,
    };
    let cb = match make {
        Make::Output(m) => Cbk::Output(m(&info)),
        Make::Input(m) => Cbk::Input(m(&info)),
    };
    let status = StreamStatus::new();
    let data = Box::into_raw(Box::new(StreamData {
        cb,
        stream: ptr::null_mut(),
        pw,
        channels: channels as usize,
        max_frames: MAX_FRAMES as usize,
        position: 0,
        status: status.clone(),
        events: Arc::downgrade(&host.events),
        device,
        streaming: std::sync::atomic::AtomicBool::new(false),
    }));
    // SAFETY: plain PipeWire calls; on failure everything made is freed.
    unsafe {
        let lp = (pw.pw_thread_loop_new)(c"rf-audio stream".as_ptr(), ptr::null());
        if lp.is_null() {
            drop(Box::from_raw(data));
            return Err(Error::unavailable("pw_thread_loop_new failed"));
        }
        let props = (pw.pw_properties_new)(ptr::null::<c_char>());
        let set = |k: &CStr, v: &str| {
            let v = cstr(v);
            (pw.pw_properties_set)(props, k.as_ptr(), v.as_ptr());
        };
        set(c"media.type", "Audio");
        set(c"media.category", if dir == Direction::Output { "Playback" } else { "Capture" });
        set(c"media.role", "Production");
        set(c"node.name", config.stream_name());
        set(c"node.latency", &format!("{buffer}/{rate}"));
        set(c"node.rate", &format!("1/{rate}"));
        if let Some(id) = &config.device {
            set(c"target.object", &id.0);
        }
        let name = cstr(config.stream_name());
        let stream = (pw.pw_stream_new_simple)((pw.pw_thread_loop_get_loop)(lp), name.as_ptr(), props, &STREAM_EVENTS, data as *mut c_void);
        if stream.is_null() {
            (pw.pw_thread_loop_destroy)(lp);
            drop(Box::from_raw(data));
            return Err(Error::system("pw_stream_new_simple failed"));
        }
        (*data).stream = stream;
        let pod = format_pod(rate, channels);
        let mut params = [pod.as_ptr()];
        let direction = if dir == Direction::Output { PW_DIRECTION_OUTPUT } else { PW_DIRECTION_INPUT };
        let r = (pw.pw_stream_connect)(stream, direction, PW_ID_ANY, FLAG_AUTOCONNECT | FLAG_MAP_BUFFERS | FLAG_RT_PROCESS, params.as_mut_ptr(), 1);
        if r < 0 {
            (pw.pw_stream_destroy)(stream);
            (pw.pw_thread_loop_destroy)(lp);
            drop(Box::from_raw(data));
            return Err(Error::system(format!("pw_stream_connect failed ({r})")));
        }
        if (pw.pw_thread_loop_start)(lp) < 0 {
            (pw.pw_stream_destroy)(stream);
            (pw.pw_thread_loop_destroy)(lp);
            drop(Box::from_raw(data));
            return Err(Error::system("pw_thread_loop_start failed"));
        }
        Ok(Box::new(PwStream { info, status, lp, stream, data, pw }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bytes `spa_format_audio_raw_build` makes for F32, 48 kHz, FL FR
    /// (printed from the PipeWire 1.x headers).
    #[test]
    fn the_format_pod_matches_the_c_builder() {
        let want: [u8; 168] = [
            160, 0, 0, 0, 15, 0, 0, 0, 3, 0, 4, 0, 3, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 3, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 3, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 4, 0, 0, 0, 3, 0, 0, 0, 27, 1, 0, 0, 0, 0, 0, 0, 3, 0, 1, 0, 0, 0, 0, 0, 4, 0, 0, 0, 4, 0, 0, 0, 128, 187, 0, 0, 0, 0, 0, 0, 4, 0, 1, 0, 0, 0, 0, 0, 4, 0, 0, 0, 4, 0, 0,
            0, 2, 0, 0, 0, 0, 0, 0, 0, 5, 0, 1, 0, 0, 0, 0, 0, 16, 0, 0, 0, 13, 0, 0, 0, 4, 0, 0, 0, 3, 0, 0, 0, 3, 0, 0, 0, 4, 0, 0, 0,
        ];
        if cfg!(target_endian = "little") {
            assert_eq!(format_pod(48_000, 2), want);
        }
        // odd channel counts stay 8-byte aligned, and the size is right
        for ch in 1..8 {
            let p = format_pod(44_100, ch);
            assert_eq!(p.len() % 8, 0);
            assert_eq!(u32::from_ne_bytes([p[0], p[1], p[2], p[3]]) as usize + 8, p.len());
        }
    }

    #[test]
    fn layouts() {
        use std::mem::{offset_of, size_of};
        assert_eq!(size_of::<StreamEvents>(), 96);
        assert_eq!(offset_of!(StreamEvents, process), 64);
        assert_eq!(offset_of!(StreamEvents, state_changed), 16);
        assert_eq!(size_of::<PwBuffer>(), 40);
        assert_eq!(size_of::<SpaBuffer>(), 24);
        assert_eq!(size_of::<SpaData>(), 40);
        assert_eq!(offset_of!(SpaData, data), 24);
        assert_eq!(offset_of!(SpaData, chunk), 32);
        assert_eq!(size_of::<SpaChunk>(), 16);
        assert_eq!(size_of::<Hook>(), 48);
        assert_eq!(size_of::<CoreEvents>(), 80);
        assert_eq!(offset_of!(CoreEvents, done), 16);
        assert_eq!(size_of::<RegistryEvents>(), 24);
    }

    #[test]
    fn default_names_from_metadata() {
        assert_eq!(json_name(r#"{ "name": "alsa_output.pci-0000_00_1f.3.analog-stereo" }"#).as_deref(), Some("alsa_output.pci-0000_00_1f.3.analog-stereo"));
        assert_eq!(json_name("{}"), None);
    }
}
