//! When a window acks an `xdg_surface.configure`.
//!
//! The compositor reads an `ack_configure` at once, but it may hold a
//! commit until the GPU has drawn its buffer (explicit sync,
//! `wp_linux_drm_syncobj`). The compositor takes the next commit it
//! applies as the answer to the configure acked last. So an ack sent
//! while the last frame still waits for the GPU gives that old frame the
//! new size: the compositor shows a buffer of one size in a box of
//! another, and stretches it or repeats its edge pixels. While a window
//! is resized fast, configures come all the time, and that happened in
//! almost every frame: pieces of the new frame showed in the wrong place.
//!
//! So a configure that changes the size is acked just before the commit
//! of the first frame drawn at that size (`Window::present`, or
//! `Window::will_present` before a GPU swapchain shows a frame). A
//! configure that changes nothing the app draws is acked at once, unless
//! an earlier one still waits for its frame: then both go with that frame
//! (an ack also acks the configures before it).

/// The configure of one window that still waits for its ack.
#[derive(Default, Debug)]
pub(super) struct Acks {
    waiting: Option<u32>,
}

impl Acks {
    /// A configure came. `new_size`: it changes the size or the scale the
    /// app draws at (or it is the first one). The serial to ack now, if any.
    pub fn configure(&mut self, serial: u32, new_size: bool) -> Option<u32> {
        if new_size || self.waiting.is_some() {
            self.waiting = Some(serial);
            return None;
        }
        Some(serial)
    }

    /// A frame at the window's current size is about to be committed: the
    /// serial to ack before the commit, if any.
    pub fn frame(&mut self) -> Option<u32> {
        self.waiting.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A compositor as the ack and commit rules above describe it: acks
    /// count at once, a commit is applied when its buffer is drawn.
    #[derive(Default)]
    struct Compositor {
        /// The configures sent: serial and size.
        sent: Vec<(u32, u32)>,
        /// The size of the configure acked last.
        acked: Option<u32>,
        /// Commits that wait for the GPU: when they are ready, buffer size.
        held: Vec<(f64, u32)>,
        /// Commits applied with a buffer whose size is not the acked one.
        wrong: usize,
        applied: usize,
    }

    impl Compositor {
        fn configure(&mut self, size: u32) -> u32 {
            let serial = self.sent.len() as u32 + 1;
            self.sent.push((serial, size));
            serial
        }
        /// Apply the commits whose buffers are ready at `now`.
        fn run(&mut self, now: f64) {
            while self.held.first().is_some_and(|(ready, _)| *ready <= now) {
                let (_, size) = self.held.remove(0);
                self.applied += 1;
                if self.acked != Some(size) {
                    self.wrong += 1;
                }
            }
        }
        fn ack(&mut self, serial: u32, now: f64) {
            self.run(now);
            self.acked = self.sent.iter().find(|(s, _)| *s == serial).map(|(_, size)| *size);
        }
        fn commit(&mut self, size: u32, now: f64, gpu: f64) {
            self.run(now);
            self.held.push((now + gpu, size));
        }
    }

    /// A window that is resized fast: a configure every `every` ms, a
    /// frame every 4.17 ms (240 Hz) with 1 ms of CPU work and `gpu` ms of
    /// GPU work. The loop wakes up for every configure and answers it
    /// the way `early` says: at once (the old way) or with the frame.
    /// The count of frames the compositor shows in a box of another size.
    fn resize(early: bool, every: f64, gpu: f64) -> (usize, usize) {
        let mut c = Compositor::default();
        let mut acks = Acks::default();
        let (mut now, mut next_frame, mut next_configure, mut size) = (0.0, 0.0, 0.0, 600);
        let mut current = size;
        let first = c.configure(size);
        let _ = acks.configure(first, true);
        while now < 500.0 {
            if next_configure <= next_frame {
                now = next_configure;
                size += 7;
                let serial = c.configure(size);
                current = size;
                if early {
                    c.ack(serial, now);
                } else if let Some(s) = acks.configure(serial, true) {
                    c.ack(s, now);
                }
                next_configure += every;
            } else {
                now = next_frame + 1.0; // the CPU work of the frame
                if let Some(s) = acks.frame().filter(|_| !early) {
                    c.ack(s, now);
                }
                c.commit(current, now, gpu);
                next_frame += 1000.0 / 240.0;
            }
        }
        c.run(f64::MAX);
        (c.wrong, c.applied)
    }

    #[test]
    fn a_resized_window_acks_with_the_frame_for_the_size() {
        // configures faster than frames, and slower; a slow GPU too
        for (every, gpu) in [(1.0, 0.8), (2.5, 0.8), (6.0, 0.8), (1.0, 2.5)] {
            let (wrong, applied) = resize(false, every, gpu);
            assert!(applied > 100, "{applied} frames");
            assert_eq!(wrong, 0, "configure every {every} ms, GPU {gpu} ms: {wrong} of {applied} frames in a box of another size");
        }
    }

    #[test]
    fn acking_at_once_shows_frames_in_a_box_of_another_size() {
        // the old way, for the record: this is the bug
        let (wrong, applied) = resize(true, 1.0, 0.8);
        assert!(wrong * 4 > applied, "{wrong} of {applied}");
    }

    #[test]
    fn a_configure_that_changes_nothing_is_acked_at_once() {
        let mut acks = Acks::default();
        assert_eq!(acks.configure(1, false), Some(1));
        assert_eq!(acks.frame(), None);
        // one that waits for its frame takes later ones with it
        assert_eq!(acks.configure(2, true), None);
        assert_eq!(acks.configure(3, false), None);
        assert_eq!(acks.frame(), Some(3));
        assert_eq!(acks.frame(), None);
    }
}
