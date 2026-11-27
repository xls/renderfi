//! The counting allocator (feature `alloc`):
//! `cargo test -p rf-trace --features alloc --test alloc`.
#![cfg(feature = "alloc")]

// region: memory-alloc
// In the program (main.rs), once: every allocation of the process is counted.
#[global_allocator]
static ALLOC: rf_trace::alloc::CountingAlloc = rf_trace::alloc::CountingAlloc::SYSTEM;
// endregion

#[test]
fn heap_and_allocations_per_zone() {
    let before = rf_trace::heap().expect("the counting allocator is installed");
    let v: Vec<Vec<u8>> = (0..100).map(|_| vec![0u8; 1000]).collect();
    let during = rf_trace::heap().unwrap();
    assert!(during.live >= before.live + 100_000, "{before:?} {during:?}");
    assert!(during.allocs >= before.allocs + 100);
    drop(v);
    let after = rf_trace::heap().unwrap();
    assert!(after.live < during.live);

    rf_trace::set_enabled(true);
    let mut collector = rf_trace::Collector::new(10.0);
    {
        rf_trace::zone!("makes 50 boxes");
        let boxes: Vec<Box<u64>> = (0..50).map(Box::new).collect();
        std::hint::black_box(&boxes);
    }
    {
        rf_trace::zone!("makes none");
        std::hint::black_box(1 + 1);
    }
    rf_trace::frame_mark();
    rf_trace::frame_mark();
    collector.collect();
    rf_trace::set_enabled(false);
    let capture = collector.capture();
    let by_zone = capture.allocs_by_zone(0, u64::MAX);
    let row = by_zone.iter().find(|r| capture.name(r.0) == "makes 50 boxes").expect("the zone's allocations");
    // 50 boxes and the vector (which may grow a few times)
    assert!(row.1 >= 51, "{row:?}");
    assert!(row.2 >= 50 * 8);
    assert!(!by_zone.iter().any(|r| capture.name(r.0) == "makes none"));
    // the frame marks wrote the heap counter
    assert!(capture.counters.iter().any(|t| capture.name(t.name) == "heap bytes"));
}
