# renderfi

A fast, retained, reflected UI engine in Rust with a stable Vulkan-style C ABI.
GPU-first; the CPU backend (fatmap) is the deterministic reference renderer.
Design and decisions: [docs/DESIGN.md](docs/DESIGN.md).

**Status: milestone 1 (foundation).** It renders headlessly to PNG with fatmap.
There are no windows, input or GPU backends yet.

![modeler mock](docs/modeler-m1.png)

## Try it

```sh
git submodule update --init
cargo test --workspace
cargo run --release -p renderfi --example modeler     # -> out/modeler.png
scripts/build_c_example.sh                            # C API demo -> out/hello_c.png
cargo run -p rf-gen                                   # regenerate from spec/renderfi.rfspec
```

## Rust

```rust
let mut ui = renderfi::Ui::new();
let root = ui.add(None, "box", "flex-direction: column; padding: 16; gap: 8; background-color: #1d1f23")?;
ui.add_text(root, "Hello renderfi", "font-size: 24; font-weight: bold")?;
ui.set_root(root)?;
ui.render_to_png("hello.png".as_ref(), 640, 360, 2.0)?;
println!("{}", ui.dump_tree());   // layout as text, for tests and AI agents
```

Other threads use `ui.remote().transaction()`. Changes are applied together
at the next frame boundary.

## C

`include/renderfi/renderfi.h` is generated from the spec. See [examples/c/hello.c](examples/c/hello.c).

```c
RfContextCreateInfo ci = { RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, NULL, RF_API_VERSION_0_1, 0, 1 };
RfContext ctx;
rfCreateContext(&ci, &ctx);
RfNode box;
rfCreateNode(ctx, rfIntern(ctx, "box", 3), &box);
```

## Layout

| path | what |
|---|---|
| `spec/renderfi.rfspec` | the API and built-in types: the single source of truth |
| `crates/rf-gen` | spec → C header, Rust FFI, reflection tables, `docs/api.json` |
| `crates/rf-core` | node tree, generational handles, reflection, threading, style resolution |
| `crates/rf-layout` | flexbox |
| `crates/rf-text` | OpenType parsing, kerning, rich-text layout, hit testing |
| `crates/rf-render` | display list + fatmap backend |
| `crates/fatmap-sys` | builds vendored fatmap with the system C compiler |
| `crates/renderfi` | Rust API: frame loop, CSS-style declarations, headless rendering |
| `crates/rf-capi` | C ABI (`librenderfi_c`), signatures checked against the spec at compile time |
| `third_party/fatmap` | git submodule |

There are no third-party Rust crates in the dependency graph.

## License

MIT. Bundled Noto fonts: SIL OFL 1.1 (`assets/fonts/OFL.txt`).
