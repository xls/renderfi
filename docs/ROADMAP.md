# renderfi roadmap and backlog

The goal: rich desktop and mobile apps (an Electron replacement) that start
faster, use less memory and draw faster than a browser engine, written in
markup + CSS + native code, with bindings for any language.

Status legend: **done**, **in progress** (an agent or branch is on it),
**planned** (next), **later**.

## 1. Platforms and GPU backends

| Item | Status |
|---|---|
| Linux: Wayland, X11, headless; Vulkan; CPU (fatmap) | done |
| Windows: Win32 platform layer, D3D12 backend | in progress (user tests on Windows) |
| macOS: AppKit platform layer, Metal backend | in progress (user tests on a Mac) |
| iOS: UIKit platform layer on the Metal backend | later |
| Android: NativeActivity/GameActivity, Vulkan (GLES fallback) | later |
| Static and dynamic linking of every system library (`rf-syslib`) | in progress |
| OS drag and drop, multiple windows, popup windows, clipboard formats | in progress |
| System appearance (dark/light, accent, reduced motion, high contrast) | in progress |
| File open/save dialogs (xdg-desktop-portal, IFileDialog, NSOpenPanel): `rf-services` | done on Linux; Windows and macOS type-checked |
| Notifications (`rf-services`) | done on Linux; Windows balloons and macOS type-checked; Windows toasts later |
| Tray / status icon, badges | planned |
| Single instance, deep links / URL schemes, file associations, open URLs (`rf-services`) | done on Linux; Windows and macOS type-checked; macOS `openURLs:` needs the AppKit platform layer |
| Printing (portal, Win32 print, NSPrintOperation) | later |
| Power, battery, network state, idle/lock events | later |
| Screen-reader bridges: AT-SPI (Linux) | done |
| Pointer lock with relative motion (`set_pointer_lock`, `PointerDelta`, `PointerLockChanged`): Wayland, X11, Windows, macOS, headless | done on Linux; Windows and macOS type-checked |
| Pinch events (`Event::Pinch`) on Linux: Wayland pointer gestures, X11 XInput2 gestures (macOS sends them) | planned (open gap) |
| Number pad keys without NumLock: the modeler's number pad views (1, 3, 5, 7, `.`) need NumLock on | planned (open gap) |
| Screen-reader bridges: UI Automation (Windows), NSAccessibility (macOS) | planned |

## 2. Rendering and text

| Item | Status |
|---|---|
| Crisp text: hinting, gamma, LCD subpixel, `font-smooth`, `text-rendering` | done |
| Colour emoji, grapheme clusters, system font index and fallback | in progress |
| Right-to-left and bidirectional text (UAX #9), Arabic/Hebrew shaping, `direction` and `dir="rtl"` mirroring | done (DESIGN.md §5.4). Later: Arabic fonts that need multiple and contextual substitution (the newer Noto Sans Arabic, Naskh, Kufi), Nastaliq, visual caret movement |
| Math typesetting (`rf-math`): MathML Core and a TeX subset, OpenType MATH layout, inline and display, in Markdown | done |
| Complex shaping for Indic scripts (GSUB/GPOS beyond Latin) | later |
| Variable fonts (fvar/gvar), font features in CSS (`font-feature-settings`) | later |
| Effect layers: correct group opacity, CSS `filter`, `backdrop-filter` (glass), masks, blend modes | planned (after the current shader work) |
| CSS 3D transforms: `perspective`, `rotateX/Y`, `translateZ`, `matrix3d`; plus `matrix` and skew | planned (with effect layers) |
| Transparent windows and OS materials (Mica/Acrylic, macOS vibrancy, Wayland/KDE blur) | planned (with effect layers) |
| `clip-path`, borders per side, `outline`, dashed borders | planned |
| Incremental layout and style reuse | in progress |
| Scroll physics: kinetic scrolling, overscroll, scroll snapping, smooth scroll | done (X11 smooth scrolling through XInput2, and gliding inside native widgets: later) |
| Video playback (OS decoders: VA-API/GStreamer via syslib, Media Foundation, AVFoundation) | later |
| Audio output (PipeWire/ALSA, WASAPI, CoreAudio) | later |
| PDF viewing (render pages to images) | later |
| 3D draw styles in `Scene3d` (shades, lines, points, cull, depth, bias, outline) on the CPU, Vulkan, D3D12 and Metal | done (D3D12 and Metal type-checked) |
| `Camera::project`, `unproject`, `ray`, `world_per_pixel`; `Anchor3d` (a UI node at a 3D point) | done |
| One-sample scenes (`Scene3d::samples`) and reading target pixels back without waiting (`request_target_pixels`, `take_target_pixels`) | done on Vulkan |
| Base color textures in `Scene3d` (`draw_textured`) | done on the CPU and Vulkan |
| Textures and target pixel readback on D3D12 and Metal | planned (open gap: nobody could run the code) |

## 3. Widgets and app framework

| Item | Status |
|---|---|
| Widget pack 1, docking, tree-view, timeline, native widgets | done |
| Widget registration gaps: child layout, composite trait, C text layout, nested lists, Python widget | in progress |
| Tree-view row templates and columns | in progress |
| Property grid and data grid | in progress |
| Widget pack 2a: toolbar, tabs, accordion, radio, segmented, progress, spinner, breadcrumbs, search/password fields | in progress |
| Widget pack 2b: dialogs, focus scopes, toasts, combo box, date/time pickers | in progress |
| Undo/redo, form validation, locale number/date formatting | in progress |
| Assets: bundles, includes, hot reload, async network loading | in progress |
| Rich text editor (styled spans, lists, links, embeds) | planned |
| Native widgets can transform and fade the children they place (`Children::place_with`); `<carousel>` widget and a custom-carousel guide example | planned (with effect layers) |
| Code editor (syntax highlighting, gutters, folding, multi-cursor, minimap, find, editor services): `rf_widgets::code`, `rf-syntax` | done |
| Markdown viewer | planned |
| Charts (line, bar, area, scatter, pie on canvas; large data downsampling) | planned |
| Spell checking (Hunspell via syslib, Windows spell checker, NSSpellChecker) | later |
| Virtual keyboard support on touch screens; touch gestures (pinch, pan, long press) | later |
| The modeler (`apps/modeler`) as a working 3D modeler in app code: mesh crate, `<viewport-3d>` widget, shading modes, picking (CPU, and hover on the GPU), gizmo, edit tools, OBJ and glTF import, keyframes, undo by snapshot; guide page `custom-widgets-modeler.md` | done |
| Modeler: glTF export (Export writes OBJ only) | planned (open gap) |

## 4. Tools

| Item | Status |
|---|---|
| Profiler (rf-trace, rf-profiler, GPU lane) | done |
| Real-time inspector / devtools (elements, styles, box model, accessibility) | planned (DESIGN.md milestone 8) |
| UI test driver (query by role/text/selector, click/type/drag, wait-for, screenshots) | planned |
| App packaging: AppImage/Flatpak, MSI/MSIX, .app/.dmg; code signing notes | later |
| Crash reporting (minidumps), auto-update | later |
| Memory profiler (allocation counters per subsystem) | later |

## 5. Scripting (planned, not started on purpose)

See [scripting.md](scripting.md). No script language is added yet; the API
and the generated bindings must make adding one a pure extension.

## 6. Speed targets (to measure and keep in CI)

- Cold start to first frame: under 50 ms for a modeler-sized app.
- Idle: zero CPU and GPU work.
- Hover, click, scroll: under 0.2 ms of UI work in typical apps.
- Typing in big documents and terminals: cost proportional to the change.
- Memory: a hello-world window under 30 MB resident.
- Binary: a hello-world app under 10 MB with fonts.
