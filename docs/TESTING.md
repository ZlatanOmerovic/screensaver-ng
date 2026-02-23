# Testing Guide

## Automated Tests

Run the full test suite:

```bash
cargo test --workspace
```

Run doc tests:

```bash
cargo test --workspace --doc
```

Run a specific crate's tests:

```bash
cargo test -p vidsaver-core
cargo test -p vidsaver-common
cargo test -p vidsaver-downloader
cargo test -p vidsaver-scr
```

### Test Coverage by Crate

| Crate | Unit Tests | Doc Tests | Focus Areas |
|-------|-----------|-----------|-------------|
| `vidsaver-core` | 62 | 10 | Config fallback chain, registry R/W, error formatting, media types, logging |
| `vidsaver-common` | 52 | 6 | Format detection (extension + magic bytes), IPC signal/wait, paths |
| `vidsaver-downloader` | 73 | 0 | Download lifecycle, chunked resume, SQLite state machine, CLI parsing |
| `vidsaver-scr` | 46 | 0 | Image scaling, overlay, multi-monitor, IPC handling, VLC loop control |
| `vidsaver-installer` | 13 | 0 | CLI parsing, ISO 8601 duration formatting, symlink paths |
| `vidsaver-config` | 10 | 0 | Media decompose/roundtrip, UI state |
| `vidsaver-remote-cmd` | 11 | 0 | CLI parsing, process name matching, sibling exe resolution |

## Manual Test Checklist

### Screensaver Modes

- [ ] **Fullscreen (`/s`)**: Run `vidsaver.scr /s`. Verify video plays fullscreen.
  Move mouse or press key — screensaver should exit.
- [ ] **Config dialog (`/c`)**: Run `vidsaver.scr /c`. Config GUI should open.
  Modify a setting, save, and verify `config.json` was updated.
- [ ] **Preview (`/p`)**: Open Windows Settings > Personalization > Lock screen >
  Screen saver settings. Select VidSaver. Preview pane should render media.
- [ ] **Dev harness (no flags)**: Run `vidsaver.exe`. Windowed mode with egui
  sidebar should appear. Verify config inspector, media info, and log viewer.

### Multi-Monitor

- [ ] Enable `multi_monitor: true` in config.
- [ ] Run `/s` mode. Verify each monitor shows its own screensaver window.
- [ ] Move mouse on any monitor — all windows should close.

### Config Fallback Chain

- [ ] **JSON present**: Create `%APPDATA%\vidsaver\config\config.json`. Load.
  Config source should show "Json".
- [ ] **JSON missing, registry present**: Delete JSON, write to
  `HKCU\Software\VidSaver`. Load. Config source should show "Registry".
- [ ] **Both missing**: Delete JSON and registry key. Load. Config source
  should show "Default".
- [ ] **Corrupted JSON**: Write invalid JSON. Load should fall back to
  registry or defaults without crashing.

### Media Formats

- [ ] **Video**: Test with MP4, AVI, MKV files. Verify playback, looping,
  and mute settings.
- [ ] **Image**: Test with JPEG, PNG, GIF, BMP, WebP files. Verify image
  is scaled to fit the screen.
- [ ] **Loop modes**: Test `Infinite`, `Once`, and `Count(3)`. Verify video
  loops the correct number of times.

### Installation

- [ ] **Status (unelevated)**: Run `vidsaver-installer.exe status`. Should
  report symlink and task scheduler status without requiring admin.
- [ ] **Install (elevated)**: Run `vidsaver-installer.exe install --scr-path
  <path>` from admin terminal. Verify:
  - Symlink created in `System32\vidsaver.scr`
  - Task Scheduler entry created for downloader
  - Screensaver appears in Windows screensaver settings
- [ ] **Uninstall (elevated)**: Run `vidsaver-installer.exe uninstall`.
  Verify symlink and task removed.
- [ ] **Uninstall --clean**: Run with `--clean`. Verify `%APPDATA%\vidsaver\`
  is removed.

### Remote Commands

- [ ] **Kill**: Start screensaver, then run `vidsaver-remote-cmd.exe kill`.
  Screensaver should exit within 5 seconds.
- [ ] **Reload**: Start screensaver, modify config, run
  `vidsaver-remote-cmd.exe reload`. Screensaver should reload config
  without restarting.
- [ ] **Poll-now**: Run `vidsaver-remote-cmd.exe poll-now`. Downloader
  should run immediately.

### Background Downloader

- [ ] **First run**: Configure `remote_server_url`. Run
  `vidsaver-downloader.exe`. Verify it polls the server and downloads media.
- [ ] **Resume**: Interrupt a download mid-transfer. Re-run the downloader.
  Verify it resumes from the last checkpoint (check SQLite DB).
- [ ] **Hash verification**: After download completes, verify the hash in
  the DB matches the file on disk.

### Debug Overlay

- [ ] Enable `debug_overlay: true`. Run screensaver.
- [ ] Verify overlay shows: media path, format, resolution, FPS, config
  source, monitor info.
- [ ] For video: verify current time, duration, loop iteration, mute state.

### Error Conditions

- [ ] **Missing media file**: Set `path` to a non-existent file. Screensaver
  should log an error and display a black screen (not crash).
- [ ] **Missing LibVLC**: Remove VLC from PATH. Screensaver should log a
  clear error message.
- [ ] **Permission denied**: Try installing without admin. UAC prompt should
  appear. If denied, installer should exit gracefully.
- [ ] **Network failure**: Configure an unreachable `remote_server_url`.
  Downloader should log the error and exit without crashing.
