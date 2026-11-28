//! Bug hunt: a mutation fuzzer for the `.rfb` archive reader.
//!
//! `BH_ITERS=200000 BH_SEED=3 cargo test -p rf-bundle --test bughunt_bundle -- --ignored --nocapture`

use rf_bundle::{Bundle, read_rfb, sign, write_rfb};
use std::alloc::{GlobalAlloc, Layout, System};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Track;
static MAX_ONE: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Track {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        MAX_ONE.fetch_max(l.size(), Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        MAX_ONE.fetch_max(l.size(), Ordering::Relaxed);
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        MAX_ONE.fetch_max(new, Ordering::Relaxed);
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

fn mutate(rng: &mut Rng, src: &[u8]) -> Vec<u8> {
    let mut v = src.to_vec();
    for _ in 0..1 + rng.below(3) {
        if v.is_empty() {
            break;
        }
        match rng.below(9) {
            0 => v.truncate(rng.below(v.len())),
            1 => {
                let a = rng.below(v.len());
                let n = rng.below(40).min(v.len() - a);
                let at = rng.below(v.len());
                let piece = v[a..a + n].to_vec();
                v.splice(at..at, piece);
            }
            2 => {
                let a = rng.below(v.len());
                let n = rng.below(16).min(v.len() - a);
                v.drain(a..a + n);
            }
            3 | 4 => {
                if v.len() >= 4 {
                    // mostly in the index at the start
                    let near = if rng.below(4) == 0 { usize::MAX } else { 80 };
                    let i = rng.below((v.len() - 3).min(near));
                    let x = [0u32, 1, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF, 0xFFFF_FFF0, 0x0001_0000, 0xFFFF, 0x00FF_FFFF, 12][rng.below(10)];
                    v[i..i + 4].copy_from_slice(&x.to_le_bytes());
                }
            }
            5 => {
                if v.len() >= 2 {
                    let i = rng.below((v.len() - 1).min(80));
                    let x = [0u16, 1, 0x7FFF, 0xFFFF, 0x100][rng.below(5)];
                    v[i..i + 2].copy_from_slice(&x.to_le_bytes());
                }
            }
            6 => {
                // a path character
                let i = rng.below(v.len().min(80));
                v[i] = *b"/.\\\0:\xFF\x80 a"[..].get(rng.below(9)).unwrap();
            }
            7 => {
                let i = rng.below(v.len());
                v[i] ^= 1 << rng.below(8);
            }
            _ => {
                let i = rng.below(v.len());
                v[i] = rng.next() as u8;
            }
        }
    }
    v
}

fn seeds() -> Vec<Vec<u8>> {
    let files = vec![
        ("a.rfml".to_string(), b"<box/>".to_vec()),
        ("css/b.css".to_string(), vec![b'x'; 9000]),
        ("img/c.bin".to_string(), (0..5000u32).map(|i| (i * 7 % 251) as u8).collect()),
        ("z".to_string(), Vec::new()),
    ];
    let plain = write_rfb(&files, true);
    let stored = write_rfb(&files[..2], false);
    let signed = sign::sign_rfb(&plain, &[3u8; 32]);
    let one = write_rfb(&[("a/../b".replace("/../", "/x/"), b"hello".to_vec())], true);
    vec![plain, stored, signed, one]
}

/// The reader never panics, never gives a path that leaves the root, never
/// gives data of a size other than the index says, and never takes more
/// memory than a small multiple of the file.
#[test]
#[ignore = "hunt: slow mutation fuzzer, run by hand"]
fn hunt_bundles() {
    let env = |k: &str| std::env::var(k).ok().and_then(|s| s.parse::<u64>().ok());
    let iters = env("BH_ITERS").unwrap_or(20_000);
    let mut rng = Rng(env("BH_SEED").unwrap_or(0xB06_0003) | 1);
    let seeds = seeds();
    let public = sign::public_key(&[3u8; 32]);
    let mut failures = Vec::new();
    let mut parsed = 0u64;
    for i in 0..iters {
        let bytes = mutate(&mut rng, &seeds[(i % seeds.len() as u64) as usize]);
        MAX_ONE.store(0, Ordering::Relaxed);
        let r = catch_unwind(AssertUnwindSafe(|| {
            let _ = read_rfb(&bytes);
            if sign::verify_rfb(&bytes, &public).is_ok() && bytes != seeds[2] {
                // (a change inside the trailer's magic makes it "not signed")
                panic!("a changed signed archive passes the signature check");
            }
            let Ok(b) = Bundle::from_rfb(bytes.clone()) else { return false };
            let paths: Vec<String> = b.paths().map(str::to_string).collect();
            for w in paths.windows(2) {
                assert!(w[0] < w[1], "paths are not sorted and unique: {:?} {:?}", w[0], w[1]);
            }
            for (path, _, raw_len, _) in b.entries().map(|e| (e.0.to_string(), e.1, e.2, e.3)).collect::<Vec<_>>() {
                assert!(!path.is_empty() && !path.starts_with('/') && !path.contains('\\') && !path.contains('\0'), "bad path {path:?}");
                assert!(path.split('/').all(|p| !p.is_empty() && p != "." && p != ".."), "bad path {path:?}");
                assert!(b.contains(&path), "a listed path is not found: {path:?}");
                if let Some(data) = b.get(&path) {
                    assert_eq!(data.len(), raw_len as usize, "{path:?}: data size differs from the index");
                }
            }
            true
        }));
        match r {
            Ok(true) => parsed += 1,
            Ok(false) => {}
            Err(p) => {
                let msg = p.downcast_ref::<String>().cloned().or(p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                failures.push(format!("panic: {msg}"));
            }
        }
        let one = MAX_ONE.load(Ordering::Relaxed);
        if one > 64 << 20 {
            failures.push(format!("one allocation of {} MiB for a file of {} bytes", one >> 20, bytes.len()));
        }
    }
    eprintln!("{parsed} of {iters} mutated archives were read");
    failures.sort();
    failures.dedup();
    for f in failures.iter().take(20) {
        eprintln!("FOUND {f}");
    }
    assert!(failures.is_empty(), "{} kinds of failure", failures.len());
}
