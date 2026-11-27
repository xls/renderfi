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
        fn pw_stream_get_node_id(s: *mut c_void) -> u32;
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
const STATE_PAUSED: c_int = 2;
const STATE_STREAMING: c_int = 3;
/// `SPA_PARAM_Format`: the format the stream agreed on.
const PARAM_FORMAT: u32 = 4;
/// `SPA_AUDIO_FORMAT_F32_LE`, `SPA_AUDIO_FORMAT_S16_LE`.
const AUDIO_F32: u32 = 283;
const AUDIO_S16: u32 = 259;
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
    param_changed: Option<unsafe extern "C" fn(data: *mut c_void, id: u32, param: *const u8)>,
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
    error: Option<unsafe extern "C" fn(data: *mut c_void, id: u32, seq: c_int, res: c_int, message: *const c_char)>,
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

/// What a Format POD says (see [`parse_format`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AudioFormat {
    format: u32,
    rate: u32,
    channels: u32,
}

fn format_name(f: u32) -> String {
    match f {
        AUDIO_F32 => "F32 (little endian)".into(),
        AUDIO_S16 => "S16 (little endian)".into(),
        other => format!("SPA audio format {other}"),
    }
}

/// Reads the audio format, rate and channels of a Format POD (an Object
/// of type `SPA_TYPE_OBJECT_Format`). A Choice takes its first value.
fn parse_format(pod: &[u8]) -> Option<AudioFormat> {
    let word = |at: usize| pod.get(at..at + 4).map(|b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]));
    let size = word(0)? as usize;
    if word(4)? != 15 || word(8)? != 0x40003 {
        return None;
    }
    let end = (size + 8).min(pod.len());
    let mut f = AudioFormat { format: 0, rate: 0, channels: 0 };
    let mut at = 16; // object header and body (type, id)
    while at + 16 <= end {
        let (key, vsize, vtype) = (word(at)?, word(at + 8)? as usize, word(at + 12)?);
        let body = at + 16;
        // Id (3) and Int (4) hold a u32; a Choice (19) holds a child header
        // (type, flags, child size, child type) then values
        let value = match vtype {
            3 | 4 => word(body),
            19 => word(body + 16),
            _ => None,
        };
        match (key, value) {
            (0x10001, Some(v)) => f.format = v,
            (0x10003, Some(v)) => f.rate = v,
            (0x10004, Some(v)) => f.channels = v,
            _ => {}
        }
        at = body + vsize.div_ceil(8) * 8;
    }
    (f.rate > 0 || f.format > 0).then_some(f)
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
    /// (registry id, device, `priority.session`)
    list: Vec<(u32, DeviceInfo, i32)>,
    /// The node names in the "default" metadata: `default.audio.sink`
    /// and `default.audio.source` (what the session manager uses now),
    /// and the `default.configured.*` keys (what the user picked last).
    default_sink: String,
    default_source: String,
    configured_sink: String,
    configured_source: String,
    /// The "default" metadata object was found.
    has_metadata: bool,
    /// The registry's first listing is done.
    synced: bool,
}

impl Nodes {
    /// The default device of a direction and how it was found. See
    /// [`choose_default`].
    fn default_of(&self, dir: Direction) -> (Option<String>, String) {
        let (now, configured) = if dir == Direction::Output { (&self.default_sink, &self.configured_sink) } else { (&self.default_source, &self.configured_source) };
        choose_default(&self.list, dir, now, configured, self.has_metadata)
    }
}

/// The default device the way PipeWire's session manager (WirePlumber)
/// has it: the node named by `default.audio.sink` (or `.source`) in the
/// "default" metadata. When that key is missing or names no node we
/// know, the `default.configured.*` key, then the node with the highest
/// `priority.session` (what the session manager picks when the user has
/// not picked). Never simply the first node of the list.
///
/// Returns the node name and a sentence that says how it was found.
fn choose_default(list: &[(u32, DeviceInfo, i32)], dir: Direction, now: &str, configured: &str, has_metadata: bool) -> (Option<String>, String) {
    let (key, conf_key) = if dir == Direction::Output { ("default.audio.sink", "default.configured.audio.sink") } else { ("default.audio.source", "default.configured.audio.source") };
    let known = |name: &str| list.iter().any(|(_, d, _)| d.direction == dir && d.id.0 == name);
    if !now.is_empty() && known(now) {
        return (Some(now.to_string()), format!("{now} (PipeWire \"default\" metadata, key {key})"));
    }
    let mut why = if !has_metadata {
        "no \"default\" metadata object (is a session manager such as WirePlumber running?)".to_string()
    } else if now.is_empty() {
        format!("{key} is not set")
    } else {
        format!("{key} names {now:?}, which is not an audio node we see")
    };
    if !configured.is_empty() && known(configured) {
        return (Some(configured.to_string()), format!("{configured} ({why}; using {conf_key})"));
    }
    if !configured.is_empty() {
        why = format!("{why}; {conf_key} names {configured:?}, which is not there");
    }
    let best = list.iter().filter(|(_, d, _)| d.direction == dir).max_by_key(|(_, _, p)| *p);
    match best {
        Some((_, d, p)) => (Some(d.id.0.clone()), format!("{} ({why}; using the node with the highest priority.session, {p})", d.id.0)),
        None => (None, format!("no {dir:?} device ({why})")),
    }
}

/// Which nodes are our streams and which links PipeWire made from them,
/// to print where a stream plays (`RF_AUDIO_LOG`). Shared by the monitor
/// and the streams.
#[derive(Default)]
struct LinkLog {
    /// node id -> node name, for every node
    names: Vec<(u32, String)>,
    /// (link id, output node, input node), for every link
    links: Vec<(u32, u32, u32)>,
    /// Our streams' node ids.
    ours: Vec<u32>,
}

impl LinkLog {
    fn name(&self, id: u32) -> String {
        self.names.iter().find(|(i, _)| *i == id).map(|(_, n)| n.clone()).unwrap_or_else(|| "?".into())
    }
    fn print_link(&self, out: u32, input: u32) {
        audio_log!("pipewire: our stream node {out} ({}) is linked to node {input} ({}): the sound goes there", self.name(out), self.name(input));
    }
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
    links: Arc<Mutex<LinkLog>>,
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
static CORE_EVENTS: CoreEvents = CoreEvents { version: 0, info: None, done: Some(on_done), ping: None, error: Some(on_core_error), remove_id: None, bound_id: None, add_mem: None, remove_mem: None, bound_props: None };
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
    if kind == b"PipeWire:Interface:Link" {
        let node = |k| dict_get(props, k).and_then(|v| v.parse::<u32>().ok());
        if let (Some(out), Some(input)) = (node("link.output.node"), node("link.input.node"))
            && let Ok(mut l) = d.links.lock()
        {
            l.links.push((id, out, input));
            if l.ours.contains(&out) {
                l.print_link(out, input);
            }
        }
        return;
    }
    if kind != b"PipeWire:Interface:Node" {
        return;
    }
    if let (Some(name), Ok(mut l)) = (dict_get(props, "node.name"), d.links.lock()) {
        l.names.retain(|(i, _)| *i != id);
        l.names.push((id, name));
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
    let priority = dict_get(props, "priority.session").and_then(|v| v.parse().ok()).unwrap_or(0);
    if let Ok(mut n) = d.nodes.lock() {
        n.list.retain(|(i, _, _)| *i != id);
        for &dir in dirs {
            // is_default is set when the list is read (Nodes::default_of)
            n.list.push((id, DeviceInfo { id: DeviceId(name.clone()), name: desc.clone(), direction: dir, is_default: false, channels, sample_rates: Vec::new(), default_rate: rate, buffer_range: None, exclusive: false }, priority));
        }
        if n.synced {
            audio_log!("pipewire: device added: node {id} {name:?} ({class})");
        }
    }
    push_event(d, DeviceEvent::DevicesChanged);
}

unsafe extern "C" fn on_global_remove(data: *mut c_void, id: u32) {
    // SAFETY: `data` is our MonitorData.
    let d = unsafe { &*(data as *const MonitorData) };
    let removed = d.nodes.lock().map(|mut n| {
        let before = n.list.len();
        n.list.retain(|(i, _, _)| *i != id);
        before != n.list.len()
    });
    if let Ok(mut l) = d.links.lock() {
        if let Some(&(_, out, input)) = l.links.iter().find(|(i, _, _)| *i == id)
            && l.ours.contains(&out)
        {
            audio_log!("pipewire: the link from our stream node {out} to node {input} ({}) was removed", l.name(input));
        }
        l.links.retain(|(i, _, _)| *i != id);
        l.names.retain(|(i, _)| *i != id);
    }
    if removed.as_ref().is_ok_and(|r| *r) {
        audio_log!("pipewire: device removed: node {id}");
    }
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

unsafe extern "C" fn on_core_error(_data: *mut c_void, id: u32, _seq: c_int, res: c_int, message: *const c_char) {
    // SAFETY: a C string or null.
    let m = if message.is_null() { String::new() } else { unsafe { CStr::from_ptr(message) }.to_string_lossy().into_owned() };
    audio_log!("pipewire: error from the daemon (object {id}, code {res}): {m}");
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
    let (dir, configured) = match key {
        b"default.audio.sink" => (Direction::Output, false),
        b"default.audio.source" => (Direction::Input, false),
        b"default.configured.audio.sink" => (Direction::Output, true),
        b"default.configured.audio.source" => (Direction::Input, true),
        _ => return 0,
    };
    let name = json_name(&value).unwrap_or_default();
    audio_log!("pipewire: metadata {} = {:?}", String::from_utf8_lossy(key), value);
    if let Ok(mut n) = d.nodes.lock() {
        let slot = match (dir, configured) {
            (Direction::Output, false) => &mut n.default_sink,
            (Direction::Input, false) => &mut n.default_source,
            (Direction::Output, true) => &mut n.configured_sink,
            (Direction::Input, true) => &mut n.configured_source,
        };
        *slot = name;
    }
    if !configured {
        push_event(d, DeviceEvent::DefaultChanged(dir));
    }
    0
}

fn bind_metadata(d: &MonitorData, id: u32) {
    let Ok(mut slot) = d.metadata.lock() else { return };
    if slot.is_some() {
        return;
    }
    if let Ok(mut n) = d.nodes.lock() {
        n.has_metadata = true;
    }
    let ty = c"PipeWire:Interface:Metadata";
    // SAFETY: on the loop's thread; pw_registry_methods.bind is at offset 16:
    // void *(*bind)(void *object, uint32_t id, const char *type, uint32_t version, size_t user_data_size)
    unsafe {
        let (f, obj) = method(d.registry, 16);
        let bind: unsafe extern "C" fn(*mut c_void, u32, *const c_char, u32, usize) -> *mut c_void = std::mem::transmute(f);
        let proxy = bind(obj, id, ty.as_ptr(), VERSION_METADATA, 0);
        if proxy.is_null() {
            audio_log!("pipewire: cannot bind the \"default\" metadata (object {id})");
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
    fn start(events: &Arc<EventQueue>, links: Arc<Mutex<LinkLog>>) -> Result<Monitor, Error> {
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
            let data = Box::new(MonitorData { pw, lp, registry, nodes: Mutex::new(Nodes::default()), events: Arc::downgrade(events), metadata: Mutex::new(None), sync_seq: Mutex::new(-1), done: std::sync::atomic::AtomicBool::new(false), links });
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
            for round in 0..2 {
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
                if !data.done.load(Ordering::Acquire) {
                    audio_log!("pipewire: round trip {} with the daemon took more than 2 s; the device list may be short", round + 1);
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
    links: Arc<Mutex<LinkLog>>,
}

pub(crate) fn host(events: Arc<EventQueue>) -> Result<Box<dyn HostImpl>, Error> {
    let links = Arc::new(Mutex::new(LinkLog::default()));
    let monitor = Monitor::start(&events, links.clone())?;
    Ok(Box::new(PipeWireHost { monitor, events, links }))
}

impl HostImpl for PipeWireHost {
    fn kind(&self) -> HostKind {
        HostKind::PipeWire
    }

    fn devices(&self) -> Result<Vec<DeviceInfo>, Error> {
        let n = self.monitor.data.nodes.lock().map_err(|_| Error::system("monitor lock"))?;
        let (out, _) = n.default_of(Direction::Output);
        let (inp, _) = n.default_of(Direction::Input);
        let mut v: Vec<DeviceInfo> = n
            .list
            .iter()
            .map(|(_, d, _)| {
                let def = if d.direction == Direction::Output { &out } else { &inp };
                DeviceInfo { is_default: def.as_deref() == Some(d.id.0.as_str()), ..d.clone() }
            })
            .collect();
        v.sort_by(|a, b| (a.direction as u8, &a.name).cmp(&(b.direction as u8, &b.name)));
        Ok(v)
    }

    fn open_output(&self, config: &StreamConfig, make: MakeOutput<'_>) -> Result<Box<dyn StreamImpl>, Error> {
        open(self, config, Direction::Output, Make::Output(make))
    }

    fn open_input(&self, config: &StreamConfig, make: MakeInput<'_>) -> Result<Box<dyn StreamImpl>, Error> {
        open(self, config, Direction::Input, Make::Input(make))
    }

    fn default_reason(&self, direction: Direction) -> String {
        match self.monitor.data.nodes.lock() {
            Ok(n) => n.default_of(direction).1,
            Err(_) => "unknown (monitor lock)".into(),
        }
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
    links: Arc<Mutex<LinkLog>>,
    /// Our node id is in `links.ours`.
    node_known: std::sync::atomic::AtomicBool,
}

static STREAM_EVENTS: StreamEvents = StreamEvents {
    version: VERSION_STREAM_EVENTS,
    destroy: None,
    state_changed: Some(on_state),
    control_info: None,
    io_changed: None,
    param_changed: Some(on_param),
    add_buffer: None,
    remove_buffer: None,
    process: Some(on_process),
    drained: None,
    command: None,
    trigger_done: None,
};

fn state_name(state: c_int) -> &'static str {
    match state {
        STATE_ERROR => "error",
        STATE_UNCONNECTED => "unconnected",
        1 => "connecting",
        STATE_PAUSED => "paused",
        STATE_STREAMING => "streaming",
        _ => "unknown",
    }
}

/// On the loop's thread (not the real-time one): locking is fine here.
unsafe extern "C" fn on_state(data: *mut c_void, old: c_int, state: c_int, error: *const c_char) {
    // SAFETY: `data` is our StreamData. This thread only reads the fields
    // the real-time thread does not write (it writes `cb` and `position`).
    let d = unsafe { &*(data as *const StreamData) };
    let msg = if error.is_null() { String::new() } else { format!(": {}", unsafe { CStr::from_ptr(error) }.to_string_lossy()) };
    audio_log!("pipewire: stream state {} -> {}{msg}", state_name(old), state_name(state));
    if state == STATE_PAUSED && old != STATE_STREAMING {
        audio_log!("pipewire: paused: the stream waits for the session manager to link it to a device");
    }
    if state == STATE_STREAMING {
        d.streaming.store(true, Ordering::Relaxed);
    }
    if (state == STATE_PAUSED || state == STATE_STREAMING) && !d.node_known.swap(true, Ordering::Relaxed) {
        // SAFETY: on the loop's thread, the stream is live.
        let id = unsafe { (d.pw.pw_stream_get_node_id)(d.stream) };
        audio_log!("pipewire: our stream is node {id}");
        if let Ok(mut l) = d.links.lock() {
            l.ours.push(id);
            for &(_, out, input) in l.links.iter().filter(|(_, o, _)| *o == id) {
                l.print_link(out, input);
            }
        }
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

/// The format PipeWire agreed on (on the loop's thread).
unsafe extern "C" fn on_param(_data: *mut c_void, id: u32, param: *const u8) {
    if id != PARAM_FORMAT || param.is_null() || !log::enabled() {
        return;
    }
    // SAFETY: a valid POD: an 8-byte header, then `size` bytes.
    let pod = unsafe {
        let size = u32::from_ne_bytes([*param, *param.add(1), *param.add(2), *param.add(3)]) as usize;
        std::slice::from_raw_parts(param, size + 8)
    };
    match parse_format(pod) {
        Some(f) => audio_log!("pipewire: agreed format: {}, {} Hz, {} channels (PipeWire converts to the device)", format_name(f.format), f.rate, f.channels),
        None => audio_log!("pipewire: agreed format: a POD we cannot read ({} bytes)", pod.len()),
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
    // SAFETY: a dequeued buffer with mapped data (MAP_BUFFERS), given back
    // right after.
    unsafe {
        run_buffer(b, cb, position, d.channels, d.max_frames, &d.status);
        (d.pw.pw_stream_queue_buffer)(d.stream, b);
    }
}

/// Runs the callback on one dequeued buffer: output fills `datas[0]`
/// (at most `maxsize` bytes, and `requested` frames when PipeWire says)
/// and sets its chunk; input reads the chunk. Returns the frames moved.
///
/// # Safety
/// `b` must be a valid `pw_buffer` whose first data, when there is one,
/// is mapped memory of `maxsize` bytes with a valid chunk.
unsafe fn run_buffer(b: *mut PwBuffer, cb: &mut Cbk, position: &mut u64, ch: usize, max_frames: usize, status: &StreamStatus) -> usize {
    // SAFETY: see the function's contract.
    unsafe {
        let sb = (*b).buffer;
        if sb.is_null() || (*sb).n_datas == 0 || (*sb).datas.is_null() {
            return 0;
        }
        let sd = &mut *(*sb).datas;
        let stride = 4 * ch;
        if sd.data.is_null() || sd.chunk.is_null() {
            return 0;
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
                    let n = (frames - done).min(max_frames);
                    let info = CallbackInfo { position: *position, host_time_ns: 0 };
                    let part = &mut buf[done * ch..(done + n) * ch];
                    part.fill(0.0);
                    cb.process(part, ch, &info);
                    *position += n as u64;
                    done += n;
                }
                set_chunk(&mut *sd.chunk, frames, stride);
                status.record(frames, buf);
                frames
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
                    let n = (frames - done).min(max_frames);
                    let info = CallbackInfo { position: *position, host_time_ns: 0 };
                    cb.capture(&buf[done * ch..(done + n) * ch], ch, &info);
                    *position += n as u64;
                    done += n;
                }
                status.record(frames, buf);
                frames
            }
        }
    }
}

/// Says what a playback buffer holds: `frames` frames from the start.
/// PipeWire plays nothing of a buffer whose chunk size is 0.
fn set_chunk(chunk: &mut SpaChunk, frames: usize, stride: usize) {
    chunk.offset = 0;
    chunk.stride = stride as i32;
    chunk.size = (frames * stride) as u32;
    chunk.flags = 0;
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
    // A device asked for must be a node of this direction: PipeWire
    // would quietly play to the default (or nowhere) otherwise.
    if let Some(id) = &config.device {
        let devs = host.devices()?;
        if !devs.iter().any(|d| d.direction == dir && d.id == *id) {
            let names: Vec<&str> = devs.iter().filter(|d| d.direction == dir).map(|d| d.id.0.as_str()).collect();
            return Err(Error::new(ErrorKind::NoDevice, format!("PipeWire has no {dir:?} node named {:?} (there are: {})", id.0, names.join(", "))));
        }
    }
    let (default, reason) = host.monitor.data.nodes.lock().map(|n| n.default_of(dir)).unwrap_or((None, String::new()));
    let device = config.device.clone().unwrap_or_else(|| DeviceId(default.unwrap_or_default()));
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
        links: host.links.clone(),
        node_known: std::sync::atomic::AtomicBool::new(false),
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
        match &config.device {
            Some(id) => {
                set(c"target.object", &id.0);
                audio_log!("pipewire: target.object = {:?} (the device asked for)", id.0);
            }
            None => audio_log!("pipewire: no target: the session manager links the stream to the default device and moves it when the default changes; the default now: {reason}"),
        }
        audio_log!("pipewire: asking for F32 interleaved, {rate} Hz, {channels} channels, node.latency {buffer}/{rate}, node.rate 1/{rate}, role Production");
        let name = cstr(config.stream_name());
        let stream = (pw.pw_stream_new_simple)((pw.pw_thread_loop_get_loop)(lp), name.as_ptr(), props, &STREAM_EVENTS, data as *mut c_void);
        if stream.is_null() {
            audio_log!("pipewire: pw_stream_new_simple failed");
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
            audio_log!("pipewire: pw_stream_connect failed ({r})");
            (pw.pw_stream_destroy)(stream);
            (pw.pw_thread_loop_destroy)(lp);
            drop(Box::from_raw(data));
            return Err(Error::system(format!("pw_stream_connect failed ({r})")));
        }
        if (pw.pw_thread_loop_start)(lp) < 0 {
            audio_log!("pipewire: pw_thread_loop_start failed");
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
        // more offsets, printed from the PipeWire 1.6 headers with offsetof
        assert_eq!(offset_of!(StreamEvents, param_changed), 40);
        assert_eq!(offset_of!(PwBuffer, requested), 24);
        assert_eq!(offset_of!(SpaData, maxsize), 20);
        assert_eq!(offset_of!(SpaChunk, stride), 8);
        assert_eq!(offset_of!(CoreEvents, error), 32);
        assert_eq!(size_of::<MetadataEvents>(), 16);
        // flags and versions from the headers
        assert_eq!((FLAG_AUTOCONNECT, FLAG_MAP_BUFFERS, FLAG_RT_PROCESS), (1, 4, 16));
        assert_eq!(VERSION_STREAM_EVENTS, 2);
    }

    /// More PODs from `spa_format_audio_raw_build` (PipeWire 1.6 headers):
    /// mono (an odd array, padded), 3 and 6 channels (FL FR AUX0...).
    #[test]
    fn more_format_pods_match_the_c_builder() {
        if !cfg!(target_endian = "little") {
            return;
        }
        // the common part: object header, mediaType, mediaSubtype, format, rate
        let head = |size: u8| -> Vec<u8> {
            let mut v = vec![size, 0, 0, 0, 15, 0, 0, 0, 3, 0, 4, 0, 3, 0, 0, 0];
            v.extend([1, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 3, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
            v.extend([2, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 3, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
            v.extend([1, 0, 1, 0, 0, 0, 0, 0, 4, 0, 0, 0, 3, 0, 0, 0, 27, 1, 0, 0, 0, 0, 0, 0]);
            v.extend([3, 0, 1, 0, 0, 0, 0, 0, 4, 0, 0, 0, 4, 0, 0, 0, 128, 187, 0, 0, 0, 0, 0, 0]);
            v
        };
        let mut mono = head(160);
        mono.extend([4, 0, 1, 0, 0, 0, 0, 0, 4, 0, 0, 0, 4, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
        mono.extend([5, 0, 1, 0, 0, 0, 0, 0, 12, 0, 0, 0, 13, 0, 0, 0, 4, 0, 0, 0, 3, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(format_pod(48_000, 1), mono);
        let mut three = head(168);
        three.extend([4, 0, 1, 0, 0, 0, 0, 0, 4, 0, 0, 0, 4, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0]);
        three.extend([5, 0, 1, 0, 0, 0, 0, 0, 20, 0, 0, 0, 13, 0, 0, 0, 4, 0, 0, 0, 3, 0, 0, 0, 3, 0, 0, 0, 4, 0, 0, 0, 0, 16, 0, 0, 0, 0, 0, 0]);
        assert_eq!(format_pod(48_000, 3), three);
        let mut six = head(176);
        six.extend([4, 0, 1, 0, 0, 0, 0, 0, 4, 0, 0, 0, 4, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0]);
        six.extend([5, 0, 1, 0, 0, 0, 0, 0, 32, 0, 0, 0, 13, 0, 0, 0, 4, 0, 0, 0, 3, 0, 0, 0]);
        six.extend([3, 0, 0, 0, 4, 0, 0, 0, 0, 16, 0, 0, 1, 16, 0, 0, 2, 16, 0, 0, 3, 16, 0, 0]);
        assert_eq!(format_pod(48_000, 6), six);
    }

    #[test]
    fn format_pods_are_read_back() {
        for (rate, ch) in [(48_000, 2), (44_100, 1), (96_000, 6)] {
            assert_eq!(parse_format(&format_pod(rate, ch)), Some(AudioFormat { format: AUDIO_F32, rate, channels: ch }));
        }
        assert_eq!(parse_format(&[0; 8]), None);
        assert_eq!(parse_format(&[]), None);
        // a Choice value (Enum of Int) takes its first value
        let mut w: Vec<u32> = vec![0, 15, 0x40003, 4];
        w.extend([0x10003, 0, 16 + 8, 19, 1, 0, 4, 4, 44_100, 48_000]);
        w[0] = (w.len() as u32 - 2) * 4;
        let bytes: Vec<u8> = w.iter().flat_map(|x| x.to_ne_bytes()).collect();
        assert_eq!(parse_format(&bytes).map(|f| f.rate), Some(44_100));
    }

    /// A fake PipeWire buffer through the process code: the samples land
    /// in `datas[0]`, and the chunk says how many (offset 0, stride one
    /// frame, size frames times stride). A chunk size of 0 plays nothing.
    #[test]
    fn a_fake_process_callback_fills_the_chunk() {
        let mut memory = vec![9.0f32; 1024 * 2];
        let mut chunk = SpaChunk { offset: 77, size: 0, stride: 0, flags: 5 };
        let mut data = SpaData { kind: 1, flags: 0, fd: -1, mapoffset: 0, maxsize: (memory.len() * 4) as u32, data: memory.as_mut_ptr().cast(), chunk: &mut chunk };
        let mut sb = SpaBuffer { n_metas: 0, n_datas: 1, metas: ptr::null_mut(), datas: &mut data };
        let mut pb = PwBuffer { buffer: &mut sb, user_data: ptr::null_mut(), size: 0, requested: 300, time: 0 };
        let calls = Arc::new(Mutex::new(Vec::new()));
        let seen = calls.clone();
        let mut cb = Cbk::Output(Box::new(move |out: &mut [f32], ch: usize, _: &CallbackInfo| {
            // a lock is fine in a test
            seen.lock().unwrap().push(out.len() / ch);
            out.fill(0.5);
        }));
        let status = StreamStatus::new_measured(true);
        let mut position = 0;
        // SAFETY: every pointer points into this test's stack and vector.
        let frames = unsafe { run_buffer(&mut pb, &mut cb, &mut position, 2, 128, &status) };
        assert_eq!(frames, 300, "the requested frames, not the whole buffer");
        assert_eq!(*calls.lock().unwrap(), vec![128, 128, 44], "cut into pieces of at most max_frames");
        assert_eq!(position, 300);
        assert_eq!((chunk.offset, chunk.stride, chunk.size, chunk.flags), (0, 8, 300 * 8, 0));
        assert!(memory[..600].iter().all(|&x| x == 0.5));
        assert!(memory[600..].iter().all(|&x| x == 9.0), "nothing past the frames is written");
        assert_eq!((status.callbacks(), status.frames(), status.take_peak()), (1, 300, 0.5));

        // no `requested`: the whole buffer, limited by maxsize
        pb.requested = 0;
        let frames = unsafe { run_buffer(&mut pb, &mut cb, &mut position, 2, 2048, &status) };
        assert_eq!(frames, 1024);
        assert_eq!(chunk.size, 1024 * 8);

        // a buffer with no data is left alone
        // SAFETY: `pb.buffer` points to `sb`.
        unsafe { (*pb.buffer).n_datas = 0 };
        assert_eq!(unsafe { run_buffer(&mut pb, &mut cb, &mut position, 2, 2048, &status) }, 0);
    }

    fn node(name: &str, dir: Direction, priority: i32) -> (u32, DeviceInfo, i32) {
        (0, DeviceInfo { id: DeviceId(name.into()), name: name.into(), direction: dir, is_default: false, channels: 2, sample_rates: Vec::new(), default_rate: 48_000, buffer_range: None, exclusive: false }, priority)
    }

    /// The nodes of the machine this was checked on: an HDMI sink comes
    /// first by name, but the default is what the metadata says.
    #[test]
    fn the_default_comes_from_the_metadata_not_the_list_order() {
        let list = [
            node("alsa_output.pci-0000_c5_00.1.hdmi-stereo-extra1", Direction::Output, 632),
            node("alsa_output.pci-0000_c5_00.6.analog-stereo", Direction::Output, 1009),
            node("alsa_output.usb-Razer.analog-stereo", Direction::Output, 1109),
            node("alsa_input.pci-0000_c5_00.6.analog-stereo", Direction::Input, 2009),
        ];
        let out = Direction::Output;
        let (d, why) = choose_default(&list, out, "alsa_output.pci-0000_c5_00.6.analog-stereo", "", true);
        assert_eq!(d.as_deref(), Some("alsa_output.pci-0000_c5_00.6.analog-stereo"));
        assert!(why.contains("default.audio.sink"), "{why}");
        // the metadata names a node that is gone: the configured key
        let (d, why) = choose_default(&list, out, "gone", "alsa_output.usb-Razer.analog-stereo", true);
        assert_eq!(d.as_deref(), Some("alsa_output.usb-Razer.analog-stereo"));
        assert!(why.contains("default.configured.audio.sink"), "{why}");
        // no metadata at all: the highest priority.session, never the first
        let (d, why) = choose_default(&list, out, "", "", false);
        assert_eq!(d.as_deref(), Some("alsa_output.usb-Razer.analog-stereo"));
        assert!(why.contains("priority.session"), "{why}");
        let (d, _) = choose_default(&list, Direction::Input, "", "", true);
        assert_eq!(d.as_deref(), Some("alsa_input.pci-0000_c5_00.6.analog-stereo"));
        assert_eq!(choose_default(&[], out, "x", "", true).0, None);
    }

    #[test]
    fn default_names_from_metadata() {
        assert_eq!(json_name(r#"{ "name": "alsa_output.pci-0000_00_1f.3.analog-stereo" }"#).as_deref(), Some("alsa_output.pci-0000_00_1f.3.analog-stereo"));
        assert_eq!(json_name("{}"), None);
    }
}
