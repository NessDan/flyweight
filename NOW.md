# Current work: Native macOS and Linux ports

- **Goal:** Ship pure native Flyweight apps for Windows (C# + WPF), macOS (Swift + AppKit), and Linux (Rust + GTK4) under one repo, locked in step by a shared contract test suite.
- **Branch:** `main` (tagged `pre-multiplatform` before this work and `v1.2.0-alpha.1` on the initial multiplatform commit).
- **Done:**
  - Added `spec/contracts.json` and `spec/UI.md` capturing exact presets, `ffprobe` parsing, `CommandBuilder` args, trim/crop math, formatting, and UI rules.
  - Added `tests/Flyweight.Tests/ContractSpecTests.cs` (6/6 passing on Windows; Windows binary untouched).
  - Added `.github/workflows/ci.yml` to build and test Windows, macOS (`macos-latest`), and Linux (`ubuntu-latest`).
  - Built native macOS app in `macos/` (`FlyweightCore` with VideoToolbox + CoreAudio `AudioQueue` + Finder Quick Actions, AppKit UI with `TrimPanel`, `TrimStrip`, 4x loupe `CropBox`, corner progress mode, `scripts/bundle.sh`, and Swift `ContractSpecTests`).
  - Built native Linux app in `linux/` (Rust core with NVENC/VA-API/CPU + dynamic PipeWire/PulseAudio `SoundOut` + Dolphin/Nautilus menus, GTK4 UI with `TrimPanel`, `TrimStrip`, 4x loupe `CropBox`, `scripts/install.sh`, and Rust `contract_spec` tests).
- **Next:**
  - Push (after owner OK) to let GitHub Actions compile & test `macos/` and `linux/` and fix any compiler quirks CI flags.
  - Test `macos/` interactively on MacBook: drag trim handles & 4x crop zoom, test CoreAudio lip-sync, install Finder Quick Actions, and VMAF-calibrate `Presets.videoToolboxQuality` on real footage.
  - Test `linux/` interactively on a Linux desktop (X11/Wayland, VA-API/NVENC, Dolphin/Nautilus menus).
- **Open questions:**
  - macOS distribution: Apple Developer notarization vs. unsigned Homebrew cask.
  - Linux packaging format after testing: `.deb` / AppImage / Flatpak / tarball.
