# Vendored crates

## `mlua` 0.11.6

The published crate, MIT-licensed (`mlua/LICENSE`), with one change in
`src/luau/heap_dump.rs`: `HeapDump::new` answers `None` on
`wasm32-unknown-unknown`. There the `libc` crate declares no stdio, so the heap
dump's `tmpfile`/`fread` calls do not compile. The imports only the dump uses,
and `src/luau/json.rs`'s parser, are allowed unused there. 0.12.2 has the same
calls.

Only the browser player's workspace builds this copy (its `[patch.crates-io]`);
the app builds the published crate. When `mastik-vm`'s pin moves, take the new
version's source from crates.io and apply the same change. Delete this copy once
upstream gates the heap dump on a target with stdio.

## `wgpu` 30.0.2

The published crate, MIT/Apache-licensed (`wgpu/LICENSE.MIT`,
`wgpu/LICENSE.APACHE`), with one change in `src/backend/webgpu.rs`: the four
closures the WebGPU backend hands to JavaScript (a promise's two callbacks, the
device-lost callback, the uncaptured-error handler) are built with wasm-bindgen's
`once_assert_unwind_safe`/`wrap_assert_unwind_safe` instead of `once`/`wrap`.
From 0.2.126 wasm-bindgen asks a closure to be `UnwindSafe` under `panic=unwind`,
which the player is built with, and these capture an `Rc<RefCell<…>>` and boxed
callbacks that are not. 31.0.0 has the same closures.

Only the browser player's workspace builds this copy; the app builds the
published crate. When the workspace's `wgpu` pin moves, take the new version's
source from crates.io and apply the same change. Delete this copy once upstream
builds those closures unwind-safe.
