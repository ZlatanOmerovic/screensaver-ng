# CLAUDE.md — VidSaver: Windows Screensaver System

## Project Overview

- **Project name**: vidsaver
- **Description**: A Windows screensaver system (.scr) with LibVLC video playback, multi-format image display, egui config GUI, remote management, chunked media downloading, and installation management
- **Type**: workspace (7 crates: 2 libraries + 5 binaries)
- **Rust edition**: 2024
- **MSRV**: 1.93
- **Target**: x86_64-pc-windows-msvc exclusively

## Architecture

### Workspace Structure

```
Cargo.toml                        # Workspace manifest
crates/
├── vidsaver-core/                # LIBRARY: config, types, logging, errors
│   └── src/
│       ├── lib.rs                # Re-exports, type Result<T>
│       ├── error.rs              # AppError with Win32 HRESULT wrappers
│       ├── config.rs             # Config struct, dual backend (JSON > Registry)
│       ├── media.rs              # MediaSource, LoopMode, OverlayInfo
│       ├── logging.rs            # Tracing: file rotation + console attach
│       └── registry.rs           # Safe Win32 registry wrappers
│
├── vidsaver-common/              # LIBRARY: paths, formats, IPC
│   └── src/
│       ├── lib.rs
│       ├── paths.rs              # %APPDATA%/vidsaver/*, well-known dirs
│       ├── formats.rs            # MediaFormat enum, extension + magic detection
│       └── ipc.rs                # Named mutex, named events, process signaling
│
├── vidsaver-scr/                 # BINARY: screensaver (.scr) + dev harness (.exe)
│   └── src/
│       ├── main.rs               # Entry: /s /c /p flags OR windowed dev mode
│       ├── screensaver.rs        # Win32 fullscreen window + message loop
│       ├── preview.rs            # /p mode: render into parent HWND
│       ├── player.rs             # LibVLC: playback, loop control, mute
│       ├── image.rs              # Image renderer: load, scale, GDI blit
│       ├── overlay.rs            # Debug overlay: bottom-left, semi-transparent
│       ├── multimonitor.rs       # EnumDisplayMonitors, per-monitor windows
│       ├── devmode.rs            # Windowed dev harness with egui sidebar
│       └── renderer.rs          # Renderer trait shared by player + image
│
├── vidsaver-config/              # BINARY: egui config dialog
│   └── src/
│       ├── main.rs               # eframe::run_native
│       └── app.rs                # Config UI: media, display, logging, remote
│
├── vidsaver-downloader/          # BINARY: background download service
│   └── src/
│       ├── main.rs               # One-shot process for Task Scheduler
│       ├── client.rs             # HTTP metadata polling
│       ├── chunked.rs            # Range-request downloader
│       └── db.rs                 # SQLite: download state, checkpoints
│
├── vidsaver-installer/           # BINARY: install/uninstall with elevation
│   └── src/
│       ├── main.rs               # CLI: install / uninstall / status
│       ├── symlink.rs            # Symlink .scr to System32
│       └── scheduler.rs          # Task Scheduler entry management
│
└── vidsaver-remote-cmd/          # BINARY: remote command executor
    └── src/
        ├── main.rs               # CLI: kill / uninstall / reload / poll-now
        └── commands.rs           # Command implementations
```

### Binary Inventory

| Binary                      | Purpose                                             |
|-----------------------------|------------------------------------------------------|
| `vidsaver.scr`              | Production screensaver: /s /c /p only                |
| `vidsaver.exe`              | Dev/test harness: windowed + sidebar + /s /c /p      |
| `vidsaver-config.exe`       | egui config dialog (launched by .scr /c and .exe)    |
| `vidsaver-downloader.exe`   | Background: polls server, chunked downloads          |
| `vidsaver-installer.exe`    | Install/uninstall: symlink, task scheduler, UAC      |
| `vidsaver-remote-cmd.exe`   | Remote: kill, uninstall, reload config, poll-now     |

**Build note**: `vidsaver.scr` and `vidsaver.exe` are two build outputs from `vidsaver-scr` crate.
- `.scr` = release build, renamed from `.exe`, GUI subsystem (no console window).
- `.exe` = dev build with console subsystem, windowed mode with sidebar.
- Both support /s /c /p flags. When .exe receives these, it runs fullscreen just like .scr.

### Key Traits and Types

```
vidsaver-core:
  AppError          — unified error enum with Win32 HRESULT wrappers (error.rs)
  Config            — dual backend: JSON (%APPDATA%) > Registry fallback (config.rs)
  ConfigSource      — enum: Json | Registry | Default — tracks where config was loaded from
  MediaSource       — enum: Video { path, loop_mode, mute } | Image { path } (media.rs)
  LoopMode          — enum: Infinite | Once | Count(u32) (media.rs)
  OverlayInfo       — debug display: fps, media, resolution, state, config source (media.rs)

vidsaver-common:
  AppPaths          — well-known dirs: config, cache, logs, db (%APPDATA%/vidsaver/)
  MediaFormat       — enum: all supported image + video formats with detection
  IpcSignal         — enum: Shutdown | ReloadConfig (ipc.rs)

vidsaver-scr:
  trait Renderer    — init(hwnd, config), render(hwnd), on_resize(w, h), cleanup()
  VlcPlayer         — Renderer impl for video (player.rs)
  ImageRenderer     — Renderer impl for images (image.rs)
  Screensaver       — owns Win32 window + message loop + active Renderer
  PreviewHost       — renders into parent HWND for /p mode
  DevHarness        — windowed mode with egui sidebar (devmode.rs)

vidsaver-downloader:
  trait MetadataClient   — fetch remote config/media list (mockable)
  DownloadState          — SQLite row: url, hash, size, progress, status
  RemoteCommand          — enum: UpdateConfig | KillScreensaver | Uninstall | ReloadConfig

vidsaver-remote-cmd:
  CmdAction         — enum: Kill | Uninstall | Reload | PollNow
```

### Dependency Choices

| Purpose              | Crate                  | Used by                  | Notes                           |
|----------------------|------------------------|--------------------------|---------------------------------|
| Error handling (lib) | `thiserror`            | core                     | Typed library errors            |
| Error handling (bin) | `anyhow`               | all binaries             | Application boundary            |
| Serialization        | `serde` + `serde_json` | core, common             | Config JSON backend             |
| Win32 bindings       | `windows`              | core, scr, installer, remote-cmd | Microsoft official, feature-gated |
| Win32 registry       | `winreg`               | core                     | Registry config backend         |
| LibVLC bindings      | `vlc-rs` or custom FFI | scr                      | Evaluate vlc-rs first           |
| Image loading        | `image`                | scr                      | jpeg, png, gif, bmp, webp       |
| HEIF support         | `libheif-rs`           | scr                      | HEIF/HEIC decoding              |
| GUI framework        | `egui` + `eframe`      | config, scr (dev mode)   | Config dialog + dev sidebar     |
| HTTP client          | `reqwest`              | downloader               | Metadata + chunked downloads    |
| SQLite               | `rusqlite`             | downloader               | Download checkpoint DB          |
| Async runtime        | `tokio`                | downloader               | HTTP + I/O                      |
| Logging              | `tracing`              | all crates               |                                 |
| Log files            | `tracing-appender`     | core                     | File rotation, keep 100 files   |
| CLI args             | `clap` (derive)        | scr, installer, remote-cmd |                               |
| Testing              | `mockall`              | downloader               | Mock MetadataClient             |

### Feature Flags

- Minimal feature flags. Workspace crate boundaries handle separation.
- Debug overlay is runtime-configurable via Config, not a compile-time feature.
- LibVLC is always linked for the scr crate (no optional feature needed — it's the core purpose).

## Agent Behavior

### Decision Protocol

- **When uncertain about an architectural choice**: Leave a `// TODO(@human): [question]` comment and pick the simpler option. Do NOT build on an uncertain foundation across multiple files.
- **When a task is ambiguous**: Implement the minimal interpretation, note assumptions, and ask before expanding scope.
- **When fighting the borrow checker**: Step back and reconsider ownership design. Do NOT add `.clone()` or `Arc` just to silence the compiler.
- **When tempted to add a dependency**: Check if `std` or the `windows` crate covers the need first.
- **When wrapping Win32 APIs**: Always wrap unsafe FFI in a safe Rust abstraction. Callers must never see `unsafe`.

### Workflow

1. Read the relevant source files before making changes.
2. Plan the change: what types, traits, and modules are affected?
3. Make the change in the smallest working increment.
4. Run the compiler feedback loop (below).
5. Commit with a conventional commit message (see Git section).
6. Repeat.

Never accumulate large uncommitted diffs. If a task touches 5+ files, commit after each logical step.

## Compiler Feedback Loop

After writing or modifying ANY Rust code, ALWAYS run:

```bash
cargo fmt --all
cargo check --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

**Rules:**
- If any step fails, fix it BEFORE moving on. Do not batch errors.
- Read the compiler's suggestion — follow the diagnostic, do not guess.
- If `clippy` flags something you disagree with, use `#[allow(clippy::lint_name)]` with a `// Reason:` comment.

Before commits:
```bash
cargo test --workspace --doc
cargo build --workspace --release
```

## Error Handling

- **Libraries**: `thiserror` for typed error enums. Never `panic!` or `.unwrap()` in library code.
- **Binaries**: `anyhow` at the application boundary. Convert library errors with `?`.
- **Win32 errors**: Wrap `HRESULT` and `GetLastError()` into `AppError::Win32` at the FFI boundary. Never propagate raw Win32 error codes past the wrapper.
- **LibVLC errors**: Wrap into `AppError::Vlc` inside player.rs. Never expose raw VLC error codes.
- **Unwrap policy**: `.unwrap()` only in tests. Otherwise: `?`, `.expect("reason")`, or handle explicitly.
- **Error context**: `.context("failed to initialize LibVLC")?` at call sites.

```rust
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("Win32 error: {context} (HRESULT: 0x{hresult:08X})")]
    Win32 { context: String, hresult: u32 },
    #[error("LibVLC error: {0}")]
    Vlc(String),
    #[error("config error: {0}")]
    Config(String),
    #[error("media not found: {path}")]
    MediaNotFound { path: String },
    #[error("download failed: {0}")]
    Download(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}
```

## Testing

### Strategy
- **Isolate logic from Win32 shell**: The `Renderer` trait allows testing render math without a real window.
- **Unit test all pure logic**: Config parsing, format detection, overlay formatting, download state machines, command parsing, path construction.
- **Integration test the downloader**: Mock HTTP server, verify chunked resume, SQLite state transitions.
- **Manual test matrix**: screensaver modes, preview, config dialog, install, multi-monitor. Document in docs/TESTING.md.

### Conventions
- `#[cfg(test)] mod tests` in the same file as code under test.
- Integration tests in each crate's `tests/` directory.
- Doc tests on all `pub` items in core and common.
- Test names describe behavior: `test_config_falls_back_to_registry_when_json_missing`.
- Shared fixtures in `tests/common/mod.rs`.
- Run `cargo test --workspace` after every change.

### Coverage
Aim for >80% on core/common/downloader. Screensaver rendering and GUI are manual-test only.

## Memory & Ownership

- **Default to borrowing**: `&T` or `&mut T` unless ownership transfer is required.
- **Clone sparingly**: Every `.clone()` needs a justifiable reason.
- **Win32 handles**: Wrap in RAII types with Drop calling Close/Release/Destroy. Never leak handles.
- **LibVLC pointers**: Wrap in safe types with Drop. Never expose raw VLC pointers outside player.rs.
- **Smart pointers**: `Arc<T>` only where truly shared across threads (LibVLC callbacks).
- **Lifetimes**: Let the compiler elide. Explicit only when required.
- **`String` vs `&str`**: Accept `&str` in params, return `String` for new data.

## Performance

- **Screensaver must be lightweight**: Minimal CPU for static images. Video CPU is LibVLC's domain.
- **Startup <500ms**: Defer non-critical initialization. Show black window immediately, then load media.
- **Memory <50MB RSS** for image display. Video memory is LibVLC-managed.
- **No allocations in the message loop**: Render callbacks must be allocation-free in steady state.
- **Release builds**: `cargo build --workspace --release`

## Unsafe Code

### Policy
This project REQUIRES unsafe for Win32 FFI and LibVLC interop. Rules:

1. **Minimize scope**: Smallest possible `unsafe` block.
2. **Wrap in safe abstractions**: All Win32/LibVLC calls wrapped. No raw `unsafe` in business logic.
3. **Document invariants**: Every `unsafe` block gets `// SAFETY:` comment.
4. **Centralize FFI**: Win32 wrappers in core/registry.rs and scr/screensaver.rs. LibVLC in scr/player.rs. Nowhere else.
5. **Handle null**: Never assume non-null from Win32/LibVLC. Check explicitly.

### LibVLC Safety — CRITICAL
LibVLC MUST NOT interfere with Windows screensaver activation. On init, pass:
- `--no-disable-screensaver` — prevent LibVLC from calling `SystemParametersInfo(SPI_SETSCREENSAVEACTIVE, ...)`
- `--no-video-title-show`
- `--no-snapshot-preview`
Verify with testing that Windows still activates the screensaver while LibVLC plays.
LibVLC instance and media player must be created and destroyed on the same thread.

### Verification
- Run `cargo +nightly miri test` where possible (pure logic crates).
- Every FFI wrapper gets a dedicated test.
- Test edge cases: null pointers, zero-length, invalid handles.

## Logging & Debug

### Tracing Setup
- `tracing` + `tracing-subscriber` + `tracing-appender` in all binaries.
- **File logging**: Rotated files in `%APPDATA%/vidsaver/logs/`, keep last 100.
- **Console**: `--attach-console` flag calls `AttachConsole(ATTACH_PARENT_PROCESS)`, falling back to `AllocConsole()`.
- **Log level**: Configurable via Config. Default: INFO in prod, DEBUG in dev.

### Debug Overlay (Screensaver)
When enabled in config, render in bottom-left corner with semi-transparent background:
- Media: file path, format, resolution
- Video: current time, duration, loop iteration, mute state, codec
- Image: format, dimensions, file size
- System: fps, config source (JSON/Registry/Default), monitor info

## Config System

### Dual Backend — JSON > Registry > Defaults
1. **JSON**: `%APPDATA%/vidsaver/config.json` — hot-reloadable (file watcher).
2. **Registry**: `HKCU\Software\VidSaver` — Windows screensaver settings integration.
3. **Defaults**: Hardcoded sensible defaults if both are missing.
- JSON takes precedence over Registry. JSON is not mandatory.
- `ConfigSource` enum tracks which backend was used. Displayed in debug overlay and dev sidebar.
- Config GUI (vidsaver-config) writes to BOTH backends simultaneously.

## Screensaver Modes

### .scr Flags (Windows-standard)
- `/s` — Fullscreen screensaver (or multi-monitor if configured)
- `/c:HWND` — Launch vidsaver-config.exe, wait for it to exit, then return
- `/p HWND` — Preview: render into parent HWND (Windows settings preview area)

### .exe Dev Harness (launched without flags)
Windowed mode with right sidebar containing:
- **Config Inspector**: Shows all config values, which backend they came from (JSON/Registry/Default), highlighted
- **Install buttons**: "Install .scr (local)" (unelevated, copies from build path) and "Install .scr (permanent)" (elevated, symlink to System32)
- **Quick actions**: Open config dialog, toggle debug overlay, reload config
- **Media info**: Current media path, format, playback state
- **Log viewer**: Last N log entries, live-updating

When .exe receives /s, /c, or /p flags, it runs fullscreen identically to .scr.

### Multi-Monitor
- Default: primary monitor only.
- Configurable: one window per monitor, each with its own Renderer instance.
- Detection via `EnumDisplayMonitors`.

### Preview Mode (/p)
- Video: muted, looping, rendered into parent HWND via LibVLC.
- Image: scaled to fit preview window.
- Must work in Windows "Change screensaver" dialog.

## Security & Supply Chain

```bash
cargo audit
cargo deny check
```

- **Commit `Cargo.lock`** — this is a binary workspace.
- **Review new deps**: especially crates with `unsafe` or Win32 interop.
- **Minimize deps**: Prefer `windows` crate over third-party Win32 wrappers.
- **Input validation**: Validate all paths from config. Sanitize media URLs from remote server.
- **Admin operations**: Installer checks privileges, triggers UAC if needed, fails gracefully if denied.
- **Remote commands**: Must validate authenticity before executing. (Auth mechanism TBD — document as security boundary.)

## Code Style

- **Visibility**: Private by default. Only `pub` what's in the intended API.
- **Modules**: One concept per file. Split at ~300 lines.
- **`use` groups**: std → windows crate → external → internal, separated by blank lines.
- **Docs**: All `pub` items get `///`. Include `# Examples`, `# Errors`, `# Panics`, `# Safety`.
- **No magic numbers**: Named constants for Win32 messages, timer IDs, defaults.
- **Type alias**: `type Result<T> = std::result::Result<T, AppError>;` in vidsaver-core.
- **Win32 constants**: Use the `windows` crate's typed constants, never raw hex.

## Clippy Configuration

```toml
[workspace.lints.clippy]
pedantic = { level = "warn", priority = -1 }
module_name_repetitions = "allow"
must_use_candidate = "allow"
unwrap_used = "warn"
print_stdout = "warn"
dbg_macro = "warn"

[workspace.lints.rust]
unsafe_code = "warn"   # Cannot deny — FFI required. Warn keeps it visible.
```

## Git Workflow

- **Commit after each logical step** — not at end of multi-file tasks.
- **Conventional commits**: `feat:`, `fix:`, `refactor:`, `test:`, `docs:`, `chore:`
- **Format**: `type(scope): description` — e.g. `feat(player): add LibVLC loop control`
- **Scopes**: `core`, `common`, `scr`, `config`, `downloader`, `installer`, `remote-cmd`, `ci`
- **Atomic**: Each commit compiles and passes tests independently.
- **Branch**: Feature branches, rebase onto `main` before merge.

## CI Verification

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-features
cargo test --workspace --no-default-features
cargo doc --workspace --no-deps --all-features
cargo audit
```

## What NOT to Do

- Do NOT add `.clone()`/`Arc` just to silence the borrow checker — fix ownership.
- Do NOT add deps without checking `std` or `windows` crate first.
- Do NOT use `String` where `&str` suffices in parameters.
- Do NOT suppress warnings without `// Reason:` comment.
- Do NOT write functions longer than ~50 lines.
- Do NOT use `println!` for logging — use `tracing`. Console only via `--attach-console`.
- Do NOT commit code with clippy warnings.
- Do NOT accumulate large uncommitted diffs.
- Do NOT expose raw Win32 handles or LibVLC pointers outside their wrapper modules.
- Do NOT call Win32 APIs directly in business logic — always go through safe wrappers.
- Do NOT let LibVLC manage screensaver activation state — disable its screensaver inhibitor.
- Do NOT assume admin privileges — check and request elevation explicitly.
- Do NOT trust remote server input — validate all URLs, paths, and commands.
- Do NOT put install/uninstall/download logic in the screensaver binary.
