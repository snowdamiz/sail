#!/usr/bin/env bash
set -euo pipefail

client_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
revision="$(tr -d '[:space:]' < "$client_dir/../libghostty-vt/VERSION")"
cache="${GHOSTTY_CACHE_DIR:-$HOME/.cache/t3code}"
source_dir="${GHOSTTY_SOURCE_DIR:-$cache/ghostty-${revision:0:8}}"
host_os="$(uname -s | tr '[:upper:]' '[:lower:]')"
host_arch="$(uname -m)"
case "$host_arch" in
  arm64|aarch64) zig_arch=aarch64 ;;
  x86_64) zig_arch=x86_64 ;;
  *) printf 'Unsupported architecture: %s\n' "$host_arch" >&2; exit 1 ;;
esac
out="${GHOSTTY_NATIVE_OUT:-$cache/ghostty-vt-${revision:0:8}-$host_arch-$host_os}"
mkdir -p "$cache" "$out"

ensure_zig() {
  local os="$1" directory="$2" archive
  if [[ -x "$directory/zig" ]]; then return; fi
  mkdir -p "$directory"
  archive="$(mktemp)"
  curl -fsSL "https://ziglang.org/download/0.15.2/zig-$zig_arch-$os-0.15.2.tar.xz" -o "$archive"
  tar -xJ --strip-components=1 -f "$archive" -C "$directory"
  rm "$archive"
}

if [[ ! -d "$source_dir/.git" ]]; then
  git clone --filter=blob:none --no-checkout https://github.com/ghostty-org/ghostty.git "$source_dir" >&2
fi
if [[ "$(git -C "$source_dir" rev-parse HEAD 2>/dev/null || true)" != "$revision" ]]; then
  git -C "$source_dir" fetch --depth=1 origin "$revision" >&2
  git -C "$source_dir" checkout --detach "$revision" >&2
fi
[[ "$(git -C "$source_dir" rev-parse HEAD)" == "$revision" ]]

build_args=(-Demit-lib-vt -Demit-xcframework=false -Doptimize=ReleaseFast "-Dlib-version-string=0.1.0-dev+$revision")
case "$host_os" in
  darwin)
    build_args+=("-Dtarget=$zig_arch-macos.13.0")
    # Zig 0.15.2 cannot link its own runner against the macOS 27 SDK's arm64e-only stubs.
    if [[ "$(sw_vers -productVersion | cut -d. -f1)" -ge 27 && -z "${GHOSTTY_ZIG:-}" ]]; then
      linux_zig="$cache/zig-0.15.2-linux-$zig_arch"
      ensure_zig linux "$linux_zig"
      linux_cache="$cache/ghostty-zig-cache-linux"
      mkdir -p "$linux_cache"
      docker_arch=amd64
      if [[ "$zig_arch" == aarch64 ]]; then docker_arch=arm64; fi
      docker run --rm --platform "linux/$docker_arch" \
        -v "$source_dir:/src" -v "$linux_zig:/zig:ro" -v "$out:/out" \
        -v "$linux_cache:/zig-cache" -v /etc/ssl/cert.pem:/etc/ssl/certs/ca-certificates.crt:ro \
        -e ZIG_GLOBAL_CACHE_DIR=/zig-cache -w /src debian:bookworm-slim \
        /zig/zig build "${build_args[@]}" -p /out >&2
    else
      zig_dir="$cache/zig-0.15.2"
      if [[ -z "${GHOSTTY_ZIG:-}" ]]; then ensure_zig macos "$zig_dir"; fi
      (cd "$source_dir" && "${GHOSTTY_ZIG:-$zig_dir/zig}" build "${build_args[@]}" -p "$out") >&2
    fi
    ;;
  linux)
    zig_dir="$cache/zig-0.15.2"
    if [[ -z "${GHOSTTY_ZIG:-}" ]]; then ensure_zig linux "$zig_dir"; fi
    (cd "$source_dir" && "${GHOSTTY_ZIG:-$zig_dir/zig}" build "${build_args[@]}" -p "$out") >&2
    ;;
  *) printf 'Unsupported operating system: %s\n' "$host_os" >&2; exit 1 ;;
esac

test -f "$out/lib/libghostty-vt.a"
printf '%s\n' "$out/lib"
