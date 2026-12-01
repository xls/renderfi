//! Animation and transition events from C: on-animationend comes from
//! rfNextAction as RF_ACTION_ANIMATION_END with the animation name.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::c_char;

fn context() -> RfContext {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
    let mut ctx: RfContext = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateContext(&ci, &mut ctx) }, RF_SUCCESS);
    ctx
}

fn text(p: *const c_char, len: usize) -> String {
    unsafe { std::str::from_utf8(std::slice::from_raw_parts(p as *const u8, len)).unwrap().to_string() }
}

#[test]
fn an_animation_end_comes_from_rf_next_action() {
    let ctx = context();
    let markup = r#"<box style="width: 200; height: 100" on-animationstart="anim" on-animationend="anim">
        <style>@keyframes fadeIn { from { opacity: 0 } to { opacity: 1 } } .a { width: 50; height: 50; animation: fadeIn 0.05s linear }</style>
        <box id="a" class="a"/>
      </box>"#;
    let mut root = 0;
    assert_eq!(unsafe { rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root) }, RF_SUCCESS);
    assert_eq!(unsafe { rfSetRoot(ctx, root) }, RF_SUCCESS);
    let mut got: Vec<(RfActionEvent, String, String, String, f32)> = Vec::new();
    // (the clock is the real one: update until the end came, at most 2 s)
    let start = renderfi::time::Instant::now();
    while !got.iter().any(|g| g.0 == RF_ACTION_ANIMATION_END) && start.elapsed().as_secs_f64() < 2.0 {
        assert_eq!(unsafe { rfUpdate(ctx, 200.0, 100.0) }, RF_SUCCESS);
        loop {
            let mut a: RfAction = unsafe { std::mem::zeroed() };
            if unsafe { rfNextAction(ctx, &mut a) } != RF_SUCCESS {
                break;
            }
            assert_eq!(a.payload.r#type, RF_VALUE_TYPE_STRING);
            got.push((a.event, text(a.name, a.nameLength), text(a.eventName, a.eventNameLength), text(a.payload.string, a.payload.stringLength), a.dx));
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!((got[0].0, &*got[0].1, &*got[0].2, &*got[0].3), (RF_ACTION_ANIMATION_START, "anim", "animationstart", "fadeIn"));
    assert_eq!((got[1].0, &*got[1].1, &*got[1].2, &*got[1].3), (RF_ACTION_ANIMATION_END, "anim", "animationend", "fadeIn"));
    assert!((got[1].4 - 0.05).abs() < 1e-4, "dx is the elapsed time: {}", got[1].4);
    unsafe { rfDestroyContext(ctx) };
}
