# ABI changes

Nothing is released yet. Before 1.0 the C API and its ABI change freely:
rf-gen writes `spec/renderfi.abi` again on every change, and the version
stays 0.1.0. The manifest's checks still run: the C compiler, the Rust
compiler and the manifest must agree on every struct size, offset and enum
value.

From 1.0 on, every change of `spec/renderfi.abi` needs a new version in the
`api` line of `spec/renderfi.rfspec` and a section here (`## <version>`) that
says what changed. rf-gen refuses to write the manifest without both, and
`cargo test -p rf-gen` fails when the manifest is stale. A 1.x minor version
only adds (functions, enum values, struct types behind `pNext`); a break needs
a new major version.
