//! The modeler needs no files next to it: everything comes from the bundle
//! that build.rs embeds, and it looks the same as when read from disk.

#[allow(dead_code)]
#[path = "../../../crates/renderfi/tests/common/modeler.rs"]
mod modeler;

include!(concat!(env!("OUT_DIR"), "/assets.rs"));

use renderfi::{BundleAssets, DirAssets, Ui};

fn render(ui: &mut Ui) -> Vec<u32> {
    let s = ui.render(800, 500, 1.0);
    s.rows().flat_map(|r| r.iter().copied()).collect()
}

#[test]
fn runs_from_the_bundle_in_an_empty_folder() {
    let empty = std::env::temp_dir().join(format!("renderfi-modeler-bundle-{}", std::process::id()));
    std::fs::create_dir_all(&empty).unwrap();
    std::env::set_current_dir(&empty).unwrap();

    let mut ui = Ui::with_threads(1);
    ui.set_assets(BundleAssets::new(ASSETS));
    modeler::load_sized(&mut ui, "light", "de", 800.0, 500.0);
    let from_bundle = render(&mut ui);
    assert_eq!(ui.take_warnings(), Vec::<String>::new());
    assert!(ui.asset_list("icons").len() >= 10);

    let mut disk = Ui::with_threads(1);
    disk.set_assets(DirAssets::new(modeler::dir()));
    modeler::load_sized(&mut disk, "light", "de", 800.0, 500.0);
    assert!(from_bundle == render(&mut disk), "the bundle and the folder give the same picture");
    std::fs::remove_dir_all(&empty).ok();
}
