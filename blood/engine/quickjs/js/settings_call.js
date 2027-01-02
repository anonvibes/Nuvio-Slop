(async function() {
    try {
        var onSettings = (typeof module !== 'undefined' && module.exports && module.exports.onSettings) || globalThis.onSettings;
        if (typeof onSettings === 'function') {
            var layout = await onSettings();
            __capture_result(JSON.stringify(layout || []));
        } else {
            __capture_result("[]");
        }
    } catch (e) {
        console.error("onSettings error:", e);
        __capture_result("[]");
    }
})();
