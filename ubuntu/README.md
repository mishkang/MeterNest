# MeterNest for Ubuntu

Ubuntu 24.04 LTS and 26.04 LTS use the separate application in this directory. It shares MeterNest's quota and public feed renderer, Codex JSON-RPC client and public feed parsing. GTK 3 and WebKitGTK host the windows. The Ubuntu settings window uses one content height across its three pages.

## Build the Debian package

Use Ubuntu 24.04 for the build baseline. Install the GTK 3 and WebKitGTK 4.1 development packages, a recent stable Rust toolchain with its WebAssembly target, and the wasm-bindgen CLI pinned by the shared frontend.

```sh
sudo apt install build-essential pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev
rustup target add wasm32-unknown-unknown
cargo install --version 0.2.130 --locked wasm-bindgen-cli
./ubuntu/package.sh
```

The script produces a package for the current Ubuntu architecture and uses the version in the macOS/Windows manifest. Run it on an amd64 Ubuntu host to create an amd64 installer, then install it with `sudo apt install ./release/MeterNest_<version>_amd64.deb`.

## Desktop and data sources

GNOME AppIndicator provides the top-bar M icon, the optional quota percentage and the context menu. The click opens the shared quota view. Wayland places the application window. A popup anchored directly to the status icon would need additional GNOME Shell integration. You can also open the app from Ubuntu's application launcher and open settings from the title bar or with Ctrl+,.

The Codex account query uses the existing signed-in CLI. It looks for the desktop-bundled binary and the CLI in PATH and common user locations. For an alternate installation, set `METERNEST_CODEX_BIN` to the full executable path before starting the app. The public feed refreshes independently and caches only public records under the XDG cache directory.
