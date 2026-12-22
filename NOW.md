# Current work: Native macOS and Linux ports

- **Goal:** Ship pure native Flyweight apps for Windows (C# + WPF), macOS (Swift + AppKit), and Linux (Rust + GTK4) under one repo, locked in step by `spec/contracts.json`.
- **Branch:** `main` (tagged `pre-multiplatform` at `59ca224` before this work; `v1.2.0-alpha.1` on initial multiplatform push).
- **Done:**
  - Shared contract spec (`spec/contracts.json`, `spec/UI.md`) passing on all 3 platforms in GitHub Actions CI (`ci.yml`, run `46178700083` all green):
    - Windows: `FlyweightSetup.exe` — 232 KB (6/6 contract tests)
    - macOS: `Flyweight-macOS.zip` — 293 KB (698 KB arm64 binary, ad-hoc signed, 9/9 tests)
    - Linux: `flyweight-linux-x86_64.tar.gz` — 393 KB (790 KB binary, 8/8 tests)
  - Added `.github/workflows/release.yml` to build all 3 platforms and publish GitHub Releases with `SHA256SUMS.txt` on `v*` tags.
  - Updated `docs/` website (`getflyweight.com`) and `README.md` with OS-detected download button + direct Windows/Mac/Linux links pointing to `releases/latest/download/...` (not deployed to Cloudflare yet).
  - Updated built-in level cards, card captions (including `, no audio`), summary emphasis, and right-click menu labels across Windows, macOS, and Linux so customized built-in levels clearly show their actual settings (`· custom`).
- **Next:**
  - Test `macos/` interactively on MacBook: drag trim handles & 4x crop zoom, CoreAudio lip-sync, Finder Quick Actions, and VMAF-calibrate `Presets.videoToolboxQuality`.
  - Test `linux/` interactively on Linux desktop (X11/Wayland, VA-API/NVENC, Dolphin/Nautilus menus).
  - Tag `v1.2.0` to publish all 3 assets to GitHub Releases, then deploy the updated website with `npx wrangler deploy`.
- **Open questions:**
  - macOS universal binary (`--arch arm64 --arch x86_64`) vs. Apple Silicon only; Apple notarization vs. unsigned Homebrew cask.
  - Linux packaging after testing: tarball vs. `.deb` / AppImage / Flatpak.
