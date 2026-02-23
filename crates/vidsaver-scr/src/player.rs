//! VLC media player: video playback via `LibVLC`.
//!
//! # `LibVLC` Binding Decision (2026-02-20)
//!
//! We use **custom minimal FFI bindings** with runtime loading
//! (`LoadLibraryW` / `GetProcAddress`) instead of the `vlc-rs` crate.
//!
//! ## vlc-rs evaluation
//!
//! - **crates.io v0.3.0** (garkimasera): Unmaintained since Dec 2021.
//!   No Windows `build.rs`. Edition 2018.
//! - **jusst-engineering fork**: Active (last commit Jun 2025), has
//!   Windows `build.rs`, supports all ~17 APIs we need. However:
//!   - Not published on crates.io (git dependency only).
//!   - Marks `Instance`/`MediaPlayer` as `Send` — unsound for our
//!     use case (`LibVLC` requires same-thread create/destroy).
//!   - Edition 2018 vs our workspace edition 2024.
//!   - `EventManager::attach` leaks boxed closure allocations.
//!
//! ## Why custom FFI
//!
//! - Only ~15 libvlc functions needed.
//! - Runtime loading: no build-time VLC SDK dependency; image-only
//!   mode works without VLC installed.
//! - Full control over thread safety (`VlcPlayer` is `!Send`).
//! - RAII wrappers exactly match our cleanup order.
//! - Aligns with CLAUDE.md: "Minimize deps", "Centralize FFI in
//!   player.rs", "Never expose raw VLC pointers outside player.rs".
//!
//! ## `LibVLC` safety flags
//!
//! On init we pass `--no-disable-screensaver` to prevent `LibVLC`
//! from calling `SystemParametersInfo(SPI_SETSCREENSAVEACTIVE, FALSE)`.
//! See CLAUDE.md § `LibVLC` Safety — CRITICAL.

use std::ffi::{CString, c_char, c_int, c_void};
use std::marker::PhantomData;
use std::path::PathBuf;

use anyhow::Context;
use tracing::{error, info, warn};
use windows::Win32::Foundation::{FreeLibrary, HMODULE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW, SetDllDirectoryW};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::PCSTR;

use crate::renderer::Renderer;
use vidsaver_core::config::Config;
use vidsaver_core::media::{LoopMode, MediaSource};

// ── constants ────────────────────────────────────────────────────

/// Custom window message: VLC playback reached the end.
///
/// Posted from the VLC event callback thread to the window's
/// message loop for safe same-thread restart handling.
pub(crate) const WM_VLC_END_REACHED: u32 = 0x0400 + 100;

/// `libvlc_MediaPlayerEndReached` event type.
const LIBVLC_EVENT_MP_END_REACHED: c_int = 265;

// ── VLC event callback type ──────────────────────────────────────

type VlcEventCb = unsafe extern "C" fn(*const c_void, *mut c_void);

// ── VlcLib: loaded DLL + function pointers ───────────────────────

/// Runtime-loaded `libvlc.dll` with function pointers.
///
/// All fields are `unsafe extern "C"` function pointers loaded via
/// `GetProcAddress`. On `x86_64`, `extern "C"` and `extern "system"`
/// use the same calling convention (Microsoft x64 ABI).
struct VlcLib {
    module: HMODULE,
    // Instance
    vlc_new: unsafe extern "C" fn(c_int, *const *const c_char) -> *mut c_void,
    vlc_release: unsafe extern "C" fn(*mut c_void),
    // Media
    media_new_path: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    media_release: unsafe extern "C" fn(*mut c_void),
    // Media Player
    player_new: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    player_release: unsafe extern "C" fn(*mut c_void),
    player_set_media: unsafe extern "C" fn(*mut c_void, *mut c_void),
    player_play: unsafe extern "C" fn(*mut c_void) -> c_int,
    player_stop: unsafe extern "C" fn(*mut c_void),
    player_set_hwnd: unsafe extern "C" fn(*mut c_void, *mut c_void),
    #[allow(dead_code)]
    // Reason: used by current_time_ms(), called when overlay timer updates are wired.
    player_get_time: unsafe extern "C" fn(*mut c_void) -> i64,
    #[allow(dead_code)]
    // Reason: used by duration_ms(), called when overlay timer updates are wired.
    player_get_length: unsafe extern "C" fn(*mut c_void) -> i64,
    // Audio
    audio_set_mute: unsafe extern "C" fn(*mut c_void, c_int),
    // Events
    player_event_manager: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    event_attach: unsafe extern "C" fn(*mut c_void, c_int, VlcEventCb, *mut c_void) -> c_int,
}

#[allow(unsafe_code)]
impl VlcLib {
    /// Loads `libvlc.dll` and resolves all required function pointers.
    ///
    /// `vlc_path` is checked first in the DLL search order when set.
    ///
    /// # Errors
    ///
    /// Returns an error if the DLL cannot be found or a function is missing.
    fn load(vlc_path: Option<&str>) -> anyhow::Result<Self> {
        let module = load_vlc_library(vlc_path)?;

        // SAFETY: `module` is a valid HMODULE from `LoadLibraryW`.
        // All function pointers are transmuted from `FARPROC` which
        // is `unsafe extern "system" fn() -> isize`. On x86_64 both
        // calling conventions are identical (Microsoft x64 ABI).
        unsafe {
            Ok(Self {
                module,
                vlc_new: load_fn(module, s!("libvlc_new"))?,
                vlc_release: load_fn(module, s!("libvlc_release"))?,
                media_new_path: load_fn(module, s!("libvlc_media_new_path"))?,
                media_release: load_fn(module, s!("libvlc_media_release"))?,
                player_new: load_fn(module, s!("libvlc_media_player_new"))?,
                player_release: load_fn(module, s!("libvlc_media_player_release"))?,
                player_set_media: load_fn(module, s!("libvlc_media_player_set_media"))?,
                player_play: load_fn(module, s!("libvlc_media_player_play"))?,
                player_stop: load_fn(module, s!("libvlc_media_player_stop"))?,
                player_set_hwnd: load_fn(module, s!("libvlc_media_player_set_hwnd"))?,
                player_get_time: load_fn(module, s!("libvlc_media_player_get_time"))?,
                player_get_length: load_fn(module, s!("libvlc_media_player_get_length"))?,
                audio_set_mute: load_fn(module, s!("libvlc_audio_set_mute"))?,
                player_event_manager: load_fn(module, s!("libvlc_media_player_event_manager"))?,
                event_attach: load_fn(module, s!("libvlc_event_attach"))?,
            })
        }
    }
}

use windows::core::s;

#[allow(unsafe_code)]
impl Drop for VlcLib {
    fn drop(&mut self) {
        // SAFETY: `self.module` was returned by `LoadLibraryW`.
        unsafe {
            let _ = FreeLibrary(self.module);
        }
    }
}

// ── VlcHandle: RAII wrapper for VLC opaque pointers ──────────────

/// RAII wrapper for a single VLC opaque pointer (instance, player,
/// or media). Calls the stored release function on drop.
struct VlcHandle {
    ptr: *mut c_void,
    release_fn: unsafe extern "C" fn(*mut c_void),
}

#[allow(unsafe_code)]
impl Drop for VlcHandle {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `ptr` was created by a `libvlc_*_new` function
            // and `release_fn` is the matching `libvlc_*_release`.
            unsafe {
                (self.release_fn)(self.ptr);
            }
        }
    }
}

// ── LoopCounter ──────────────────────────────────────────────────

/// Tracks loop iterations for [`LoopMode::Count`].
///
/// Constructed once when playback starts. [`should_restart`] is
/// called each time VLC fires `MediaPlayerEndReached`.
///
/// [`should_restart`]: LoopCounter::should_restart
struct LoopCounter {
    mode: LoopMode,
    /// Remaining restarts for `Count` mode.
    remaining: u32,
    /// How many times playback has reached the end.
    completed: u32,
}

impl LoopCounter {
    fn new(mode: LoopMode) -> Self {
        let remaining = match mode {
            // Count(n): first play is iteration 1, need n-1 restarts.
            LoopMode::Count(n) => n.saturating_sub(1),
            _ => 0,
        };
        Self {
            mode,
            remaining,
            completed: 0,
        }
    }

    /// Records one completed playback and returns `true` if
    /// playback should restart.
    fn should_restart(&mut self) -> bool {
        self.completed += 1;
        match &self.mode {
            LoopMode::Infinite => true,
            LoopMode::Once => false,
            LoopMode::Count(_) => {
                if self.remaining > 0 {
                    self.remaining -= 1;
                    true
                } else {
                    false
                }
            }
        }
    }

    /// Number of times playback reached the end so far.
    fn completed_count(&self) -> u32 {
        self.completed
    }
}

// ── VlcPlayer ────────────────────────────────────────────────────

/// Video renderer using `LibVLC`.
///
/// Loads `libvlc.dll` at runtime, creates an instance with safety
/// flags, and plays video into the given HWND. Loop restarts are
/// driven by a custom Windows message posted from a VLC callback.
///
/// # Thread safety
///
/// `VlcPlayer` is `!Send` — `LibVLC` requires instance and media
/// player to be created and destroyed on the same thread.
pub struct VlcPlayer {
    // Fields ordered for correct Drop sequence:
    // media → player → instance → lib (DLL freed last).
    media: Option<VlcHandle>,
    player: Option<VlcHandle>,
    instance: Option<VlcHandle>,
    lib: Option<VlcLib>,
    // Playback state
    hwnd: HWND,
    loop_counter: LoopCounter,
    mute: bool,
    media_path: PathBuf,
    /// Prevent `Send` — VLC requires same-thread lifecycle.
    _not_send: PhantomData<*const ()>,
}

impl VlcPlayer {
    /// Creates an uninitialized `VlcPlayer`.
    ///
    /// Call [`init`](Renderer::init) to load VLC and start playback.
    pub fn new() -> Self {
        Self {
            media: None,
            player: None,
            instance: None,
            lib: None,
            hwnd: HWND::default(),
            loop_counter: LoopCounter::new(LoopMode::Once),
            mute: false,
            media_path: PathBuf::new(),
            _not_send: PhantomData,
        }
    }

    /// Called from the message loop when VLC fires `EndReached`.
    ///
    /// Checks the loop counter and restarts playback if needed.
    /// Must be called on the same thread that created the player.
    pub fn handle_end_reached(&mut self) {
        if !self.loop_counter.should_restart() {
            info!(
                completed = self.loop_counter.completed_count(),
                "playback ended, loop mode exhausted",
            );
            return;
        }

        info!(
            loop_iteration = self.loop_counter.completed_count() + 1,
            "restarting playback",
        );
        self.restart_playback();
    }

    /// Returns the current playback time in milliseconds, or -1.
    #[allow(dead_code, unsafe_code)] // Reason: called when overlay timer updates are wired.
    pub fn current_time_ms(&self) -> i64 {
        self.with_player(|lib, player| {
            // SAFETY: `player` is a valid `libvlc_media_player_t`.
            unsafe { (lib.player_get_time)(player) }
        })
        .unwrap_or(-1)
    }

    /// Returns the media duration in milliseconds, or -1.
    #[allow(dead_code, unsafe_code)] // Reason: called when overlay timer updates are wired.
    pub fn duration_ms(&self) -> i64 {
        self.with_player(|lib, player| {
            // SAFETY: `player` is a valid `libvlc_media_player_t`.
            unsafe { (lib.player_get_length)(player) }
        })
        .unwrap_or(-1)
    }

    /// Returns the number of completed playback iterations.
    #[allow(dead_code)] // Reason: called when overlay timer updates are wired.
    pub fn loop_completed(&self) -> u32 {
        self.loop_counter.completed_count()
    }

    /// Returns the mute state.
    #[allow(dead_code)] // Reason: called when overlay timer updates are wired.
    pub fn is_muted(&self) -> bool {
        self.mute
    }
}

// ── Renderer implementation ──────────────────────────────────────

#[allow(unsafe_code)]
impl Renderer for VlcPlayer {
    fn init(&mut self, hwnd: HWND, config: &Config) -> anyhow::Result<()> {
        let (path, loop_mode, mute) = match &config.media_source {
            MediaSource::Video {
                path,
                loop_mode,
                mute,
            } => (path, *loop_mode, *mute),
            MediaSource::Image { .. } => anyhow::bail!("VlcPlayer requires MediaSource::Video"),
        };

        self.hwnd = hwnd;
        self.media_path.clone_from(path);
        self.loop_counter = LoopCounter::new(loop_mode);
        self.mute = mute;

        info!(path = %path.display(), "initializing VLC player");

        // 1. Load libvlc.dll (check config vlc_path first).
        let lib = VlcLib::load(config.vlc_path.as_deref()).context("failed to load libvlc")?;

        // 2. Create VLC instance with safety flags.
        // These flags are stable since VLC 2.x. If a future VLC
        // version removes them, playback still works — VLC silently
        // ignores unknown flags. See CLAUDE.md § LibVLC Safety.
        let args = [
            CString::new("--no-disable-screensaver").expect("no null bytes in flag"),
            CString::new("--no-video-title-show").expect("no null bytes in flag"),
            CString::new("--no-snapshot-preview").expect("no null bytes in flag"),
            // Disable hardware decoding — D3D11VA fails to allocate
            // buffers in our borderless popup window, causing
            // get_buffer() errors. Software decoding is reliable and
            // acceptable for a screensaver.
            CString::new("--avcodec-hw=none").expect("no null bytes in flag"),
        ];
        let arg_ptrs: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();

        info!("creating VLC instance with screensaver-safe flags");

        // SAFETY: `arg_ptrs` are valid CString pointers for the
        // duration of this call. `libvlc_new` copies them internally.
        let instance_ptr = unsafe {
            (lib.vlc_new)(
                c_int::try_from(arg_ptrs.len()).expect("flag count fits c_int"),
                arg_ptrs.as_ptr(),
            )
        };
        anyhow::ensure!(
            !instance_ptr.is_null(),
            "libvlc_new returned null — check VLC installation",
        );

        // 3. Create media player.
        // SAFETY: `instance_ptr` is a valid libvlc instance.
        let player_ptr = unsafe { (lib.player_new)(instance_ptr) };
        anyhow::ensure!(!player_ptr.is_null(), "libvlc_media_player_new failed");

        // 4. Set HWND as video output.
        // SAFETY: `player_ptr` is valid, `hwnd.0` is a valid HWND.
        unsafe {
            (lib.player_set_hwnd)(player_ptr, hwnd.0);
        }

        // 5. Load media.
        let path_str = path
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("media path is not valid UTF-8"))?;
        let path_c = CString::new(path_str).context("media path contains null byte")?;

        // SAFETY: `instance_ptr` is valid, `path_c` is a valid CString.
        let media_ptr = unsafe { (lib.media_new_path)(instance_ptr, path_c.as_ptr()) };
        anyhow::ensure!(!media_ptr.is_null(), "libvlc_media_new_path failed");

        // 6. Set media on player.
        // SAFETY: both pointers are valid.
        unsafe {
            (lib.player_set_media)(player_ptr, media_ptr);
        }

        // 7. Set mute.
        // SAFETY: `player_ptr` is valid.
        unsafe {
            (lib.audio_set_mute)(player_ptr, c_int::from(mute));
        }

        // 8. Attach EndReached callback.
        // SAFETY: `player_ptr` is valid. The callback receives the
        // raw HWND pointer as user_data for `PostMessageW`.
        let em = unsafe { (lib.player_event_manager)(player_ptr) };
        anyhow::ensure!(!em.is_null(), "libvlc_media_player_event_manager failed");

        let attach_result = unsafe {
            (lib.event_attach)(em, LIBVLC_EVENT_MP_END_REACHED, vlc_end_reached_cb, hwnd.0)
        };
        if attach_result != 0 {
            warn!("failed to attach EndReached callback (non-fatal)");
        }

        // 9. Store RAII handles (ordered for correct drop).
        self.media = Some(VlcHandle {
            ptr: media_ptr,
            release_fn: lib.media_release,
        });
        self.player = Some(VlcHandle {
            ptr: player_ptr,
            release_fn: lib.player_release,
        });
        self.instance = Some(VlcHandle {
            ptr: instance_ptr,
            release_fn: lib.vlc_release,
        });
        self.lib = Some(lib);

        // 10. Start playback.
        // SAFETY: `player_ptr` is valid, media is set.
        let play_result =
            unsafe { (self.lib.as_ref().expect("lib just stored").player_play)(player_ptr) };
        anyhow::ensure!(play_result == 0, "libvlc_media_player_play failed");

        info!("VLC playback started");
        Ok(())
    }

    fn render(&self, _hdc: HDC, _rect: &RECT) -> anyhow::Result<()> {
        // VLC manages its own rendering into the HWND.
        Ok(())
    }

    fn on_resize(&mut self, _width: u32, _height: u32) -> anyhow::Result<()> {
        // VLC handles resize automatically when using HWND output.
        Ok(())
    }

    fn cleanup(&mut self) {
        // Stop playback before releasing resources.
        if let Some(lib) = &self.lib
            && let Some(player) = &self.player
        {
            // SAFETY: both pointers are valid.
            #[allow(unsafe_code)]
            unsafe {
                (lib.player_stop)(player.ptr);
            }
        }

        // Drop in correct order: media → player → instance → lib.
        // Taking from Option triggers Drop on each VlcHandle.
        self.media = None;
        self.player = None;
        self.instance = None;
        self.lib = None;
    }

    fn on_playback_ended(&mut self) {
        self.handle_end_reached();
    }

    fn owns_window_surface(&self) -> bool {
        true
    }
}

// ── private helpers ──────────────────────────────────────────────

impl VlcPlayer {
    /// Runs a closure with the lib and player pointer if both exist.
    #[allow(dead_code)] // Reason: called by current_time_ms/duration_ms when overlay timer updates are wired.
    fn with_player<F, T>(&self, f: F) -> Option<T>
    where
        F: FnOnce(&VlcLib, *mut c_void) -> T,
    {
        let lib = self.lib.as_ref()?;
        let player = self.player.as_ref()?;
        Some(f(lib, player.ptr))
    }

    /// Stops and restarts playback for loop handling.
    #[allow(unsafe_code)]
    fn restart_playback(&mut self) {
        let Some(lib) = &self.lib else { return };
        let Some(player) = &self.player else { return };

        // SAFETY: `player.ptr` is a valid media player.
        unsafe {
            (lib.player_stop)(player.ptr);

            // Re-apply mute (persisted across restarts but be safe).
            (lib.audio_set_mute)(player.ptr, c_int::from(self.mute));

            let result = (lib.player_play)(player.ptr);
            if result != 0 {
                error!("failed to restart VLC playback");
            }
        }
    }
}

// ── VLC event callback ───────────────────────────────────────────

/// Called on a VLC internal thread when playback reaches the end.
///
/// Posts [`WM_VLC_END_REACHED`] to the window's message loop so
/// the restart logic runs on the main (creation) thread.
///
/// # Safety
///
/// `user_data` must be a valid `HWND` pointer stored during init.
#[allow(unsafe_code)]
unsafe extern "C" fn vlc_end_reached_cb(_event: *const c_void, user_data: *mut c_void) {
    let hwnd = HWND(user_data);
    // SAFETY: `PostMessageW` is thread-safe by design.
    let _ = unsafe { PostMessageW(hwnd, WM_VLC_END_REACHED, WPARAM(0), LPARAM(0)) };
}

// ── DLL loading ──────────────────────────────────────────────────

/// Locates and loads `libvlc.dll`.
///
/// Search order:
/// 1. Config `vlc_path` (when provided).
/// 2. Standard `LoadLibraryW` search (PATH, application dir, system dirs).
/// 3. `LIBVLC_PATH` environment variable.
/// 4. Standard VLC installation directories.
#[allow(unsafe_code)]
fn load_vlc_library(vlc_path: Option<&str>) -> anyhow::Result<HMODULE> {
    // Try config vlc_path first.
    if let Some(dir) = vlc_path
        && let Some(module) = try_load_from_dir(dir)
    {
        return Ok(module);
    }

    // Try standard search (works when VLC dir is in PATH).
    if let Ok(module) = unsafe { LoadLibraryW(windows::core::w!("libvlc")) } {
        info!("loaded libvlc.dll from standard search path");
        return Ok(module);
    }

    // Try LIBVLC_PATH env var.
    if let Ok(dir) = std::env::var("LIBVLC_PATH")
        && let Some(module) = try_load_from_dir(&dir)
    {
        return Ok(module);
    }

    // Try standard VLC installation directories.
    for dir in vlc_search_dirs() {
        if let Some(module) = try_load_from_dir(&dir) {
            return Ok(module);
        }
    }

    anyhow::bail!(
        "libvlc.dll not found. Install VLC media player \
         (https://www.videolan.org/) or set LIBVLC_PATH \
         to the directory containing libvlc.dll."
    )
}

/// Attempts to load `libvlc.dll` from a specific directory.
///
/// Temporarily sets the DLL search directory so that `libvlccore.dll`
/// and other VLC dependencies are found alongside `libvlc.dll`.
#[allow(unsafe_code)]
fn try_load_from_dir(dir: &str) -> Option<HMODULE> {
    let dll_path = std::path::Path::new(dir).join("libvlc.dll");
    if !dll_path.exists() {
        return None;
    }

    let wide_dir: Vec<u16> = dir.encode_utf16().chain(std::iter::once(0)).collect();
    let wide_path: Vec<u16> = dll_path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    // SAFETY: `SetDllDirectoryW` with a valid wide string.
    unsafe {
        let _ = SetDllDirectoryW(windows::core::PCWSTR(wide_dir.as_ptr()));
    }

    // SAFETY: `LoadLibraryW` with a valid wide path.
    let result = unsafe { LoadLibraryW(windows::core::PCWSTR(wide_path.as_ptr())) };

    // Reset DLL search directory.
    // SAFETY: NULL resets to default search order.
    unsafe {
        let _ = SetDllDirectoryW(windows::core::PCWSTR(std::ptr::null()));
    }

    match result {
        Ok(module) => {
            info!(dir, "loaded libvlc.dll");
            Some(module)
        }
        Err(e) => {
            warn!(dir, error = %e, "libvlc.dll found but failed to load");
            None
        }
    }
}

/// Returns standard VLC installation directories to search.
fn vlc_search_dirs() -> Vec<String> {
    let mut dirs = Vec::new();
    if let Ok(pf) = std::env::var("ProgramFiles") {
        dirs.push(format!("{pf}\\VideoLAN\\VLC"));
    }
    if let Ok(pf) = std::env::var("ProgramFiles(x86)") {
        dirs.push(format!("{pf}\\VideoLAN\\VLC"));
    }
    dirs
}

/// Loads a function pointer from a DLL module by name.
///
/// # Safety
///
/// `module` must be a valid `HMODULE`. The caller must ensure the
/// target type `T` matches the actual function signature.
#[allow(unsafe_code)]
unsafe fn load_fn<T>(module: HMODULE, name: PCSTR) -> anyhow::Result<T> {
    // SAFETY: `module` is valid, `name` is a null-terminated PCSTR.
    let proc = unsafe { GetProcAddress(module, name) }.ok_or_else(|| {
        // Extract function name for the error message.
        let name_str = unsafe { name.to_string() }.unwrap_or_default();
        anyhow::anyhow!("libvlc: missing function: {name_str}")
    })?;

    // SAFETY: `FARPROC` and `T` are both function pointers (same size).
    // On x86_64 `extern "system"` and `extern "C"` are identical.
    Ok(unsafe { std::mem::transmute_copy(&proc) })
}

// ── tests ────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ── LoopCounter ──────────────────────────────────────────────

    #[test]
    fn test_loop_once_no_restart() {
        let mut counter = LoopCounter::new(LoopMode::Once);
        assert!(!counter.should_restart());
        assert_eq!(counter.completed_count(), 1);
    }

    #[test]
    fn test_loop_infinite_always_restarts() {
        let mut counter = LoopCounter::new(LoopMode::Infinite);
        for i in 1..=100 {
            assert!(counter.should_restart());
            assert_eq!(counter.completed_count(), i);
        }
    }

    #[test]
    fn test_loop_count_three_plays_three_times() {
        let mut counter = LoopCounter::new(LoopMode::Count(3));
        // 1st end → restart for 2nd play
        assert!(counter.should_restart());
        assert_eq!(counter.completed_count(), 1);
        // 2nd end → restart for 3rd play
        assert!(counter.should_restart());
        assert_eq!(counter.completed_count(), 2);
        // 3rd end → stop
        assert!(!counter.should_restart());
        assert_eq!(counter.completed_count(), 3);
    }

    #[test]
    fn test_loop_count_one_like_once() {
        let mut counter = LoopCounter::new(LoopMode::Count(1));
        assert!(!counter.should_restart());
        assert_eq!(counter.completed_count(), 1);
    }

    #[test]
    fn test_loop_count_zero_like_once() {
        let mut counter = LoopCounter::new(LoopMode::Count(0));
        assert!(!counter.should_restart());
        assert_eq!(counter.completed_count(), 1);
    }

    #[test]
    fn test_loop_counter_tracks_completed() {
        let mut counter = LoopCounter::new(LoopMode::Count(5));
        for _ in 0..4 {
            assert!(counter.should_restart());
        }
        assert!(!counter.should_restart());
        assert_eq!(counter.completed_count(), 5);
    }

    // ── VlcPlayer lifecycle ──────────────────────────────────────

    #[test]
    fn test_vlc_player_new_is_uninitialized() {
        let player = VlcPlayer::new();
        assert!(player.lib.is_none());
        assert!(player.player.is_none());
        assert!(player.instance.is_none());
        assert!(player.media.is_none());
        assert_eq!(player.current_time_ms(), -1);
        assert_eq!(player.duration_ms(), -1);
    }

    #[test]
    fn test_vlc_player_cleanup_on_uninitialized() {
        let mut player = VlcPlayer::new();
        // cleanup on uninitialized player must not panic.
        player.cleanup();
        assert!(player.lib.is_none());
    }
}
