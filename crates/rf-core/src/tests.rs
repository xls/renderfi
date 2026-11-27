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
    let cs = style::compute_layered(&ctx, a, &style::TextStyle::ROOT, &[], &mut warnings);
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
fn masks_and_clip_paths_parse() {
    use crate::effects::{ClipPath, ClipShape, Len, MaskImage, Stop};
    let pct = |p: f32| Len { px: 0.0, percent: p };
    assert_eq!(MaskImage::parse("none").unwrap(), None);
    let Some(MaskImage::Linear { angle, stops }) = MaskImage::parse("linear-gradient(to right, #000 20%, transparent)").unwrap() else { panic!() };
    assert_eq!((angle, stops.len()), (90.0, 2));
    assert_eq!(stops[0], Stop { color: 0xFF00_0000, at: Some(pct(20.0)) });
    assert!(matches!(MaskImage::parse("linear-gradient(45deg, red, blue 10px, white)").unwrap(), Some(MaskImage::Linear { angle, ref stops }) if angle == 45.0 && stops.len() == 3));
    // no direction: top to bottom
    assert!(matches!(MaskImage::parse("linear-gradient(rgba(0, 0, 0, 1), rgba(0,0,0,0))").unwrap(), Some(MaskImage::Linear { angle, .. }) if angle == 180.0));
    assert_eq!(
        MaskImage::parse("radial-gradient(circle at 25% 10px, black, transparent)").unwrap(),
        Some(MaskImage::Radial { circle: true, x: pct(25.0), y: Len::px(10.0), stops: vec![Stop { color: 0xFF00_0000, at: None }, Stop { color: 0, at: None }] })
    );
    assert!(matches!(MaskImage::parse("radial-gradient(black, transparent)").unwrap(), Some(MaskImage::Radial { circle: false, .. })));
    assert_eq!(MaskImage::parse("url(\"fade.png\")").unwrap(), Some(MaskImage::Url("fade.png".into())));
    for bad in ["linear-gradient(red)", "linear-gradient(to nowhere, red, blue)", "conic-gradient(red, blue)", "url()", "radial-gradient(circle at 1px, red, blue)"] {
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

    assert_eq!(ClipPath::parse("none").unwrap(), None);
    assert_eq!(
        ClipPath::parse("inset(10px 20% round 8px)").unwrap(),
        Some(ClipPath::Inset { top: Len::px(10.0), right: pct(20.0), bottom: Len::px(10.0), left: pct(20.0), radius: 8.0 })
    );
    assert_eq!(ClipPath::parse("circle(40px at 10px 20px)").unwrap(), Some(ClipPath::Circle { radius: Some(Len::px(40.0)), x: Len::px(10.0), y: Len::px(20.0) }));
    assert_eq!(ClipPath::parse("circle()").unwrap(), Some(ClipPath::Circle { radius: None, x: Len::HALF, y: Len::HALF }));
    assert_eq!(ClipPath::parse("ellipse(50% 25% at left top)").unwrap(), Some(ClipPath::Ellipse { radii: Some((pct(50.0), pct(25.0))), x: Len::ZERO, y: Len::ZERO }));
    assert!(matches!(ClipPath::parse("polygon(0 0, 100% 0, 50% 100%)").unwrap(), Some(ClipPath::Polygon(p)) if p.len() == 3));
    for bad in ["star(5)", "polygon(0 0, 1 1)", "inset(1 2 3 4 5)", "circle(1px 2px)", "ellipse(1px)"] {
        assert!(ClipPath::parse(bad).is_err(), "{bad}");
    }
    // geometry and hit testing in a 200 x 100 box
    let shape = |css: &str| ClipPath::parse(css).unwrap().unwrap();
    assert_eq!(shape("inset(10px 20%)").geometry(200.0, 100.0), ClipShape::Round { rect: [40.0, 10.0, 160.0, 90.0], radius: 0.0 });
    assert_eq!(shape("circle()").geometry(200.0, 100.0), ClipShape::Round { rect: [50.0, 0.0, 150.0, 100.0], radius: 50.0 });
    let circle = shape("circle(50px at 50% 50%)");
    assert!(circle.contains(200.0, 100.0, 100.0, 50.0) && circle.contains(200.0, 100.0, 60.0, 20.0));
    assert!(!circle.contains(200.0, 100.0, 52.0, 2.0) && !circle.contains(200.0, 100.0, 10.0, 50.0));
    let ellipse = shape("ellipse(50% 50% at 50% 50%)");
    assert!(ellipse.contains(200.0, 100.0, 10.0, 50.0) && !ellipse.contains(200.0, 100.0, 10.0, 10.0));
    let triangle = shape("polygon(0 0, 100% 0, 0 100%)");
    assert!(triangle.contains(200.0, 100.0, 20.0, 20.0) && !triangle.contains(200.0, 100.0, 180.0, 90.0));
    // blending: the same kind only
    let mixed = shape("inset(0px round 0px)").mix(&shape("inset(20px 40px round 10px)"), 0.5).unwrap();
    assert_eq!(mixed, ClipPath::Inset { top: Len::px(10.0), right: Len::px(20.0), bottom: Len::px(10.0), left: Len::px(20.0), radius: 5.0 });
    assert_eq!(shape("circle(10px at 0 0)").mix(&shape("circle(30px at 100% 0)"), 0.5), Some(ClipPath::Circle { radius: Some(Len::px(20.0)), x: pct(50.0), y: Len::ZERO }));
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
    assert_eq!((e.filter.0.clone(), e.blend, e.will_change, e.clip_path.is_some(), e.mask.is_none()), (vec![FilterFn::Blur(3.0)], Blend::Screen, true, true, true));
    // back to nothing
    for p in ["filter", "will-change", "clip-path"] {
        ctx.set(n, p, "").unwrap();
    }
    ctx.set(n, "mix-blend-mode", "normal").unwrap();
    assert!(style(&ctx).paint.effects.is_none());
    // a wrong value warns and is not set
    ctx.set(n, "backdrop-filter", "frost(2)").unwrap();
    let mut warnings = Vec::new();
    let cs = style::compute_layered(&ctx, n, &style::TextStyle::ROOT, &[], &mut warnings);
    assert!(cs.paint.effects.is_none() && warnings[0].starts_with("backdrop-filter: 'frost'"), "{warnings:?}");
}
