//! Compile stages of script hosts, the cache of compiled artifacts, and
//! the sections that are built in the background (`<script defer>`,
//! `<script async>`).
//!
//! A host whose language compiles gives a [`ScriptCompiler`]
//! (`ScriptHost::compiler`). The engine then builds a section in two
//! steps: `compile` turns the text into an artifact (any thread), and
//! `ScriptHost::start` runs the artifact (the owner thread). Hosts without
//! a compiler build and start in `load` as before.
//!
//! - **The cache.** An artifact that the compiler can `save` as bytes is
//!   kept under a key made of the MIME type, the compiler's `version`
//!   and the text with its place in its file. A later build of the same
//!   text `restore`s it: first from memory, then from the assets
//!   (`rf-script-cache/KEY.rfsc`, made ahead of time by the bundle tool,
//!   see [`Ui::compile_scripts_ahead`]), then from the cache folder
//!   ([`Ui::set_script_cache_dir`]).
//! - **Background builds.** A `defer` or `async` section of a host with a
//!   compiler is built on a worker thread. The markup shows meanwhile, and
//!   actions for the section wait (`Scripts::waiting`). An `async`
//!   section starts as soon as it is built. A `defer` section starts when
//!   it is built, its markup is built, and the `defer` sections before it
//!   in the same document or component have started.
//! - **Errors.** The problems of a build that fails are the section's
//!   diagnostics, as for `load`.

use crate::script::{READY, ScriptCall, ScriptDiagnostic, ScriptId, ScriptSection, ScriptTiming};
use crate::{Action, NodeId, Ui};
use rf_markup::Pos;
use std::any::Any;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// What a compile stage made: the host's own type (a module, bytecode, a
/// closure). Only the host that made it reads it.
pub type ScriptArtifact = Box<dyn Any + Send>;

/// The folder of the assets where artifacts made ahead of time are:
/// `rf-script-cache/KEY.rfsc`.
pub const SCRIPT_CACHE_FOLDER: &str = "rf-script-cache";

/// What a compiler builds: the text of a section and where it is.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptJob {
    /// The section, or 0 for a build ahead of time.
    pub script: ScriptId,
    pub mime: String,
    pub source: String,
    /// The markup file or the `src` file the text is in.
    pub file: Option<String>,
    /// Where the text starts in `file` (line 1, column 1 for a `src` file).
    pub pos: Pos,
}

impl ScriptJob {
    pub fn of(section: &ScriptSection) -> ScriptJob {
        ScriptJob { script: section.id, mime: section.mime.clone(), source: section.source.clone(), file: section.file.clone(), pos: section.pos }
    }
}

/// The compile stage of a script host. All methods may run on any thread.
pub trait ScriptCompiler: Send + Sync {
    /// The version of the compiler and of the API it compiles against. A
    /// part of the cache key: change it when an old artifact would not fit.
    fn version(&self) -> String;

    /// Build a text into an artifact. Err: the problems, with places in
    /// the text (line and column from 1).
    fn compile(&self, job: &ScriptJob) -> Result<ScriptArtifact, Vec<ScriptDiagnostic>>;

    /// The artifact as bytes for the cache. None (the default): it is not
    /// kept.
    fn save(&self, artifact: &ScriptArtifact) -> Option<Vec<u8>> {
        let _ = artifact;
        None
    }

    /// An artifact from bytes of `save`. None: the bytes do not fit (the
    /// text is compiled again).
    fn restore(&self, job: &ScriptJob, bytes: &[u8]) -> Option<ScriptArtifact> {
        let _ = (job, bytes);
        None
    }
}

/// How often builds were compiled and how often they came from the cache.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScriptCacheStats {
    pub compiled: u64,
    pub restored: u64,
}

/// A build that is done: what the section starts from.
pub(crate) struct Built {
    result: Result<ScriptArtifact, Vec<ScriptDiagnostic>>,
}

/// A background build that ended, on its way to the owner thread.
struct Done {
    id: ScriptId,
    number: u64,
    key: u128,
    result: Result<ScriptArtifact, Vec<ScriptDiagnostic>>,
    /// New bytes for the cache.
    bytes: Option<Vec<u8>>,
    restored: bool,
}

#[derive(Default)]
pub(crate) struct Builds {
    memory: HashMap<u128, Arc<[u8]>>,
    dir: Option<PathBuf>,
    /// Made with the first background build (an app without one pays nothing).
    done: Option<Arc<Mutex<Vec<Done>>>>,
    next: u64,
    /// Background builds that have not reached the owner thread.
    running: usize,
    stats: ScriptCacheStats,
}

impl Builds {
    #[inline]
    pub(crate) fn running(&self) -> bool {
        self.running > 0
    }
}

/// The cache key: FNV-1a with 128 bits over the parts, each ended by a 0.
fn key(compiler_version: &str, job: &ScriptJob) -> u128 {
    let mut h: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    let mut eat = |bytes: &[u8]| {
        for &b in bytes.iter().chain(&[0]) {
            h ^= b as u128;
            h = h.wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
        }
    };
    eat(job.mime.as_bytes());
    eat(compiler_version.as_bytes());
    eat(job.file.as_deref().unwrap_or("").as_bytes());
    eat(format!("{}:{}", job.pos.line, job.pos.col).as_bytes());
    eat(job.source.as_bytes());
    h
}

fn file_name(key: u128) -> String {
    format!("{key:032x}.rfsc")
}

/// Restore from `cached` when it fits, else compile (and save). The second
/// value: new bytes for the cache.
fn build(compiler: &dyn ScriptCompiler, job: &ScriptJob, cached: Option<&[u8]>) -> (Result<ScriptArtifact, Vec<ScriptDiagnostic>>, Option<Vec<u8>>, bool) {
    if let Some(a) = cached.and_then(|bytes| compiler.restore(job, bytes)) {
        return (Ok(a), None, true);
    }
    match compiler.compile(job) {
        Ok(a) => {
            let bytes = compiler.save(&a);
            (Ok(a), bytes, false)
        }
        Err(problems) => (Err(problems), None, false),
    }
}

impl Ui {
    /// Keep compiled scripts in this folder too, so that the next start of
    /// the app takes them from there (None: in memory only). The folder is
    /// made when the first artifact is written.
    pub fn set_script_cache_dir(&mut self, dir: Option<PathBuf>) {
        self.scripts.build.dir = dir;
    }

    /// How many builds of script sections were compiled, and how many came
    /// from the cache.
    pub fn script_cache_stats(&self) -> ScriptCacheStats {
        self.scripts.build.stats
    }

    /// Is the section being built in the background, or built and waiting
    /// for its turn to start (`defer`)? Actions for it wait meanwhile.
    pub fn script_building(&self, id: ScriptId) -> bool {
        self.scripts.index(id).is_some_and(|i| self.scripts.entries[i].waiting())
    }

    /// The bytes of a cached artifact: from memory, the assets, the folder.
    fn cached_script(&mut self, key: u128) -> Option<Arc<[u8]>> {
        if let Some(b) = self.scripts.build.memory.get(&key) {
            return Some(b.clone());
        }
        let name = file_name(key);
        let bytes = self
            .read_asset(&format!("{SCRIPT_CACHE_FOLDER}/{name}"))
            .or_else(|| self.scripts.build.dir.as_ref().and_then(|d| std::fs::read(d.join(&name)).ok()))?;
        let bytes: Arc<[u8]> = bytes.into();
        self.scripts.build.memory.insert(key, bytes.clone());
        Some(bytes)
    }

    fn store_script(&mut self, key: u128, bytes: Vec<u8>) {
        if let Some(dir) = &self.scripts.build.dir {
            // (a cache that cannot be written is only slower)
            let path = dir.join(file_name(key));
            let tmp = dir.join(format!("{}.tmp", file_name(key)));
            let _ = std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&tmp, &bytes)).and_then(|_| std::fs::rename(&tmp, &path));
        }
        self.scripts.build.memory.insert(key, bytes.into());
    }

    fn count(&mut self, restored: bool) {
        let s = &mut self.scripts.build.stats;
        if restored { s.restored += 1 } else { s.compiled += 1 }
    }

    /// Build a section now, on the owner thread (from the cache when it can).
    pub(crate) fn build_now(&mut self, compiler: &Arc<dyn ScriptCompiler>, section: &ScriptSection) -> Result<ScriptArtifact, Vec<ScriptDiagnostic>> {
        let job = ScriptJob::of(section);
        let key = key(&compiler.version(), &job);
        let cached = self.cached_script(key);
        let (result, bytes, restored) = build(&**compiler, &job, cached.as_deref());
        self.count(restored);
        if let Some(b) = bytes {
            self.store_script(key, b);
        }
        result
    }

    /// Start a background build of a fresh `defer` or `async` section.
    /// False: its host does not compile (the section then starts when its
    /// markup is built).
    pub(crate) fn build_in_background(&mut self, id: ScriptId) -> bool {
        let Some(i) = self.scripts.index(id) else { return false };
        let section = self.scripts.entries[i].section.clone();
        let Some(compiler) = self.scripts.host(&section.mime).and_then(|h| h.compiler()) else { return false };
        let job = ScriptJob::of(&section);
        let key = key(&compiler.version(), &job);
        let cached = self.cached_script(key);
        let b = &mut self.scripts.build;
        b.next += 1;
        b.running += 1;
        let (number, done) = (b.next, b.done.get_or_insert_with(Default::default).clone());
        self.scripts.entries[i].building = number;
        crate::pool::detached(move || {
            let (result, bytes, restored) = build(&*compiler, &job, cached.as_deref());
            if let Ok(mut d) = done.lock() {
                d.push(Done { id, number, key, result, bytes, restored });
            }
        });
        true
    }

    /// Seconds until the next look at background builds (`next_frame_in`).
    pub(crate) fn script_wait(&self) -> Option<f64> {
        self.scripts.build.running().then_some(0.005)
    }

    /// Take the background builds that ended, and start what may start.
    pub(crate) fn poll_builds(&mut self) {
        let Some(shared) = &self.scripts.build.done else { return };
        let done: Vec<Done> = match shared.lock() {
            Ok(mut d) => std::mem::take(&mut *d),
            Err(_) => return,
        };
        if done.is_empty() {
            return;
        }
        for d in done {
            self.scripts.build.running -= 1;
            self.count(d.restored);
            if let Some(bytes) = d.bytes {
                self.store_script(d.key, bytes);
            }
            // (a build of a text that changed meanwhile, or of a section
            // that is gone, is dropped)
            if let Some(i) = self.scripts.index(d.id)
                && self.scripts.entries[i].building == d.number
            {
                let e = &mut self.scripts.entries[i];
                e.building = 0;
                e.built = Some(Built { result: d.result });
            }
        }
        self.start_built();
    }

    /// Start the sections whose background build is done and whose turn
    /// it is.
    pub(crate) fn start_built(&mut self) {
        loop {
            let entries = &self.scripts.entries;
            let next = entries.iter().enumerate().position(|(i, e)| {
                if e.built.is_none() || !e.placed {
                    return false;
                }
                // defer keeps the order of the document: the defer
                // sections before it in the same place have started
                e.section.timing != ScriptTiming::Defer
                    || !entries[..i].iter().any(|o| o.section.timing == ScriptTiming::Defer && o.waiting() && o.section.component == e.section.component && o.section.root == e.section.root)
            });
            let Some(i) = next else { return };
            let e = &mut self.scripts.entries[i];
            let Some(built) = e.built.take() else { return };
            let section = e.section.clone();
            let id = section.id;
            let started = match (built.result, self.scripts.host(&section.mime)) {
                (Ok(artifact), Some(host)) => host.start(self, &section, artifact, None),
                (Ok(_), None) => Err(Vec::new()),
                (Err(problems), host) => {
                    if let Some(host) = host {
                        host.compile_failed(self, &section, &problems);
                    }
                    Err(problems)
                }
            };
            match started {
                Ok(()) => {
                    let Some(i) = self.scripts.index(id) else { continue };
                    self.scripts.entries[i].running = true;
                    // a document's script: its tree is built already
                    let root = self.scripts.entries[i].section.root;
                    if section.component.is_none() && !root.is_null() && self.ctx.node(root).is_some() {
                        let action = Action { name: READY.into(), event: READY, node: root, target: root, ..Default::default() };
                        self.call_script(id, &ScriptCall { name: READY, instance: NodeId::default(), action: &action });
                    }
                }
                Err(problems) => {
                    for d in problems {
                        self.report_script_diagnostic(id, d);
                    }
                }
            }
        }
    }

    /// Build every script section of the markup files of the assets ahead
    /// of time, for hosts with a compiler that can save: what the bundle
    /// tool puts into a release bundle. Returns the files to add to the
    /// assets (`rf-script-cache/KEY.rfsc` and the bytes), and the problems
    /// (`file:line: message`). A section whose host does not compile is
    /// left out.
    pub fn compile_scripts_ahead(&mut self) -> (Vec<(String, Vec<u8>)>, Vec<String>) {
        let (mut files, mut problems) = (Vec::new(), Vec::new());
        for path in self.asset_list("") {
            let ext = path.rsplit_once('.').map_or("", |(_, e)| e).to_ascii_lowercase();
            if !matches!(ext.as_str(), "rfml" | "html" | "htm") {
                continue;
            }
            let Some(text) = self.read_asset(&path).map(|b| String::from_utf8_lossy(&b).into_owned()) else { continue };
            let doc = match rf_markup::parse_document_with(&text, self.parse_options()) {
                Ok(d) => d,
                Err(e) => {
                    problems.extend(e.iter().map(|d| format!("{path}:{}: {}", d.pos, d.message)));
                    continue;
                }
            };
            for b in doc.scripts {
                let mime = if b.mime.is_empty() && doc.html { "text/javascript".to_string() } else { b.mime.clone() };
                let Some(compiler) = self.scripts.host(&mime).and_then(|h| h.compiler()) else { continue };
                let (source, file, pos) = match &b.src {
                    None => (b.text.clone(), Some(path.clone()), b.pos),
                    Some(src) => match crate::assets::resolve(Some(&path), src).ok().and_then(|p| self.read_asset(&p).map(|t| (p, t))) {
                        Some((p, t)) => (String::from_utf8_lossy(&t).into_owned(), Some(p), Pos { line: 1, col: 1 }),
                        None => {
                            problems.push(format!("{path}:{}: <script src=\"{src}\">: not found in the assets", b.tag_pos));
                            continue;
                        }
                    },
                };
                let job = ScriptJob { script: ScriptId(0), mime, source, file, pos };
                let name = format!("{SCRIPT_CACHE_FOLDER}/{}", file_name(key(&compiler.version(), &job)));
                if files.iter().any(|(n, _)| *n == name) {
                    continue; // (the same text in the same place)
                }
                match compiler.compile(&job) {
                    Ok(a) => match compiler.save(&a) {
                        Some(bytes) => files.push((name, bytes)),
                        None => problems.push(format!("{}: the host of {} cannot save what it compiles", job.file.as_deref().unwrap_or(&path), job.mime)),
                    },
                    Err(e) => {
                        let at = |d: &ScriptDiagnostic| if d.line == 1 { (pos.line, pos.col + d.col.max(1) - 1) } else { (pos.line + d.line.max(1) - 1, d.col) };
                        let file = job.file.as_deref().unwrap_or(&path);
                        problems.extend(e.iter().map(|d| format!("{file}:{}:{}: {}", at(d).0, at(d).1, d.message)));
                    }
                }
            }
        }
        (files, problems)
    }
}
