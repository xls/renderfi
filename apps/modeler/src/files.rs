//! The File menu: New, Open, Save, Export OBJ and Export glTF with the system's file
//! dialogs (rf-services), and loading files without blocking a frame.
//!
//! A file to open goes through the UI's asset loader (`Ui::load_file`):
//! it is read on another thread and arrives as an asset event at a later
//! frame. The loader takes URLs from an app's own source, so the modeler
//! registers [`DiskFiles`] for `file://` URLs. A `.gltf` file names more
//! files (its `.bin` buffers and its images): the import is tried with
//! what is there, asks for what is missing, and is tried again when that
//! arrived.
//!
//! On the web there are no paths: a file the user picks or drops is a
//! `blob:` URL with its name after the `#` (rf-services, the page's
//! loader), and `fetch` reads it ([`Loader::install`] makes `HttpAssets`
//! the URL source). The files a `.gltf` names are found by name among the
//! files picked or dropped with it. Save and Export are downloads.

use crate::doc::{Doc, Mode};
use mesh::animation::Target;
use mesh::{Scene, Texture};
use renderfi::{AssetEvent, Ui};
#[cfg(not(target_arch = "wasm32"))]
use {
    renderfi::{AssetSink, AssetSource},
    std::borrow::Cow,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Reads `file://` URLs from the disk on a thread: the asset source for
/// the files the user opens.
#[cfg(not(target_arch = "wasm32"))]
pub struct DiskFiles;

#[cfg(not(target_arch = "wasm32"))]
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

/// The URL a path is loaded from: a `blob:` URL of the web as it is, a
/// path of the disk as a `file://` URL.
fn url(path: &Path) -> String {
    let text = path.to_string_lossy();
    if text.starts_with("blob:") { text.into_owned() } else { format!("file://{}", path.display()) }
}

/// The name of a file: for a `blob:` URL the name after the `#`.
pub fn file_name(path: &Path) -> String {
    let text = path.to_string_lossy();
    match text.strip_prefix("blob:").and_then(|t| t.rsplit_once('#')) {
        Some((_, name)) => percent_decode(name),
        None => path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
    }
}

/// `%20` and the like in a file name, decoded.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The extension of a file's name, in lower case.
fn extension(path: &Path) -> String {
    let name = file_name(path);
    Path::new(&name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// A file a scene can be opened from.
fn is_scene(path: &Path) -> bool {
    matches!(extension(path).as_str(), "obj" | "gltf" | "glb" | "rfscene")
}

/// A file that is being opened.
struct Load {
    path: PathBuf,
    kind: LoadKind,
}

#[derive(Clone, Copy)]
enum LoadKind {
    /// A scene or a model. `add`: add to the scene (a file dropped on the
    /// outliner) instead of replacing it (File > Open).
    Scene { add: bool },
    /// An image for a map of a material.
    Image { material: usize, slot: mesh::MapSlot },
}

/// What the loader has to say about a finished or failed load.
pub enum Loaded {
    /// A scene or model; `textured`: it has images to show.
    Opened { path: PathBuf, textured: bool },
    /// An image went into a material's map.
    Image(PathBuf),
    Failed(String),
}

/// Files on their way in.
#[derive(Default)]
pub struct Loader {
    loads: Vec<Load>,
    /// What arrived, by URL.
    arrived: HashMap<String, Result<Arc<[u8]>, String>>,
    /// The web: the files picked or dropped together, by name (their
    /// `blob:` URLs), for the files a `.gltf` names.
    given: HashMap<String, String>,
}

impl Loader {
    /// Call once before the first load: `file://` URLs come from the disk
    /// (on the web: `blob:` URLs come from the page's `fetch`).
    pub fn install(ui: &mut Ui) {
        #[cfg(not(target_arch = "wasm32"))]
        ui.set_url_source(DiskFiles);
        #[cfg(target_arch = "wasm32")]
        ui.set_url_source(renderfi::HttpAssets::new());
    }

    /// Open the files the user picked or dropped together: each scene file
    /// (OBJ, glTF, GLB, a saved scene). The others are what a `.gltf`
    /// among them may name (its buffers and images); a file of the disk
    /// that is no scene is tried anyway, so its error shows.
    pub fn open_all(&mut self, ui: &mut Ui, paths: &[PathBuf], add: bool) {
        for path in paths {
            if url(path).starts_with("blob:") {
                self.given.insert(file_name(path), url(path));
            }
        }
        for path in paths {
            if is_scene(path) || !url(path).starts_with("blob:") {
                self.open(ui, path, add);
            }
        }
    }

    /// Begin to open `path` (OBJ, glTF, GLB or a saved scene).
    pub fn open(&mut self, ui: &mut Ui, path: &Path, add: bool) {
        self.start(ui, path, LoadKind::Scene { add });
    }

    /// Begin to read an image file into map `slot` of material `material`.
    pub fn open_image(&mut self, ui: &mut Ui, path: &Path, material: usize, slot: mesh::MapSlot) {
        self.start(ui, path, LoadKind::Image { material, slot });
    }

    fn start(&mut self, ui: &mut Ui, path: &Path, kind: LoadKind) {
        match ui.load_file(&url(path)) {
            Ok(()) => self.loads.push(Load { path: path.to_path_buf(), kind }),
            Err(e) => crate::warn(&e),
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
            if let LoadKind::Image { material, slot } = load.kind {
                match self.arrived.get(&url(&load.path)) {
                    None => self.loads.push(load),
                    Some(Err(e)) => done.push(Loaded::Failed(e.clone())),
                    Some(Ok(bytes)) => match image_texture(&load.path, bytes) {
                        Ok(texture) => {
                            crate::materials::set_map(doc, material, slot, texture);
                            done.push(Loaded::Image(load.path));
                        }
                        Err(e) => done.push(Loaded::Failed(format!("{}: {e}", file_name(&load.path)))),
                    },
                }
                continue;
            }
            let add = matches!(load.kind, LoadKind::Scene { add: true });
            match self.import(ui, &load) {
                // still waiting for a file
                None => self.loads.push(load),
                Some(Ok(scene)) => {
                    let textured = scene.textures.iter().any(|t| !t.pixels.is_empty());
                    doc.edit(if add { "undo.import" } else { "undo.open" }, |d| {
                        d.state.mode = Mode::Object;
                        if add {
                            merge(&mut d.state.scene, &scene);
                        } else {
                            d.state.scene = scene;
                            d.state.smooth.clear();
                        }
                        // objects whose file has normals are drawn smooth, with them
                        // (the merged objects are the selected ones)
                        let scene = &d.state.scene;
                        let new: Vec<mesh::ObjectId> = if add { scene.selected().to_vec() } else { scene.iter().map(|(id, _)| id).collect() };
                        for id in new {
                            if scene.get(id).and_then(|o| o.mesh.as_deref()).is_some_and(|m| m.has_normals()) {
                                d.state.smooth.insert(id.0);
                            }
                        }
                    });
                    doc.trim_caches();
                    done.push(Loaded::Opened { path: load.path, textured });
                }
                Some(Err(e)) => done.push(Loaded::Failed(format!("{}: {e}", file_name(&load.path)))),
            }
        }
        if self.loads.is_empty() {
            self.arrived.clear();
            self.given.clear();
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
        let ext = extension(&load.path);
        let text = || String::from_utf8_lossy(&bytes).into_owned();
        let scene = match ext.as_str() {
            "obj" => mesh::obj::import_obj(&text()),
            "rfscene" => Scene::load(&text()),
            "gltf" | "glb" => {
                // the files a .gltf names are next to it (on the web: among
                // the files given with it)
                let dir = load.path.parent().map(Path::to_path_buf).unwrap_or_default();
                let blob = url(&load.path).starts_with("blob:");
                let (mut missing, mut failed) = (Vec::new(), None);
                let given = &self.given;
                let arrived = &self.arrived;
                let scene = mesh::gltf::import(&bytes, |uri| {
                    let wanted = if blob {
                        let name = percent_decode(uri.rsplit('/').next().unwrap_or(uri));
                        match given.get(&name) {
                            Some(u) => u.clone(),
                            None => {
                                failed = Some(format!("the file '{name}' is missing: choose or drop it with the .gltf file"));
                                return None;
                            }
                        }
                    } else {
                        url(&dir.join(uri))
                    };
                    match arrived.get(&wanted) {
                        Some(Ok(b)) => Some(b.to_vec()),
                        Some(Err(e)) => {
                            failed = Some(e.clone());
                            None
                        }
                        None => {
                            missing.push(wanted);
                            None
                        }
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

/// An image file as a decoded texture, named after the file.
pub fn image_texture(path: &Path, bytes: &[u8]) -> Result<Texture, String> {
    let name = file_name(path);
    let mut scene = Scene::new();
    scene.add_texture(Texture { name, encoded: bytes.to_vec(), mime: mime_of(bytes).to_string(), ..Texture::default() });
    decode_textures(&mut scene);
    let texture = (*scene.textures[0]).clone();
    if texture.pixels.is_empty() {
        return Err("the image cannot be read".to_string());
    }
    Ok(texture)
}

/// The image type of a file from its first bytes.
fn mime_of(bytes: &[u8]) -> &'static str {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [0xff, 0xd8, ..] => "image/jpeg",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
        _ => "",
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
            Err(e) => crate::warn(&format!("texture '{}': {e:?}", texture.name)),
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

/// Add the objects of `from` to `scene`, keeping their hierarchy, with
/// their images, materials, skins and animations (the indices and object
/// ids are moved to the new places). The new objects are selected; the
/// added animations do not change which one is active, unless there was
/// none.
pub fn merge(scene: &mut Scene, from: &Scene) {
    let first_texture = scene.textures.len();
    scene.textures.extend(from.textures.iter().cloned());
    let first_material = scene.materials.len();
    for m in &from.materials {
        let mut m = m.clone();
        m.name = scene.unique_material_name(&m.name);
        m.maps_mut().for_each(|t| t.image += first_texture);
        scene.add_material(m);
    }
    let first_skin = scene.skins.len();
    scene.clear_selection();
    let mut ids = HashMap::new();
    for (id, _) in from.hierarchy() {
        let Some(source) = from.get(id) else { continue };
        let mut object = source.clone();
        object.name = scene.unique_name(&object.name);
        object.material = object.material.map(|m| m + first_material);
        if let Some(skin) = &mut object.skin {
            skin.skin += first_skin;
        }
        let parent = source.parent().and_then(|p| ids.get(&p).copied());
        let new = scene.add(object, parent);
        ids.insert(id, new);
        scene.select(new, true);
    }
    let moved = |id: mesh::ObjectId| ids.get(&id).copied().unwrap_or(mesh::ObjectId(u32::MAX));
    for skin in &from.skins {
        let mut skin = skin.clone();
        skin.joints.iter_mut().for_each(|j| *j = moved(*j));
        scene.skins.push(skin);
    }
    for a in &from.animations {
        let mut a = a.clone();
        a.name = scene.unique_animation_name(&a.name);
        for c in &mut a.channels {
            c.target = match c.target {
                Target::Object(id) => Target::Object(moved(id)),
                Target::Material(m) => Target::Material(m + first_material),
            };
        }
        scene.animations.push(a);
    }
    if scene.active_animation.is_none() && !from.animations.is_empty() {
        scene.active_animation = Some(scene.animations.len() - from.animations.len() + from.active_animation.unwrap_or(0));
    }
}

/// File > Open, Save and Export with the system's dialogs.
pub struct Dialogs {
    pub services: rf_services::Services,
    pub parent: rf_services::ParentWindow,
    open: Option<rf_services::RequestId>,
    /// The dialog for an image of a material's map.
    image: Option<(rf_services::RequestId, usize, mesh::MapSlot)>,
    save: Option<rf_services::RequestId>,
    export: Option<rf_services::RequestId>,
    export_gltf: Option<rf_services::RequestId>,
    /// The last "saved" notification and the file it is about.
    saved: Option<(rf_services::RequestId, PathBuf)>,
    /// The profiler's Save, Load and Export JSON (not on the web: no tools).
    #[cfg(not(target_arch = "wasm32"))]
    pub profiler: Option<rf_app::ProfilerFiles>,
}

impl Dialogs {
    pub fn new(services: rf_services::Services, parent: rf_services::ParentWindow) -> Dialogs {
        Dialogs {
            services,
            parent,
            open: None,
            image: None,
            save: None,
            export: None,
            export_gltf: None,
            saved: None,
            #[cfg(not(target_arch = "wasm32"))]
            profiler: None,
        }
    }

    fn dialog(&self, title: &str) -> rf_services::FileDialog {
        rf_services::FileDialog::new(title).parent(self.parent.clone())
    }

    pub fn open(&mut self) {
        // (the web: the files a .gltf names are chosen with it)
        let d = self.dialog("Open a scene or a model").filter("3D files", &["*.rfscene", "*.obj", "*.gltf", "*.glb"]);
        #[cfg(target_arch = "wasm32")]
        let d = d.filter("glTF buffers and images", &["*.bin", "*.png", "*.jpg", "*.jpeg", "*.webp"]).multiple();
        #[cfg(not(target_arch = "wasm32"))]
        let d = d.filter("All files", &["*"]);
        self.open = Some(self.services.open_files(&d));
    }

    /// Choose an image for map `slot` of material `material`.
    pub fn open_image(&mut self, material: usize, slot: mesh::MapSlot) {
        let d = self.dialog("Choose an image").filter("Images", &["*.png", "*.jpg", "*.jpeg", "*.webp"]).filter("All files", &["*"]);
        self.image = Some((self.services.open_files(&d), material, slot));
    }

    pub fn save(&mut self) {
        let d = self.dialog("Save the scene").filter("Scenes", &["*.rfscene"]).name("scene.rfscene");
        self.save = Some(self.services.save_file(&d));
    }

    pub fn export(&mut self) {
        let d = self.dialog("Export as OBJ").filter("Wavefront OBJ", &["*.obj"]).name("scene.obj");
        self.export = Some(self.services.save_file(&d));
    }

    /// Export as a binary glTF file (materials, images, skins and
    /// animations go with it: mesh::gltf_export).
    pub fn export_gltf(&mut self) {
        let d = self.dialog("Export as glTF").filter("glTF binary", &["*.glb"]).name("scene.glb");
        self.export_gltf = Some(self.services.save_file(&d));
    }

    /// Write a saved or exported file (on the web: a download) and say so.
    fn written(&mut self, path: &Path, bytes: impl AsRef<[u8]>, title: &str) {
        if let Err(e) = rf_services::write_file(path, bytes.as_ref()) {
            crate::warn(&e.to_string());
            return;
        }
        // (a page has no notifications: the browser shows the download)
        if cfg!(target_arch = "wasm32") {
            return;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let n = rf_services::Notification::new(title, &name).icon("document-save").action("show", "Show folder");
        self.saved = Some((self.services.notify(&n), path.to_path_buf()));
    }

    /// Answers of the dialogs and notifications.
    pub fn events(&mut self, ui: &mut Ui, doc: &mut Doc, loader: &mut Loader) {
        use rf_services::Event;
        // (the profiler is an add-in of the UI: `rf_app::tools`; not on the web)
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(p) = &mut self.profiler {
            rf_app::tools::with_profiler(ui, |tool, _| p.ask(&mut tool.tool, &mut self.services));
        }
        for e in self.services.take_events() {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let profilers = self.profiler.as_mut().and_then(|p| rf_app::tools::with_profiler(ui, |tool, ui| p.answer(&mut tool.tool, ui, &e)));
                if profilers == Some(true) {
                    continue;
                }
            }
            match e {
                Event::Files { request, paths } if Some(request) == self.open => loader.open_all(ui, &paths, false),
                Event::Files { request, paths } if self.image.is_some_and(|i| i.0 == request) => {
                    if let (Some(path), Some((_, material, slot))) = (paths.first(), self.image.take()) {
                        loader.open_image(ui, path, material, slot);
                    }
                }
                Event::Files { request, paths } if Some(request) == self.save => {
                    if let Some(path) = paths.first() {
                        self.written(path, doc.scene().save(), "Scene saved");
                    }
                }
                Event::Files { request, paths } if Some(request) == self.export_gltf => {
                    if let Some(path) = paths.first() {
                        self.written(path, mesh::gltf_export::export_glb(doc.scene()), "glTF exported");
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
                        crate::warn(&e.to_string());
                    }
                }
                Event::Failed { error, .. } => crate::warn(&error),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blob_url_of_the_web_is_loaded_as_it_is_and_named_after_its_fragment() {
        let blob = Path::new("blob:http://localhost:8000/1f2e#my%20scene.GLB");
        assert_eq!(url(blob), "blob:http://localhost:8000/1f2e#my%20scene.GLB");
        assert_eq!(file_name(blob), "my scene.GLB");
        assert_eq!(extension(blob), "glb");
        assert!(is_scene(blob));
        assert!(!is_scene(Path::new("blob:http://localhost:8000/9a#scene.bin")));
        let disk = Path::new("/tmp/a b/cube.obj");
        assert_eq!(url(disk), "file:///tmp/a b/cube.obj");
        assert_eq!(file_name(disk), "cube.obj");
        assert_eq!(extension(disk), "obj");
    }
}
