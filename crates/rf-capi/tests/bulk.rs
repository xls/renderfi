//! Bulk set: `rfCreateNode` with an `RfNodeCreateInfo`, `rfSetStyle`,
//! `rfSetProperties` and the SET_STYLE command of `rfApplyCommands`.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::{c_char, c_void};

unsafe fn context() -> RfContext {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 0 };
    let mut ctx: RfContext = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateContext(&ci, &mut ctx) }, RF_SUCCESS);
    ctx
}

unsafe fn atom(ctx: RfContext, s: &str) -> RfAtom {
    unsafe { rfIntern(ctx, s.as_ptr() as *const c_char, s.len()) }
}

unsafe fn root(ctx: RfContext) -> RfNode {
    let markup = r#"<box id="root" style="width: 400; height: 300"/>"#;
    let mut root = 0;
    assert_eq!(unsafe { rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root) }, RF_SUCCESS);
    assert_eq!(unsafe { rfSetRoot(ctx, root) }, RF_SUCCESS);
    root
}

fn string_value(s: &str) -> RfValue {
    RfValue { r#type: RF_VALUE_TYPE_STRING, unit: 0, integer: 0, number: [0.0; 4], string: s.as_ptr() as *const c_char, stringLength: s.len() }
}

fn by_name(name: &str, value: RfValue) -> RfPropertyValue {
    RfPropertyValue { sType: RF_STRUCTURE_TYPE_PROPERTY_VALUE, pNext: std::ptr::null(), property: 0, name: name.as_ptr() as *const c_char, nameLength: name.len(), value }
}

/// A create info for `type_name`; the strings must outlive it.
fn info(type_name: &str) -> RfNodeCreateInfo {
    let mut ci: RfNodeCreateInfo = unsafe { std::mem::zeroed() };
    (ci.sType, ci.typeName, ci.typeNameLength) = (RF_STRUCTURE_TYPE_NODE_CREATE_INFO, type_name.as_ptr() as *const c_char, type_name.len());
    ci
}

unsafe fn get(ctx: RfContext, node: RfNode, prop: &str) -> RfValue {
    let mut v: RfValue = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { rfGetProperty(ctx, node, atom(ctx, prop), &mut v) }, RF_SUCCESS, "{prop}");
    v
}

unsafe fn get_string(ctx: RfContext, node: RfNode, prop: &str) -> String {
    let v = unsafe { get(ctx, node, prop) };
    String::from_utf8(unsafe { std::slice::from_raw_parts(v.string as *const u8, v.stringLength) }.to_vec()).unwrap()
}

unsafe fn last_error(ctx: RfContext) -> String {
    let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
    unsafe { rfGetLastError(ctx, &mut p, &mut n) };
    String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p as *const u8, n) }).into_owned()
}

unsafe fn children(ctx: RfContext, node: RfNode) -> u32 {
    let mut n = 0;
    assert_eq!(unsafe { rfGetChildCount(ctx, node, &mut n) }, RF_SUCCESS);
    n
}

unsafe fn css(ctx: RfContext, node: RfNode, text: &str) -> RfResult {
    unsafe { rfSetStyle(ctx, node, text.as_ptr() as *const c_char, text.len()) }
}

const RED: i64 = 0xFFFF0000u32 as i64;

#[test]
fn create_node_does_it_all_in_one_call() {
    unsafe {
        let ctx = context();
        let root = root(ctx);
        let mut first = 0;
        assert_eq!(rfCreateNode(ctx, &info("box"), &mut first), RF_SUCCESS);
        assert_eq!(rfAppendChild(ctx, root, first), RF_SUCCESS);

        let props = [by_name("opacity", string_value("0.5")), by_name("width", string_value("120px"))];
        let mut data = 7u32;
        let mut ci = info("text");
        ci.parent = root;
        (ci.hasInsertIndex, ci.insertIndex) = (1, 0);
        (ci.id, ci.idLength) = ("card".as_ptr() as *const c_char, 4);
        (ci.classes, ci.classesLength) = ("a b".as_ptr() as *const c_char, 3);
        let style = "padding: 8px 16px; color: red; width: 10px";
        (ci.style, ci.styleLength) = (style.as_ptr() as *const c_char, style.len());
        (ci.text, ci.textLength) = ("Hello".as_ptr() as *const c_char, 5);
        (ci.pProperties, ci.propertyCount) = (props.as_ptr(), 2);
        ci.userData = &mut data as *mut u32 as *mut c_void;
        let mut card = 0;
        assert_eq!(rfCreateNode(ctx, &ci, &mut card), RF_SUCCESS);
        assert_ne!(card, 0);

        // in place: the first child, before the node made earlier
        let mut found = 0;
        assert_eq!(rfGetFirstChild(ctx, root, &mut found), RF_SUCCESS);
        assert_eq!(found, card);
        assert_eq!(children(ctx, root), 2);
        // every part is there; the properties come after the CSS, so width is 120
        assert_eq!(get_string(ctx, card, "id"), "card");
        assert_eq!(get_string(ctx, card, "class"), "a b");
        assert_eq!(get_string(ctx, card, "text"), "Hello");
        assert_eq!(get(ctx, card, "padding").number, [8.0, 16.0, 8.0, 16.0]);
        assert_eq!(get(ctx, card, "color").integer, RED);
        assert_eq!(get(ctx, card, "opacity").number[0], 0.5);
        assert_eq!(get(ctx, card, "width").number[0], 120.0);
        let mut user: *mut c_void = std::ptr::null_mut();
        assert_eq!(rfGetNodeUserData(ctx, card, &mut user), RF_SUCCESS);
        assert_eq!(user, &mut data as *mut u32 as *mut c_void);
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        rfDestroyContext(ctx);
    }
}

#[test]
fn create_node_failure_leaves_nothing_behind() {
    unsafe {
        let ctx = context();
        let root = root(ctx);
        let before = children(ctx, root);
        let bad_style = "color: red; width: wide";
        let bad_prop = [by_name("opacity", string_value("0.5")), by_name("no-such-property", string_value("1"))];
        let bad_value = [by_name("opacity", string_value("see-through"))];
        let mut cases: Vec<(&str, RfNodeCreateInfo, RfResult)> = Vec::new();
        let mut c = info("box");
        (c.style, c.styleLength) = (bad_style.as_ptr() as *const c_char, bad_style.len());
        cases.push(("style", c, RF_ERROR_INVALID_ARGUMENT));
        let mut c = info("box");
        (c.pProperties, c.propertyCount) = (bad_prop.as_ptr(), 2);
        cases.push(("unknown property", c, RF_ERROR_UNKNOWN_PROPERTY));
        let mut c = info("box");
        (c.pProperties, c.propertyCount) = (bad_value.as_ptr(), 1);
        cases.push(("bad value", c, RF_ERROR_TYPE_MISMATCH));
        cases.push(("unknown type", info("no-such-type"), RF_ERROR_UNKNOWN_TYPE));
        let mut c = info("box");
        c.parent = 0x1234_5678;
        cases.push(("parent", c, RF_ERROR_INVALID_HANDLE));
        let mut c = info("box");
        c.sType = 0;
        cases.push(("sType", c, RF_ERROR_INVALID_ARGUMENT));
        let mut c = info("box");
        c.text = "x".as_ptr() as *const c_char; // on a box: no text property
        c.textLength = 1;
        cases.push(("text of a box", c, RF_ERROR_UNKNOWN_PROPERTY));

        for (name, ci, want) in &cases {
            let mut node = 99;
            assert_eq!(rfCreateNode(ctx, ci, &mut node), *want, "{name}: {}", last_error(ctx));
            assert_eq!(node, 99, "{name}: no handle on failure");
            assert_eq!(children(ctx, root), before, "{name}");
        }
        assert!(last_error(ctx).contains("text"), "{}", last_error(ctx));
        assert_eq!(children(ctx, root), before);

        // the message names the bad declaration
        let mut c = info("box");
        (c.style, c.styleLength) = (bad_style.as_ptr() as *const c_char, bad_style.len());
        let mut node = 0;
        assert_eq!(rfCreateNode(ctx, &c, &mut node), RF_ERROR_INVALID_ARGUMENT);
        assert!(last_error(ctx).contains("width: wide"), "{}", last_error(ctx));
        rfDestroyContext(ctx);
    }
}

#[test]
fn set_style_reads_css_and_is_all_or_nothing() {
    unsafe {
        let ctx = context();
        let root = root(ctx);
        let mut n = 0;
        assert_eq!(rfCreateNode(ctx, &info("box"), &mut n), RF_SUCCESS);
        assert_eq!(rfAppendChild(ctx, root, n), RF_SUCCESS);

        assert_eq!(css(ctx, n, "color: red; padding: 4px 8px 12px 16px; margin: 0 auto"), RF_SUCCESS);
        assert_eq!(get(ctx, n, "color").integer, RED);
        assert_eq!(get(ctx, n, "padding").number, [4.0, 8.0, 12.0, 16.0]);
        // the last declaration wins, a shorthand sets its longhands, empty text is fine
        assert_eq!(css(ctx, n, "padding: 1px; padding: 2px;;"), RF_SUCCESS);
        assert_eq!(get(ctx, n, "padding").number, [2.0, 2.0, 2.0, 2.0]);
        assert_eq!(css(ctx, n, "flex: 1"), RF_SUCCESS);
        assert_eq!(get(ctx, n, "flex-grow").number[0], 1.0);
        assert_eq!(css(ctx, n, ""), RF_SUCCESS);

        // a bad declaration: nothing before it is kept, and the error names it
        assert_eq!(css(ctx, n, "color: #00ff00; width: wide"), RF_ERROR_INVALID_ARGUMENT);
        assert!(last_error(ctx).contains("width: wide"), "{}", last_error(ctx));
        assert_eq!(get(ctx, n, "color").integer, RED);
        assert_eq!(css(ctx, n, "colr: red"), RF_ERROR_INVALID_ARGUMENT);
        assert!(last_error(ctx).contains("colr: red"), "{}", last_error(ctx));
        assert_eq!(css(ctx, n, "color red"), RF_ERROR_INVALID_ARGUMENT);
        assert_eq!(css(ctx, n, "margin: 1 2 3 4 5"), RF_ERROR_INVALID_ARGUMENT);
        assert_eq!(css(ctx, n, "color: var(--missing)"), RF_ERROR_INVALID_ARGUMENT);

        assert_eq!(css(ctx, 0x1234_5678, "color: red"), RF_ERROR_INVALID_HANDLE);
        assert_eq!(rfSetStyle(ctx, n, std::ptr::null(), 3), RF_ERROR_INVALID_ARGUMENT);
        // off the owner thread: the owner functions say so
        let (c, n2) = (ctx as usize, n);
        let wrong = std::thread::spawn(move || css(c as RfContext, n2, "color: red")).join().unwrap();
        assert_eq!(wrong, RF_ERROR_WRONG_THREAD);
        rfDestroyContext(ctx);
    }
}

#[test]
fn set_properties_is_one_transaction() {
    unsafe {
        let ctx = context();
        let root = root(ctx);
        let mut n = 0;
        assert_eq!(rfCreateNode(ctx, &info("text"), &mut n), RF_SUCCESS);
        assert_eq!(rfAppendChild(ctx, root, n), RF_SUCCESS);

        let mut values = [by_name("text", string_value("one")), by_name("opacity", string_value("0.25"))];
        values[1].property = atom(ctx, "opacity"); // by atom: the name is not used
        values[1].name = std::ptr::null();
        values[1].nameLength = 0;
        assert_eq!(rfSetProperties(ctx, n, values.as_ptr(), 2), RF_SUCCESS);
        assert_eq!(get_string(ctx, n, "text"), "one");
        assert_eq!(get(ctx, n, "opacity").number[0], 0.25);

        // one bad value: nothing is changed, and the message names it
        let bad = [by_name("text", string_value("two")), by_name("no-such-property", string_value("x"))];
        assert_eq!(rfSetProperties(ctx, n, bad.as_ptr(), 2), RF_ERROR_UNKNOWN_PROPERTY);
        assert!(last_error(ctx).contains("no-such-property"), "{}", last_error(ctx));
        assert_eq!(get_string(ctx, n, "text"), "one");
        let bad = [by_name("text", string_value("two")), by_name("opacity", string_value("see-through"))];
        assert_eq!(rfSetProperties(ctx, n, bad.as_ptr(), 2), RF_ERROR_TYPE_MISMATCH);
        assert_eq!(get_string(ctx, n, "text"), "one");
        // not named at all, a wrong sType, a missing node
        let mut nameless = by_name("text", string_value("x"));
        nameless.name = std::ptr::null();
        assert_eq!(rfSetProperties(ctx, n, &nameless, 1), RF_ERROR_INVALID_ARGUMENT);
        let mut untyped = by_name("text", string_value("x"));
        untyped.sType = 0;
        assert_eq!(rfSetProperties(ctx, n, &untyped, 1), RF_ERROR_INVALID_ARGUMENT);
        assert_eq!(rfSetProperties(ctx, 0x1234_5678, values.as_ptr(), 2), RF_ERROR_INVALID_HANDLE);
        assert_eq!(rfSetProperties(ctx, n, std::ptr::null(), 0), RF_SUCCESS);
        assert_eq!(rfSetProperties(ctx, n, std::ptr::null(), 1), RF_ERROR_INVALID_ARGUMENT);

        // from another thread: queued, applied at the next update
        let (c, n2) = (ctx as usize, n);
        let queued = std::thread::spawn(move || {
            let v = [by_name("text", string_value("from a thread"))];
            rfSetProperties(c as RfContext, n2, v.as_ptr(), 1)
        })
        .join()
        .unwrap();
        assert_eq!(queued, RF_QUEUED);
        assert_eq!(get_string(ctx, n, "text"), "one");
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        assert_eq!(get_string(ctx, n, "text"), "from a thread");
        rfDestroyContext(ctx);
    }
}

#[test]
fn create_node_from_another_thread_is_queued_with_everything() {
    unsafe {
        let ctx = context();
        let root = root(ctx);
        let c = ctx as usize;
        let (res, node, bad) = std::thread::spawn(move || {
            let ctx = c as RfContext;
            let mut ci = info("text");
            ci.parent = root;
            let style = "color: red";
            (ci.style, ci.styleLength) = (style.as_ptr() as *const c_char, style.len());
            (ci.text, ci.textLength) = ("queued".as_ptr() as *const c_char, 6);
            let mut node = 0;
            let res = rfCreateNode(ctx, &ci, &mut node);
            // a bad part is refused on this thread too
            let mut ci = info("text");
            let style = "color: nope";
            (ci.style, ci.styleLength) = (style.as_ptr() as *const c_char, style.len());
            let mut none = 0;
            (res, node, (rfCreateNode(ctx, &ci, &mut none), none))
        })
        .join()
        .unwrap();
        assert_eq!(res, RF_QUEUED);
        assert_ne!(node, 0);
        assert_eq!(bad, (RF_ERROR_INVALID_ARGUMENT, 0));
        assert_eq!(children(ctx, root), 0);
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        assert_eq!(children(ctx, root), 1);
        assert_eq!(get_string(ctx, node, "text"), "queued");
        assert_eq!(get(ctx, node, "color").integer, RED);
        rfDestroyContext(ctx);
    }
}

fn command(ty: RfCommandType) -> RfCommand {
    let mut c: RfCommand = unsafe { std::mem::zeroed() };
    (c.sType, c.r#type) = (RF_STRUCTURE_TYPE_COMMAND, ty);
    c
}

/// Create a box, give it `css`, append it to `root`.
unsafe fn batch(ctx: RfContext, root: RfNode, css: &'static str) -> [RfCommand; 3] {
    let mut cmds = [command(RF_COMMAND_CREATE_NODE), command(RF_COMMAND_SET_STYLE), command(RF_COMMAND_APPEND_CHILD)];
    cmds[0].name = unsafe { atom(ctx, "box") };
    (cmds[1].nodeRef, cmds[1].value) = (1, string_value(css));
    (cmds[2].node, cmds[2].otherRef) = (root, 1);
    cmds
}

#[test]
fn set_style_in_a_batch() {
    unsafe {
        let ctx = context();
        let root = root(ctx);
        let cmds = batch(ctx, root, "color: red; padding: 3px 5px");
        let mut made = [0u64; 3];
        assert_eq!(rfApplyCommands(ctx, cmds.as_ptr(), 3, made.as_mut_ptr()), RF_SUCCESS);
        assert_eq!(get(ctx, made[0], "color").integer, RED);
        assert_eq!(get(ctx, made[0], "padding").number, [3.0, 5.0, 3.0, 5.0]);

        // a node that exists, by handle
        let mut one = command(RF_COMMAND_SET_STYLE);
        (one.node, one.value) = (made[0], string_value("color: #0000ff"));
        assert_eq!(rfApplyCommands(ctx, &one, 1, std::ptr::null_mut()), RF_SUCCESS);
        assert_eq!(get(ctx, made[0], "color").integer, 0xFF0000FFu32 as i64);

        // a bad declaration refuses the whole batch before anything changes
        let mut bad_batch = batch(ctx, root, "color: red; width: wide");
        let count = children(ctx, root);
        assert_eq!(rfApplyCommands(ctx, bad_batch.as_ptr(), 3, made.as_mut_ptr()), RF_ERROR_INVALID_ARGUMENT);
        let message = last_error(ctx);
        assert!(message.contains("command 1") && message.contains("width: wide"), "{message}");
        assert_eq!(children(ctx, root), count);
        // not a string, and a node that is not there
        bad_batch[1].value.r#type = RF_VALUE_TYPE_INT;
        assert_eq!(rfApplyCommands(ctx, bad_batch.as_ptr(), 3, made.as_mut_ptr()), RF_ERROR_INVALID_ARGUMENT);
        one.node = 0x1234_5678;
        assert_eq!(rfApplyCommands(ctx, &one, 1, std::ptr::null_mut()), RF_ERROR_INVALID_HANDLE);

        // from another thread: a node of the batch takes CSS (queued), another node cannot be read
        let (c, node) = (ctx as usize, made[0]);
        let (queued, refused) = std::thread::spawn(move || {
            let cmds = batch(c as RfContext, root, "color: red");
            let mut made = [0u64; 3];
            let queued = rfApplyCommands(c as RfContext, cmds.as_ptr(), 3, made.as_mut_ptr());
            let mut other = command(RF_COMMAND_SET_STYLE);
            (other.node, other.value) = (node, string_value("color: red"));
            (queued, rfApplyCommands(c as RfContext, &other, 1, std::ptr::null_mut()))
        })
        .join()
        .unwrap();
        assert_eq!(queued, RF_QUEUED);
        assert_eq!(refused, RF_ERROR_WRONG_THREAD);
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        assert_eq!(children(ctx, root), count + 1);
        rfDestroyContext(ctx);
    }
}
