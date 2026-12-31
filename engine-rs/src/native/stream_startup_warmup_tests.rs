//! The parts of the Kotlin StreamStartupWarmupTest that need no allow-loopback switch.

use super::*;

#[test]
fn warm_ranges_stay_inside_small_files_and_skip_covered_resume_areas() {
    assert_eq!(warm_ranges(MB, 0.5), [(0, MB - 1)]);
    assert_eq!(
        warm_ranges(10 * MB, 0.05),
        [(0, 4 * MB - 1), (6 * MB, 10 * MB - 1), (0, 6 * MB + MB / 2 - 1)]
    );
    assert_eq!(warm_ranges(10 * MB, 0.95).len(), 2);
    assert!(warm_ranges(0, 0.5).is_empty());
}

#[test]
fn loopback_local_and_credential_links_are_not_warmed() {
    for link in [
        "http://127.0.0.1:8080/addon/resolve",
        "http://localhost/a",
        "http://[::1]/a",
        "file:///C:/video.mkv",
        "https://user:pass@example.invalid/a",
    ] {
        assert!(eligible_url(link).is_none(), "{link}");
    }
    assert!(eligible_url("https://example.invalid/a").is_some());
}
