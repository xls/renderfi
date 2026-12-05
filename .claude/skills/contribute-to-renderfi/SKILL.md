---
name: contribute-to-renderfi
description: The rules of the renderfi repository and the checks to run before a merge. Use when you change renderfi itself (a crate, the spec, a shader, a script, the docs), before you commit, and before you merge a branch.
---

# Contribute to renderfi

The purpose of renderfi: AI agents port HTML/CSS (React) web apps to native apps. So parity with modern CSS and a guide that is true come first. The decisions are in `docs/DESIGN.md`, the state is in `docs/ROADMAP.md`.

## The rules

1. **Simple English everywhere**: docs, comments, commit messages, error texts. Short sentences, one meaning per word, no marketing words.
2. **Spec first, then rf-gen.** A change of the C API starts in `spec/renderfi.rfspec`. Then `cargo run -p rf-gen` writes the header, the bindings and the tables. Never edit a generated file (the skill `add-language-binding`).
3. **Lean core.** A new feature goes into an optional crate, a Cargo feature or an example. Only small mechanisms that cost nothing when not used go into the core.
4. **Building blocks before widgets.** First ask which general mechanism is missing (a property, an event, a layout hook). Add that. Then build the widget on it, outside the core.
5. **The API shape: one function and an info struct with enums.** No family of functions per format or kind (`rfLoadPng`, `rfLoadJpeg`, ...). Bindings fill `sType` and the lengths.
6. **Modern HTML and CSS only.** No legacy: no table layout, no floats, no quirks. Legacy elements map to Grid and Flex in the HTML preset. A legacy feature is `not planned: legacy` in `docs/parity.md`.
7. **Performance first, then simplicity.** Code that runs per frame must skip invisible subtrees: a hidden, clipped or off-screen part of the tree costs nothing. An idle app does no work.
8. **No dependencies from crates.io in the library.** System libraries are loaded at run time through `rf-syslib`. The benchmarks against other toolkits (`bench/egui`, `bench/slint`) are outside the workspace.
9. **No duplicate code.** Look for the helper before you write one. Share code between the GPU backends in `rf-render`.
10. **Every applicable script has twins.** A script in `scripts` that a Windows user needs has a `.ps1` and a `.cmd` twin that do the same (`scripts/bootstrap.sh`, `scripts/bootstrap.ps1`, `scripts/bootstrap.cmd`). When you add or change such a script, add or change the twins.
11. **Nothing is released yet.** APIs change freely: no version bumps, no ABI notes, no compatibility shims before 1.0.
12. **The guide is tested.** Every code block in `docs/guide`, in the skills, in `README.md` and in `docs/parity.md` comes from a real file or is loaded by a test. When you add a type or a property, the guide test fails until it is documented.
13. **Goldens are text and a hash.** Never commit a PNG or other big data. Never write goldens new without a review (the skill `test-and-debug`). The one kind of picture that is allowed in git is a picture of `README.md` in `docs/images/`: WebP, below about 250 KB each and about 1.2 MB for all of them. Render it on the GPU, headless, from a real app.
14. **Commits**: one per milestone, a message that says what changed and why, no co-author lines and no tool attribution.
15. **Agents do not touch the desktop**: no windows, no window control, no synthetic input, no real clipboard. Kill only processes you started, by id.

## Where things go

| change | where | also |
|---|---|---|
| a C function, a struct, an enum | `spec/renderfi.rfspec`, then `crates/rf-capi` | run rf-gen; [c-and-bindings.md](../../../docs/guide/c-and-bindings.md) |
| a node type or a property | the `type` part of the spec, then the core | [markup.md](../../../docs/guide/markup.md) or [css.md](../../../docs/guide/css.md); a row in `docs/parity.md` for a CSS property |
| a CSS feature | `crates/rf-markup` (parsing), `crates/rf-core` (style), `crates/rf-layout` | a case in `crates/renderfi/tests/css_parity.rs`; the row in `docs/parity.md`; the WPT pages that pass now come out of `crates/renderfi/tests/wpt/expected-failures.txt` |
| a widget | `crates/rf-widgets` behind a feature, or a crate of its own | [widgets.md](../../../docs/guide/widgets.md), the skins in `crates/rf-widgets/skins` |
| a shader | `shaders`, then `scripts/compile_shaders.sh` and `cargo run -p rf-shadergen` | the HLSL, MSL and WGSL shaders are generated |
| a platform backend | `crates/rf-platform/src/backend` | the page in `docs/platforms` |
| an environment variable | the table `VARS` in `crates/rf-util/src/env.rs` | [environment.md](../../../docs/guide/environment.md) is made from it |
| a plugin, a provider | `examples/plugins` (a plugin), `crates/rf-capi/src/providers.rs` (a kind of provider) | [plugins.md](../../../docs/guide/plugins.md), the skill `write-a-plugin` |
| a skill | `.claude/skills` | the list in `CLAUDE.md` |

## The checks before a merge

Run them from the root, in this order. All must pass.

```sh
cargo run -p rf-gen -- --check                                # no generated file is stale
cargo run -p rf-shadergen -- --check                          # no generated shader is stale
cargo test --release --workspace                              # all tests, headless
cargo clippy --workspace --all-targets -- -D warnings         # no warnings
scripts/check-apple.sh clippy                                 # the macOS code, type-checked
scripts/check_windows.sh clippy                               # the Windows code, type-checked
scripts/check_web.sh clippy -- -D warnings                    # the web build, type-checked
scripts/check_android.sh clippy                               # the Android code, type-checked
scripts/check_guide.sh                                        # the C, C++ and Python code of the guide
scripts/build_angelscript_example.sh                          # the script host and its headless test
scripts/build_plugin_example.sh                               # the example plugins static and dynamic, and their app
scripts/check_templates.sh                                    # templates/app and templates/plugin, outside the workspace
scripts/check_features.sh size                                # feature combinations, and the size limits
scripts/check_warnings.sh                                     # every build with warnings as errors, C and C++ too
```

| check | what it finds |
|---|---|
| `rf-gen -- --check` | a spec change without new outputs, or an output edited by hand |
| `rf-shadergen -- --check` | a change of the GLSL UI shaders without the generated HLSL, MSL and WGSL |
| the workspace tests | they include the guide test (`cargo test --release -p renderfi --test guide`): the guide, the skills and the parity matrix |
| `scripts/check_templates.sh` | the templates (own `Cargo.lock`, not in the workspace) no longer build or pass their tests after an API change. They are the start of users' own repositories: keep them working |
| clippy with `-D warnings` | on Linux, and through the three check scripts for macOS, Windows and the web. The scripts need the Rust targets; `scripts/check_web.sh` skips with success when the target is not there |
| `scripts/check_features.sh size` | a `cfg(feature)` that does not build alone, and a slim build over its size limit ([slim-builds.md](../../../docs/guide/slim-builds.md)) |
| `scripts/check_warnings.sh` | any warning: rustc and rustdoc with `-D warnings` (debug and release, all targets, the feature combinations, the other systems, the templates, `examples/ssh-client`), cargo's own warnings (two targets with one name), `cargo:warning` of build scripts, and the C and C++ code with `-Wall -Wextra -Werror` (`CC=clang CXX=clang++` checks it as a Mac compiles it). Zero warnings is the rule: fix the cause; an `allow` is for one item, with a one-line reason |

After a change of an example that the guide or a skill shows:

```sh
RF_GUIDE_SYNC=1 cargo test --release -p renderfi --test guide    # copy the regions into the pages
```

Then read the difference of the pages before you commit.

## Before you say that work is done

- The merge target is merged into your branch, and the checks ran after that merge.
- No PNG and no big file is in the commit (only the README pictures in `docs/images/`, see rule 13).
- New behavior has a test. A fixed bug has a test that failed before the fix.
- A change to a hot path has numbers from a bench, before and after.
- The docs say what the code does now. Search the guide for the old behavior.
- Missing twins and other rule breaks that you found but did not fix are in your report.
