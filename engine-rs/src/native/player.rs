//! One native player (mpv + WebView2 controls page inside a child window of a host HWND).
//! A safe wrapper over the C interface; behaviour of the JNI calls in NativePlayerBridge.kt.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use serde::Deserialize;

use super::NativeError;

/// What the native side reports. `Event` values are the same strings the Kotlin sink received
/// (`nativeControlsPresented`, `toggleFullscreen`, `scrubFinish`, `mpvEndFileError`, ...).
#[derive(Debug, Clone)]
pub enum RawPlayerEvent {
    Event { kind: String, value: f64 },
    Log { prefix: String, level: i32, text: String },
}

pub type RawEventSink = Arc<dyn Fn(RawPlayerEvent) + Send + Sync>;

/// Arguments of NativePlayerBridge.create, minus the host and the sink.
#[derive(Debug, Clone, Default)]
pub struct CreateOptions {
    pub source_url: String,
    pub header_lines: Vec<String>,
    /// libmpv `demuxer-lavf-o` (ClearKey keys), empty for clear streams. Never logged.
    pub lavf_options: String,
    pub preferred_audio_languages: Vec<String>,
    pub preferred_subtitle_languages: Vec<String>,
    pub subtitles_disabled_at_startup: bool,
    pub play_when_ready: bool,
    pub initial_position_ms: i64,
    pub controls_page_url: String,
    pub decoder_priority: i32,
    pub nvidia_rtx_super_resolution_enabled: bool,
    pub nvidia_rtx_hdr_enabled: bool,
}

/// One entry of audioTracksJson / subtitleTracksJson (NativeMpvTrack in NativePlayerController.kt).
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct MpvTrack {
    pub index: i32,
    pub id: String,
    pub label: String,
    pub language: String,
    pub codec: String,
    pub selected: bool,
    pub forced: bool,
}

/// resolveTrackId: the mpv id of the track numbered `index`; when no number matches, of the track at that
/// place in the list.
pub fn resolve_track_id(index: i32, tracks: &[MpvTrack]) -> Option<i32> {
    tracks
        .iter()
        .filter(|track| track.index == index)
        .find_map(|track| track.id.parse().ok())
        .or_else(|| tracks.get(usize::try_from(index).ok()?)?.id.parse().ok())
}

#[cfg(test)]
mod track_id_tests {
    use super::*;

    fn track(index: i32, id: &str) -> MpvTrack {
        MpvTrack { index, id: id.to_string(), ..Default::default() }
    }

    #[test]
    fn a_track_number_without_a_match_falls_back_to_the_place_in_the_list() {
        let tracks = [track(1, "4"), track(2, "7")];
        // The number matches.
        assert_eq!(resolve_track_id(2, &tracks), Some(7));
        // No track is numbered 0: the first one in the list.
        assert_eq!(resolve_track_id(0, &tracks), Some(4));
        // An unreadable id under the right number: the track at that place.
        assert_eq!(resolve_track_id(1, &[track(1, "x"), track(5, "9")]), Some(9));
        assert_eq!(resolve_track_id(-1, &tracks), None);
        assert_eq!(resolve_track_id(9, &tracks), None);
    }
}

pub fn decode_tracks(json: &str) -> Vec<MpvTrack> {
    serde_json::from_str(json).unwrap_or_default()
}

/// mpv `video-out-params`/`video-params` display size (desktopMpvVideoSize).
pub fn mpv_video_size(property: impl Fn(&str) -> String) -> (i32, i32) {
    let dimensions = |prefix: &str| -> Option<(i32, i32)> {
        let width: i32 = property(&format!("{prefix}/dw")).trim().parse().ok()?;
        let height: i32 = property(&format!("{prefix}/dh")).trim().parse().ok()?;
        (width > 0 && height > 0).then_some((width, height))
    };
    dimensions("video-out-params").or_else(|| dimensions("video-params")).unwrap_or((0, 0))
}

/// Resize modes as the native side numbers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResizeMode {
    #[default]
    Fit,
    Fill,
    Zoom,
    Stretch,
}

impl ResizeMode {
    pub fn native_value(self) -> i32 {
        match self {
            ResizeMode::Fit => 0,
            ResizeMode::Fill => 1,
            ResizeMode::Zoom => 2,
            ResizeMode::Stretch => 3,
        }
    }

    /// desktopEffectiveResizeMode: PiP always fits.
    pub fn effective(self, in_picture_in_picture: bool) -> Self {
        if in_picture_in_picture {
            ResizeMode::Fit
        } else {
            self
        }
    }
}

/// Subtitle style as passed to applySubtitleStyle + setSubtitleAppearance (already converted to mpv values).
#[derive(Debug, Clone, Default)]
pub struct MpvSubtitleStyle {
    pub text_color: String,
    pub background_color: String,
    pub outline_color: String,
    pub outline_size: f32,
    pub bold: bool,
    pub font_size: f32,
    pub sub_pos: i32,
    pub use_libass: bool,
    pub strip_sdh: bool,
    pub font: String,
    pub fonts_dir: String,
    pub shadow_color: String,
    pub shadow_offset: f32,
    pub shadow_blur: f32,
}

#[cfg(windows)]
pub use imp::NativePlayer;

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::native::ffi::{c_string, CStringArray, Library};
    use std::ffi::{c_char, c_int, c_void, CStr};

    struct CallbackContext {
        sink: RawEventSink,
    }

    unsafe extern "C" fn on_event(user: *mut c_void, kind: *const c_char, value: f64) {
        if user.is_null() || kind.is_null() {
            return;
        }
        let context = &*(user as *const CallbackContext);
        let kind = CStr::from_ptr(kind).to_string_lossy().into_owned();
        let sink = context.sink.clone();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sink(RawPlayerEvent::Event { kind, value })));
    }

    unsafe extern "C" fn on_log(user: *mut c_void, prefix: *const c_char, level: c_int, text: *const c_char) {
        if user.is_null() || text.is_null() {
            return;
        }
        let context = &*(user as *const CallbackContext);
        let prefix = if prefix.is_null() { String::new() } else { CStr::from_ptr(prefix).to_string_lossy().into_owned() };
        let text = CStr::from_ptr(text).to_string_lossy().into_owned();
        let sink = context.sink.clone();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            sink(RawPlayerEvent::Log { prefix, level, text })
        }));
    }

    /// A live native player. `dispose` (or drop) tears it down; afterwards every call is a no-op.
    pub struct NativePlayer {
        library: Arc<Library>,
        handle: AtomicI64,
    }

    impl NativePlayer {
        /// Blocks until the player's own UI thread has started (the C++ waits on it). Never call this on the
        /// thread that pumps `host_hwnd`'s messages: the player creates child windows of that host.
        pub fn create(
            library: Arc<Library>,
            host_hwnd: isize,
            options: &CreateOptions,
            sink: RawEventSink,
        ) -> Result<Self, NativeError> {
            if host_hwnd == 0 {
                return Err(NativeError::NoHostWindow);
            }
            let source = c_string(&options.source_url);
            let headers = CStringArray::new(&options.header_lines);
            let lavf = c_string(&options.lavf_options);
            let audio = c_string(&options.preferred_audio_languages.join(","));
            let subtitles = c_string(&options.preferred_subtitle_languages.join(","));
            let controls = c_string(&options.controls_page_url);
            // Deliberately leaked: a player thread that outlives dispose (the native side detaches threads
            // that do not stop in time) may still call back. A few bytes per started player.
            let context = Box::into_raw(Box::new(CallbackContext { sink })) as *mut c_void;
            let mut error = vec![0u8; 1024];
            let handle = unsafe {
                (library.fns.create)(
                    host_hwnd as i64,
                    source.as_ptr(),
                    headers.as_ptr(),
                    headers.len(),
                    lavf.as_ptr(),
                    audio.as_ptr(),
                    subtitles.as_ptr(),
                    options.subtitles_disabled_at_startup as c_int,
                    options.play_when_ready as c_int,
                    options.initial_position_ms.max(0),
                    controls.as_ptr(),
                    options.decoder_priority,
                    options.nvidia_rtx_super_resolution_enabled as c_int,
                    options.nvidia_rtx_hdr_enabled as c_int,
                    Some(on_event),
                    Some(on_log),
                    context,
                    error.as_mut_ptr() as *mut c_char,
                    error.len() as c_int,
                )
            };
            if handle == 0 {
                let end = error.iter().position(|&b| b == 0).unwrap_or(error.len());
                let message = String::from_utf8_lossy(&error[..end]).into_owned();
                return Err(NativeError::CreateFailed(if message.is_empty() {
                    "Native player did not return a handle.".to_string()
                } else {
                    message
                }));
            }
            Ok(Self { library, handle: AtomicI64::new(handle) })
        }

        pub fn handle(&self) -> i64 {
            self.handle.load(Ordering::Acquire)
        }

        pub fn is_disposed(&self) -> bool {
            self.handle() == 0
        }

        /// Stops mpv and destroys the player's windows. Blocks for up to a few seconds; idempotent.
        pub fn dispose(&self) {
            let handle = self.handle.swap(0, Ordering::AcqRel);
            if handle != 0 {
                unsafe { (self.library.fns.dispose)(handle) };
            }
        }

        fn with_handle<T>(&self, default: T, call: impl FnOnce(i64) -> T) -> T {
            match self.handle() {
                0 => default,
                handle => call(handle),
            }
        }

        pub fn update_controls(&self, controls_json: &str) {
            let json = c_string(controls_json);
            self.with_handle((), |h| unsafe { (self.library.fns.update_controls)(h, json.as_ptr()) })
        }

        pub fn refresh_layout(&self) {
            self.with_handle((), |h| unsafe { (self.library.fns.refresh_layout)(h) })
        }

        pub fn evaluate_controls_script(&self, script: &str) {
            let script = c_string(script);
            self.with_handle((), |h| unsafe { (self.library.fns.evaluate_controls_script)(h, script.as_ptr()) })
        }

        pub fn set_now_playing_metadata(&self, title: &str, subtitle: &str, artwork_url: &str) {
            let (t, s, a) = (c_string(title), c_string(subtitle), c_string(artwork_url));
            self.with_handle((), |h| unsafe {
                (self.library.fns.set_now_playing_metadata)(h, t.as_ptr(), s.as_ptr(), a.as_ptr())
            })
        }

        pub fn request_focus(&self) {
            self.with_handle((), |h| unsafe { (self.library.fns.request_focus)(h) })
        }

        pub fn enter_picture_in_picture(&self, title: &str, aspect_ratio: f32) -> bool {
            let title = c_string(title);
            self.with_handle(false, |h| unsafe {
                (self.library.fns.enter_picture_in_picture)(h, title.as_ptr(), aspect_ratio) != 0
            })
        }

        pub fn update_picture_in_picture(&self, title: &str, aspect_ratio: f32) {
            let title = c_string(title);
            self.with_handle((), |h| unsafe {
                (self.library.fns.update_picture_in_picture)(h, title.as_ptr(), aspect_ratio)
            })
        }

        pub fn close_picture_in_picture(&self) {
            self.with_handle((), |h| unsafe { (self.library.fns.close_picture_in_picture)(h) })
        }

        pub fn layout_native_subviews(&self) {
            self.with_handle((), |h| unsafe { (self.library.fns.layout_native_subviews)(h) })
        }

        /// Moves the video surface under another HWND (PiP window, or back to the main host).
        pub fn reparent_surface(&self, host_hwnd: isize) -> bool {
            self.with_handle(false, |h| unsafe { (self.library.fns.reparent_surface)(h, host_hwnd as i64) != 0 })
        }

        pub fn set_paused(&self, paused: bool) {
            self.with_handle((), |h| unsafe { (self.library.fns.set_paused)(h, paused as c_int) })
        }

        pub fn seek_to(&self, position_ms: i64) {
            self.with_handle((), |h| unsafe { (self.library.fns.seek_to)(h, position_ms) })
        }

        pub fn seek_by(&self, offset_ms: i64) {
            self.with_handle((), |h| unsafe { (self.library.fns.seek_by)(h, offset_ms) })
        }

        pub fn set_speed(&self, speed: f32) {
            self.with_handle((), |h| unsafe { (self.library.fns.set_speed)(h, speed) })
        }

        pub fn set_volume(&self, level: f32) {
            self.with_handle((), |h| unsafe { (self.library.fns.set_volume)(h, level) })
        }

        pub fn set_resize_mode(&self, mode: ResizeMode) {
            self.with_handle((), |h| unsafe { (self.library.fns.set_resize_mode)(h, mode.native_value()) })
        }

        pub fn duration_ms(&self) -> i64 {
            self.with_handle(0, |h| unsafe { (self.library.fns.duration_ms)(h) })
        }

        pub fn position_ms(&self) -> i64 {
            self.with_handle(0, |h| unsafe { (self.library.fns.position_ms)(h) })
        }

        pub fn buffered_position_ms(&self) -> i64 {
            self.with_handle(0, |h| unsafe { (self.library.fns.buffered_position_ms)(h) })
        }

        pub fn is_loading(&self) -> bool {
            self.with_handle(false, |h| unsafe { (self.library.fns.is_loading)(h) != 0 })
        }

        pub fn is_ended(&self) -> bool {
            self.with_handle(false, |h| unsafe { (self.library.fns.is_ended)(h) != 0 })
        }

        /// A disposed player reads as paused, like the JNI call.
        pub fn is_paused(&self) -> bool {
            self.with_handle(true, |h| unsafe { (self.library.fns.is_paused)(h) != 0 })
        }

        pub fn speed(&self) -> f32 {
            self.with_handle(1.0, |h| unsafe { (self.library.fns.speed)(h) })
        }

        pub fn audio_tracks_json(&self) -> String {
            self.with_handle("[]".to_string(), |h| {
                self.library.take_string(unsafe { (self.library.fns.audio_tracks_json)(h) })
            })
        }

        pub fn subtitle_tracks_json(&self) -> String {
            self.with_handle("[]".to_string(), |h| {
                self.library.take_string(unsafe { (self.library.fns.subtitle_tracks_json)(h) })
            })
        }

        pub fn audio_tracks(&self) -> Vec<MpvTrack> {
            decode_tracks(&self.audio_tracks_json())
        }

        pub fn subtitle_tracks(&self) -> Vec<MpvTrack> {
            decode_tracks(&self.subtitle_tracks_json())
        }

        /// Any mpv property as a string ("" when unset).
        pub fn string_property(&self, name: &str) -> String {
            let name = c_string(name);
            self.with_handle(String::new(), |h| {
                self.library.take_string(unsafe { (self.library.fns.string_property)(h, name.as_ptr()) })
            })
        }

        pub fn select_audio_track(&self, track_id: i32) {
            self.with_handle((), |h| unsafe { (self.library.fns.select_audio_track)(h, track_id) })
        }

        pub fn set_audio_languages(&self, languages: &[String]) {
            let languages = c_string(&languages.join(","));
            self.with_handle((), |h| unsafe { (self.library.fns.set_audio_languages)(h, languages.as_ptr()) })
        }

        /// `-1` turns subtitles off.
        pub fn select_subtitle_track(&self, track_id: i32) {
            self.with_handle((), |h| unsafe { (self.library.fns.select_subtitle_track)(h, track_id) })
        }

        pub fn add_subtitle_url(&self, url: &str) {
            let url = c_string(url);
            self.with_handle((), |h| unsafe { (self.library.fns.add_subtitle_url)(h, url.as_ptr()) })
        }

        pub fn clear_external_subtitles(&self) {
            self.with_handle((), |h| unsafe { (self.library.fns.clear_external_subtitles)(h) })
        }

        pub fn clear_external_subtitles_and_select(&self, track_id: i32) {
            self.with_handle((), |h| unsafe { (self.library.fns.clear_external_subtitles_and_select)(h, track_id) })
        }

        pub fn set_subtitle_visible(&self, visible: bool) {
            self.with_handle((), |h| unsafe { (self.library.fns.set_subtitle_visible)(h, visible as c_int) })
        }

        pub fn set_subtitle_delay_ms(&self, delay_ms: i32) {
            self.with_handle((), |h| unsafe { (self.library.fns.set_subtitle_delay_ms)(h, delay_ms) })
        }

        pub fn apply_subtitle_style(&self, style: &MpvSubtitleStyle) {
            let (text, background, outline) =
                (c_string(&style.text_color), c_string(&style.background_color), c_string(&style.outline_color));
            let (font, fonts_dir, shadow) =
                (c_string(&style.font), c_string(&style.fonts_dir), c_string(&style.shadow_color));
            self.with_handle((), |h| unsafe {
                (self.library.fns.apply_subtitle_style)(
                    h,
                    text.as_ptr(),
                    background.as_ptr(),
                    outline.as_ptr(),
                    style.outline_size,
                    style.bold as c_int,
                    style.font_size,
                    style.sub_pos,
                    style.use_libass as c_int,
                    style.strip_sdh as c_int,
                );
                (self.library.fns.set_subtitle_appearance)(
                    h,
                    font.as_ptr(),
                    fonts_dir.as_ptr(),
                    shadow.as_ptr(),
                    style.shadow_offset,
                    style.shadow_blur,
                );
            })
        }
    }

    impl Drop for NativePlayer {
        fn drop(&mut self) {
            self.dispose();
        }
    }
}

/// macOS (and anything else): the native player is not built yet; every call is a no-op and create fails.
#[cfg(not(windows))]
mod imp {
    use super::*;
    use crate::native::Library;

    pub struct NativePlayer;

    #[allow(unused_variables)]
    impl NativePlayer {
        pub fn create(library: Arc<Library>, host_hwnd: isize, options: &CreateOptions, sink: RawEventSink) -> Result<Self, NativeError> {
            Err(NativeError::Unsupported)
        }
        pub fn handle(&self) -> i64 { 0 }
        pub fn is_disposed(&self) -> bool { true }
        pub fn dispose(&self) {}
        pub fn update_controls(&self, controls_json: &str) {}
        pub fn refresh_layout(&self) {}
        pub fn evaluate_controls_script(&self, script: &str) {}
        pub fn set_now_playing_metadata(&self, title: &str, subtitle: &str, artwork_url: &str) {}
        pub fn request_focus(&self) {}
        pub fn enter_picture_in_picture(&self, title: &str, aspect_ratio: f32) -> bool { false }
        pub fn update_picture_in_picture(&self, title: &str, aspect_ratio: f32) {}
        pub fn close_picture_in_picture(&self) {}
        pub fn layout_native_subviews(&self) {}
        pub fn reparent_surface(&self, host_hwnd: isize) -> bool { false }
        pub fn set_paused(&self, paused: bool) {}
        pub fn seek_to(&self, position_ms: i64) {}
        pub fn seek_by(&self, offset_ms: i64) {}
        pub fn set_speed(&self, speed: f32) {}
        pub fn set_volume(&self, level: f32) {}
        pub fn set_resize_mode(&self, mode: ResizeMode) {}
        pub fn duration_ms(&self) -> i64 { 0 }
        pub fn position_ms(&self) -> i64 { 0 }
        pub fn buffered_position_ms(&self) -> i64 { 0 }
        pub fn is_loading(&self) -> bool { false }
        pub fn is_ended(&self) -> bool { false }
        pub fn is_paused(&self) -> bool { true }
        pub fn speed(&self) -> f32 { 1.0 }
        pub fn audio_tracks_json(&self) -> String { "[]".into() }
        pub fn subtitle_tracks_json(&self) -> String { "[]".into() }
        pub fn audio_tracks(&self) -> Vec<MpvTrack> { Vec::new() }
        pub fn subtitle_tracks(&self) -> Vec<MpvTrack> { Vec::new() }
        pub fn string_property(&self, name: &str) -> String { String::new() }
        pub fn select_audio_track(&self, track_id: i32) {}
        pub fn set_audio_languages(&self, languages: &[String]) {}
        pub fn select_subtitle_track(&self, track_id: i32) {}
        pub fn add_subtitle_url(&self, url: &str) {}
        pub fn clear_external_subtitles(&self) {}
        pub fn clear_external_subtitles_and_select(&self, track_id: i32) {}
        pub fn set_subtitle_visible(&self, visible: bool) {}
        pub fn set_subtitle_delay_ms(&self, delay_ms: i32) {}
        pub fn apply_subtitle_style(&self, style: &MpvSubtitleStyle) {}
    }
}

#[cfg(not(windows))]
pub use imp::NativePlayer;
