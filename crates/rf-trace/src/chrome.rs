//! Export to the Chrome trace event format (JSON), which Perfetto
//! (ui.perfetto.dev) and `chrome://tracing` open.
//!
//! - zones: complete events (`"ph":"X"`) with `ts` and `dur` in microseconds;
//! - counters: `"ph":"C"`; instant events: `"ph":"i"`; frame ends: global
//!   instant events called "frame";
//! - lane names: `thread_name` metadata. Each lane is one `tid`.

use crate::buffer::LaneKind;
use crate::collect::Capture;
use std::io::{self, Write};

fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
}

fn quoted(text: &str) -> String {
    let mut s = String::with_capacity(text.len() + 2);
    s.push('"');
    escape(text, &mut s);
    s.push('"');
    s
}

/// Microseconds with nanosecond digits.
fn micros(ns: u64) -> String {
    format!("{}.{:03}", ns / 1000, ns % 1000)
}

/// A number JSON can hold (no NaN or infinity).
fn number(v: f64) -> String {
    if v.is_finite() { format!("{v}") } else { "0".into() }
}

impl Capture {
    /// Write the capture as Chrome trace event JSON.
    pub fn write_chrome_json(&self, out: &mut impl Write) -> io::Result<()> {
        write!(out, "{{\"displayTimeUnit\":\"ms\",\"traceEvents\":[")?;
        write!(out, "\n{{\"ph\":\"M\",\"pid\":1,\"name\":\"process_name\",\"args\":{{\"name\":\"renderfi\"}}}}")?;
        for (i, thread) in self.threads.iter().enumerate() {
            let tid = i + 1;
            let name = match thread.kind {
                LaneKind::Thread => thread.name.clone(),
                LaneKind::Gpu => format!("{} (GPU)", thread.name),
                LaneKind::Tool => format!("{} (tool)", thread.name),
                LaneKind::GpuTool => format!("{} (tool, GPU)", thread.name),
            };
            write!(out, ",\n{{\"ph\":\"M\",\"pid\":1,\"tid\":{tid},\"name\":\"thread_name\",\"args\":{{\"name\":{}}}}}", quoted(&name))?;
            write!(out, ",\n{{\"ph\":\"M\",\"pid\":1,\"tid\":{tid},\"name\":\"thread_sort_index\",\"args\":{{\"sort_index\":{tid}}}}}")?;
            for zone in thread.rows.iter().flatten() {
                let name = quoted(self.name(zone.name));
                write!(out, ",\n{{\"ph\":\"X\",\"pid\":1,\"tid\":{tid},\"name\":{name},\"ts\":{},\"dur\":{}}}", micros(zone.start), micros(zone.duration()))?;
            }
        }
        for track in &self.counters {
            let name = quoted(self.name(track.name));
            for &(time, value) in &track.samples {
                write!(out, ",\n{{\"ph\":\"C\",\"pid\":1,\"name\":{name},\"ts\":{},\"args\":{{\"value\":{}}}}}", micros(time), number(value))?;
            }
        }
        for e in &self.events {
            let (name, tid) = (quoted(self.name(e.name)), e.thread + 1);
            write!(out, ",\n{{\"ph\":\"i\",\"pid\":1,\"tid\":{tid},\"name\":{name},\"ts\":{},\"s\":\"t\",\"args\":{{\"value\":{}}}}}", micros(e.time), number(e.value))?;
        }
        let tid = self.frame_thread.map_or(1, |t| t + 1);
        for f in &self.frames {
            write!(out, ",\n{{\"ph\":\"i\",\"pid\":1,\"tid\":{tid},\"name\":\"frame\",\"ts\":{},\"s\":\"g\",\"args\":{{\"index\":{}}}}}", micros(f.end), f.index)?;
        }
        writeln!(out, "\n]}}")
    }

    /// The capture as Chrome trace event JSON.
    pub fn to_chrome_json(&self) -> String {
        let mut out = Vec::new();
        self.write_chrome_json(&mut out).expect("writing to memory cannot fail");
        String::from_utf8(out).expect("the writer makes UTF-8")
    }

    /// Write the Chrome trace event JSON to a file.
    pub fn export_chrome_json(&self, path: impl AsRef<std::path::Path>) -> io::Result<()> {
        let mut out = io::BufWriter::new(std::fs::File::create(path)?);
        self.write_chrome_json(&mut out)?;
        out.flush()
    }
}
