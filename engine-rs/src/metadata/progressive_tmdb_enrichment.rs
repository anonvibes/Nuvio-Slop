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

/// ProgressiveTmdbEnrichmentTest.kt
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::sync::oneshot;

    type Updates = Arc<Mutex<Vec<(TmdbEnrichment, HashSet<TmdbEnrichmentStage>)>>>;

    fn core_value() -> TmdbEnrichment {
        TmdbEnrichment {
            localized_title: Some("Enriched title".into()),
            description: Some("Overview".into()),
            runtime_minutes: Some(100),
            age_rating: Some("PG".into()),
            status: Some("Released".into()),
            language: Some("en".into()),
            ..TmdbEnrichment::default()
        }
    }

    fn recorder(updates: Updates) -> impl FnMut(TmdbEnrichment, HashSet<TmdbEnrichmentStage>) -> BoxFuture<'static, ()> + Send {
        move |value, pending| {
            updates.lock().unwrap().push((value, pending));
            Box::pin(async {})
        }
    }

    fn stages(values: &[TmdbEnrichmentStage]) -> HashSet<TmdbEnrichmentStage> {
        values.iter().copied().collect()
    }

    fn gated(
        started: Arc<Mutex<HashSet<TmdbEnrichmentStage>>>,
        stage: TmdbEnrichmentStage,
        gate: oneshot::Receiver<()>,
        merge: TmdbMerge,
    ) -> (TmdbEnrichmentStage, BoxFuture<'static, TmdbMerge>) {
        let request = async move {
            started.lock().unwrap().insert(stage);
            let _ = gate.await;
            merge
        };
        (stage, Box::pin(request))
    }

    async fn settle() {
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test]
    async fn core_and_fast_extras_publish_while_a_slower_section_is_still_pending() {
        use TmdbEnrichmentStage::{Core, MoreLikeThis, Trailers};
        let (core_ready, core_gate) = oneshot::channel::<()>();
        let (trailers_ready, trailers_gate) = oneshot::channel();
        let (related_ready, related_gate) = oneshot::channel();
        let started = Arc::new(Mutex::new(HashSet::new()));
        let updates = Updates::default();
        let core_started = started.clone();
        let core: BoxFuture<'static, Option<TmdbEnrichment>> = Box::pin(async move {
            core_started.lock().unwrap().insert(Core);
            let _ = core_gate.await;
            Some(core_value())
        });
        let extras = vec![
            gated(started.clone(), Trailers, trailers_gate, Box::new(|v: &mut TmdbEnrichment| v.collection_name = Some("Fast section".into()))),
            gated(started.clone(), MoreLikeThis, related_gate, Box::new(|v: &mut TmdbEnrichment| v.description = Some("Last section".into()))),
        ];
        let job = tokio::spawn(progressive_tmdb_enrichment(core, extras, recorder(updates.clone())));
        settle().await;
        assert_eq!(*started.lock().unwrap(), stages(&[Core, Trailers, MoreLikeThis]));
        assert!(updates.lock().unwrap().is_empty());
        core_ready.send(()).unwrap();
        settle().await;
        assert_eq!(*updates.lock().unwrap(), [(core_value(), stages(&[Trailers, MoreLikeThis]))]);
        trailers_ready.send(()).unwrap();
        settle().await;
        assert!(!job.is_finished());
        {
            let updates = updates.lock().unwrap();
            let (value, pending) = updates.last().unwrap();
            assert_eq!(value.collection_name.as_deref(), Some("Fast section"));
            assert_eq!(*pending, stages(&[MoreLikeThis]));
        }
        related_ready.send(()).unwrap();
        settle().await;
        assert!(job.is_finished());
        let updates = updates.lock().unwrap();
        let (value, pending) = updates.last().unwrap();
        assert_eq!(value.collection_name.as_deref(), Some("Fast section"));
        assert_eq!(value.description.as_deref(), Some("Last section"));
        assert!(pending.is_empty());
    }

    /// A Rust section cannot throw: a failed one hands back a merge that changes nothing.
    #[tokio::test]
    async fn optional_failure_completes_its_loader_without_discarding_successful_metadata() {
        let updates = Updates::default();
        let failed: TmdbMerge = Box::new(|_: &mut TmdbEnrichment| {});
        let result = progressive_tmdb_enrichment(
            Box::pin(async { Some(core_value()) }),
            vec![(TmdbEnrichmentStage::Trailers, Box::pin(async move { failed }) as BoxFuture<'static, TmdbMerge>)],
            recorder(updates.clone()),
        )
        .await;
        assert_eq!(result, Some(core_value()));
        let updates = updates.lock().unwrap();
        let (value, pending) = updates.last().unwrap();
        assert_eq!(*value, core_value());
        assert!(pending.is_empty());
    }

    #[tokio::test]
    async fn no_optional_requests_publishes_core_once_with_no_pending_sections() {
        let updates = Updates::default();
        let result = progressive_tmdb_enrichment(Box::pin(async { Some(core_value()) }), Vec::new(), recorder(updates.clone())).await;
        assert_eq!(result, Some(core_value()));
        assert_eq!(*updates.lock().unwrap(), [(core_value(), HashSet::new())]);
    }

    #[tokio::test]
    async fn cancelling_a_title_prevents_late_section_updates() {
        let (release, gate) = oneshot::channel();
        let updates = Updates::default();
        let extras = vec![gated(
            Arc::default(),
            TmdbEnrichmentStage::Trailers,
            gate,
            Box::new(|v: &mut TmdbEnrichment| v.description = Some("Obsolete".into())),
        )];
        let job = tokio::spawn(progressive_tmdb_enrichment(
            Box::pin(async { Some(core_value()) }),
            extras,
            recorder(updates.clone()),
        ));
        settle().await;
        let first = [(core_value(), stages(&[TmdbEnrichmentStage::Trailers]))];
        assert_eq!(*updates.lock().unwrap(), first);
        job.abort();
        let _ = release.send(());
        assert!(job.await.is_err_and(|e| e.is_cancelled()));
        assert_eq!(*updates.lock().unwrap(), first);
    }
}
