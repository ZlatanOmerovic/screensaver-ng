# VidSaver build & release automation
# Requires: just (https://github.com/casey/just)

set windows-shell := ["bash", "-cu"]

release_dir := "release"
target_dir := "target/release"

# Default: build + package
default: release

# Full CI verification
ci: fmt-check clippy test doc
    @echo "CI verification passed."

# Check formatting
fmt-check:
    cargo fmt --all -- --check

# Run clippy with deny warnings
clippy:
    cargo clippy --workspace --all-targets -- -D warnings

# Run all tests (unit + doc)
test:
    cargo test --workspace
    cargo test --workspace --doc

# Build cargo docs (verify no warnings)
doc:
    cargo doc --workspace --no-deps --all-features

# Build workspace in release mode
build:
    cargo build --workspace --release

# Build + copy + rename into release/ directory
release: build
    #!/usr/bin/env bash
    set -euo pipefail

    echo "==> Packaging release..."
    rm -rf "{{release_dir}}"
    mkdir -p "{{release_dir}}"

    # 1. Copy + rename vidsaver.exe → vidsaver.scr
    cp "{{target_dir}}/vidsaver.exe" "{{release_dir}}/vidsaver.scr"
    echo "  vidsaver.scr"

    # 2. Copy vidsaver.exe (dev harness)
    cp "{{target_dir}}/vidsaver.exe" "{{release_dir}}/vidsaver.exe"
    echo "  vidsaver.exe"

    # 3. Copy companion binaries
    cp "{{target_dir}}/vidsaver-config.exe" "{{release_dir}}/"
    echo "  vidsaver-config.exe"

    cp "{{target_dir}}/vidsaver-downloader.exe" "{{release_dir}}/"
    echo "  vidsaver-downloader.exe"

    cp "{{target_dir}}/vidsaver-installer.exe" "{{release_dir}}/"
    echo "  vidsaver-installer.exe"

    cp "{{target_dir}}/vidsaver-remote-cmd.exe" "{{release_dir}}/"
    echo "  vidsaver-remote-cmd.exe"

    # 4. Generate config.example.json with defaults
    cat > "{{release_dir}}/config.example.json" << 'CONF'
    {
      "media_source": {
        "type": "Video",
        "path": "C:\\media\\default.mp4",
        "loop_mode": "Infinite",
        "mute": true
      },
      "multi_monitor": false,
      "debug_overlay": false,
      "log_level": "info",
      "environment": "prod",
      "remote_server_url": null,
      "poll_interval_secs": 3600
    }
    CONF
    echo "  config.example.json"

    # 5. Generate README.txt with quick-start instructions
    cat > "{{release_dir}}/README.txt" << 'README'
    VidSaver — Windows Video Screensaver
    =====================================

    Quick Start
    -----------
    1. Copy all files from this folder to a permanent location
       (e.g. C:\Program Files\VidSaver\).

    2. Install the screensaver (requires admin):

         vidsaver-installer.exe install --scr-path vidsaver.scr

       This creates a symlink in System32 and registers the
       background downloader in Task Scheduler.

    3. Configure: right-click desktop → Personalize → Lock screen
       → Screen saver settings → select "vidsaver".
       Or run vidsaver-config.exe directly.

    4. Edit config.example.json, rename to config.json, and place
       it in: %APPDATA%\vidsaver\config\config.json

    Files
    -----
    vidsaver.scr             Screensaver (fullscreen, no console)
    vidsaver.exe             Dev harness (windowed + egui sidebar)
    vidsaver-config.exe      Configuration dialog (egui)
    vidsaver-downloader.exe  Background media downloader
    vidsaver-installer.exe   Install/uninstall (UAC elevation)
    vidsaver-remote-cmd.exe  Remote control: kill, reload, poll-now
    config.example.json      Default configuration template

    Screensaver Flags
    -----------------
    /s          Run fullscreen screensaver
    /c          Open configuration dialog
    /p HWND     Preview mode (Windows settings preview pane)

    Remote Commands
    ---------------
    vidsaver-remote-cmd.exe kill       Terminate running screensaver
    vidsaver-remote-cmd.exe reload     Reload config without restart
    vidsaver-remote-cmd.exe poll-now   Trigger immediate download check
    vidsaver-remote-cmd.exe uninstall  Full remote uninstall

    Uninstall
    ---------
    vidsaver-installer.exe uninstall          Remove symlink + task
    vidsaver-installer.exe uninstall --clean  Also remove app data

    Logs: %APPDATA%\vidsaver\logs\
    Config: %APPDATA%\vidsaver\config\config.json
    Database: %APPDATA%\vidsaver\data\downloads.db
    README

    echo "  README.txt"
    echo ""
    echo "==> Release packaged in {{release_dir}}/"
    ls -la "{{release_dir}}/"

# Clean release directory
clean-release:
    rm -rf "{{release_dir}}"

# Clean everything (cargo + release)
clean: clean-release
    cargo clean
