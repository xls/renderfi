//! The fonts installed on this system, found without libfontconfig.
//!
//! [`FontIndex::load`] walks the font directories ([`font_dirs`]), reads a
//! few tables of every font file and keeps one [`FaceInfo`] per face. The
//! result is stored in a cache file ([`cache_path`]). The next start only
//! lists the directories and parses the files that are new or changed.
//!
//! The index answers three questions:
//!
//! - [`FontIndex::match_family`]: the face of a named family for a weight
//!   and style (CSS font matching: width, then style, then weight).
//! - [`FontIndex::match_generic`]: the same for a CSS generic family
//!   ("serif", "monospace", ...), from built-in lists of well-known families.
//! - [`FontIndex::fallback`]: the best face that has a given character.
//!
//! # Fallback ranking
//!
//! Among the faces that have the character, the first difference in this
//! list decides:
//!
//! 1. With `want.emoji`: colour faces first. Among them "Noto Color Emoji",
//!    then Twemoji, "Apple Color Emoji", "Segoe UI Emoji", "JoyPixels",
//!    "OpenMoji Color", then any other colour face.
//! 2. Normal fonts before last-resort and icon fonts ("Last Resort",
//!    "Unifont", "Nerd Font", "Font Awesome", "Material Icons", ...). For
//!    private use characters (U+E000..U+F8FF, U+F0000 and up) icon fonts are
//!    as good as others.
//! 3. Without `want.emoji`: faces without colour before colour faces.
//! 4. The family class. `want.monospace`: monospace faces, then "Noto Sans
//!    Mono...", then "Noto Sans...". `want.serif`: "Noto Serif...", then
//!    other serif names. Else: "Noto Sans...", then other known sans
//!    families, then the rest; monospace and serif faces last.
//! 5. For Han, kana, Hangul and CJK punctuation: the regional variant of
//!    the locale ("... SC" for `zh_CN`, "TC" for `zh_TW`, "HK" for `zh_HK`,
//!    "KR" for `ko`, "JP" for everything else). For all other characters:
//!    CJK families last.
//! 6. Normal width, and no "Condensed", "Narrow", "Compressed", "Display"
//!    or " UI" in the name.
//! 7. The weight nearest to `want.weight`.
//! 8. Italic as wanted.
//! 9. Family name, then path, then face index. So the result never depends
//!    on the order the files were found in.
//!
//! # Known gaps
//!
//! - Variable fonts are one face with their default weight.
//! - Windows and macOS only list their font folders (see `os.rs`).

mod cache;
pub(crate) mod face;
mod os;
mod rank;
pub use rank::weight_distance;

use crate::FontBytes;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// One face of an installed font file.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceInfo {
    /// The font file. Shared by the faces of one collection (.ttc).
    pub path: Arc<Path>,
    /// Face index in a collection (0 for plain fonts).
    pub index: u32,
    /// Typographic family (name id 16, else 1).
    pub family: String,
    /// OS/2 usWeightClass, 1..=1000 (400 when missing).
    pub weight: u16,
    /// OS/2 usWidthClass, 1..=9 (5 is normal, also when missing).
    pub width: u8,
    /// OS/2 fsSelection ITALIC or OBLIQUE bit, else head.macStyle.
    pub italic: bool,
    /// post.isFixedPitch is set (or the OS/2 PANOSE proportion is 9).
    pub monospace: bool,
    /// Has a COLR, CBDT, sbix or `SVG ` table.
    pub color: bool,
    /// The code points of the chosen cmap.
    pub coverage: Coverage,
}

/// Sorted, merged, inclusive code point ranges.
///
/// Cheap to clone: the ranges of all faces of an index live in one shared
/// buffer, and this is a part of it.
#[derive(Clone, Default)]
pub struct Coverage {
    all: Arc<[(u32, u32)]>,
    start: u32,
    len: u32,
}

impl Coverage {
    /// Whether the font has a glyph for `c`.
    pub fn contains(&self, c: char) -> bool {
        let c = c as u32;
        let r = self.ranges();
        // The first range that ends at or after `c`.
        let i = r.partition_point(|&(_, end)| end < c);
        r.get(i).is_some_and(|&(start, _)| start <= c)
    }
    /// Number of code points.
    pub fn count(&self) -> u32 {
        self.ranges().iter().fold(0u32, |n, &(a, b)| n.saturating_add(b.saturating_sub(a).saturating_add(1)))
    }
    pub fn ranges(&self) -> &[(u32, u32)] {
        self.all.get(self.start as usize..self.start as usize + self.len as usize).unwrap_or(&[])
    }
}

impl PartialEq for Coverage {
    fn eq(&self, other: &Self) -> bool {
        self.ranges() == other.ranges()
    }
}

impl std::fmt::Debug for Coverage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Coverage({} ranges, {} code points)", self.len, self.count())
    }
}

/// What kind of font is wanted (for matching and fallback).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Want {
    pub weight: u16,
    pub italic: bool,
    pub monospace: bool,
    pub serif: bool,
    pub emoji: bool,
}

impl Default for Want {
    /// Weight 400, everything else off.
    fn default() -> Self {
        Want { weight: 400, italic: false, monospace: false, serif: false, emoji: false }
    }
}

/// The match for a family name: the face and what must be synthesized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    /// Index into [`FontIndex::faces`].
    pub face: usize,
    /// Bold is wanted (600 or more) and the face is lighter than 600.
    pub synth_bold: bool,
    /// Italic is wanted and the face is upright.
    pub synth_oblique: bool,
}

/// A font file the index knows. Kept to tell changed files from unchanged ones.
#[derive(Clone, Debug)]
pub(crate) struct FileRec {
    pub path: Arc<Path>,
    pub size: u64,
    /// Modification time: seconds since 1970 and nanoseconds.
    pub mtime: (i64, u32),
    pub first_face: u32,
    pub face_count: u32,
}

/// Per face, for the fallback: the traits of the family and its place
/// among all family names in a-z order. Built on the first fallback call.
struct FallbackData {
    faces: Vec<(u32, u32)>,
}

/// The installed fonts: all faces, and a family name lookup.
///
/// `Send + Sync`. All lookups take `&self`.
pub struct FontIndex {
    faces: Vec<FaceInfo>,
    /// Sorted by path. `faces` follows this order.
    files: Vec<FileRec>,
    /// Lowercase family name -> faces.
    families: HashMap<String, Vec<u32>>,
    /// The one buffer all coverages point into.
    ranges: Arc<[(u32, u32)]>,
    fallback: OnceLock<FallbackData>,
    locale: String,
    parsed: usize,
}

impl std::fmt::Debug for FontIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontIndex")
            .field("files", &self.files.len())
            .field("faces", &self.faces.len())
            .field("families", &self.families.len())
            .finish()
    }
}

impl FontIndex {
    /// The fonts of this system. Uses the on-disk cache. Never fails: an
    /// unreadable directory or file is skipped.
    pub fn load() -> FontIndex {
        FontIndex::scan(&font_dirs(), cache_path().as_deref())
    }

    /// Scan `dirs` (recursively) for .ttf, .otf, .ttc and .otc files.
    ///
    /// `cache`: the cache file to read, and to write again when something
    /// changed. `None`: no cache. Files with the same path, size and
    /// modification time as in the cache are not opened.
    pub fn scan(dirs: &[PathBuf], cache: Option<&Path>) -> FontIndex {
        let found = walk(dirs);
        let cached = cache.and_then(cache::Cached::read);

        // Pair every found file with its cache entry. Both lists are sorted
        // by path, so one pass does it.
        let mut source: Vec<Option<usize>> = vec![None; found.len()];
        if let Some(c) = &cached {
            let mut ci = 0;
            for (f, src) in found.iter().zip(&mut source) {
                let path = f.path.as_os_str().as_encoded_bytes();
                while ci < c.file_count() && c.file(ci).path < path {
                    ci += 1;
                }
                if ci < c.file_count() {
                    let cf = c.file(ci);
                    if cf.path == path && cf.size == f.size && cf.mtime == f.mtime {
                        *src = Some(ci);
                    }
                }
            }
        }
        let todo: Vec<usize> = (0..found.len()).filter(|&i| source[i].is_none()).collect();
        let mut parsed = parse_files(&found, &todo).into_iter();
        let changed = !todo.is_empty() || cached.as_ref().is_none_or(|c| c.file_count() != found.len());

        // Put it together, file by file in path order.
        let mut b = Builder::default();
        for (f, src) in found.into_iter().zip(source) {
            let path: Arc<Path> = f.path.into();
            let first_face = b.faces.len() as u32;
            b.file_covs.clear();
            match (src, &cached) {
                (Some(ci), Some(c)) => {
                    let cf = c.file(ci);
                    for i in cf.first_face..cf.first_face + cf.face_count {
                        let face = c.face(i as usize);
                        let cov = &c.ranges[face.cov.0 as usize..(face.cov.0 + face.cov.1) as usize];
                        b.face(&path, face.index, face.family.to_owned(), face.weight, face.bits, cov);
                    }
                }
                _ => {
                    let Some(file) = parsed.next() else { continue };
                    for face in file.faces {
                        let cov = &file.ranges[face.cov.0 as usize..(face.cov.0 + face.cov.1) as usize];
                        b.face(&path, face.index, face.family, face.weight, face.bits, cov);
                    }
                }
            }
            let face_count = b.faces.len() as u32 - first_face;
            b.files.push(FileRec { path, size: f.size, mtime: f.mtime, first_face, face_count });
        }
        let index = b.finish(todo.len());
        if changed && let Some(path) = cache {
            // A cache that can not be written only costs time on the next start.
            let _ = cache::write(path, &index.files, &index.faces, &index.ranges);
        }
        index
    }

    pub fn faces(&self) -> &[FaceInfo] {
        &self.faces
    }

    /// Number of font files found (also files without a usable face).
    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    /// Number of font files that were opened and parsed by the scan that
    /// made this index (0 when the cache had them all).
    pub fn parsed_files(&self) -> usize {
        self.parsed
    }

    /// The faces of a family (the name in any case), as indexes into
    /// [`FontIndex::faces`]. Empty when the family is not installed.
    pub fn family_faces(&self, family: &str) -> &[u32] {
        self.families.get(&family.to_lowercase()).map_or(&[], |f| f)
    }

    /// CSS-style matching inside one family (the name in any case): the
    /// nearest width to normal, italic when wanted, then the nearest weight
    /// by the CSS font matching rules.
    ///
    /// `synth_bold`: a weight of 600 or more is wanted and the best face is
    /// below 600. `synth_oblique`: italic is wanted and the face is upright.
    pub fn match_family(&self, family: &str, want: &Want) -> Option<Match> {
        self.match_lower(&family.to_lowercase(), want)
    }

    fn match_lower(&self, family: &str, want: &Want) -> Option<Match> {
        let faces = self.families.get(family)?;
        // Ties go to the first face: faces are in path order.
        let best = *faces.iter().min_by_key(|&&i| rank::match_distance(&self.faces[i as usize], want))?;
        let face = &self.faces[best as usize];
        Some(Match {
            face: best as usize,
            synth_bold: want.weight >= 600 && face.weight < 600,
            synth_oblique: want.italic && !face.italic,
        })
    }

    /// A CSS generic family ("serif", "sans-serif", "monospace", "cursive",
    /// "fantasy", "system-ui", "ui-monospace", "emoji", "math", ...): the
    /// first installed family of a built-in list of well-known families.
    /// `None` when it is not a generic name or none of them is installed.
    pub fn match_generic(&self, generic: &str, want: &Want) -> Option<Match> {
        let lists = rank::generic_families(&generic.to_ascii_lowercase())?;
        lists.iter().flat_map(|l| l.iter()).find_map(|family| self.match_lower(family, want))
    }

    /// The best face that has `c`, as an index into [`FontIndex::faces`].
    /// See the ranking in the module docs. Uses the locale of the process
    /// (`LC_ALL`, `LC_CTYPE`, `LANG`) for CJK characters.
    pub fn fallback(&self, c: char, want: &Want) -> Option<usize> {
        self.fallback_for_locale(c, want, &self.locale)
    }

    /// Like [`FontIndex::fallback`], for a given locale ("ja_JP.UTF-8",
    /// "zh_CN", "ko", ...).
    pub fn fallback_for_locale(&self, c: char, want: &Want, locale: &str) -> Option<usize> {
        let data = self.fallback.get_or_init(|| self.fallback_data());
        let class = rank::CharClass::new(c, locale);
        // (score, family place, face): the highest score, then the lowest place.
        let mut best: Option<(u32, u32, usize)> = None;
        for (i, (face, &(traits, place))) in self.faces.iter().zip(&data.faces).enumerate() {
            let score = rank::score(face, traits, class, want);
            // The cheap test first: most faces can not win any more.
            if best.is_some_and(|(s, p, _)| (score, p) <= (s, place)) {
                continue;
            }
            if face.coverage.contains(c) {
                best = Some((score, place, i));
            }
        }
        best.map(|(_, _, i)| i)
    }

    fn fallback_data(&self) -> FallbackData {
        let mut names: Vec<&String> = self.families.keys().collect();
        rf_util::sort::sort(&mut names);
        let mut faces = vec![(0, 0); self.faces.len()];
        for (place, name) in names.into_iter().enumerate() {
            let traits = rank::family_traits(name);
            for &i in &self.families[name] {
                faces[i as usize] = (traits, place as u32);
            }
        }
        FallbackData { faces }
    }
}

/// Collects files, faces and ranges while an index is put together.
#[derive(Default)]
struct Builder {
    files: Vec<FileRec>,
    /// Faces with their coverage as (start, length) in `ranges`.
    faces: Vec<(FaceInfo, (u32, u32))>,
    ranges: Vec<(u32, u32)>,
    /// The coverages of the file being added: equal ones are stored once.
    file_covs: Vec<(u32, u32)>,
}

impl Builder {
    fn face(&mut self, path: &Arc<Path>, index: u32, family: String, weight: u16, bits: u16, cov: &[(u32, u32)]) {
        let same = |&&(start, len): &&(u32, u32)| &self.ranges[start as usize..(start + len) as usize] == cov;
        let place = match self.file_covs.iter().find(same) {
            Some(&place) => place,
            None => {
                let place = (self.ranges.len() as u32, cov.len() as u32);
                self.ranges.extend_from_slice(cov);
                self.file_covs.push(place);
                place
            }
        };
        let info = FaceInfo {
            path: path.clone(),
            index,
            family,
            weight,
            width: ((bits >> face::WIDTH_SHIFT) & 15) as u8,
            italic: bits & face::ITALIC != 0,
            monospace: bits & face::MONOSPACE != 0,
            color: bits & face::COLOR != 0,
            coverage: Coverage::default(),
        };
        self.faces.push((info, place));
    }

    fn finish(self, parsed: usize) -> FontIndex {
        let ranges: Arc<[(u32, u32)]> = self.ranges.into();
        let mut families: HashMap<String, Vec<u32>> = HashMap::new();
        let mut faces = Vec::with_capacity(self.faces.len());
        for (i, (mut info, (start, len))) in self.faces.into_iter().enumerate() {
            info.coverage = Coverage { all: ranges.clone(), start, len };
            families.entry(info.family.to_lowercase()).or_default().push(i as u32);
            faces.push(info);
        }
        FontIndex { faces, files: self.files, families, ranges, fallback: OnceLock::new(), locale: os::locale(), parsed }
    }
}

/// A font file found by the walk.
struct Found {
    path: PathBuf,
    size: u64,
    mtime: (i64, u32),
}

/// Directories deeper than this are not entered.
const MAX_DEPTH: u32 = 16;

/// All font files below `dirs`, sorted by path, each path once.
fn walk(dirs: &[PathBuf]) -> Vec<Found> {
    let mut out = Vec::new();
    for dir in dirs {
        walk_dir(dir, 0, false, &mut out);
    }
    rf_util::sort::sort_by(&mut out, |a, b| a.path.as_os_str().as_encoded_bytes().cmp(b.path.as_os_str().as_encoded_bytes()));
    out.dedup_by(|a, b| a.path == b.path);
    out
}

/// `linked`: we are inside a symlinked directory. Symlinked directories in
/// there are not followed, so link loops end.
fn walk_dir(dir: &Path, depth: u32, linked: bool, out: &mut Vec<Found>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        let name = entry.file_name();
        let font = is_font_name(name.as_encoded_bytes());
        if kind.is_file() && !font {
            continue;
        }
        let path = entry.path();
        // A symlink: look at what it points to.
        let meta = if kind.is_symlink() { std::fs::metadata(&path) } else { entry.metadata() };
        let Ok(meta) = meta else { continue };
        if meta.is_dir() {
            if depth < MAX_DEPTH && !(kind.is_symlink() && linked) {
                walk_dir(&path, depth + 1, linked || kind.is_symlink(), out);
            }
        } else if font && meta.is_file() {
            let mtime = match meta.modified().map(|t| t.duration_since(std::time::UNIX_EPOCH)) {
                Ok(Ok(d)) => (d.as_secs() as i64, d.subsec_nanos()),
                // Before 1970: count the seconds down.
                Ok(Err(e)) => (-(e.duration().as_secs() as i64), e.duration().subsec_nanos()),
                Err(_) => (0, 0),
            };
            out.push(Found { path, size: meta.len(), mtime });
        }
    }
}

/// Ends in .ttf, .otf, .ttc or .otc, in any case.
fn is_font_name(name: &[u8]) -> bool {
    name.len() > 4
        && [b".ttf", b".otf", b".ttc", b".otc"].iter().any(|ext| name[name.len() - 4..].eq_ignore_ascii_case(*ext))
}

/// With fewer files than this, threads cost more than they save.
const MIN_FILES_FOR_THREADS: usize = 8;

/// Parse the files `found[i]` for `i` in `todo`, in that order. On several
/// threads when there are many. A file that can not be read has no faces.
fn parse_files(found: &[Found], todo: &[usize]) -> Vec<face::FileFaces> {
    let parse = |i: usize| match FontBytes::open(&found[i].path) {
        Ok(data) => face::FileFaces::parse(&data),
        Err(_) => face::FileFaces::default(),
    };
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(todo.len() / MIN_FILES_FOR_THREADS);
    if threads < 2 {
        return todo.iter().map(|&i| parse(i)).collect();
    }
    // Every thread takes the next file that is not taken yet.
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut done: Vec<(usize, face::FileFaces)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let n = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(&i) = todo.get(n) else { break mine };
                        mine.push((n, parse(i)));
                    }
                })
            })
            .collect();
        workers.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
    });
    rf_util::sort::sort_by_key(&mut done, |d| d.0);
    done.into_iter().map(|d| d.1).collect()
}

/// Parse just what the index needs from one face (cheap: no outlines, no
/// GSUB). `None`: not a usable font, or no face `index`.
pub fn face_info(data: &[u8], index: u32, path: Arc<Path>) -> Option<FaceInfo> {
    let mut file = face::FileFaces::default();
    let face = file.face(data, index)?;
    let mut b = Builder::default();
    b.face(&path, face.index, face.family, face.weight, face.bits, &file.ranges);
    b.finish(0).faces.pop()
}

/// Number of faces in a font file: 1 for plain fonts, n for collections
/// (.ttc), 0 when it is not a font.
pub fn face_count(data: &[u8]) -> u32 {
    crate::font::face_count(data)
}

/// The font directories of this system.
pub fn font_dirs() -> Vec<PathBuf> {
    os::font_dirs()
}

/// Where the cache file lives: `$XDG_CACHE_HOME/renderfi/fonts-v2.bin`,
/// else `~/.cache/renderfi/fonts-v2.bin`. `None` when there is no home.
pub fn cache_path() -> Option<PathBuf> {
    os::cache_path()
}
