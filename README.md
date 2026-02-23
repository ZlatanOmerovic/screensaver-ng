# VidSaver

A Windows screensaver system with LibVLC video playback, multi-format image
display, remote management, and background media downloading.

## Features

- **Video playback** via LibVLC with configurable loop modes
- **Image display** supporting JPEG, PNG, GIF, BMP, WebP, TIFF, HEIF/HEIC
- **Multi-monitor** support with per-monitor renderer instances
- **Dual config backend** — JSON file with Windows Registry fallback
- **Background downloads** — chunked HTTP with resume and hash verification
- **Remote management** — kill, reload, uninstall via named IPC events
- **Dev harness** — windowed mode with egui sidebar for rapid iteration

## Architecture

```
vidsaver-core/          Config, types, logging, error handling (library)
vidsaver-common/        Paths, format detection, IPC primitives (library)
vidsaver-scr/           Screensaver binary (.scr) + dev harness (.exe)
vidsaver-config/        egui config dialog
vidsaver-downloader/    Background download service (Task Scheduler)
vidsaver-installer/     Install/uninstall with UAC elevation
vidsaver-remote-cmd/    Remote command executor
```

### Binaries

| Binary | Purpose |
|--------|---------|
| `vidsaver.scr` | Production screensaver (fullscreen, no console) |
| `vidsaver.exe` | Dev harness (windowed + egui sidebar + /s /c /p) |
| `vidsaver-config.exe` | Config dialog (launched by .scr /c) |
| `vidsaver-downloader.exe` | Background: polls server, chunked downloads |
| `vidsaver-installer.exe` | Install/uninstall: symlink, Task Scheduler, UAC |
| `vidsaver-remote-cmd.exe` | Remote: kill, uninstall, reload config, poll-now |

## Prerequisites

- **Rust** 1.93+ (edition 2024)
- **Target**: `x86_64-pc-windows-msvc` only
- **LibVLC** (3.x or 4.x) — runtime dependency for video playback

## Build

```bash
cargo build --workspace --release
```

Debug (dev) build:

```bash
cargo build --workspace
```

## Test

```bash
cargo test --workspace
```

Full CI verification:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --workspace --doc
cargo doc --workspace --no-deps --all-features
```

## Usage

### Screensaver Modes

The `.scr` and `.exe` binaries accept standard Windows screensaver flags:

| Flag | Mode |
|------|------|
| `/s` | Fullscreen screensaver |
| `/c:HWND` | Launch config dialog |
| `/p HWND` | Preview (render into parent window) |
| *(none)* | Dev harness with egui sidebar (.exe only) |

### Installation

```bash
# Check current status
vidsaver-installer.exe status

# Install (requires admin — triggers UAC prompt)
vidsaver-installer.exe install --scr-path path\to\vidsaver.scr

# Uninstall (requires admin)
vidsaver-installer.exe uninstall

# Uninstall and remove all app data
vidsaver-installer.exe uninstall --clean
```

Installation creates a symlink in `System32` and registers a Task Scheduler
entry for the background downloader.

### Remote Commands

```bash
vidsaver-remote-cmd.exe kill          # Terminate running screensaver
vidsaver-remote-cmd.exe reload        # Reload config without restart
vidsaver-remote-cmd.exe uninstall     # Full uninstall via remote
vidsaver-remote-cmd.exe poll-now      # Trigger immediate download poll
```

## Configuration

Config is loaded from (in priority order):

1. **JSON** — `%APPDATA%\vidsaver\config\config.json`
2. **Registry** — `HKCU\Software\VidSaver`
3. **Defaults** — hardcoded values

### Config Fields

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `media_source` | `MediaSource` | Video: `C:\media\default.mp4` | Media to display (video or image) |
| `multi_monitor` | `bool` | `false` | Enable per-monitor rendering |
| `debug_overlay` | `bool` | `false` | Show debug info overlay |
| `log_level` | `string` | `"info"` | Tracing level: trace, debug, info, warn, error |
| `environment` | `string` | `"prod"` | `"dev"` or `"prod"` |
| `remote_server_url` | `string?` | `null` | URL for remote management server |
| `poll_interval_secs` | `u64` | `3600` | Download poll interval in seconds |

### Media Source

Video:

```json
{
  "type": "Video",
  "path": "C:\\media\\screensaver.mp4",
  "loop_mode": "Infinite",
  "mute": true
}
```

Image:

```json
{
  "type": "Image",
  "path": "C:\\media\\wallpaper.png"
}
```

### Supported Formats

**Video**: MP4, AVI, MKV, MOV, FLV, WMV, WebM, M4V, TS

**Image**: JPEG, PNG, GIF, BMP, WebP, TIFF, HEIF/HEIC

### Logging

Log files are written to `%APPDATA%\vidsaver\logs\` with automatic rotation
(100 files retained).

## License

All rights reserved.
