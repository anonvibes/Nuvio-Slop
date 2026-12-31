//! Port of ServerWatched.kt.

use std::collections::HashSet;
use std::sync::Arc;

use crate::core::{log, Core};
use crate::watch::WatchedItem;

use super::server_models::*;
use super::server_provider::{supports, ServerCapability};

const WRITE_BATCH: usize = 6;

pub struct ServerWatched {
    core: Arc<Core>,
}

fn server_ref(item: &WatchedItem) -> Option<ServerItemRef> {
    if item.episode.is_some() {
        ServerItemRef::parse(item.video_id.as_deref())
    } else if item.r#type == ServerMediaKind::Movie.content_type() {
        ServerItemRef::parse(Some(&item.id))
    } else {
        None
    }
}

pub(crate) fn targets(items: &[WatchedItem]) -> Vec<(ServerItemRef, WatchedItem)> {
    let mut seen = HashSet::new();
    items
        .iter()
        .filter_map(|item| server_ref(item).map(|r| (r, item.clone())))
        .filter(|(r, _)| seen.insert(r.clone()))
        .collect()
}

fn item_label(item: &WatchedItem) -> String {
    format!("{} {}", item.r#type, item.video_id.as_deref().unwrap_or(&item.id))
}

impl ServerWatched {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub fn is_server_item(item: &WatchedItem) -> bool {
        ServerItemRef::is_server_id(Some(&item.id))
    }

    pub async fn apply(&self, items: &[WatchedItem], played: bool) -> anyhow::Result<()> {
        let targets = targets(items);
        let count = targets.len();
        let failed = self.write(targets, played).await;
        if failed.is_empty() {
            if count > 0 {
                log::line("ServerWatched", &format!("Marked {count} server items played={played}"));
            }
            return Ok(());
        }
        log::line("ServerWatched", &format!("Could not mark {} of {count} server items played={played}", failed.len()));
        report_failure(&self.core);
        let app = self.core.app();
        let watched = &app.watch.watched_repository;
        if played {
            let mut seen = HashSet::new();
            let series: Vec<&WatchedItem> =
                failed.iter().filter(|i| i.episode.is_some() && seen.insert(i.id.clone())).collect();
            let mut undo = failed.clone();
            undo.extend(
                items
                    .iter()
                    .filter(|item| item.episode.is_none() && series.iter().any(|s| s.id == item.id))
                    .cloned(),
            );
            watched.unmark_watched_locally(undo);
            for item in series {
                watched.update_fully_watched_series(&item.id, &item.r#type, false);
            }
        } else {
            watched.mark_watched_locally(failed.clone());
        }
        let mut seen = HashSet::new();
        for reference in failed.iter().filter_map(|i| ServerItemRef::parse(Some(&i.id))) {
            if seen.insert(reference.clone()) {
                self.resync(&reference).await;
            }
        }
        Ok(())
    }

    /// Kotlin returns `Job?`; here the spawned task handle, or None when nothing is mirrored.
    pub fn mirror(&self, items: &[WatchedItem], played: bool) -> Option<tokio::task::JoinHandle<()>> {
        let app = self.core.app();
        let connections: Vec<ServerConnection> = app
            .servers
            .server_repository
            .enabled_connections()
            .into_iter()
            .filter(|c| c.use_catalog_metadata)
            .collect();
        if connections.is_empty() || !items.iter().any(|i| !Self::is_server_item(i)) {
            return None;
        }
        let items = items.to_vec();
        Some(tokio::spawn(async move {
            let matcher = &app.servers.server_matcher;
            let mut lookup_failures = 0;
            let mut seen = HashSet::new();
            let mut found: Vec<(ServerItemRef, WatchedItem)> = Vec::new();
            for item in items.iter().filter(|i| !ServerWatched::is_server_item(i)) {
                let video_id = item.video_id.as_deref().unwrap_or(&item.id);
                let Some(request) = matcher.request(&item.r#type, video_id, item.season, item.episode) else {
                    continue;
                };
                for connection in connections.iter().filter(|c| matcher.supports(c, request.kind)) {
                    match matcher.match_items(connection, &request, false).await {
                        Ok(references) => {
                            if references.is_empty() {
                                log::line(
                                    "ServerWatched",
                                    &format!("No {} match for {}", connection.provider_id, item_label(item)),
                                );
                            }
                            for reference in references {
                                if seen.insert(reference.clone()) {
                                    found.push((reference, item.clone()));
                                }
                            }
                        }
                        Err(_) => {
                            lookup_failures += 1;
                            log::line(
                                "ServerWatched",
                                &format!("Looking up {} on {} failed", item_label(item), connection.provider_id),
                            );
                        }
                    }
                }
            }
            if lookup_failures > 0 {
                log::line(
                    "ServerWatched",
                    &format!("Skipped mirroring played={played} after {lookup_failures} failed lookups"),
                );
                report_failure(&app.core);
                return;
            }
            let count = found.len();
            let failed = app.servers.server_watched.write(found, played).await;
            if !failed.is_empty() {
                log::line(
                    "ServerWatched",
                    &format!("Could not mirror played={played} to {} of {count} server items", failed.len()),
                );
                report_failure(&app.core);
                return;
            }
            log::line("ServerWatched", &format!("Mirrored played={played} to {count} server items"));
        }))
    }

    pub(crate) async fn write(&self, targets: Vec<(ServerItemRef, WatchedItem)>, played: bool) -> Vec<WatchedItem> {
        let mut failed: Vec<WatchedItem> = Vec::new();
        for batch in targets.chunks(WRITE_BATCH) {
            if !failed.is_empty() {
                failed.extend(batch.iter().map(|(_, item)| item.clone()));
                continue;
            }
            let results = futures::future::join_all(batch.iter().map(|(reference, item)| async move {
                (!self.set_played(reference, played).await).then(|| item.clone())
            }))
            .await;
            failed.extend(results.into_iter().flatten());
        }
        failed
    }

    async fn set_played(&self, reference: &ServerItemRef, played: bool) -> bool {
        let item_id = reference.item_id.clone();
        let result = self
            .core
            .app()
            .servers
            .server_repository
            .call(&reference.connection_id, move |provider, session| {
                let item_id = item_id.clone();
                async move {
                    if !supports(provider.as_ref(), ServerCapability::UserStateWrite) {
                        return Err(ServerException::new(ServerFailure::Unsupported, None));
                    }
                    provider.set_played(&session, &item_id, played).await
                }
            })
            .await;
        match result {
            Ok(()) => true,
            Err(error) => {
                log::line(
                    "ServerWatched",
                    &format!("Setting played={played} on {} failed: {}", self.label(reference), error.failure.name()),
                );
                false
            }
        }
    }

    async fn resync(&self, reference: &ServerItemRef) {
        let app = self.core.app();
        let details = match app.servers.server_catalog.details(reference).await {
            Ok(details) => details,
            Err(error) => {
                log::line(
                    "ServerWatched",
                    &format!("Refreshing {} after a failed write failed: {}", self.label(reference), error.failure.name()),
                );
                return;
            }
        };
        app.servers.server_user_state_projection.apply(&details);
        let today = crate::watch::CurrentDateProvider::today_iso_date();
        app.watch.watched_repository.reconcile_series_watched_state(&details.meta, &today, &|_| false);
    }

    fn label(&self, reference: &ServerItemRef) -> String {
        let provider = self
            .core
            .app()
            .servers
            .server_repository
            .connection(&reference.connection_id)
            .map(|c| c.provider_id)
            .unwrap_or_else(|| reference.connection_id.clone());
        format!("{provider} item {}", reference.item_id)
    }
}

/// Kotlin `servers_watched_failed`, shown as a pop-up when a player is open.
fn report_failure(core: &Core) {
    const MESSAGE: &str = "Could not update watched state on the server.";
    log::line("ServerWatched", MESSAGE);
    // An error only means that no player is listening.
    let _ = core.toasts.send(MESSAGE.to_string());
}

/// Port of ServerWatchedTest.writesMoviesAndEpisodesButNotWholeSeries.
#[cfg(test)]
mod tests {
    use super::*;

    fn watched(id: String, kind: &str, episode: Option<i32>, video_id: Option<String>) -> WatchedItem {
        WatchedItem {
            id,
            r#type: kind.into(),
            name: String::new(),
            poster: None,
            release_info: None,
            season: episode.map(|_| 1),
            episode,
            video_id,
            tracking_provider_id: None,
            tracking_provider_item_id: None,
            tracking_source_url: None,
            marked_at_epoch_ms: 0,
        }
    }

    fn encoded(item_id: &str) -> String {
        ServerItemRef { connection_id: "cfake".into(), item_id: item_id.into() }.encode()
    }

    #[test]
    fn writes_movies_and_episodes_but_not_whole_series() {
        let items = [
            watched(encoded("7"), "movie", None, None),
            watched(encoded("show"), "series", None, None),
            watched(encoded("show"), "series", Some(1), Some(encoded("ep1"))),
            watched("tt0111161".into(), "movie", None, None),
        ];
        let ids: Vec<String> = targets(&items).into_iter().map(|(reference, _)| reference.item_id).collect();
        assert_eq!(ids, ["7", "ep1"]);
    }
}
