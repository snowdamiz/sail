#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"
target_dir="${CARGO_TARGET_DIR:-"$PWD/target"}"
out_dir="${1:-"$target_dir/preview"}"
bindgen="${WASM_BINDGEN:-wasm-bindgen}"
locked_version="$(awk '/^name = "wasm-bindgen"$/ { getline; gsub(/"/, "", $3); print $3; exit }' Cargo.lock)"
if [[ "$("$bindgen" --version)" != "wasm-bindgen $locked_version" ]]; then
  echo "Install wasm-bindgen-cli $locked_version or point WASM_BINDGEN to its executable." >&2
  exit 1
fi

release_version="${APP_VERSION:-${SAIL_RELEASE_VERSION:-$(awk -F '"' '/^version[[:space:]]*=/ { print $2; exit }' Cargo.toml)}}"
source_sha="${SOURCE_SHA:-}"

if [[ ! "$release_version" =~ ^[0-9A-Za-z._+-]+$ ]]; then
  echo "Invalid release_version for GPUI WASM build: $release_version" >&2
  exit 1
fi
if [[ -n "$source_sha" && ! "$source_sha" =~ ^[0-9a-f]{40}$ ]]; then
  echo "Invalid SOURCE_SHA for GPUI WASM build (expected 40-char lowercase hex): $source_sha" >&2
  exit 1
fi

mkdir -p "$out_dir"
SAIL_RELEASE_VERSION="$release_version" CARGO_TARGET_DIR="$target_dir" cargo build --locked --release --lib --target wasm32-unknown-unknown
"$bindgen" --target web --no-typescript --out-dir "$out_dir" \
  "$target_dir/wasm32-unknown-unknown/release/sail_client.wasm"
cp web/index.html web/boot.js "$out_dir/"
printf '{"releaseVersion":"%s","sourceSha":"%s"}\n' "$release_version" "$source_sha" > "$out_dir/boot-meta.json"
