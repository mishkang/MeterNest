#!/bin/sh
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
linux="$root/ubuntu"
version=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' "$root/app/Cargo.toml" | head -n 1)
target_dir="${CARGO_TARGET_DIR:-$linux/target}"
output_dir="${METERNEST_RELEASE_DIR:-$root/release}"
case "${CARGO_BUILD_TARGET:-}" in
    '') arch=$(dpkg --print-architecture); binary_dir="$target_dir/release" ;;
    x86_64-unknown-linux-gnu) arch=amd64; binary_dir="$target_dir/$CARGO_BUILD_TARGET/release" ;;
    aarch64-unknown-linux-gnu) arch=arm64; binary_dir="$target_dir/$CARGO_BUILD_TARGET/release" ;;
    *) printf '%s\n' "Unsupported Debian build target: $CARGO_BUILD_TARGET" >&2; exit 1 ;;
esac
if [ "${METERNEST_REUSE_UI:-0}" != 1 ]; then
    cargo build --locked --manifest-path "$root/Cargo.toml" --target-dir "$target_dir" \
        --profile wasm-release -p meternest-ui --target wasm32-unknown-unknown
    wasm-bindgen --target web --no-typescript --out-dir "$linux/runtime" --out-name meternest_ui \
        "$target_dir/wasm32-unknown-unknown/wasm-release/meternest_ui.wasm"
fi
METERNEST_VERSION="$version" cargo build --locked --manifest-path "$linux/Cargo.toml" \
    --target-dir "$target_dir" --release
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
install -Dm755 "$binary_dir/meternest-ubuntu" "$stage/usr/bin/meternest"
install -Dm644 "$root/app/icons/icon.png" "$stage/usr/share/icons/hicolor/512x512/apps/meternest.png"
install -Dm644 "$linux/com.meternest.desktop.desktop" "$stage/usr/share/applications/com.meternest.desktop.desktop"
mkdir -p "$stage/DEBIAN" "$output_dir"
cat > "$stage/DEBIAN/control" <<CONTROL
Package: meternest
Version: $version
Architecture: $arch
Section: utils
Priority: optional
Maintainer: MeterNest
Depends: libgtk-3-0t64, libwebkit2gtk-4.1-0, ca-certificates
Recommends: gnome-shell-extension-appindicator
Description: Codex quota and public quota news for Ubuntu
 MeterNest shows quota for your locally signed-in Codex account and
 public quota updates from Codex Reset FM.
CONTROL
dpkg-deb --root-owner-group --build "$stage" "$output_dir/MeterNest_${version}_${arch}.deb"
