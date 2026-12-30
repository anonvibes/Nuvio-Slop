//! ProgressiveTmdbEnrichment.kt
use std::collections::HashSet;

use futures::future::BoxFuture;
use futures::stream::{FuturesUnordered, StreamExt};

use super::tmdb_metadata_service::TmdbEnrichment;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TmdbEnrichmentStage { Core, Trailers, MoreLikeThis, Collection }

pub type TmdbMerge = Box<dyn FnOnce(&mut TmdbEnrichment) + Send>;

/// Start independent requests together, then publish cumulative snapshots as each finishes.
/// (A Rust request cannot throw, so Kotlin's "failed section changes nothing" is an empty merge.)
pub async fn progressive_tmdb_enrichment<'a, F>(
    mut core: BoxFuture<'a, Option<TmdbEnrichment>>,
    extras: Vec<(TmdbEnrichmentStage, BoxFuture<'a, TmdbMerge>)>,
    mut on_progress: F,
) -> Option<TmdbEnrichment>
where
    F: FnMut(TmdbEnrichment, HashSet<TmdbEnrichmentStage>) -> BoxFuture<'static, ()>,
{
    let mut pending: HashSet<TmdbEnrichmentStage> = extras.iter().map(|(stage, _)| *stage).collect();
    let mut running = FuturesUnordered::new();
    for (stage, request) in extras {
        running.push(async move { (stage, request.await) });
    }
    // The optional sections run while the main one is awaited; finished ones wait their turn.
    let mut finished = Vec::new();
    let first = loop {
        tokio::select! {
            biased;
            value = &mut core => break value,
            Some(done) = running.next(), if !running.is_empty() => finished.push(done),
        }
    };
    let mut current = first?;
    on_progress(current.clone(), pending.clone()).await;
    let mut ready = finished.into_iter();
    loop {
        let next = match ready.next() {
            Some(done) => Some(done),
            None => running.next().await,
        };
        let Some((stage, merge)) = next else { break };
        merge(&mut current);
        pending.remove(&stage);
        on_progress(current.clone(), pending.clone()).await;
    }
    Some(current)
}
