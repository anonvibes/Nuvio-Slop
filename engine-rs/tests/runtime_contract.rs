//! The registered bridge methods against the contract the screens are generated from
//! (desktop-bridge/contract/schema.json), in both directions.

use std::collections::BTreeSet;

use nuvio_engine::testing::test_app;
use serde_json::Value;

const SCHEMA: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../desktop-bridge/contract/schema.json"));

/// Methods in the contract that this engine deliberately does not register, each with the reason.
/// Empty: every contract method has a handler. (Torrent/P2P and Trakt, which the engine leaves out, have
/// no methods of their own in the contract.)
const NOT_REGISTERED_ON_PURPOSE: &[(&str, &str)] = &[];

/// Registered methods that are deliberately not in the contract, each with the reason.
/// Empty: the engine adds no methods of its own.
const NOT_IN_CONTRACT_ON_PURPOSE: &[(&str, &str)] = &[];

/// Kotlin `sendInitialSnapshots`: the topics a newly connected screen is sent.
const INITIAL_TOPICS: [&str; 21] = [
    "session", "home", "library", "addons", "settings", "playback", "profiles", "appearance", "downloads",
    "dataSaver", "plugins", "servers", "libraryExtras", "cloud", "watched", "homeExtras", "authOptions", "party",
    "catalog", "discover", "searchHistory",
];

fn contract_methods() -> BTreeSet<String> {
    let schema: Value = serde_json::from_str(SCHEMA).expect("the contract is JSON");
    let methods: BTreeSet<String> = schema["$defs"]["Request"]["properties"]["method"]["enum"]
        .as_array()
        .expect("the contract lists its methods")
        .iter()
        .filter_map(|method| method.as_str().map(str::to_string))
        .collect();
    assert!(!methods.is_empty());
    methods
}

fn names(list: &[(&str, &str)]) -> BTreeSet<String> {
    list.iter().map(|(name, _)| name.to_string()).collect()
}

#[tokio::test]
async fn registered_methods_match_the_contract() {
    let app = test_app(None);
    let registered: BTreeSet<String> = app.core.bridge.method_names().into_iter().collect();
    let contract = contract_methods();

    // Comparing the whole difference with the allow-list also fails on an entry that no longer differs.
    let missing: BTreeSet<String> = contract.difference(&registered).cloned().collect();
    assert_eq!(missing, names(NOT_REGISTERED_ON_PURPOSE), "contract methods without a handler");

    let extra: BTreeSet<String> = registered.difference(&contract).cloned().collect();
    assert_eq!(extra, names(NOT_IN_CONTRACT_ON_PURPOSE), "handlers the contract does not list");
}

#[tokio::test]
async fn every_initial_topic_has_a_snapshot() {
    let app = test_app(None);
    let without: Vec<&str> = INITIAL_TOPICS.iter().copied().filter(|topic| !app.core.bridge.has_snapshot(topic)).collect();
    assert!(without.is_empty(), "no first snapshot for {without:?}");
}
