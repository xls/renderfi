//! Pictures of the demos of the newer CSS, drawn by Vulkan through the real
//! window loop (`rf_app::turn` on the headless platform), for people to look
//! at: out/css-demos/<skin>-<demo>.png. Never compared, never committed.
//! Run it by hand:
//! `cargo test --release -p showcase --test css_pictures -- --ignored`.
//! Add `-- --ignored pictures_of_the_newer_css_demos layout/subgrid` to
//! draw only the demos whose id holds that text.
use rf_app::{App as _, Flow};
use rf_platform as pf;
use rf_widgets::skin::Scheme;
use std::time::Duration;

const DISPLAY: Duration = Duration::from_micros(16667);
const NONE: pf::Modifiers = pf::Modifiers { shift: false, ctrl: false, alt: false, logo: false };

/// The demos and what to do in each before the picture: `hover:SEL`,
/// `click:SEL`, `wheel:SEL:DY`, `type:SEL:TEXT`, `wait:TURNS`, `shot:NAME`
/// (one more picture at that moment).
const CASES: &[(&str, &[&str])] = &[
    ("layout/subgrid", &["shot:on", "click:.try", "wait:10"]),
    ("layout/anchor", &["hover:.tip-btn", "wait:20", "shot:hover", "click:.sort-btn", "wait:20", "shot:menu", "click:.mover", "wait:6", "shot:move1", "wait:8", "shot:move2", "wait:30", "shot:moved", "click:.mover", "wait:8", "shot:back1", "wait:40"]),
    ("layout/writing-modes", &[]),
    ("layout/contents", &["hover:.pair input", "wait:10", "shot:on", "click:.try", "wait:30"]),
    ("layout/masonry", &["shot:avoid", "click:.try", "wait:10"]),
    ("layout/field-sizing", &["click:.month", "type:.month:June"]),
    ("effects/border-image", &[]),
    ("effects/shapes", &["shot:rest", "hover:.shape.blob", "wait:40"]),
    ("effects/mask-layers", &[]),
    ("effects/blend-gallery", &[]),
    ("effects/svg-filters", &["shot:start", "wait:60"]),
    ("pictures/image-set", &[]),
    ("pictures/css-icons", &["hover:.icon-btn.try", "wait:20"]),
    ("scrolling/reading", &["wheel:.page:300", "wait:40", "shot:mid", "wheel:.page:600", "wait:40"]),
    ("scrolling/webkit-bars", &["hover:.box.try", "wait:20"]),
    ("text/markers", &[]),
    ("text/quotes", &[]),
    ("text/drop-cap", &["shot:wide", "click:.try", "wait:40"]),
    ("text/wrap", &["shot:wide", "click:.try", "wait:40"]),
    ("text/features", &["shot:off", "click:.f1", "click:.f2", "click:.f3", "click:.f4", "click:.f5", "wait:10"]),
    ("text/skip-ink", &[]),
    ("modern/scope", &[]),
    ("modern/attr", &["click:.replay", "wait:6", "shot:in1", "wait:12", "shot:in2", "wait:20", "shot:in3", "wait:80"]),
    ("modern/contrast", &[]),
];

struct T {
    platform: pf::Platform,
    app: showcase::app::App,
}

impl T {
    fn open() -> T {
        let mut platform = pf::Platform::headless();
        platform.set_virtual_clock(DISPLAY);
        let mut app = showcase::app::App::new();
        app.init(&mut platform).expect("a headless window");
        let mut t = T { platform, app };
        t.turns(10);
        t
    }

    fn turns(&mut self, n: usize) {
        for _ in 0..n {
            self.platform.advance_clock(DISPLAY);
            assert_eq!(rf_app::turn(&mut self.app, &mut self.platform, Some(Duration::ZERO)), Flow::Continue);
        }
    }

    fn ui(&mut self) -> &mut renderfi::Ui {
        &mut self.app.window().ui.ui
    }

    fn middle(&mut self, selector: &str) -> Option<(f32, f32)> {
        let node = *self.ui().select(&format!("#stage {selector}")).ok()?.first()?;
        let r = self.ui().screen_rect(node)?;
        Some((r.x + r.width / 2.0, r.y + r.height / 2.0))
    }

    fn step(&mut self, step: &str) {
        let window = self.app.window().id();
        let (verb, rest) = step.split_once(':').unwrap_or((step, ""));
        match verb {
            "wait" => self.turns(rest.parse().unwrap_or(10)),
            "hover" | "click" | "wheel" | "type" => {
                let (sel, arg) = rest.split_once(':').unwrap_or((rest, ""));
                let Some((x, y)) = self.middle(sel) else {
                    eprintln!("no {sel} on the stage");
                    return;
                };
                self.platform.inject(pf::Event::PointerMoved { window, x, y });
                match verb {
                    "click" => {
                        for pressed in [true, false] {
                            self.platform.inject(pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed, mods: NONE });
                        }
                    }
                    "wheel" => {
                        let dy: f32 = arg.parse().unwrap_or(100.0);
                        self.platform.inject(pf::Event::Wheel { window, dx: 0.0, dy, mods: NONE, source: pf::WheelSource::Unknown });
                    }
                    "type" => self.platform.inject(pf::Event::Text { window, text: arg.to_string() }),
                    _ => {}
                }
                self.turns(3);
            }
            _ => panic!("unknown step {step}"),
        }
    }
}

#[test]
#[ignore]
fn pictures_of_the_newer_css_demos() {
    let Ok(mut gpu) = rf_vulkan::VulkanRenderer::new(&rf_vulkan::VulkanOptions::default()) else {
        eprintln!("SKIPPED: no Vulkan device");
        return;
    };
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out/css-demos");
    std::fs::create_dir_all(&out).unwrap();
    // (the words after the test's name pick demos)
    let only: Vec<String> = std::env::args().skip(1).filter(|a| a.contains('/')).collect();
    let skins = "tokyo-dark,default-light";
    for skin in skins.split(',') {
        let (name, side) = skin.rsplit_once('-').unwrap_or((skin, "dark"));
        let scheme = if side == "light" { Scheme::Light } else { Scheme::Dark };
        let mut t = T::open();
        {
            let stage = &mut t.app.window().ui;
            assert!(stage.show.set_skin(&mut stage.ui, name, scheme), "no skin {name}");
        }
        // a low code panel: more room for the stage
        let code = t.ui().find("code").unwrap();
        t.ui().set(code, "height", 80.0).unwrap();
        for &(id, steps) in CASES {
            if !only.is_empty() && !only.iter().any(|o| id.contains(o.as_str())) {
                continue;
            }
            let Some(i) = showcase::demos::find(id) else {
                eprintln!("no demo {id}");
                continue;
            };
            {
                let stage = &mut t.app.window().ui;
                stage.show.open(&mut stage.ui, i);
            }
            t.turns(40);
            let problems = t.app.window().ui.show.problems().to_vec();
            let warnings = t.ui().take_warnings();
            if !problems.is_empty() || !warnings.is_empty() {
                eprintln!("{id}: {problems:?} {warnings:?}");
            }
            let base = format!("{skin}-{}", id.replace('/', "-"));
            for step in steps.iter() {
                if let Some(name) = step.strip_prefix("shot:") {
                    save(&mut t, &mut gpu, &out.join(format!("{base}-{name}.png")));
                } else {
                    t.step(step);
                }
            }
            t.turns(20);
            save(&mut t, &mut gpu, &out.join(format!("{base}.png")));
            // the pointer away, for the next demo
            let window = t.app.window().id();
            t.platform.inject(pf::Event::PointerLeft { window });
        }
    }
}

fn save(t: &mut T, gpu: &mut rf_vulkan::VulkanRenderer, path: &std::path::Path) {
    let (w, h) = showcase::SIZE;
    let bg = 0xFF00_0000;
    let (list, fonts) = t.ui().prepare_frame(w, h);
    let s = gpu.render_to_surface(list, fonts, w as u32, h as u32, 1.0, bg).expect("Vulkan renders");
    s.save(path).expect("save the picture");
    println!("{}", path.display());
}
