//! Loader for the plain C interface of player_bridge.dll
//! (composeApp/src/desktopMain/native/windows/player_bridge_capi.inc). Port of the loading half of
//! NativePlayerBridge.kt: find the DLL, load its runtime neighbours first, then resolve every symbol.
#![cfg(windows)]

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::{Path, PathBuf};

use super::NativeError;

pub type EventCallback = unsafe extern "C" fn(user: *mut c_void, kind: *const c_char, value: f64);
pub type LogCallback = unsafe extern "C" fn(user: *mut c_void, prefix: *const c_char, level: c_int, text: *const c_char);

type Str = *const c_char;
type StrArray = *const *const c_char;
type OwnedStr = *mut c_char;

/// The C interface version this loader was written against (`nuvio_player_capi_version`).
pub const CAPI_VERSION: c_int = 1;

pub const LIBRARY_NAME: &str = "player_bridge.dll";

/// Same list, same order as NativePlayerBridge.windowsNativeRuntimeDependencyNames.
const RUNTIME_DEPENDENCIES: &[&str] = &[
    "vcruntime140.dll",
    "vcruntime140_1.dll",
    "msvcp140.dll",
    "msvcp140_1.dll",
    "msvcp140_2.dll",
    "msvcp140_atomic_wait.dll",
    "msvcp140_codecvt_ids.dll",
    "concrt140.dll",
    "WebView2Loader.dll",
];

macro_rules! bridge_fns {
    ($( $field:ident = $sym:literal : fn($($arg:ty),*) $(-> $ret:ty)? ;)*) => {
        /// Raw entry points. All are thread-safe on the native side; a stale handle is a no-op.
        #[allow(clippy::type_complexity)]
        pub struct Fns {
            $( pub $field: unsafe extern "C" fn($($arg),*) $(-> $ret)?, )*
        }

        impl Fns {
            unsafe fn resolve(library: &libloading::Library) -> Result<Self, String> {
                Ok(Self {
                    $( $field: *library
                        .get::<unsafe extern "C" fn($($arg),*) $(-> $ret)?>(concat!($sym, "\0").as_bytes())
                        .map_err(|error| format!("{}: {error}", $sym))?, )*
                })
            }
        }
    };
}

bridge_fns! {
    capi_version = "nuvio_player_capi_version": fn() -> c_int;
    free_string = "nuvio_player_free_string": fn(OwnedStr);
    create = "nuvio_player_create": fn(
        i64, Str, StrArray, c_int, Str, Str, Str, c_int, c_int, i64, Str, c_int, c_int, c_int,
        Option<EventCallback>, Option<LogCallback>, *mut c_void, *mut c_char, c_int
    ) -> i64;
    dispose = "nuvio_player_dispose": fn(i64);
    update_controls = "nuvio_player_update_controls": fn(i64, Str);
    refresh_layout = "nuvio_player_refresh_layout": fn(i64);
    evaluate_controls_script = "nuvio_player_evaluate_controls_script": fn(i64, Str);
    seek_thumbnailer_create = "nuvio_player_seek_thumbnailer_create": fn(Str, StrArray, c_int) -> i64;
    seek_thumbnailer_frame = "nuvio_player_seek_thumbnailer_frame": fn(i64, i64, Str, i64) -> i64;
    seek_thumbnailer_destroy = "nuvio_player_seek_thumbnailer_destroy": fn(i64);
    set_now_playing_metadata = "nuvio_player_set_now_playing_metadata": fn(i64, Str, Str, Str);
    request_focus = "nuvio_player_request_focus": fn(i64);
    set_window_aspect_ratio = "nuvio_player_set_window_aspect_ratio": fn(i64, f32);
    set_window_resizable = "nuvio_player_set_window_resizable": fn(i64, c_int);
    exclude_window_from_task_switcher = "nuvio_player_exclude_window_from_task_switcher": fn(i64);
    enter_picture_in_picture = "nuvio_player_enter_picture_in_picture": fn(i64, Str, f32) -> c_int;
    update_picture_in_picture = "nuvio_player_update_picture_in_picture": fn(i64, Str, f32);
    close_picture_in_picture = "nuvio_player_close_picture_in_picture": fn(i64);
    layout_native_subviews = "nuvio_player_layout_native_subviews": fn(i64);
    reparent_surface = "nuvio_player_reparent_surface": fn(i64, i64) -> c_int;
    set_paused = "nuvio_player_set_paused": fn(i64, c_int);
    seek_to = "nuvio_player_seek_to": fn(i64, i64);
    seek_by = "nuvio_player_seek_by": fn(i64, i64);
    set_speed = "nuvio_player_set_speed": fn(i64, f32);
    set_volume = "nuvio_player_set_volume": fn(i64, f32);
    set_resize_mode = "nuvio_player_set_resize_mode": fn(i64, c_int);
    duration_ms = "nuvio_player_duration_ms": fn(i64) -> i64;
    position_ms = "nuvio_player_position_ms": fn(i64) -> i64;
    buffered_position_ms = "nuvio_player_buffered_position_ms": fn(i64) -> i64;
    is_loading = "nuvio_player_is_loading": fn(i64) -> c_int;
    is_ended = "nuvio_player_is_ended": fn(i64) -> c_int;
    is_paused = "nuvio_player_is_paused": fn(i64) -> c_int;
    speed = "nuvio_player_speed": fn(i64) -> f32;
    audio_tracks_json = "nuvio_player_audio_tracks_json": fn(i64) -> OwnedStr;
    subtitle_tracks_json = "nuvio_player_subtitle_tracks_json": fn(i64) -> OwnedStr;
    string_property = "nuvio_player_string_property": fn(i64, Str) -> OwnedStr;
    select_audio_track = "nuvio_player_select_audio_track": fn(i64, c_int);
    set_audio_languages = "nuvio_player_set_audio_languages": fn(i64, Str);
    select_subtitle_track = "nuvio_player_select_subtitle_track": fn(i64, c_int);
    add_subtitle_url = "nuvio_player_add_subtitle_url": fn(i64, Str);
    clear_external_subtitles = "nuvio_player_clear_external_subtitles": fn(i64);
    clear_external_subtitles_and_select = "nuvio_player_clear_external_subtitles_and_select": fn(i64, c_int);
    apply_window_chrome = "nuvio_player_apply_window_chrome": fn(i64, c_int, c_int, c_int, c_int);
    set_window_borderless_fullscreen = "nuvio_player_set_window_borderless_fullscreen": fn(i64, c_int, c_int, c_int, c_int, c_int) -> c_int;
    set_subtitle_visible = "nuvio_player_set_subtitle_visible": fn(i64, c_int);
    set_subtitle_delay_ms = "nuvio_player_set_subtitle_delay_ms": fn(i64, c_int);
    apply_subtitle_style = "nuvio_player_apply_subtitle_style": fn(i64, Str, Str, Str, f32, c_int, f32, c_int, c_int, c_int);
    set_subtitle_appearance = "nuvio_player_set_subtitle_appearance": fn(i64, Str, Str, Str, f32, f32);
    warmup_webview2 = "nuvio_player_warmup_webview2": fn(Str) -> c_int;
    shutdown_webview2_warmup = "nuvio_player_shutdown_webview2_warmup": fn();
    set_windows_display_sleep_inhibited = "nuvio_player_set_windows_display_sleep_inhibited": fn(c_int) -> c_int;
}

/// The loaded DLL. Kept for the life of the process (the native side owns threads that call back).
pub struct Library {
    pub fns: Fns,
    pub directory: PathBuf,
    _library: libloading::Library,
    _dependencies: Vec<libloading::Library>,
}

impl Library {
    /// Loads from the first directory that holds player_bridge.dll, in this order: `NUVIO_PLAYER_BRIDGE_DIR`,
    /// the extra directories given, next to the running program, and a local engine-rs/native-build.
    pub fn load(extra_directories: &[PathBuf]) -> Result<Self, NativeError> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(dir) = std::env::var_os("NUVIO_PLAYER_BRIDGE_DIR") {
            candidates.push(PathBuf::from(dir));
        }
        candidates.extend(extra_directories.iter().cloned());
        if let Some(exe_dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
            candidates.push(exe_dir.clone());
            candidates.push(exe_dir.join("native").join("windows"));
        }
        candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("native-build"));
        candidates.push(PathBuf::from("composeApp/build/native/windows"));

        let directory = candidates
            .into_iter()
            .find(|dir| dir.join(LIBRARY_NAME).is_file())
            .ok_or_else(|| NativeError::LoadFailed(format!("Native player library not found: windows/{LIBRARY_NAME}")))?;

        let dependencies = RUNTIME_DEPENDENCIES
            .iter()
            .map(|name| directory.join(name))
            .filter(|path| path.is_file())
            .filter_map(|path| match unsafe { load_with_search_path(&path) } {
                Ok(library) => Some(library),
                Err(error) => {
                    crate::core::log::line("NativePlayer", &format!("skipping runtime dependency {}: {error}", path.display()));
                    None
                }
            })
            .collect();

        let library = unsafe { load_with_search_path(&directory.join(LIBRARY_NAME)) }
            .map_err(|error| NativeError::LoadFailed(error.to_string()))?;
        let fns = unsafe { Fns::resolve(&library) }.map_err(|missing| {
            NativeError::LoadFailed(format!("player_bridge.dll has no C interface (rebuild it): {missing}"))
        })?;
        let version = unsafe { (fns.capi_version)() };
        if version != CAPI_VERSION {
            return Err(NativeError::LoadFailed(format!(
                "player_bridge.dll C interface version {version}, expected {CAPI_VERSION}"
            )));
        }
        Ok(Self { fns, directory, _library: library, _dependencies: dependencies })
    }

    /// Takes ownership of a string returned by the DLL.
    pub fn take_string(&self, value: *mut c_char) -> String {
        if value.is_null() {
            return String::new();
        }
        let text = unsafe { CStr::from_ptr(value) }.to_string_lossy().into_owned();
        unsafe { (self.fns.free_string)(value) };
        text
    }
}

/// libmpv-2.dll and WebView2Loader.dll sit next to player_bridge.dll: let Windows look there.
unsafe fn load_with_search_path(path: &Path) -> Result<libloading::Library, libloading::Error> {
    libloading::os::windows::Library::load_with_flags(path, super::win32::LOAD_WITH_ALTERED_SEARCH_PATH)
        .map(libloading::Library::from)
}

/// A UTF-8 C string; interior NULs (never valid in these values) are dropped.
pub fn c_string(value: &str) -> CString {
    CString::new(value.replace('\0', "")).unwrap_or_default()
}

/// Owned C strings plus the pointer array the DLL reads.
pub struct CStringArray {
    _owned: Vec<CString>,
    pointers: Vec<*const c_char>,
}

impl CStringArray {
    pub fn new(values: &[String]) -> Self {
        let owned: Vec<CString> = values.iter().map(|value| c_string(value)).collect();
        let pointers = owned.iter().map(|value| value.as_ptr()).collect();
        Self { _owned: owned, pointers }
    }

    pub fn as_ptr(&self) -> *const *const c_char {
        if self.pointers.is_empty() {
            std::ptr::null()
        } else {
            self.pointers.as_ptr()
        }
    }

    pub fn len(&self) -> c_int {
        self.pointers.len() as c_int
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Loads the DLL built by native-build/build-player-bridge.cmd when it is there, and calls the entry
    /// points that open nothing (handle 0 is a no-op on the native side).
    #[test]
    fn loads_the_local_build_and_answers_no_op_calls() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("native-build");
        if !dir.join(LIBRARY_NAME).is_file() {
            eprintln!("skipped: no local player_bridge.dll");
            return;
        }
        let library = Library::load(&[dir]).expect("player_bridge.dll loads");
        unsafe {
            assert_eq!((library.fns.capi_version)(), CAPI_VERSION);
            assert_eq!((library.fns.position_ms)(0), 0);
            assert_eq!((library.fns.is_paused)(0), 1);
            assert_eq!((library.fns.speed)(0), 1.0);
            (library.fns.dispose)(0);
            (library.fns.seek_thumbnailer_destroy)(0);
            (library.fns.evaluate_controls_script)(0, c_string("").as_ptr());
        }
        assert_eq!(library.take_string(unsafe { (library.fns.audio_tracks_json)(0) }), "[]");
        assert_eq!(library.take_string(unsafe { (library.fns.string_property)(0, c_string("path").as_ptr()) }), "");
    }

    /// A host that is not a window is refused before mpv or WebView2 is touched, with the C++ error text.
    #[test]
    fn create_reports_a_bad_host_window() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("native-build");
        if !dir.join(LIBRARY_NAME).is_file() {
            return;
        }
        let library = std::sync::Arc::new(Library::load(&[dir]).expect("loads"));
        let options = crate::native::player::CreateOptions { source_url: "file:///nothing.mkv".into(), ..Default::default() };
        let sink: crate::native::player::RawEventSink = std::sync::Arc::new(|_| {});
        let error = crate::native::player::NativePlayer::create(library, 0x10, &options, sink).err().expect("refused");
        assert!(error.to_string().contains("Unable to resolve the AWT host HWND"), "{error}");
    }
}
