# Pinned GPUI Apple renderer

This is the Apache-2.0 `gpui_apple` crate from Zed revision
`11e4141daab052916566e2f617f128b15b5b7d1c`. Sail's Cargo patch retains the
upstream GPUI layout, font selection, and Metal rendering types while
matching Blink's default antialiased glyph-mask construction on macOS.

For SDR windows, the renderer obtains the display's ICC profile from the
AppKit window's screen and converts sRGB paint colors before compositing.
The profile fitting code is the pinned
[skcms](https://skia.googlesource.com/skia/+/747cf654ed6f864f4402e7d6eb54a6ede60141e5/modules/skcms/)
revision from Chromium 152.0.7977.169, compiled with floating-point
contraction disabled. The Metal transfer function uses the same
single-precision approximation rather than the platform's `pow`.
The transform is cached by display color space; the source palette and
the screenshot comparison are not used to construct it.

The local manifest resolves upstream workspace dependencies at that exact
revision. The checked-in `scene.h` is the upstream cbindgen output from
that revision, with SHA-256
`e67b230e380f054226475c0813100a5c924e58771440da77b048a9c5e96b84cf`.
When upgrading GPUI, update the vendored crate and regenerate this header
with the new upstream build before updating the Cargo patch and lockfile.

See [the glyph-mask verification](../../tests/migration/README.md) for the
Electron comparison and its deliberately failing stock-renderer control.
