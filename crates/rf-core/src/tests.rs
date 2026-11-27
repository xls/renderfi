use crate::types::{Kind, PropDesc, TypeDesc, flags};
use crate::*;

#[test]
fn builtin_types_are_reflected() {
    let ctx = Context::new();
    let r = ctx.registry();
    let node = r.find(atoms::NODE).unwrap();
    let boxt = r.find(atoms::BOX).unwrap();
    let text = r.find(atoms::TEXT).unwrap();
    assert!(r.is_a(boxt, node));
    assert!(r.is_a(text, node));
    assert!(!r.is_a(node, text));
    let ti = r.get(text).unwrap();
    // inherited properties first, then own
    assert_eq!(ti.props.first().unwrap().name, atoms::DISPLAY);
    // own properties come after the inherited ones
    let own_start = ti.props.iter().position(|p| p.declared_by == text).unwrap();
    assert!(ti.props[..own_start].iter().all(|p| p.declared_by == node));
    assert!(ti.props[own_start..].iter().any(|p| p.name == atoms::TEXT));
    let w = ti.property(atoms::WIDTH).unwrap();
    assert_eq!(w.default, Value::Length(Length::AUTO));
    assert!(w.flags & flags::LAYOUT != 0);
    let fd = ti.property(atoms::FLEX_DIRECTION).unwrap();
    assert!(matches!(&fd.kind, Kind::Enum(v) if v.contains(&atoms::COLUMN)));
    assert_eq!(ctx.atom_name(atoms::FLEX_DIRECTION).as_deref(), Some("flex-direction"));
    assert_eq!(ctx.intern("flex-direction"), atoms::FLEX_DIRECTION);
}

#[test]
fn set_get_with_coercion() {
    let mut ctx = Context::new();
    let n = ctx.create("box").unwrap();
    ctx.set(n, "width", 120.0).unwrap();
    assert_eq!(ctx.get(n, "width").unwrap(), Value::Length(Length::px(120.0)));
    ctx.set(n, "width", "50%").unwrap();
    assert_eq!(ctx.get(n, atoms::WIDTH).unwrap(), Value::Length(Length::percent(50.0)));
    ctx.set(n, "padding", "4 8").unwrap();
    assert_eq!(ctx.get(n, "padding").unwrap(), Value::Edges([4.0, 8.0, 4.0, 8.0]));
    ctx.set(n, "background-color", "#336699").unwrap();
    assert_eq!(ctx.get(n, "background-color").unwrap(), Value::Color(0xFF33_6699));
    ctx.set(n, "flex-direction", "column").unwrap();
    assert_eq!(ctx.get(n, "flex-direction").unwrap(), Value::Atom(atoms::COLUMN));
    // errors
    assert_eq!(ctx.set(n, "flex-direction", "diagonal").unwrap_err(), Error::TypeMismatch { expected: "enum", got: "string" });
    assert_eq!(ctx.set(n, "no-such-prop", 1).unwrap_err(), Error::UnknownProperty);
    assert!(matches!(ctx.set(n, "width", true), Err(Error::TypeMismatch { .. })));
    // reset to default
    ctx.set(n, "width", Value::Null).unwrap();
    assert_eq!(ctx.get(n, "width").unwrap(), Value::Length(Length::AUTO));
    // text only exists on text nodes
    assert_eq!(ctx.set(n, "text", "hi").unwrap_err(), Error::UnknownProperty);
    assert_eq!(ctx.create("nope").unwrap_err(), Error::UnknownType);
}

#[test]
fn generational_handles() {
    let mut ctx = Context::new();
    let a = ctx.create("box").unwrap();
    let b = ctx.create("box").unwrap();
    ctx.append_child(a, b).unwrap();
    ctx.destroy(a).unwrap();
    assert!(ctx.node(a).is_none());
    assert!(ctx.node(b).is_none(), "subtree destroyed");
    let c = ctx.create("box").unwrap();
    // c may reuse a slot but never an old id
    assert_ne!(c, a);
    assert_ne!(c, b);
    assert_eq!(ctx.set(a, "width", 1).unwrap_err(), Error::InvalidHandle);
    assert!(ctx.node(c).is_some());
}

#[test]
fn cycles_are_rejected() {
    let mut ctx = Context::new();
    let a = ctx.create("box").unwrap();
    let b = ctx.create("box").unwrap();
    ctx.append_child(a, b).unwrap();
    assert_eq!(ctx.append_child(b, a).unwrap_err(), Error::Cycle);
    assert_eq!(ctx.append_child(a, a).unwrap_err(), Error::Cycle);
    // re-parenting moves
    let c = ctx.create("box").unwrap();
    ctx.append_child(c, b).unwrap();
    assert!(ctx.node(a).unwrap().children.is_empty());
    assert_eq!(ctx.node(b).unwrap().parent, Some(c));
}

#[test]
fn remote_transactions_from_threads() {
    let mut ctx = Context::new();
    let root = ctx.create("box").unwrap();
    ctx.set_root(root).unwrap();
    let remote = ctx.remote();

    let handles: Vec<_> = (0..8)
        .map(|t| {
            let remote = remote.clone();
            std::thread::spawn(move || {
                for i in 0..50 {
                    let mut tx = remote.transaction();
                    let n = tx.create("text");
                    tx.set(n, "text", format!("t{t} i{i}"));
                    tx.set(n, "font-size", 12.0);
                    tx.append_child(root, n);
                    tx.commit();
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    // nothing visible before the frame boundary
    assert_eq!(ctx.node(root).unwrap().children.len(), 0);
    assert_eq!(ctx.apply_pending(), 400);
    assert!(ctx.take_errors().is_empty());
    let kids = &ctx.node(root).unwrap().children;
    assert_eq!(kids.len(), 400);
    for &k in kids {
        assert!(ctx.get(k, "text").unwrap().as_str().unwrap().starts_with('t'));
        assert_eq!(ctx.get(k, "font-size").unwrap(), Value::Float(12.0));
    }
}

/// Transactions take node ids from a block per thread: ids from many
/// threads never collide, stale handles stay stale, and the ids a thread
/// did not use are free again when it ends.
#[test]
fn node_ids_come_in_blocks_per_thread() {
    use std::collections::HashSet;
    let mut ctx = Context::new();
    let root = ctx.create("box").unwrap();
    ctx.set_root(root).unwrap();
    let remote = ctx.remote();
    let handles: Vec<_> = (0..6)
        .map(|_| {
            let remote = remote.clone();
            std::thread::spawn(move || {
                let mut ids = Vec::new();
                for _ in 0..100 {
                    let mut tx = remote.transaction();
                    let n = tx.create("box");
                    assert!(remote.is_live(n), "an id is valid at once");
                    tx.append_child(root, n);
                    tx.commit();
                    ids.push(n);
                }
                ids
            })
        })
        .collect();
    let ids: Vec<NodeId> = handles.into_iter().flat_map(|h| h.join().unwrap()).collect();
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 600, "no id twice");
    ctx.apply_pending();
    assert!(ctx.take_errors().is_empty());
    assert_eq!(ctx.node(root).unwrap().children.len(), 600);
    // a destroyed node's handle is stale, as before
    let gone = ids[0];
    ctx.destroy(gone).unwrap();
    assert!(!remote.is_live(gone));
    assert_eq!(ctx.set(gone, "width", 3.0), Err(Error::InvalidHandle));
    // the threads ended: the ids of their blocks (two of 64 each) they did
    // not use are free again, so new nodes take those slots
    let reserved = 1 + 6 * 128;
    for _ in 0..6 * 28 - 1 {
        let n = ctx.create("box").unwrap();
        assert!(n.index().unwrap() < reserved, "a slot of a block came back");
    }
}

#[test]
fn queued_errors_are_reported_not_fatal() {
    let mut ctx = Context::new();
    let remote = ctx.remote();
    let mut tx = remote.transaction();
    let n = tx.create("box");
    tx.set(n, "width", "not a length");
    tx.set(n, "height", 10);
    tx.commit();
    ctx.apply_pending();
    let errs = ctx.take_errors();
    assert_eq!(errs.len(), 1);
    assert!(matches!(errs[0].error, Error::TypeMismatch { .. }));
    // the rest of the transaction still applied
    assert_eq!(ctx.get(n, "height").unwrap(), Value::Length(Length::px(10.0)));
}

#[test]
fn runtime_registered_types_are_first_class() {
    let mut ctx = Context::new();
    let id = ctx
        .register_type(TypeDesc {
            name: "color-wheel".into(),
            base: Some("box".into()),
            doc: "A script-defined widget".into(),
            props: vec![PropDesc {
                name: "hue".into(),
                kind: Kind::Float,
                default: Value::Float(0.0),
                flags: flags::PAINT | flags::ANIMATABLE,
                doc: "Degrees".into(),
                category: "Color".into(),
            }],
            events: vec![],
        })
        .unwrap();
    let w = ctx.create("color-wheel").unwrap();
    ctx.set(w, "hue", 120).unwrap();
    ctx.set(w, "width", 64).unwrap(); // inherited from node
    assert_eq!(ctx.get(w, "hue").unwrap(), Value::Float(120.0));
    let boxt = ctx.registry().find(atoms::BOX).unwrap();
    assert!(ctx.registry().is_a(id, boxt));
    // hot reload: re-register keeps the id and live nodes
    let id2 = ctx
        .register_type(TypeDesc { name: "color-wheel".into(), base: Some("box".into()), doc: "v2".into(), props: vec![], events: vec![] })
        .unwrap();
    assert_eq!(id, id2);
    assert_eq!(ctx.set(w, "hue", 1).unwrap_err(), Error::UnknownProperty);
}

#[test]
fn style_inheritance() {
    let mut ctx = Context::new();
    let a = ctx.create("box").unwrap();
    let t = ctx.create("text").unwrap();
    ctx.append_child(a, t).unwrap();
    ctx.set(a, "color", "#ff0000").unwrap();
    ctx.set(a, "font-size", 20).unwrap();
    ctx.set(a, "flex-direction", "column").unwrap();
    let sa = style::compute(&ctx, a, &style::TextStyle::ROOT);
    let st = style::compute(&ctx, t, &sa.text);
    assert_eq!(st.text.color, 0xFFFF_0000);
    assert_eq!(st.text.font_size, 20.0);
    assert_eq!(sa.layout.flex_direction, rf_layout::FlexDirection::Column);
    // not inherited: flex-direction
    assert_eq!(st.layout.flex_direction, rf_layout::FlexDirection::Row);
}

#[test]
fn find_by_id() {
    let mut ctx = Context::new();
    let a = ctx.create("box").unwrap();
    ctx.set(a, "id", "viewport-top").unwrap();
    assert_eq!(ctx.find_by_id("viewport-top"), Some(a));
    assert_eq!(ctx.find_by_id("nope"), None);
}

#[test]
fn context_is_send_remote_is_send_sync() {
    fn send<T: Send>() {}
    fn sync<T: Sync>() {}
    send::<Context>();
    send::<Remote>();
    sync::<Remote>();
    send::<Transaction>();
}

#[test]
fn transform_lists_parse_and_make_matrices() {
    use style::{TransformFn, TransformList, TransformOrigin};
    let t = TransformList::parse("translate(10px, 50%) rotate(90deg) scale(2) scale(1, 3)").unwrap();
    assert_eq!(
        t.0,
        [
            TransformFn::Translate { x: 10.0, y: 0.0, x_percent: 0.0, y_percent: 50.0 },
            TransformFn::Rotate(90.0),
            TransformFn::Scale(2.0, 2.0),
            TransformFn::Scale(1.0, 3.0)
        ]
    );
    assert!(TransformList::parse("none").unwrap().is_none());
    assert!(TransformList::parse("").unwrap().is_none());
    // the single-axis forms and the angle units
    let t = TransformList::parse("translateY(-4) scaleX(0.5) rotate(0.25turn)").unwrap();
    assert_eq!(t.0[0], TransformFn::Translate { x: 0.0, y: -4.0, x_percent: 0.0, y_percent: 0.0 });
    assert_eq!((t.0[1], t.0[2], t.0[3]), (TransformFn::Scale(0.5, 1.0), TransformFn::Rotate(90.0), TransformFn::None));
    assert!(matches!(TransformList::parse("rotate(3.14159265rad)").unwrap().0[0], TransformFn::Rotate(d) if (d - 180.0).abs() < 0.001));
    // what is not supported says so
    for bad in ["matrix(1, 0, 0, 1, 0, 0)", "skewX(10deg)", "rotate3d(1, 0, 0, 45deg)", "translateZ(4px)", "perspective(100px)"] {
        let e = TransformList::parse(bad).unwrap_err();
        assert!(e.contains("not supported"), "{e}");
    }
    for bad in ["rotate(10deg, 2)", "scale()", "translate(auto)", "rotate", "scale(a)", "rotate(1) rotate(2) rotate(3) rotate(4) rotate(5)"] {
        assert!(TransformList::parse(bad).is_err(), "{bad}");
    }

    // matrices: a 100 x 40 box at (10, 20); the default origin is its center (60, 40)
    let rect = [10.0, 20.0, 100.0, 40.0];
    let at = |list: &str, origin: &str, x: f32, y: f32| {
        let m = TransformList::parse(list).unwrap().matrix(&TransformOrigin::parse(origin).unwrap(), rect);
        ((m[0] * x + m[2] * y + m[4]).round(), (m[1] * x + m[3] * y + m[5]).round())
    };
    assert_eq!(at("rotate(90deg)", "", 110.0, 40.0), (60.0, 90.0), "the right edge's middle turns to below the center");
    assert_eq!(at("scale(2)", "", 10.0, 20.0), (-40.0, 0.0));
    assert_eq!(at("scale(2)", "top left", 110.0, 60.0), (210.0, 100.0));
    assert_eq!(at("scale(2)", "left", 10.0, 40.0), (10.0, 40.0), "a lone keyword: the other axis is the center");
    assert_eq!(at("scale(2)", "bottom", 60.0, 60.0), (60.0, 60.0));
    assert_eq!(at("scale(2)", "100% 10px", 110.0, 30.0), (110.0, 30.0));
    assert_eq!(at("translate(50%, -100%)", "", 10.0, 20.0), (60.0, -20.0), "percent of the node's own size");
    // as in CSS: the last function applies to the node first
    assert_eq!(at("translate(100px, 0) rotate(90deg)", "", 110.0, 40.0), (160.0, 90.0));
    assert_eq!(at("rotate(90deg) translate(100px, 0)", "", 110.0, 40.0), (60.0, 190.0));
    assert!(TransformOrigin::parse("left top 4px").is_err(), "no z");
    assert!(TransformOrigin::parse("left right").is_err());
    assert_eq!(TransformOrigin::parse("top right").unwrap(), TransformOrigin { x: 0.0, y: 0.0, x_percent: 100.0, y_percent: 0.0 });

    // mixing: same functions blend one by one, `none` counts as "nothing yet"
    let a = TransformList::parse("rotate(-90deg)").unwrap();
    assert_eq!(a.mix(&TransformList::default(), 0.5).unwrap().0[0], TransformFn::Rotate(-45.0));
    let b = TransformList::parse("translate(10px, 0) scale(2)").unwrap();
    let half = TransformList::default().mix(&b, 0.5).unwrap();
    assert_eq!((half.0[0], half.0[1]), (TransformFn::Translate { x: 5.0, y: 0.0, x_percent: 0.0, y_percent: 0.0 }, TransformFn::Scale(1.5, 1.5)));
    assert_eq!(a.mix(&b, 0.5), None, "different functions do not blend");
}

#[test]
fn transform_is_part_of_the_computed_style() {
    let mut ctx = Context::new();
    let a = ctx.create("box").unwrap();
    assert!(style::compute(&ctx, a, &style::TextStyle::ROOT).paint.transform.is_none());
    ctx.set(a, "transform", "rotate(45deg)").unwrap();
    ctx.set(a, "transform-origin", "top left").unwrap();
    let paint = style::compute(&ctx, a, &style::TextStyle::ROOT).paint;
    assert_eq!(paint.transform_list().0[0], style::TransformFn::Rotate(45.0));
    assert_eq!(paint.transform.unwrap().origin.x_percent, 0.0);
    // a value that cannot be used is skipped with a warning
    ctx.set(a, "transform", "skew(10deg)").unwrap();
    let mut warnings = Vec::new();
    let cs = style::compute_layered(&ctx, a, &style::TextStyle::ROOT, &[], &crate::LenEnv::default(), &mut warnings);
    assert!(cs.paint.transform.is_none());
    assert!(warnings.len() == 1 && warnings[0].contains("skew"), "{warnings:?}");
}

#[test]
fn structure_version_moves_only_with_tree_edits() {
    let mut ctx = Context::new();
    let root = ctx.create("box").unwrap();
    ctx.set_root(root).unwrap();
    let a = ctx.create("box").unwrap();
    let b = ctx.create("text").unwrap();
    ctx.append_child(root, a).unwrap();
    ctx.append_child(root, b).unwrap();
    let v = ctx.structure_version();
    // properties and dirty bits never move it
    ctx.set(b, "text", "hello").unwrap();
    ctx.set(a, "width", 50.0).unwrap();
    ctx.clear_dirty();
    assert_eq!(ctx.structure_version(), v);
    // every edit of the tree does
    let mut last = v;
    let mut moved = |ctx: &Context| {
        assert!(ctx.structure_version() > last);
        last = ctx.structure_version();
    };
    ctx.insert_child(root, 0, b).unwrap();
    moved(&ctx);
    ctx.detach(a).unwrap();
    moved(&ctx);
    let c = ctx.create("box").unwrap();
    moved(&ctx);
    ctx.append_child(a, c).unwrap();
    moved(&ctx);
    ctx.destroy(c).unwrap();
    moved(&ctx);
    ctx.set_root(a).unwrap();
    moved(&ctx);
}
