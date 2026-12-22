# Flyweight UI & Platform Spec

This document defines the look, wording, layout, keyboard shortcuts, and behavior shared across all three native Flyweight apps:

- **Windows**: C# + WPF (`src/Flyweight/`) — ~232 KB single executable on built-in .NET Framework 4.8.
- **macOS**: Swift + AppKit (`macos/`) — native `.app` bundle on built-in Swift/AppKit runtime + Finder Quick Actions.
- **Linux**: Rust + GTK4 (`linux/`) — native binary dynamically linked to system GTK4 + Dolphin/Nautilus menus.

All three platforms follow the same rules: **plain words everywhere**, **zero background daemons**, **zero idle CPU**, and **original videos are never modified**.

---

## Palette

### Light theme
| Token | Hex | Role |
|---|---|---|
| `Bg` | `#F6F6F3` | Window background |
| `Surface` | `#FFFFFF` | Cards, panels, inputs, queue rows |
| `SurfaceHover` | `#EFEEEA` | Hovered cards and secondary buttons |
| `Line` | `#E1E0DA` | Subtle borders and dividers |
| `LineStrong` | `#B3B1A8` | Stronger borders (inputs, secondary buttons, drop zones) |
| `Ink` | `#1D1D1B` | Primary text |
| `InkMuted` | `#64635C` | Captions, hints, muted labels |
| `Accent` | `#0E6E67` | Primary action, active level card border, trim handles |
| `AccentHover` | `#0A5751` | Hovered primary action |
| `AccentSoft` | `#E1F1EE` | Selected level card & active drop highlight fill |
| `OnAccent` | `#FFFFFF` | Text/icons on `Accent` |
| `Danger` | `#B42318` | Error status & invalid drop hint |
| `DangerSoft` | `#FCEBE8` | Missing-ffmpeg banner fill |
| `Track` | `#E4E3DD` | Progress bar track & empty thumbnail strip cells |

### Dark theme
| Token | Hex | Role |
|---|---|---|
| `Bg` | `#1A1B1D` | Window background |
| `Surface` | `#242529` | Cards, panels, inputs, queue rows |
| `SurfaceHover` | `#2E2F34` | Hovered cards and secondary buttons |
| `Line` | `#38393E` | Subtle borders and dividers |
| `LineStrong` | `#66676D` | Stronger borders |
| `Ink` | `#EDEDEA` | Primary text |
| `InkMuted` | `#A6A69F` | Captions, hints, muted labels |
| `Accent` | `#38CDBB` | Primary action, active level card border, trim handles |
| `AccentHover` | `#66DFD0` | Hovered primary action |
| `AccentSoft` | `#123B37` | Selected level card & active drop highlight fill |
| `OnAccent` | `#06231F` | Text/icons on `Accent` |
| `Danger` | `#FF8A7A` | Error status & invalid drop hint |
| `DangerSoft` | `#3A1F1C` | Missing-ffmpeg banner fill |
| `Track` | `#3A3B40` | Progress bar track & empty thumbnail strip cells |

The video preview box is always `#101010` regardless of theme, with translucent dark pill buttons (`#B3000000`, `#FF000000` on hover) and white text (`#FFFFFF`).

---

## Window geometry & modes

- **Minimum width (full window):** `480 pt/px`
- **Minimum height (full window):** `300 pt/px`
- **Auto-height:** Window height fits its contents up to the screen's usable work area (`<= 824 px` fit target on 1080p @ 125%). Only width is persisted in `settings.json` (`WindowWidth`); height is never persisted.
- **Wide layout (`>= 920`):** When Advanced options are open and width is at least `920`, the Advanced options panel moves beside the main column (`460` wide side column) instead of stacking underneath.
- **Trimming width:** Window widens to `592` while trimming (`592 + 460 = 1052` if Advanced options are open and screen width allows), then restores its previous width afterward.
- **Compact right-click mode:**
  - Triggered when launched directly with video files (without `--trim`).
  - Hides drop zones, levels, and Advanced options; shows only the queue at width `480`.
  - Does not steal keyboard focus; stays gently on top for `4` seconds, then lets other windows cover it.
  - Placed in the bottom-right corner of the usable screen (`16 pt` margin) on Windows and macOS (and X11 Linux; on Wayland Linux, where compositors forbid client-side window placement, opens as a compact floating window).
  - Auto-closes `8` seconds after all jobs finish without failures (`All done. Closing in Ns.`). Hovering the pointer over the window resets the countdown to `8` seconds.
- **Right-click `Trim or crop first…`:** Opens the full window in front (taking focus), swaps the drop zones for the trim panel, and once confirmed drops back to compact corner progress mode (or closes if everything was cancelled).

---

## Main window controls & copy

### Missing ffmpeg banner
- Heading: `ffmpeg is needed but isn't installed`
- Subtext: `It's the free engine that does the compressing. Installing takes about a minute.`
- Action button:
  - Windows: `Install it` (runs `winget install -e --id Gyan.FFmpeg`)
  - macOS: `Install with Homebrew` (opens Terminal with `brew install ffmpeg`, plus `Check again`)
  - Linux: `Check again` (and shows `Install with your package manager (e.g. sudo apt install ffmpeg).`)

### Drop zones (side by side, height `132`)
- **Main drop zone (flex `*`):**
  - Title: `Drop videos here`
  - Subtitle: `or click to choose files`
- **Trim/crop drop zone (`124` wide, `8` gap):**
  - Title: `Trim or crop first`
  - Subtitle: `drop or click`
  - Tooltip: `Pick the part of a video to keep, or crop its picture, before it's compressed`
- **Invalid drop hint:** `That doesn't look like a video, so nothing was added.`

### Levels & custom presets
- 3 built-in cards across a 3-column grid (`8` gap), displaying `LevelText.CardTitle(level, settings)` and `LevelText.CardCaption(level, settings)`:
  - Untouched defaults:
    - **Light** — `Full resolution`
    - **Balanced** — `Up to 1080p`
    - **Maximum** — `720p, 30 fps`
  - When a built-in level differs from its default:
    - Title becomes `<Name> · custom` in `Accent` color; tooltip shows `LevelText.Summary(...)`.
    - Caption updates live to `LevelText.CardCaption(level, settings)` (e.g. `480p, 24 fps, no audio`, or `Up to 1080p · H.264` when only secondary options changed).
    - Right-click menu label updates via `LevelText.MenuLabel(level, settings)` (e.g. `Maximum (custom: 480p, 24 fps, no audio)`).
- Custom presets appear underneath in a matching 3-column grid, displaying preset `Name` and `LevelText.Caption(settings)` (including `, no audio` whenever `AudioKbps == AudioRemove`).
- Summary line under cards: `LevelText.Summary(...)` for built-in levels (primary `Ink` when customized, `InkMuted` when untouched), `LevelText.Describe(...)` (`InkMuted`) for custom presets.
- Action bar under summary:
  - Left: `Advanced options` disclosure toggle
  - Right: `Reset this level` (only when a built-in level differs from default) OR `Delete this preset` (two-click confirm: `Click again to delete`), followed by `+ New preset`.

### Advanced options panel
- **Preset name** (custom presets only, max 40 chars; empty falls back to `Untitled`)
- **Format:**
  - `H.265: smaller files, plays on most devices` (`Hevc = 1`)
  - `H.264: bigger files, plays on everything` (`H264 = 0`)
  - `AV1: smallest files, newer devices only` (`Av1 = 2`)
  - Changing Format resets Quality to `Presets.DefaultQuality(codec)`.
- **Encode with:**
  - `Graphics card: fast, leaves your PC free` (`Auto = 0`) *(on macOS: `Apple hardware: fast, leaves your Mac free` or `Graphics card: fast, leaves your Mac free`)*
  - `Processor: smaller files, but slower and busier` (`Cpu = 1`)
- **Quality:** Slider from `10` to `51` (`63` for AV1), **reversed** so left says `Smaller` (higher number) and right says `Better` (lower number), plus numeric readout. Disabled when `Fit under` > 0.
- **Max resolution:** `Same as original` (0), `4K (2160p)` (2160), `1440p` (1440), `1080p` (1080), `720p` (720), `480p` (480), `360p` (360)
- **Frame rate:** `Same as original` (0), `60 fps` (60), `30 fps` (30), `24 fps` (24)
- **Audio:** `Keep original` (0), `192 kbps` (192), `128 kbps` (128), `96 kbps` (96), `64 kbps` (64), `Remove audio` (-1)
- **Fit under:** integer box + `MB (leave empty for no limit)`
- **Extra ffmpeg options:** monospace text box
- **Save to:** folder path or `Same folder as the original`, with `Clear` (when set) and `Change…`

### Queue rows
- Title: `Format.Part(fileName, trim)` + (` · cropped` if cropped)
- States:
  - Queued: `Waiting…`
  - Started: `Starting…`
  - Running: `N% · M:SS left` (or `Finishing…` at `>= 99.5%`), prefixed with note (e.g. `Graphics card unavailable, using the processor · ...`) when present
  - Done: `Format.Trimmed(...)` / `Cropped · <size>` / `Format.Savings(...)`, optionally followed by ` · <caveat>`
  - AlreadySmall: message (`Already under N MB, so the original was left as is` / `Already well compressed, so the original was left as is`)
  - Cancelling / Cancelled: `Cancelling…` / `Cancelled`
  - Failed: error message in `Danger` color + `Details` button opening `"What ffmpeg said"`
- Row buttons: `Show in folder` (`Show in Finder` on macOS), `Details`, Cancel (`×`).
- Closing with running/waiting jobs asks: `Stop compressing and close?\n\nYour original videos aren't affected.`

---

## Trim & crop panel

Replaces the drop zones while keeping levels and Advanced options live underneath.

- **Preview box:** `#101010` rounded (`8`) container, `315` high for wide video (scales down as `width * 9 / 16` when narrow), up to `440` for tall video (`displayHeight >= displayWidth * 1.2`, capped at `screenHeight - 430`).
- **Overlay controls (bottom center):**
  - `[` (`Start here`, tooltip `Start the part here (I)`)
  - `Play` / `Pause` (tooltip `Space plays and pauses. A click on the strip plays from there.`)
  - `]` (`End here`, tooltip `End the part here (O)`)
  - Status pill beside them: `Start · MM:SS.mmm`, `End · MM:SS.mmm`, `Playing · MM:SS.mmm`, `Paused · MM:SS.mmm`.
- **CropBox (drawn over picture, under overlay buttons):**
  - Starts around whole picture (`0, 0, 1, 1`).
  - 4 white L-shaped corner arms (`16` long, `3` thick) with dark outline (`#A0000000`).
  - Outside dimmed with `#96000000` and 1px white border when cropped.
  - Corner grab reach: `14`; edge snap reach: `6 / zoom`.
  - Minimum size: `32` screen points AND at least `160 × 80` video pixels (clamped to video dimensions).
  - **Hold-still loupe zoom:** holding a corner still (within `3` pt drift) for `0.5s` zooms the picture + crop box **4×** around that corner and re-fetches a sharp frame at zoomed resolution. Releasing returns zoom to `1×`.
- **TrimStrip (`52` high, `12` thumbnail cells):**
  - `8` horizontal inset, `5` vertical picture margin, `2` gap between cells, `8` wide accent handles with centered grip bar, `12` handle grab reach.
  - Dimmed outside handles with `Bg` at alpha `200/255`.
  - Click between handles (`> start + 12` and `< end - 12`) plays from that moment.
  - Moving Start handle parks playhead at `Start`; moving End handle parks playhead at `max(Start, End - 3.0)`.
  - White/black vertical playhead line (`4` black border, `2` white core).
- **Time row:** `Start` box (`92` wide), `End` box (`92` wide); right side shows `Cropped to W × H` + `Reset crop` only while cropped.
- **Footer row:**
  - Left: `Keeps M:SS.d of M:SS.d` / `Keeps the whole length (M:SS.d)` / `Keeps the whole video (M:SS.d)`
  - Right: `Cancel` (or `Skip this one` when more videos wait) + primary button whose text dynamically matches the edit:
    - `Trim, crop and compress`
    - `Trim and compress`
    - `Crop and compress`
    - `Compress`
- **Multi-video waiting row:** `1 more video after this one.` / `N more videos after this one.` + `Skip them all`. Window title updates to `Flyweight · trimming <filename>` (+ ` · N more after this`).
- **Keyboard shortcuts:**
  - In time boxes: `Up`/`Down` step 1 frame, `Shift+Up`/`Shift+Down` step 1 second, `Enter` commit time, `Escape` revert typed time (or close if unchanged), `Space` play/pause, `I`/`O` set start/end here.
  - Elsewhere in trim panel: `Space` play/pause, `I` start here, `O` end here, `Enter` confirm, `Escape` cancel.

---

## Hardware encoders by platform

| Platform | Auto (hardware) | Fallback |
|---|---|---|
| **Windows** | NVENC (`h264_nvenc`, `hevc_nvenc`, `av1_nvenc`, `-hwaccel cuda`) | CPU (`libx264`, `libx265`, `libsvtav1`) |
| **macOS** | VideoToolbox (`h264_videotoolbox`, `hevc_videotoolbox`, `-hwaccel videotoolbox`; AV1 uses CPU) | CPU (`libx264`, `libx265`, `libsvtav1`) |
| **Linux** | NVENC (when `/dev/nvidiactl` present), else VA-API (`h264_vaapi`, `hevc_vaapi`, `av1_vaapi`, `/dev/dri/renderD128`) | CPU (`libx264`, `libx265`, `libsvtav1`) |

All platforms share identical CPU encoder flags and identical compression/trim/crop filter chains verified by `spec/contracts.json`.
