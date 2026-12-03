//! rf-testkit: drive a renderfi app in tests the way a user would.
//!
//! A [`TestApp`] holds a `Ui` and the app's parts (the widgets, a dock, the
//! app's own logic: see [`Driver`]) with a fixed window size and a fake
//! clock. Nothing opens a window or touches the desktop: input events go
//! straight to the `Ui`, and pictures come from the CPU renderer.
//!
//! ```
//! use rf_testkit::{TestApp, css, role, text};
//!
//! let mut app = TestApp::markup(r#"
//!   <box style="flex-direction: column; padding: 10; gap: 8">
//!     <checkbox id="snap" on-change="snap">Snap</checkbox>
//!     <box class="btn" on-click="file.save" style="padding: 4">Save</box>
//!   </box>"#, (400.0, 200.0));
//!
//! app.click(role("button").name("Save"));
//! app.expect_action("file.save");
//!
//! app.click(css("#snap"));
//! app.expect(css("#snap")).checked();
//! app.expect(text("Snap")).visible();
//! ```
//!
//! - **Locators** ([`css`], [`role`], [`text`], [`id`], [`node`]) describe
//!   elements and are resolved each time they are used.
//! - **Actions** (`click`, `drag`, `press`, `fill`, `wheel`, ...) aim at the
//!   element's centre and fail with a clear message when a user could not
//!   do the same: the element is hidden, disabled or covered.
//! - **Waiting**: `wait_for` and `settle` move the fake clock and make
//!   frames until a condition holds or nothing changes.
//! - **Checks**: [`TestApp::expect`] (text, visible, checked, value, count,
//!   computed CSS values, accessibility), [`TestApp::expect_action`].
//! - **Contrast**: [`low_contrast`] finds drawn text that is hard to read
//!   on what is behind it.
//! - **Pictures**: screenshots, and [`Golden`] files compared with a
//!   tolerance (`RF_BLESS=1` stores new ones).
//! - **Native widgets**: [`check_native_widgets`] runs every native widget
//!   type of a `Ui` through the checklist of the engine's rules (Tab, the
//!   focus ring, disabled, `user-select`, copy, the cursor, screen readers).
//! - **Page rules and widget parts**: [`assert_no_page_rules_reach_parts`]
//!   fails when a rule of the page reaches an inner part of a built-in
//!   widget (the part report of `Ui::set_part_reach_report`).
//! - **Recording**: [`Recorder`] writes a live app's input as a script that
//!   [`TestApp::replay`] plays.

mod app;
mod contract;
mod contrast;
mod driver;
mod expect;
mod golden;
pub mod keys;
mod locator;
mod parts;
pub mod record;
mod report;

pub use app::{Actions, DRAG_STEPS, STEP, TIMEOUT, Target, TestApp};
pub use contract::{NativeCase, Problem, Rule, check_native_widgets, check_types, widget_cases};
pub use contrast::{Contrast, LowContrast, low_contrast, ratio as contrast_ratio};
pub use driver::Driver;
pub use expect::Expect;
pub use golden::{BLESS, Check, Golden, crop};
pub use locator::{Found, Locator, Need, aim, css, id, is_disabled, is_visible, node, role, scroll_into_view, text, text_contains};
pub use parts::assert_no_page_rules_reach_parts;
pub use record::Recorder;
pub use report::{describe, excerpt, overview};
