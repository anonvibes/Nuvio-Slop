(async function() {
    try {
        var getStreams = module.exports.getStreams || globalThis.getStreams;
        if (!getStreams) {
            console.error("getStreams function not found on module.exports or globalThis");
            __capture_result(JSON.stringify([]));
            return;
        }
        var args = JSON.parse(__get_call_args());
        var season = args.season == null ? undefined : args.season;
        var episode = args.episode == null ? undefined : args.episode;
        var result = await getStreams(args.tmdbId, args.mediaType, season, episode);
        __capture_result(JSON.stringify(result || []));
    } catch (e) {
        console.error("getStreams error:", e && e.message ? e.message : e, e && e.stack ? e.stack : "");
        __capture_result(JSON.stringify([]));
    }
})();
