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

/// A type that gives a base property a new default (the backdrop's width,
/// position, top-layer) keeps the base's category and doc: tools still
/// see a style property, not a property of the type's own.
#[test]
fn a_new_default_keeps_the_category_and_the_doc_of_the_base() {
    let ctx = Context::new();
    let r = ctx.registry();
    let node = r.get(r.find(atoms::NODE).unwrap()).unwrap();
    let backdrop = r.get(r.find(ctx.intern("backdrop")).unwrap()).unwrap();
    for name in ["width", "left", "position", "justify-content", "top-layer"] {
        let a = ctx.intern(name);
        let (base, new) = (node.property(a).unwrap(), backdrop.property(a).unwrap());
        assert_ne!(new.default, base.default, "{name}: a new default");
        assert_eq!(ctx.atom_name(new.category), ctx.atom_name(base.category), "{name}");
        if name == "left" {
            assert_eq!(new.doc, base.doc, "{name}: no doc of its own, the base's");
        }
    }
    // a doc of its own wins
    let a = ctx.intern("position");
    assert_eq!(&*backdrop.property(a).unwrap().doc, "Covers the window.");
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
    assert_eq!(ctx.set(n, "flex-direction", "diagonal").unwrap_err(), Error::TypeMismatch { property: "flex-direction".into(), expected: "enum", got: "string" });
    assert_eq!(ctx.set(n, "no-such-prop", 1).unwrap_err(), Error::UnknownProperty { ty: "box".into(), name: "no-such-prop".into(), nearest: None });
    // a wrong name comes back with the closest right one
    let e = ctx.set(n, "widht", 1).unwrap_err();
    assert_eq!(e, Error::UnknownProperty { ty: "box".into(), name: "widht".into(), nearest: Some("width".into()) });
    assert_eq!(e.to_string(), "type 'box' has no property 'widht'; did you mean 'width'?");
    assert!(matches!(ctx.set(n, "width", true), Err(Error::TypeMismatch { .. })));
    // reset to default
    ctx.set(n, "width", Value::Null).unwrap();
    assert_eq!(ctx.get(n, "width").unwrap(), Value::Length(Length::AUTO));
    // text only exists on text nodes
    assert!(matches!(ctx.set(n, "text", "hi").unwrap_err(), Error::UnknownProperty { .. }));
    assert_eq!(ctx.create("nope").unwrap_err(), Error::UnknownType { name: "nope".into(), nearest: Some("node".into()) });
    assert_eq!(ctx.create("bxo").unwrap_err().to_string(), "unknown type 'bxo'; did you mean 'box'?");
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
    assert_eq!(ctx.set(a, "width", 1).unwrap_err(), Error::InvalidHandle { node: a });
    assert!(ctx.node(c).is_some());
}

#[test]
fn cycles_are_rejected() {
    let mut ctx = Context::new();
    let a = ctx.create("box").unwrap();
    let b = ctx.create("box").unwrap();
    ctx.append_child(a, b).unwrap();
    assert_eq!(ctx.append_child(b, a).unwrap_err(), Error::Cycle { node: a, parent: b });
    assert_eq!(ctx.append_child(a, a).unwrap_err(), Error::Cycle { node: a, parent: a });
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
    assert_eq!(ctx.set(gone, "width", 3.0), Err(Error::InvalidHandle { node: gone }));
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
    assert!(matches!(ctx.set(w, "hue", 1).unwrap_err(), Error::UnknownProperty { .. }));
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
            TransformFn::Scale(1.0, 3.0),
            TransformFn::None,
            TransformFn::None
        ]
    );
    assert!(!t.is_3d());
    assert!(TransformList::parse("none").unwrap().is_none());
    assert!(TransformList::parse("").unwrap().is_none());
    // the single-axis forms and the angle units
    let t = TransformList::parse("translateY(-4) scaleX(0.5) rotate(0.25turn)").unwrap();
    assert_eq!(t.0[0], TransformFn::Translate { x: 0.0, y: -4.0, x_percent: 0.0, y_percent: 0.0 });
    assert_eq!((t.0[1], t.0[2], t.0[3]), (TransformFn::Scale(0.5, 1.0), TransformFn::Rotate(90.0), TransformFn::None));
    assert!(matches!(TransformList::parse("rotate(3.14159265rad)").unwrap().0[0], TransformFn::Rotate(d) if (d - 180.0).abs() < 0.001));
    // a function that does not exist says which ones do
    let e = TransformList::parse("turn(10deg)").unwrap_err();
    assert!(e.contains("'turn' is not one of translate,") && e.contains("matrix3d"), "{e}");
    for bad in [
        "rotate(10deg, 2)",
        "scale()",
        "translate(auto)",
        "rotate",
        "scale(a)",
        "rotate(1) rotate(2) rotate(3) rotate(4) rotate(5) rotate(6) rotate(7)",
        "matrix(1, 0, 0, 1, 0)",
        "matrix3d(1, 0, 0, 1, 0, 0)",
        "translateZ(50%)",
        "translate3d(1px, 2px)",
        "rotate3d(1, 0, 0)",
        "perspective(-10px)",
        "skew(10px)",
    ] {
        assert!(TransformList::parse(bad).is_err(), "{bad}");
    }
    // skew and matrix
    let t = TransformList::parse("skew(10deg, 20deg) skewX(0.5turn) skewY(5deg) matrix(1, 2, 3, 4, 5, 6)").unwrap();
    assert_eq!((t.0[0], t.0[1], t.0[2], t.0[3]), (TransformFn::Skew(10.0, 20.0), TransformFn::Skew(180.0, 0.0), TransformFn::Skew(0.0, 5.0), TransformFn::Matrix([1.0, 2.0, 3.0, 4.0, 5.0, 6.0])));
    assert!(!t.is_3d());
    // the 3D functions (a space before the bracket and none after a comma are fine)
    let t = TransformList::parse("perspective(600px) translate3d(1px,50%,3px) translateZ(-4px) rotateX(10deg) rotateY(0.5turn) rotate3d(1, 1, 0, 45deg)").unwrap();
    assert_eq!(
        t.0,
        [
            TransformFn::Perspective(600.0),
            TransformFn::Translate3d { x: 1.0, y: 0.0, x_percent: 0.0, y_percent: 50.0, z: 3.0 },
            TransformFn::Translate3d { x: 0.0, y: 0.0, x_percent: 0.0, y_percent: 0.0, z: -4.0 },
            TransformFn::Rotate3d { x: 1.0, y: 0.0, z: 0.0, degrees: 10.0 },
            TransformFn::Rotate3d { x: 0.0, y: 1.0, z: 0.0, degrees: 180.0 },
            TransformFn::Rotate3d { x: 1.0, y: 1.0, z: 0.0, degrees: 45.0 },
        ]
    );
    assert!(t.is_3d());
    let t = TransformList::parse("scaleZ(2) scale3d(1, 2, 3) rotateZ(30deg) perspective(none)").unwrap();
    assert_eq!((t.0[0], t.0[1], t.0[2], t.0[3]), (TransformFn::Scale3d(1.0, 1.0, 2.0), TransformFn::Scale3d(1.0, 2.0, 3.0), TransformFn::Rotate(30.0), TransformFn::Perspective(0.0)));
    // a matrix3d that stays in the plane is a 2D matrix
    assert_eq!(TransformList::parse("matrix3d(1, 2, 0, 0, 3, 4, 0, 0, 0, 0, 1, 0, 5, 6, 0, 1)").unwrap().0[0], TransformFn::Matrix([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
    assert!(matches!(TransformList::parse("matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, -0.01, 0, 0, 0, 1)").unwrap().0[0], TransformFn::Matrix3d(m) if m[11] == -0.01));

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
    // skew and matrix in the plane
    assert_eq!(at("skewX(45deg)", "top left", 10.0, 60.0), (50.0, 60.0), "the bottom moves right by its distance from the origin");
    assert_eq!(at("matrix(2, 0, 0, 3, 5, 7)", "top left", 20.0, 30.0), (35.0, 57.0));
    assert_eq!(TransformOrigin::parse("left top 4px").unwrap(), TransformOrigin { x: 0.0, y: 0.0, x_percent: 0.0, y_percent: 0.0, z: 4.0 });
    assert!(TransformOrigin::parse("left top 4%").is_err(), "z is a length");
    assert!(TransformOrigin::parse_as("perspective-origin", "left top 4px", false).unwrap_err().starts_with("perspective-origin: "));
    assert!(TransformOrigin::parse("left right").is_err());
    assert_eq!(TransformOrigin::parse("top right").unwrap(), TransformOrigin { x: 0.0, y: 0.0, x_percent: 100.0, y_percent: 0.0, z: 0.0 });

    // 3D matrices: the same box. A quarter turn around y squashes it to a
    // line at the center; a point moved towards the eye grows with perspective
    let at3 = |list: &str, origin: &str, x: f32, y: f32| {
        let m = TransformList::parse(list).unwrap().matrix3d(&TransformOrigin::parse(origin).unwrap(), rect);
        let w = m[3] * x + m[7] * y + m[15];
        (((m[0] * x + m[4] * y + m[12]) / w).round(), ((m[1] * x + m[5] * y + m[13]) / w).round())
    };
    assert_eq!(at3("rotateY(90deg)", "", 110.0, 40.0), (60.0, 40.0));
    assert_eq!(at3("rotateY(180deg)", "", 110.0, 40.0), (10.0, 40.0), "half a turn mirrors it");
    assert_eq!(at3("rotateX(180deg)", "", 60.0, 20.0), (60.0, 60.0));
    assert_eq!(at3("perspective(100px) translateZ(50px)", "", 110.0, 40.0), (160.0, 40.0), "half way to the eye: twice as large");
    assert_eq!(at3("perspective(100px) translateZ(50px)", "top left", 110.0, 60.0), (210.0, 100.0));
    assert_eq!(at3("translate3d(10px, 50%, 0)", "", 10.0, 20.0), (20.0, 40.0));
    assert_eq!(at3("scale3d(2, 2, 5)", "", 10.0, 20.0), (-40.0, 0.0));
    // the z of the origin: turning around a line behind the box moves it sideways
    assert_eq!(at3("rotateY(90deg)", "50% 50% -50px", 60.0, 40.0), (110.0, 40.0));
    // a list without 3D gives the same through both ways
    let list = TransformList::parse("translate(10px, 20%) rotate(30deg) skew(10deg) scale(2, 3)").unwrap();
    let (m, m4) = (list.matrix(&TransformOrigin::CENTER, rect), list.matrix3d(&TransformOrigin::CENTER, rect));
    assert!(crate::transform3d::affine_part(&m4).iter().zip(&m).all(|(a, b)| (a - b).abs() < 1e-3) && crate::transform3d::is_2d(&m4));

    // mixing: same functions blend one by one, `none` counts as "nothing yet"
    let a = TransformList::parse("rotate(-90deg)").unwrap();
    assert_eq!(a.mix(&TransformList::default(), 0.5).unwrap().0[0], TransformFn::Rotate(-45.0));
    let b = TransformList::parse("translate(10px, 0) scale(2)").unwrap();
    let half = TransformList::default().mix(&b, 0.5).unwrap();
    assert_eq!((half.0[0], half.0[1]), (TransformFn::Translate { x: 5.0, y: 0.0, x_percent: 0.0, y_percent: 0.0 }, TransformFn::Scale(1.5, 1.5)));
    // different functions: the matrices blend (a turn to a move and a scale)
    let m = a.mix(&b, 0.5).unwrap();
    let TransformFn::Matrix(m) = m.0[0] else { panic!("a matrix: {m:?}") };
    let s = 1.5 * std::f32::consts::FRAC_1_SQRT_2;
    assert!([s, -s, s, s, 5.0, 0.0].iter().zip(&m).all(|(x, y)| (x - y).abs() < 1e-4), "-45 degrees at scale 1.5, moved by 5: {m:?}");
    // ... but not with a percentage: the matrix needs the node's size
    assert_eq!(TransformList::parse("translate(50%, 0)").unwrap().mix(&a, 0.5), None);

    // 3D: the same axis blends by the angle, half a turn around y is a quarter turn half way
    let parse = |s: &str| TransformList::parse(s).unwrap();
    assert_eq!(parse("rotateY(0deg)").mix(&parse("rotateY(180deg)"), 0.5).unwrap().0[0], TransformFn::Rotate3d { x: 0.0, y: 1.0, z: 0.0, degrees: 90.0 });
    assert_eq!(TransformList::default().mix(&parse("rotateX(90deg) translateZ(10px)"), 0.5).unwrap().0[..2], [TransformFn::Rotate3d { x: 1.0, y: 0.0, z: 0.0, degrees: 45.0 }, TransformFn::Translate3d { x: 0.0, y: 0.0, x_percent: 0.0, y_percent: 0.0, z: 5.0 }]);
    // one family: translate with translate3d, rotate with rotate3d around z, scale with scale3d
    assert_eq!(parse("translate(10px, 0)").mix(&parse("translate3d(0, 0, 8px)"), 0.5).unwrap().0[0], TransformFn::Translate3d { x: 5.0, y: 0.0, x_percent: 0.0, y_percent: 0.0, z: 4.0 });
    assert_eq!(parse("rotate(10deg)").mix(&parse("rotate3d(0, 0, 2, 30deg)"), 0.5).unwrap().0[0], TransformFn::Rotate3d { x: 0.0, y: 0.0, z: 1.0, degrees: 20.0 });
    assert_eq!(parse("scale(2)").mix(&parse("scaleZ(3)"), 0.5).unwrap().0[0], TransformFn::Scale3d(1.5, 1.5, 2.0));
    // no turn yet: the axis of the other side
    assert_eq!(parse("rotateX(0deg)").mix(&parse("rotateY(90deg)"), 0.5).unwrap().0[0], TransformFn::Rotate3d { x: 0.0, y: 1.0, z: 0.0, degrees: 45.0 });
    // perspective blends by 1 / d, also from none
    assert_eq!(parse("perspective(100px)").mix(&parse("perspective(none)"), 0.5).unwrap().0[0], TransformFn::Perspective(200.0));
    assert_eq!(parse("skewX(10deg)").mix(&parse("skew(30deg, 20deg)"), 0.5).unwrap().0[0], TransformFn::Skew(20.0, 10.0));
    // different axes: by the matrices, along the arc. From a quarter turn
    // around x to one around y the middle is a turn around (1, 1, 0)
    let m = parse("rotateX(90deg)").mix(&parse("rotateY(90deg)"), 0.5).unwrap();
    let TransformFn::Matrix3d(m) = m.0[0] else { panic!("a 3D matrix: {m:?}") };
    let (qx, qy) = (crate::transform3d::rotate(1.0, 0.0, 0.0, 90.0), crate::transform3d::rotate(0.0, 1.0, 0.0, 90.0));
    let direct = crate::transform3d::interpolate(&qx, &qy, 0.5).unwrap();
    assert_eq!(m, direct);
    assert!((m[0] - m[5]).abs() < 1e-4 && (m[2] + m[6]).abs() < 1e-4, "the same for x and y: {m:?}");
    // a mismatch in 2D lists that are mixed with a 3D one becomes a 3D matrix; the ends are the lists
    let (from, to) = (parse("scale(2) rotate(20deg)"), parse("rotateY(60deg)"));
    let close = |l: &TransformList, want: &TransformList| l.local3d(0.0, 0.0).iter().zip(&want.local3d(0.0, 0.0)).all(|(a, b)| (a - b).abs() < 1e-4);
    assert!(close(&from.mix(&to, 0.0).unwrap(), &from) && close(&from.mix(&to, 1.0).unwrap(), &to));
    // a matrix that squashes all flat has no parts: the value switches half way
    let flat = parse("scale(0) rotate(10deg)");
    assert_eq!((flat.mix(&to, 0.4), flat.mix(&to, 0.6)), (Some(flat), Some(to)));
    // matrix to matrix
    assert_eq!(parse("matrix(1, 0, 0, 1, 0, 0)").mix(&parse("matrix(3, 0, 0, 3, 10, 0)"), 0.5).unwrap().0[0], TransformFn::Matrix([2.0, 0.0, 0.0, 2.0, 5.0, 0.0]));
}

#[test]
fn the_3d_properties_are_part_of_the_computed_style() {
    let mut ctx = Context::new();
    let a = ctx.create("box").unwrap();
    let style_of = |ctx: &Context| {
        let mut warnings = Vec::new();
        (style::compute_layered(ctx, a, &style::TextStyle::ROOT, &[], &crate::LenEnv::default(), &mut warnings).paint.transform, warnings)
    };
    // a perspective alone makes a transform entry without functions
    ctx.set(a, "perspective", "600px").unwrap();
    ctx.set(a, "perspective-origin", "left 25%").unwrap();
    let t = style_of(&ctx).0.expect("an entry");
    assert!(t.list.is_none() && t.perspective == 600.0 && !t.preserve_3d && !t.backface_hidden);
    assert_eq!((t.perspective_origin.x_percent, t.perspective_origin.y_percent), (0.0, 25.0));
    // the eye is in front of the origin: a point there stays, others move away from it
    let p = t.perspective_matrix([100.0, 100.0, 200.0, 80.0]).unwrap();
    let at = |x: f32, y: f32, z: f32| {
        let w = p[3] * x + p[7] * y + p[11] * z + p[15];
        (((p[0] * x + p[4] * y + p[8] * z + p[12]) / w).round(), ((p[1] * x + p[5] * y + p[9] * z + p[13]) / w).round())
    };
    assert_eq!((at(100.0, 120.0, 300.0), at(200.0, 120.0, 300.0), at(200.0, 120.0, 0.0)), ((100.0, 120.0), (300.0, 120.0), (200.0, 120.0)));
    ctx.set(a, "perspective", "none").unwrap();
    assert!(style_of(&ctx).0.is_none());
    ctx.set(a, "transform-style", "preserve-3d").unwrap();
    assert!(style_of(&ctx).0.unwrap().preserve_3d);
    ctx.set(a, "transform-style", "flat").unwrap();
    ctx.set(a, "backface-visibility", "hidden").unwrap();
    ctx.set(a, "transform", "rotateY(180deg)").unwrap();
    ctx.set(a, "transform-origin", "left top 10px").unwrap();
    let t = style_of(&ctx).0.unwrap();
    assert!(t.backface_hidden && !t.preserve_3d && t.list.is_3d() && t.origin.z == 10.0);
    // dropping the functions keeps the entry while a 3D property is set
    let mut paint = style::compute(&ctx, a, &style::TextStyle::ROOT).paint;
    paint.set_transform_list(style::TransformList::default());
    assert!(paint.transform.as_ref().is_some_and(|t| t.list.is_none() && t.backface_hidden));
    // values that cannot be read: a warning, and the value counts as not set
    ctx.set(a, "perspective", "near").unwrap();
    ctx.set(a, "perspective-origin", "left top 4px").unwrap();
    let (t, warnings) = style_of(&ctx);
    assert_eq!(t.unwrap().perspective, 0.0);
    assert!(warnings.iter().any(|w| w == "perspective: 'near' is not none or a length") && warnings.iter().any(|w| w.starts_with("perspective-origin: 'left top 4px' is not one or two of")), "{warnings:?}");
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
    ctx.set(a, "transform", "turn(10deg)").unwrap();
    let mut warnings = Vec::new();
    let cs = style::compute_layered(&ctx, a, &style::TextStyle::ROOT, &[], &crate::LenEnv::default(), &mut warnings);
    assert!(cs.paint.transform.is_none());
    assert!(warnings.len() == 1 && warnings[0].contains("'turn' is not one of"), "{warnings:?}");
}

#[test]
fn the_single_transform_properties_parse_the_web_forms() {
    use style::{Single, TransformFn as F};
    let ok = |w: Single, s: &str| w.parse(s).unwrap_or_else(|e| panic!("{s}: {e}"));
    assert_eq!(ok(Single::Translate, "none"), F::None);
    assert_eq!(ok(Single::Translate, "10px"), F::Translate { x: 10.0, y: 0.0, x_percent: 0.0, y_percent: 0.0 });
    assert_eq!(ok(Single::Translate, "10px 20%"), F::Translate { x: 10.0, y: 0.0, x_percent: 0.0, y_percent: 20.0 });
    assert_eq!(ok(Single::Translate, "1px 2px 3px"), F::Translate3d { x: 1.0, y: 2.0, x_percent: 0.0, y_percent: 0.0, z: 3.0 });
    assert_eq!(ok(Single::Rotate, "45deg"), F::Rotate(45.0));
    assert_eq!(ok(Single::Rotate, "z 1turn"), F::Rotate(360.0));
    assert_eq!(ok(Single::Rotate, "x 30deg"), F::Rotate3d { x: 1.0, y: 0.0, z: 0.0, degrees: 30.0 });
    assert_eq!(ok(Single::Rotate, "30deg y"), F::Rotate3d { x: 0.0, y: 1.0, z: 0.0, degrees: 30.0 });
    assert_eq!(ok(Single::Rotate, "1 1 0 60deg"), F::Rotate3d { x: 1.0, y: 1.0, z: 0.0, degrees: 60.0 });
    assert_eq!(ok(Single::Scale, "1.2"), F::Scale(1.2, 1.2));
    assert_eq!(ok(Single::Scale, "1 2"), F::Scale(1.0, 2.0));
    assert_eq!(ok(Single::Scale, "50%"), F::Scale(0.5, 0.5));
    assert_eq!(ok(Single::Scale, "1 2 3"), F::Scale3d(1.0, 2.0, 3.0));
    assert_eq!(ok(Single::Scale, "none"), F::None);
    for (w, s) in [(Single::Translate, "1px 2px 3px 4px"), (Single::Translate, "1px 2px 3%"), (Single::Rotate, "w 10deg"), (Single::Rotate, "1 1 60deg"), (Single::Scale, "big")] {
        assert!(w.parse(s).is_err(), "{s}");
    }
}

#[test]
fn the_single_transforms_apply_before_transform_around_the_origin() {
    let mut ctx = Context::new();
    let a = ctx.create("box").unwrap();
    let style_of = |ctx: &Context| {
        let mut warnings = Vec::new();
        let t = style::compute_layered(ctx, a, &style::TextStyle::ROOT, &[], &crate::LenEnv::default(), &mut warnings).paint.transform;
        (t, warnings)
    };
    ctx.set(a, "translate", "10px 5px").unwrap();
    ctx.set(a, "rotate", "90deg").unwrap();
    ctx.set(a, "scale", "2").unwrap();
    ctx.set(a, "transform", "translate(3px, 0)").unwrap();
    let t = style_of(&ctx).0.expect("a transform");
    // the same as one transform list in the order translate, rotate, scale, transform
    let list = style::TransformList::parse("translate(10px, 5px) rotate(90deg) scale(2) translate(3px, 0)").unwrap();
    let rect = [20.0, 30.0, 100.0, 40.0];
    let (m, want) = (t.matrix(rect), list.matrix(&t.origin, rect));
    for (a, b) in m.iter().zip(&want) {
        assert!((a - b).abs() < 1e-3, "{m:?} != {want:?}");
    }
    // the point (x, y) of the box goes to: center + 10,5 + rotated(2 * (x - center + 3, ...))
    let center = (70.0, 50.0);
    let at = |x: f32, y: f32| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
    let p = at(center.0, center.1);
    assert!((p.0 - 80.0).abs() < 1e-3 && (p.1 - 61.0).abs() < 1e-3, "{p:?}");
    assert!(!t.is_3d() && t.moves());
    // 3D: rotate around x makes the transform 3D
    ctx.set(a, "rotate", "x 40deg").unwrap();
    assert!(style_of(&ctx).0.unwrap().is_3d());
    // none: the node needs no transform
    for p in ["translate", "rotate", "scale", "transform"] {
        ctx.set(a, p, "none").unwrap();
    }
    assert!(style_of(&ctx).0.is_none());
    // a value that cannot be read gives a warning and counts as not set
    ctx.set(a, "scale", "big").unwrap();
    let (t, warnings) = style_of(&ctx);
    assert!(t.is_none() && warnings.iter().any(|w| w.starts_with("scale: 'big'")), "{warnings:?}");
    // set and read one of them, as an animation does
    let mut paint = style::compute(&ctx, a, &style::TextStyle::ROOT).paint;
    paint.set_single_transform(style::Single::Rotate, style::TransformFn::Rotate(10.0));
    assert_eq!(paint.single_transform(style::Single::Rotate), style::TransformFn::Rotate(10.0));
    paint.set_single_transform(style::Single::Rotate, style::TransformFn::None);
    assert!(paint.transform.is_none());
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

#[test]
fn filter_lists_parse_and_blend() {
    use crate::effects::{FilterFn, FilterList};
    let f = FilterList::parse("blur(4px) brightness(120%) contrast(0.9) grayscale() sepia(50%) saturate(1.8) hue-rotate(0.25turn) invert(1) opacity(0.5) drop-shadow(2px 4px 6px #00000080)").unwrap();
    assert_eq!(
        f.0,
        [
            FilterFn::Blur(4.0),
            FilterFn::Brightness(1.2),
            FilterFn::Contrast(0.9),
            FilterFn::Grayscale(1.0),
            FilterFn::Sepia(0.5),
            FilterFn::Saturate(1.8),
            FilterFn::HueRotate(90.0),
            FilterFn::Invert(1.0),
            FilterFn::Opacity(0.5),
            FilterFn::DropShadow { dx: 2.0, dy: 4.0, blur: 6.0, color: 0x8000_0000 },
        ]
    );
    assert!(FilterList::parse("none").unwrap().is_none() && FilterList::parse("").unwrap().is_none());
    // amounts above 1 are cut where CSS says so; colour first in a shadow
    assert_eq!(FilterList::parse("grayscale(300%) drop-shadow(red 1px 2px)").unwrap().0, [FilterFn::Grayscale(1.0), FilterFn::DropShadow { dx: 1.0, dy: 2.0, blur: 0.0, color: 0xFFFF_0000 }]);
    for (bad, says) in [
        ("blur(-1px)", "filter: wrong arguments in 'blur(-1px)'"),
        ("glow(2)", "filter: 'glow' is not one of blur, brightness"),
        ("blur 4px", "filter: 'blur' is not a function"),
        ("drop-shadow(1px)", "filter: wrong arguments in 'drop-shadow(1px)'"),
        ("brightness(-2)", "filter: wrong arguments"),
    ] {
        let e = FilterList::parse(bad).unwrap_err();
        assert!(e.contains(says), "{bad}: {e}");
    }
    assert!(FilterList::parse_as("backdrop-filter", "x(1)").unwrap_err().starts_with("backdrop-filter:"));
    // math in the arguments, as browsers read it (a var() is in by now)
    assert_eq!(
        FilterList::parse("blur(calc(24px * calc(1 + (0.7 - 0.2) * 0.6))) saturate(calc(2 * 0.9)) drop-shadow(calc(1px + 1px) 0 calc(3px * 2) #000000)").unwrap().0,
        [FilterFn::Blur(24.0 * 1.3), FilterFn::Saturate(1.8), FilterFn::DropShadow { dx: 2.0, dy: 0.0, blur: 6.0, color: 0xFF00_0000 }]
    );
    assert!(FilterList::parse("blur(calc(1px - 4px))").is_err(), "a negative blur, also from math");

    // blending: function by function, a shorter list ends in functions that change nothing
    let from = FilterList::parse("blur(2px)").unwrap();
    let to = FilterList::parse("blur(10px) brightness(0.5) drop-shadow(4px 0 8px #000000)").unwrap();
    let half = from.mix(&to, 0.5).unwrap();
    assert_eq!(half.0[..2], [FilterFn::Blur(6.0), FilterFn::Brightness(0.75)]);
    assert_eq!(half.0[2], FilterFn::DropShadow { dx: 2.0, dy: 0.0, blur: 4.0, color: 0x8000_0000 });
    assert_eq!(FilterList::default().mix(&to, 1.0).unwrap(), to);
    assert_eq!(to.mix(&FilterList::default(), 0.0).unwrap(), to);
    // other kinds at the same place: no blend
    assert!(from.mix(&FilterList::parse("sepia(1)").unwrap(), 0.5).is_none());
}

#[test]
fn radial_gradients_take_a_size_and_a_place() {
    use crate::effects::{Len, MaskImage, RadialSize};
    let pct = |p: f32| Len { px: 0.0, percent: p, expr: 0 };
    let radial = |css: &str| match MaskImage::parse(css).unwrap() {
        Some(MaskImage::Radial { circle, size, x, y, .. }) => (circle, size, x, y),
        other => panic!("{css}: {other:?}"),
    };
    // a length is a circle, two are an ellipse; the size and the shape come in any order
    assert_eq!(radial("radial-gradient(600px circle at 50% 0%, red, blue)"), (true, RadialSize::Length(Len::px(600.0), Len::px(600.0)), pct(50.0), pct(0.0)));
    assert_eq!(radial("radial-gradient(circle 7px at 60% 62%, red, blue)").1, RadialSize::Length(Len::px(7.0), Len::px(7.0)));
    assert_eq!(radial("radial-gradient(ellipse 30% 9% at 30% 60%, red, blue)"), (false, RadialSize::Length(pct(30.0), pct(9.0)), pct(30.0), pct(60.0)));
    assert_eq!(radial("radial-gradient(40px 20px, red, blue)"), (false, RadialSize::Length(Len::px(40.0), Len::px(20.0)), Len::HALF, Len::HALF));
    assert_eq!(radial("radial-gradient(closest-side, red, blue)").1, RadialSize::ClosestSide);
    assert_eq!(radial("radial-gradient(circle farthest-side at left, red, blue)"), (true, RadialSize::FarthestSide, pct(0.0), Len::HALF));
    // one word for the place, and keywords in either order
    assert_eq!(radial("radial-gradient(ellipse at top, red, blue)"), (false, RadialSize::FarthestCorner, Len::HALF, pct(0.0)));
    assert_eq!(radial("radial-gradient(at bottom right, red, blue)").2, pct(100.0));
    // the radii of each size, for a centre at (20, 10) in a box of 100 x 50
    let radii = |size: RadialSize, circle: bool| size.radii(circle, 20.0, 10.0, 100.0, 50.0);
    assert_eq!(radii(RadialSize::ClosestSide, false), (20.0, 10.0));
    assert_eq!(radii(RadialSize::ClosestSide, true), (10.0, 10.0));
    assert_eq!(radii(RadialSize::FarthestSide, false), (80.0, 40.0));
    assert_eq!(radii(RadialSize::FarthestSide, true), (80.0, 80.0));
    assert_eq!(radii(RadialSize::ClosestCorner, true).0, 20.0f32.hypot(10.0));
    assert_eq!(radii(RadialSize::FarthestCorner, true).0, 80.0f32.hypot(40.0));
    assert_eq!(radii(RadialSize::Length(pct(10.0), pct(10.0)), false), (10.0, 5.0));
}

#[test]
fn masks_and_clip_paths_parse() {
    use crate::effects::{ClipPath, ClipShape, Len, MaskImage, Stop};
    let pct = |p: f32| Len { px: 0.0, percent: p, expr: 0 };
    assert_eq!(MaskImage::parse("none").unwrap(), None);
    let Some(MaskImage::Linear { angle, stops, .. }) = MaskImage::parse("linear-gradient(to right, #000 20%, transparent)").unwrap() else { panic!() };
    assert_eq!((angle, stops.len()), (90.0, 2));
    assert_eq!(stops[0], Stop { color: 0xFF00_0000, at: Some(pct(20.0)) });
    assert!(matches!(MaskImage::parse("linear-gradient(45deg, red, blue 10px, white)").unwrap(), Some(MaskImage::Linear { angle, ref stops, .. }) if angle == 45.0 && stops.len() == 3));
    // no direction: top to bottom
    assert!(matches!(MaskImage::parse("linear-gradient(rgba(0, 0, 0, 1), rgba(0,0,0,0))").unwrap(), Some(MaskImage::Linear { angle, .. }) if angle == 180.0));
    assert_eq!(
        MaskImage::parse("radial-gradient(circle at 25% 10px, black, transparent)").unwrap(),
        Some(MaskImage::Radial { circle: true, size: crate::effects::RadialSize::FarthestCorner, x: pct(25.0), y: Len::px(10.0), stops: vec![Stop { color: 0xFF00_0000, at: None }, Stop { color: 0, at: None }], repeating: false, space: Default::default() })
    );
    assert!(matches!(MaskImage::parse("radial-gradient(black, transparent)").unwrap(), Some(MaskImage::Radial { circle: false, .. })));
    assert_eq!(MaskImage::parse("url(\"fade.png\")").unwrap(), Some(MaskImage::Url("fade.png".into())));
    assert!(matches!(MaskImage::parse("conic-gradient(from 90deg at 10% 20%, red 0 25%, blue 90deg)").unwrap(), Some(MaskImage::Conic { from, .. }) if from == 90.0));
    for bad in ["linear-gradient(red)", "linear-gradient(to nowhere, red, blue)", "conic-gradient(red)", "url()", "radial-gradient(circle 10% at 0 0, red, blue)", "radial-gradient(circle 1px 2px, red, blue)", "radial-gradient(at 1px 2px 3px, red, blue)"] {
        assert!(MaskImage::parse(bad).is_err(), "{bad}");
    }
    // stops without a place are spread evenly; a place never goes back
    let places = |css: &str, length: f32| {
        let Some(MaskImage::Linear { stops, .. }) = MaskImage::parse(css).unwrap() else { panic!() };
        MaskImage::resolved_stops(&stops, length).iter().map(|s| s.0).collect::<Vec<_>>()
    };
    assert_eq!(places("linear-gradient(red, green, blue, white, black)", 100.0), [0.0, 0.25, 0.5, 0.75, 1.0]);
    let p = places("linear-gradient(red 20%, green, blue 60px, white 40%)", 100.0);
    assert!(p.iter().zip([0.2, 0.4, 0.6, 0.6]).all(|(a, b)| (a - b).abs() < 1e-5), "{p:?}");
    // In another color space than sRGB, stops are added between: 20 in
    // all at most. A gradient with more stops than that keeps its own
    // (before, the count went below zero: the list grew without end).
    let mixed = |n: usize| {
        let colors: Vec<String> = (0..n).map(|i| format!("#{:02x}00ff", i * 255 / n.max(1))).collect();
        let Some(MaskImage::Linear { stops, space, .. }) = MaskImage::parse(&format!("linear-gradient(in oklab, {})", colors.join(", "))).unwrap() else { panic!() };
        MaskImage::stops_in(&stops, 100.0, space).len()
    };
    assert_eq!([mixed(2), mixed(3), mixed(7), mixed(19), mixed(20), mixed(21), mixed(64)], [20, 19, 19, 19, 20, 21, 64]);

    use crate::effects::{BasicShape, ClipBoxes, RefBox, ShapeLen, ShapeRadius};
    let pct = ShapeLen::percent;
    let sq = |l: ShapeLen| [[l; 2]; 4];
    let inset = |top, right, bottom, left, r| ClipPath::Shape(BasicShape::Inset { top, right, bottom, left, radii: sq(r) }, RefBox::Border);
    assert_eq!(ClipPath::parse("none").unwrap(), None);
    assert_eq!(ClipPath::parse("inset(10px 20% round 8px)").unwrap(), Some(inset(ShapeLen::px(10.0), pct(20.0), ShapeLen::px(10.0), pct(20.0), ShapeLen::px(8.0))));
    let circle_of = |radius, x, y| ClipPath::Shape(BasicShape::Circle { radius, x, y }, RefBox::Border);
    assert_eq!(ClipPath::parse("circle(40px at 10px 20px)").unwrap(), Some(circle_of(ShapeRadius::Len(ShapeLen::px(40.0)), ShapeLen::px(10.0), ShapeLen::px(20.0))));
    assert_eq!(ClipPath::parse("circle()").unwrap(), Some(circle_of(ShapeRadius::ClosestSide, ShapeLen::HALF, ShapeLen::HALF)));
    assert_eq!(ClipPath::parse("circle(farthest-side at right) padding-box").unwrap(), Some(ClipPath::Shape(BasicShape::Circle { radius: ShapeRadius::FarthestSide, x: pct(100.0), y: ShapeLen::HALF }, RefBox::Padding)));
    assert_eq!(
        ClipPath::parse("ellipse(50% 25% at left top)").unwrap(),
        Some(ClipPath::Shape(BasicShape::Ellipse { rx: ShapeRadius::Len(pct(50.0)), ry: ShapeRadius::Len(pct(25.0)), x: ShapeLen::ZERO, y: ShapeLen::ZERO }, RefBox::Border))
    );
    assert!(matches!(ClipPath::parse("polygon(0 0, 100% 0, 50% 100%)").unwrap(), Some(ClipPath::Shape(BasicShape::Polygon { even_odd: false, points }, _)) if points.len() == 3));
    assert!(matches!(ClipPath::parse("polygon(evenodd, 0 0, 100% 0, 50% 100%)").unwrap(), Some(ClipPath::Shape(BasicShape::Polygon { even_odd: true, .. }, _))));
    assert_eq!(ClipPath::parse("content-box").unwrap(), Some(ClipPath::Box(RefBox::Content)));
    assert_eq!(ClipPath::parse("url(#c)").unwrap(), Some(ClipPath::Url("#c".into())));
    // rect() and xywh() are insets
    assert_eq!(ClipPath::parse("rect(10px 90% 80px 5px)").unwrap(), Some(inset(ShapeLen::px(10.0), pct(10.0), ShapeLen { px: -80.0, percent: 100.0, expr: 0 }, ShapeLen::px(5.0), ShapeLen::ZERO)));
    assert_eq!(ClipPath::parse("xywh(10px 20px 50% 30px)").unwrap(), Some(inset(ShapeLen::px(20.0), ShapeLen { px: -10.0, percent: 50.0, expr: 0 }, ShapeLen { px: -50.0, percent: 100.0, expr: 0 }, ShapeLen::px(10.0), ShapeLen::ZERO)));
    for bad in ["star(5)", "polygon(0 0, 1 1)", "inset(1 2 3 4 5)", "circle(1px 2px)", "ellipse(1px)", "path(\"M 0 0 Q\")", "circle() margin-box padding-box", "url(#a) border-box", "shape(from 0 0)"] {
        assert!(ClipPath::parse(bad).is_err(), "{bad}");
    }
    // geometry and hit testing in a 200 x 100 box
    let shape = |css: &str| ClipPath::parse(css).unwrap().unwrap();
    assert_eq!(shape("inset(10px 20%)").geometry(200.0, 100.0), ClipShape::Round { rect: [40.0, 10.0, 160.0, 90.0], radius: 0.0 });
    assert_eq!(shape("circle()").geometry(200.0, 100.0), ClipShape::Round { rect: [50.0, 0.0, 150.0, 100.0], radius: 50.0 });
    assert_eq!(shape("circle(farthest-side)").geometry(200.0, 100.0), ClipShape::Round { rect: [0.0, -50.0, 200.0, 150.0], radius: 100.0 });
    let circle = shape("circle(50px at 50% 50%)");
    assert!(circle.contains(200.0, 100.0, 100.0, 50.0) && circle.contains(200.0, 100.0, 60.0, 20.0));
    assert!(!circle.contains(200.0, 100.0, 52.0, 2.0) && !circle.contains(200.0, 100.0, 10.0, 50.0));
    let ellipse = shape("ellipse(50% 50% at 50% 50%)");
    assert!(ellipse.contains(200.0, 100.0, 10.0, 50.0) && !ellipse.contains(200.0, 100.0, 10.0, 10.0));
    let triangle = shape("polygon(0 0, 100% 0, 0 100%)");
    assert!(triangle.contains(200.0, 100.0, 20.0, 20.0) && !triangle.contains(200.0, 100.0, 180.0, 90.0));
    // a path in px, with the even-odd rule: the hole is out
    let ring = shape("path(evenodd, \"M 0 0 H 100 V 100 H 0 Z M 25 25 H 75 V 75 H 25 Z\")");
    assert!(ring.contains(200.0, 100.0, 10.0, 10.0) && !ring.contains(200.0, 100.0, 50.0, 50.0) && !ring.contains(200.0, 100.0, 150.0, 50.0));
    // shape(): percentages of the box, `by` from the current point, an arc
    let s = shape("shape(from 0 0, line to 100% 0, vline by 50%, arc to 0 50% of 50% cw, close)");
    assert!(s.contains(200.0, 100.0, 100.0, 30.0) && !s.contains(200.0, 100.0, 5.0, 95.0) && s.contains(200.0, 100.0, 100.0, 95.0));
    // corners per side: a path; one round radius: a rounded clip
    assert!(matches!(shape("inset(0 round 10px 20px)").geometry(200.0, 100.0), ClipShape::Path(_)));
    // the reference box
    let boxes = ClipBoxes { border: [0.0, 0.0, 200.0, 100.0], padding: [10.0, 10.0, 190.0, 90.0], content: [20.0, 20.0, 180.0, 80.0], margin: [-5.0, -5.0, 205.0, 105.0], radii: [[20.0; 2]; 4] };
    assert_eq!(shape("inset(0) content-box").geometry_in(&boxes), Some(ClipShape::Round { rect: [20.0, 20.0, 180.0, 80.0], radius: 0.0 }));
    assert_eq!(shape("padding-box").geometry_in(&boxes), Some(ClipShape::Round { rect: [10.0, 10.0, 190.0, 90.0], radius: 10.0 }));
    assert_eq!(shape("margin-box").geometry_in(&boxes), Some(ClipShape::Round { rect: [-5.0, -5.0, 205.0, 105.0], radius: 25.0 }));
    assert_eq!(shape("url(#c)").geometry_in(&boxes), None);
    // blending: the same kind only
    let mixed = shape("inset(0px round 0px)").mix(&shape("inset(20px 40px round 10px)"), 0.5).unwrap();
    assert_eq!(mixed, inset(ShapeLen::px(10.0), ShapeLen::px(20.0), ShapeLen::px(10.0), ShapeLen::px(20.0), ShapeLen::px(5.0)));
    assert_eq!(shape("circle(10px at 0 0)").mix(&shape("circle(30px at 100% 0)"), 0.5), Some(circle_of(ShapeRadius::Len(ShapeLen::px(20.0)), pct(50.0), ShapeLen::ZERO)));
    assert!(shape("rect(0 100% 100% 0)").mix(&shape("xywh(10px 10px 50% 50%)"), 0.5).is_some(), "rect() and xywh() are insets");
    assert!(shape("path(\"M 0 0 L 10 0 L 0 10 Z\")").mix(&shape("path(\"M 0 0 L 20 0 L 0 20 Z\")"), 0.5) == Some(shape("path(\"M 0 0 L 15 0 L 0 15 Z\")")));
    assert!(shape("path(\"M 0 0 L 10 0 Z\")").mix(&shape("path(\"M 0 0 Q 5 5 10 0 Z\")"), 0.5).is_none());
    assert!(shape("circle() padding-box").mix(&shape("circle()"), 0.5).is_none(), "another box");
    assert!(shape("polygon(0 0, 10px 0, 0 10px)").mix(&shape("polygon(0 0, 20px 0, 0 20px)"), 0.5).is_some());
    assert!(shape("polygon(0 0, 10px 0, 0 10px)").mix(&shape("polygon(0 0, 1px 0, 1px 1px, 0 1px)"), 0.5).is_none());
    assert!(shape("circle()").mix(&shape("inset(1px)"), 0.5).is_none());
}

#[test]
fn effect_properties_reach_the_computed_style_and_mark_only_composite() {
    use crate::effects::{Blend, FilterFn};
    use crate::tree::dirty;
    let mut ctx = Context::new();
    let n = ctx.create("box").unwrap();
    ctx.set_root(n).unwrap();
    ctx.clear_dirty();
    let style = |ctx: &Context| style::compute(ctx, n, &style::TextStyle::ROOT);
    assert!(style(&ctx).paint.effects.is_none(), "no effect, no box");
    ctx.set(n, "filter", "blur(3px)").unwrap();
    ctx.set(n, "mix-blend-mode", "screen").unwrap();
    ctx.set(n, "opacity", 0.5f32).unwrap();
    // these change how the finished picture is shown, not the picture
    assert_eq!(ctx.node(n).unwrap().dirty, dirty::COMPOSITE);
    ctx.set(n, "will-change", "transform, opacity").unwrap();
    ctx.set(n, "clip-path", "circle(10px)").unwrap();
    assert_eq!(ctx.node(n).unwrap().dirty, dirty::COMPOSITE | dirty::PAINT);
    let e = style(&ctx).paint.effects.expect("effects");
    assert_eq!((e.filter.0.clone(), e.blend, e.will_change, e.clip_path.is_some(), e.masks.is_empty()), (vec![FilterFn::Blur(3.0)], Blend::Screen, true, true, true));
    // back to nothing
    for p in ["filter", "will-change", "clip-path"] {
        ctx.set(n, p, "").unwrap();
    }
    ctx.set(n, "mix-blend-mode", "normal").unwrap();
    assert!(style(&ctx).paint.effects.is_none());
    // a wrong value warns and is not set
    ctx.set(n, "backdrop-filter", "frost(2)").unwrap();
    let mut warnings = Vec::new();
    let cs = style::compute_layered(&ctx, n, &style::TextStyle::ROOT, &[], &crate::LenEnv::default(), &mut warnings);
    assert!(cs.paint.effects.is_none() && warnings[0].starts_with("backdrop-filter: 'frost'"), "{warnings:?}");
}

#[test]
fn transforms_blend_a_matching_start_and_the_rest_as_matrices() {
    use crate::style::{TransformFn, TransformList};
    let parse = |s: &str| TransformList::parse(s).unwrap();
    // the translate pairs match: a straight move; rotate and scale do not: one matrix
    let m = parse("translate(10px, 0) rotate(0deg)").mix(&parse("translate(50px, 0) scale(3)"), 0.5).unwrap();
    assert_eq!(m.0[0], TransformFn::Translate { x: 30.0, y: 0.0, x_percent: 0.0, y_percent: 0.0 });
    let TransformFn::Matrix(rest) = m.0[1] else { panic!("{:?}", m.0[1]) };
    assert!((rest[0] - 2.0).abs() < 1e-4 && (rest[3] - 2.0).abs() < 1e-4 && rest[1].abs() < 1e-4 && rest[4].abs() < 1e-4, "{rest:?}");
    assert_eq!(m.0[2], TransformFn::None);
    // a percentage in the start that matches is fine; in the rest it is not known
    let m = parse("translate(50%, 0) rotate(10deg)").mix(&parse("translate(100%, 0) scale(2)"), 0.5).unwrap();
    assert_eq!(m.0[0], TransformFn::Translate { x: 0.0, y: 0.0, x_percent: 75.0, y_percent: 0.0 });
    assert_eq!(parse("rotate(10deg) translate(50%, 0)").mix(&parse("scale(2) translate(10px, 0)"), 0.5), None);
    // three functions, the last pair differs: two blend as they are
    let m = parse("translate(0, 0) rotate(0deg) scale(1)").mix(&parse("translate(0, 20px) rotate(90deg) skewX(0deg)"), 0.5).unwrap();
    assert_eq!((m.0[0], m.0[1]), (TransformFn::Translate { x: 0.0, y: 10.0, x_percent: 0.0, y_percent: 0.0 }, TransformFn::Rotate(45.0)));
    assert!(matches!(m.0[2], TransformFn::Matrix(_)));
    // a rest that has no parts (scale 0) switches half way; the start still blends
    let flat = parse("translate(0, 0) scale(0)");
    let to = parse("translate(40px, 0) rotate(90deg)");
    assert_eq!(flat.mix(&to, 0.25).unwrap().0[..2], [TransformFn::Translate { x: 10.0, y: 0.0, x_percent: 0.0, y_percent: 0.0 }, flat.0[1]]);
    assert_eq!(flat.mix(&to, 0.75).unwrap().0[1], to.0[1]);
}

#[test]
fn math_functions_work_where_numbers_and_angles_go() {
    use style::{Single, TransformFn as F, TransformList};
    let close = |a: f32, b: f32| (a - b).abs() < 1e-3;
    let list = TransformList::parse("rotate(calc(45deg * 2)) scale(calc(1 / 2), pow(2, 1)) translate(round(10.4px, 1px), calc(50% - 1px))").unwrap();
    assert_eq!(list.0[0], F::Rotate(90.0));
    assert_eq!(list.0[1], F::Scale(0.5, 2.0));
    assert_eq!(list.0[2], F::Translate { x: 10.0, y: -1.0, x_percent: 0.0, y_percent: 50.0 });
    // commas inside a function do not split the arguments
    let F::Rotate(a) = TransformList::parse("rotate(atan2(1, 1))").unwrap().0[0] else { panic!("not a rotation") };
    assert!(close(a, 45.0));
    let F::Rotate(a) = Single::Rotate.parse("asin(1)").unwrap() else { panic!("not a rotation") };
    assert!(close(a, 90.0));
    assert_eq!(Single::Rotate.parse("z calc(0.25turn)").unwrap(), F::Rotate(90.0));
    assert_eq!(Single::Scale.parse("calc(3 / 2) sqrt(4)").unwrap(), F::Scale(1.5, 2.0));
    assert!(TransformList::parse("rotate(calc(10px))").is_err());
    // a number property: opacity
    let mut ctx = Context::new();
    let a = ctx.create("box").unwrap();
    ctx.set(a, "opacity", "calc(sin(30deg))").unwrap();
    assert!(close(style::compute(&ctx, a, &style::TextStyle::ROOT).paint.opacity, 0.5));
    // `lh`: the node's line height, after its own font size and line height
    ctx.set(a, "font-size", "20px").unwrap();
    ctx.set(a, "line-height", "1.5").unwrap();
    ctx.set(a, "width", "2lh").unwrap();
    ctx.set(a, "height", "2cap").unwrap();
    let cs = style::compute(&ctx, a, &style::TextStyle::ROOT);
    assert_eq!(cs.layout.size.width, rf_layout::Dimension::Px(60.0));
    assert_eq!(cs.layout.size.height, rf_layout::Dimension::Px(28.0));
    // `line-height: 2lh` is twice the parent's line height
    ctx.set(a, "line-height", "2lh").unwrap();
    let cs = style::compute(&ctx, a, &style::TextStyle::ROOT);
    let parent = style::TextStyle::ROOT.font_size * style::TextStyle::ROOT.line_height;
    assert!(close(cs.text.line_height * cs.text.font_size, 2.0 * parent));
}

/// Line widths are whole device pixels, at least one (Chromium's numbers).
#[test]
fn line_widths_snap_to_device_pixels() {
    use style::snap_line_width as snap;
    let cases = [(0.5, 1.0, 1.0), (1.5, 1.0, 1.0), (2.99, 1.0, 2.0), (0.0, 1.0, 0.0), (0.5, 2.0, 0.5), (1.5, 2.0, 1.5), (0.2, 2.0, 0.5), (1.3, 2.0, 1.0), (3.0, 1.0, 3.0)];
    for (width, scale, want) in cases {
        assert_eq!(snap(width, scale), want, "{width} at {scale}");
    }
    // at 1.5, 1px is one device pixel; a snapped width stays what it is
    let w = snap(1.0, 1.5);
    assert!((w - 1.0 / 1.5).abs() < 1e-6);
    assert_eq!(snap(w, 1.5), w);
    assert_eq!(snap(snap(2.0, 1.25), 1.25), snap(2.0, 1.25));
    assert_eq!(snap(-1.0, 1.0), 0.0);
}

#[test]
fn clip_path_points_and_radii_take_math() {
    use crate::effects::{BasicShape, ClipPath, ClipShape, ShapeLen};
    let shape = |css: &str| ClipPath::parse(css).unwrap_or_else(|e| panic!("{css}: {e}")).unwrap();
    // calc() in a point: the spaces inside it do not split the point
    let slant = shape("polygon(0 0, calc(100% - 14px) 0, 100% 100%, 0 100%)");
    assert_eq!(slant.geometry(120.0, 24.0), ClipShape::Polygon(vec![(0.0, 0.0), (106.0, 0.0), (120.0, 24.0), (0.0, 24.0)]));
    // the same shape for another width: the point follows the box
    assert_eq!(slant.geometry(200.0, 24.0), ClipShape::Polygon(vec![(0.0, 0.0), (186.0, 0.0), (200.0, 24.0), (0.0, 24.0)]));
    // min(), max(), clamp() with a percentage, and nested math
    let m = shape("polygon(0 0, min(100%, 106px) 0, clamp(10px, 50%, 80px) calc(100% / 2 + 2px), max(0px, calc(10px - 20%)) 100%)");
    assert_eq!(m.geometry(120.0, 24.0), ClipShape::Polygon(vec![(0.0, 0.0), (106.0, 0.0), (60.0, 14.0), (0.0, 24.0)]));
    assert_eq!(m.geometry(300.0, 24.0), ClipShape::Polygon(vec![(0.0, 0.0), (106.0, 0.0), (80.0, 14.0), (0.0, 24.0)]));
    // inset() offsets and round radii
    let i = shape("inset(calc(10% + 2px) min(10px, 50%) 0 calc(100% / 4) round calc(2px * 3) max(1px, 2px))");
    let ClipPath::Shape(BasicShape::Inset { top, left, radii, .. }, _) = &i else { panic!() };
    assert_eq!((top.resolve(100.0), left.resolve(100.0), radii[0][0].resolve(100.0)), (12.0, 25.0, 6.0));
    // rect() and xywh() with math: the far edges are 100% minus the value
    let r = shape("xywh(calc(10px + 5%) 0 min(50%, 60px) calc(50% + 4px))");
    assert_eq!(r.geometry(200.0, 100.0), ClipShape::Round { rect: [20.0, 0.0, 80.0, 54.0], radius: 0.0 });
    let r = shape("rect(0 min(100%, 150px) 100% calc(10% + 5px))");
    assert_eq!(r.geometry(200.0, 100.0), ClipShape::Round { rect: [25.0, 0.0, 150.0, 100.0], radius: 0.0 });
    // circle() and ellipse(): radii and the position
    let ClipShape::Round { rect, radius } = shape("circle(calc(10px + 10%) at calc(50% + 10px) min(20px, 50%))").geometry(200.0, 100.0) else { panic!() };
    let want = 10.0 + 0.1 * (200.0f32 * 200.0 + 100.0 * 100.0).sqrt() / std::f32::consts::SQRT_2;
    assert!((radius - want).abs() < 0.01 && (rect[0] - (110.0 - want)).abs() < 0.01 && (rect[1] - (20.0 - want)).abs() < 0.01);
    assert_eq!(shape("ellipse(calc(50% - 10px) max(10px, 20%) at 50% 50%)").geometry(200.0, 100.0), ClipShape::Ellipse { cx: 100.0, cy: 50.0, rx: 90.0, ry: 20.0 });
    let c = shape("circle(closest-side at calc(100% - 20px) 50%)");
    assert_eq!(c.geometry(200.0, 100.0), ClipShape::Round { rect: [160.0, 30.0, 200.0, 70.0], radius: 20.0 });
    // shape(): points with math
    let s = shape("shape(from calc(0% + 5px) 0, line to calc(100% - 5px) 0, line to calc(100% - 5px) min(100%, 10px), close)");
    assert!(matches!(s.geometry(100.0, 50.0), ClipShape::Path(_)));
    // blending: linear math blends, the same expression stays, another one does not blend
    let a = shape("polygon(0 0, calc(100% - 10px) 0, 0 100%)");
    let b = shape("polygon(0 0, calc(100% - 30px) 0, 0 100%)");
    assert_eq!(a.mix(&b, 0.5).unwrap().geometry(100.0, 10.0), ClipShape::Polygon(vec![(0.0, 0.0), (80.0, 0.0), (0.0, 10.0)]));
    let e = shape("polygon(0 0, min(100%, 50px) 0, 0 100%)");
    assert!(e.mix(&e, 0.3).is_some() && e.mix(&a, 0.3).is_none());
    assert_eq!(ShapeLen::parse("min(10px, 5%)").unwrap().mix(ShapeLen::px(4.0), 0.5), None);
    // a value that is not a length is still refused
    for bad in ["polygon(0 0, calc(100% - ) 0, 100% 100%)", "polygon(0 0, calc(1px * 2px) 0, 100% 100%)", "circle(calc(5deg))", "inset(min())"] {
        assert!(ClipPath::parse(bad).is_err(), "{bad}");
    }
}
