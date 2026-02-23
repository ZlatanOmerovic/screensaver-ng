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

### Screensaver — Fullscreen

- [ ] `vidsaver.scr /s` — fullscreen video, exits on mouse/key
- [ ] `vidsaver.scr /s` — fullscreen image, displays correctly
- [ ] `vidsaver.exe /s` — fullscreen (same behaviour as .scr)

### Screensaver — Preview & Config

- [ ] `vidsaver.scr /p` — preview works in Windows screensaver settings
- [ ] `vidsaver.scr /c` — config dialog opens, blocks, returns cleanly

### Dev Harness

- [ ] `vidsaver.exe` — windowed dev mode with sidebar
- [ ] `vidsaver.exe` sidebar: config inspector shows JSON/Registry/Default
- [ ] `vidsaver.exe` sidebar: install buttons work (both local and permanent)

### Config Dialog

- [ ] Config dialog: save writes to JSON and registry

### Multi-Monitor & Overlay

- [ ] Multi-monitor: on/off
- [ ] Debug overlay: on/off, shows correct info

### Video Playback

- [ ] Video: loop infinite/once/count
- [ ] Video: mute/unmute

### Image Display

- [ ] Image: all formats (jpeg, heif, gif, png, bmp, webp)

### Preview Mode

- [ ] Preview: video plays muted in loop
- [ ] Preview: image displays correctly

### Installation

- [ ] Installer: creates symlink with admin prompt
- [ ] Installer: uninstall removes symlink + scheduled task
- [ ] Installer: status reports correctly

### Downloader

- [ ] Downloader: resumes interrupted download

### Remote Commands

- [ ] Remote-cmd: kill terminates running screensaver
- [ ] Remote-cmd: reload triggers config refresh
- [ ] Remote-cmd: poll-now triggers immediate download check

### Logging

- [ ] Logs: files created in `%APPDATA%/vidsaver/logs/`
- [ ] Logs: rotation keeps last 100
