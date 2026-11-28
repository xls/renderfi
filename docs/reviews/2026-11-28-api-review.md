# renderfi API review: names, shapes and errors before 1.0

Date: 2026-11-28. Base: master at dd639054. Method: reading code, the spec and the guides, plus one counting script. No production code was changed.

This review builds on `2026-11-28-architecture-pass.md` (items 2.1, 2.2, 5.1 to 5.3 and 7) and on `2026-11-28-c-api-audit.md`. It does not repeat their findings. Where they named a problem, this review gives the new names and signatures.

Surfaces: the Rust API (`renderfi::Ui`, rf-widgets, rf-app, rf-platform, rf-image, rf-audio, rf-testkit), the C API (`spec/renderfi.rfspec`), the generated bindings (C++, Python, Swift, AngelScript), the markup, the CSS, the `RF_*` environment variables and the command line tools.

**Evidence marks**

- **[V]** I read the code, the spec or the guide at the place named.
- **[S]** The number comes from `scripts/api_inventory.py` (new, in this commit). Run it to get the number again.
- **[I]** I infer this. The code alone does not prove it.

Nothing was built or run except the script. Size of a change: S is about a day, M is about a week, L is more.

**The numbers today [S]**

| Item | Count |
|---|---|
| C functions | 260 |
| C functions that take a `const Rf...Info*` | 10 |
| C functions named `rfSet...` / `rfGet...` | 41 / 31 |
| C functions named object first (`rfDataGridSetData`) | 92 |
| C functions that do not return `RfResult` | 12 |
| Public methods of `Ui` | 325, in 31 source files |
| `Ui` methods named `set_*` / `take_*` / `load_*` | 61 / 9 / 13 |
| Public methods of `Widgets` / `TestApp` / `Window` / `Mixer` | 54 / 72 / 47 / 34 |
| Public free functions of rf-widgets / rf-app | 194 / 62 |
| `RF_*` environment variables read by code | 73, of which 17 are in no guide |

## 1. The top 15 changes, ranked by value against cost

| # | Change | Size | Why first |
|---|---|---|---|
| 1 | Every error names the thing that was wrong. `rfGetLastError` is never stale | S to M | An agent cannot fix "unknown type". It can fix "unknown type 'buton'; did you mean 'button'?" |
| 2 | Fix the names that mean two things: color scheme, pointer button numbers, `NodeId`, "part", `aria-label` | S | These are silent traps. Each one makes correct-looking code wrong |
| 3 | Write the naming rule into the spec and let rf-gen refuse names that break it. Then rename | S for the check, M for the renames | Stops new drift today. Makes every later rename mechanical |
| 4 | One table and one parser for `RF_*` variables. Each variable has an API twin | S | 73 variables, five parse rules, two pairs of duplicates |
| 5 | CSS: prefix what is not web CSS, reserve `--rf-*`, use the web's scroll bar properties | S to M | App variables collide with widget variables today |
| 6 | Widgets in one call: `Widgets::install(&mut ui)`. One verb for registration | S | The guide needs five ordered steps today |
| 7 | One error type per crate and one `Diagnostic` | M | `Ui` returns errors in seven shapes |
| 8 | A method layer for Python, and one binding contract that all four languages meet | M | The Python guide sets `sType`, lengths and keep-alive lists by hand |
| 9 | One event stream per context | M | In Rust, 6 `Ui` functions return actions and 9 more drain queues. C has 7 pumps |
| 10 | Finish the shape rule in C: `RfSource`, `RfImageInfo`, `rfConfigure`, `rfSetWindowState`, `RfToastInfo`, `rfGetRelative`, `rfDump` | M | 260 functions become about 215, and the next widget needs no new family |
| 11 | Split `Ui` into facets with info structs: `images()`, `text()`, `languages()`, `assets()`, `inspect()` | M to L | 325 methods become about 95 on `Ui` itself |
| 12 | Markup: web names for web concepts, and a guard between attribute names and CSS property names | M | `minlength`, `tabindex`, `object-fit` and `aria-label` are what people and agents will write |
| 13 | rf-app and rf-platform: one `open`, one `draw`, shared input types, private helpers | M | Two sets of `Key`, `Modifiers` and button types, and 62 public helper functions |
| 14 | Typed units: one time unit, a `Color` type, named structs for tuples | M | Seconds, milliseconds, microseconds and `Duration` are all in use |
| 15 | Small families in rf-image, rf-audio, rf-testkit and `rf-inspect` | S each | Cheap, and they are the examples that new code copies |

Items 1 to 6 are cheap. Do them before anything else is built on these names.

### 1.1 Errors that name the thing [V]

`crates/rf-core/src/error.rs:5-14` is the whole core error type. `UnknownType`, `UnknownProperty`, `ReadOnly`, `Cycle` and `InvalidHandle` carry nothing. Their texts are "unknown type" and "the node's type has no such property". The caller knows what it asked for, but a log line or an agent that reads the text does not.

The C side is worse. `crates/rf-capi/src/lib.rs:216-227` maps an `Error` to a code and stores no text. A grep over `crates/rf-capi/src` finds about 250 places that return a bare `RF_ERROR_*` and about 155 that call `fail(code, text)`. `rfGetLastError` (`lib.rs:1062`) returns the thread's last stored text and nothing clears it. So after a failed `rfSetProperty` with a wrong property name, `rfGetLastError` returns the text of some earlier failure, or an empty text. The spec says the text is "for RF_ERROR_PARSE", but the C++ wrapper puts it into every exception (`include/renderfi/renderfi.hpp:19-27`), and the AngelScript plan in the C API audit does the same.

`rfGetLastError` also takes a `context` that it does not use (`_context`, `lib.rs:1062`).

**Change.**

```rust
// rf-core/src/error.rs
pub enum Error {
    InvalidArgument { what: &'static str },
    InvalidHandle { node: NodeId },
    WrongThread,
    UnknownType { name: Box<str>, nearest: Option<Box<str>> },
    UnknownProperty { ty: Box<str>, name: Box<str>, nearest: Option<Box<str>> },
    TypeMismatch { property: Box<str>, expected: &'static str, got: &'static str },
    ReadOnly { property: Box<str> },
    Cycle { node: NodeId, parent: NodeId },
}
```

The boxes are made only on the failure path, so the hot path pays nothing. `nearest` is the closest known name by edit distance. The markup parser already gives hints of this kind (`crates/rf-markup/src/lib.rs:188`).

In C: every failing return goes through `fail`. The generated prologue of architecture pass 5.2 is the right place, so that no hand-written body can forget it. A successful call does not touch the text. A failing call always replaces it. Drop the unused `context` parameter. Add the error text rule to the spec header: "name the function, name the value, say what is allowed".

Text format, one line: `rfSetProperty: node 4294967338 (slider) has no property 'valeu'; did you mean 'value'?`

### 1.2 Names that mean two things [V]

| Trap | Where | Fix |
|---|---|---|
| Rust `Ui::set_color_scheme` sets `prefers-color-scheme`. C `rfSetColorScheme` sets the `dark` or `light` class of the widget skin. C `rfSetPreferredColorScheme` is the Rust `set_color_scheme` | `crates/renderfi/src/lib.rs:683`, `spec/renderfi.rfspec:1628` and `:2143`, `crates/rf-widgets/src/skin.rs:173` | One concept. The skin follows the `color-scheme` property and `prefers-color-scheme`, as on the web. Delete the root class mechanism and `rfSetColorScheme`. Keep one setter: `ui.configure(&Config { color_scheme: Some(Dark) })`, `rfConfigure` |
| Pointer button numbers are 0 primary, 1 secondary, 2 middle. The web has 0 primary, 1 middle, 2 secondary | `crates/renderfi/src/input.rs:145`, `spec/renderfi.rfspec:390`, `docs/guide/markup.md` (events table) | An enum, not a number: `PointerButton::{Primary, Middle, Secondary}` in `Action`, `RfPointerButton` in C, with the web's values |
| `rf_audio::NodeId` and `renderfi::NodeId` | `crates/rf-audio/src/lib.rs:37` | `rf_audio::ChannelId` (a track, a bus or a send) |
| "Part" is a `::part()` node of a component and also an inspector item of a native widget (architecture pass 7.4) | `crates/renderfi/src/parts.rs`, 16 `Ui` methods | Inspector items become "regions": `RfInspectBuilder` stays, `ui.inspect().regions(node)` |
| `aria-label="Save"` is accepted in plain markup, kept as text and does not name the node. It works only with the HTML preset | `crates/renderfi/src/html_elements.rs:175` gates the mapping; `docs/guide/markup.md:237` says `aria-*` is free text [I for the effect on screen readers] | The ARIA names become the property names (2.10). Then there is one spelling and it always works |
| `Source` is a type in rf-image, in rf-audio and (as `DocumentSource`, `AssetSource`, `GridSource`) in three more places | `crates/rf-image/src/provider.rs`, `crates/rf-audio/src/engine/mod.rs` | `ImageSource`, `AudioSource`. A bare `Source` is not allowed (naming guide) |
| `Ui::find(id)` finds by id. `Ui::select(selectors)` runs a CSS selector. `TestApp::find` takes a locator. `rf-inspect find` takes a target and `rf-inspect query` a selector | `crates/renderfi/src/lib.rs:590`, `query.rs:14`, `tools/rf-inspect/src/main.rs:645` | `by_id` for an id, `query` for a selector, everywhere (2.1, 2.13) |

## 2. Per surface: today -> proposed

### 2.1 `renderfi::Ui` [S for counts, V for signatures]

`Ui` has 325 public methods. 70 are in `lib.rs`. The rest are in 30 files, and the file is a good guide to the facet: `inspect.rs` 30, `input.rs` 24, `assets/mod.rs` 18, `lang.rs` 17, `parts.rs` 16, `clipboard.rs` 14.

A facet is a short-lived view: `pub fn images(&mut self) -> Images<'_>`. It holds `&mut Ui` and costs nothing. It needs no new struct field, so it does not depend on the split of `frame.rs`.

| Today | Proposed | Notes |
|---|---|---|
| `load_markup`, `load_markup_as`, `load_markup_file`, `reload_markup`, `load_components`, `load_components_file`, `set_stylesheet`, `set_stylesheet_file`, `load_document` | `ui.load(&Load { kind: Markup, source: Source::Text(s), name: None, replace: None }) -> Result<Loaded, Error>` with `LoadKind::{Markup, Components, Stylesheet, Document}` and `Source::{Text(&str), Bytes(&[u8]), File(&str), Url(&str)}` | 9 become 1. `Loaded` has `root: Option<NodeId>` and `types: Vec<TypeId>`. Shortcuts stay: `ui.load_markup(text)` and `ui.load_file(path)` call `load` |
| `Ui::load_file(path)` loads any asset file without blocking and answers through `asset_events` | `ui.assets().fetch(path)` | Today `load_file` sounds like "load markup from a file" and is not (`assets/mod.rs:801`) |
| `set_image`, `load_image`, `load_image_file`, `load_image_async`, `load_image_file_async`, `add_svg`, `set_drawing`, `create_target` | `ui.images().set(name, ImageSource::Pixels { .. } \| Encoded(bytes) \| File(path) \| Svg(text) \| Drawing(&d) \| Target { width, height }, &ImageOptions { blocking: false })` | 8 become 1. All eight give a name to `src="name"` today |
| `remove_image`, `remove_drawing`, `destroy_target` | `ui.images().remove(name)` | One name space, one remove |
| `set_image_budget`, `set_image_prefetch`, `set_image_preview_size`, `set_image_threads`, `set_image_time_slice`, `set_max_image_pixels`, `set_asset_cache_limit` | `ui.images().configure(&ImageConfig { .. })`, `ui.images().config()` | `set_scroll_config(ScrollConfig)` already has this shape (`scroll.rs:441`) |
| `image_size`, `image_pixel_size`, `animation_frame`, `images_loading`, `image_stats`, `next_frame_in` | `ui.images().info(name) -> Option<ImageInfo>`, `ui.images().stats()` | `ImageInfo { size, pixel_size, frame, frame_count }` |
| `render`, `render_into`, `render_changes_into`, `render_over`, `render_to_image`, `render_to_target`, `render_node_to_target` | `ui.render(&Render { to: RenderTo::Surface(&mut s) \| New { width, height } \| Image(ImageTarget) \| Target(name), node: None, scale, damage: None, clear: Clear::Auto })` | 7 become 1. `render_to_image(target, &ImageOptions)` already has the shape (`cpu_render.rs:154`) |
| `set_language`, `set_language_text`, `load_language_file`, `add_language_file`, `clear_language`, `use_language`, `language`, `language_codes`, `languages`, `language_table`, `language_file`, `language_file_of`, `translate`, `set_translation`, `language_keys`, `language_key_of`, `key_usage` | `ui.languages().add(code, Source, activate: bool)`, `.activate(Option<&str>)`, `.active()`, `.list() -> Vec<LanguageInfo>`, `.translate(key)`, `.set_text(code, key, text)`, `.keys_of(node)` | 17 become 7. `load_` against `add_` differs only in "make it active" today (`assets/mod.rs:840` and `:847`) |
| `field_html`, `field_rich_text`, `field_style`, `field_set_color`, `field_set_link`, `field_toggle_style`, `set_field_html`, `set_rich_text`, `select_text`, `selected_text`, `insert_text`, `start_edit`, `stop_edit`, `editing`, `selection`, `text_selection` | `ui.text(node)` facet: `.html()`, `.set_html()`, `.rich()`, `.style()`, `.apply(TextEdit::{ToggleStyle(s), Color(c), Link(t), Insert(s)})`, `.select(range)`, `.selection()` | Three prefix orders today: `field_set_color`, `set_field_html`, `set_rich_text` |
| `set_assets`, `set_assets_or_env`, `set_url_source`, `has_assets`, `asset_list`, `read_asset`, `asset_file_path`, `asset_events`, `assets_pending`, `asset_written`, `check_assets` | `ui.assets().configure(&AssetConfig { local, urls, dev_dir: DevDir::FromEnv })`, `.read(path)`, `.list(dir)`, `.pending()` | `set_assets_or_env` prints to stderr (`assets/mod.rs:714`). A library call must not print: return the fact in `AssetConfig` |
| The 30 methods of `inspect.rs` and the 16 of `parts.rs` (`matched_styles`, `edit_style`, `style_edits_diff`, `put_parts`, `pick_at_with`, ...) | `ui.inspect()` facet behind the `tools` feature | They are for the inspector and the editor. An app author should not see them in the method list of `Ui` |
| `set_debug_overlay`, `set_mode`, `set_color_scheme`, `set_system_color_scheme`, `set_contrast`, `set_pointer`, `set_subpixel_order`, `set_text_contrast`, `set_pixel_scale`, `set_reduced_motion`, `set_jump_to_click`, `set_clipboard_keys`, `set_primary_selection`, `set_edit_keys`, `set_drag_scroll_speed`, `set_clear_color`, `set_source_positions`, `set_memory_log` | `ui.configure(&Config { .. })` and `ui.config() -> &Config`. `Config` has `Option` fields: `None` keeps the value | 18 setters and their getters become 2. `System { color_scheme, contrast, pointer, subpixel_order, reduced_motion }` is one field that rf-app fills |
| `set_time`, `use_real_time`, `set_present_time`, `now` | `ui.clock()` facet: `.now()`, `.set(Clock::Real \| Clock::Fixed(seconds) \| Clock::Present(instant))` | From architecture pass 7.1 |
| `hit_test`, `node_at`, `editable_at`, `pick_at`, `pick_at_with`, `part_at` | `ui.hit(x, y, Hit::Input \| Hit::Any \| Hit::Editable \| Hit::Region) -> Option<Picked>` | `hit_test` (`input.rs:487`) and `node_at` (`inspect.rs:828`) differ in a way the names do not say |
| `get`, `computed`, `computed_style`, `cascaded`, `css_var`, `style_of` | `ui.get(node, prop)` for the set value, `ui.computed(node, prop)` for the used value, `ui.variable(node, "--name")`. The rest moves to `inspect()` | `css_var` is the only method with "css" in its name |
| `find(id)`, `find_by_class`, `find_in_document`, `select`, `select_in`, `matches`, `component_part` | `ui.by_id(id)`, `ui.query(selector) -> Result<Vec<NodeId>, Error>`, `ui.query_in(scope, selector, limit)`, `ui.matches(node, selector)` | `find_by_class(c)` is `query(".c")`. `select` also means text selection in the same type (`select_text`) |
| `text_content`, `shown_text`, `markup_text`, `selected_text` | `ui.text_of(node, TextKind::{Shown, Content, Markup})` | C has `rfGetText` for `Shown` and `rfGetTextContent` for `Content` |
| `add(parent: Option<NodeId>, ty, style)`, `add_text(parent, text, style)`, `build(parent, f)` | `ui.create(&NodeInfo { ty, parent, classes, style, text, id, props }) -> Result<NodeId, Error>` | The C API has exactly this as `RfNodeCreateInfo`. Rust has three other shapes and none takes classes |
| `set_class(node, class, on)`, `add_class`, `remove_class`, `toggle_class`, `has_class` | Keep. They are the web's `classList` | `set_class` is the web's `toggle(name, force)`. Document it so |
| `take_actions`, `take_errors`, `take_warnings`, `take_clipboard_requests`, `take_target_jobs`, `take_blocked_actions`, `take_part_edits`, `take_window_material_wish`, `asset_events` (drains without `take_`) | `ui.events() -> impl Iterator<Item = Event>` (item 9). Host-only queues stay as `ui.host().take_*()` | 9 queues. An app that forgets one loses messages silently |
| `set_data -> Vec<(NodeId, Error)>`, `set_list -> Vec<(NodeId, Error)>` | `-> Result<(), Error>`; binding failures become `Event::Diagnostic` | A returned `Vec` of errors has no `#[must_use]` reason and nobody reads it |
| `needs_render(&mut self, w, h) -> bool`, `display_list(&mut self)` | Rename `needs_render` to `prepare(w, h) -> bool` or make it `&self` | A question that takes `&mut self` does work. The name hides it (`lib.rs:1022`) |
| `paint_state() -> (u64, u64, u64, u32, u32)`, `selection() -> Option<(NodeId, usize, usize)>`, `shadowed_by() -> Option<(String, String, String)>`, `form_data() -> Vec<(String, String)>` | Named structs: `PaintState`, `Selection { node, start, end }`, `Shadow { sheet, selector, value }` | A tuple of five numbers cannot be read at the call site |
| `fonts_mut`, `context_mut`, `image_codecs_mut`, `rf_render::effect::Homography` and `rf_util::time::Instant` in signatures | Re-export every type that a public signature names from `renderfi`. Hide `context_mut` behind `ui.host()` | `node_to_screen_3d` returns a type from rf-render (`lib.rs:1072`). `context_mut` lets an app bypass every invariant of `Ui` |

**Threading in the signatures.** `Ui` is single-threaded. `Remote` and `DataSender` are the two ways in from other threads (`crates/rf-core/src/context.rs:846`, `data.rs:407`). They are two types with two names for one idea. Make `DataSender` a part of `Remote` (`remote.set_data(path, value)`). The rule for callbacks is then visible in the bound: a callback that takes `Send + Sync` runs on another thread (`set_wake_callback`, `set_image_loaded_callback`), and its doc says which one.

### 2.2 rf-widgets [V]

| Today | Proposed | Notes |
|---|---|---|
| Five steps in order: `rf_widgets::register(&mut ui)`, `ui.set_stylesheet("widgets", rf_widgets::STYLE)`, load markup, `Widgets::new(&mut ui)` after the markup, `ui.update`, `widgets.frame` (`docs/guide/widgets.md:6-44`) | `let mut widgets = Widgets::install(&mut ui, &WidgetsInfo::default())?;` before or after the markup | `WidgetsInfo { skin: Skin::Default, dock: true, code_editor: true, style: true }`. Widgets made later are already built in the next `frame`, so the order rule is not needed |
| `rf_widgets::register`, `dock::register`, `code::register`, `datagrid::register`, `nodegraph::register`, `carousel::register`; C `rfEnableWidgets` and `rfCodeEditorRegister` | One verb: `install` in Rust, `rfEnableExtension(context, name)` in C (architecture pass 5.3) | "register" is for one type (`rfRegisterType`). "install" is for a crate's set |
| `widgets.input(&mut ui, event)` in place of `ui.input(event)`, plus `handle`, `handle_all`, `key`, `take_actions`, `frame`, `wake_at` | `Widgets` becomes a hook of the `Ui` (`set_hook` exists, `hook.rs:27`). The app calls only `ui.input` and `ui.update` | Today a call to `ui.input` in place of `widgets.input` compiles and breaks every widget silently |
| `Widgets::tree_model`, `tree_model_mut`, `set_tree_model`, `tree_event`, `tree_visible`, `tree_row`, `tree_row_nodes`, `tree_reveal`, `tree_expand`, `tree_rename`, `tree_item_at`, `set_tree_loader` | `widgets.tree(node) -> Option<Tree<'_>>` with `.model()`, `.model_mut()`, `.set_model()`, `.reveal(item)`, `.expand(item, &Expand { open, deep })`, `.rename(item)` | Same facet pattern as `Ui`. `property_grid(node)` already returns an object (`property_grid/mod.rs:968`) |
| Three styles for one widget kind: module functions `slider::value(ui, node)`, methods `widgets.tree_expand(ui, tree, ..)`, objects `widgets.property_grid(grid)` | One style: `widgets.<kind>(node)` returns a view. Simple values stay as properties: `ui.get(node, "value")` | `slider::value`, `number::value`, `search::value`, `password::value`, `progress::value`, `combo::value` are six functions that read the same property |
| `check::checked` / `set_checked`, `accordion::is_open` / `set_open`, `tabs::active` / `set_active`, `toolbar::checked` | Getters of a `bool` start with `is_`. See the naming guide | `checked` and `is_open` are the same kind of question |
| `toast(ui, text, kind, timeout: f64)` then `toast_action(ui, toast, label, name)` | `widgets.toast(ui, &Toast { text, kind, timeout: Duration, action: Option<(label, name)> })` | C has it in one call with 10 parameters |
| `confirm(ui, title, message, on_close)`, `prompt(ui, title, message, text, on_close)`, `open_dialog(ui, &DialogSpec)` | Keep `open_dialog`. `DialogSpec::confirm(..)` and `DialogSpec::prompt(..)` are constructors | Four string parameters in a row are easy to swap |
| `open_popup(ui, owner, class, role, anchor)`, `open_list(ui, owner, anchor, ListSpec)`, `open_context_menu(ui, menu, x, y)` | `widgets.open(ui, &Popup { owner, kind: PopupKind::{Custom { class, role }, List(spec), Menu(node)}, anchor })` | `ListSpec` and `DialogSpec` say "Spec". The rest of the code says "Info" or "Options" |
| `register_composite(ui, name, base, props, defaults, widget)` | `register_composite(ui, &CompositeInfo { name, base, props, defaults }, widget)` | Six positional parameters |
| Colors are `u32` "0xAARRGGBB, straight alpha" in `color::value`. `Ui::set_image` takes premultiplied `u32` pixels | `Color` newtype (item 14) | Two meanings of one type |

### 2.3 rf-app [V]

The architecture pass (2.1, 2.2) asked for one app loop and one `draw`. `draw_profiled` is gone since then. What is left:

| Today | Proposed | Notes |
|---|---|---|
| `AppWindow::open(platform, desc, ui, share)`, `open_with(.., options)`, `with_renderer(platform, window, renderer, desc, ui)` (`lib.rs:326-345`) | `AppWindow::open(platform, &WindowInfo { desc, share, options, renderer: None }, ui)` | 3 become 1 |
| `Renderer::new(window)`, `cpu()`, `for_window(&self, window)`, `for_tool_window(&self, window)`, `with_options(self, platform, cpu_threads, options)` (`lib.rs:759-934`) | `Renderer::new(&RendererInfo { window, kind: Auto, share: None, role: Role::App, cpu_threads: 0, options })` | 5 become 1. `RF_RENDERER` is the default of `kind` |
| `Renderer::draw(ui, window, pw, ph, scale)`, `draw_frame(ui, overlays, window, pw, ph, scale)` (`lib.rs:996`, `:1016`) | `Renderer::draw(&mut self, &mut Frame { ui, window, overlays })`. The size and scale come from the window | The window is a parameter and its size is three more |
| `run(app)`, `run_on(platform, app)` | `run(app, &RunInfo { platform: None })` | Small, but it is the first function a new user sees |
| `tools::install(ui)`, `install_with(ui, tools)`, `with_profiler`, `with_inspector`, `set_app_name`, `set_editing`, `is_editing`, `endpoint`, `set_env_for_tests` | `tools::install(ui, &Tools::default())`, `tools::get(ui) -> Option<ToolsRef>`. Hide `set_env_for_tests` with `#[doc(hidden)]` | `Tools` is the info struct already (`tools.rs:71`) |
| `Protocol::{Off, LocalOnly, LocalOnlyInRelease}` | `Protocol::{Off, Debug, Always}` | "Local only" is true for all three, so it tells nothing apart |
| `impl Default for AppOptions` reads `RF_RENDER_THREAD` (`lib.rs:307-311`) | `AppOptions::default()` is pure. `AppOptions::from_env()` reads the variables | A `Default` that reads the environment surprises tests |
| 62 public free functions: `map_event`, `map_key`, `map_mods`, `map_button`, `map_wheel_source`, `map_scroll_phase`, `follow_material`, `follow_screen`, `apply_appearance`, `cursor_icon`, `cursor_for`, `answer_drag`, `outside`, `update_access`, `native_window`, `parent_window`, `wake_services`, ... (`lib.rs:1168-1625`) | Private, or in `rf_app::host` for the one case that owns the loop | Each one is a promise at 1.0. Six apps use them today because they have their own loop (architecture pass 2.1) |
| `rf_app::fps::{note, take, put, wake_in, idle_due}`, `IDLE`, `IDLE_LINE` | Private | Internal state with five public verbs |
| `GpuTarget`, `GpuOptions`, `GpuRenderer`, `GpuPass` are aliases of a different crate per platform (`lib.rs:111-117`) | Keep the aliases out of signatures that apps call. `Renderer::gpu()` returns `Option<&mut dyn GpuDevice>` once the device trait of architecture pass 8.1 exists | The public type of a function changes with the target OS |
| `Result<(), String>` from `Renderer::draw`; `pf::Error(pub String)` from `open` | `rf_app::Error` (item 7) | |
| `AppWindow::event`, `draw`, `timeout`, `access_key`, `access_actions`, `update_access`, `close_access` | `event`, `draw`, `timeout`. Accessibility moves inside `AppWindow` | Four methods exist only so that the caller can pass a `Bridge` through |

### 2.4 rf-platform [V]

| Today | Proposed | Notes |
|---|---|---|
| `pf::Key`, `pf::Modifiers`, `pf::MouseButton`, `pf::WheelSource`, `pf::Subpixel`, `pf::Material` and `renderfi::Key`, `Modifiers`, `PointerButton`, `ScrollSource`, `SubpixelOrder`, `Material`, joined by `rf_app::map_*` | One set in a small shared crate (rf-util, or a new `rf-input` with no dependencies). Both crates re-export it | Two names for one thing in three cases: `MouseButton` / `PointerButton`, `WheelSource` / `ScrollSource`, `Subpixel` / `SubpixelOrder` |
| 14 `Window::set_*` methods | `Window::set_state(&WindowState)` with `Option` fields, and `Window::state()`. `WindowDesc` has most of the members already | The C API needs the same call (2.8) |
| `Window::size() -> (u32, u32, f32)`, `physical_size() -> (u32, u32)`, `scale() -> f32` | `size() -> Size { width, height }` in logical pixels, `scale()`, `physical_size() -> Size` | A tuple of two sizes and a scale |
| `set_clipboard(text)`, `request_clipboard()`, `set_clipboard_data(selection, data)`, `request_clipboard_data(selection, mimes)` | `set_clipboard(&Clip { selection, data })`, `request_clipboard(&ClipRequest { selection, mimes })` | `MimeData::text(s)` covers the text case |
| `present(pixels, w, h, stride)`, `present_damaged(pixels, w, h, stride, damage)` | `present(&Present { pixels, width, height, stride, damage: &[] })` | |
| `frame_presented()`, `frame_presented_at(at)` | `frame_presented(at: Option<Instant>)` | |
| `Window::set_ime_cursor_area(x, y, w, h)`, `Ui::set_ime_area(Option<Rect>)`, C `rfWidgetSetImeArea`, `rfGetImeArea` | `ime_area` everywhere, with a `Rect` | Three names |
| `Platform::inject`, `inject_appearance`, `inject_materials`, `inject_subpixel`, `inject_drop`, `set_virtual_clock`, `advance_clock` | `platform.test() -> Option<TestPlatform>` with these methods. `None` on a real backend | Test-only methods on the production type |
| `pub struct Error(pub String)` in rf-platform, rf-services and rf-webgpu | An enum with `kind()` and a text (item 7) | A caller cannot tell "no display" from "bad argument" |

### 2.5 rf-image [V]

| Today | Proposed | Notes |
|---|---|---|
| `Registry::decode`, `decode_deep`, `decode_animated`, `animation`, `load` (`provider.rs:447-483`) | `Registry::decode(&source, &DecodeOptions { output: Output::{Flat, Deep, Animated, Stream}, .. }) -> Result<Decoded>` | 5 become 1. `Decoded` is the enum that `Loaded` is today |
| `encode(image, id, options)`, `save(image, path, options)`, `encoder_for`, `encoder_for_extension`, `encoder_by_id` | `encode(&image, &EncodeOptions { format: Format::{Id(s), Extension(s), Kind(ImageFormat)}, to: To::{Bytes, File(path)}, .. })` | The shape rule: `rfRenderToImage`, not `rfRenderToPng` |
| `add_decoder`, `add_decoder_first` | `add_decoder(provider, Priority::{First, Last})` | |
| `Registry` in rf-image, `ui.image_codecs()` in renderfi | One word: `Codecs`. `ui.images().codecs()` | "Registry" also names the type registry of rf-core |
| `rf_image::Source`, `rf_image::Result` | `ImageSource`. Keep `Result` private to the crate and write `Result<T, rf_image::Error>` in public signatures | A glob import of rf-image shadows `std::result::Result` |

### 2.6 rf-audio [V]

| Today | Proposed | Notes |
|---|---|---|
| `set_gain`, `set_gain_db`, `set_pan` next to the general `set(node, Param, value)` (`engine/mod.rs:465-519`) | Keep `set(channel, Param::Gain, v)`. `Param::GainDb` is a second `Param`. Delete the three shortcuts | Two ways to do one thing |
| `set_mute`, `set_solo`, `set_pan_law`, `set_loop`, `set_output`, `set_source`, `set_lane` | `mixer.update(channel, &ChannelState { mute: Some(true), .. })` with `Option` fields | 7 setters, one bulk set. `commit()` already makes the change atomic |
| `mute_solo(node) -> Option<(bool, bool)>` | `state(channel) -> Option<ChannelState>` | Which `bool` is which |
| `play(track, at: Option<u64>, from: u64)`, `stop(track, at: Option<u64>)` | `play(track, &Play { at: When::Now \| When::Frame(n), from: 0 })` | Two bare `u64` in a row |
| `NodeId` | `ChannelId` | See 1.2 |
| `DecodeError(pub String)`, `device::Error { kind }`, `MixError` | `rf_audio::Error` with `kind()` | Three error types in one crate |

### 2.7 rf-testkit [V]

| Today | Proposed | Notes |
|---|---|---|
| `click`, `right_click`, `double_click`, `click_with(target, button, mods)` | `click(target)` and `click_with(target, &Click { button, mods, count })` | Playwright has this shape, and the kit follows Playwright elsewhere (`Locator`, `expect`) |
| `mouse_down`, `mouse_down_with`, `mouse_up`, `mouse_up_with` | `pointer_down(target, &Click)`, `pointer_up(target, &Click)` | The engine says "pointer" everywhere else |
| `key(Key)`, `key_with(Key, mods)`, `key_down`, `key_up`, `press("Ctrl+S")` | `press("Ctrl+S")` or `press(Key::Enter)` through `impl Into<Chord>`; `key_down`, `key_up` stay | 5 become 3 |
| `drag(from, to)`, `drag_steps(from, to, steps)`, `drag_by(target, dx, dy)` | `drag(from, DragTo::Target(t) \| DragTo::Offset(dx, dy))` and `drag_with(.., &Drag { steps })` | |
| `screenshot`, `screenshot_of(loc)`, `save_screenshot(path)`, `expect_screenshot(golden, name, tolerance)`, `expect_screenshot_of(loc, golden, name, tolerance)`, `expect_golden(golden, name)` | `screenshot(&Shot { of: Option<&Locator> }) -> Surface`, `expect_golden(&Golden, name, &Check { of, tolerance })` | 6 become 2 |
| `wait_for`, `wait_for_visible`, `wait_for_hidden`, `wait_for_count` | `wait_for(cond)` and `wait_for_state(&loc, State::{Visible, Hidden, Count(n)})` | `rf-inspect wait` takes the state as a word already |
| `TestApp::markup(markup, size)`, `with_widgets(ui, markup, size)`, `widgets_ui()`, `new(ui, app, size)` | `TestApp::new(&TestInfo { markup, size, ui: None, widgets: true })` | |
| `RF_BLESS`, `RF_RECORD` | Keep. Add them to the table of item 4 | |

### 2.8 The C API (`spec/renderfi.rfspec`) [V, S]

The architecture pass (7.2) listed the families. Here are the functions that replace them. `fields` is a bit mask that says which members are set. rf-gen marks it, so a binding shows optional members and never the mask.

| Today | Proposed | Count |
|---|---|---|
| `rfLoadMarkup`, `rfLoadMarkupFile`, `rfLoadComponents`, `rfLoadComponentsFile`, `rfSetStylesheet`, `rfSetStylesheetFile`, `rfSetLanguageText`, `rfLoadLanguageFile` | `struct RfSource { RfSourceKind kind; const void* pData; size_t length; }` with `RF_SOURCE_TEXT`, `_BYTES`, `_FILE`, `_URL`. Then `rfLoadMarkup(context, const RfSource*, RfNode* pRoot)`, `rfLoadComponents(context, const RfSource*)`, `rfSetStylesheet(context, name, nameLength, const RfSource*)`, `rfSetLanguage(context, code, codeLength, const RfSource*, RfBool32 activate)` | 8 -> 4 |
| `rfSetAssetBundle`, `rfSetAssetBundleSigned`, `rfSetAssetDirectory` | `rfSetAssets(context, const RfAssetsInfo*)` with `kind` (bundle, directory), `pBytes`, `pPublicKey` (NULL: not signed), `path` | 3 -> 1 |
| `rfAddSvg`, `rfSetImage`, `rfLoadImage`, `rfSetDrawing`, `rfCreateTarget`, `rfResizeTarget`, `rfDestroyTarget` | `rfSetImage(context, name, nameLength, const RfImageInfo*)` with `RfImageKind { PIXELS, ENCODED, SVG, DRAWING, TARGET }`, and `rfRemoveImage(context, name, nameLength)` | 7 -> 2. C cannot remove a picture, an SVG or a drawing today |
| `rfSetDebugOverlay`, `rfSetMode`, `rfGetMode`, `rfSetPreferredColorScheme`, `rfSetColorScheme`, `rfSetSubpixelOrder`, `rfSetTextContrast`, `rfSetClipboardKeys`, `rfSetImageBudget`, `rfSetSkin`, `rfSetSkinCss` | `rfConfigure(context, const RfConfig*)` and `rfGetConfig(context, RfConfig*)`. The skin is a member (`RfSkin skin`, or an `RfSource` for CSS) | 11 -> 2 |
| `rfSetWindowTitle`, `rfSetWindowSize`, `rfSetWindowMinSize`, `rfSetWindowPosition`, `rfSetWindowVisible`, `rfSetWindowFullscreen`, `rfSetWindowMaterial`, `rfFocusWindow` | `rfSetWindowState(window, const RfWindowState*)` with a `fields` mask. `rfGetWindowState` exists | 8 -> 1 |
| `rfGetParent`, `rfGetFirstChild`, `rfGetLastChild`, `rfGetNextSibling`, `rfGetPreviousSibling`, `rfGetRoot` | `rfGetRelative(context, node, RfRelative which, RfNode* pNode)` with `RF_RELATIVE_ROOT`, `_PARENT`, `_FIRST_CHILD`, `_LAST_CHILD`, `_NEXT_SIBLING`, `_PREVIOUS_SIBLING` | 6 -> 1 |
| `rfGetNodeById`, `rfQuerySelector`, `rfQuerySelectorAll` | `rfGetNodeById` (the fast path) and `rfEnumerateMatches(context, scope, selector, selectorLength, uint32_t* pCount, RfNode* pNodes)` | 3 -> 2 |
| `rfGetText`, `rfGetTextContent` | `rfGetText(context, node, RfTextKind kind, const char** pText, size_t* pLength)` | 2 -> 1 |
| `rfDumpTree`, `rfDumpAccessibility`, `rfDumpParts` | `rfDump(context, RfDumpKind kind, RfNode node, const char** pText, size_t* pLength)` | 3 -> 1 |
| `rfNextAction`, `rfNextDiagnostic`, `rfDataGridNextEvent`, `rfPropertyGridNextEvent`, `rfCodeEditorNextEvent`, `rfTreeGetEvent` | `rfNextEvent(context, RfEvent* pEvent)`. `RfEvent { sType, pNext, RfEventKind kind; RfNode node; const char* name; size_t nameLength; RfAction action; const RfField* pFields; uint32_t fieldCount; }`. A widget event is a name plus named values, as the `event` lines of the spec declare them | 6 -> 1. `rfTreeGetEvent` is the only pump named Get |
| `rfShowToast` (10 parameters) | `rfShowToast(context, const RfToastInfo*, RfNode* pToast)` | |
| `rfScrollTo(context, node, const RfScrollToInfo*)`, `rfScrollIntoView(context, node, block, inlineAlign, behavior)` | `rfScrollTo` only. `RfScrollToInfo` gets `RfScrollTarget target` (offset, node) and the two aligns | 2 -> 1. The parameters are `block` and `inlineAlign` today because `inline` is a C keyword. Name both `blockAlign`, `inlineAlign` |
| `rfUndoPush` (8 parameters), `rfUndo`, `rfRedo` | `rfUndoPush(context, const RfUndoStepInfo*)`, `rfUndoStep(context, RfUndoDirection direction)` | |
| `rfAccessBegin` (7 parameters), `rfInspectBegin` (6), `rfInspectAddProperty`, `rfInspectAddChoice` (8), `rfInspectAddVariable` | `rfAccessBegin(builder, const RfAccessNodeInfo*)`, `rfInspectBegin(builder, const RfInspectItemInfo*)`, `rfInspectAddProperty(builder, const RfInspectPropertyInfo*)` with a `kind` | 5 -> 3 |
| `rfEnableWidgets`, `rfCodeEditorRegister`, `rfInstallTools` | `rfEnableExtension(context, name, nameLength, const void* pInfo)` (architecture pass 5.3) | 3 -> 1 |
| `rfWidgetRequestRepaint`, `rfWidgetRequestLayout`, `rfWidgetRequestFrame`, `rfWidgetRequestTick`, `rfWidgetRequestTickAt` | `rfWidgetRequest(widget, RfWidgetRequestFlags what, double atTime)` | 5 -> 1 |
| `rfChildrenPlace`, `rfChildrenPlaceWith`; `rfChildrenSetSpace`, `rfWidgetSetChildSpace` ("rfChildrenSetSpace between layouts"); `rfChildrenMeasure` ("like rfWidgetMeasureChild, by index"), `rfWidgetMeasureChild` | `rfChildrenPlace(children, index, const RfChildPlacement*)` with the transform and opacity as optional members; one `rfWidgetSetChildSpace` that works in both callbacks; one `rfWidgetMeasureChild`. `rfWidgetMoveChild` stays | 6 -> 3 |
| `rfAssetsPending`, `rfGetImageStats` (5 out parameters) | `rfGetStats(context, RfStats*)` with the asset, image and frame counters | 2 -> 1 |

**Small defects [V].**

- `rfDestroyContext`, `rfDestroyApp` and `rfDestroyWindow` return `void`. They are `owner` functions, so a call from the wrong thread cannot be reported. Return `RfResult`.
- `rfGetMode` and `rfWidgetGetMode` are not marked `read` (`spec/renderfi.rfspec:1618`). `rfEnumerateComponents` is not either.
- One string parameter of 78 has the `p` prefix: `pCss` in `rfSetStyle` (`:1244`). Rule: `p` for out pointers, struct pointers and arrays. In-strings have none.
- Struct name endings: `RfPropertyDesc`, `RfPropertyInfo`, `RfPropertyField`, `RfPropertyValue`, `RfPropertyEvent` are five structs about properties. `RfEventDesc` and `RfEventInfo` differ only in direction. Rule in the naming guide: `...CreateInfo` or `...Info` goes in, `...State` or `...Stats` comes out, `...Event` comes from a pump.
- `RfTreeEvent` has no `sType`. `RfGridEvent`, `RfPropertyEvent` and `RfCodeEvent` have one.
- The spec header says that structs the library fills need no `sType` from the caller. `examples/cpp/window.cpp:35` sets `a.sType` before `rfNextAction`, and `rfNextAction` overwrites it (`crates/rf-capi/src/lib.rs:2121`). Remove it from the example, or the example teaches a rule that does not exist.
- Time has four units: `timeoutMs` (`:2365`), `intervalMs` (`:3006`), `microseconds` (`:2983`), `double time` in seconds (`:484`). Rule: a duration is a `double` in seconds and its name ends in `Seconds`.
- `uint32_t button` in `RfAction` and `RfInputEvent` is a number with a table in the doc text. Make it `RfPointerButton`.

### 2.9 The generated bindings [V]

The same three lines in each language today:

| Language | Set a text | Read actions | Source |
|---|---|---|---|
| C++ | `RfValue v = rf::value(text); ui.setProperty(ui.getNodeById(id), ui.atom("text"), &v);` | `RfAction a{}; a.sType = RF_STRUCTURE_TYPE_ACTION; while (rfNextAction(ui.handle(), &a) == RF_SUCCESS)` | `examples/cpp/window.cpp:28-37` |
| Python | `check(lib.rfSetProperty(ctx, node, rf.atom(lib, ctx, prop), ctypes.byref(value(text))))` with a `keep` list that holds the bytes | raw ctypes | `examples/python/guide.py:20-36` |
| AngelScript | `ui.setProperty(ui.getNodeById("count-label"), "text", Value("Count: " + count));` | `void onAction(const Action &in a)` | `examples/angelscript/scripts/hello.as:30-35` |
| Swift | a `Node` type and `throws` | closures | `examples/swift/Sources/RenderFi/RenderFi.swift` |

Four languages, four shapes. Python breaks the owner's rule: the guide sets `sType`, the lengths and the lifetime of every string by hand. The C++ wrapper falls back to the raw C call for the most common loop.

**The binding contract.** Put it in `docs/DESIGN.md` section 3 and test it. Every generated binding must give:

1. A class per handle. A node is an object: `node.set("text", "Hello")`, `node.get("value")`, `node.parent()`.
2. Property names as strings. The binding keeps the atoms.
3. Values from native types. No `Value(...)` constructor in user code, no pointer to an `RfValue`.
4. No `sType`, no lengths, no keep-alive lists, no two-call idiom.
5. Negative results raise the language's error, with the text of `rfGetLastError` (which item 1 makes reliable).
6. Events as an iterator or a callback: `for a in ui.events():`.
7. Names by one rule from the spec: cut `rf`, cut the handle or module word, then the case of the language (`loadMarkup`, `load_markup`).
8. Info structs as keyword arguments or designated initialisers with defaults: `ui.render_to_image(path="out.png", width=560, height=180)`.

| Today | Proposed |
|---|---|
| Python: `lib.rfSetProperty(ctx, node, rf.atom(lib, ctx, "text"), ctypes.byref(v))` | `node.set("text", "Hello")` |
| Python: `ci = rf.RfNodeCreateInfo(sType=...); ci.typeName, ci.typeNameLength = rf.chars("box")` | `ui.create_node("box", parent=root, classes="card")` |
| C++: `ui.setProperty(node, ui.atom("text"), &v)` | `node.set("text", "Hello")` with `rf::Node` as in Swift |
| C++: `while (rfNextAction(ui.handle(), &a) == RF_SUCCESS)` | `for (const rf::Event& e : ui.events())` |
| C++: `ui.setData("greeting", &v)` | `ui.setData("greeting", "Hello")` |
| AngelScript: `ui.setProperty(node, "text", Value("x"))` | `node.set("text", "x")` |
| `rf-gen` writes all outputs or checks all (`--check` is the only flag, `crates/rf-gen/src/main.rs:27`) | `rf-gen [--check] [--only c,python,...] [--list]`, and `rf-gen --lint` for the naming rule (item 3) |

**The test.** One scenario file ("load this markup, click `#add`, read the text of `#count`") and one generated program per language that runs it headless. A binding that cannot write the scenario in the contract's shape fails CI. This also needs the shared model of architecture pass 5.2, so do that first.

### 2.10 Markup [V]

The file ending is `.rfml`. There are two vocabularies: renderfi's own (`box`, `text`, `image`) and HTML's with the preset (`div`, `p`, `img`). That choice is sound: `box` is a flex row and `div` is a block. The problems are the attributes. The preset maps the web's attribute names to other names, so every attribute has two spellings, and only one works without the preset.

| Today | Proposed | Notes |
|---|---|---|
| `min-length`, `max-length` | `minlength`, `maxlength` | The preset maps them (`html_elements.rs:261-262`) |
| `readonly` on `input` (`spec/renderfi.rfspec:3434`), `read-only` on `code-editor` (`crates/rf-widgets/src/code/mod.rs:157`) | `readonly` | Two spellings inside renderfi |
| `password` (a flag) on `input` | `type="password"` | The preset has `type` already |
| `fit="cover"` on `image` | The CSS property `object-fit: cover` | The preset writes `object-fit` itself (`html_elements.rs:354`) |
| `focusable` | `tabindex="0"` and `tabindex="-1"` | The preset maps it (`:281`) |
| `label`, `labelled-by`, `described-by`, `controls`, `expanded`, `selected`, `level`, `value-text`, `modal`, `active-descendant`, `row-count`, `col-count`, `row-index`, `col-index` | `aria-label`, `aria-labelledby`, `aria-describedby`, `aria-controls`, `aria-expanded`, `aria-selected`, `aria-level`, `aria-valuetext`, `aria-modal`, `aria-activedescendant`, `aria-rowcount`, `aria-colcount`, `aria-rowindex`, `aria-colindex` | See 1.2. `role` already is the web's name. `label-key` becomes `aria-label-key` |
| Events `press`, `release`, `double-click`, `key`, `enter`, `leave`, `drag-start`, `drag-end`, `drag-cancel` | `pointerdown`, `pointerup`, `dblclick`, `keydown`, `pointerenter`, `pointerleave`, `dragstart`, `dragend`, `dragcancel`. `click`, `change`, `submit`, `drop`, `load`, `error` stay | The `on-` prefix with a dash stays, because the value is an action name and not a script. Then `on-pointerdown`, `on-dblclick`, `on-keydown` |
| `on-hover` sends `enter` and `leave`. `on-drag` sends four events. `on-drop` sends three | One attribute per event, or keep the group attribute and say in the reflection data which events it sends | The spec's `event` lines can already say it |
| `image` | Keep `image` for the native element and `img` in the preset | `image` takes app pixels by name. That is not what `img` does |
| The text of a node comes from the `text` attribute, from the element's content, or (for `input` with the preset) from `value`. `checkbox` documents "`text`, `text-key` (or the content)" | One rule: content is the text. `text=` stays only as the bindable property | Three ways to give a node its text |
| `tooltip`, `tooltip-key` (rf-widgets); `title` with the preset | `title`, `title-key` | `docs/guide/widgets.md:138` says both exist |
| `<component props="label done:bool count:int=0 size:enum(small\|large)=small" actions="visit close">` | Keep the short form. Add child elements for tools: `<prop name="count" type="int" default="0" doc="..."/>` | A list in a string cannot carry a doc text per prop |
| `{name}` in a template is a prop, or a data path, or plain text when the name is not known (`docs/guide/components.md`, "A brace pair that does not name a prop is plain text") | A warning for `{word}` that is neither a prop nor a path | A typing error shows as literal braces in the UI |
| "Every CSS property is also an attribute" (`docs/guide/markup.md:220`). A component prop with the name of a base property is that property | Keep the shortcut. Add a guard: a type or a component may not declare a property whose name is a CSS property of the web (a fixed list in rf-core, also for properties renderfi does not have yet) | Without the guard, every CSS property that renderfi adds after 1.0 can break a widget that has an attribute of that name |
| `debug-only`, `editor-only` | Keep | Clear, and no web concept exists |

### 2.11 CSS [V]

| Today | Proposed | Notes |
|---|---|---|
| Properties that the web does not have, with plain names: `window-material`, `scroll-drag`, `font-smooth`, `row-height`, `indent`, `label-room`, `tick-room` | `-rf-window-material`, `-rf-scroll-drag`, `-rf-font-smooth`, `-rf-row-height`, ... | The web may define `row-height` one day with another meaning |
| `background-gradient-to` | Delete. `background-image: linear-gradient(..)` does it | The spec's own text says they are the same (`spec/renderfi.rfspec`, `prop background-gradient-to`) |
| `placeholder-color`, `selection-color`, `selection-background-color` as properties | Not settable by name. `::placeholder { color }` and `::selection { color; background-color }` are the public form | They exist to store what the pseudo-elements set. Mark them `internal` in the spec so that reflection and the guides hide them |
| `id`, `class`, `dir`, `disabled`, `checked`, `focusable` in the CSS property table (`docs/guide/css.md:347`) | Attributes only. A stylesheet that sets `class` or `disabled` is an error | State set from CSS makes a cycle: the rule matches because of the state it sets |
| `@media (renderfi-mode: debug)` | `@media (-rf-mode: debug)` | Same prefix rule |
| Variables that the engine sets or reads: `--press-x`, `--press-y`, `--tooltip-delay`, `--tooltip-gap`, `--popup-gap`, `--dialog-close-time`, `--toast-close-time`, `--dock-ghost-offset`, `--tree-*` (`docs/guide/skinning.md:163-180`) | `--rf-press-x`, `--rf-tooltip-delay`, ... The prefix `--rf-` is reserved | An app that defines `--popup-gap` for its own use changes the widgets |
| `--scrollbar-color`, `--scrollbar-size`, `--scrollbar-radius`, `--scrollbar-hover-size`, `--scrollbar-track-color`, ... | The web's `scrollbar-color: <thumb> <track>` and `scrollbar-width: auto \| thin \| none`. What is left: `--rf-scrollbar-radius`, `--rf-scrollbar-hover-size` | A grep finds neither web property in the engine crates |
| Theme variables of the widget stylesheets: 128 names, none with a prefix [S: `api_inventory.py css`]. `--fg` (125 uses), `--accent` (117), `--muted` (100), `--line`, `--field`, `--bg`, `--button`, `--danger`, ... | `--rf-fg`, `--rf-accent`, `--rf-bg`, ... and the web's `accent-color` for the accent | `--bg`, `--fg` and `--accent` are the names that almost every ported web page uses for itself |
| The skin's dark side is the class `dark` on the root | `color-scheme: light dark` on `:root` and `light-dark(a, b)` in the skins, with `prefers-color-scheme` | See 1.2. One mechanism |
| `var()` does not work in `style="..."`. The error is "attribute 'style': expected a color value, got string" (`docs/guide/css.md:465-473`) | Make `var()` work there, or say so: "style: var() works only in stylesheets; move 'background-color: var(--panel)' to a rule" | The guide itself explains that the message is misleading |
| "An unknown name inside `style` is reported as `unknown attribute 'style'`" (`docs/guide/markup.md:232`) | "style: unknown property 'colr'; did you mean 'color'?" | Same class of defect as item 1 |
| Lengths without a unit (`padding: 8`) | Keep, and say it in one place | A harmless extension. Web CSS with `px` works too |

### 2.12 Environment variables [S, V]

`scripts/api_inventory.py env` lists 73 variables. 17 of them are in no guide. Seven belong to one app (`RF_TERM_*`), three to the showcase (`RF_AUDIT_*`) and several to tests (`RF_FUZZ_*`, `RF_LOAD_*`, `RF_TREE_*`, `RF_SEED`, `RF_CASES`).

| Problem | Evidence | Proposed |
|---|---|---|
| Five ways to read "on" | `RF_PAINT_FLAT`: set and not `0` (`frame.rs:2698`). `RF_SHOW_FPS`: not empty and not `0` (`fps.rs:31`). `RF_D3D12_WARP`, `RF_VULKAN_VALIDATION`: exactly `1`. `RF_POINTER_LOCK`: set at all. `RF_WIN32_FIBERS`, `RF_METAL_FAST_MATH`: off only when `0` | One function in rf-util: `env::flag(name) -> Option<bool>`. `1`, `true`, `on` are true. `0`, `false`, `off` are false. Any other value is a warning that names the variable and the allowed words |
| Two names for one switch | `RF_INSPECT` and `RF_INSPECTOR` (`crates/rf-inspector/src/lib.rs:147`). `RF_COLOR_SCHEME` (rf-platform) and `RF_SCHEME` (showcase, skins) | `RF_INSPECT=0\|1\|window`. `RF_COLOR_SCHEME` only |
| Related switches with unrelated names | `RF_TOOLS`, `RF_MODE`, `RF_INSPECT`, `RF_INSPECTOR`, `RF_PROFILE`, `RF_SHOW_FPS`, `RF_SHOW_DAMAGE`, `RF_PAINT_FLAT`, `RF_MEMORY_LOG`, `RF_RENDER_LOG`, `RF_PLATFORM_LOG`, `RF_AUDIO_LOG` | `RF_LOG=render,platform,audio,memory` (one variable, a list). `RF_DEBUG=fps,damage,flat` (one variable for overlays). `RF_TOOLS=profiler,inspector` |
| The library reads a test variable in production | `RF_AUTOCLOSE_MS` in `rf_app::auto_close` (`lib.rs:1525`) and in `rfRun` (`docs/DESIGN.md` section 3) | Keep it, but list it as a test variable, and let `RunInfo { auto_close: Option<Duration> }` be the API twin |
| A variable with no API twin, or the other way round | `RF_CPU_THREADS`, `RF_CPU_CACHE_MB`, `RF_GPU_KEEP`, `RF_MAX_FPS`, `RF_SCALE` have no setter that I found [I] | Rule: every variable that changes behaviour is the default of a field of a config struct (`Config`, `AppOptions`, `RendererInfo`). The API value wins over the variable |
| App variables use the library's prefix | `RF_TERM_*` (vterm), `RF_NODES` (nodegraph), `RF_LAYOUT` (modeler), `RF_DEMO`, `RF_AUDIT_*` (showcase) | `VTERM_FONT`, `SHOWCASE_DEMO`, ... The prefix `RF_` is the library's |
| Test and build variables look like user variables | `RF_BLESS`, `RF_RECORD`, `RF_FUZZ_SEED`, `RF_SEED`, `RF_CASES`, `RF_BENCH_FULL`, `RF_GUIDE_SYNC`, `RF_CHECK_ONLY`, `RF_BUILD_VERBOSE` | `RF_TEST_BLESS`, `RF_TEST_SEED`, `RF_TEST_CASES`, `RF_BUILD_*`. One seed variable, not three |
| No single list | 17 variables are in no guide. The rest are spread over the guides | A table in the spec (`env <NAME> <kind> <default> "doc"`). rf-gen writes `docs/guide/environment.md` and a const table. `env::flag` refuses a name that is not in the table, in debug builds. `rfGetSchemaJson` carries the table, so an agent can ask for it |

### 2.13 Command line tools [V]

**rf-inspect** (`tools/rf-inspect/src/main.rs`, help text at line 10).

| Today | Proposed | Notes |
|---|---|---|
| `set-style <target> <name> <value>`, `set-rule <styleId> <name> <value>`, `edit style <target> <name> [value]`, `set <target> <name> <value>`, `edit attr <target> <name> [value]`, `set-part <part> <name> <value>` | `set <target> <name> <value> [--as style\|attr\|rule\|part] [--save]`. `--save` writes it to the file (today's `edit`) | Six commands change one value. The kind follows from the target and the name in most cases |
| `query <selector>` and `find <target>` | `find <target>`. A selector is a target already | |
| `diff`, `revert`, `edits` at the top and `edit diff`, `edit revert`, `edit undo` | Only under `edit` | Two change lists with the same verbs |
| `highlight <target>`, `unhighlight` | `highlight <target>`, `highlight off` | As `edit on\|off`, `lang off` |
| `screenshot <file.png> [target]` | `screenshot [target] -o <file>`; the format follows the ending | `rf-bundle` uses `-o`. The PNG-only name is against the shape rule |
| `--pid N`, `--app NAME`, `--json` before the command; `--level`, `--lang`, `--this-node` after it | All flags may come anywhere | |
| Targets: selector, part selector after `>>`, part id with `/`, `key=value` pairs, node id, point | Keep. This is the best part of the tool. `rf-testkit` locators should accept the same text: `Locator::parse("role=button name=Save")` | One target language for tests, the tool and agents |
| Protocol methods `DOM.getDocument`, `CSS.getMatchedStylesForNode`, `Renderfi.find`, `Editor.diff` | Keep the CDP names where CDP has the domain (`DOM`, `CSS`, `Overlay`, `Animation`, `Log`). Put the rest under one domain name, `Renderfi` | `Editor`, `Language`, `Inspector` and `Renderfi` are four domains for renderfi's own methods |

**rf-gen**: see 2.9. **rf-bundle** (`pack`, `unpack`, `list`, `keygen`, `sign`, `verify`, `-o`): consistent, no change.

## 3. Naming guide (one page)

Adopt this text as `docs/naming.md`. rf-gen checks the C part.

**Words**

1. One concept, one word, in Rust, C, markup, CSS and the guides. The word list: *node* (not element, widget or item, unless it is a native widget), *type* (not kind or class), *property* (`prop` only in markup), *action* (what the app receives), *event* (what happened: `click`), *region* (an inspector item inside a native widget), *part* (a `::part()` node), *source* (text, bytes, file or URL), *info* (a struct that goes in), *state* and *stats* (structs that come out), *config* (settings that last).
2. No bare `Source`, `Error`, `Event`, `Id` or `Result` as a public type of a crate other than the crate's one error type. Write `ImageSource`, `ChannelId`.
3. No abbreviations except: `id`, `ui`, `css`, `gpu`, `cpu`, `ime`, `rtl`, `url`, `svg`, `html`, `min`, `max`, `info`, `config`, `stats`. So `modifiers`, not `mods`. `position`, not `pos`. `column`, not `col`.
4. If the web has the concept, use the web's name and the web's values: `querySelector` semantics for `query`, `classList` verbs for classes, `minlength`, `tabindex`, `aria-*`, `object-fit`, `scrollbar-color`, pointer buttons 0, 1, 2 as on the web.
5. If the web does not have it: `-rf-name` for a CSS property or media feature, `--rf-name` for a variable the engine or a widget reads or sets, a plain name for an element or attribute.

**Verbs (the whole list)**

| Verb | Meaning | Pair |
|---|---|---|
| `create` / `destroy` | A handle or a node that the caller owns | |
| `add` / `remove` | Put a thing into a set under a name or a key | |
| `set` / `get` | One value. Rust getters have no `get_`: `ui.config()`. C getters have `Get` | |
| `configure` / `config` | Many lasting settings at once, with an info struct | |
| `load` | Read a source and make something of it | `unload` |
| `open` / `close` | A window, a popup, a dialog | |
| `show` / `dismiss` | A toast or a notice that goes away by itself | |
| `begin` / `end` | A scope. Always in pairs | |
| `enumerate` | C only: the two-call list. Every list uses it | |
| `next` | Take one item from a queue. C: `rfNext...` returns `RF_EMPTY` at the end | |
| `take` | Rust only: drain a queue into a `Vec` | |
| `request` | Ask for something that answers later with an event | |
| `is_`, `has_`, `can_` | A question with a `bool` answer. Never `&mut self` | |
| `enable` | Switch on a set of types from an optional crate | |
| `register` | Add one type | |
| `query` | Nodes by CSS selector | `by_id` for an id |

Not allowed as verbs: `use`, `put`, `make`, `do`, `handle`, `note`, `follow`, `apply` (say what it sets).

**Shape**

6. One function and an info struct, not a family. If two functions differ in one word (`_file`, `_async`, `_with`, `_of`, `_to_png`), they are one function with an enum or an option. The script lists the candidates: `python3 scripts/api_inventory.py families`.
7. More than four parameters, or two parameters of the same type in a row: an info struct.
8. An info struct has a `Default`. In Rust, optional members are `Option` and `None` keeps the value. In C, a `fields` mask says which members are set, and the bindings hide it.
9. No tuple with more than two members and no tuple of two equal types in a public signature. Use a named struct.
10. Rust: every public signature names only types that the crate exports.

**C names**

11. `rf<Verb><Object>[<Detail>]` for functions whose first parameter is `RfContext`, `RfApp` or `RfWindow`: `rfSetWindowState`, `rfLoadMarkup`.
12. `rf<Module><Verb>[<Object>]` for functions of a module. The modules are listed in the spec header: `Widget`, `Children`, `TextLayout`, `Paint`, `Access`, `Inspect`, `Tree`, `DataGrid`, `PropertyGrid`, `Dock`, `CodeEditor`, `LanguageServer`, `Undo`, `Trace`. A new module needs a line in the spec.
13. Every function returns `RfResult`, except the hot trace functions and `rfGetApiVersion`, `rfIntern`, `rfGetProcAddress`.
14. Parameters: `pName` for out pointers, struct pointers and arrays. In-strings are `name` with `nameLength`. Counts end in `Count`, byte sizes in `Size` or `Length`.
15. Struct endings: `...CreateInfo` (for `rfCreate...`), `...Info` (in), `...State`, `...Stats` (out), `...Event` (from `rfNext...`). Every struct with one of these endings has `sType`. Plain data (`RfRect`, `RfSize`, `RfField`) has none.

**Units and values**

16. Time: seconds. Rust: `Duration` for a length of time, `f64` seconds for a point on the UI clock. C: `double`, and the name ends in `Seconds`.
17. Lengths: logical pixels as `f32`. Device pixels are `u32` and the name says `pixel` or `physical`.
18. Color: Rust `Color` (straight alpha, sRGB). C `uint32_t` 0xAARRGGBB straight alpha, and the name ends in `Color`. Pixel buffers are premultiplied and are never called "color".
19. Enums, not numbers or strings, when the set is closed (`PointerButton`, `ActionEvent`). Strings when a script or markup gives the name (property names, action names, type names).

**Errors**

20. One `Error` enum per crate, with `kind()` and `Display`. Parse problems are `Vec<Diagnostic>` inside `Error::Parse`.
21. An error text names the function or the attribute, names the bad value, and says what is allowed or what is close: `unknown type 'buton'; did you mean 'button'?`. One line. No "invalid argument" without the argument.
22. A library function does not print. It returns the fact, or it queues an `Event::Diagnostic`.

**Environment variables**

23. `RF_<AREA>_<NAME>`. Flags take `1` and `0`. Lists take words with commas. Every variable is in the spec's table and is the default of a config member. `RF_TEST_*` and `RF_BUILD_*` are for tests and builds. Apps use their own prefix.

## 4. Migration order

Each step is one or a few commits. After each commit `cargo check --workspace`, `cargo run -p rf-gen -- --check` and `scripts/check_guide.sh` pass. There is no compatibility layer in the end state: where old and new names live side by side, that is only inside a step, and the last commit of the step deletes the old ones.

**Step 0. The baseline (S).** Commit `scripts/api_inventory.py` (done here). Add `rf-gen --lint` with the C rules of the naming guide in report mode. It prints the names that break the rules and does not fail yet.

**Step 1. Errors (item 1).** Change `rf_core::Error` and fix the match sites in the same commit: the compiler finds them all. Then route every C failure through `fail`. Add one test per error code that checks that `rfGetLastError` names the value. This step renames nothing, so it conflicts with nothing.

**Step 2. Names that lie (item 2).** One commit each: pointer button enum, `ChannelId`, color scheme, `region`. Each is a rename that the compiler checks, plus the spec, the bindings and the guide snippets.

**Step 3. Environment variables (item 4).** Add `rf_util::env` and the table. Move the readers to it crate by crate. Rename the variables last, in one commit with the guides.

**Step 4. CSS and markup names (items 5 and 12).** The parser accepts the new names first. Then one commit rewrites the skins, the examples, the apps and the guide snippets with a script. Then the parser drops the old names. The golden text files change in the middle commit only. Check them before the merge.

**Step 5. C renames and info structs (items 3 and 10).** One family per commit, in this order: spec, `rf-gen`, the body in rf-capi, the C, C++, Python, Swift and AngelScript examples, the guide. Start with the families that have no callers outside the examples (`rfDump`, `rfGetRelative`, `rfGetText`). Do `rfNextEvent` last, because it needs step 7. After the last family, switch `rf-gen --lint` from report to fail.

**Step 6. The binding model and Python (item 8).** First the shared model of architecture pass 5.2. Then the Python method layer. Then the scenario test for all four languages. The C++ `rf::Node` and the event iterator come with it.

**Step 7. One event stream in Rust (item 9).** Add `Event` and `ui.events()`. `events()` drains the old queues, so both work. Port rf-widgets, rf-app and the apps. Then make the `take_*` methods private and stop returning `Vec<Action>` from `input`, `activate`, `paste`, `insert_text`, `edit_command` and `set_field_html`.

**Step 8. `Ui` facets (item 11).** One facet per commit: add the facet type with the new methods, which call the existing private code. Port the callers of that group across the workspace. Delete the old public methods. Order: `images()`, `languages()`, `assets()`, `text()`, `inspect()`, then `configure`, then `load` and `render`. Each commit is mechanical and the compiler checks it. Do this step together with the split of `frame.rs` and `Ui` from architecture pass 4.3, group by group, so that each file is touched once.

**Step 9. One error type in Rust (item 7).** After step 8 the signatures are few. Change `Result<_, String>`, `Result<_, Vec<Diagnostic>>`, `Result<_, Diagnostic>`, `std::io::Result` and `rf_svg::Error` in `Ui` to `renderfi::Error`. Then rf-platform, rf-app, rf-audio.

**Step 10. Widgets, rf-app, rf-platform (items 6 and 13).** `Widgets::install` and the hook first, because every app and guide page gets shorter. Then the shared input types. Then make the rf-app helpers private. That last part needs the single app loop of architecture pass 2.1, since six apps call the helpers today.

**Step 11. Units and the small families (items 14 and 15).** `Color`, `Duration`, named structs. Then rf-image, rf-audio, rf-testkit and `rf-inspect`.

Steps 1 to 4 need nothing from each other and can run in parallel. Steps 5 and 6 share the spec, so run them one after the other. Steps 7 to 10 touch the same Rust files, so run them in order.

## 5. What will hurt at 1.0 if it stays

- **The attribute and CSS name space is shared** (2.10). Every CSS property added later can break a widget attribute. The guard is cheap now and impossible later.
- **Unprefixed variables** (2.11). After 1.0, `--accent` cannot be renamed, because every skin and every app theme uses it.
- **`Action.event: &'static str`** (`crates/renderfi/src/input.rs:134`). The set of event names is open, so a typing error in a `match` arm never fails. Give the core events an enum and keep the name for widget events, as `RfAction` does with `event` and `eventName`.
- **The 62 helper functions of rf-app** (2.3). Each one fixes a piece of the loop's inner order.
- **Platform-dependent public types** (`GpuRenderer` aliases, 2.3). A signature that changes with the OS cannot be kept stable.
- **`Ui::context_mut`** (`crates/renderfi/src/lib.rs:422`). It exposes the core's `Context`, so every internal invariant of `Ui` becomes a public promise.

## 6. Limits of this review

- I read signatures and docs, not every body. Where I say a function "does X", I read that function. Where I only saw the signature, the table gives the name and no claim about behaviour.
- The Rust counts come from a line scanner. It counts `pub fn` at indent 4 inside an inherent `impl`. It is exact for rustfmt code and it skips trait methods.
- I did not check the Swift and AngelScript bindings line by line. The contract of 2.9 is checked only against their examples.
- I did not check rf-timeline, rf-charts, rf-markdown, rf-math, rf-term, rf-http, rf-lsp or rf-app-kit. `UndoStack` has 30 public methods and deserves the same look.
- The proposed signatures are a design, not tested code. Lifetimes of the facet types and of `Load` need a compile before they are final.
- Nothing was built or run except `scripts/api_inventory.py`.
