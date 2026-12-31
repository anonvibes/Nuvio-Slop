//! downloads/DownloadQualityOptionsLoader.kt

use std::time::Duration;

use futures::future::BoxFuture;

use crate::app::App;
use crate::content::MetaDetails;
use crate::streams::{StreamItem, StreamsRepository, StreamsUiState};

use super::download_filter_models::{download_quality_picker, download_runtime_resolver, QualityDownloadOption};

pub const STREAM_SEARCH_TIMEOUT_MS: u64 = 30_000;

/// Result of looking up download choices for a title, ready for the details-screen Download picker.
pub struct QualityDownloadOptions {
    pub meta: MetaDetails,
    pub options: Vec<QualityDownloadOption>,
    /// How many real streams the add-ons returned, so the UI can tell "nothing found" from "nothing fits".
    pub loaded_streams: usize,
    pub runtime_known: bool,
}

/// An entry that only links to a web page is not a stream: add-ons send their notices that way.
pub(crate) fn count_sources(streams: &[StreamItem]) -> usize {
    streams.iter().filter(|s| !s.should_open_externally()).count()
}

/// The step that takes over the shared stream search.
pub type SearchStep = Box<dyn FnOnce() + Send>;

/// `video_id` is the movie id, or the episode video id for a series. `start_search` must run the step it
/// is given; it exists so a caller can guard it (run it under a lock, or refuse with an error).
pub async fn load_quality_download_options(
    app: &App,
    r#type: &str,
    id: &str,
    video_id: &str,
    start_search: impl FnOnce(SearchStep) -> BoxFuture<'static, anyhow::Result<()>> + Send,
) -> anyhow::Result<QualityDownloadOptions> {
    let details = &app.content.meta_details_repository;
    let meta = match details.peek(r#type, id) {
        Some(meta) => meta,
        None => details.fetch(r#type, id, true).await.ok_or_else(|| anyhow::anyhow!("Title details are unavailable"))?,
    };
    let video = meta.videos.iter().find(|v| v.id == video_id);
    let season = video.and_then(|v| v.season);
    let episode = video.and_then(|v| v.episode);
    let token = StreamsRepository::request_token(r#type, video_id, season, episode, true);
    let mut updates = app.streams.streams_repository.ui_state.subscribe();
    // Manual mode so no autoplay decision is made; this search only feeds the download menu.
    let step: SearchStep = {
        let app = app.core.app();
        let (r#type, video_id, id, name) = (r#type.to_string(), video_id.to_string(), id.to_string(), meta.name.clone());
        Box::new(move || {
            app.streams.streams_repository.reload(&r#type, &video_id, Some(&id), season, episode, true, Some(&name));
        })
    };
    start_search(step).await?;
    let waited = tokio::time::timeout(
        Duration::from_millis(STREAM_SEARCH_TIMEOUT_MS),
        updates.wait_for(|s: &StreamsUiState| {
            s.request_token.as_deref() != Some(token.as_str()) || (!s.is_any_loading && !s.groups.iter().any(|g| g.is_loading))
        }),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .map(|s| s.clone());
    let state = waited.unwrap_or_else(|| app.streams.streams_repository.ui_state.value());
    if state.request_token.as_deref() != Some(token.as_str()) {
        anyhow::bail!("Another search started. Open the download menu again.");
    }
    let runtime = download_runtime_resolver::runtime_seconds(Some(&meta), Some(video_id));
    let streams: Vec<StreamItem> = state.groups.iter().flat_map(|g| g.streams.clone()).collect();
    let options = download_quality_picker::pick(
        &streams,
        &app.library.download_filter_settings_repository.snapshot(),
        runtime,
        &|s| s.playable_direct_url().is_some() || app.debrid.direct_debrid_playback_resolver.should_resolve_to_playable_stream(s),
    );
    Ok(QualityDownloadOptions { options, loaded_streams: count_sources(&streams), runtime_known: runtime.is_some(), meta })
}

#[cfg(test)]
mod source_count_tests {
    //! DownloadSourceCountTest.kt
    use super::count_sources;
    use crate::streams::StreamParser;

    // The shape AIOStreams sends its notices and errors in: a card that only links to a web page.
    const NOTICE: &str = r#"{"name":"📅 Digital Release Filter","description":"⚠️ no digital release data",
        "externalUrl":"https://github.com/Viren070/AIOStreams","streamData":{"type":"statistic"}}"#;

    fn count(streams: &str) -> usize {
        let payload = format!(r#"{{"streams":[{streams}]}}"#);
        count_sources(&StreamParser::parse(&payload, "Test", "test", None).expect("streams"))
    }

    #[test]
    fn notices_alone_count_as_no_streams() {
        assert_eq!(count(NOTICE), 0);
        assert_eq!(count(""), 0);
    }

    #[test]
    fn files_and_torrents_count_beside_any_notice() {
        let file = r#"{"name":"1080p","url":"https://example.com/a.mkv"}"#;
        let torrent = r#"{"name":"720p","infoHash":"0123456789012345678901234567890123456789"}"#;
        assert_eq!(count(&format!("{NOTICE},{file},{torrent}")), 2);
    }
}
