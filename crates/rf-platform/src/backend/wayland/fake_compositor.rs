//! A fake Wayland compositor on one end of a socket pair, for tests of the
//! event loop under load. No display server is needed, only
//! libwayland-client and libxkbcommon (the tests do nothing without them).
//!
//! The compositor speaks just enough of the protocol for one window: the
//! registry with four globals, `sync`, a seat with a pointer, a keyboard
//! and a touch screen, and the configure of a toplevel. A test then tells it what to
//! send (input, pings) and when to stop reading the client's requests.
//! It writes with blocking calls: when the client does not read, the
//! compositor waits, as a real one whose queue to the client is full.

use std::collections::HashMap;
use std::ffi::{c_int, c_void};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use rf_util::time::Instant;

use super::super::linux_sys::ShmMap;
use super::protocol as p;
use super::{BackendImpl, WaylandBackend};
use crate::{Event, Key, WindowDesc, WindowId};

unsafe extern "C" {
    fn sendmsg(fd: c_int, msg: *const MsgHdr, flags: c_int) -> isize;
    fn setsockopt(fd: c_int, level: c_int, name: c_int, value: *const c_void, len: u32) -> c_int;
}

#[repr(C)]
struct IoVec {
    base: *const c_void,
    len: usize,
}

#[repr(C)]
struct MsgHdr {
    name: *mut c_void,
    name_len: u32,
    iov: *const IoVec,
    iov_len: usize,
    control: *mut c_void,
    control_len: usize,
    flags: c_int,
}

const SOL_SOCKET: c_int = 1;
const SCM_RIGHTS: c_int = 1;
const SO_SNDBUF: c_int = 7;
const SO_RCVBUF: c_int = 8;

/// Evdev codes of the keys the tests press.
pub const ESCAPE: u32 = 1;

/// A keymap with Escape and Tab: enough for the tests, and no include
/// files, so it does not need the xkb data of the machine.
const KEYMAP: &str = r#"xkb_keymap {
xkb_keycodes "t" { minimum = 8; maximum = 255; <ESC> = 9; <TAB> = 23; };
xkb_types "t" { type "ONE_LEVEL" { modifiers = none; level_name[Level1] = "Any"; }; };
xkb_compat "t" { };
xkb_symbols "t" { key <ESC> { [ Escape ] }; key <TAB> { [ Tab ] }; };
};
"#;

/// What a test tells the compositor to do.
pub enum Command {
    /// Keyboard and pointer focus on the window (once), then `moves`
    /// pointer motions (each with its `frame`), then the key `key`
    /// pressed and let go, then `xdg_wm_base.ping(serial)`. Sent in one
    /// go with blocking writes: while the client does not read, this
    /// waits, and the compositor reads nothing meanwhile.
    Input { moves: usize, key: u32, ping: u32 },
    /// Stop or start reading the client's requests.
    Reading(bool),
    /// A configure of the toplevel with these states (the values of
    /// `xdg_toplevel.state`: 1 maximized, 2 fullscreen, 4 activated, 9
    /// suspended).
    Configure(Vec<u32>),
    /// These `wl_touch` events on the window, in one write.
    Touch(Vec<TouchStep>),
}

/// One `wl_touch` event of [`Command::Touch`]. Positions are surface
/// coordinates.
pub enum TouchStep {
    Down { id: i32, x: f64, y: f64 },
    Motion { id: i32, x: f64, y: f64 },
    Up { id: i32 },
    Frame,
    Cancel,
}

/// A request the compositor got: its interface, opcode, and its first
/// `u` or `i` argument (0 when it has none).
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub interface: &'static str,
    pub opcode: u32,
    pub first: u32,
}

pub struct FakeCompositor {
    commands: Sender<Command>,
    pub requests: Arc<Mutex<Vec<Request>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl FakeCompositor {
    /// Starts the compositor and connects a client to it. `small_buffers`:
    /// both directions of the socket hold only a few KB, so a client or a
    /// compositor that does not read fills them quickly. `None` when
    /// libwayland-client or libxkbcommon is not installed.
    pub fn start(small_buffers: bool) -> Option<(FakeCompositor, WaylandBackend)> {
        let (client, server) = UnixStream::pair().ok()?;
        if small_buffers {
            for (fd, opt) in [(client.as_raw_fd(), SO_SNDBUF), (client.as_raw_fd(), SO_RCVBUF), (server.as_raw_fd(), SO_SNDBUF), (server.as_raw_fd(), SO_RCVBUF)] {
                let size: c_int = 4096;
                // SAFETY: a valid socket and a 4-byte value.
                unsafe { setsockopt(fd, SOL_SOCKET, opt, (&size as *const c_int).cast(), 4) };
            }
        }
        let (commands, inbox) = channel();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let mut state = Server::new(server, inbox, requests.clone(), stop.clone()).ok()?;
        let thread = std::thread::spawn(move || state.run());
        let mut fake = FakeCompositor { commands, requests, stop, thread: Some(thread) };
        match WaylandBackend::connect_fd(OwnedFd::from(client)) {
            Ok(backend) => Some((fake, backend)),
            Err(e) => {
                eprintln!("fake compositor: no client ({e}): test skipped");
                fake.finish();
                None
            }
        }
    }

    pub fn send(&self, command: Command) {
        self.commands.send(command).expect("the fake compositor stopped");
    }

    /// The requests of `interface` with `opcode` so far.
    pub fn count(&self, interface: &str, opcode: u32) -> usize {
        self.requests.lock().unwrap().iter().filter(|r| r.interface == interface && r.opcode == opcode).count()
    }

    /// True when the client answered the ping `serial`.
    pub fn ponged(&self, serial: u32) -> bool {
        let pong = Request { interface: "xdg_wm_base", opcode: p::xdg_wm_base::REQ_PONG, first: serial };
        self.requests.lock().unwrap().contains(&pong)
    }

    fn finish(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for FakeCompositor {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Opens a window on the fake compositor and waits for its configure.
pub fn open_window(backend: &mut WaylandBackend) -> Box<dyn crate::backend::WindowImpl> {
    let desc = WindowDesc { title: "test".into(), width: 320, height: 200, ..Default::default() };
    backend.create_window(WindowId(1), &desc).expect("the fake compositor configures the window")
}

/// The compositor's side.
struct Server {
    sock: UnixStream,
    inbox: Receiver<Command>,
    requests: Arc<Mutex<Vec<Request>>>,
    stop: Arc<AtomicBool>,
    /// Object id -> interface name.
    objects: HashMap<u32, &'static str>,
    input: Vec<u8>,
    reading: bool,
    serial: u32,
    surface: u32,
    pointer: u32,
    keyboard: u32,
    touch: u32,
    wm_base: u32,
    focused: bool,
    /// The first configure was sent.
    configured: bool,
}

/// One argument of an event.
enum A<'a> {
    U(u32),
    I(i32),
    F(f64),
    S(&'a str),
    Arr(&'a [u8]),
}

const GLOBALS: [(&str, u32); 4] = [("wl_compositor", 6), ("wl_shm", 1), ("xdg_wm_base", 6), ("wl_seat", 7)];

impl Server {
    fn new(sock: UnixStream, inbox: Receiver<Command>, requests: Arc<Mutex<Vec<Request>>>, stop: Arc<AtomicBool>) -> std::io::Result<Server> {
        sock.set_read_timeout(Some(Duration::from_millis(5)))?;
        // a client that stopped reading must not hold the test for ever
        sock.set_write_timeout(Some(Duration::from_secs(20)))?;
        Ok(Server {
            sock,
            inbox,
            requests,
            stop,
            objects: HashMap::from([(1, "wl_display")]),
            input: Vec::new(),
            reading: true,
            serial: 100,
            surface: 0,
            pointer: 0,
            keyboard: 0,
            touch: 0,
            wm_base: 0,
            focused: false,
            configured: false,
        })
    }

    fn run(&mut self) {
        let mut buf = vec![0u8; 64 * 1024];
        while !self.stop.load(Ordering::Acquire) {
            while let Ok(command) = self.inbox.try_recv() {
                if self.command(command).is_err() {
                    return;
                }
            }
            if !self.reading {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            match self.sock.read(&mut buf) {
                Ok(0) => return,
                Ok(n) => {
                    self.input.extend_from_slice(&buf[..n]);
                    if self.handle_requests().is_err() {
                        return;
                    }
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
                Err(_) => return,
            }
        }
    }

    fn next_serial(&mut self) -> u32 {
        self.serial += 1;
        self.serial
    }

    fn command(&mut self, command: Command) -> std::io::Result<()> {
        match command {
            Command::Reading(on) => self.reading = on,
            Command::Configure(states) => {
                let bytes: Vec<u8> = states.iter().flat_map(|s| s.to_ne_bytes()).collect();
                self.configure(&bytes)?;
            }
            Command::Touch(steps) => {
                let mut out = Vec::new();
                for step in steps {
                    match step {
                        TouchStep::Down { id, x, y } => {
                            let s = self.next_serial();
                            encode(&mut out, self.touch, p::wl_touch::EV_DOWN, &[A::U(s), A::U(0), A::U(self.surface), A::I(id), A::F(x), A::F(y)]);
                        }
                        TouchStep::Motion { id, x, y } => encode(&mut out, self.touch, p::wl_touch::EV_MOTION, &[A::U(0), A::I(id), A::F(x), A::F(y)]),
                        TouchStep::Up { id } => {
                            let s = self.next_serial();
                            encode(&mut out, self.touch, p::wl_touch::EV_UP, &[A::U(s), A::U(0), A::I(id)]);
                        }
                        TouchStep::Frame => encode(&mut out, self.touch, p::wl_touch::EV_FRAME, &[]),
                        TouchStep::Cancel => encode(&mut out, self.touch, p::wl_touch::EV_CANCEL, &[]),
                    }
                }
                self.sock.write_all(&out)?;
            }
            Command::Input { moves, key, ping } => {
                // all events in one buffer, written with one blocking call
                let mut out = Vec::new();
                if !self.focused {
                    self.focused = true;
                    let s = self.next_serial();
                    encode(&mut out, self.keyboard, p::wl_keyboard::EV_ENTER, &[A::U(s), A::U(self.surface), A::Arr(&[])]);
                    let s = self.next_serial();
                    encode(&mut out, self.pointer, p::wl_pointer::EV_ENTER, &[A::U(s), A::U(self.surface), A::F(10.0), A::F(10.0)]);
                    encode(&mut out, self.pointer, p::wl_pointer::EV_FRAME, &[]);
                }
                for i in 0..moves {
                    let x = (i % 300) as f64 + 0.5;
                    encode(&mut out, self.pointer, p::wl_pointer::EV_MOTION, &[A::U(i as u32), A::F(x), A::F(20.0)]);
                    encode(&mut out, self.pointer, p::wl_pointer::EV_FRAME, &[]);
                }
                for state in [1, 0] {
                    let s = self.next_serial();
                    encode(&mut out, self.keyboard, p::wl_keyboard::EV_KEY, &[A::U(s), A::U(0), A::U(key), A::U(state)]);
                }
                encode(&mut out, self.wm_base, p::xdg_wm_base::EV_PING, &[A::U(ping)]);
                self.sock.write_all(&out)?;
            }
        }
        Ok(())
    }

    /// Handles the complete requests in `input`.
    fn handle_requests(&mut self) -> std::io::Result<()> {
        let mut at = 0;
        while self.input.len() - at >= 8 {
            let object = u32::from_ne_bytes(self.input[at..at + 4].try_into().unwrap());
            let word = u32::from_ne_bytes(self.input[at + 4..at + 8].try_into().unwrap());
            let (size, opcode) = ((word >> 16) as usize, word & 0xffff);
            if size < 8 || self.input.len() - at < size {
                break;
            }
            let body: Vec<u8> = self.input[at + 8..at + size].to_vec();
            at += size;
            self.request(object, opcode, &body)?;
        }
        self.input.drain(..at);
        Ok(())
    }

    fn request(&mut self, object: u32, opcode: u32, body: &[u8]) -> std::io::Result<()> {
        let word = |i: usize| body.get(i * 4..i * 4 + 4).map_or(0, |b| u32::from_ne_bytes(b.try_into().unwrap()));
        let interface = self.objects.get(&object).copied().unwrap_or("?");
        self.requests.lock().unwrap().push(Request { interface, opcode, first: word(0) });
        match (interface, opcode) {
            ("wl_display", p::wl_display::REQ_GET_REGISTRY) => {
                let registry = word(0);
                self.objects.insert(registry, "wl_registry");
                for (name, (iface, version)) in GLOBALS.iter().enumerate() {
                    self.event(registry, p::wl_registry::EV_GLOBAL, &[A::U(name as u32 + 1), A::S(iface), A::U(*version)])?;
                }
            }
            ("wl_display", p::wl_display::REQ_SYNC) => {
                let callback = word(0);
                self.event(callback, p::wl_callback::EV_DONE, &[A::U(0)])?;
                self.event(1, p::wl_display::EV_DELETE_ID, &[A::U(callback)])?;
            }
            ("wl_registry", p::wl_registry::REQ_BIND) => {
                // name, interface (length, text padded to 4), version, id
                let name = word(0) as usize;
                let len = word(1) as usize;
                let id = word(2 + len.div_ceil(4) + 1);
                let Some((iface, _)) = GLOBALS.get(name.wrapping_sub(1)) else { return Ok(()) };
                self.objects.insert(id, iface);
                match *iface {
                    // pointer, keyboard and touch
                    "wl_seat" => self.event(id, p::wl_seat::EV_CAPABILITIES, &[A::U(7)])?,
                    "xdg_wm_base" => self.wm_base = id,
                    _ => {}
                }
            }
            ("wl_compositor", p::wl_compositor::REQ_CREATE_SURFACE) => {
                self.surface = word(0);
                self.objects.insert(word(0), "wl_surface");
            }
            ("xdg_wm_base", p::xdg_wm_base::REQ_GET_XDG_SURFACE) => {
                self.objects.insert(word(0), "xdg_surface");
            }
            ("xdg_surface", p::xdg_surface::REQ_GET_TOPLEVEL) => {
                self.objects.insert(word(0), "xdg_toplevel");
            }
            ("wl_seat", p::wl_seat::REQ_GET_POINTER) => {
                self.pointer = word(0);
                self.objects.insert(word(0), "wl_pointer");
            }
            ("wl_seat", p::wl_seat::REQ_GET_TOUCH) => {
                self.touch = word(0);
                self.objects.insert(word(0), "wl_touch");
            }
            ("wl_seat", p::wl_seat::REQ_GET_KEYBOARD) => {
                self.keyboard = word(0);
                self.objects.insert(word(0), "wl_keyboard");
                self.send_keymap()?;
                self.event(self.keyboard, p::wl_keyboard::EV_REPEAT_INFO, &[A::I(25), A::I(600)])?;
            }
            ("wl_surface", p::wl_surface::REQ_COMMIT) if object == self.surface && !self.focused && !self.configured => {
                // the first commit: configure the window
                self.configured = true;
                self.configure(&[])?;
            }
            _ => {}
        }
        Ok(())
    }

    /// A configure of the one toplevel with `states` (u32s).
    fn configure(&mut self, states: &[u8]) -> std::io::Result<()> {
        let toplevel = self.objects.iter().find(|(_, i)| **i == "xdg_toplevel").map(|(id, _)| *id).unwrap_or(0);
        let xdg = self.objects.iter().find(|(_, i)| **i == "xdg_surface").map(|(id, _)| *id).unwrap_or(0);
        self.event(toplevel, p::xdg_toplevel::EV_CONFIGURE, &[A::I(320), A::I(200), A::Arr(states)])?;
        let s = self.next_serial();
        self.event(xdg, p::xdg_surface::EV_CONFIGURE, &[A::U(s)])
    }

    fn event(&mut self, object: u32, opcode: u32, args: &[A]) -> std::io::Result<()> {
        let mut out = Vec::new();
        encode(&mut out, object, opcode, args);
        self.sock.write_all(&out)
    }

    /// `wl_keyboard.keymap`: the keymap in a memfd, sent with the message.
    fn send_keymap(&mut self) -> std::io::Result<()> {
        let size = KEYMAP.len() + 1;
        let (map, fd) = ShmMap::new(size).map_err(|e| std::io::Error::other(e.0))?;
        // SAFETY: the map is `size` bytes long.
        unsafe { std::ptr::copy_nonoverlapping(KEYMAP.as_ptr(), map.as_mut_ptr(), KEYMAP.len()) };
        let mut out = Vec::new();
        encode(&mut out, self.keyboard, p::wl_keyboard::EV_KEYMAP, &[A::U(1), A::U(size as u32)]);
        let iov = IoVec { base: out.as_ptr().cast(), len: out.len() };
        // one cmsghdr (len, level, type) and one fd, padded to 8 bytes
        let mut control = [0u64; 3];
        // SAFETY: `control` is 24 bytes: a 16-byte header and the fd.
        unsafe {
            let base = control.as_mut_ptr().cast::<u8>();
            base.cast::<usize>().write(20);
            base.add(8).cast::<c_int>().write(SOL_SOCKET);
            base.add(12).cast::<c_int>().write(SCM_RIGHTS);
            base.add(16).cast::<c_int>().write(fd.as_raw_fd());
        }
        let msg = MsgHdr { name: std::ptr::null_mut(), name_len: 0, iov: &iov, iov_len: 1, control: control.as_mut_ptr().cast(), control_len: 24, flags: 0 };
        // SAFETY: all pointers are valid for the call. The kernel dups the fd.
        let n = unsafe { sendmsg(self.sock.as_raw_fd(), &msg, 0) };
        if n != out.len() as isize {
            return Err(std::io::Error::other("sendmsg"));
        }
        Ok(())
    }
}

/// Appends one event. The fd of `keymap` is not an argument on the wire.
fn encode(out: &mut Vec<u8>, object: u32, opcode: u32, args: &[A]) {
    let start = out.len();
    out.extend_from_slice(&object.to_ne_bytes());
    out.extend_from_slice(&0u32.to_ne_bytes());
    let blob = |out: &mut Vec<u8>, bytes: &[u8], len: usize| {
        out.extend_from_slice(&(len as u32).to_ne_bytes());
        out.extend_from_slice(bytes);
        out.resize(out.len() + (4 - bytes.len() % 4) % 4, 0);
    };
    for a in args {
        match a {
            A::U(v) => out.extend_from_slice(&v.to_ne_bytes()),
            A::I(v) => out.extend_from_slice(&v.to_ne_bytes()),
            A::F(v) => out.extend_from_slice(&((v * 256.0) as i32).to_ne_bytes()),
            A::S(s) => {
                let mut bytes = s.as_bytes().to_vec();
                bytes.push(0);
                blob(out, &bytes, bytes.len());
            }
            A::Arr(bytes) => blob(out, bytes, bytes.len()),
        }
    }
    let size = (out.len() - start) as u32;
    out[start + 4..start + 8].copy_from_slice(&((size << 16) | opcode).to_ne_bytes());
}

/// Calls `wait_events` until `done` says the events so far are enough, or
/// `limit` passes. Returns all events and the number of calls.
pub fn wait_until(backend: &mut WaylandBackend, limit: Duration, mut done: impl FnMut(&[Event]) -> bool) -> (Vec<Event>, usize) {
    let start = Instant::now();
    let mut all = Vec::new();
    let mut calls = 0;
    while !done(&all) && start.elapsed() < limit {
        all.extend(backend.wait_events(Some(Duration::from_millis(20))));
        calls += 1;
    }
    (all, calls)
}

pub fn has_key(events: &[Event], key: Key) -> bool {
    events.iter().any(|e| matches!(e, Event::Key { key: k, pressed: true, .. } if *k == key))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moves(events: &[Event]) -> usize {
        events.iter().filter(|e| matches!(e, Event::PointerMoved { .. })).count()
    }

    /// A mouse that reports thousands of times between two frames: the
    /// motion is merged (one event per read of the socket, not one per
    /// report), and the key behind it comes through.
    #[test]
    fn a_flood_of_motion_is_merged_and_the_key_behind_it_comes() {
        let Some((fake, mut backend)) = FakeCompositor::start(false) else { return };
        let _window = open_window(&mut backend);
        let n = 20_000;
        fake.send(Command::Input { moves: n, key: ESCAPE, ping: 7 });
        let (events, _) = wait_until(&mut backend, Duration::from_secs(10), |e| has_key(e, Key::Escape));
        assert!(has_key(&events, Key::Escape), "Escape never came: {} events", events.len());
        let m = moves(&events);
        assert!(m >= 1 && m < n / 20, "{m} motion events for {n} reports");
        // the last position is the last one sent
        let last = events.iter().rev().find_map(|e| match e {
            Event::PointerMoved { x, .. } => Some(*x),
            _ => None,
        });
        assert_eq!(last, Some(((n - 1) % 300) as f32 + 0.5));
        let (_, _) = wait_until(&mut backend, Duration::from_secs(5), |_| fake.ponged(7));
        assert!(fake.ponged(7), "the ping got no answer");
    }

    /// The compositor fills our receive buffer and reads nothing of ours
    /// until we read, while our requests fill the send buffer. A client
    /// that only waited until it may write would wait for ever (and the
    /// compositor with it). Ours reads meanwhile, so both go on.
    #[test]
    fn a_full_socket_both_ways_does_not_lock_up() {
        let Some((fake, mut backend)) = FakeCompositor::start(true) else { return };
        let mut window = open_window(&mut backend);
        fake.send(Command::Reading(false));
        // ~40 KB of requests into a 4 KB socket that nobody reads
        let titles = 40;
        for i in 0..titles {
            window.set_title(&format!("{i:04}{}", "x".repeat(1000)));
        }
        // ~600 KB of events: the compositor's write blocks until we read
        fake.send(Command::Input { moves: 20_000, key: ESCAPE, ping: 9 });
        // ...and only after that write it reads again
        fake.send(Command::Reading(true));
        let start = Instant::now();
        let (events, _) = wait_until(&mut backend, Duration::from_secs(10), |e| has_key(e, Key::Escape));
        assert!(has_key(&events, Key::Escape), "no Escape after {:?}", start.elapsed());
        wait_until(&mut backend, Duration::from_secs(10), |_| fake.ponged(9) && fake.count("xdg_toplevel", p::xdg_toplevel::REQ_SET_TITLE) > titles);
        assert!(fake.ponged(9), "the ping got no answer");
        // all titles arrived (one more: the title of the new window)
        assert_eq!(fake.count("xdg_toplevel", p::xdg_toplevel::REQ_SET_TITLE), titles + 1);
    }

    /// An app that always has events (it injects some every turn, or a
    /// timer fires each time) still reads the socket in every
    /// `wait_events`: pings are answered and input comes in.
    /// The `suspended` state (xdg-shell 6) hides the window, and a
    /// configure without it shows it again; `maximized` is followed.
    #[test]
    fn the_suspended_state_hides_the_window() {
        use crate::Lifecycle;
        let Some((fake, mut backend)) = FakeCompositor::start(false) else { return };
        let window = open_window(&mut backend);
        let lifecycle = |events: &[Event]| events.iter().filter_map(|e| match e {
            Event::Lifecycle { window, change } => Some((*window, *change)),
            _ => None,
        }).collect::<Vec<_>>();
        fake.send(Command::Configure(vec![9]));
        let (events, _) = wait_until(&mut backend, Duration::from_secs(5), |e| !lifecycle(e).is_empty());
        assert_eq!(lifecycle(&events), [(WindowId(1), Lifecycle::Hidden)]);
        fake.send(Command::Configure(vec![1, 4]));
        let (events, _) = wait_until(&mut backend, Duration::from_secs(5), |e| !lifecycle(e).is_empty());
        assert_eq!(lifecycle(&events), [(WindowId(1), Lifecycle::Shown)]);
        assert!(window.is_maximized());
    }

    /// The fingers of `events`: (phase, id, x, y).
    fn fingers(events: &[Event]) -> Vec<(crate::PointerPhase, u32, f32, f32)> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::Pointer { window, x, y, phase, kind: crate::PointerKind::Touch, id, button: crate::MouseButton::Left, .. } => {
                    assert_eq!(*window, WindowId(1));
                    Some((*phase, *id, *x, *y))
                }
                Event::Pointer { .. } => panic!("not a finger: {e:?}"),
                _ => None,
            })
            .collect()
    }

    /// Two fingers on a touch screen: each with its own id (the
    /// protocol's id plus 1), in surface coordinates; an up without a
    /// position ends where the finger last was; the moves of a finger
    /// that the app did not read yet merge.
    #[test]
    fn two_fingers_come_with_their_ids_and_positions() {
        use crate::PointerPhase as P;
        use TouchStep::*;
        let Some((fake, mut backend)) = FakeCompositor::start(false) else { return };
        let _window = open_window(&mut backend);
        wait_until(&mut backend, Duration::from_secs(5), |_| fake.count("wl_seat", p::wl_seat::REQ_GET_TOUCH) == 1);
        assert_eq!(fake.count("wl_seat", p::wl_seat::REQ_GET_TOUCH), 1, "no wl_touch asked for");
        let mut steps = vec![Down { id: 0, x: 10.5, y: 20.25 }, Frame, Down { id: 3, x: 100.0, y: 50.0 }, Frame];
        for i in 1..=50 {
            steps.extend([Motion { id: 0, x: 10.5 + i as f64, y: 20.25 }, Motion { id: 3, x: 100.0, y: 50.0 + i as f64 }, Frame]);
        }
        steps.extend([Up { id: 3 }, Frame, Up { id: 0 }, Frame]);
        fake.send(Command::Touch(steps));
        let (events, _) = wait_until(&mut backend, Duration::from_secs(5), |e| fingers(e).iter().filter(|f| f.0 == P::Up).count() == 2);
        let got = fingers(&events);
        assert_eq!(got.first(), Some(&(P::Down, 1, 10.5, 20.25)));
        assert_eq!(got.get(1), Some(&(P::Down, 4, 100.0, 50.0)));
        assert_eq!(&got[got.len() - 2..], [(P::Up, 4, 100.0, 100.0), (P::Up, 1, 60.5, 20.25)]);
        // the last move of each finger is the last one sent, and moves merged
        let last_move = |id| got.iter().rev().find(|f| f.0 == P::Moved && f.1 == id).copied();
        assert_eq!(last_move(1), Some((P::Moved, 1, 60.5, 20.25)));
        assert_eq!(last_move(4), Some((P::Moved, 4, 100.0, 100.0)));
        assert!(got.len() < 2 + 100 + 2, "{} finger events for 100 moves: not merged", got.len());
    }

    /// `cancel`: the compositor took the touches, every finger ends.
    #[test]
    fn a_cancel_ends_every_finger() {
        use crate::PointerPhase as P;
        use TouchStep::*;
        let Some((fake, mut backend)) = FakeCompositor::start(false) else { return };
        let _window = open_window(&mut backend);
        wait_until(&mut backend, Duration::from_secs(5), |_| fake.count("wl_seat", p::wl_seat::REQ_GET_TOUCH) == 1);
        fake.send(Command::Touch(vec![
            Down { id: 1, x: 1.0, y: 2.0 },
            Down { id: 2, x: 3.0, y: 4.0 },
            Frame,
            Motion { id: 2, x: 5.0, y: 6.0 },
            Frame,
            Cancel,
            // an up after the cancel says nothing
            Up { id: 1 },
            Frame,
        ]));
        let (events, _) = wait_until(&mut backend, Duration::from_secs(5), |e| fingers(e).iter().filter(|f| f.0 == P::Cancelled).count() == 2);
        let (more, _) = wait_until(&mut backend, Duration::from_millis(100), |_| false);
        let mut got = fingers(&events);
        got.extend(fingers(&more));
        assert_eq!(got, [(P::Down, 2, 1.0, 2.0), (P::Down, 3, 3.0, 4.0), (P::Moved, 3, 5.0, 6.0), (P::Cancelled, 2, 1.0, 2.0), (P::Cancelled, 3, 5.0, 6.0)]);
    }

    #[test]
    fn events_made_by_the_app_do_not_stop_the_reading() {
        let Some((fake, mut backend)) = FakeCompositor::start(false) else { return };
        let _window = open_window(&mut backend);
        fake.send(Command::Input { moves: 10, key: ESCAPE, ping: 11 });
        let mut got_key = false;
        for _ in 0..500 {
            backend.inject(Event::RedrawRequested { window: WindowId(1) });
            let events = backend.wait_events(Some(Duration::from_millis(5)));
            got_key |= has_key(&events, Key::Escape);
            if got_key && fake.ponged(11) {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(got_key, "Escape stayed in the socket");
        assert!(fake.ponged(11), "the ping stayed in the socket");
    }
}
