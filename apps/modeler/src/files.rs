//! The File menu: New, Open, Save and Export OBJ with the system's file
//! dialogs (rf-services), and loading files without blocking a frame.
//!
//! A file to open goes through the UI's asset loader (`Ui::load_file`):
//! it is read on another thread and arrives as an asset event at a later
//! frame. The loader takes URLs from an app's own source, so the modeler
//! registers [`DiskFiles`] for `file://` URLs. A `.gltf` file names more
//! files (its `.bin` buffers and its images): the import is tried with
//! what is there, asks for what is missing, and is tried again when that
//! arrived.

use crate::doc::{Doc, Mode};
use mesh::{Scene, Texture};
use renderfi::{AssetEvent, AssetSink, AssetSource, Ui};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Reads `file://` URLs from the disk on a thread: the asset source for
/// the files the user opens.
pub struct DiskFiles;

impl AssetSource for DiskFiles {
    fn read(&self, _path: &str) -> Option<Cow<'_, [u8]>> {
        None // nothing at once
    }
    fn is_async(&self) -> bool {
        true
    }
    fn request(&self, url: &str, sink: AssetSink) {
        let path = PathBuf::from(url.strip_prefix("file://").unwrap_or(url));
        std::thread::spawn(move || {
            if !sink.is_cancelled() {
                sink.finish(std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display())));
            }
        });
    }
}

fn url(path: &Path) -> String {
    format!("file://{}", path.display())
}

/// A file that is being opened.
struct Load {
    path: PathBuf,
    /// Add to the scene (a file dropped on the outliner) instead of
    /// replacing it (File > Open).
    add: bool,
}

/// What the loader has to say about a finished or failed load.
pub enum Loaded {
    Opened(PathBuf),
    Failed(String),
}

/// Files on their way in.
#[derive(Default)]
pub struct Loader {
    loads: Vec<Load>,
    /// What arrived, by URL.
    arrived: HashMap<String, Result<Arc<[u8]>, String>>,
}

impl Loader {
    /// Call once before the first load: `file://` URLs come from the disk.
    pub fn install(ui: &mut Ui) {
        ui.set_url_source(DiskFiles);
    }

    /// Begin to open `path` (OBJ, glTF, GLB or a saved scene).
    pub fn open(&mut self, ui: &mut Ui, path: &Path, add: bool) {
        match ui.load_file(&url(path)) {
            Ok(()) => self.loads.push(Load { path: path.to_path_buf(), add }),
            Err(e) => eprintln!("{e}"),
        }
    }

    pub fn is_loading(&self) -> bool {
        !self.loads.is_empty()
    }

    /// Take the files that arrived and finish the loads that have all
    /// they need. Each finished load is one undo step.
    pub fn frame(&mut self, ui: &mut Ui, doc: &mut Doc) -> Vec<Loaded> {
        for e in ui.asset_events() {
            if let AssetEvent::File { path, data } = e {
                self.arrived.insert(path, data);
            }
        }
        let mut done = Vec::new();
        let loads = std::mem::take(&mut self.loads);
        for load in loads {
            match self.import(ui, &load) {
                // still waiting for a file
                None => self.loads.push(load),
                Some(Ok(scene)) => {
                    doc.edit(if load.add { "undo.import" } else { "undo.open" }, |d| {
                        d.state.mode = Mode::Object;
                        if load.add {
                            merge(&mut d.state.scene, &scene);
                        } else {
                            d.state.scene = scene;
                            d.state.smooth.clear();
                        }
                    });
                    doc.trim_caches();
                    done.push(Loaded::Opened(load.path));
                }
                Some(Err(e)) => done.push(Loaded::Failed(format!("{}: {e}", load.path.display()))),
            }
        }
        if self.loads.is_empty() {
            self.arrived.clear();
        }
        done
    }

    /// Try to import `load` with the files that are there. `None`: a file
    /// it needs has not arrived yet (it was asked for).
    fn import(&mut self, ui: &mut Ui, load: &Load) -> Option<Result<Scene, String>> {
        let bytes = match self.arrived.get(&url(&load.path))? {
            Ok(b) => b.clone(),
            Err(e) => return Some(Err(e.clone())),
        };
        let ext = load.path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let text = || String::from_utf8_lossy(&bytes).into_owned();
        let scene = match ext.as_str() {
            "obj" => mesh::obj::import_obj(&text()),
            "rfscene" => Scene::load(&text()),
            "gltf" | "glb" => {
                // the files a .gltf names are next to it
                let dir = load.path.parent().map(Path::to_path_buf).unwrap_or_default();
                let (mut missing, mut failed) = (Vec::new(), None);
                let scene = mesh::gltf::import(&bytes, |uri| match self.arrived.get(&url(&dir.join(uri))) {
                    Some(Ok(b)) => Some(b.to_vec()),
                    Some(Err(e)) => {
                        failed = Some(e.clone());
                        None
                    }
                    None => {
                        missing.push(url(&dir.join(uri)));
                        None
                    }
                });
                if let Some(e) = failed {
                    return Some(Err(e));
                }
                if !missing.is_empty() {
                    for m in missing {
                        if let Err(e) = ui.load_file(&m) {
                            return Some(Err(e));
                        }
                    }
                    return None;
                }
                scene
            }
            other => Err(format!("files of type '{other}' cannot be opened")),
        };
        Some(scene.map(|mut s| {
            decode_textures(&mut s);
            s
        }))
    }
}

/// Decode the PNG and JPEG images a file brought (the mesh crate keeps
/// the encoded bytes; decoding is the app's job, with rf-image).
pub fn decode_textures(scene: &mut Scene) {
    for texture in &mut scene.textures {
        if !texture.pixels.is_empty() || texture.encoded.is_empty() {
            continue;
        }
        match renderfi::rf_image::decode(&texture.encoded) {
            Ok(image) => {
                let t: &mut Texture = Arc::make_mut(texture);
                (t.width, t.height) = (image.width(), image.height());
                // rf-image gives premultiplied pixels; the scene keeps straight alpha
                t.pixels = image.pixels().iter().map(|&p| unpremultiply(p)).collect();
            }
            Err(e) => eprintln!("texture '{}': {e:?}", texture.name),
        }
    }
}

fn unpremultiply(p: u32) -> u32 {
    let a = p >> 24;
    if a == 0 || a == 255 {
        return p;
    }
    let ch = |shift: u32| ((((p >> shift) & 0xFF) * 255 + a / 2) / a).min(255) << shift;
    (a << 24) | ch(16) | ch(8) | ch(0)
}

/// Add the objects of `from` to `scene`, keeping their hierarchy. The
/// new objects are selected.
pub fn merge(scene: &mut Scene, from: &Scene) {
    let first_texture = scene.textures.len();
    scene.textures.extend(from.textures.iter().cloned());
    scene.clear_selection();
    let mut ids = HashMap::new();
    for (id, _) in from.hierarchy() {
        let Some(source) = from.get(id) else { continue };
        let mut object = source.clone();
        object.name = scene.unique_name(&object.name);
        object.material.texture = object.material.texture.map(|t| t + first_texture);
        let parent = source.parent().and_then(|p| ids.get(&p).copied());
        let new = scene.add(object, parent);
        ids.insert(id, new);
        scene.select(new, true);
    }
}

/// File > Open, Save and Export with the system's dialogs.
pub struct Dialogs {
    pub services: rf_services::Services,
    pub parent: rf_services::ParentWindow,
    open: Option<rf_services::RequestId>,
    save: Option<rf_services::RequestId>,
    export: Option<rf_services::RequestId>,
    /// The last "saved" notification and the file it is about.
    saved: Option<(rf_services::RequestId, PathBuf)>,
    /// The profiler's Save, Load and Export JSON.
    pub profiler: Option<rf_app::ProfilerFiles>,
}

impl Dialogs {
    pub fn new(services: rf_services::Services, parent: rf_services::ParentWindow) -> Dialogs {
        Dialogs { services, parent, open: None, save: None, export: None, saved: None, profiler: None }
    }

    fn dialog(&self, title: &str) -> rf_services::FileDialog {
        rf_services::FileDialog::new(title).parent(self.parent.clone())
    }

    pub fn open(&mut self) {
        let d = self.dialog("Open a scene or a model").filter("3D files", &["*.rfscene", "*.obj", "*.gltf", "*.glb"]).filter("All files", &["*"]);
        self.open = Some(self.services.open_files(&d));
    }

    pub fn save(&mut self) {
        let d = self.dialog("Save the scene").filter("Scenes", &["*.rfscene"]).name("scene.rfscene");
        self.save = Some(self.services.save_file(&d));
    }

    pub fn export(&mut self) {
        let d = self.dialog("Export as OBJ").filter("Wavefront OBJ", &["*.obj"]).name("scene.obj");
        self.export = Some(self.services.save_file(&d));
    }

    fn written(&mut self, path: &Path, text: String, title: &str) {
        if let Err(e) = std::fs::write(path, text) {
            eprintln!("cannot write {}: {e}", path.display());
            return;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let n = rf_services::Notification::new(title, &name).icon("document-save").action("show", "Show folder");
        self.saved = Some((self.services.notify(&n), path.to_path_buf()));
    }

    /// Answers of the dialogs and notifications.
    pub fn events(&mut self, ui: &mut Ui, doc: &mut Doc, loader: &mut Loader) {
        use rf_services::Event;
        // (the profiler is an add-in of the UI: `rf_app::tools`)
        if let Some(p) = &mut self.profiler {
            rf_app::tools::with_profiler(ui, |tool, _| p.ask(&mut tool.tool, &mut self.services));
        }
        for e in self.services.take_events() {
            let profilers = self.profiler.as_mut().and_then(|p| rf_app::tools::with_profiler(ui, |tool, ui| p.answer(&mut tool.tool, ui, &e)));
            if profilers == Some(true) {
                continue;
            }
            match e {
                Event::Files { request, paths } if Some(request) == self.open => {
                    if let Some(path) = paths.first() {
                        loader.open(ui, path, false);
                    }
                }
                Event::Files { request, paths } if Some(request) == self.save => {
                    if let Some(path) = paths.first() {
                        self.written(path, doc.scene().save(), "Scene saved");
                    }
                }
                Event::Files { request, paths } if Some(request) == self.export => {
                    if let Some(path) = paths.first() {
                        self.written(path, mesh::obj::export_obj(doc.scene(), true), "OBJ exported");
                    }
                }
                Event::NotificationAction { request, action } if action == "show" && self.saved.as_ref().is_some_and(|s| s.0 == request) => {
                    let folder = self.saved.as_ref().and_then(|s| s.1.parent()).map(Path::to_path_buf).unwrap_or_default();
                    if let Err(e) = self.services.open_path(&folder) {
                        eprintln!("{e}");
                    }
                }
                Event::Failed { error, .. } => eprintln!("{error}"),
                _ => {}
            }
        }
    }
}
