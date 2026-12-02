//! Signals through the C API: writes as one step, reads, computed
//! signals, bindings in code, watches with a callback and with the queue,
//! writes from another thread, and the errors that say what to fix.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::{c_char, c_void};

unsafe fn context() -> RfContext {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
    let mut ctx: RfContext = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateContext(&ci, &mut ctx) }, RF_SUCCESS);
    ctx
}

unsafe fn load(ctx: RfContext, markup: &str) -> RfNode {
    let mut root: RfNode = 0;
    unsafe {
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS, "{}", last_error());
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
    }
    root
}

unsafe fn last_error() -> String {
    let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
    unsafe {
        rfGetLastError(std::ptr::null_mut(), &mut p, &mut n);
        String::from_utf8_lossy(std::slice::from_raw_parts(p.cast::<u8>(), n)).into_owned()
    }
}

unsafe fn text_of(ctx: RfContext, id: &str) -> String {
    let mut node: RfNode = 0;
    let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
    unsafe {
        assert_eq!(rfGetNodeById(ctx, id.as_ptr() as *const c_char, id.len(), &mut node), RF_SUCCESS);
        assert_eq!(rfGetText(ctx, node, &mut p, &mut n), RF_SUCCESS);
        String::from_utf8(std::slice::from_raw_parts(p.cast::<u8>(), n).to_vec()).unwrap()
    }
}

fn string(s: &str) -> RfValue {
    RfValue { r#type: RF_VALUE_TYPE_STRING, unit: 0, integer: 0, number: [0.0; 4], string: s.as_ptr() as *const c_char, stringLength: s.len() }
}

fn int(i: i64) -> RfValue {
    RfValue { r#type: RF_VALUE_TYPE_INT, unit: 0, integer: i, number: [0.0; 4], string: std::ptr::null(), stringLength: 0 }
}

fn boolean(b: bool) -> RfValue {
    RfValue { r#type: RF_VALUE_TYPE_BOOL, unit: 0, integer: b as i64, number: [0.0; 4], string: std::ptr::null(), stringLength: 0 }
}

/// A write with its sType and path set.
fn write(op: RfSignalOp, path: &str) -> RfSignalWrite {
    let mut w: RfSignalWrite = unsafe { std::mem::zeroed() };
    w.sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE;
    w.op = op;
    (w.path, w.pathLength) = (path.as_ptr() as *const c_char, path.len());
    w
}

fn set(path: &str, value: RfValue) -> RfSignalWrite {
    RfSignalWrite { value, ..write(RF_SIGNAL_OP_SET, path) }
}

unsafe fn get(ctx: RfContext, path: &str) -> Option<RfValue> {
    let mut v: RfValue = unsafe { std::mem::zeroed() };
    match unsafe { rfGetSignal(ctx, path.as_ptr() as *const c_char, path.len(), &mut v) } {
        RF_SUCCESS => Some(v),
        RF_EMPTY => None,
        other => panic!("rfGetSignal: {other}"),
    }
}

unsafe fn str_of(v: &RfValue) -> String {
    String::from_utf8(unsafe { std::slice::from_raw_parts(v.string.cast::<u8>(), v.stringLength) }.to_vec()).unwrap()
}

const FORM: &str = r#"<box>
  <text id="hello">Hello {form.name}</text>
  <text id="valid">{form.valid ? "ok" : "not yet"}</text>
  <text id="sum">{count(todos, "done")} of {len(todos)} done</text>
  <repeat id="list" each={todos}><text text={item.title}/></repeat>
  <text id="code"/>
</box>"#;

#[test]
fn writes_reads_and_computed_signals() {
    unsafe {
        let ctx = context();
        load(ctx, FORM);
        // the state of a sign-up form: two values and a computed signal, as one step
        let expr = "len(trim(form.name)) > 0 && form.agree";
        let writes = [set("form.name", string("Ada")), set("form.agree", boolean(false)), RfSignalWrite { value: string(expr), ..write(RF_SIGNAL_OP_DEFINE_COMPUTED, "form.valid") }];
        assert_eq!(rfWriteSignals(ctx, writes.as_ptr(), 3), RF_SUCCESS, "{}", last_error());
        // the values are stored at once; the UI follows at the update
        assert_eq!(str_of(&get(ctx, "form.name").unwrap()), "Ada");
        assert_eq!(text_of(ctx, "hello"), "Hello ");
        assert_eq!(rfUpdate(ctx, 300.0, 200.0), RF_SUCCESS);
        assert_eq!(text_of(ctx, "hello"), "Hello Ada");
        assert_eq!(text_of(ctx, "valid"), "not yet");
        assert_eq!(get(ctx, "form.valid").unwrap().integer, 0);
        let w = set("form.agree", boolean(true));
        assert_eq!(rfWriteSignals(ctx, &w, 1), RF_SUCCESS);
        assert_eq!(get(ctx, "form.valid").unwrap().integer, 1, "a computed signal is true when it is read");
        rfUpdate(ctx, 300.0, 200.0);
        assert_eq!(text_of(ctx, "valid"), "ok");
        assert!(get(ctx, "form.missing").is_none());

        // a record: the fields below a path
        let fields = [RfField { name: "name".as_ptr() as *const c_char, nameLength: 4, value: string("Grace") }, RfField { name: "age".as_ptr() as *const c_char, nameLength: 3, value: int(36) }];
        let mut rec = write(RF_SIGNAL_OP_SET_RECORD, "form");
        (rec.pFields, rec.fieldCount) = (fields.as_ptr(), 2);
        assert_eq!(rfWriteSignals(ctx, &rec, 1), RF_SUCCESS);
        assert_eq!(get(ctx, "form.age").unwrap().integer, 36);

        // a list: set, splice, patch, move
        let row = |key: &'static str, f: &'static [RfField]| RfRow { key: key.as_ptr() as *const c_char, keyLength: key.len(), pFields: f.as_ptr(), fieldCount: f.len() as u32 };
        let field = |name: &'static str, value: RfValue| RfField { name: name.as_ptr() as *const c_char, nameLength: name.len(), value };
        let a: &'static [RfField] = Box::leak(Box::new([field("title", string("Write")), field("done", boolean(true))]));
        let b: &'static [RfField] = Box::leak(Box::new([field("title", string("Test")), field("done", boolean(false))]));
        let c: &'static [RfField] = Box::leak(Box::new([field("title", string("Ship")), field("done", boolean(false))]));
        let rows = [row("a", a), row("b", b)];
        let mut list = write(RF_SIGNAL_OP_SET_LIST, "todos");
        (list.pRows, list.rowCount) = (rows.as_ptr(), 2);
        assert_eq!(rfWriteSignals(ctx, &list, 1), RF_SUCCESS);
        rfUpdate(ctx, 300.0, 200.0);
        assert_eq!(text_of(ctx, "sum"), "1 of 2 done");
        assert_eq!(get(ctx, "todos.length").unwrap().integer, 2);
        let more = [row("c", c)];
        let mut splice = write(RF_SIGNAL_OP_SPLICE_LIST, "todos");
        (splice.pRows, splice.rowCount, splice.index) = (more.as_ptr(), 1, 2);
        let done = [field("done", boolean(true))];
        let mut patch = RfSignalWrite { value: string("b"), ..write(RF_SIGNAL_OP_PATCH_ROW, "todos") };
        (patch.pFields, patch.fieldCount) = (done.as_ptr(), 1);
        let mut mv = write(RF_SIGNAL_OP_MOVE_ROW, "todos");
        (mv.index, mv.toIndex) = (2, 0);
        let step = [splice, patch, mv];
        assert_eq!(rfWriteSignals(ctx, step.as_ptr(), 3), RF_SUCCESS);
        rfUpdate(ctx, 300.0, 200.0);
        assert_eq!(text_of(ctx, "sum"), "2 of 3 done");
        let mut repeat: RfNode = 0;
        assert_eq!(rfGetNodeById(ctx, "list".as_ptr() as *const c_char, 4, &mut repeat), RF_SUCCESS);
        let mut rows = [0 as RfNode; 3];
        let mut count = 3u32;
        assert_eq!(rfGetChildren(ctx, repeat, &mut count, rows.as_mut_ptr()), RF_SUCCESS);
        let first = rows[0];
        let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
        assert_eq!(rfGetText(ctx, first, &mut p, &mut n), RF_SUCCESS);
        assert_eq!(std::slice::from_raw_parts(p.cast::<u8>(), n), b"Ship", "the moved row is first");

        // bind in code: what attr={...} does in markup
        let mut code: RfNode = 0;
        assert_eq!(rfGetNodeById(ctx, "code".as_ptr() as *const c_char, 4, &mut code), RF_SUCCESS);
        let text = rfIntern(ctx, "text".as_ptr() as *const c_char, 4);
        let binding = "upper(form.name) + \"!\"";
        assert_eq!(rfBindProperty(ctx, code, text, binding.as_ptr() as *const c_char, binding.len()), RF_SUCCESS);
        assert_eq!(text_of(ctx, "code"), "GRACE!", "the value of now is set at once");

        // the dump says who reads what
        let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
        assert_eq!(rfDumpSignals(ctx, &mut p, &mut n), RF_SUCCESS);
        let dump = String::from_utf8_lossy(std::slice::from_raw_parts(p.cast::<u8>(), n)).into_owned();
        assert!(dump.contains("form.name = \"Grace\"\n") && dump.contains("  <- text of <text #hello> {Hello {form.name}}") && dump.contains("  <- computed form.valid"), "{dump}");
        rfDestroyContext(ctx);
    }
}

#[test]
fn errors_say_what_to_fix_and_nothing_is_half_written() {
    unsafe {
        let ctx = context();
        load(ctx, "<box><text id=\"t\"/></box>");
        // the second write is bad: the first is not applied
        let writes = [set("a", int(1)), set("not a path", int(2))];
        assert_eq!(rfWriteSignals(ctx, writes.as_ptr(), 2), RF_ERROR_INVALID_ARGUMENT);
        assert!(last_error().contains("'not a path' is not a path of a signal") && last_error().contains("nothing was written"), "{}", last_error());
        assert!(get(ctx, "a").is_none());
        let env = set("env.dark", boolean(true));
        assert_eq!(rfWriteSignals(ctx, &env, 1), RF_ERROR_INVALID_ARGUMENT);
        assert!(last_error().contains("read-only"), "{}", last_error());
        let bad = RfSignalWrite { value: string("1 +"), ..write(RF_SIGNAL_OP_DEFINE_COMPUTED, "x") };
        assert_eq!(rfWriteSignals(ctx, &bad, 1), RF_ERROR_INVALID_ARGUMENT);
        assert!(last_error().contains("the expression ends too early"), "{}", last_error());
        let mut no_type = set("a", int(1));
        no_type.sType = 0;
        assert_eq!(rfWriteSignals(ctx, &no_type, 1), RF_ERROR_INVALID_ARGUMENT);
        assert!(last_error().contains("RF_STRUCTURE_TYPE_SIGNAL_WRITE"), "{}", last_error());
        // a binding that does not parse says where
        let mut t: RfNode = 0;
        rfGetNodeById(ctx, "t".as_ptr() as *const c_char, 1, &mut t);
        let text = rfIntern(ctx, "text".as_ptr() as *const c_char, 4);
        let binding = "lenn(a)";
        assert_eq!(rfBindProperty(ctx, t, text, binding.as_ptr() as *const c_char, binding.len()), RF_ERROR_INVALID_ARGUMENT);
        assert!(last_error().contains("did you mean 'len'"), "{}", last_error());
        assert_eq!(rfDestroyWatch(ctx, 99), RF_ERROR_INVALID_HANDLE);
        rfDestroyContext(ctx);
    }
}

/// What the watch callback of the test saw.
struct Seen {
    ctx: RfContext,
    changes: Vec<String>,
    update_result: RfResult,
}

unsafe extern "C" fn on_change(user: *mut c_void, change: *const RfSignalChange) {
    unsafe {
        let seen = &mut *(user as *mut Seen);
        let c = &*change;
        let path = String::from_utf8_lossy(std::slice::from_raw_parts(c.path.cast::<u8>(), c.pathLength)).into_owned();
        // owner functions work in the callback: read the UI, write a signal
        let shown = text_of(seen.ctx, "name");
        seen.changes.push(format!("{path}={} shown={shown}", str_of(&c.value)));
        let w = set("saved", string("yes"));
        assert_eq!(rfWriteSignals(seen.ctx, &w, 1), RF_SUCCESS);
        // but not rfUpdate
        seen.update_result = rfUpdate(seen.ctx, 300.0, 200.0);
    }
}

#[test]
fn watches_with_a_callback_and_with_the_queue() {
    unsafe {
        let ctx = context();
        load(ctx, r#"<box><text id="name">{form.name}</text><text id="saved">{saved}</text></box>"#);
        let mut seen = Seen { ctx, changes: Vec::new(), update_result: RF_SUCCESS };
        let path = "form.name";
        let info = RfWatchInfo { sType: RF_STRUCTURE_TYPE_WATCH_INFO, pNext: std::ptr::null(), kind: RF_WATCH_KIND_PATH, text: path.as_ptr() as *const c_char, textLength: path.len() };
        let mut watch: RfWatch = 0;
        assert_eq!(rfCreateWatch(ctx, &info, Some(on_change), &mut seen as *mut Seen as *mut c_void, &mut watch), RF_SUCCESS);
        // a queued watch on an expression
        let expr = "len(form.name) > 3";
        let qinfo = RfWatchInfo { kind: RF_WATCH_KIND_EXPRESSION, text: expr.as_ptr() as *const c_char, textLength: expr.len(), ..info };
        let mut queued: RfWatch = 0;
        assert_eq!(rfCreateWatch(ctx, &qinfo, None, std::ptr::null_mut(), &mut queued), RF_SUCCESS);
        assert_ne!(watch, queued);

        for name in ["A", "Ad", "Ada"] {
            let w = set("form.name", string(name));
            assert_eq!(rfWriteSignals(ctx, &w, 1), RF_SUCCESS);
        }
        assert_eq!(rfUpdate(ctx, 300.0, 200.0), RF_SUCCESS);
        assert_eq!(seen.changes, ["form.name=Ada shown=Ada"], "once per frame, after the UI followed");
        assert_eq!(seen.update_result, RF_ERROR_BUSY);
        assert_eq!(text_of(ctx, "saved"), "yes", "the write of the watch shows in the same frame");
        let mut change: RfSignalChange = std::mem::zeroed();
        assert_eq!(rfNextSignalChange(ctx, &mut change), RF_EMPTY, "'Ada' has 3 letters: the expression did not change");

        let w = set("form.name", string("Grace"));
        rfWriteSignals(ctx, &w, 1);
        rfUpdate(ctx, 300.0, 200.0);
        assert_eq!(rfNextSignalChange(ctx, &mut change), RF_SUCCESS);
        assert_eq!((change.sType, change.watch, change.value.r#type, change.value.integer), (RF_STRUCTURE_TYPE_SIGNAL_CHANGE, queued, RF_VALUE_TYPE_BOOL, 1));
        assert_eq!(std::slice::from_raw_parts(change.path.cast::<u8>(), change.pathLength), expr.as_bytes());
        assert_eq!(rfNextSignalChange(ctx, &mut change), RF_EMPTY);

        // a destroyed watch is not called again
        assert_eq!(rfDestroyWatch(ctx, watch), RF_SUCCESS);
        let w = set("form.name", string("Linus"));
        rfWriteSignals(ctx, &w, 1);
        rfUpdate(ctx, 300.0, 200.0);
        assert_eq!(seen.changes.len(), 2);

        // a watch of an owner goes with the owner
        let mut owner: RfOwner = 0;
        assert_eq!(rfCreateOwner(ctx, "plugin".as_ptr() as *const c_char, 6, &mut owner), RF_SUCCESS);
        assert_eq!(rfSetCurrentOwner(ctx, owner, std::ptr::null_mut()), RF_SUCCESS);
        let mut owned: RfWatch = 0;
        assert_eq!(rfCreateWatch(ctx, &info, Some(on_change), &mut seen as *mut Seen as *mut c_void, &mut owned), RF_SUCCESS);
        assert_eq!(rfSetCurrentOwner(ctx, 0, std::ptr::null_mut()), RF_SUCCESS);
        assert_eq!(rfDestroyOwner(ctx, owner), RF_SUCCESS);
        assert_eq!(rfDestroyWatch(ctx, owned), RF_ERROR_INVALID_HANDLE);
        let bad = RfWatchInfo { kind: RF_WATCH_KIND_EXPRESSION, text: "1 +".as_ptr() as *const c_char, textLength: 3, ..info };
        assert_eq!(rfCreateWatch(ctx, &bad, None, std::ptr::null_mut(), &mut owned), RF_ERROR_INVALID_ARGUMENT);
        rfDestroyContext(ctx);
    }
}

#[test]
fn writes_from_another_thread_are_queued_as_one_step() {
    unsafe {
        let ctx = context();
        load(ctx, r#"<box><text id="t">{a} {b}</text></box>"#);
        let ctx_addr = ctx as usize;
        std::thread::spawn(move || {
            let ctx = ctx_addr as RfContext;
            let writes = [set("a", int(1)), set("b", int(2))];
            assert_eq!(rfWriteSignals(ctx, writes.as_ptr(), 2), RF_QUEUED);
        })
        .join()
        .unwrap();
        assert!(get(ctx, "a").is_none(), "nothing is applied before the update");
        assert_eq!(rfUpdate(ctx, 300.0, 200.0), RF_SUCCESS);
        assert_eq!(text_of(ctx, "t"), "1 2");
        rfDestroyContext(ctx);
    }
}
