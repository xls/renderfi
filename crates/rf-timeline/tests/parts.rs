//! The timeline's parts for tools: it is a part host, so it gives them in
//! its frame when a tool asks, and makes a tool's changes as the user's
//! (with an edit for undo).

mod common;

use common::{DARK, Harness};
use renderfi::{Region, RegionSet, Rect, Value};
use rf_timeline::{Event, demo};

fn inside(outer: Rect, inner: Rect) -> bool {
    inner.x >= outer.x - 0.5 && inner.y >= outer.y - 0.5 && inner.x + inner.width <= outer.x + outer.width + 0.5 && inner.y + inner.height <= outer.y + outer.height + 0.5
}

/// Ask for the parts, run the frame that gives them, and read them.
fn parts(h: &mut Harness) -> std::sync::Arc<Vec<Region>> {
    let root = h.view.node();
    let _ = h.ui.regions(root);
    h.frame();
    h.ui.cached_regions(root).expect("the timeline gave its parts")
}

#[test]
fn no_parts_are_made_while_no_tool_asks() {
    let mut h = Harness::new(demo::timeline(), DARK, 1200.0, 600.0);
    let before = h.ui.regions_version();
    for _ in 0..20 {
        h.frame();
    }
    assert_eq!(h.ui.regions_version(), before);
    assert!(h.ui.cached_regions(h.view.node()).is_none());
}

#[test]
fn the_timeline_describes_what_is_in_view() {
    let mut h = Harness::new(demo::timeline(), DARK, 1200.0, 600.0);
    let root = h.view.node();
    let area = h.ui.screen_rect(root).unwrap();
    let parts = parts(&mut h);
    for kind in ["ruler", "playhead", "work-area"] {
        let p = parts.iter().find(|p| p.kind == kind).unwrap_or_else(|| panic!("no {kind}"));
        assert!(p.rect.width > 0.0 && p.rect.height > 0.0 && inside(area, p.rect), "{kind}: {:?}", p.rect);
    }
    let layers: Vec<&Region> = parts.iter().filter(|p| p.kind == "layer").collect();
    assert_eq!(layers.len(), h.model.tracks.len());
    let mut keys = 0;
    for layer in &layers {
        assert!(!layer.label.is_empty());
        for lane in layer.children.iter().filter(|c| c.kind == "lane") {
            for key in lane.children.iter().filter(|c| c.kind == "key") {
                keys += 1;
                assert!(key.rect.width > 0.0 && inside(area, key.rect), "{:?}", key.rect);
                // a key sits in its lane's row
                assert!(key.rect.y >= lane.rect.y - 1.0 && key.rect.y + key.rect.height <= lane.rect.y + lane.rect.height + 1.0);
                assert!(key.prop("time").is_some_and(|t| t.editable) && key.prop("ease-out").is_some_and(|e| e.choices.len() == 5));
            }
        }
    }
    assert!(keys > 0, "the demo has open layers with keys in view");
    // a point in the middle of a key finds it
    let mut first = None;
    Region::walk(&parts, "", &mut |path, p| {
        if p.kind == "key" && first.is_none() {
            first = Some((path.to_string(), p.rect));
        }
    });
    let (path, r) = first.unwrap();
    assert_eq!(h.ui.region_at(root, r.x + r.width / 2.0, r.y + r.height / 2.0).as_deref(), Some(path.as_str()));
}

#[test]
fn a_tool_moves_a_key_with_one_undo_step() {
    let mut h = Harness::new(demo::timeline(), DARK, 1200.0, 600.0);
    let root = h.view.node();
    let parts = parts(&mut h);
    let mut found = None;
    Region::walk(&parts, "", &mut |path, p| {
        if p.kind == "key" && found.is_none() {
            found = Some((path.to_string(), p.prop("layer").unwrap().value.clone(), p.prop("time").unwrap().value.clone()));
        }
    });
    let (path, Value::Int(layer), Value::Float(time)) = found.unwrap() else { panic!() };
    // the part selector of tools finds it
    let sel = format!("#timeline >> key[layer={layer}][time={time}]");
    assert!(h.ui.select_regions(&sel).unwrap().iter().any(|(_, p)| *p == path), "{sel}");
    let (ti, pi) = (layer as usize, path.split('/').nth(1).and_then(|l| l.strip_prefix("lane:")).unwrap().parse::<usize>().unwrap());
    let before = h.model.tracks[ti].properties[pi].keys().to_vec();
    let to = time + 3.0;
    assert_eq!(h.ui.set_region_property(root, &path, "time", Value::Float(to)), Ok(RegionSet::Queued));
    h.events.clear();
    h.frame();
    assert!(h.model.tracks[ti].properties[pi].keys().iter().any(|k| k.time == to), "the key moved");
    let edits: Vec<rf_timeline::Edit> = h.events.iter().filter_map(|e| if let Event::Edit(e) = e { Some(e.clone()) } else { None }).collect();
    assert_eq!(edits.len(), 1, "{:?}", h.events);
    assert_eq!(edits[0].key, "timeline.undo.move-keyframes");
    // the app's undo puts it back
    edits[0].revert(&mut h.model);
    assert_eq!(h.model.tracks[ti].properties[pi].keys(), &before[..]);
    // an ease and a switch work the same way
    let key_id = path.rsplit(':').next().unwrap().to_string();
    let path = format!("layer:{ti}/lane:{pi}/key:{key_id}");
    h.view.sync(&mut h.ui, &h.widgets, &h.model).unwrap();
    assert_eq!(h.ui.set_region_property(root, &path, "ease-out", Value::from("hold")), Ok(RegionSet::Queued));
    assert_eq!(h.ui.set_region_property(root, &format!("layer:{ti}"), "locked", Value::from("true")), Ok(RegionSet::Queued));
    h.frame();
    assert!(h.model.tracks[ti].locked);
    assert!(h.model.tracks[ti].properties[pi].keys().iter().any(|k| k.interp_out == rf_timeline::Interp::Hold));
    // what is not editable is refused at once
    assert!(h.ui.set_region_property(root, "ruler:0", "fps", Value::Float(30.0)).is_err());
}

/// The index of the first track that is a layer (not a clip).
fn first_layer(h: &Harness) -> usize {
    h.model.tracks.iter().position(|t| matches!(t.kind, rf_timeline::TrackKind::Layer(_))).expect("the demo has a layer")
}

#[test]
fn a_pick_in_a_layer_row_gets_each_control() {
    let mut h = Harness::new(demo::timeline(), DARK, 1600.0, 600.0);
    let root = h.view.node();
    let parts = parts(&mut h);
    let ti = first_layer(&h);
    let layer = parts.iter().find(|p| p.kind == "layer" && p.id == ti.to_string()).unwrap();
    let controls = [
        ("switch", "visible"),
        ("switch", "audible"),
        ("switch", "solo"),
        ("switch", "locked"),
        ("switch", "shy"),
        ("label", "0"),
        ("number", "0"),
        ("twirl", "0"),
        ("icon", "0"),
        ("name", "0"),
        ("mode", "0"),
        ("preserve-transparency", "0"),
        ("track-matte", "0"),
        ("pick-whip", "0"),
        ("parent", "0"),
    ];
    let tree = h.ui.context().tree();
    for (kind, id) in controls {
        let part = layer.children.iter().find(|p| p.kind == kind && p.id == id).unwrap_or_else(|| panic!("no {kind}:{id} in the layer"));
        // each control is a part that holds its real node, inside the row
        assert_eq!(part.nodes.len(), 1, "{kind}:{id}");
        let node = part.nodes[0];
        let r = h.ui.screen_rect(node).unwrap();
        assert!(r.width > 0.0 && r.height > 0.0 && inside(layer.rect, r), "{kind}:{id} {r:?} in {:?}", layer.rect);
        // a pick in its middle gets the node (or one inside it), not the layer
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        match h.ui.pick_at(x, y) {
            Some(renderfi::Picked::Node(n)) => assert!(tree.is_ancestor(node, n), "{kind}:{id}: picked {n:?}, not in {node:?}"),
            other => panic!("{kind}:{id}: picked {other:?}"),
        }
        assert_eq!(h.ui.region_holding(node), Some((root, format!("layer:{ti}/{kind}:{id}"))));
    }
    // the row's own box, between the controls, is still the layer
    let y = layer.rect.y + layer.rect.height / 2.0;
    let on_layer = (0..layer.rect.width as usize).any(|dx| h.ui.pick_at(layer.rect.x + dx as f32 + 0.5, y) == Some(renderfi::Picked::Region(root, format!("layer:{ti}"))));
    let on_edge = h.ui.pick_at(layer.rect.x + layer.rect.width - 1.0, layer.rect.y + 1.0) == Some(renderfi::Picked::Region(root, format!("layer:{ti}")));
    assert!(on_layer || on_edge, "no point of the row picks the layer");
    // a key is still the key part
    let mut key = None;
    Region::walk(&parts, "", &mut |path, p| {
        if p.kind == "key" && key.is_none() {
            key = Some((path.to_string(), p.rect));
        }
    });
    let (path, r) = key.unwrap();
    assert_eq!(h.ui.pick_at(r.x + r.width / 2.0, r.y + r.height / 2.0), Some(renderfi::Picked::Region(root, path)));
}

#[test]
fn a_switch_part_changes_its_switch() {
    let mut h = Harness::new(demo::timeline(), DARK, 1600.0, 600.0);
    let root = h.view.node();
    let _ = parts(&mut h);
    let ti = first_layer(&h);
    let solo = h.model.tracks[ti].solo;
    let path = format!("layer:{ti}/switch:solo");
    assert_eq!(h.ui.set_region_property(root, &path, "on", Value::Bool(!solo)), Ok(RegionSet::Queued));
    h.frame();
    assert_eq!(h.model.tracks[ti].solo, !solo);
    assert!(h.events.iter().any(|e| matches!(e, Event::TrackChanged(t) if *t == ti)), "{:?}", h.events);
}
