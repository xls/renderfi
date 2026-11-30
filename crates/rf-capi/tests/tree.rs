//! The C API 0.2 additions: tree reads, events in reflection, the node
//! life-cycle (user data and the destroy callback), batches, loaders and
//! the version rules.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::{c_char, c_void};

/// A node of the type `name` (rfCreateNode with only the type).
unsafe fn make_node(ctx: RfContext, name: &str, pNode: *mut RfNode) -> RfResult {
    let mut ci: RfNodeCreateInfo = unsafe { std::mem::zeroed() };
    (ci.sType, ci.typeName, ci.typeNameLength) = (RF_STRUCTURE_TYPE_NODE_CREATE_INFO, name.as_ptr() as *const std::ffi::c_char, name.len());
    unsafe { rfCreateNode(ctx, &ci, pNode) }
}

unsafe fn context() -> RfContext {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 0 };
    let mut ctx: RfContext = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateContext(&ci, &mut ctx) }, RF_SUCCESS);
    ctx
}

unsafe fn atom(ctx: RfContext, s: &str) -> RfAtom {
    unsafe { rfIntern(ctx, s.as_ptr() as *const c_char, s.len()) }
}

unsafe fn load(ctx: RfContext, markup: &str) -> RfNode {
    let mut root = 0;
    assert_eq!(unsafe { rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root) }, RF_SUCCESS);
    assert_eq!(unsafe { rfSetRoot(ctx, root) }, RF_SUCCESS);
    assert_eq!(unsafe { rfUpdate(ctx, 400.0, 300.0) }, RF_SUCCESS);
    root
}

unsafe fn by_id(ctx: RfContext, id: &str) -> RfNode {
    let mut n = 0;
    assert_eq!(unsafe { rfGetNodeById(ctx, id.as_ptr() as *const c_char, id.len(), &mut n) }, RF_SUCCESS, "no node '{id}'");
    n
}

unsafe fn text_of(f: unsafe extern "C" fn(RfContext, RfNode, *mut *const c_char, *mut usize) -> RfResult, ctx: RfContext, node: RfNode) -> String {
    let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
    assert_eq!(unsafe { f(ctx, node, &mut p, &mut n) }, RF_SUCCESS);
    String::from_utf8(unsafe { std::slice::from_raw_parts(p as *const u8, n) }.to_vec()).unwrap()
}

unsafe fn query_all(ctx: RfContext, scope: RfNode, sel: &str) -> Vec<RfNode> {
    let mut n = 0u32;
    let s = (sel.as_ptr() as *const c_char, sel.len());
    assert_eq!(unsafe { rfQuerySelectorAll(ctx, scope, s.0, s.1, &mut n, std::ptr::null_mut()) }, RF_SUCCESS);
    let mut out = vec![0; n as usize];
    assert_eq!(unsafe { rfQuerySelectorAll(ctx, scope, s.0, s.1, &mut n, out.as_mut_ptr()) }, RF_SUCCESS);
    out
}

const MARKUP: &str = r#"<box id="root" style="flex-direction: column; width: 400; height: 300; padding: 10">
    <style> .row { height: 40; color: #ff0000 } </style>
    <box id="a" class="row"><text id="t" text="Hello"/></box>
    <box id="b" class="row" style="padding: 5"><input id="field" text="typed"/></box>
    <box id="c" class="row" style="transform: translate(20px, 0)"/>
</box>"#;

#[test]
fn tree_reads_walk_and_query() {
    unsafe {
        let ctx = context();
        let root = load(ctx, MARKUP);
        let (a, b, c, t) = (by_id(ctx, "a"), by_id(ctx, "b"), by_id(ctx, "c"), by_id(ctx, "t"));
        let mut n = 0;
        assert_eq!(rfGetRoot(ctx, &mut n), RF_SUCCESS);
        assert_eq!(n, root);
        assert_eq!((rfGetParent(ctx, a, &mut n), n), (RF_SUCCESS, root));
        assert_eq!((rfGetParent(ctx, root, &mut n), n), (RF_EMPTY, 0));
        assert_eq!((rfGetFirstChild(ctx, root, &mut n), n), (RF_SUCCESS, a)); // the <style> makes no node
        assert_eq!((rfGetLastChild(ctx, root, &mut n), n), (RF_SUCCESS, c));
        assert_eq!((rfGetNextSibling(ctx, a, &mut n), n), (RF_SUCCESS, b));
        assert_eq!((rfGetPreviousSibling(ctx, b, &mut n), n), (RF_SUCCESS, a));
        assert_eq!((rfGetPreviousSibling(ctx, a, &mut n), n), (RF_EMPTY, 0));
        assert_eq!((rfGetNextSibling(ctx, c, &mut n), n), (RF_EMPTY, 0));
        assert_eq!((rfGetFirstChild(ctx, t, &mut n), n), (RF_EMPTY, 0));
        let mut count = 0u32;
        assert_eq!(rfGetChildCount(ctx, root, &mut count), RF_SUCCESS);
        assert_eq!(count, 3);
        // the two-call idiom, and a short array
        let mut kids = [0u64; 2];
        count = 2;
        assert_eq!(rfGetChildren(ctx, root, &mut count, kids.as_mut_ptr()), RF_INCOMPLETE);
        assert_eq!((count, kids), (2, [a, b]));

        // types
        let (mut ty, mut text_ty) = (0, 0);
        assert_eq!(rfGetNodeType(ctx, t, &mut ty), RF_SUCCESS);
        assert_eq!(rfFindType(ctx, atom(ctx, "text"), &mut text_ty), RF_SUCCESS);
        assert_eq!(ty, text_ty);

        // ids and selectors
        let missing = "nope";
        assert_eq!(rfGetNodeById(ctx, missing.as_ptr() as *const c_char, 4, &mut n), RF_EMPTY);
        assert_eq!(query_all(ctx, 0, ".row"), [a, b, c]);
        assert_eq!(query_all(ctx, b, "*"), [by_id(ctx, "field")], "a scope searches its descendants only");
        let sel = "box > text";
        assert_eq!(rfQuerySelector(ctx, 0, sel.as_ptr() as *const c_char, sel.len(), &mut n), RF_SUCCESS);
        assert_eq!(n, t);
        let bad = "box >";
        assert_eq!(rfQuerySelector(ctx, 0, bad.as_ptr() as *const c_char, bad.len(), &mut n), RF_ERROR_PARSE);
        let mut one = [0u64; 1];
        count = 1;
        assert_eq!(rfQuerySelectorAll(ctx, 0, ".row".as_ptr() as *const c_char, 4, &mut count, one.as_mut_ptr()), RF_INCOMPLETE);
        assert_eq!(one, [a]);

        // boxes, hit tests, computed values, text
        let mut bx: RfNodeBox = std::mem::zeroed();
        assert_eq!(rfGetNodeBox(ctx, b, &mut bx), RF_SUCCESS);
        assert_eq!(bx.sType, RF_STRUCTURE_TYPE_NODE_BOX);
        assert_eq!((bx.borderBox.x, bx.borderBox.y, bx.borderBox.height), (10.0, 50.0, 40.0));
        assert_eq!((bx.contentBox.x, bx.contentBox.y), (15.0, 55.0));
        assert_eq!(rfGetNodeBox(ctx, c, &mut bx), RF_SUCCESS);
        assert_eq!(bx.screenBox.x, bx.borderBox.x + 20.0, "the screen box is transformed");
        assert_eq!(bx.toScreen[4], 20.0);
        assert_eq!(rfHitTest(ctx, 20.0, 20.0, &mut n), RF_SUCCESS);
        assert!(n == a || n == t, "the row or its text (no fonts here: the text may be empty)");
        assert_eq!((rfHitTest(ctx, 500.0, 20.0, &mut n), n), (RF_EMPTY, 0));
        let mut v: RfValue = std::mem::zeroed();
        assert_eq!(rfGetComputedValue(ctx, a, atom(ctx, "color"), &mut v), RF_SUCCESS);
        assert_eq!((v.r#type, v.integer as u32), (RF_VALUE_TYPE_COLOR, 0xFFFF_0000), "from the stylesheet");
        assert_eq!(rfGetComputedValue(ctx, t, atom(ctx, "color"), &mut v), RF_SUCCESS);
        assert_eq!(v.integer as u32, 0xFFFF_0000, "inherited");
        assert_eq!(rfGetComputedValue(ctx, a, atom(ctx, "no-such"), &mut v), RF_ERROR_UNKNOWN_PROPERTY);
        assert_eq!(text_of(rfGetText, ctx, t), "Hello");
        assert_eq!(text_of(rfGetText, ctx, by_id(ctx, "field")), "typed");
        assert_eq!(text_of(rfGetText, ctx, a), "");
        assert_eq!(text_of(rfGetTextContent, ctx, root), "Hello", "the text shown, not the values of fields");

        // a detached node is not laid out; a destroyed one is gone
        let mut lone = 0;
        assert_eq!(make_node(ctx, "box", &mut lone), RF_SUCCESS);
        assert_eq!(rfGetNodeBox(ctx, lone, &mut bx), RF_EMPTY);
        assert_eq!(rfDestroyNode(ctx, lone), RF_SUCCESS);
        assert_eq!(rfGetParent(ctx, lone, &mut n), RF_ERROR_INVALID_HANDLE);
        rfDestroyContext(ctx);
    }
}

#[test]
fn events_are_reflected() {
    unsafe {
        let ctx = context();
        let events = |ty: &str| {
            let mut id = 0;
            assert_eq!(rfFindType(ctx, atom(ctx, ty), &mut id), RF_SUCCESS);
            let mut info: RfTypeInfo = std::mem::zeroed();
            assert_eq!(rfGetTypeInfo(ctx, id, &mut info), RF_SUCCESS);
            (0..info.eventCount)
                .map(|i| {
                    let mut e: RfEventInfo = std::mem::zeroed();
                    assert_eq!(rfGetEventInfo(ctx, id, i, &mut e), RF_SUCCESS);
                    let name = |a: RfAtom| {
                        let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
                        if a == 0 {
                            return String::new();
                        }
                        rfGetAtomName(ctx, a, &mut p, &mut n);
                        String::from_utf8(std::slice::from_raw_parts(p as *const u8, n).to_vec()).unwrap()
                    };
                    (name(e.name), e.event, name(e.handler), e.payloadType)
                })
                .collect::<Vec<_>>()
        };
        let node = events("node");
        assert_eq!(node[0], ("click".to_string(), RF_ACTION_CLICK, "on-click".to_string(), RF_VALUE_TYPE_NULL));
        assert!(node.contains(&("drop".to_string(), RF_ACTION_DROP, "on-drop".to_string(), RF_VALUE_TYPE_STRING)));
        let input = events("input");
        assert_eq!(input.len(), node.len() + 2, "inherited events first");
        assert_eq!(input.last().unwrap().1, RF_ACTION_SUBMIT);

        // a registered type declares what it emits
        let ev = RfEventDesc {
            sType: RF_STRUCTURE_TYPE_EVENT_DESC,
            pNext: std::ptr::null(),
            name: "turned".as_ptr() as *const c_char,
            nameLength: 6,
            handler: std::ptr::null(),
            handlerLength: 0,
            payloadType: RF_VALUE_TYPE_FLOAT,
            doc: std::ptr::null(),
            docLength: 0,
        };
        let mut ci: RfTypeCreateInfo = std::mem::zeroed();
        ci.sType = RF_STRUCTURE_TYPE_TYPE_CREATE_INFO;
        (ci.name, ci.nameLength) = ("knob".as_ptr() as *const c_char, 4);
        (ci.pEvents, ci.eventCount) = (&ev, 1);
        let mut id = 0;
        assert_eq!(rfRegisterType(ctx, &ci, &mut id), RF_SUCCESS);
        let knob = events("knob");
        assert_eq!(knob.last().unwrap(), &("turned".to_string(), RF_ACTION_EMIT, String::new(), RF_VALUE_TYPE_FLOAT));
        rfDestroyContext(ctx);
    }
}

/// What the destroy callback saw.
#[derive(Default)]
struct Seen {
    batches: Vec<Vec<(RfNode, usize)>>,
    busy_result: RfResult,
    ctx: usize,
}

unsafe extern "C" fn on_destroyed(user: *mut c_void, nodes: *const RfDestroyedNode, count: u32) {
    let seen = unsafe { &mut *(user as *mut Seen) };
    let nodes = unsafe { std::slice::from_raw_parts(nodes, count as usize) };
    let mut batch: Vec<(RfNode, usize)> = nodes.iter().map(|n| (n.node, n.userData as usize)).collect();
    batch.sort();
    seen.batches.push(batch);
    // owner functions are busy here; user data still works
    seen.busy_result = unsafe { rfUpdate(seen.ctx as RfContext, 10.0, 10.0) };
}

#[test]
fn user_data_and_the_destroy_callback() {
    unsafe {
        let ctx = context();
        let mut seen = Seen { ctx: ctx as usize, ..Default::default() };
        assert_eq!(rfSetNodesDestroyedCallback(ctx, Some(on_destroyed), &mut seen as *mut Seen as *mut c_void), RF_SUCCESS);
        let root = load(ctx, r#"<box><box id="p"><text id="k"/></box><box id="q"/></box>"#);
        let (p, k, q) = (by_id(ctx, "p"), by_id(ctx, "k"), by_id(ctx, "q"));
        for (n, d) in [(p, 1usize), (k, 2), (q, 3)] {
            assert_eq!(rfSetNodeUserData(ctx, n, d as *mut c_void), RF_SUCCESS);
        }
        let mut got: *mut c_void = std::ptr::null_mut();
        assert_eq!(rfGetNodeUserData(ctx, k, &mut got), RF_SUCCESS);
        assert_eq!(got as usize, 2);

        // a subtree goes: one batch at the next update, with the user data
        assert_eq!(rfDestroyNode(ctx, p), RF_SUCCESS);
        assert!(seen.batches.is_empty(), "delivered at the frame boundary");
        assert_eq!(rfGetNodeUserData(ctx, k, &mut got), RF_ERROR_INVALID_HANDLE);
        assert_eq!(rfUpdate(ctx, 100.0, 100.0), RF_SUCCESS);
        let mut want = vec![(p, 1), (k, 2)];
        want.sort();
        assert_eq!(seen.batches, [want]);
        assert_eq!(seen.busy_result, RF_ERROR_BUSY);
        assert_eq!(rfUpdate(ctx, 100.0, 100.0), RF_SUCCESS);
        assert_eq!(seen.batches.len(), 1, "nothing new: no call");

        // a node made and destroyed in code, without user data
        let mut n = 0;
        assert_eq!(make_node(ctx, "box", &mut n), RF_SUCCESS);
        assert_eq!(rfDestroyNode(ctx, n), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 100.0, 100.0), RF_SUCCESS);
        assert_eq!(seen.batches[1], [(n, 0)]);

        // the context goes: the nodes that still have user data
        let _ = root;
        rfDestroyContext(ctx);
        assert_eq!(seen.batches[2], [(q, 3)]);
    }
}

#[test]
fn batches_build_a_subtree_in_one_call() {
    unsafe {
        let ctx = context();
        let root = load(ctx, r#"<box id="root"/>"#);
        let (bx, text, prop) = (atom(ctx, "box"), atom(ctx, "text"), atom(ctx, "text"));
        let label = "made in a batch";
        let mut cmds: Vec<RfCommand> = vec![std::mem::zeroed(); 4];
        for c in &mut cmds {
            c.sType = RF_STRUCTURE_TYPE_COMMAND;
        }
        (cmds[0].r#type, cmds[0].name) = (RF_COMMAND_CREATE_NODE, bx);
        (cmds[1].r#type, cmds[1].name) = (RF_COMMAND_CREATE_NODE, text);
        (cmds[2].r#type, cmds[2].name, cmds[2].nodeRef) = (RF_COMMAND_SET_PROPERTY, prop, 2);
        cmds[2].value.r#type = RF_VALUE_TYPE_STRING;
        (cmds[2].value.string, cmds[2].value.stringLength) = (label.as_ptr() as *const c_char, label.len());
        (cmds[3].r#type, cmds[3].nodeRef, cmds[3].otherRef) = (RF_COMMAND_APPEND_CHILD, 1, 2);
        let mut made = [0u64; 4];
        assert_eq!(rfApplyCommands(ctx, cmds.as_ptr(), 4, made.as_mut_ptr()), RF_SUCCESS);
        assert!(made[0] != 0 && made[1] != 0 && made[2] == 0 && made[3] == 0);
        let mut one: RfCommand = std::mem::zeroed();
        (one.sType, one.r#type, one.node, one.other) = (RF_STRUCTURE_TYPE_COMMAND, RF_COMMAND_APPEND_CHILD, root, made[0]);
        assert_eq!(rfApplyCommands(ctx, &one, 1, std::ptr::null_mut()), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 100.0, 100.0), RF_SUCCESS);
        assert_eq!(text_of(rfGetTextContent, ctx, root), label);

        // a bad batch changes nothing
        let mut count = 0;
        rfGetChildCount(ctx, root, &mut count);
        cmds[3].otherRef = 4; // a reference forward
        cmds[0].node = root;
        assert_eq!(rfApplyCommands(ctx, cmds.as_ptr(), 4, made.as_mut_ptr()), RF_ERROR_INVALID_ARGUMENT);
        cmds[3].otherRef = 2;
        cmds[1].sType = 0;
        assert_eq!(rfApplyCommands(ctx, cmds.as_ptr(), 4, made.as_mut_ptr()), RF_ERROR_INVALID_ARGUMENT);
        let mut after = 0;
        rfGetChildCount(ctx, root, &mut after);
        assert_eq!(after, count);
        // a failing command stops the batch and names its index
        let mut bad: RfCommand = std::mem::zeroed();
        (bad.sType, bad.r#type, bad.node) = (RF_STRUCTURE_TYPE_COMMAND, RF_COMMAND_DETACH_NODE, 12345);
        let batch = [one, bad];
        assert_eq!(rfApplyCommands(ctx, batch.as_ptr(), 2, std::ptr::null_mut()), RF_ERROR_INVALID_HANDLE);
        let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
        rfGetLastError(ctx, &mut p, &mut n);
        assert!(String::from_utf8_lossy(std::slice::from_raw_parts(p as *const u8, n)).contains("command 1"));

        // from another thread: queued, applied at the next update
        let c = ctx as usize;
        let queued = std::thread::spawn(move || {
            let mut cmd: RfCommand = std::mem::zeroed();
            (cmd.sType, cmd.r#type, cmd.name) = (RF_STRUCTURE_TYPE_COMMAND, RF_COMMAND_CREATE_NODE, bx);
            let mut made = 0;
            (rfApplyCommands(c as RfContext, &cmd, 1, &mut made), made)
        })
        .join()
        .unwrap();
        assert_eq!(queued.0, RF_QUEUED);
        assert_ne!(queued.1, 0);
        rfDestroyContext(ctx);
    }
}

#[test]
fn loaders_versions_and_struct_types() {
    unsafe {
        // rfGetProcAddress finds every function, and only those
        for (name, _) in FUNCTIONS {
            assert!(rfGetProcAddress(name.as_ptr() as *const c_char, name.len()).is_some(), "{name}");
        }
        assert!(rfGetProcAddress("rfNope".as_ptr() as *const c_char, 6).is_none());
        let f = rfGetProcAddress("rfGetApiVersion".as_ptr() as *const c_char, 15).unwrap();
        let get: PFN_rfGetApiVersion = std::mem::transmute(f);
        assert_eq!(get(), RF_HEADER_VERSION);
        let mut n = 7u32;
        assert_eq!(rfEnumerateExtensions(&mut n, std::ptr::null_mut()), RF_SUCCESS);
        assert_eq!(n, 0);

        // 0.x: another minor version is refused
        let mut ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION - (1 << 12), workerThreads: 1, loadDefaultFonts: 0 };
        let mut ctx: RfContext = std::ptr::null_mut();
        assert_eq!(rfCreateContext(&ci, &mut ctx), RF_ERROR_INCOMPATIBLE_VERSION);
        ci.apiVersion = RF_HEADER_VERSION;
        assert_eq!(rfCreateContext(&ci, &mut ctx), RF_SUCCESS);

        // structs the app fills must carry their sType; output structs come back with it
        let root = load(ctx, r#"<box style="width: 50; height: 50" on-click="go"/>"#);
        let _ = root;
        let mut e: RfInputEvent = std::mem::zeroed();
        e.r#type = RF_INPUT_POINTER_MOVE;
        assert_eq!(rfInput(ctx, &e), RF_ERROR_INVALID_ARGUMENT);
        e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
        (e.x, e.y, e.pointerKind, e.pressure, e.timestampNs) = (10.0, 10.0, RF_POINTER_KIND_PEN, 0.5, 123);
        for ty in [RF_INPUT_POINTER_MOVE, RF_INPUT_POINTER_DOWN, RF_INPUT_POINTER_UP] {
            e.r#type = ty;
            assert_eq!(rfInput(ctx, &e), RF_SUCCESS);
        }
        let mut a: RfAction = std::mem::zeroed();
        assert_eq!(rfNextAction(ctx, &mut a), RF_SUCCESS);
        assert_eq!((a.sType, a.event), (RF_STRUCTURE_TYPE_ACTION, RF_ACTION_CLICK));
        rfDestroyContext(ctx);
    }
}

/// A finger (pointerKind touch, with its pointerId) drags a list: the list
/// scrolls and nothing is clicked.
#[test]
fn a_finger_drag_scrolls_through_the_c_api() {
    unsafe {
        let ctx = context();
        let rows: String = (0..20).map(|i| format!(r#"<box id="r{i}" on-click="row" style="height: 30; flex-shrink: 0"/>"#)).collect();
        load(ctx, &format!(r#"<box><box style="flex-direction: column; width: 100; height: 100; overflow: scroll">{rows}</box></box>"#));
        let mut e: RfInputEvent = std::mem::zeroed();
        (e.sType, e.pointerKind, e.pointerId, e.x) = (RF_STRUCTURE_TYPE_INPUT_EVENT, RF_POINTER_KIND_TOUCH, 5, 50.0);
        for (ty, y) in [(RF_INPUT_POINTER_DOWN, 80.0), (RF_INPUT_POINTER_MOVE, 50.0), (RF_INPUT_POINTER_MOVE, 20.0), (RF_INPUT_POINTER_UP, 20.0)] {
            (e.r#type, e.y) = (ty, y);
            assert_eq!(rfInput(ctx, &e), RF_SUCCESS);
        }
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        let mut a: RfAction = std::mem::zeroed();
        assert_eq!(rfNextAction(ctx, &mut a), RF_EMPTY, "a scroll is not a click");
        // 60 px up (and a fling on the real clock): the first rows went up out of view
        let mut n = 0;
        assert_eq!(rfHitTest(ctx, 50.0, 5.0, &mut n), RF_SUCCESS);
        assert!(n != 0 && n != by_id(ctx, "r0") && n != by_id(ctx, "r1"), "the list scrolled");
        rfDestroyContext(ctx);
    }
}
