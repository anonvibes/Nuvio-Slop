//! Ports of HomeCatalogCachePolicyTest.kt and the rest of HomeCatalogLoadingTest.kt (the page limit and
//! remaining room cases are in home_repository.rs).

use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::json;
use tokio::sync::Semaphore;

use super::*;

fn title(id: &str) -> MetaPreview {
    serde_json::from_value(json!({ "id": id, "type": "movie", "name": "Title" })).unwrap()
}

/// Kotlin `runCurrent()`: lets every task run until it waits.
async fn run_current() {
    for _ in 0..1_000 {
        tokio::task::yield_now().await;
    }
}

#[test]
fn cached_catalog_is_fresh_until_the_ttl_boundary() {
    assert!(is_home_catalog_cache_fresh(Some(1_000), 1_000));
    assert!(is_home_catalog_cache_fresh(Some(1_000), 1_000 + HOME_CATALOG_CACHE_TTL_MS - 1));
    assert!(!is_home_catalog_cache_fresh(Some(1_000), 1_000 + HOME_CATALOG_CACHE_TTL_MS));
}

#[test]
fn missing_timestamp_or_clock_moving_backwards_is_stale() {
    assert!(!is_home_catalog_cache_fresh(None, 1_000));
    assert!(!is_home_catalog_cache_fresh(Some(2_000), 1_000));
}

#[tokio::test]
async fn first_page_is_published_while_continuation_is_still_waiting() {
    let continuation = Arc::new(Semaphore::new(0));
    let results: Arc<Mutex<Vec<CatalogPage>>> = Arc::default();
    let skips: Arc<Mutex<Vec<Option<i32>>>> = Arc::default();
    let job = {
        let (continuation, results, skips) = (continuation.clone(), results.clone(), skips.clone());
        tokio::spawn(async move {
            for_each_update_by_server(
                vec![1],
                1,
                1,
                |_| "server".to_string(),
                |_, publish: mpsc::UnboundedSender<CatalogPage>| {
                    let (continuation, skips) = (continuation.clone(), skips.clone());
                    async move {
                        let previews = publish.clone();
                        let complete = load_home_catalog_preview(
                            true,
                            64,
                            4,
                            |skip, _| {
                                skips.lock().push(skip);
                                let continuation = continuation.clone();
                                async move {
                                    let page = if skip.is_none() {
                                        CatalogPage { items: vec![title("first")], raw_item_count: 20, next_skip: Some(20) }
                                    } else {
                                        continuation.acquire().await.unwrap().forget();
                                        CatalogPage { items: vec![title("first"), title("second")], raw_item_count: 2, next_skip: None }
                                    };
                                    Ok(page)
                                }
                            },
                            |preview| {
                                let _ = previews.send(preview);
                            },
                        )
                        .await
                        .unwrap();
                        let _ = publish.send(complete);
                    }
                },
                |page| results.lock().push(page),
            )
            .await;
        })
    };
    run_current().await;
    assert_eq!(results.lock().len(), 1);
    assert_eq!(results.lock()[0].items, vec![title("first")]);
    assert!(!job.is_finished());
    continuation.add_permits(1);
    job.await.unwrap();
    assert_eq!(*skips.lock(), vec![None, Some(20)]);
    let last = results.lock().last().unwrap().clone();
    assert_eq!(last.items, vec![title("first"), title("second")]);
    assert_eq!(last.raw_item_count, 22);
    assert_eq!(last.next_skip, None);
}

#[tokio::test]
async fn cancelling_continuation_keeps_first_page_and_stops_further_fetching() {
    let results: Arc<Mutex<Vec<CatalogPage>>> = Arc::default();
    let fetches = Arc::new(AtomicUsize::new(0));
    let job = {
        let (results, fetches) = (results.clone(), fetches.clone());
        tokio::spawn(async move {
            let _ = load_home_catalog_preview(
                true,
                64,
                4,
                |_, _| {
                    let call = fetches.fetch_add(1, Ordering::SeqCst) + 1;
                    async move {
                        if call > 1 {
                            std::future::pending::<()>().await;
                        }
                        Ok(CatalogPage { items: vec![title("first")], raw_item_count: 20, next_skip: Some(20) })
                    }
                },
                |preview| results.lock().push(preview),
            )
            .await;
        })
    };
    run_current().await;
    job.abort();
    assert!(job.await.unwrap_err().is_cancelled());
    assert_eq!(results.lock().len(), 1);
    assert_eq!(fetches.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn slow_catalog_does_not_block_ready_results_or_later_catalogs() {
    let slow_catalog = Arc::new(Semaphore::new(0));
    let results: Arc<Mutex<Vec<i32>>> = Arc::default();
    let job = {
        let (slow_catalog, results) = (slow_catalog.clone(), results.clone());
        tokio::spawn(async move {
            for_each_update_by_server(
                (0..6).collect::<Vec<i32>>(),
                2,
                2,
                |_| "server".to_string(),
                |request, publish: mpsc::UnboundedSender<i32>| {
                    let slow_catalog = slow_catalog.clone();
                    async move {
                        if request == 0 {
                            slow_catalog.acquire().await.unwrap().forget();
                        }
                        let _ = publish.send(request);
                    }
                },
                |result| results.lock().push(result),
            )
            .await;
        })
    };
    run_current().await;
    assert_eq!(*results.lock(), vec![1, 2, 3, 4, 5]);
    slow_catalog.add_permits(1);
    job.await.unwrap();
    let mut all = results.lock().clone();
    all.sort_unstable();
    assert_eq!(all, (0..6).collect::<Vec<i32>>());
}

struct Active(Arc<AtomicUsize>);

impl Drop for Active {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn fetch_concurrency_is_bounded_and_cancellation_stops_workers() {
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let job = {
        let (active, peak) = (active.clone(), peak.clone());
        tokio::spawn(async move {
            for_each_update_by_server(
                (0..10).collect::<Vec<i32>>(),
                4,
                4,
                |_| "server".to_string(),
                |_, _publish: mpsc::UnboundedSender<()>| {
                    let (active, peak) = (active.clone(), peak.clone());
                    async move {
                        let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                        let _active = Active(active.clone());
                        peak.fetch_max(now, Ordering::SeqCst);
                        std::future::pending::<()>().await;
                    }
                },
                |_| {},
            )
            .await;
        })
    };
    run_current().await;
    assert_eq!(peak.load(Ordering::SeqCst), 4);
    job.abort();
    assert!(job.await.unwrap_err().is_cancelled());
    assert_eq!(active.load(Ordering::SeqCst), 0);
}
