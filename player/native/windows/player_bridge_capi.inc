// Plain C interface to the Windows player, for callers without a JVM (the Rust engine in engine-rs/).
// Included at the end of player_bridge.cpp so it shares that file's internals. Every function mirrors
// one `external fun` of NativePlayerBridge.kt; the JNI exports above are unchanged.
//
// Conventions:
// - Strings in and out are UTF-8. Strings returned by this interface are allocated here and must be
//   released with nuvio_player_free_string.
// - Handles are the same values the JNI side uses; a stale or zero handle is a no-op.
// - Events and logs arrive on player threads through the callbacks given to nuvio_player_create. The
//   user data must stay valid for as long as the player may call back (keep it alive past dispose).

#include <cstdlib>
#include <cstring>

#define NUVIO_CAPI extern "C" __declspec(dllexport)

namespace {

std::string capiString(const char *value) {
    return value ? std::string(value) : std::string();
}

// Same filtering as jstringArrayToVector: empty entries are dropped.
std::vector<std::string> capiStringArray(const char *const *values, int count) {
    std::vector<std::string> result;
    if (!values || count <= 0) return result;
    result.reserve((size_t)count);
    for (int index = 0; index < count; index++) {
        if (values[index] && values[index][0] != '\0') {
            result.emplace_back(values[index]);
        }
    }
    return result;
}

char *capiDuplicate(const std::string &value) {
    char *copy = static_cast<char *>(std::malloc(value.size() + 1));
    if (!copy) return nullptr;
    std::memcpy(copy, value.data(), value.size());
    copy[value.size()] = '\0';
    return copy;
}

void capiWriteError(char *buffer, int bufferLength, const std::string &message) {
    if (!buffer || bufferLength <= 0) return;
    size_t length = std::min(message.size(), (size_t)(bufferLength - 1));
    std::memcpy(buffer, message.data(), length);
    buffer[length] = '\0';
}

float capiPipRatio(float ratio) {
    return std::isfinite(ratio) && ratio > 0.05f ? ratio : 16.0f / 9.0f;
}

} // namespace

// Version of this C interface. Bump when a signature changes.
NUVIO_CAPI int nuvio_player_capi_version() {
    return 1;
}

NUVIO_CAPI void nuvio_player_free_string(char *value) {
    std::free(value);
}

// Returns 0 on failure and writes the reason into errorBuffer (UTF-8, NUL-terminated).
NUVIO_CAPI long long nuvio_player_create(
    long long hostViewPtr,
    const char *sourceUrl,
    const char *const *headerLines,
    int headerLineCount,
    const char *lavfOptions,
    const char *preferredAudioLanguages,
    const char *preferredSubtitleLanguages,
    int subtitlesDisabledAtStartup,
    int playWhenReady,
    long long initialPositionMs,
    const char *controlsPageUrl,
    int decoderPriority,
    int nvidiaRtxSuperResolutionEnabled,
    int nvidiaRtxHdrEnabled,
    NuvioPlayerEventCallback eventCallback,
    NuvioPlayerLogCallback logCallback,
    void *userData,
    char *errorBuffer,
    int errorBufferLength
) {
    (void)nvidiaRtxSuperResolutionEnabled; // accepted but unused, as on the JNI side
    (void)nvidiaRtxHdrEnabled;
    try {
        auto player = std::make_shared<WindowsMpvWebPlayer>();
        player->lavfOptions = capiString(lavfOptions);
        player->setCCallbacks(eventCallback, logCallback, userData);
        try {
            player->initialize(
                (HWND)(intptr_t)hostViewPtr,
                capiString(sourceUrl),
                capiStringArray(headerLines, headerLineCount),
                capiString(preferredAudioLanguages),
                capiString(preferredSubtitleLanguages),
                subtitlesDisabledAtStartup != 0,
                playWhenReady != 0,
                initialPositionMs,
                capiString(controlsPageUrl),
                nullptr,
                decoderPriority,
                nullptr,
                nullptr,
                nullptr
            );
        } catch (const std::exception &error) {
            player->shutdown();
            capiWriteError(errorBuffer, errorBufferLength, error.what());
            return 0;
        }
        auto *holder = new std::shared_ptr<WindowsMpvWebPlayer>(player);
        jlong handle = (jlong)(intptr_t)holder;
        {
            std::lock_guard<std::mutex> lock(gLivePlayersMutex);
            gLivePlayers.insert(handle);
        }
        return handle;
    } catch (const std::exception &error) {
        capiWriteError(errorBuffer, errorBufferLength, error.what());
        return 0;
    } catch (...) {
        capiWriteError(errorBuffer, errorBufferLength, "Native player failed to start.");
        return 0;
    }
}

NUVIO_CAPI void nuvio_player_dispose(long long handle) {
    Java_com_nuvio_app_features_player_desktop_NativePlayerBridge_dispose(nullptr, nullptr, (jlong)handle);
}

NUVIO_CAPI void nuvio_player_update_controls(long long handle, const char *controlsJson) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->updateControlsJson(capiString(controlsJson));
}

NUVIO_CAPI void nuvio_player_refresh_layout(long long handle) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->refreshLayout();
}

NUVIO_CAPI void nuvio_player_evaluate_controls_script(long long handle, const char *script) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->evaluateControlsScript(capiString(script));
}

NUVIO_CAPI long long nuvio_player_seek_thumbnailer_create(const char *url, const char *const *headerLines, int headerLineCount) {
    try {
        return (long long)nuvio_seek_thumbs::create(capiString(url), capiStringArray(headerLines, headerLineCount));
    } catch (...) {
        return 0;
    }
}

NUVIO_CAPI long long nuvio_player_seek_thumbnailer_frame(long long handle, long long positionMs, const char *outputPath, long long timeoutMs) {
    try {
        return (long long)nuvio_seek_thumbs::frame((jlong)handle, positionMs, capiString(outputPath), timeoutMs);
    } catch (...) {
        return -1;
    }
}

NUVIO_CAPI void nuvio_player_seek_thumbnailer_destroy(long long handle) {
    try {
        nuvio_seek_thumbs::destroy((jlong)handle);
    } catch (...) {
    }
}

// macOS only on the JNI side; a no-op here so callers need no platform check.
NUVIO_CAPI void nuvio_player_set_now_playing_metadata(long long, const char *, const char *, const char *) {
}

NUVIO_CAPI void nuvio_player_request_focus(long long handle) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->requestFocus();
}

NUVIO_CAPI void nuvio_player_set_window_aspect_ratio(long long windowHwnd, float ratio) {
    Java_com_nuvio_app_features_player_desktop_NativePlayerBridge_setWindowAspectRatio(nullptr, nullptr, (jlong)windowHwnd, ratio);
}

NUVIO_CAPI void nuvio_player_set_window_resizable(long long windowHwnd, int enabled) {
    Java_com_nuvio_app_features_player_desktop_NativePlayerBridge_setWindowResizable(
        nullptr, nullptr, (jlong)windowHwnd, enabled ? JNI_TRUE : JNI_FALSE);
}

NUVIO_CAPI void nuvio_player_exclude_window_from_task_switcher(long long windowHwnd) {
    Java_com_nuvio_app_features_player_desktop_NativePlayerBridge_excludeWindowFromTaskSwitcher(nullptr, nullptr, (jlong)windowHwnd);
}

NUVIO_CAPI int nuvio_player_enter_picture_in_picture(long long handle, const char *title, float ratio) {
    auto player = playerFromHandle((jlong)handle);
    return player && player->enterPictureInPicture((jlong)handle, toWide(capiString(title)), capiPipRatio(ratio)) ? 1 : 0;
}

NUVIO_CAPI void nuvio_player_update_picture_in_picture(long long handle, const char *title, float ratio) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->updatePictureInPicture(toWide(capiString(title)), capiPipRatio(ratio));
}

NUVIO_CAPI void nuvio_player_close_picture_in_picture(long long handle) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->closePictureInPicture();
}

NUVIO_CAPI void nuvio_player_layout_native_subviews(long long handle) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->layoutNativeSubviewsAsync();
}

NUVIO_CAPI int nuvio_player_reparent_surface(long long handle, long long hostViewPtr) {
    return Java_com_nuvio_app_features_player_desktop_NativePlayerBridge_reparentSurfaceNative(
        nullptr, nullptr, (jlong)handle, (jlong)hostViewPtr) == JNI_TRUE ? 1 : 0;
}

NUVIO_CAPI void nuvio_player_set_paused(long long handle, int paused) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->setPaused(paused != 0);
}

NUVIO_CAPI void nuvio_player_seek_to(long long handle, long long positionMs) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->seekToMilliseconds(positionMs);
}

NUVIO_CAPI void nuvio_player_seek_by(long long handle, long long offsetMs) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->seekByMilliseconds(offsetMs);
}

NUVIO_CAPI void nuvio_player_set_speed(long long handle, float speed) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->setSpeed(speed);
}

NUVIO_CAPI void nuvio_player_set_volume(long long handle, float level) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->setVolume(level);
}

NUVIO_CAPI void nuvio_player_set_resize_mode(long long handle, int mode) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->setResizeMode(mode);
}

NUVIO_CAPI long long nuvio_player_duration_ms(long long handle) {
    auto player = playerFromHandle((jlong)handle);
    return player ? player->durationMs() : 0;
}

NUVIO_CAPI long long nuvio_player_position_ms(long long handle) {
    auto player = playerFromHandle((jlong)handle);
    return player ? player->positionMs() : 0;
}

NUVIO_CAPI long long nuvio_player_buffered_position_ms(long long handle) {
    auto player = playerFromHandle((jlong)handle);
    return player ? player->bufferedPositionMs() : 0;
}

NUVIO_CAPI int nuvio_player_is_loading(long long handle) {
    auto player = playerFromHandle((jlong)handle);
    return player && player->isLoading() ? 1 : 0;
}

NUVIO_CAPI int nuvio_player_is_ended(long long handle) {
    auto player = playerFromHandle((jlong)handle);
    return player && player->isEnded() ? 1 : 0;
}

// Like the JNI export: a missing player reads as paused.
NUVIO_CAPI int nuvio_player_is_paused(long long handle) {
    auto player = playerFromHandle((jlong)handle);
    return !player || player->isPaused() ? 1 : 0;
}

NUVIO_CAPI float nuvio_player_speed(long long handle) {
    auto player = playerFromHandle((jlong)handle);
    return player ? (float)player->speed() : 1.0f;
}

NUVIO_CAPI char *nuvio_player_audio_tracks_json(long long handle) {
    auto player = playerFromHandle((jlong)handle);
    return capiDuplicate(player ? player->audioTracksJson() : "[]");
}

NUVIO_CAPI char *nuvio_player_subtitle_tracks_json(long long handle) {
    auto player = playerFromHandle((jlong)handle);
    return capiDuplicate(player ? player->subtitleTracksJson() : "[]");
}

NUVIO_CAPI char *nuvio_player_string_property(long long handle, const char *name) {
    auto player = playerFromHandle((jlong)handle);
    return capiDuplicate(player ? player->mpvStringProperty(capiString(name).c_str()) : "");
}

NUVIO_CAPI void nuvio_player_select_audio_track(long long handle, int trackId) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->selectAudioTrackId(trackId);
}

NUVIO_CAPI void nuvio_player_set_audio_languages(long long handle, const char *languages) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->setAudioLanguages(capiString(languages));
}

NUVIO_CAPI void nuvio_player_select_subtitle_track(long long handle, int trackId) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->selectSubtitleTrackId(trackId);
}

NUVIO_CAPI void nuvio_player_add_subtitle_url(long long handle, const char *url) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->addSubtitleUrl(capiString(url));
}

NUVIO_CAPI void nuvio_player_clear_external_subtitles(long long handle) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->removeExternalSubtitlesAndSelect(-1);
}

NUVIO_CAPI void nuvio_player_clear_external_subtitles_and_select(long long handle, int trackId) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->removeExternalSubtitlesAndSelect(trackId);
}

NUVIO_CAPI void nuvio_player_apply_window_chrome(
    long long windowHwnd,
    int darkMode,
    int captionColorRgb,
    int borderColorRgb,
    int textColorRgb
) {
    Java_com_nuvio_app_features_player_desktop_NativePlayerBridge_applyWindowChrome(
        nullptr, nullptr, (jlong)windowHwnd, darkMode ? JNI_TRUE : JNI_FALSE,
        (jint)captionColorRgb, (jint)borderColorRgb, (jint)textColorRgb);
}

// Kotlin declares setWindowBorderlessFullscreen but this DLL never exported it, so the Kotlin call fails
// and is caught. The C interface implements it: a zero rect means "the window's current monitor".
// The previous style and placement are kept as window properties and restored on exit.
NUVIO_CAPI int nuvio_player_set_window_borderless_fullscreen(
    long long windowHwnd,
    int fullscreen,
    int x,
    int y,
    int width,
    int height
) {
    HWND window = (HWND)(intptr_t)windowHwnd;
    if (!window || !IsWindow(window)) return 0;
    const wchar_t *styleProp = L"NuvioCapiFsStyle";
    const wchar_t *exStyleProp = L"NuvioCapiFsExStyle";
    const wchar_t *placementProp = L"NuvioCapiFsPlacement";
    if (fullscreen) {
        if (!GetPropW(window, styleProp)) {
            auto *placement = new WINDOWPLACEMENT();
            placement->length = sizeof(WINDOWPLACEMENT);
            GetWindowPlacement(window, placement);
            SetPropW(window, placementProp, reinterpret_cast<HANDLE>(placement));
            // Stored +1 so a zero style still reads as "saved".
            SetPropW(window, styleProp, reinterpret_cast<HANDLE>(GetWindowLongPtrW(window, GWL_STYLE) + 1));
            SetPropW(window, exStyleProp, reinterpret_cast<HANDLE>(GetWindowLongPtrW(window, GWL_EXSTYLE)));
        }
        RECT target = {x, y, x + width, y + height};
        if (width <= 0 || height <= 0) {
            MONITORINFO info = {};
            info.cbSize = sizeof(info);
            HMONITOR monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
            if (!monitor || !GetMonitorInfoW(monitor, &info)) return 0;
            target = info.rcMonitor;
        }
        LONG_PTR style = GetWindowLongPtrW(window, GWL_STYLE);
        style &= ~(WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MAXIMIZEBOX | WS_MINIMIZEBOX);
        style |= WS_POPUP;
        SetWindowLongPtrW(window, GWL_STYLE, style);
        SetWindowPos(window, HWND_TOP, target.left, target.top, target.right - target.left, target.bottom - target.top,
            SWP_FRAMECHANGED | SWP_NOOWNERZORDER | SWP_SHOWWINDOW);
        return 1;
    }
    HANDLE savedStyle = GetPropW(window, styleProp);
    if (!savedStyle) return 1;
    SetWindowLongPtrW(window, GWL_STYLE, reinterpret_cast<LONG_PTR>(savedStyle) - 1);
    SetWindowLongPtrW(window, GWL_EXSTYLE, reinterpret_cast<LONG_PTR>(GetPropW(window, exStyleProp)));
    auto *placement = reinterpret_cast<WINDOWPLACEMENT *>(GetPropW(window, placementProp));
    RemovePropW(window, styleProp);
    RemovePropW(window, exStyleProp);
    RemovePropW(window, placementProp);
    SetWindowPos(window, nullptr, 0, 0, 0, 0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
    if (placement) {
        SetWindowPlacement(window, placement);
        delete placement;
    }
    return 1;
}

NUVIO_CAPI void nuvio_player_set_subtitle_visible(long long handle, int visible) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->setSubtitleVisible(visible != 0);
}

NUVIO_CAPI void nuvio_player_set_subtitle_delay_ms(long long handle, int delayMs) {
    auto player = playerFromHandle((jlong)handle);
    if (player) player->setSubtitleDelayMs(delayMs);
}

NUVIO_CAPI void nuvio_player_apply_subtitle_style(
    long long handle,
    const char *textColor,
    const char *backgroundColor,
    const char *outlineColor,
    float outlineSize,
    int bold,
    float fontSize,
    int subPos,
    int useLibass,
    int stripSdh
) {
    auto player = playerFromHandle((jlong)handle);
    if (!player) return;
    player->applySubtitleStyle(
        capiString(textColor),
        capiString(backgroundColor),
        capiString(outlineColor),
        outlineSize,
        bold != 0,
        fontSize,
        subPos,
        useLibass != 0,
        stripSdh != 0
    );
}

NUVIO_CAPI void nuvio_player_set_subtitle_appearance(
    long long handle,
    const char *font,
    const char *fontsDir,
    const char *shadowColor,
    float shadowOffset,
    float shadowBlur
) {
    auto player = playerFromHandle((jlong)handle);
    if (!player) return;
    player->applySubtitleAppearance(
        capiString(font),
        capiString(fontsDir),
        capiString(shadowColor),
        shadowOffset,
        shadowBlur
    );
}

NUVIO_CAPI int nuvio_player_warmup_webview2(const char *controlsPageUrl) {
    return startWebView2Warmup(capiString(controlsPageUrl)) ? 1 : 0;
}

NUVIO_CAPI void nuvio_player_shutdown_webview2_warmup() {
    stopWebView2Warmup();
}

NUVIO_CAPI int nuvio_player_set_windows_display_sleep_inhibited(int inhibited) {
    return setDisplaySleepInhibited(inhibited != 0) ? 1 : 0;
}

#undef NUVIO_CAPI
