---
name: add-language-binding
description: Add or change a language binding of renderfi's C API as an rf-gen emitter that reads the shared spec model. Use when you add a language (for example C#, Go, Zig, JavaScript), change spec/renderfi.rfspec or its binding marks, or when rf-gen --check or a coverage test fails.
---

# Add a language binding

Every binding is generated from one file, `spec/renderfi.rfspec`, by `crates/rf-gen`. The rule is **spec first, then rf-gen**: never edit a generated file, and never write glue by hand per function.

Read first: "Binding rules" and "Binding marks in the spec" in [c-and-bindings.md](../../../docs/guide/c-and-bindings.md#binding-marks-in-the-spec), and "The shared model" in [scripting.md](../../../docs/guide/scripting.md#the-shared-model).

## What rf-gen writes today

| output | emitter |
|---|---|
| `include/renderfi/renderfi.h` | `crates/rf-gen/src/emit_c.rs` |
| `include/renderfi/renderfi.hpp` | `crates/rf-gen/src/emit_cpp.rs` |
| `bindings/python/renderfi.py` | `crates/rf-gen/src/emit_python.rs` |
| `examples/swift/Sources/RenderFi/RenderFi.swift` | `crates/rf-gen/src/emit_swift.rs` |
| `bindings/angelscript/renderfi_as.h`, `bindings/angelscript/renderfi_as.cpp`, `bindings/angelscript/as.predefined` | `crates/rf-gen/src/emit_angelscript.rs` |
| `crates/rf-capi/src/generated.rs`, `crates/rf-core/src/builtin.rs` | `crates/rf-gen/src/emit_rust.rs` |
| `docs/api.json` | `crates/rf-gen/src/emit_json.rs` |
| `spec/renderfi.abi`, `crates/rf-capi/tests/abi_check.c` | `crates/rf-gen/src/abi.rs` |

The list in code is `outputs()` in `crates/rf-gen/src/main.rs`.

## Steps

1. **Read the model**, not the raw spec: `crates/rf-gen/src/model.rs`.
   - `PRIMS` is the one table of C primitives with their names per language. Add a column for your language.
   - `Model::ty(name)` says what a type is: a primitive, an enum, flags, a handle (with `own=` and `destroy=`), a struct, a callback.
   - `Model::args(f)` gives every parameter its shape: a string and its length, an array and its count, a struct, a callback and its user data, a string given back, one value given back, the two-call idiom. Lengths, counts and user data are `Partner`s: the glue fills them, the user never sees them.
   - `Model::fields(s)` does the same for struct fields.
2. **Write `emit_<language>.rs`** in `crates/rf-gen/src` with a `generate(spec)` that returns the files. Walk `Model::args(f)` and decide for each shape what the language makes of it.
3. **Use the marks for what they say.** See [marks.md](marks.md).
   - **Sort the functions into objects by their group**, not by their first parameter. `Model::members(path)` gives the methods of a group with their names and how each passes its receiver (`Recv`: the handle, the context and a node, node 0 for an `also=` function, none). `Model::children(path)` gives the parts. The group `ui` is the context class, `node` a class of a node handle and its context, a part (`ui.styles`, `node.tree`) a view that holds only the handles, a group without a handle a namespace. See [Objects](../../../docs/guide/c-and-bindings.md#objects).
4. **Keep a skip list with reasons**, and a coverage test like `every_function_is_bound_or_skipped` in `crates/rf-gen/src/emit_angelscript.rs`: a spec function that is neither bound, nor left out by a rule on its marks, nor on the skip list fails the test.
5. **Add the files to `outputs()`** in `crates/rf-gen/src/main.rs`, so `--check` covers them.
6. **Add the language to `crates/rf-gen/src/snapshots.rs`**: it shows what each emitter writes for a small spec that uses every mark.
7. **Write an example that runs headless** and add it to a script that CI can run, like `scripts/check_guide.sh` does for C, C++ and Python. Every applicable script also needs a `.ps1` and a `.cmd` twin.
8. **Document it** in [c-and-bindings.md](../../../docs/guide/c-and-bindings.md) with code from the example (`// from: path#region`).

## The API shape that every binding must give

- One function with an info struct and enums, not a family of functions per format or kind. The binding fills `sType` and every length.
- A struct with `sType` and `pNext` is built with keyword arguments or designated fields. Fields left out are zero.
- A string parameter is the language's string. The binding passes the pointer and the length.
- An owned handle (`own=caller destroy=fn`) is freed by the language's own tool: a destructor, `deinit`, a context manager.
- A negative `RfResult` is the language's error with the text of `rfGetLastError`. Positive codes (`RF_QUEUED`, `RF_EMPTY`, `RF_INCOMPLETE`) are not errors.
- Functions of optional parts have a `feature=` tag. A slim library leaves them out, and the binding must cope (`rfGetFeatures`).

## The checks

```sh
cargo run -p rf-gen                # write every output new
cargo run -p rf-gen -- --check     # fails when an output is stale (CI runs this)
cargo test -p rf-gen               # marks, model shapes, snapshots, coverage, the outputs are current
scripts/check_guide.sh             # builds and runs the C, C++ and Python guide code
```

| check | where | what it stops |
|---|---|---|
| the marks | `crates/rf-gen/src/marks.rs` | a spec where a mark is missing or does not fit. The error names the function, the parameter and the mark to add |
| the binding rules | the parser, `crates/rf-gen/src/spec.rs` | the spec language has no way to write unions, varargs, bitfields or structs by value; a line that does not fit is an error with its line number |
| the feature tags | `crates/rf-gen/src/main.rs` | a `feature=` name that is no Cargo feature of rf-capi or has no bit in `RfFeatureFlags` |
| the outputs are current | the test `outputs_are_current` in `crates/rf-gen/src/main.rs` | a generated file that was edited by hand or not written new |
| coverage | `every_function_is_bound_or_skipped` (AngelScript), `every_function_of_an_object_is_a_method_or_raw` (Python) | a new function that a binding silently does not have |
| the groups | `crates/rf-gen/src/marks.rs` (`check_groups`, `require_groups`), the test `every_function_has_a_group_and_the_guide_lists_them` | a function without a group, a group that is too large, two methods of one name, a group that the guide does not list |
| the ABI | `spec/renderfi.abi`, `crates/rf-capi/tests/abi_check.c` | a layout that differs between C and Rust |
| MSVC enums | `generated_cpp_casts_wide_constants` in `crates/rf-gen/src/msvc.rs` | generated C++ that uses an enum constant over `INT32_MAX` without a cast. MSVC and clang-cl make it a negative `int`, and a brace list does not compile. Cast it: `RfFeatureFlags(RF_FEATURE_CONTENTEDITABLE_BIT)` |

Nothing is released yet. The API and the ABI change freely: no version bumps, no ABI notes and no compatibility shims before 1.0.

## Rules

- Change the spec, run rf-gen, commit the spec and the outputs together.
- When an emitter must guess (from a name or a doc text), stop: add a mark to the spec and a check to `crates/rf-gen/src/marks.rs` instead.
- An emitter has no table per function. A new function in the spec reaches every language after `cargo run -p rf-gen`.
- Every function of the spec has `group=<path>`; a new group has a `group` line with its doc and words. Keep a group at about 10 to 25 methods (rf-gen refuses more than 30), and give a method `as=<name>` when the rule gives a poor name or a keyword of a language. Add a new group to the table in [c-and-bindings.md](../../../docs/guide/c-and-bindings.md#objects): a test checks that it is there.
- No dependencies from crates.io, in rf-gen and in the library.
