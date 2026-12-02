//! The system font index: parsing, matching, fallback and the cache.
//!
//! Most tests scan the three fonts in `assets/fonts`, so they give the same
//! result everywhere. The tests at the end use the real fonts of the
//! machine and pass quietly when a font is not there.

use rf_text::system::*;
use rf_text::{Font, FontBytes};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const ASSETS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts");
const FONTS: [&str; 3] = ["NotoSans-Regular.ttf", "NotoSans-Bold.ttf", "NotoSansMono-Regular.ttf"];

fn assets() -> FontIndex {
    FontIndex::scan(&[PathBuf::from(ASSETS)], None)
}

/// A fresh, empty directory for one test.
fn temp_dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("system_fonts").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Copy the asset fonts into `dir/fonts` and return that directory.
fn copy_fonts(dir: &Path) -> PathBuf {
    let fonts = dir.join("fonts");
    std::fs::create_dir_all(&fonts).unwrap();
    for name in FONTS {
        std::fs::copy(Path::new(ASSETS).join(name), fonts.join(name)).unwrap();
    }
    fonts
}

fn face<'a>(index: &'a FontIndex, family: &str, weight: u16) -> &'a FaceInfo {
    index.faces().iter().find(|f| f.family == family && f.weight == weight).expect("face not found")
}

#[test]
fn index_is_send_and_sync() {
    fn check<T: Send + Sync>() {}
    check::<FontIndex>();
    check::<FaceInfo>();
    check::<FontBytes>();
}

#[test]
fn faces_of_the_assets() {
    let index = assets();
    assert_eq!(index.faces().len(), 3);
    assert_eq!(index.file_count(), 3);
    assert_eq!(index.parsed_files(), 3);

    let regular = face(&index, "Noto Sans", 400);
    let bold = face(&index, "Noto Sans", 700);
    let mono = face(&index, "Noto Sans Mono", 400);
    assert!(regular.path.ends_with("NotoSans-Regular.ttf"));
    assert!(bold.path.ends_with("NotoSans-Bold.ttf"));
    for f in [regular, bold, mono] {
        assert_eq!((f.index, f.width, f.italic, f.color), (0, 5, false, false));
        assert_eq!(f.monospace, f.family == "Noto Sans Mono");
        let cov = &f.coverage;
        assert!(cov.contains('A') && cov.contains('é') && cov.contains('Ж'));
        assert!(!cov.contains('\u{4E00}') && !cov.contains('\u{10FFFF}'));
        assert!((2000..10000).contains(&cov.count()), "count {}", cov.count());
        // Sorted, merged ranges.
        assert!(cov.ranges().iter().all(|r| r.0 <= r.1));
        assert!(cov.ranges().windows(2).all(|w| w[0].1 + 1 < w[1].0));
        assert_eq!(cov.count(), cov.ranges().iter().map(|r| r.1 - r.0 + 1).sum::<u32>());
    }
    // The faces come in path order, whatever order the directory gives.
    let paths: Vec<_> = index.faces().iter().map(|f| f.path.clone()).collect();
    assert!(paths.is_sorted());
}

/// The coverage says exactly what `Font::glyph_id` says, for every character.
#[test]
fn coverage_agrees_with_font() {
    let index = assets();
    for f in index.faces() {
        let font = Font::from_bytes(std::fs::read(&f.path).unwrap()).unwrap();
        let mut count = 0;
        for c in (0..0x30000u32).filter_map(char::from_u32) {
            let has = font.glyph_id(c).is_some();
            assert_eq!(f.coverage.contains(c), has, "{} U+{:04X}", f.family, c as u32);
            count += has as u32;
        }
        assert_eq!(f.coverage.count(), count);
    }
}

#[test]
fn face_info_and_count() {
    let path: Arc<Path> = Path::new(ASSETS).join(FONTS[2]).into();
    let data = FontBytes::open(&path).unwrap();
    assert_eq!(face_count(&data), 1);
    assert_eq!(face_count(b"not a font"), 0);
    assert_eq!(face_count(&[]), 0);
    let info = face_info(&data, 0, path.clone()).unwrap();
    let index = assets();
    assert_eq!(&info, face(&index, "Noto Sans Mono", 400));
    assert!(face_info(&data, 1, path.clone()).is_none());
    assert!(face_info(b"not a font", 0, path).is_none());
}

#[test]
fn match_family_css_rules() {
    let index = assets();
    let want = Want::default();
    assert_eq!(want, Want { weight: 400, italic: false, monospace: false, serif: false, emoji: false });
    let family = |m: Match| (index.faces()[m.face].family.as_str(), index.faces()[m.face].weight);

    for name in ["Noto Sans", "noto sans", "NOTO SANS"] {
        let m = index.match_family(name, &want).unwrap();
        assert_eq!(family(m), ("Noto Sans", 400));
        assert!(!m.synth_bold && !m.synth_oblique);
    }
    let bold = index.match_family("noto sans", &Want { weight: 700, ..want }).unwrap();
    assert_eq!(family(bold), ("Noto Sans", 700));
    assert!(!bold.synth_bold && !bold.synth_oblique);

    // CSS weight rules with faces at 400 and 700.
    for (wanted, got) in [(100, 400), (300, 400), (450, 400), (500, 400), (501, 700), (600, 700), (900, 700)] {
        let m = index.match_family("Noto Sans", &Want { weight: wanted, ..want }).unwrap();
        assert_eq!(family(m).1, got, "weight {wanted}");
        assert!(!m.synth_bold);
    }

    let italic = index.match_family("Noto Sans", &Want { italic: true, ..want }).unwrap();
    assert_eq!(family(italic), ("Noto Sans", 400));
    assert!(italic.synth_oblique && !italic.synth_bold);

    let mono = index.match_family("Noto Sans Mono", &Want { weight: 700, ..want }).unwrap();
    assert_eq!(family(mono), ("Noto Sans Mono", 400));
    assert!(mono.synth_bold && !mono.synth_oblique);

    assert_eq!(index.match_family("No Such Family", &want), None);
    assert_eq!(index.match_family("", &want), None);
    assert_eq!(index.family_faces("NOTO sans").len(), 2);
    assert!(index.family_faces("nope").is_empty());
}

#[test]
fn match_generic_names() {
    let index = assets();
    let want = Want::default();
    let family = |name: &str| index.match_generic(name, &want).map(|m| index.faces()[m.face].family.as_str());
    assert_eq!(family("sans-serif"), Some("Noto Sans"));
    assert_eq!(family("Sans-Serif"), Some("Noto Sans"));
    assert_eq!(family("system-ui"), Some("Noto Sans"));
    assert_eq!(family("monospace"), Some("Noto Sans Mono"));
    assert_eq!(family("ui-monospace"), Some("Noto Sans Mono"));
    // Generic, but nothing of the list is here.
    assert_eq!(family("serif"), None);
    assert_eq!(family("emoji"), None);
    // Not a generic name.
    assert_eq!(family("Noto Sans"), None);
    let bold = index.match_generic("sans-serif", &Want { weight: 800, ..want }).unwrap();
    assert_eq!(index.faces()[bold.face].weight, 700);
}

#[test]
fn fallback_in_the_assets() {
    let index = assets();
    let want = Want::default();
    let pick = |c: char, want: Want| index.fallback(c, &want).map(|i| (index.faces()[i].family.as_str(), index.faces()[i].weight));
    assert_eq!(pick('A', want), Some(("Noto Sans", 400)));
    assert_eq!(pick('A', Want { weight: 700, ..want }), Some(("Noto Sans", 700)));
    assert_eq!(pick('A', Want { monospace: true, ..want }), Some(("Noto Sans Mono", 400)));
    assert_eq!(pick('A', Want { monospace: true, weight: 900, ..want }), Some(("Noto Sans Mono", 400)));
    // Emoji wanted, no colour font: the text rules decide.
    assert_eq!(pick('A', Want { emoji: true, ..want }), Some(("Noto Sans", 400)));
    // Box drawing is only in the mono font.
    assert_eq!(pick('\u{2500}', want), Some(("Noto Sans Mono", 400)));
    assert_eq!(pick('\u{4E00}', want), None);
    assert_eq!(index.fallback_for_locale('A', &want, "zh_CN.UTF-8"), index.fallback('A', &want));
}

#[test]
fn font_bytes() {
    let dir = temp_dir("font_bytes");
    let path = Path::new(ASSETS).join(FONTS[0]);
    let read = std::fs::read(&path).unwrap();
    let mapped = FontBytes::open(&path).unwrap();
    assert_eq!(&mapped[..], &read[..]);
    assert_eq!(mapped.is_mapped(), cfg!(unix));
    // Usable from another thread.
    let len = std::thread::spawn(move || mapped.len()).join().unwrap();
    assert_eq!(len, read.len());

    let empty = dir.join("empty.ttf");
    std::fs::write(&empty, b"").unwrap();
    let e = FontBytes::open(&empty).unwrap();
    assert!(e.is_empty() && !e.is_mapped());
    assert!(FontBytes::open(&dir.join("missing.ttf")).is_err());

    let owned = FontBytes::from(vec![1u8, 2, 3]);
    assert_eq!(&owned[..], &[1, 2, 3]);
    assert!(!owned.is_mapped());
}

#[test]
fn only_font_files_are_scanned() {
    let dir = temp_dir("only_fonts");
    let fonts = copy_fonts(&dir);
    let regular = std::fs::read(fonts.join(FONTS[0])).unwrap();
    // Other endings are skipped, also when the content is a font.
    for name in ["a.woff2", "b.pcf.gz", "c.ttf.bak", "ttf", "readme.txt"] {
        std::fs::write(fonts.join(name), &regular).unwrap();
    }
    // Font endings in any case are taken; in sub-directories as well.
    std::fs::create_dir_all(fonts.join("sub/deeper")).unwrap();
    std::fs::write(fonts.join("sub/deeper/UPPER.TTF"), &regular).unwrap();
    // Not a font, with a font ending: a file without faces.
    std::fs::write(fonts.join("broken.otf"), b"this is not a font").unwrap();
    std::fs::write(fonts.join("empty.ttc"), b"").unwrap();

    let index = FontIndex::scan(&[fonts.clone(), dir.join("missing")], None);
    assert_eq!(index.file_count(), 6);
    assert_eq!(index.faces().len(), 4);
    assert_eq!(index.family_faces("Noto Sans").len(), 3);
    // The same directory twice: every file still once.
    let twice = FontIndex::scan(&[fonts.clone(), fonts], None);
    assert_eq!(twice.faces(), index.faces());
}

#[cfg(unix)]
#[test]
fn symlinks_are_followed_once() {
    let dir = temp_dir("symlinks");
    let fonts = copy_fonts(&dir);
    // A link back to the directory itself, and a link to a font file.
    std::os::unix::fs::symlink(&fonts, fonts.join("loop")).unwrap();
    std::os::unix::fs::symlink(fonts.join(FONTS[0]), fonts.join("link.ttf")).unwrap();
    std::os::unix::fs::symlink(fonts.join("nowhere.ttf"), fonts.join("dangling.ttf")).unwrap();
    let index = FontIndex::scan(std::slice::from_ref(&fonts), None);
    // 3 fonts and 1 link, seen directly and once more through "loop".
    assert_eq!(index.faces().len(), 8);
}

#[test]
fn cache_round_trip() {
    let dir = temp_dir("cache");
    let fonts = [copy_fonts(&dir)];
    let cache = dir.join("made/on/demand/fonts.bin");

    let first = FontIndex::scan(&fonts, Some(&cache));
    assert_eq!((first.faces().len(), first.parsed_files()), (3, 3));
    assert!(cache.is_file());
    assert_eq!(first.faces(), FontIndex::scan(&fonts, None).faces());
    let written = std::fs::metadata(&cache).unwrap().modified().unwrap();

    // Nothing changed: no file is parsed, the cache is not written again.
    let second = FontIndex::scan(&fonts, Some(&cache));
    assert_eq!(second.parsed_files(), 0);
    assert_eq!(second.faces(), first.faces());
    assert_eq!(std::fs::metadata(&cache).unwrap().modified().unwrap(), written);
    let pick = second.fallback('A', &Want { monospace: true, ..Want::default() }).unwrap();
    assert_eq!(second.faces()[pick].family, "Noto Sans Mono");

    // A new modification time: only that file is parsed again.
    let touched = fonts[0].join(FONTS[1]);
    let later = std::time::UNIX_EPOCH + rf_util::time::unix_time() + std::time::Duration::from_secs(100);
    std::fs::File::options().write(true).open(&touched).unwrap().set_modified(later).unwrap();
    let third = FontIndex::scan(&fonts, Some(&cache));
    assert_eq!(third.parsed_files(), 1);
    assert_eq!(third.faces(), first.faces());
    assert_eq!(FontIndex::scan(&fonts, Some(&cache)).parsed_files(), 0);

    // A new size: the mono font takes the place of the bold one.
    std::fs::copy(fonts[0].join(FONTS[2]), &touched).unwrap();
    let swapped = FontIndex::scan(&fonts, Some(&cache));
    assert_eq!(swapped.parsed_files(), 1);
    assert_eq!(swapped.family_faces("Noto Sans Mono").len(), 2);
    assert_eq!(swapped.family_faces("Noto Sans").len(), 1);

    // A deleted file is gone, and nothing is parsed for that.
    std::fs::remove_file(&touched).unwrap();
    let fourth = FontIndex::scan(&fonts, Some(&cache));
    assert_eq!((fourth.faces().len(), fourth.parsed_files()), (2, 0));
    assert!(fourth.faces().iter().all(|f| *f.path != *touched));
    assert_eq!(FontIndex::scan(&fonts, Some(&cache)).faces(), fourth.faces());

    // A new file is parsed, the others come from the cache.
    std::fs::copy(Path::new(ASSETS).join(FONTS[1]), fonts[0].join("New.ttf")).unwrap();
    let fifth = FontIndex::scan(&fonts, Some(&cache));
    assert_eq!((fifth.faces().len(), fifth.parsed_files()), (3, 1));
    assert_eq!(FontIndex::scan(&fonts, Some(&cache)).parsed_files(), 0);

    // No temp file is left behind.
    let left: Vec<_> = std::fs::read_dir(cache.parent().unwrap()).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left, ["fonts.bin"]);
}

#[test]
fn bad_cache_is_ignored_and_rebuilt() {
    let dir = temp_dir("bad_cache");
    let fonts = [copy_fonts(&dir)];
    let cache = dir.join("fonts.bin");
    let good = FontIndex::scan(&fonts, Some(&cache));
    let bytes = std::fs::read(&cache).unwrap();

    let check = |content: &[u8], what: &str| {
        std::fs::write(&cache, content).unwrap();
        let index = FontIndex::scan(&fonts, Some(&cache));
        assert_eq!(index.parsed_files(), 3, "{what}");
        assert_eq!(index.faces(), good.faces(), "{what}");
        // The cache was written again, and it is good now.
        assert_eq!(std::fs::read(&cache).unwrap(), bytes, "{what}");
        assert_eq!(FontIndex::scan(&fonts, Some(&cache)).parsed_files(), 0, "{what}");
    };
    check(&[], "empty");
    check(b"garbage, not a cache file at all, but long enough for a header", "garbage");
    check(&bytes[..bytes.len() / 2], "half");
    check(&bytes[..bytes.len() - 1], "one byte short");
    check(&[&bytes[..], &[0]].concat(), "one byte long");
    // Cut at many lengths.
    for len in (0..bytes.len()).step_by(bytes.len() / 60 + 1).chain(0..64) {
        check(&bytes[..len], "cut");
    }
    // One wrong byte anywhere: version, counts, records, ranges, strings, hash.
    for at in (0..bytes.len()).step_by(bytes.len() / 80 + 1).chain(0..40).chain(bytes.len() - 9..bytes.len()) {
        let mut b = bytes.clone();
        b[at] ^= 0x41;
        check(&b, "flipped byte");
    }
    // Huge counts in the header must not lead to huge allocations.
    let mut b = bytes.clone();
    b[12..28].fill(0xFF);
    check(&b, "huge counts");
}

/// A tiny random number generator, so the test is the same on every run.
fn lcg(state: &mut u64) -> usize {
    *state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    (*state >> 33) as usize
}

#[test]
fn face_info_survives_broken_data() {
    let path: Arc<Path> = Path::new(ASSETS).join(FONTS[0]).into();
    let data = std::fs::read(&path).unwrap();
    let good = face_info(&data, 0, path.clone()).unwrap();

    // Cut short: every length at the start, then in steps.
    for len in (0..3000).chain((3000..data.len()).step_by(1021)) {
        let cut = &data[..len];
        let _ = face_count(cut);
        if let Some(f) = face_info(cut, 0, path.clone()) {
            assert!(f.coverage.count() <= good.coverage.count());
        }
        let _ = face_info(cut, 7, path.clone());
    }

    // Wrong bytes: in the table directory, in the cmap, and anywhere.
    let cmap = data.windows(4).take(600).position(|w| w == b"cmap").unwrap();
    let cmap_off = u32::from_be_bytes(data[cmap + 8..cmap + 12].try_into().unwrap()) as usize;
    let cmap_len = u32::from_be_bytes(data[cmap + 12..cmap + 16].try_into().unwrap()) as usize;
    let mut seed = 1;
    for round in 0..3000 {
        let mut bad = data.clone();
        for _ in 0..1 + round % 4 {
            let at = match round % 3 {
                0 => lcg(&mut seed) % 400,
                1 => cmap_off + lcg(&mut seed) % cmap_len,
                _ => lcg(&mut seed) % bad.len(),
            };
            bad[at] = lcg(&mut seed) as u8;
        }
        if let Some(f) = face_info(&bad, 0, path.clone()) {
            // Whatever came out is well-formed.
            assert!(f.coverage.ranges().iter().all(|r| r.0 <= r.1 && r.1 <= 0x10FFFF));
            assert!(f.coverage.ranges().windows(2).all(|w| w[0].1 + 1 < w[1].0));
            assert!((1..=1000).contains(&f.weight) && (1..=9).contains(&f.width));
        }
    }

    // A collection header that promises more faces than there are bytes.
    let mut ttc = b"ttcf\0\x01\0\0\xFF\xFF\xFF\xFF".to_vec();
    ttc.extend_from_slice(&[0; 64]);
    assert!(face_count(&ttc) <= 16);
    for i in 0..20 {
        assert!(face_info(&ttc, i, path.clone()).is_none());
    }
}

// ---------------------------------------------------------------------------
// The real fonts of this machine. Every check is skipped when the font it
// needs is not installed, so these pass on a machine without any fonts.

fn system() -> FontIndex {
    // No cache: the real cache of the user is not touched by tests.
    FontIndex::scan(&font_dirs(), None)
}

#[test]
fn system_dirs_and_cache_path() {
    let dirs = font_dirs();
    for (i, d) in dirs.iter().enumerate() {
        assert!(d.is_absolute());
        // No duplicates, and no directory inside another one.
        assert!(dirs.iter().enumerate().all(|(j, o)| i == j || !d.starts_with(o)), "{d:?}");
    }
    if let Some(p) = cache_path() {
        assert!(p.is_absolute() && p.ends_with("renderfi/fonts-v2.bin"));
    }
}

#[test]
fn system_index_is_sound() {
    let index = system();
    for f in index.faces() {
        assert!(!f.family.is_empty());
        assert!((1..=1000).contains(&f.weight) && (1..=9).contains(&f.width));
        assert!(f.coverage.ranges().windows(2).all(|w| w[0].1 + 1 < w[1].0), "{:?}", f.path);
    }
    // Every face of the index can be found again by its family.
    for (i, f) in index.faces().iter().enumerate() {
        assert!(index.family_faces(&f.family).contains(&(i as u32)));
        let m = index.match_family(&f.family, &Want { weight: f.weight, italic: f.italic, ..Want::default() }).unwrap();
        assert_eq!(index.faces()[m.face].family.to_lowercase(), f.family.to_lowercase());
    }
    // A second scan gives the same faces in the same order.
    assert_eq!(system().faces(), index.faces());
}

#[test]
fn system_fallback() {
    let index = system();
    let text = Want::default();
    let emoji = Want { emoji: true, ..text };
    let has = |family: &str| !index.family_faces(family).is_empty();
    let family = |c: char, want: &Want, locale: &str| {
        let i = index.fallback_for_locale(c, want, locale)?;
        assert!(index.faces()[i].coverage.contains(c));
        Some(index.faces()[i].family.as_str())
    };

    // A fallback is found exactly when some face has the character.
    for c in ['A', 'é', 'Ж', '\u{627}', '\u{4E2D}', '\u{D55C}', '\u{1F600}', '\u{2192}', '\u{E0B0}', '\u{10FFFD}'] {
        let any = index.faces().iter().any(|f| f.coverage.contains(c));
        for want in [text, emoji, Want { monospace: true, ..text }, Want { serif: true, weight: 700, italic: true, ..text }] {
            assert_eq!(family(c, &want, "en_US.UTF-8").is_some(), any, "U+{:04X}", c as u32);
            assert_eq!(index.fallback(c, &want), index.fallback(c, &want));
        }
    }

    if has("Noto Color Emoji") {
        assert_eq!(family('\u{1F600}', &emoji, ""), Some("Noto Color Emoji"));
        // Text is wanted: still some font, and a colour font only as a last choice.
        assert!(family('\u{1F600}', &text, "").is_some());
        assert_ne!(family('A', &text, ""), Some("Noto Color Emoji"));
    }
    if has("Noto Sans") {
        assert_eq!(family('A', &text, ""), Some("Noto Sans"));
        assert_eq!(family('Ж', &text, ""), Some("Noto Sans"));
        let i = index.fallback('A', &Want { weight: 700, ..text }).unwrap();
        assert!(index.faces()[i].weight >= 600);
    }
    if has("Noto Sans Mono") {
        assert_eq!(family('A', &Want { monospace: true, ..text }, ""), Some("Noto Sans Mono"));
    }
    if has("Noto Serif") {
        assert_eq!(family('A', &Want { serif: true, ..text }, ""), Some("Noto Serif"));
    }
    if has("Noto Sans Arabic") {
        assert_eq!(family('\u{627}', &text, ""), Some("Noto Sans Arabic"));
    }
    // The regional CJK variant follows the locale.
    let regions = [
        ("ja_JP.UTF-8", "JP"),
        ("en_US.UTF-8", "JP"),
        ("", "JP"),
        ("zh_CN.UTF-8", "SC"),
        ("zh_SG", "SC"),
        ("zh_TW.UTF-8", "TC"),
        ("zh_HK", "HK"),
        ("ko_KR.UTF-8", "KR"),
    ];
    for (locale, region) in regions {
        let sans = format!("Noto Sans CJK {region}");
        if has(&sans) {
            assert_eq!(family('\u{4E2D}', &text, locale), Some(sans.as_str()), "{locale}");
            // Latin does not come from a CJK font when another font has it.
            if has("Noto Sans") {
                assert_eq!(family('A', &text, locale), Some("Noto Sans"));
            }
        }
        let serif = format!("Noto Serif CJK {region}");
        if has(&serif) {
            assert_eq!(family('\u{4E2D}', &Want { serif: true, ..text }, locale), Some(serif.as_str()), "{locale}");
        }
    }
}

#[test]
fn system_generic_families() {
    let index = system();
    let want = Want::default();
    for generic in ["serif", "sans-serif", "monospace", "cursive", "fantasy", "system-ui", "ui-monospace", "emoji", "math"] {
        // May be None (nothing installed), but never a face out of range.
        if let Some(m) = index.match_generic(generic, &want) {
            assert!(m.face < index.faces().len());
            assert!(!m.synth_bold && !m.synth_oblique);
        }
    }
    assert_eq!(index.match_generic("no-such-generic", &want), None);
    if let Some(m) = index.match_generic("monospace", &want) {
        assert!(index.faces()[m.face].monospace);
    }
    if let Some(m) = index.match_generic("emoji", &want) {
        assert!(index.faces()[m.face].color);
    }
}
