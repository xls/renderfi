//! The SVG suite (`svg_cases.rs`) on a GPU backend against fatmap: every
//! file must give the same picture. SVG groups are effect layers, so this
//! also checks masks, clips, filters and blend modes as SVG makes them.
//! Skipped (with a note) on machines without a GPU for the backend.

mod common;
mod svg_cases;

use common::{Limits, compare, renderer};
use rf_render::svg::{DrawEnv, Picture, TextFonts};
use rf_render::{DisplayList, Rect};
use rf_text::{Font, FontCollection};

#[test]
fn svg_suite_matches_fatmap() {
    let Some(mut gpu) = renderer() else { return };
    let mut fonts = FontCollection::new();
    let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/NotoSans-Regular.ttf")).unwrap();
    let font = fonts.add(Font::from_bytes(data).unwrap());
    let var = |name: &str| (name == "--accent").then(|| "#e0a000".to_string());
    for (name, src) in svg_cases::cases() {
        let picture = Picture::parse(&src).unwrap();
        picture.prepare_text(&TextFonts { fonts: &fonts, sans: font, mono: font });
        let env = DrawEnv { current_color: 0xff20_60c0, opacity: 1.0, var: &var };
        let mut dl = DisplayList::new();
        // a background, so layers blend over something
        dl.rect(Rect::new(0.0, 0.0, 96.0, 96.0), 0.0, rf_render::Fill::Solid(0xffff_ffff));
        picture.draw(&mut dl, Rect::new(0.0, 0.0, 96.0, 96.0), &env);
        // paths are rasterized on the CPU on both sides; blurs and image
        // filtering differ a little at the edges
        let limits = Limits { exact: 4, edge_fraction: 0.06, worst: 96 };
        compare(&mut gpu, &format!("svg-{name}"), &dl, &fonts, 96, 96, 1.0, limits);
    }
}
