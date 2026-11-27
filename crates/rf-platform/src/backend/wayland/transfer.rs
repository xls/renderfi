//! Clipboard and drag and drop data that moves through a pipe, without
//! blocking the event loop. `wait_events` polls the pipe together with the
//! display socket and calls [`Transfer::step`] when it can move data.

use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use rf_util::time::Instant;

use crate::backend::clipboard::{Answer, PASTE_TIMEOUT};
use crate::backend::linux_sys::{POLLIN, POLLOUT, PollFd, set_nonblocking};
use crate::{Error, Event};

enum Dir {
    /// We paste or take a drop: read until the other app closes the pipe.
    /// `answer` is `None` once it is used.
    Read { buf: Vec<u8>, answer: Option<Answer> },
    /// Another app pastes our text: write it all, then close.
    Write { data: Vec<u8>, pos: usize },
}

pub struct Transfer {
    file: File,
    deadline: Instant,
    dir: Dir,
}

/// What [`Transfer::step`] did.
#[derive(Debug, PartialEq)]
pub enum Step {
    /// More data to move later.
    Busy,
    /// Finished (or failed). A read gives the event for the app.
    Done(Option<Event>),
}

impl Transfer {
    /// Reads from `fd`; `answer` makes the event at the end.
    pub fn read(fd: OwnedFd, answer: Answer) -> Result<Transfer, Error> {
        Transfer::new(fd, Dir::Read { buf: Vec::new(), answer: Some(answer) })
    }

    /// Writes `data` into `fd`.
    pub fn write(fd: OwnedFd, data: Vec<u8>) -> Result<Transfer, Error> {
        Transfer::new(fd, Dir::Write { data, pos: 0 })
    }

    fn new(fd: OwnedFd, dir: Dir) -> Result<Transfer, Error> {
        set_nonblocking(&fd)?;
        Ok(Transfer { file: File::from(fd), deadline: Instant::now() + PASTE_TIMEOUT, dir })
    }

    /// The entry for `poll`.
    pub fn poll_fd(&self) -> PollFd {
        let events = if matches!(self.dir, Dir::Read { .. }) { POLLIN } else { POLLOUT };
        PollFd { fd: self.file.as_raw_fd(), events, revents: 0 }
    }

    /// The transfer gives up at this time.
    pub fn deadline(&self) -> Instant {
        self.deadline
    }

    /// Moves as much data as the pipe takes now. Never waits.
    pub fn step(&mut self, now: Instant) -> Step {
        let timed_out = now >= self.deadline;
        match &mut self.dir {
            Dir::Read { buf, answer } => {
                // read_to_end keeps what it read when it stops with an error.
                let ok = match self.file.read_to_end(buf) {
                    Ok(_) => true,
                    Err(e) if e.kind() == ErrorKind::WouldBlock && !timed_out => return Step::Busy,
                    Err(_) => false,
                };
                let bytes = ok.then(|| std::mem::take(buf));
                Step::Done(answer.take().map(|a| a.event(bytes)))
            }
            Dir::Write { data, pos } => {
                while *pos < data.len() {
                    match self.file.write(&data[*pos..]) {
                        Ok(0) => break,
                        Ok(n) => *pos += n,
                        Err(e) if e.kind() == ErrorKind::Interrupted => {}
                        Err(e) if e.kind() == ErrorKind::WouldBlock && !timed_out => return Step::Busy,
                        // The reader went away (EPIPE) or timed out.
                        Err(_) => break,
                    }
                }
                Step::Done(None)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::clipboard::TextFormat;
    use crate::{DataItem, DragAction, WindowId};
    use std::time::Duration;

    const W: WindowId = WindowId(3);

    fn clip(text: Option<&str>) -> Step {
        Step::Done(Some(Event::Clipboard { window: W, text: text.map(String::from) }))
    }

    fn text(format: TextFormat) -> Answer {
        Answer::Text { window: W, format }
    }

    #[test]
    fn read_in_pieces_until_closed() {
        let (reader, mut writer) = std::io::pipe().unwrap();
        let mut t = Transfer::read(reader.into(), text(TextFormat::Utf8Mime)).unwrap();
        let now = Instant::now();
        assert_eq!(t.step(now), Step::Busy);
        writer.write_all("hé".as_bytes()).unwrap();
        assert_eq!(t.step(now), Step::Busy);
        writer.write_all("llo".as_bytes()).unwrap();
        drop(writer);
        assert_eq!(t.step(now), clip(Some("héllo")));
    }

    #[test]
    fn read_decodes_latin1() {
        let (reader, mut writer) = std::io::pipe().unwrap();
        let mut t = Transfer::read(reader.into(), text(TextFormat::Latin1)).unwrap();
        writer.write_all(b"caf\xe9").unwrap();
        drop(writer);
        assert_eq!(t.step(Instant::now()), clip(Some("café")));
    }

    #[test]
    fn read_a_drop() {
        let (reader, mut writer) = std::io::pipe().unwrap();
        let answer = Answer::Drop { window: W, x: 3.0, y: 4.0, action: DragAction::Copy, mime: "text/uri-list".into(), text: None };
        let mut t = Transfer::read(reader.into(), answer).unwrap();
        writer.write_all(b"file:///tmp/a\r\n").unwrap();
        drop(writer);
        let item = DataItem::new("text/uri-list", "file:///tmp/a\r\n");
        assert_eq!(t.step(Instant::now()), Step::Done(Some(Event::Drop { window: W, x: 3.0, y: 4.0, action: DragAction::Copy, data: Some(item) })));
    }

    #[test]
    fn read_times_out() {
        let (reader, writer) = std::io::pipe().unwrap();
        let mut t = Transfer::read(reader.into(), text(TextFormat::Utf8Mime)).unwrap();
        assert_eq!(t.step(Instant::now()), Step::Busy);
        assert_eq!(t.step(t.deadline() + Duration::from_millis(1)), clip(None));
        drop(writer);
    }

    #[test]
    fn large_write_does_not_block() {
        // Larger than a pipe buffer (64 KiB by default).
        let data: Vec<u8> = (0..1_000_000u32).map(|i| (i % 251) as u8).collect();
        let (mut reader, writer) = std::io::pipe().unwrap();
        let mut t = Transfer::write(writer.into(), data.clone()).unwrap();
        let mut got = Vec::new();
        let mut chunk = vec![0u8; 1 << 16];
        let now = Instant::now();
        while t.step(now) == Step::Busy {
            let n = reader.read(&mut chunk).unwrap();
            got.extend_from_slice(&chunk[..n]);
        }
        drop(t);
        reader.read_to_end(&mut got).unwrap();
        assert_eq!(got, data);
    }

    #[test]
    fn write_ends_when_the_reader_is_gone() {
        // Rust programs ignore SIGPIPE, so this is an EPIPE error, not a crash.
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let mut t = Transfer::write(writer.into(), b"data".to_vec()).unwrap();
        assert_eq!(t.step(Instant::now()), Step::Done(None));
    }
}
