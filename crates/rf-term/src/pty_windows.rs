//! Windows: ConPTY (`CreatePseudoConsole`, Windows 10 1809 and later).
//!
//! Two pipes connect us with the pseudo console: we write the program's
//! input (VT key sequences, which ConPTY turns into console input) into
//! one, and read its output (UTF-8 with VT sequences) from the other.
//!
//! The output pipe ends only when the pseudo console is closed, not when
//! the program exits. So a watcher thread waits for the process, keeps its
//! exit code and closes the console; the reader then sees the end.

use super::{Command, Size, find_program};
use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::os::windows::io::FromRawHandle;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

type Handle = *mut c_void;
type Hpcon = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct Coord {
    x: i16,
    y: i16,
}

#[repr(C)]
struct StartupInfoW {
    cb: u32,
    reserved: *mut u16,
    desktop: *mut u16,
    title: *mut u16,
    x: u32,
    y: u32,
    x_size: u32,
    y_size: u32,
    x_count_chars: u32,
    y_count_chars: u32,
    fill_attribute: u32,
    flags: u32,
    show_window: u16,
    cb_reserved2: u16,
    reserved2: *mut u8,
    std_input: Handle,
    std_output: Handle,
    std_error: Handle,
}

#[repr(C)]
struct StartupInfoExW {
    info: StartupInfoW,
    attribute_list: *mut c_void,
}

#[repr(C)]
struct ProcessInformation {
    process: Handle,
    thread: Handle,
    process_id: u32,
    thread_id: u32,
}

const PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE: usize = 0x0002_0016;
const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
const CREATE_UNICODE_ENVIRONMENT: u32 = 0x0000_0400;
const STARTF_USESTDHANDLES: u32 = 0x0000_0100;
const INFINITE: u32 = 0xFFFF_FFFF;
const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
/// `exit` holds this until the program ends.
const RUNNING: i64 = -1;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreatePipe(read: *mut Handle, write: *mut Handle, attributes: *mut c_void, size: u32) -> i32;
    fn CloseHandle(h: Handle) -> i32;
    fn CreatePseudoConsole(size: Coord, input: Handle, output: Handle, flags: u32, console: *mut Hpcon) -> i32;
    fn ResizePseudoConsole(console: Hpcon, size: Coord) -> i32;
    fn ClosePseudoConsole(console: Hpcon);
    fn InitializeProcThreadAttributeList(list: *mut c_void, count: u32, flags: u32, size: *mut usize) -> i32;
    fn UpdateProcThreadAttribute(
        list: *mut c_void,
        flags: u32,
        attribute: usize,
        value: *const c_void,
        size: usize,
        previous: *mut c_void,
        returned: *mut usize,
    ) -> i32;
    fn DeleteProcThreadAttributeList(list: *mut c_void);
    fn CreateProcessW(
        application: *const u16,
        command_line: *mut u16,
        process_attributes: *mut c_void,
        thread_attributes: *mut c_void,
        inherit_handles: i32,
        flags: u32,
        environment: *const c_void,
        directory: *const u16,
        startup: *const StartupInfoW,
        info: *mut ProcessInformation,
    ) -> i32;
    fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
    fn GetExitCodeProcess(h: Handle, code: *mut u32) -> i32;
}

/// The child: its id, the pseudo console (0 once closed) and its exit code.
pub struct Child {
    pid: u32,
    console: Arc<Mutex<usize>>,
    exit: Arc<AtomicI64>,
}

impl Child {
    pub fn pid(&self) -> i32 {
        self.pid as i32
    }
}

/// Close the console once. It is taken out under the lock and closed after,
/// because closing can wait until the reader has taken the last output.
fn close_console(console: &Mutex<usize>) {
    let pc = std::mem::take(&mut *console.lock().unwrap_or_else(|e| e.into_inner()));
    if pc != 0 {
        // SAFETY: a console we made; the take above makes this happen once.
        unsafe { ClosePseudoConsole(pc as Hpcon) };
    }
}

fn coord(size: Size) -> Coord {
    Coord { x: size.cols.clamp(1, i16::MAX as u16) as i16, y: size.rows.clamp(1, i16::MAX as u16) as i16 }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Add `arg` to a command line, quoted the way the C runtime and
/// `CommandLineToArgvW` read it back.
fn quote(arg: &str, out: &mut String) {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        out.push_str(arg);
        return;
    }
    out.push('"');
    let mut slashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => {
                slashes += 1;
                continue;
            }
            // backslashes before a quote are doubled, and the quote escaped
            '"' => out.extend(std::iter::repeat_n('\\', slashes * 2 + 1)),
            _ => out.extend(std::iter::repeat_n('\\', slashes)),
        }
        slashes = 0;
        out.push(c);
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
}

fn command_line(program: &str, args: &[String]) -> String {
    let mut line = String::new();
    quote(program, &mut line);
    for a in args {
        line.push(' ');
        quote(a, &mut line);
    }
    line
}

/// The inherited environment with `extra` added or replaced, as a
/// `CreateProcessW` block: `NAME=value` strings sorted by name, each ending
/// in a 0, then one more 0.
fn environment(extra: &[(String, String)]) -> Vec<u16> {
    let mut vars: Vec<(String, String)> =
        std::env::vars().filter(|(k, _)| !extra.iter().any(|(n, _)| n.eq_ignore_ascii_case(k))).collect();
    vars.extend(extra.iter().cloned());
    vars.sort_by_key(|(k, _)| k.to_uppercase());
    let mut block: Vec<u16> = vars.iter().flat_map(|(k, v)| format!("{k}={v}").encode_utf16().chain(Some(0)).collect::<Vec<_>>()).collect();
    block.push(0);
    block
}

/// The output handle, the input handle and the child.
pub fn spawn(cmd: &Command, size: Size) -> io::Result<(File, File, Child)> {
    let program = find_program(&cmd.program).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{} not found", cmd.program)))?;
    let mut line = wide(&command_line(&program.to_string_lossy(), &cmd.args));
    let env = environment(&cmd.env);
    let dir = (!cmd.dir.is_empty()).then(|| wide(&cmd.dir));

    // SAFETY: Win32 calls with handles we own and buffers that outlive them.
    unsafe {
        let (mut in_read, mut in_write, mut out_read, mut out_write): (Handle, Handle, Handle, Handle) =
            (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        if CreatePipe(&mut in_read, &mut in_write, std::ptr::null_mut(), 0) == 0 {
            return Err(io::Error::last_os_error());
        }
        // from here the files close our ends when dropped
        let input = File::from_raw_handle(in_write);
        if CreatePipe(&mut out_read, &mut out_write, std::ptr::null_mut(), 0) == 0 {
            let e = io::Error::last_os_error();
            CloseHandle(in_read);
            return Err(e);
        }
        let output = File::from_raw_handle(out_read);

        let mut pc: Hpcon = std::ptr::null_mut();
        let hr = CreatePseudoConsole(coord(size), in_read, out_write, 0, &mut pc);
        // the console has its own copies of these ends now
        CloseHandle(in_read);
        CloseHandle(out_write);
        if hr < 0 {
            return Err(io::Error::other(format!("CreatePseudoConsole failed (0x{:08X}); ConPTY needs Windows 10 1809 or later", hr as u32)));
        }
        let console = Arc::new(Mutex::new(pc as usize));

        // the attribute list that gives the new process the console
        let mut bytes = 0usize;
        InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut bytes);
        let mut list = vec![0u64; bytes.div_ceil(8)];
        let list_ptr = list.as_mut_ptr() as *mut c_void;
        if InitializeProcThreadAttributeList(list_ptr, 1, 0, &mut bytes) == 0 {
            let e = io::Error::last_os_error();
            close_console(&console);
            return Err(e);
        }
        if UpdateProcThreadAttribute(
            list_ptr,
            0,
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
            pc as *const c_void,
            size_of::<Hpcon>(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ) == 0
        {
            let e = io::Error::last_os_error();
            DeleteProcThreadAttributeList(list_ptr);
            close_console(&console);
            return Err(e);
        }

        let mut startup: StartupInfoExW = std::mem::zeroed();
        startup.info.cb = size_of::<StartupInfoExW>() as u32;
        // no standard handles of ours: a console app started from a console
        // (vterm in a terminal) would otherwise pass its own to the child,
        // and the child would write there instead of into the pseudo console
        startup.info.flags = STARTF_USESTDHANDLES;
        startup.info.std_input = INVALID_HANDLE_VALUE;
        startup.info.std_output = INVALID_HANDLE_VALUE;
        startup.info.std_error = INVALID_HANDLE_VALUE;
        startup.attribute_list = list_ptr;
        let mut info: ProcessInformation = std::mem::zeroed();
        let ok = CreateProcessW(
            std::ptr::null(),
            line.as_mut_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
            env.as_ptr() as *const c_void,
            dir.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
            &startup.info,
            &mut info,
        );
        DeleteProcThreadAttributeList(list_ptr);
        if ok == 0 {
            let e = io::Error::last_os_error();
            close_console(&console);
            return Err(e);
        }
        CloseHandle(info.thread);

        let exit = Arc::new(AtomicI64::new(RUNNING));
        let (watch_console, watch_exit, process) = (console.clone(), exit.clone(), info.process as usize);
        let watcher = std::thread::Builder::new().name("pty watcher".into()).spawn(move || watch(process as Handle, &watch_console, &watch_exit));
        if let Err(e) = watcher {
            close_console(&console);
            CloseHandle(info.process);
            return Err(e);
        }
        Ok((output, input, Child { pid: info.process_id, console, exit }))
    }
}

/// Wait for the process to end, keep its exit code and close the console:
/// the output pipe ends only then.
fn watch(process: Handle, console: &Mutex<usize>, exit: &AtomicI64) {
    let mut code = 0u32;
    // SAFETY: the process handle is ours alone, and closed once here.
    unsafe {
        WaitForSingleObject(process, INFINITE);
        GetExitCodeProcess(process, &mut code);
        CloseHandle(process);
    }
    exit.store(code as i64, Ordering::Release);
    close_console(console);
}

pub fn set_size(child: &Child, size: Size) -> io::Result<()> {
    let pc = child.console.lock().unwrap_or_else(|e| e.into_inner());
    if *pc == 0 {
        return Ok(());
    }
    // SAFETY: the console is open while we hold the lock.
    let hr = unsafe { ResizePseudoConsole(*pc as Hpcon, coord(size)) };
    if hr < 0 { Err(io::Error::other(format!("ResizePseudoConsole failed (0x{:08X})", hr as u32))) } else { Ok(()) }
}

pub fn try_wait(child: &Child) -> Option<i32> {
    let code = child.exit.load(Ordering::Acquire);
    (code != RUNNING).then_some(code as i32)
}

/// Closing the console ends the programs attached to it (they get
/// CTRL_CLOSE_EVENT), like a hang-up on Unix.
pub fn hang_up(child: &Child) {
    close_console(&child.console);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_lines_are_quoted_like_the_c_runtime_reads_them() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(command_line("cmd.exe", &args(&["/c", "echo hi"])), r#"cmd.exe /c "echo hi""#);
        assert_eq!(command_line(r"C:\Program Files\PowerShell\7\pwsh.exe", &[]), r#""C:\Program Files\PowerShell\7\pwsh.exe""#);
        assert_eq!(command_line("a", &args(&[r#"say "x""#, r"end\", ""])), r#"a "say \"x\"" end\ """#);
        assert_eq!(command_line("a", &args(&[r"dir with space\"])), r#"a "dir with space\\""#);
    }
}
