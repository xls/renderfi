//! What a change costs through the C API: one call per change against one
//! rfApplyCommands batch. The functions are called through pointers from
//! rfGetProcAddress, as a loader or a binding calls them, so nothing is
//! inlined across the boundary.
//!
//!   cargo run --release -p rf-capi --example call_overhead

use renderfi_c::generated::*;
use renderfi_c::{rfCreateContext, rfDestroyContext, rfGetProcAddress, rfIntern, rfLoadMarkup, rfSetRoot, rfUpdate};
use std::ffi::c_char;
use renderfi::time::Instant;

const N: usize = 20_000;
const ROUNDS: usize = 5;

/// A function by name, as its PFN_ type.
unsafe fn proc<T: Copy>(name: &str) -> T {
    let f = unsafe { rfGetProcAddress(name.as_ptr() as *const c_char, name.len()) }.expect(name);
    assert_eq!(std::mem::size_of::<T>(), std::mem::size_of_val(&f));
    unsafe { std::mem::transmute_copy(&f) }
}

/// The best time of `ROUNDS` runs of `f`, in nanoseconds per change.
fn best(mut f: impl FnMut()) -> f64 {
    (0..ROUNDS)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed().as_nanos() as f64 / N as f64
        })
        .fold(f64::MAX, f64::min)
}

fn main() {
    unsafe {
        let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 0 };
        let mut ctx: RfContext = std::ptr::null_mut();
        assert_eq!(rfCreateContext(&ci, &mut ctx), RF_SUCCESS);
        let markup = "<box/>";
        let mut root = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        let atom = |s: &str| rfIntern(ctx, s.as_ptr() as *const c_char, s.len());
        let (bx, opacity) = (atom("box"), atom("opacity"));

        let version: PFN_rfGetApiVersion = proc("rfGetApiVersion");
        let set: PFN_rfSetProperty = proc("rfSetProperty");
        let create: PFN_rfCreateNode = proc("rfCreateNode");
        let append: PFN_rfAppendChild = proc("rfAppendChild");
        let apply: PFN_rfApplyCommands = proc("rfApplyCommands");

        // nodes to change
        let mut info: RfNodeCreateInfo = std::mem::zeroed();
        (info.sType, info.typeName, info.typeNameLength) = (RF_STRUCTURE_TYPE_NODE_CREATE_INFO, b"box".as_ptr() as *const c_char, 3);
        let mut nodes = vec![0u64; N];
        for n in &mut nodes {
            assert_eq!(create(ctx, &info, n), RF_SUCCESS);
            assert_eq!(append(ctx, root, *n), RF_SUCCESS);
        }
        assert_eq!(rfUpdate(ctx, 800.0, 600.0), RF_SUCCESS);

        let empty = best(|| {
            let mut sum = 0u32;
            for _ in 0..N {
                sum = sum.wrapping_add(version());
            }
            std::hint::black_box(sum);
        });

        let mut value: RfValue = std::mem::zeroed();
        value.r#type = RF_VALUE_TYPE_FLOAT;
        let single = best(|| {
            for (i, &n) in nodes.iter().enumerate() {
                value.number[0] = (i % 100) as f64 / 100.0;
                assert_eq!(set(ctx, n, opacity, &value), RF_SUCCESS);
            }
        });

        let mut cmds: Vec<RfCommand> = vec![std::mem::zeroed(); N];
        let batched = best(|| {
            for (i, (c, &n)) in cmds.iter_mut().zip(&nodes).enumerate() {
                (c.sType, c.r#type, c.node, c.name) = (RF_STRUCTURE_TYPE_COMMAND, RF_COMMAND_SET_PROPERTY, n, opacity);
                c.value = value;
                c.value.number[0] = (i % 100) as f64 / 100.0;
            }
            assert_eq!(apply(ctx, cmds.as_ptr(), N as u32, std::ptr::null_mut()), RF_SUCCESS);
        });

        // making nodes: create + append per node against one batch
        let parent = nodes[0];
        let mut made = vec![0u64; N];
        let create_single = best(|| {
            for m in made.iter_mut() {
                assert_eq!(create(ctx, &info, m), RF_SUCCESS);
                assert_eq!(append(ctx, parent, *m), RF_SUCCESS);
            }
        });
        let mut make: Vec<RfCommand> = vec![std::mem::zeroed(); 2 * N];
        let mut made2 = vec![0u64; 2 * N];
        let create_batched = best(|| {
            for (i, pair) in make.chunks_mut(2).enumerate() {
                (pair[0].sType, pair[0].r#type, pair[0].name) = (RF_STRUCTURE_TYPE_COMMAND, RF_COMMAND_CREATE_NODE, bx);
                (pair[1].sType, pair[1].r#type, pair[1].node, pair[1].otherRef) = (RF_STRUCTURE_TYPE_COMMAND, RF_COMMAND_APPEND_CHILD, parent, 2 * i as u32 + 1);
            }
            assert_eq!(apply(ctx, make.as_ptr(), 2 * N as u32, made2.as_mut_ptr()), RF_SUCCESS);
        });

        println!("{N} changes, best of {ROUNDS} runs, ns per change:");
        println!("  empty call (rfGetApiVersion)          {empty:8.1}");
        println!("  rfSetProperty, one call each          {single:8.1}");
        println!("  rfApplyCommands, one batch            {batched:8.1}");
        println!("  rfCreateNode + rfAppendChild per node {create_single:8.1}");
        println!("  rfApplyCommands create + append       {create_batched:8.1}");
        rfDestroyContext(ctx);
    }
}
