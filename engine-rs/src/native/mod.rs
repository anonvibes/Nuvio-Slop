//! Native area: the video player's native side (player_bridge.dll through its plain C interface),
//! the player host window, fullscreen, picture-in-picture, seek-bar thumbnails and window chrome.
//! Ports NativePlayerBridge.kt, NativePlayerController.kt, NativePlayerHost.kt, EmbeddedTauriPlayerHost.kt,
//! EmbeddedPlaybackWindow.kt and the native half of NativePlayback.kt / PlayerEngine.desktop.kt.
//!
//! Windows only for now; on macOS every entry point answers `NativeError::Unsupported`.
//!
//! Threading: `attach` and `release` block for up to a few seconds (the native player waits on its own
//! UI thread); call them from `spawn_blocking`. Never call them on the thread that pumps the host
//! window's messages (the Tauri main thread for an embedded player).

use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::Mutex;

use crate::core::Core;

pub mod controls_page;
pub mod desktop_controller;
pub mod engine;
pub mod errors;
#[cfg(windows)]
pub mod ffi;
pub mod host_window;
pub mod player;
pub mod seekr;
pub mod session;
pub mod stream_startup_warmup;
pub mod thumbnails;
pub mod user_agent;
#[cfg(windows)]
mod win32;

pub use desktop_controller::DesktopEngineController;
pub use engine::PlayerEngineController;
pub use host_window::{HostWindow, HostWindowEvent, HostWindowOptions};
pub use player::{MpvSubtitleStyle, MpvTrack, ResizeMode};
pub use session::{
    AttachRequest, Chapter, PlaybackSnapshot, PlayerEvent, PlayerEventSink, PlayerSession, SeekPreview, Track,
};

#[cfg(windows)]
pub use ffi::Library;

/// Stand-in for the loaded player_bridge library where there is none.
#[cfg(not(windows))]
pub struct Library;

#[cfg(not(windows))]
impl Library {
    pub fn load(_extra_directories: &[PathBuf]) -> Result<Self, NativeError> {
        Err(NativeError::Unsupported)
    }
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum NativeError {
    #[error("The built-in player is not supported on this system yet.")]
    Unsupported,
    #[error("Native player failed to load: {0}")]
    LoadFailed(String),
    #[error("{0}")]
    CreateFailed(String),
    #[error("There is no window to show the player in.")]
    NoHostWindow,
    #[error("Player window: {0}")]
    Window(String),
    #[error("Playback was closed.")]
    Released,
    #[error("Player page: {0}")]
    ControlsPage(String),
}

/// Storage of the remembered volume (DesktopPlayerVolumeStorage).
const VOLUME_STORE: &str = "nuvio_player_runtime";
const VOLUME_KEY: &str = "volume_level";

/// The Tauri window the shell gave for an in-window player (EmbeddedTauriPlayerHost).
#[derive(Default)]
struct EmbeddedHost {
    hwnd: Option<isize>,
    fullscreen: bool,
    toggle_fullscreen: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// Where the current player lives.
enum Host {
    /// A child of the Tauri window.
    Embedded,
    /// A window of our own (no Tauri window given).
    Own { window: HostWindow, fullscreen: Arc<Mutex<bool>> },
}

struct Current {
    session: PlayerSession,
    host: Host,
}

pub struct Service {
    core: Arc<Core>,
    library: Mutex<Option<Result<Arc<Library>, NativeError>>>,
    controls_page_url: Mutex<Option<String>>,
    embedded: Mutex<EmbeddedHost>,
    current: Mutex<Option<Current>>,
    resize_mode: Mutex<ResizeMode>,
    /// Extra folders to look for player_bridge.dll in (e.g. the app's resources folder).
    library_directories: Mutex<Vec<PathBuf>>,
}

impl Service {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            library: Mutex::new(None),
            controls_page_url: Mutex::new(None),
            embedded: Mutex::new(EmbeddedHost::default()),
            current: Mutex::new(None),
            resize_mode: Mutex::new(ResizeMode::Fit),
            library_directories: Mutex::new(Vec::new()),
        }
    }

    /// True where the built-in player exists at all (Windows).
    pub fn is_supported() -> bool {
        cfg!(windows)
    }

    /// Adds a folder to search for player_bridge.dll before the defaults. Call before the first load.
    pub fn add_library_directory(&self, directory: PathBuf) {
        self.library_directories.lock().push(directory);
    }

    /// Loads player_bridge.dll once; later calls return the same result (NativePlayerBridge.ensureLoaded).
    pub fn library(&self) -> Result<Arc<Library>, NativeError> {
        let mut slot = self.library.lock();
        if slot.is_none() {
            let loaded = Library::load(&self.library_directories.lock()).map(Arc::new);
            if let Err(error) = &loaded {
                crate::core::log::line("NativePlayer", &format!("native player library failed to load: {error}"));
            }
            *slot = Some(loaded);
        }
        slot.clone().expect("set above")
    }

    pub fn ensure_loaded(&self) -> Result<(), NativeError> {
        self.library().map(|_| ())
    }

    /// The controls page URL, exporting the page into the cache on first use.
    pub fn controls_page_url(&self) -> Result<String, NativeError> {
        let mut slot = self.controls_page_url.lock();
        if let Some(url) = slot.as_ref() {
            return Ok(url.clone());
        }
        let url = controls_page::export(self.core.storage.cache_dir())
            .map_err(|error| NativeError::ControlsPage(error.to_string()))?;
        *slot = Some(url.clone());
        Ok(url)
    }

    /// preloadNativePlayerBridgeAsync: load the DLL, export the page and warm WebView2 once, on a
    /// background thread, so the first playback starts faster.
    pub fn preload_async(self: &Arc<Self>) {
        static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if STARTED.swap(true, std::sync::atomic::Ordering::AcqRel) {
            return;
        }
        let service = self.clone();
        let _ = std::thread::Builder::new().name("nuvio-native-player-bridge-preload".into()).spawn(move || {
            let Ok(page) = service.controls_page_url() else { return };
            #[cfg(windows)]
            if let Ok(library) = service.library() {
                let page = ffi::c_string(&page);
                unsafe {
                    (library.fns.warmup_webview2)(page.as_ptr());
                    (library.fns.shutdown_webview2_warmup)();
                }
            }
            #[cfg(not(windows))]
            let _ = page;
        });
    }

    // ---- the Tauri window (EmbeddedTauriPlayerHost) ----

    /// The shell's window for the next playback, its fullscreen state and how to toggle it.
    pub fn begin_embedded_host(
        &self,
        window_hwnd: Option<isize>,
        initial_fullscreen: bool,
        toggle_fullscreen: Option<Arc<dyn Fn() + Send + Sync>>,
    ) {
        let mut embedded = self.embedded.lock();
        embedded.hwnd = window_hwnd.filter(|&h| h != 0);
        embedded.fullscreen = embedded.hwnd.is_some() && initial_fullscreen;
        embedded.toggle_fullscreen = toggle_fullscreen;
    }

    /// The shell owns its window; closing playback keeps its mode.
    pub fn clear_embedded_host(&self) {
        *self.embedded.lock() = EmbeddedHost::default();
    }

    pub fn is_embedded(&self) -> bool {
        self.embedded.lock().hwnd.is_some()
    }

    /// The shell reports its fullscreen state; the controls page is told.
    pub fn update_embedded_fullscreen(&self, fullscreen: bool) {
        {
            let mut embedded = self.embedded.lock();
            if embedded.hwnd.is_none() || embedded.fullscreen == fullscreen {
                return;
            }
            embedded.fullscreen = fullscreen;
        }
        if let Some(session) = self.current() {
            session.notify_fullscreen_changed(fullscreen);
        }
    }

    /// isDesktopAppFullscreen for the current player.
    pub fn is_fullscreen(&self) -> bool {
        match self.current.lock().as_ref().map(|c| &c.host) {
            Some(Host::Own { fullscreen, .. }) => *fullscreen.lock(),
            _ => self.embedded.lock().fullscreen,
        }
    }

    // ---- playback ----

    /// Starts a player: inside the Tauri window when one was given (`begin_embedded_host`), otherwise in a
    /// window of its own titled `title`. Replaces any running player. Blocking.
    pub fn attach(&self, title: &str, request: AttachRequest, events: PlayerEventSink) -> Result<PlayerSession, NativeError> {
        if !Self::is_supported() {
            return Err(NativeError::Unsupported);
        }
        let library = self.library()?;
        let controls_page_url = self.controls_page_url()?;
        self.release();

        let embedded_hwnd = self.embedded.lock().hwnd;
        let (host_hwnd, host, sink): (isize, Host, PlayerEventSink) = match embedded_hwnd {
            Some(hwnd) => (hwnd, Host::Embedded, events),
            None => {
                let fullscreen = Arc::new(Mutex::new(false));
                let session_slot: Arc<Mutex<Option<PlayerSession>>> = Arc::new(Mutex::new(None));
                let slot = session_slot.clone();
                let window_events = events.clone();
                let window = HostWindow::open(
                    HostWindowOptions { title: title.to_string(), ..Default::default() },
                    Arc::new(move |event| match event {
                        HostWindowEvent::Resized(..) => {
                            if let Some(session) = slot.lock().clone() {
                                session.refresh_layout();
                            }
                        }
                        // Through the session queue: never answer on this thread, which must keep pumping.
                        HostWindowEvent::CloseRequested => match slot.lock().clone() {
                            Some(session) => session.post_event(PlayerEvent::HostCloseRequested),
                            None => {
                                let events = window_events.clone();
                                let _ = std::thread::spawn(move || events(PlayerEvent::HostCloseRequested));
                            }
                        },
                        HostWindowEvent::Focused => {
                            if let Some(session) = slot.lock().clone() {
                                session.request_focus();
                            }
                        }
                        HostWindowEvent::ToggleFullscreen | HostWindowEvent::CursorActivity => {}
                    }),
                )?;
                let hwnd = window.hwnd();
                let sink = events.clone();
                let started = Self::start_session(&library, hwnd, controls_page_url, request, self.remembered_volume(), *self.resize_mode.lock(), sink, self.volume_saver());
                match started {
                    Ok(session) => {
                        *session_slot.lock() = Some(session.clone());
                        let fs = fullscreen.clone();
                        let lib = library.clone();
                        let weak_session = session.clone();
                        session.set_fullscreen_handler(Some(Arc::new(move || {
                            let next = !*fs.lock();
                            if set_borderless_fullscreen(&lib, hwnd, next) {
                                *fs.lock() = next;
                                weak_session.notify_fullscreen_changed(next);
                            }
                        })));
                        *self.current.lock() = Some(Current { session: session.clone(), host: Host::Own { window, fullscreen } });
                        return Ok(session);
                    }
                    Err(error) => {
                        window.close();
                        return Err(error);
                    }
                }
            }
        };
        let session = Self::start_session(
            &library,
            host_hwnd,
            controls_page_url,
            request,
            self.remembered_volume(),
            *self.resize_mode.lock(),
            sink,
            self.volume_saver(),
        )?;
        let toggle = self.embedded.lock().toggle_fullscreen.clone();
        session.set_fullscreen_handler(toggle);
        *self.current.lock() = Some(Current { session: session.clone(), host });
        Ok(session)
    }

    #[allow(clippy::too_many_arguments)]
    fn start_session(
        library: &Arc<Library>,
        host_hwnd: isize,
        controls_page_url: String,
        request: AttachRequest,
        remembered_volume: f32,
        resize_mode: ResizeMode,
        sink: PlayerEventSink,
        on_volume_saved: Box<dyn Fn(f32) + Send + Sync>,
    ) -> Result<PlayerSession, NativeError> {
        PlayerSession::start(library.clone(), host_hwnd, controls_page_url, request, remembered_volume, resize_mode, sink, on_volume_saved)
    }

    /// The running player, if any.
    pub fn current(&self) -> Option<PlayerSession> {
        self.current.lock().as_ref().map(|c| c.session.clone())
    }

    /// Stops the running player and closes its own window (the Tauri window is left alone). Blocking.
    pub fn release(&self) {
        let current = self.current.lock().take();
        if let Some(current) = current {
            current.session.release();
            if let Host::Own { window, fullscreen } = current.host {
                #[cfg(windows)]
                if *fullscreen.lock() {
                    if let Ok(library) = self.library() {
                        set_borderless_fullscreen(&library, window.hwnd(), false);
                    }
                }
                #[cfg(not(windows))]
                let _ = fullscreen;
                window.close();
            }
        }
    }

    /// The picture size the next player starts with.
    pub fn resize_mode(&self) -> ResizeMode {
        *self.resize_mode.lock()
    }

    /// The resize mode used for the next players too (rememberedResizeMode).
    pub fn set_resize_mode(&self, mode: ResizeMode) {
        *self.resize_mode.lock() = mode;
        if let Some(session) = self.current() {
            session.set_resize_mode(mode);
        }
    }

    /// Toggles fullscreen for the current player: the shell's toggle when embedded, otherwise our window.
    pub fn toggle_fullscreen(&self) {
        let embedded_toggle = {
            let embedded = self.embedded.lock();
            embedded.hwnd.and(embedded.toggle_fullscreen.clone())
        };
        if let Some(toggle) = embedded_toggle {
            toggle();
            return;
        }
        let state = self.current.lock().as_ref().and_then(|c| match &c.host {
            Host::Own { window, fullscreen } => Some((window.hwnd(), fullscreen.clone(), c.session.clone())),
            Host::Embedded => None,
        });
        if let (Some((hwnd, fullscreen, session)), Ok(library)) = (state, self.library()) {
            let next = !*fullscreen.lock();
            if set_borderless_fullscreen(&library, hwnd, next) {
                *fullscreen.lock() = next;
                session.notify_fullscreen_changed(next);
            }
        }
    }

    // ---- remembered volume (DesktopPlayerVolumeStorage) ----

    pub fn remembered_volume(&self) -> f32 {
        self.core
            .storage
            .store(VOLUME_STORE)
            .get_float(VOLUME_KEY)
            .map(session::coerce_volume)
            .unwrap_or(1.0)
    }

    fn volume_saver(&self) -> Box<dyn Fn(f32) + Send + Sync> {
        let store = self.core.storage.store(VOLUME_STORE);
        Box::new(move |level| store.put_float(VOLUME_KEY, session::coerce_volume(level)))
    }

    // ---- window helpers (also used by the shell-facing code) ----

    /// applyNativeDesktopWindowChrome: dark title bar and colours; erase to black.
    pub fn apply_window_chrome(&self, hwnd: isize, dark_mode: bool, caption_rgb: i32, border_rgb: i32, text_rgb: i32) -> Result<(), NativeError> {
        #[cfg(windows)]
        {
            let library = self.library()?;
            unsafe { (library.fns.apply_window_chrome)(hwnd as i64, dark_mode as i32, caption_rgb, border_rgb, text_rgb) };
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (hwnd, dark_mode, caption_rgb, border_rgb, text_rgb);
            Err(NativeError::Unsupported)
        }
    }

    /// Keeps a helper window out of Alt+Tab (excludeEmbeddedPlaybackWindowFromTaskSwitcher).
    pub fn exclude_window_from_task_switcher(&self, hwnd: isize) -> Result<(), NativeError> {
        #[cfg(windows)]
        {
            let library = self.library()?;
            unsafe { (library.fns.exclude_window_from_task_switcher)(hwnd as i64) };
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = hwnd;
            Err(NativeError::Unsupported)
        }
    }

    /// Borderless fullscreen on the window's monitor, or back to its earlier placement.
    pub fn set_window_borderless_fullscreen(&self, hwnd: isize, fullscreen: bool) -> Result<bool, NativeError> {
        let library = self.library()?;
        Ok(set_borderless_fullscreen(&library, hwnd, fullscreen))
    }

    /// The PiP window keeps this aspect ratio while resized.
    pub fn set_window_aspect_ratio(&self, hwnd: isize, ratio: f32) -> Result<(), NativeError> {
        #[cfg(windows)]
        {
            let library = self.library()?;
            unsafe { (library.fns.set_window_aspect_ratio)(hwnd as i64, ratio) };
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (hwnd, ratio);
            Err(NativeError::Unsupported)
        }
    }

    /// Keeps the display awake during playback.
    pub fn set_display_sleep_inhibited(&self, inhibited: bool) -> Result<bool, NativeError> {
        #[cfg(windows)]
        {
            let library = self.library()?;
            Ok(unsafe { (library.fns.set_windows_display_sleep_inhibited)(inhibited as i32) } != 0)
        }
        #[cfg(not(windows))]
        {
            let _ = inhibited;
            Err(NativeError::Unsupported)
        }
    }
}

#[cfg(windows)]
fn set_borderless_fullscreen(library: &Library, hwnd: isize, fullscreen: bool) -> bool {
    unsafe { (library.fns.set_window_borderless_fullscreen)(hwnd as i64, fullscreen as i32, 0, 0, 0, 0) != 0 }
}

#[cfg(not(windows))]
fn set_borderless_fullscreen(_: &Library, _: isize, _: bool) -> bool {
    false
}

/// desktopPipBoundsForAspectRatio: (x, y, width, height) of a PiP window at the top right of `bounds`.
pub fn pip_bounds_for_aspect_ratio(bounds: (i32, i32, i32, i32), ratio: f32) -> Option<(i32, i32, i32, i32)> {
    if !ratio.is_finite() || ratio <= 0.0 {
        return None;
    }
    let (x, y, w, _) = bounds;
    let width = w.max(320).max((180.0 * ratio as f64).ceil() as i32);
    let height = ((width as f32 / ratio).round() as i32).max(180);
    Some((x + w - width, y, width, height))
}

/// Called once at startup. The native area registers no bridge methods of its own: the player runtime
/// (`playback.*`) drives it through `app.native`. Warms the player early, as the Kotlin bridge did at start
/// (real app only; tests never load the DLL from here).
pub fn register(app: &Arc<crate::app::App>, _bridge: &crate::bridge::Bridge) {
    // Only for the real app: the warm-up starts WebView2, whose data folder is under %LOCALAPPDATA%\\Nuvio.
    if Service::is_supported() && app.core.real {
        app.native.preload_async();
    }
}

// Kotlin names, so other areas can call this area by them (PORTING.md section 2).
pub type NativePlayerController = PlayerSession;
/// The Kotlin type lives in player_runtime (PlayerModels.kt); `PlaybackSnapshot` converts into it with `.into()`.
pub use crate::player_runtime::PlayerPlaybackSnapshot;
pub type NativeMpvTrack = MpvTrack;
pub use session::PlayerControlsAction;
pub use user_agent as desktop_playback_user_agent;
pub use thumbnails::SeekPreviewThumbnailer;
