# Pinned GPUI Apple renderer

This is the Apache-2.0 `gpui_apple` crate from Zed revision
`11e4141daab052916566e2f617f128b15b5b7d1c`. Sail's Cargo patch retains the
upstream GPUI layout, font selection, and Metal rendering types while
matching Blink's default antialiased glyph-mask construction on macOS.

The local manifest resolves upstream workspace dependencies at that exact
revision. The checked-in `scene.h` is the upstream cbindgen output from
that revision, with SHA-256
`e67b230e380f054226475c0813100a5c924e58771440da77b048a9c5e96b84cf`.
When upgrading GPUI, update the vendored crate and regenerate this header
with the new upstream build before updating the Cargo patch and lockfile.

See [the glyph-mask verification](../../tests/migration/README.md) for the
Electron comparison and its deliberately failing stock-renderer control.
