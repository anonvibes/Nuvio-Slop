//! desktop-bridge LibraryExtrasBridge.kt (`library.extras`, `library.setLayout`, `library.setSort`,
//! `cloud.snapshot`, `cloud.refresh`) with library/LibraryProviderOrders.kt.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::app::App;
use crate::bridge::{BridgeError, Params};
use crate::core::{Core, StateFlow};
use crate::tracking::{TrackingLibrarySorter, TrackingProviderId};

use super::cloud_library_models::{CloudLibraryFile, CloudLibraryItem, CloudLibraryPlaybackTargetLookupResult};
use super::library_display_settings::{
    available_library_sort_options, effective_library_sort_option, sort_library_items, sort_library_sections, LibraryLayoutMode,
    LibrarySortOption,
};
use super::library_models::LibrarySourceMode;

type ProviderOrders = HashMap<String, HashMap<String, i32>>;
type OrderReceiver = (String, watch::Receiver<Option<Vec<String>>>);
/// What the provider orders depend on: source, section types, effective sort.
type OrderQuery = (LibrarySourceMode, Vec<String>, LibrarySortOption);

/// Kotlin `object LibraryExtrasBridge`; reached as `app.library.library_extras_bridge`.
pub struct LibraryExtrasBridge {
    core: Arc<Core>,
    /// Kotlin `val changes = MutableSharedFlow<Unit>` (a counter bumped on each change).
    pub changes: StateFlow<u64>,
    provider_orders: Mutex<ProviderOrders>,
    observing: AtomicBool,
    orders_failed: AtomicBool,
}

impl LibraryExtrasBridge {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, changes: StateFlow::new(0), provider_orders: Default::default(), observing: AtomicBool::new(false), orders_failed: AtomicBool::new(false) }
    }

    pub async fn dispatch(&self, method: &str, params: &Params) -> Result<Value, BridgeError> {
        let app = self.core.app();
        let display = &app.library.library_display_settings_repository;
        let required = |key: &str| params.opt_str(key).ok_or_else(|| BridgeError::failed(format!("{key} is required")));
        Ok(match method {
            "library.extras" => self.snapshot(),
            "library.setLayout" => {
                let value = required("layout")?.to_uppercase();
                let layout = [LibraryLayoutMode::HORIZONTAL, LibraryLayoutMode::VERTICAL]
                    .into_iter()
                    .find(|l| format!("{l:?}") == value)
                    .ok_or_else(|| BridgeError::failed("Unknown layout"))?;
                display.set_layout_mode(layout);
                self.snapshot()
            }
            "library.setSort" => {
                let value = required("sort")?.to_uppercase();
                let sort = LibrarySortOption::ENTRIES
                    .into_iter()
                    .find(|s| s.name() == value)
                    .ok_or_else(|| BridgeError::failed("Unknown sort option"))?;
                display.set_sort_option(sort);
                self.snapshot()
            }
            "cloud.snapshot" => {
                app.library.cloud_library_repository.ensure_loaded();
                self.cloud_snapshot()
            }
            "cloud.refresh" => {
                app.library.cloud_library_repository.refresh();
                self.cloud_snapshot()
            }
            _ => return Err(BridgeError::failed("Unknown method")),
        })
    }

    fn observe_orders(&self) {
        if tokio::runtime::Handle::try_current().is_err() || self.observing.swap(true, Ordering::SeqCst) {
            return;
        }
        tokio::spawn(run_order_observer(self.core.app()));
    }

    pub fn snapshot(&self) -> Value {
        let app = self.core.app();
        let library = &app.library.library_repository;
        library.ensure_loaded();
        app.library.library_display_settings_repository.ensure_loaded();
        self.observe_orders();
        let state = library.ui_state.value();
        let display = app.library.library_display_settings_repository.ui_state.value();
        let orders = self.provider_orders.lock().clone();
        let sort = if self.orders_failed.load(Ordering::SeqCst) {
            LibrarySortOption::DEFAULT
        } else {
            effective_library_sort_option(display.sort_option, state.source_mode)
        };
        let sorted_items = sort_library_items(&state.items, sort, state.source_mode, None);
        let sorted_sections = sort_library_sections(&state.sections, sort, state.source_mode, &orders);
        let tabs: Vec<Value> = library
            .library_list_tabs(None)
            .iter()
            .map(|tab| {
                json!({
                    "key": tab.key,
                    "title": tab.title,
                    "provider": tab.provider_id.map(|p| p.storage_id()),
                    "membershipDestination": tab.is_membership_destination,
                })
            })
            .collect();
        json!({
            "source": format!("{:?}", state.source_mode).to_lowercase(),
            "layout": format!("{:?}", display.layout_mode).to_lowercase(),
            "sort": sort.name().to_lowercase(),
            "sortOptions": available_library_sort_options(state.source_mode).iter().map(|o| o.name().to_lowercase()).collect::<Vec<_>>(),
            "orderedKeys": sorted_items.iter().map(|i| format!("{}|{}", i.r#type, i.id)).collect::<Vec<_>>(),
            "tabs": tabs,
            "items": state.items.iter().map(|item| json!({
                "id": item.id,
                "type": item.r#type,
                "savedAt": item.saved_at_epoch_ms,
                "listKeys": item.list_keys,
                "category": item.media_category.as_ref().unwrap_or(&item.r#type),
            })).collect::<Vec<_>>(),
            "sections": sorted_sections.iter().map(|section| json!({
                "type": section.r#type,
                "title": section.display_title,
                "items": section.items.iter().map(|i| format!("{}|{}", i.r#type, i.id)).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }

    pub fn cloud_snapshot(&self) -> Value {
        let state = self.core.app().library.cloud_library_repository.ui_state.value();
        let providers: Vec<Value> = state
            .providers
            .iter()
            .map(|provider| {
                let items: Vec<Value> = provider
                    .items
                    .iter()
                    .map(|item| {
                        let files: Vec<Value> = item
                            .files
                            .iter()
                            .map(|file| json!({ "key": file.stable_key(), "name": file.name, "size": file.size_bytes, "playable": file.playable }))
                            .collect();
                        json!({
                            "key": item.stable_key(),
                            "name": item.name,
                            "type": format!("{:?}", item.r#type).to_lowercase(),
                            "status": item.status.as_deref().unwrap_or(""),
                            "size": item.size_bytes,
                            "progress": item.progress_fraction,
                            "files": files,
                        })
                    })
                    .collect();
                json!({ "id": provider.provider_id(), "name": provider.provider_name(), "error": provider.error_message, "items": items })
            })
            .collect();
        json!({ "enabled": state.is_enabled, "loading": state.is_refreshing, "loaded": state.is_loaded, "providers": providers })
    }

    pub fn target(&self, item_key: &str, file_key: &str) -> anyhow::Result<(CloudLibraryItem, CloudLibraryFile)> {
        let state = self.core.app().library.cloud_library_repository.ui_state.value();
        let item = state
            .providers
            .into_iter()
            .flat_map(|p| p.items)
            .find(|i| i.stable_key() == item_key)
            .ok_or_else(|| anyhow::anyhow!("Cloud item unavailable"))?;
        let file = item
            .files
            .iter()
            .find(|f| f.stable_key() == file_key)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("Cloud file unavailable"))?;
        Ok((item, file))
    }

    pub async fn resume_target(&self, item_key: &str, video_id: &str) -> anyhow::Result<(CloudLibraryItem, CloudLibraryFile)> {
        use CloudLibraryPlaybackTargetLookupResult as Lookup;
        let app = self.core.app();
        match app.library.cloud_library_repository.find_playback_target_for_progress_result(item_key, video_id).await {
            Lookup::Found { target } => Ok((target.item, target.file)),
            Lookup::Disabled => anyhow::bail!("The cloud library is turned off. Turn it on in Settings."),
            Lookup::NotConnected { provider_name } => anyhow::bail!(
                "Connect {} in Settings to play this file.",
                provider_name.as_deref().unwrap_or("your cloud service")
            ),
            Lookup::NotFound => anyhow::bail!("This file is no longer in your cloud library."),
        }
    }
}

fn order_query(app: &App) -> OrderQuery {
    let (source, types) = app.library.library_repository.ui_state.with(|s| {
        (s.source_mode, s.sections.iter().map(|section| section.r#type.clone()).collect::<Vec<_>>())
    });
    let selected = app.library.library_display_settings_repository.ui_state.with(|s| s.sort_option);
    (source, types, effective_library_sort_option(selected, source))
}

fn order_receivers(app: &App, (source, types, sort): &OrderQuery) -> Vec<OrderReceiver> {
    let provider = match source {
        LibrarySourceMode::Local => return Vec::new(),
        LibrarySourceMode::Simkl => TrackingProviderId::Simkl,
        LibrarySourceMode::Mdblist => TrackingProviderId::Mdblist,
    };
    let Some(sorter) = app.tracking.tracking_provider_registry.library_provider(provider).and_then(|p| p.list_sorter()) else {
        return Vec::new();
    };
    sorter_receivers(&*sorter, types, *sort)
}

/// Kotlin `observeLibraryProviderOrders`: one order flow per list, none for sorts done on this device.
fn sorter_receivers(sorter: &dyn TrackingLibrarySorter, types: &[String], sort: LibrarySortOption) -> Vec<OrderReceiver> {
    let mut receivers: Vec<OrderReceiver> = Vec::new();
    for key in types {
        if receivers.iter().any(|(k, _)| k == key) {
            continue;
        }
        let flow = match sort {
            LibrarySortOption::ADDED_DESC | LibrarySortOption::ADDED_ASC => {
                sorter.observe_added_order(key, sort == LibrarySortOption::ADDED_DESC)
            }
            LibrarySortOption::RELEASED_DESC | LibrarySortOption::RELEASED_ASC => {
                sorter.observe_release_order(key, sort == LibrarySortOption::RELEASED_DESC)
            }
            _ => return Vec::new(),
        };
        receivers.push((key.clone(), flow.subscribe()));
    }
    receivers
}

/// The ranks of the orders received so far.
fn ranks_from(receivers: &mut [OrderReceiver]) -> ProviderOrders {
    receivers
        .iter_mut()
        .filter_map(|(key, rx)| {
            let keys = rx.borrow_and_update().clone()?;
            Some((key.clone(), keys.into_iter().enumerate().map(|(index, item)| (item, index as i32)).collect()))
        })
        .collect()
}

/// The sorter's failure flag, for queries that use a provider order.
fn order_failure(app: &App, (source, types, sort): &OrderQuery) -> Option<StateFlow<bool>> {
    let provider = match source {
        LibrarySourceMode::Local => return None,
        LibrarySourceMode::Simkl => TrackingProviderId::Simkl,
        LibrarySourceMode::Mdblist => TrackingProviderId::Mdblist,
    };
    let ordered = matches!(
        sort,
        LibrarySortOption::ADDED_DESC | LibrarySortOption::ADDED_ASC | LibrarySortOption::RELEASED_DESC | LibrarySortOption::RELEASED_ASC
    );
    if !ordered || types.is_empty() {
        return None;
    }
    app.tracking.tracking_provider_registry.library_provider(provider).and_then(|p| p.list_sorter())?.order_failure()
}

/// Kotlin `observeOrders`: follows the orders of the current query, starting over when the query changes.
async fn run_order_observer(app: Arc<App>) {
    let mut library = app.library.library_repository.ui_state.subscribe();
    let mut display = app.library.library_display_settings_repository.ui_state.subscribe();
    let mut published: Option<ProviderOrders> = None;
    loop {
        let query = order_query(&app);
        let mut receivers = order_receivers(&app, &query);
        let mut failure = order_failure(&app, &query).map(|flow| flow.subscribe());
        loop {
            let failed = failure.as_mut().is_some_and(|rx| *rx.borrow_and_update());
            if app.library.library_extras_bridge.orders_failed.swap(failed, Ordering::SeqCst) != failed {
                app.library.library_extras_bridge.changes.modify(|n| *n += 1);
            }
            let orders = ranks_from(&mut receivers);
            if published.as_ref() != Some(&orders) {
                published = Some(orders.clone());
                let bridge = &app.library.library_extras_bridge;
                *bridge.provider_orders.lock() = orders;
                bridge.changes.modify(|n| *n += 1);
            }
            let order_changed = async {
                let waits: Vec<_> = receivers.iter_mut().map(|(_, rx)| Box::pin(rx.changed())).collect();
                if waits.is_empty() {
                    std::future::pending::<()>().await;
                } else if futures::future::select_all(waits).await.0.is_err() {
                    std::future::pending::<()>().await;
                }
            };
            let failure_changed = async {
                if let Some(rx) = failure.as_mut() {
                    if rx.changed().await.is_ok() {
                        return;
                    }
                }
                std::future::pending::<()>().await
            };
            tokio::select! {
                _ = failure_changed => continue,
                changed = library.changed() => if changed.is_err() { return },
                changed = display.changed() => if changed.is_err() { return },
                _ = order_changed => continue,
            }
            library.borrow_and_update();
            display.borrow_and_update();
            if order_query(&app) != query {
                break;
            }
        }
    }
}

/// Kotlin `LibraryProviderOrdersTest`. Its last two cases (a failing flow, cancelling on a sort change) are
/// properties of Kotlin flows: here the sorter raises `order_failure` and the receivers are simply dropped.
#[cfg(test)]
mod provider_order_tests {
    use super::*;
    use crate::library::library_models::{LibraryItem, LibrarySection};

    const FIRST: &str = "mdblist:list:7";
    const SECOND: &str = "mdblist:list:8";

    type Order = Option<Vec<String>>;

    #[derive(Default)]
    struct Sorter {
        added: Mutex<HashMap<String, StateFlow<Order>>>,
        release: Mutex<HashMap<bool, Vec<String>>>,
        requested: Mutex<Vec<(String, bool)>>,
    }

    impl TrackingLibrarySorter for Sorter {
        fn observe_added_order(&self, list_key: &str, descending: bool) -> StateFlow<Order> {
            self.requested.lock().push((list_key.to_string(), descending));
            self.added.lock().get(list_key).expect("Unexpected request").clone()
        }
        fn observe_release_order(&self, list_key: &str, descending: bool) -> StateFlow<Order> {
            self.requested.lock().push((list_key.to_string(), descending));
            StateFlow::new(Some(self.release.lock().get(&descending).expect("Unexpected request").clone()))
        }
    }

    fn items() -> Vec<LibraryItem> {
        [("1", "movie", "Zulu"), ("1", "series", "Alpha"), ("2", "movie", "Bravo")]
            .into_iter()
            .map(|(id, kind, name)| {
                serde_json::from_value(json!({"id": id, "type": kind, "name": name, "savedAtEpochMs": 0})).expect("item")
            })
            .collect()
    }
    fn keys() -> Vec<String> {
        items().iter().map(crate::library::library_display_settings::library_display_item_key).collect()
    }
    fn reversed() -> Vec<String> {
        keys().into_iter().rev().collect()
    }
    fn section(key: &str) -> LibrarySection {
        LibrarySection { r#type: key.to_string(), display_title: key.to_string(), items: items() }
    }
    fn names(section: &LibrarySection) -> Vec<&str> {
        section.items.iter().map(|i| i.name.as_str()).collect()
    }

    #[test]
    fn title_and_provider_sorts_do_not_request_remote_added_orders() {
        let sorter = Sorter::default();
        let lists = vec![FIRST.to_string()];
        for option in [LibrarySortOption::DEFAULT, LibrarySortOption::TITLE_ASC, LibrarySortOption::TITLE_DESC] {
            assert!(ranks_from(&mut sorter_receivers(&sorter, &lists, option)).is_empty());
        }
        assert!(ranks_from(&mut sorter_receivers(&sorter, &[], LibrarySortOption::ADDED_DESC)).is_empty());
        assert!(sorter.requested.lock().is_empty());
    }

    #[test]
    fn release_sorts_use_the_provider_release_order_in_both_directions() {
        let sorter = Sorter::default();
        sorter.release.lock().extend([(true, reversed()), (false, keys())]);
        let sections = vec![section(FIRST)];
        for (option, expected) in [
            (LibrarySortOption::RELEASED_DESC, ["Bravo", "Alpha", "Zulu"]),
            (LibrarySortOption::RELEASED_ASC, ["Zulu", "Alpha", "Bravo"]),
        ] {
            let orders = ranks_from(&mut sorter_receivers(&sorter, &[FIRST.to_string()], option));
            let sorted = sort_library_sections(&sections, option, LibrarySourceMode::Mdblist, &orders);
            assert_eq!(names(&sorted[0]), expected);
        }
        let directions: Vec<bool> = sorter.requested.lock().iter().map(|(_, d)| *d).collect();
        assert_eq!(directions, [true, false]);
    }

    #[test]
    fn horizontal_lists_each_use_their_own_server_order_without_added_timestamps() {
        let sorter = Sorter::default();
        sorter.added.lock().insert(FIRST.to_string(), StateFlow::new(Some(keys())));
        sorter.added.lock().insert(SECOND.to_string(), StateFlow::new(Some(reversed())));
        let lists = [FIRST.to_string(), SECOND.to_string()];
        let orders = ranks_from(&mut sorter_receivers(&sorter, &lists, LibrarySortOption::ADDED_DESC));
        assert_eq!(orders.len(), 2);
        let sections = vec![section(FIRST), section(SECOND)];
        let sorted = sort_library_sections(&sections, LibrarySortOption::ADDED_DESC, LibrarySourceMode::Mdblist, &orders);
        assert_eq!(names(&sorted[0]), ["Zulu", "Alpha", "Bravo"]);
        assert_eq!(names(&sorted[1]), ["Bravo", "Alpha", "Zulu"]);
        assert_eq!(*sorter.requested.lock(), [(FIRST.to_string(), true), (SECOND.to_string(), true)]);
    }

    #[test]
    fn active_orders_update_when_the_provider_refreshes_its_cache() {
        let sorter = Sorter::default();
        let flow = StateFlow::new(Some(keys()));
        sorter.added.lock().insert(FIRST.to_string(), flow.clone());
        let mut receivers = sorter_receivers(&sorter, &[FIRST.to_string()], LibrarySortOption::ADDED_ASC);
        let first_key = keys()[0].clone();
        assert_eq!(ranks_from(&mut receivers)[FIRST].get(&first_key), Some(&0));
        flow.set(Some(reversed()));
        assert_eq!(ranks_from(&mut receivers)[FIRST].get(&first_key), Some(&2));
        flow.set(None);
        assert!(ranks_from(&mut receivers).is_empty());
    }
}
