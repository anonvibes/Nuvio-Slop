// Seek-bar thumbnails: a second, headless mpv per player that decodes single keyframes
// and writes them as small JPEGs. Ported from the klaskagan fork (commit 5629c190ab,
// native/shared/seek_thumbnailer.h) and adapted to this bridge's dynamically loaded libmpv
// (mpvApi()); it needs no export beyond the ones the player already loads.
//
// Included once, at the end of player_bridge.cpp, after its anonymous namespace: it uses
// mpvApi(), jstringToUtf8() and jstringArrayToVector() from there.
//
// It calls only mpv_create/set_option_string/initialize/command/get_property/wait_event/
// wakeup/terminate_destroy: no render context, no video output (vo=null), no GPU, so it never
// competes with the playing instance's renderer.
//
// Threading: Kotlin decodes on one background thread, but may destroy from any other thread
// (source change, minimise) while a grab is running. Handles are ids in a registry, never raw
// pointers, so a stale or repeated handle is a no-op (-1) instead of a use-after-free, and
// destroy wakes a running grab and waits for it (within ~100 ms) before freeing mpv.

#pragma once

namespace nuvio_seek_thumbs {

struct Thumbnailer {
    mpv_handle *mpv = nullptr;
    std::mutex lock;               // one grab at a time; destroy waits for it
    std::atomic<bool> closing{false};
    bool ready = false;            // first frame decoded after loadfile
    bool failed = false;           // file ended or could not be opened
};

std::mutex gRegistryMutex;
std::unordered_map<jlong, std::shared_ptr<Thumbnailer>> gRegistry;
jlong gNextId = 1;

std::shared_ptr<Thumbnailer> findThumbnailer(jlong id) {
    if (id == 0) return nullptr;
    std::lock_guard<std::mutex> guard(gRegistryMutex);
    auto it = gRegistry.find(id);
    return it == gRegistry.end() ? nullptr : it->second;
}

std::shared_ptr<Thumbnailer> takeThumbnailer(jlong id) {
    if (id == 0) return nullptr;
    std::lock_guard<std::mutex> guard(gRegistryMutex);
    auto it = gRegistry.find(id);
    if (it == gRegistry.end()) return nullptr;
    std::shared_ptr<Thumbnailer> found = it->second;
    gRegistry.erase(it);
    return found;
}

// Same escaping as the main player's http-header-fields (startMpv): backslash and comma.
std::string headerFieldsOption(const std::vector<std::string> &headerLines) {
    std::string fields;
    for (size_t index = 0; index < headerLines.size(); index++) {
        if (index > 0) fields.push_back(',');
        for (char c : headerLines[index]) {
            if (c == '\\' || c == ',') fields.push_back('\\');
            fields.push_back(c);
        }
    }
    return fields;
}

// Returns a registry id, or 0 when the stream cannot be opened for thumbnails.
jlong create(const std::string &url, const std::vector<std::string> &headerLines) {
    if (url.empty()) return 0;
    MpvApi &api = mpvApi();  // throws when libmpv cannot be loaded; the JNI entry catches it
    // libmpv requires LC_NUMERIC=C (see startMpv); a regional locale makes mpv_create fail.
    if (setlocale(LC_NUMERIC, "C") == nullptr) return 0;
    mpv_handle *mpv = api.create();
    if (!mpv) return 0;
    const char *options[][2] = {
        {"config", "no"},
        {"terminal", "no"},
        {"input-default-bindings", "no"},
        {"osc", "no"},
        {"load-scripts", "no"},
        {"ytdl", "no"},
        {"vo", "null"},
        {"ao", "null"},
        {"audio", "no"},
        {"sid", "no"},
        {"sub-auto", "no"},
        {"audio-file-auto", "no"},
        {"pause", "yes"},
        {"idle", "yes"},
        {"keep-open", "always"},
        // Keyframe seeks: one packet per thumbnail instead of decoding up to the target.
        {"hr-seek", "no"},
        {"hwdec", "no"},
        {"vd-lavc-threads", "2"},
        // A 320 px picture does not need the slow, exact decoding steps.
        {"vd-lavc-fast", "yes"},
        {"vd-lavc-skiploopfilter", "all"},
        {"sws-fast", "yes"},
        {"vf", "scale=w=320:h=-2"},
        // One keyframe per seek: no read-ahead. Over HTTP each seek costs about one server
        // round trip either way; this only avoids fetching extra data.
        {"cache", "no"},
        {"demuxer-readahead-secs", "0"},
        {"demuxer-max-bytes", "4MiB"},
        {"demuxer-max-back-bytes", "0"},
        {"screenshot-format", "jpg"},
        {"screenshot-jpeg-quality", "75"},
        {"screenshot-tag-colorspace", "no"},
        {"screenshot-high-bit-depth", "no"},
        // The main player's reconnect options, with a shorter read timeout: a thumbnail that
        // takes longer than this is not worth waiting for.
        {"network-timeout", "20"},
    };
    for (auto &option : options) (void)api.setOptionString(mpv, option[0], option[1]);
    // As for the main player: a YouTube playlist never starts with the reconnect options.
    if (!isYouTubeHlsManifest(url)) {
        (void)api.setOptionString(mpv, "stream-lavf-o",
            "reconnect=1,reconnect_streamed=1,reconnect_on_network_error=1,"
            "reconnect_on_http_error=%23%408,429,500,502,503,504,reconnect_delay_max=15");
    }
    if (!headerLines.empty()) {
        std::string fields = headerFieldsOption(headerLines);
        (void)api.setOptionString(mpv, "http-header-fields", fields.c_str());
    }
    if (api.initialize(mpv) < 0) {
        api.terminateDestroy(mpv);
        return 0;
    }
    // loadfile only queues the open; the first grab waits for it.
    const char *load[] = {"loadfile", url.c_str(), nullptr};
    if (api.command(mpv, load) < 0) {
        api.terminateDestroy(mpv);
        return 0;
    }
    auto thumbnailer = std::make_shared<Thumbnailer>();
    thumbnailer->mpv = mpv;
    std::lock_guard<std::mutex> guard(gRegistryMutex);
    jlong id = gNextId++;
    gRegistry.emplace(id, thumbnailer);
    return id;
}

// 1: frame ready, 0: timed out or closing, -1: the file ended or failed to open.
// Called with t->lock held and t->mpv valid.
int awaitPlaybackRestart(Thumbnailer *t, long long timeoutMs) {
    MpvApi &api = mpvApi();
    const auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(timeoutMs);
    while (!t->closing.load()) {
        const double left = std::chrono::duration<double>(deadline - std::chrono::steady_clock::now()).count();
        if (left <= 0) return 0;
        mpv_event *event = api.waitEvent(t->mpv, left < 0.1 ? left : 0.1);
        if (!event) continue;
        switch (event->event_id) {
            case MPV_EVENT_PLAYBACK_RESTART: return 1;
            case MPV_EVENT_END_FILE:
            case MPV_EVENT_SHUTDOWN: return -1;
            default: break;
        }
    }
    return 0;
}

// Drops events left over from an earlier grab that timed out, so a late restart is not
// mistaken for the one this seek produces.
void drainEvents(Thumbnailer *t) {
    MpvApi &api = mpvApi();
    while (true) {
        mpv_event *event = api.waitEvent(t->mpv, 0);
        if (!event || event->event_id == MPV_EVENT_NONE) return;
        if (event->event_id == MPV_EVENT_END_FILE || event->event_id == MPV_EVENT_SHUTDOWN) t->failed = true;
    }
}

// Writes the keyframe at or before positionMs to outputPath. Returns the frame's position in
// ms (>= 0), -1 when the source cannot produce thumbnails (or the handle is gone), or -2 on a
// timeout or while closing (the caller may retry later).
long long frame(jlong id, long long positionMs, const std::string &outputPath, long long timeoutMs) {
    std::shared_ptr<Thumbnailer> t = findThumbnailer(id);
    if (!t) return -1;
    MpvApi &api = mpvApi();
    std::lock_guard<std::mutex> guard(t->lock);
    if (t->closing.load() || !t->mpv) return -2;
    if (t->failed) return -1;
    if (!t->ready) {
        const int opened = awaitPlaybackRestart(t.get(), timeoutMs);
        if (opened < 0) { t->failed = true; return -1; }
        if (opened == 0) return -2;
        t->ready = true;
    }
    drainEvents(t.get());
    if (t->failed) return -1;
    char seconds[48];
    std::snprintf(seconds, sizeof(seconds), "%.3f", (double)(positionMs < 0 ? 0 : positionMs) / 1000.0);
    const char *seek[] = {"seek", seconds, "absolute+keyframes", nullptr};
    if (api.command(t->mpv, seek) < 0) return -1;
    const int restarted = awaitPlaybackRestart(t.get(), timeoutMs);
    if (restarted < 0) { t->failed = true; return -1; }
    if (restarted == 0) return -2;
    const char *shot[] = {"screenshot-to-file", outputPath.c_str(), "video", nullptr};
    if (api.command(t->mpv, shot) < 0) return -2;
    double timePos = 0;
    if (api.getProperty(t->mpv, "time-pos", MPV_FORMAT_DOUBLE, &timePos) < 0 || !std::isfinite(timePos)) {
        timePos = (double)positionMs / 1000.0;
    }
    return timePos <= 0 ? 0 : (long long)std::llround(timePos * 1000.0);
}

void destroy(jlong id) {
    std::shared_ptr<Thumbnailer> t = takeThumbnailer(id);
    if (!t) return;
    t->closing.store(true);
    MpvApi &api = mpvApi();
    // Only destroy frees mpv, and only one destroy can take an id, so mpv is still valid here.
    if (t->mpv && api.wakeup) api.wakeup(t->mpv);
    // Waits for an in-flight grab; it sees `closing` within ~100 ms.
    std::lock_guard<std::mutex> guard(t->lock);
    if (t->mpv) api.terminateDestroy(t->mpv);
    t->mpv = nullptr;
}

}  // namespace nuvio_seek_thumbs

extern "C" JNIEXPORT jlong JNICALL
Java_com_nuvio_app_features_player_desktop_NativePlayerBridge_seekThumbnailerCreate(
    JNIEnv *env, jobject, jstring url, jobjectArray headerLines) {
    std::string urlText = jstringToUtf8(env, url);
    std::vector<std::string> headers = jstringArrayToVector(env, headerLines);
    try {
        return nuvio_seek_thumbs::create(urlText, headers);
    } catch (...) {
        return 0;  // libmpv could not be loaded
    }
}

extern "C" JNIEXPORT jlong JNICALL
Java_com_nuvio_app_features_player_desktop_NativePlayerBridge_seekThumbnailerFrame(
    JNIEnv *env, jobject, jlong handle, jlong positionMs, jstring outputPath, jlong timeoutMs) {
    if (handle == 0) return -1;
    std::string path = jstringToUtf8(env, outputPath);
    try {
        return (jlong)nuvio_seek_thumbs::frame(handle, (long long)positionMs, path, (long long)timeoutMs);
    } catch (...) {
        return -1;
    }
}

extern "C" JNIEXPORT void JNICALL
Java_com_nuvio_app_features_player_desktop_NativePlayerBridge_seekThumbnailerDestroy(JNIEnv *, jobject, jlong handle) {
    if (handle == 0) return;
    try {
        nuvio_seek_thumbs::destroy(handle);
    } catch (...) {
    }
}
