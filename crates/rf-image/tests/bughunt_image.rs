//! Bug hunt: a stronger mutation fuzzer for every image decoder.
//!
//! It differs from tests/fuzz.rs in three ways: it sets 16 and 32 bit
//! fields to extreme values, it runs with a pixel limit like a document
//! does, and it watches the largest single allocation and the time of each
//! decode. It collects all failures and prints one line per kind.
//!
//! Run a long hunt:
//! `BH_ITERS=3000 BH_SEED=7 cargo test -p rf-image --test bughunt_image -- --ignored --nocapture`

mod common;

use common::*;
use rf_image::{DecodeOptions, Registry, Source};
use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use rf_util::time::Instant;

/// Records the largest single request and the live total.
struct Track;
static MAX_ONE: AtomicUsize = AtomicUsize::new(0);
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Track {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        MAX_ONE.fetch_max(l.size(), Ordering::Relaxed);
        let live = LIVE.fetch_add(l.size(), Ordering::Relaxed) + l.size();
        PEAK.fetch_max(live, Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        MAX_ONE.fetch_max(l.size(), Ordering::Relaxed);
        let live = LIVE.fetch_add(l.size(), Ordering::Relaxed) + l.size();
        PEAK.fetch_max(live, Ordering::Relaxed);
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        MAX_ONE.fetch_max(new, Ordering::Relaxed);
        if new > l.size() {
            let live = LIVE.fetch_add(new - l.size(), Ordering::Relaxed) + new - l.size();
            PEAK.fetch_max(live, Ordering::Relaxed);
        } else {
            LIVE.fetch_sub(l.size() - new, Ordering::Relaxed);
        }
        unsafe { System.realloc(p, l, new) }
    }
}

#[global_allocator]
static A: Track = Track;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn mutate_once(rng: &mut Rng, v: &mut Vec<u8>, other: &[u8]) {
    if v.is_empty() {
        v.push(rng.next() as u8);
        return;
    }
    match rng.below(14) {
        0 => v.truncate(rng.below(v.len())),
        1 => {
            let a = rng.below(v.len());
            let n = rng.below(64).min(v.len() - a);
            let at = rng.below(v.len());
            let piece = v[a..a + n].to_vec();
            v.splice(at..at, piece);
        }
        2 => {
            let a = rng.below(v.len());
            let n = rng.below(32).min(v.len() - a);
            v.drain(a..a + n);
        }
        3 => {
            let i = rng.below(v.len().min(64));
            v[i] = [0, 1, 0x7F, 0x80, 0xFF][rng.below(5)];
        }
        // a 16 bit field to an extreme, both byte orders
        4 | 5 => {
            if v.len() >= 2 {
                let i = rng.below(v.len() - 1);
                let x = [0u16, 1, 2, 0x7FFF, 0x8000, 0xFFFF, 0xFFFE, 0x100][rng.below(8)];
                let b = if rng.below(2) == 0 { x.to_le_bytes() } else { x.to_be_bytes() };
                v[i..i + 2].copy_from_slice(&b);
            }
        }
        // a 32 bit field to an extreme, both byte orders
        6 | 7 => {
            if v.len() >= 4 {
                let i = rng.below(v.len() - 3);
                let x = [0u32, 1, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF, 0xFFFF_FFF0, 0x0001_0000, 0xFFFF, 0x4000_0000, 0x00FF_FFFF][rng.below(10)];
                let b = if rng.below(2) == 0 { x.to_le_bytes() } else { x.to_be_bytes() };
                v[i..i + 4].copy_from_slice(&b);
            }
        }
        // a piece of another seed
        8 => {
            if !other.is_empty() {
                let a = rng.below(other.len());
                let n = rng.below(48).min(other.len() - a);
                let at = rng.below(v.len());
                let end = (at + n).min(v.len());
                v.splice(at..end, other[a..a + n].iter().copied());
            }
        }
        // one bit
        9 => {
            let i = rng.below(v.len());
            v[i] ^= 1 << rng.below(8);
        }
        // add or subtract one
        10 => {
            let i = rng.below(v.len());
            v[i] = if rng.below(2) == 0 { v[i].wrapping_add(1) } else { v[i].wrapping_sub(1) };
        }
        _ => {
            for _ in 0..1 + rng.below(8) {
                let i = rng.below(v.len());
                v[i] = rng.next() as u8;
            }
        }
    }
}

fn mutate(rng: &mut Rng, src: &[u8], other: &[u8]) -> Vec<u8> {
    let mut v = src.to_vec();
    for _ in 0..1 + rng.below(3) {
        mutate_once(rng, &mut v, other);
    }
    v
}

fn seeds() -> Vec<(String, Vec<u8>)> {
    let dir = format!("{}/tests/data", env!("CARGO_MANIFEST_DIR"));
    let mut out: Vec<(String, Vec<u8>)> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| ![".py", ".sh", ".md"].iter().any(|e| n.ends_with(e)))
        .map(|n| (n.clone(), data(&n)))
        .collect();
    out.sort();
    let pal = bmp_palette(&[[0, 0, 0], [250, 0, 0], [0, 0, 250]]);
    let rle = [3, 1, 0, 0, 0, 2, 1, 0, 0, 3, 2, 1, 2, 0, 0, 1];
    out.push(("rle.bmp".into(), bmp_file(&bmp_info_header(4, 2, 8, 1, 3), &pal, &rle)));
    let masks: Vec<u8> = [0xF800u32, 0x07E0, 0x001F].iter().flat_map(|m| m.to_le_bytes()).collect();
    out.push(("f.bmp".into(), bmp_file(&bmp_info_header(3, -2, 16, 3, 0), &masks, &[0x00, 0xF8, 0xE0, 0x07, 0x1F, 0x00, 0, 0, 1, 2, 3, 4, 5, 6, 0, 0])));
    out.push(("p4.bmp".into(), bmp_file(&bmp_info_header(5, 3, 4, 0, 3), &pal, &[0x01, 0x20, 0x10, 0, 0x22, 0x11, 0, 0, 0x12, 0x01, 0x20, 0])));
    out.push(("p1.bmp".into(), bmp_file(&bmp_info_header(9, 2, 1, 0, 2), &pal[..8], &[0xAA, 0x80, 0, 0, 0x55, 0, 0, 0])));
    out.push(("t24.bmp".into(), bmp_file(&bmp_info_header(2, 2, 24, 0, 0), &[], &[1, 2, 3, 4, 5, 6, 0, 0, 7, 8, 9, 10, 11, 12, 0, 0])));
    let mut tga = vec![0u8, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 2, 0, 32, 0x28];
    tga.extend_from_slice(&[0x82, 10, 20, 30, 128, 0x00, 1, 2, 3, 255]);
    out.push(("a.tga".into(), tga));
    // colour mapped TGA
    let mut tga = vec![0u8, 1, 1, 0, 0, 2, 0, 24, 0, 0, 0, 0, 2, 0, 2, 0, 8, 0x20];
    tga.extend_from_slice(&[1, 2, 3, 4, 5, 6, 0, 1, 1, 0]);
    out.push(("m.tga".into(), tga));
    let mut qoi = b"qoif".to_vec();
    qoi.extend_from_slice(&3u32.to_be_bytes());
    qoi.extend_from_slice(&2u32.to_be_bytes());
    qoi.extend_from_slice(&[4, 0, 0xFF, 9, 8, 7, 100, 0xC1, 0x55, 0x80 | 36, 0x88, 0x05, 0, 0, 0, 0, 0, 0, 0, 1]);
    out.push(("a.qoi".into(), qoi));
    let mut hdr = b"#?RGBE\n\n+Y 2 +X 8\n".to_vec();
    for row in 0..2u8 {
        hdr.extend_from_slice(&[2, 2, 0, 8, 128 + 8, 64 * (row + 1), 8, 0, 16, 32, 48, 64, 80, 96, 112, 128 + 8, 0, 128 + 8, 129]);
    }
    out.push(("a.hdr".into(), hdr));
    let mut psd = b"8BPS\0\x01\0\0\0\0\0\0\0\x03\0\0\0\x02\0\0\0\x02\0\x08\0\x03".to_vec();
    psd.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    psd.extend_from_slice(&[0, 2, 0, 2, 0, 2, 0, 2, 0, 2, 0, 2, 0xFF, 7, 0xFF, 8, 0xFF, 9, 0xFF, 10, 0xFF, 11, 0xFF, 12]);
    out.push(("a.psd".into(), psd));
    let mut dds = b"DDS ".to_vec();
    let mut h = [0u32; 31];
    (h[0], h[1], h[2], h[3], h[18], h[19], h[20]) = (124, 0x1007, 4, 4, 32, 4, u32::from_le_bytes(*b"DXT5"));
    dds.extend(h.iter().flat_map(|x| x.to_le_bytes()));
    dds.extend_from_slice(&[255, 0, 0x49, 0x92, 0x24, 0x49, 0x92, 0x24, 0x00, 0xF8, 0x1F, 0x00, 0x55, 0, 0xAA, 0]);
    out.push(("a.dds".into(), dds));
    let png = png_file(2, 2, 8, 6, &[], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 4, 1, 1, 1, 1, 2, 2, 2, 2]);
    let mut ico = vec![0, 0, 1, 0, 1, 0, 2, 2, 0, 0, 1, 0, 32, 0];
    ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    ico.extend(png);
    out.push(("a.ico".into(), ico));
    // ICO with a BMP inside (DIB: height is doubled, an AND mask follows)
    let mut dib = bmp_info_header(2, 4, 32, 0, 0);
    dib.extend_from_slice(&[1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255]);
    dib.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
    let mut ico = vec![0, 0, 1, 0, 1, 0, 2, 2, 0, 0, 1, 0, 32, 0];
    ico.extend_from_slice(&(dib.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    ico.extend(dib);
    out.push(("b.ico".into(), ico));
    out
}

static LAST_PANIC: Mutex<String> = Mutex::new(String::new());

/// One kind of failure: the first input that showed it and how often.
struct Found {
    count: usize,
    name: String,
    bytes: Vec<u8>,
}

fn note(found: &mut BTreeMap<String, Found>, key: String, name: &str, bytes: &[u8]) {
    let e = found.entry(key).or_insert_with(|| Found { count: 0, name: name.into(), bytes: bytes.to_vec() });
    e.count += 1;
    if bytes.len() < e.bytes.len() {
        e.name = name.into();
        e.bytes = bytes.to_vec();
    }
}

/// The pixel limit of the hunt: 1 million pixels (4 MB of pixels).
const LIMIT: u64 = 1 << 20;
/// A single allocation over this is a finding under that limit.
const ALLOC_CAP: usize = 96 << 20;
/// A decode over this many seconds is a finding (seeds are tiny).
const TIME_CAP: f64 = 3.0;

fn hunt(iters: u64, seed: u64, only: Option<&str>) -> BTreeMap<String, Found> {
    std::panic::set_hook(Box::new(|info| {
        let loc = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let msg = info.payload().downcast_ref::<String>().cloned().or_else(|| info.payload().downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
        *LAST_PANIC.lock().unwrap() = format!("{loc}: {msg}");
    }));
    let reg = Registry::standard();
    let mut rng = Rng(seed | 1);
    let mut opts = DecodeOptions::default();
    opts.max_pixels = Some(LIMIT);
    let all = seeds();
    let mut found = BTreeMap::new();
    for (si, (name, seed_bytes)) in all.iter().enumerate() {
        if only.is_some_and(|o| !name.contains(o)) {
            continue;
        }
        for _ in 0..iters {
            let other = &all[rng.below(all.len())].1;
            let bytes = mutate(&mut rng, seed_bytes, other);
            let src = Source::from_bytes(&bytes, Some(name.clone().into()));
            for p in reg.candidates(&src) {
                MAX_ONE.store(0, Ordering::Relaxed);
                let t = Instant::now();
                let r = catch_unwind(AssertUnwindSafe(|| {
                    rf_image::with_pixel_limit(opts.max_pixels, || {
                        if let Ok(img) = p.decode(&src, &opts) {
                            assert_eq!(img.pixels().len(), (img.width() * img.height()) as usize, "wrong buffer size");
                            assert!(img.pixels().len() as u64 <= LIMIT, "still image over the pixel limit: {} x {}", img.width(), img.height());
                        }
                        if let Ok(Some(img)) = p.decode_deep(&src, &opts) {
                            assert_eq!(img.samples().len(), (img.width() * img.height() * 4) as usize, "wrong deep buffer size");
                        }
                        if let Ok(Some(mut anim)) = p.decode_animation(&src, &opts) {
                            for _ in 0..64 {
                                match anim.next_frame() {
                                    Ok(Some(f)) => {
                                        assert_eq!((f.image.width(), f.image.height()), (anim.width(), anim.height()), "frame size differs from canvas");
                                        assert!(f.image.pixels().len() as u64 <= LIMIT, "frame over the pixel limit");
                                    }
                                    _ => break,
                                }
                            }
                        }
                        let _ = p.probe(&src);
                    })
                }));
                let secs = t.elapsed().as_secs_f64();
                let one = MAX_ONE.load(Ordering::Relaxed);
                if r.is_err() {
                    let msg = LAST_PANIC.lock().unwrap().clone();
                    // the key: decoder + place, without the numbers of the message
                    let place = msg.split(": ").next().unwrap_or("").to_string();
                    note(&mut found, format!("PANIC {} at {place} [{}]", p.id(), msg.chars().take(160).collect::<String>().replace(|c: char| c.is_ascii_digit(), "#")), name, &bytes);
                }
                if one > ALLOC_CAP {
                    note(&mut found, format!("ALLOC {} over {} MiB", p.id(), ALLOC_CAP >> 20), name, &bytes);
                    eprintln!("alloc {} MiB in {} for {name} ({} bytes)", one >> 20, p.id(), bytes.len());
                }
                if secs > TIME_CAP {
                    note(&mut found, format!("SLOW {} over {TIME_CAP} s", p.id()), name, &bytes);
                    eprintln!("slow {secs:.1} s in {} for {name} ({} bytes)", p.id(), bytes.len());
                }
            }
        }
        let _ = si;
    }
    let _ = std::panic::take_hook();
    found
}

fn report(found: &BTreeMap<String, Found>, tag: &str) {
    for (i, (key, f)) in found.iter().enumerate() {
        let path = format!("/tmp/claude-1000/bh/bh-sec-img-{tag}-{i}.bin");
        let _ = std::fs::write(&path, &f.bytes);
        eprintln!("FOUND x{} {key}\n    first seed file {} ({} bytes) saved to {path}", f.count, f.name, f.bytes.len());
    }
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
}

/// Decode `bytes` with decoder `id` as the hunt does; the panic message, if any.
fn panic_of(id: &str, bytes: &[u8], name: &str) -> Option<String> {
    let reg = Registry::standard();
    let p = reg.decoder_by_id(id).unwrap().clone();
    let src = Source::from_bytes(bytes, Some(name.into()));
    let opts = DecodeOptions::default();
    let r = catch_unwind(AssertUnwindSafe(|| {
        let _ = p.decode(&src, &opts);
        if let Ok(Some(mut anim)) = p.decode_animation(&src, &opts) {
            while let Ok(Some(_)) = anim.next_frame() {}
        }
    }));
    r.err().map(|p| p.downcast_ref::<String>().cloned().or(p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default())
}

/// BUG (debug builds): `Canvas::draw` (anim.rs:198) computes
/// `r.x - x` and `r.y - y` for the row offset. `r` is the frame rectangle
/// clipped to the canvas, so for a frame that starts right of the canvas
/// (`x > width`) `r.x` is `width` and `r.x - x` goes below zero. With
/// overflow checks (debug builds) this panics: "attempt to subtract with
/// overflow". A release build wraps and then draws nothing, which is right.
/// So the same GIF or WebP animation plays in a release build and fails
/// ("the animation decoder failed") in a debug build.
///
/// The file: a GIF of 20 x 16 whose frame is at x = 512 (found by the hunt).
#[test]
#[ignore = "bug: an animation frame outside the canvas panics in debug builds"]
fn a_frame_outside_the_canvas_does_not_panic() {
    let gif = unhex("47494638396114001000f4000000000088117791226f993366a2445eaa5555b3664dbb7744c4883ccc9933d5ffffffff22e6cc1aeedd11f7ee09ffff00800080ff00000000ff00ff0000000000000000000000000000000000000000000000000000000000000000000000000021ff0b4e45545343415045322e30030102000021f904050a0000002c0002000014001000400559e0238e64591e68aa");
    assert_eq!(panic_of("gif", &gif, "a.gif"), None);
}

/// BUG (debug builds): the inverse DCT of lossy WebP multiplies a
/// coefficient by 35468 or 20091 in `i32` (`mul1`, `mul2`,
/// webp/lossy.rs:593 and 598). A damaged file gives coefficients large
/// enough for the product to pass `i32::MAX`. Debug builds panic ("attempt
/// to multiply with overflow"); release builds wrap, as libwebp does.
/// The file was found by the hunt (398 bytes).
#[test]
#[ignore = "bug: a large WebP coefficient overflows in debug builds"]
fn a_large_webp_coefficient_does_not_panic() {
    let webp = unhex("524946468601000057454250565038207a0100005008009d012a28001e003e9d3a9a48a5a322a1301aaaa8b013896c009d32bd7fbfbb5e2f6fa0c8bd1adf6901e8bc36ee9d6053d9364026a41cbaf3d4881d45f8d158e97c46398c9867b84c00ffffffff1ccf8ffc1935ca03bd410a8b766e7fffffff68594ac829ff7d5d086e8cccbb6dbc5cc2d8d7a209930a704857237150cf78d6bddfad1c00a072d5c4b4f17e606a1d1a3c12c19536bb95b00c1c654fc29b0853fa6f0fe268b480349c96b52f87f6968100d26a58448e78984724950279d44d8bfa25db397be721f6c7a79fde2197569c63b8e69108acd32ebe65c242eab7094e05986e19b40bced7edbff941ae715be344d7484081fc5810427ee4a89bde1383bf3bb407d43ddcbb626db2a77e8cee941539e1f48aa9ebadc7da3dfe675f5f7144dc7527df5f7a4b5fe432c03623c6256beb5ce527d62b1c8e2d1a7760a267a9a8a812e4175d7e0e70de50549d82ccd9816f71bccbe097a355dde27a094ba57799b067b08c9417df26f3b36decf9c3e43ff271e74036c000");
    assert_eq!(panic_of("webp", &webp, "a.webp"), None);
}

/// The long hunt. Not a bug by itself: it is ignored because it is slow.
/// It fails when it finds something; the lines above the failure say what.
#[test]
#[ignore = "bug: debug-build overflows in anim.rs and webp/lossy.rs (slow hunt, run by hand)"]
fn hunt_all_decoders() {
    let env = |k: &str| std::env::var(k).ok().and_then(|s| s.parse::<u64>().ok());
    let iters = env("BH_ITERS").unwrap_or(300);
    let seed = env("BH_SEED").unwrap_or(0xB06_0001);
    let only = std::env::var("BH_ONLY").ok();
    let found = hunt(iters, seed, only.as_deref());
    report(&found, &format!("s{seed}"));
    assert!(found.is_empty(), "{} kinds of failure, see above", found.len());
}
