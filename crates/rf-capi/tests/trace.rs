//! The profiling functions of the C API: zones and counters by name id,
//! frame marks, and a file to look at.

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::c_char;

fn name(text: &str) -> u32 {
    unsafe { rfTraceName(text.as_ptr() as *const c_char, text.len()) }
}

fn save(path: &std::path::Path) -> RfResult {
    let p = path.to_string_lossy();
    unsafe { rfTraceSave(p.as_ptr() as *const c_char, p.len()) }
}

#[test]
fn zones_and_counters_from_c_end_up_in_the_saved_trace() {
    let dir = std::env::temp_dir().join(format!("rf-capi-trace-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let json = dir.join("trace.json");
    // nothing was recorded yet: an error, not a file
    assert_ne!(save(&json), RF_SUCCESS);
    assert!(!json.exists());

    let (outer, inner, items) = (name("c.outer"), name("c.inner"), name("c.items"));
    assert!(outer != 0 && inner != 0 && outer != inner);
    assert_eq!(name("c.outer"), outer, "the same name has the same id");
    assert_eq!(unsafe { rfTraceName(std::ptr::null(), 4) }, 0);
    unsafe {
        // off: nothing is recorded
        rfTraceBegin(outer);
        rfTraceEnd();
        rfTraceSetEnabled(1);
        rfTraceFrameMark();
        for i in 0..3 {
            rfTraceBegin(outer);
            rfTraceBegin(inner);
            rfTraceCounter(items, 10.0 + i as f64);
            rfTraceEnd();
            rfTraceEnd();
            rfTraceFrameMark();
        }
        rfTraceEnd(); // one too many: ignored
        rfTraceBegin(0); // not a name: ignored
    }
    assert_eq!(save(&json), RF_SUCCESS);
    let binary = dir.join("trace.rftrace");
    assert_eq!(save(&binary), RF_SUCCESS);
    unsafe { rfTraceSetEnabled(0) };

    let text = std::fs::read_to_string(&json).unwrap();
    assert_eq!(text.matches("\"name\":\"c.outer\"").count(), 3);
    assert_eq!(text.matches("\"name\":\"c.inner\"").count(), 3);
    assert_eq!(text.matches("\"name\":\"c.items\"").count(), 3);
    assert_eq!(text.matches("\"name\":\"frame\"").count(), 3);
    assert!(std::fs::read(&binary).unwrap().starts_with(b"RFTRACE1"));
    let _ = std::fs::remove_dir_all(&dir);
}
