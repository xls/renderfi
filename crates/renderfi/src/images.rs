//! Image files for `<image src="name"/>`: decode PNG, JPEG and the other
//! rf-image formats, on the calling thread or on worker threads.
//!
//! Decoding goes through an [`rf_image::Registry`], so an app can add its
//! own decoders (`ui.decoders_mut().add_decoder_first(...)`). Errors never
//! panic: they are returned and also reported by `take_warnings`.

use crate::Ui;
use rf_image::{CancelToken, DecodeOptions, Error, ImageBuf, Registry, Source};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};

type Notify = Arc<dyn Fn() + Send + Sync>;

/// What a worker decodes.
enum Input {
    Bytes(Vec<u8>),
    File(PathBuf),
}

struct Job {
    name: String,
    ticket: u64,
    input: Input,
    registry: Registry,
    cancel: CancelToken,
}

struct Done {
    name: String,
    ticket: u64,
    result: Result<ImageBuf, Error>,
}

/// Decoders, and the worker threads for `load_image_async`.
pub(crate) struct Loader {
    registry: Registry,
    jobs: Option<mpsc::Sender<Job>>,
    done: Arc<Mutex<Vec<Done>>>,
    /// The latest async load per image name; older results are dropped.
    pending: HashMap<String, (u64, CancelToken)>,
    next_ticket: u64,
    notify: Option<Notify>,
}

impl Default for Loader {
    fn default() -> Self {
        Loader {
            registry: Registry::standard(),
            jobs: None,
            done: Arc::default(),
            pending: HashMap::new(),
            next_ticket: 0,
            notify: None,
        }
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        // Stop running decodes; workers end when the job channel closes.
        for (_, cancel) in self.pending.values() {
            cancel.cancel();
        }
    }
}

impl Loader {
    /// Forget an async load (the image was set or removed meanwhile).
    pub(crate) fn forget(&mut self, name: &str) {
        if let Some((_, cancel)) = self.pending.remove(name) {
            cancel.cancel();
        }
    }

    fn submit(&mut self, name: &str, input: Input) {
        self.forget(name);
        self.next_ticket += 1;
        let cancel = CancelToken::new();
        self.pending.insert(name.to_string(), (self.next_ticket, cancel.clone()));
        let job = Job { name: name.to_string(), ticket: self.next_ticket, input, registry: self.registry.clone(), cancel };
        let jobs = self.jobs.get_or_insert_with(|| spawn_workers(self.done.clone(), self.notify.clone()));
        // Workers live as long as the sender, so this cannot fail.
        let _ = jobs.send(job);
    }
}

/// A few worker threads that share one job queue. Each decode can also use
/// several threads inside (JPEG IDCT, colour conversion), so a few are enough.
fn spawn_workers(done: Arc<Mutex<Vec<Done>>>, notify: Option<Notify>) -> mpsc::Sender<Job> {
    let (tx, rx) = mpsc::channel::<Job>();
    let rx = Arc::new(Mutex::new(rx));
    let n = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 4);
    for i in 0..n {
        let (rx, done, notify) = (rx.clone(), done.clone(), notify.clone());
        let spawned = std::thread::Builder::new().name(format!("renderfi-image-{i}")).spawn(move || {
            loop {
                let job = match rx.lock() {
                    Ok(guard) => guard.recv(),
                    Err(_) => return,
                };
                let Ok(job) = job else { return };
                if job.cancel.is_cancelled() {
                    continue;
                }
                let result = decode_input(&job.registry, job.input, &job.cancel);
                if let Ok(mut d) = done.lock() {
                    d.push(Done { name: job.name, ticket: job.ticket, result });
                }
                if let Some(f) = &notify {
                    f();
                }
            }
        });
        if spawned.is_err() {
            break;
        }
    }
    tx
}

fn decode_input(registry: &Registry, input: Input, cancel: &CancelToken) -> Result<ImageBuf, Error> {
    static DECODED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    rf_trace::zone!("image.decode");
    rf_trace::counter!("images decoded", DECODED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1);
    let opts = DecodeOptions::with_cancel(cancel.clone());
    match input {
        Input::Bytes(b) => registry.decode(&Source::from_vec(b, None), &opts),
        Input::File(p) => registry.decode(&Source::from_path(p)?, &opts),
    }
}

impl Ui {
    /// The image decoders. The built-in ones are there by default.
    pub fn decoders(&self) -> &Registry {
        &self.loader.registry
    }

    /// Add or replace decoders, for example a faster JPEG decoder:
    /// `ui.decoders_mut().add_decoder_first(Arc::new(MyJpeg))`.
    pub fn decoders_mut(&mut self) -> &mut Registry {
        &mut self.loader.registry
    }

    /// Decode an image file in memory (PNG, JPEG, BMP, ...) and show it in
    /// `<image src="name"/>`. On failure the image is left as it was, and
    /// the error is returned and reported as a warning.
    pub fn load_image(&mut self, name: &str, bytes: &[u8]) -> Result<(), Error> {
        let r = self.loader.registry.decode(&Source::from_bytes(bytes, None), &DecodeOptions::default());
        self.finish_load(name, r)
    }

    /// Like [`Ui::load_image`], from a file. The extension helps formats
    /// without a signature (TGA).
    pub fn load_image_file(&mut self, name: &str, path: impl AsRef<Path>) -> Result<(), Error> {
        let path = path.as_ref();
        let r = Source::from_path(path).and_then(|s| self.loader.registry.decode(&s, &DecodeOptions::default()));
        self.finish_load(name, r)
    }

    /// Decode on a worker thread. The image appears at the first `update`
    /// after the decode ends; errors become warnings. A later load or
    /// `set_image` / `remove_image` of the same name wins over this one.
    pub fn load_image_async(&mut self, name: &str, bytes: Vec<u8>) {
        self.loader.submit(name, Input::Bytes(bytes));
    }

    /// Like [`Ui::load_image_async`]; the file is also read on the worker.
    pub fn load_image_file_async(&mut self, name: &str, path: impl Into<PathBuf>) {
        self.loader.submit(name, Input::File(path.into()));
    }

    /// Number of async loads not yet shown.
    pub fn images_loading(&self) -> usize {
        self.loader.pending.len()
    }

    /// Called on a worker thread each time an async decode ends, so an
    /// event loop can wake up and call `update` (for example with
    /// `rf_platform::Waker::wake`). Set it before the first async load.
    pub fn set_image_loaded_callback(&mut self, f: impl Fn() + Send + Sync + 'static) {
        self.loader.notify = Some(Arc::new(f));
    }

    fn finish_load(&mut self, name: &str, r: Result<ImageBuf, Error>) -> Result<(), Error> {
        match r {
            Ok(img) => {
                let (w, h, px) = img.into_parts();
                self.set_image(name, w, h, px);
                Ok(())
            }
            Err(e) => {
                self.frame.warn(format!("image '{name}': {e}"));
                Err(e)
            }
        }
    }

    /// Show finished async decodes. Called by `update`.
    pub(crate) fn apply_loaded_images(&mut self) {
        let done = match self.loader.done.lock() {
            Ok(mut d) => std::mem::take(&mut *d),
            Err(_) => return,
        };
        for d in done {
            // only the latest load of a name counts
            if self.loader.pending.get(&d.name).is_none_or(|(t, _)| *t != d.ticket) {
                continue;
            }
            self.loader.pending.remove(&d.name);
            if let Err(Error::Cancelled) = d.result {
                continue;
            }
            let _ = self.finish_load(&d.name, d.result);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Ui;

    /// Render a small UI, write it with fatmap's PNG writer, read it back.
    #[test]
    fn png_written_by_fatmap_reads_back() {
        let mut ui = Ui::with_threads(1);
        let root = ui
            .load_markup(r#"<box style="padding: 6; gap: 4; background-color: #204080"><box style="width: 20; height: 10; background-color: rgba(255,128,0,0.5); border-radius: 4"/><text style="color: #fff">Hi</text></box>"#)
            .unwrap();
        ui.set_root(root).unwrap();
        let s = ui.render(50, 40, 1.0);
        let path = std::env::temp_dir().join(format!("renderfi-png-{}.png", std::process::id()));
        s.write_png(&path).unwrap();
        ui.load_image_file("shot", &path).unwrap();
        std::fs::remove_file(&path).ok();
        let img = ui.images.get("shot").unwrap();
        assert_eq!((img.width, img.height), (50, 40));
        for (y, row) in s.rows().enumerate() {
            for (x, &want) in row.iter().enumerate() {
                let got = img.pixels[y * 50 + x];
                // the file stores straight alpha: rounding may move a channel by 1
                for sh in [0, 8, 16, 24] {
                    assert!(((got >> sh) & 255).abs_diff((want >> sh) & 255) <= 1, "({x}, {y}): {got:08X} vs {want:08X}");
                }
            }
        }
    }

    #[test]
    fn broken_files_warn_and_keep_the_old_image() {
        let mut ui = Ui::with_threads(1);
        ui.set_image("a", 1, 1, vec![0xFF11_2233]);
        assert!(ui.load_image("a", b"\x89PNG\r\n\x1a\nbroken").is_err());
        assert!(ui.load_image("a", b"not an image").is_err());
        assert!(ui.load_image_file("a", "/no/such/file.png").is_err());
        assert_eq!(ui.images["a"].pixels, vec![0xFF11_2233]);
        let w = ui.take_warnings();
        assert!(w.iter().any(|w| w.contains("image 'a'") && w.contains("unknown image format")), "{w:?}");
    }

    #[test]
    fn async_loads_apply_at_update_and_latest_wins() {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(r#"<box style="align-items: flex-start"><image id="p" src="photo"/></box>"#).unwrap();
        ui.set_root(root).unwrap();
        let qoi = |v: u8| {
            let mut f = b"qoif\0\0\0\x03\0\0\0\x02\x03\0".to_vec();
            f.extend_from_slice(&[0xFE, v, v, v, 0xC4, 0, 0, 0, 0, 0, 0, 0, 1]);
            f
        };
        let woken = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let w = woken.clone();
        ui.set_image_loaded_callback(move || {
            w.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        });
        ui.load_image_async("photo", qoi(10));
        ui.load_image_async("photo", qoi(20)); // replaces the first
        ui.load_image_async("bad", b"garbage".to_vec());
        let t = std::time::Instant::now();
        while ui.images_loading() > 0 {
            assert!(t.elapsed().as_secs() < 10, "decode did not finish");
            std::thread::sleep(std::time::Duration::from_millis(1));
            ui.update(100.0, 100.0);
        }
        assert_eq!(ui.images["photo"].pixels[0], 0xFF14_1414);
        let r = ui.layout(ui.find("p").unwrap()).unwrap().rect;
        assert_eq!((r.width, r.height), (3.0, 2.0));
        assert!(ui.take_warnings().iter().any(|w| w.contains("image 'bad'")));
        assert!(woken.load(std::sync::atomic::Ordering::Relaxed) >= 2);

        // set_image after an async load wins over it
        ui.load_image_async("photo", qoi(30));
        ui.set_image("photo", 1, 1, vec![0xFF00_0000]);
        assert_eq!(ui.images_loading(), 0);
        std::thread::sleep(std::time::Duration::from_millis(50));
        ui.update(100.0, 100.0);
        assert_eq!(ui.images["photo"].pixels, vec![0xFF00_0000]);
    }

    #[test]
    fn app_decoders_come_first() {
        struct Fake;
        impl rf_image::DecoderProvider for Fake {
            fn id(&self) -> &'static str {
                "fake"
            }
            fn name(&self) -> &'static str {
                "Fake image"
            }
            fn extensions(&self) -> &'static [&'static str] {
                &["fake"]
            }
            fn sniff(&self, header: &[u8]) -> bool {
                header.starts_with(b"FAKE")
            }
            fn decode(&self, _: &rf_image::Source<'_>, _: &rf_image::DecodeOptions) -> rf_image::Result<rf_image::ImageBuf> {
                rf_image::ImageBuf::new(2, 1, vec![0xFFAB_CDEF; 2])
            }
        }
        let mut ui = Ui::with_threads(1);
        ui.decoders_mut().add_decoder_first(std::sync::Arc::new(Fake));
        ui.load_image("x", b"FAKE data").unwrap();
        assert_eq!(ui.images["x"].pixels, vec![0xFFAB_CDEF; 2]);
    }
}
