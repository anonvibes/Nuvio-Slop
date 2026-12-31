# Porting the Kotlin engine to engine-rs

One cargo package: library `nuvio_engine` + binary `nuvio-backend`. The foundation (`src/core`, `src/bridge`,
`src/app.rs`, `src/testing.rs`, `src/lib.rs`, `src/main.rs`, `Cargo.toml`, `build.rs`) is finished. You port ONE
area and edit ONLY files inside `src/<your_area>/` (plus tests in `tests/all/<your_area>_*.rs`).
Do not edit the foundation, another area's folder, or `Cargo.toml` (every likely dependency is already there;
if one is truly missing, say so in your report instead of adding it).

Areas: account, home, content, metadata, tracking, watch, library, streams, debrid, servers, social,
player_settings, player_runtime, native, subsync_auto, subsync_load, audiosync, runtime.

## 1. Kotlin object -> Service

Each area has `src/<area>/mod.rs` with `pub struct Service` and `pub fn register(app, bridge)`.
Exception: `native` is a library area (the player DLL and window calls) with no bridge methods and no `register`;
`app.native` is an `Arc<native::Service>` and `player_runtime` registers the playback methods that use it.

| Kotlin | Rust |
| --- | --- |
| `object FooRepository` / singleton | a struct `FooRepository` in `src/<area>/foo_repository.rs`, held as a `pub` field of the area's `Service` (`app.<area>.foo_repository`) |
| `private val _state = MutableStateFlow(X)` + `val state = _state.asStateFlow()` | field `pub state: StateFlow<X>` (`crate::core::StateFlow`), `X: Clone + PartialEq` |
| `_state.value = x` | `self.state.set(x)` (wakes collectors only if changed, like Kotlin) |
| `_state.update { it.copy(a = 1) }` | `self.state.update(\|s\| X { a: 1, ..s.clone() })` or `self.state.modify(\|s\| s.a = 1)` |
| `state.value` | `self.state.value()` (clone) or `self.state.with(\|s\| ...)` |
| `scope.launch { flow.collect { ... } }` | `flow.collect(move \|value\| async move { ... })` (returns a JoinHandle; `abort()` = cancel) |
| `combine(a, b)` | `let (mut ra, mut rb) = (a.subscribe(), b.subscribe()); loop { tokio::select! { _ = ra.changed() => {}, _ = rb.changed() => {} } ... }` |
| `suspend fun` | `async fn` |
| `Mutex.withLock` | `tokio::sync::Mutex` when held across `.await`, otherwise `parking_lot::Mutex` (never hold it across `.await`) |
| `CoroutineScope.launch` | `tokio::spawn` |
| `data class` with `@Serializable` | `#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]` struct, `#[serde(rename_all = "camelCase")]` or per-field `#[serde(rename)]` so the JSON is byte-for-byte the Kotlin one; `#[serde(default)]` for fields with Kotlin defaults |
| `JsonObject` / `buildJsonObject` | `serde_json::Value` / `json!({...})` (key order is preserved: write keys in the Kotlin order) |

`Service::new(core: Arc<Core>) -> Self` builds the area's repositories. It must not do network or slow disk work,
must not need other areas, and must not spawn observers (do that in `register`). Keep its signature.

Stateless helpers (`object FooParser`, top-level functions) become plain `pub fn`s in their own file.

## 2. Reaching another area

All areas hang off `crate::app::App` (always an `Arc<App>`): `app.account`, `app.library`, ... and `app.core`.
Inside a Service or repository (which holds `core: Arc<Core>`) get it with `self.core.app()`:

```rust
let profile = self.core.app().account.profile_repository.active_profile_id();
```

Rules, so that caller and callee written by different people meet:

- Public function signatures mirror Kotlin exactly: same name in snake_case, same parameters in the same order,
  NO extra `app` parameter. `ProfileRepository.activeProfileId` (in area account) is called as
  `app.account.profile_repository.active_profile_id()`: every Kotlin object is a `pub` field of its area Service, named
  after the object in snake_case. Kotlin `val x: StateFlow<T>` is a `pub x: StateFlow<T>` field.
- Never call `core.app()` inside `Service::new` or anything it calls (the App does not exist yet; it panics).
  Do not store the `Arc<App>` in a field (reference cycle); call `core.app()` when needed.
- Call only `pub` items of another area; never edit or `mod`-include its files. If what you need is not there yet,
  call it by the rule above anyway and list it in your report.
- Bridge handlers and observers get the `Arc<App>` in `register` (clone it into the closure).

## 3. Bridge methods, snapshots, events

The protocol is in `src/bridge/mod.rs` (POST `/rpc`, WebSocket `/events`, bearer token). Register in your
area's `register`, which runs once at startup inside the tokio runtime, before the server accepts calls:

```rust
pub fn register(app: &Arc<App>, bridge: &Bridge) {
    let a = app.clone();
    bridge.register("library.toggle", MethodOptions::SERIAL, move |params: Params, _ctx: CallContext| {
        let app = a.clone();
        async move {
            let id = params.str("id")?;                    // "id is required" on failure, like requireParam
            app.library.toggle(&app, &id).await?;
            Ok(json!({}))                                   // the "result" JSON, same shape as Kotlin
        }
    });

    let a = app.clone();
    bridge.register_snapshot("library", move || {
        let app = a.clone();
        async move { Some(app.library.snapshot_json()) }   // None = send nothing
    });

    // Observer: Kotlin `later { Repo.state.collect { emit("library", snapshot()) } }`
    let a = app.clone();
    app.library.state.collect(move |_| {
        let app = a.clone();
        async move { app.core.bridge.emit("library", app.library.snapshot_json()) }
    });
}
```

Signatures (`use crate::bridge::{Bridge, BridgeError, BridgeResult, CallContext, MethodOptions, Params};`):

- `bridge.register(method: &str, options: MethodOptions, handler: Fn(Params, CallContext) -> Future<Output = Result<Value, BridgeError>>)`.
  Panics if the method name is already registered: each method belongs to exactly one area.
- `MethodOptions::SERIAL` = normal (request must carry `epoch`; one call at a time, Kotlin `rpcMutex`).
  `MethodOptions::CONCURRENT` = Kotlin `runsBesideOtherCalls` (slow read-only lookups).
  Add `.epoch_optional()` for methods in Kotlin `epochOptionalMethods`, `.epoch_changing()` for
  `epochChangingMethods`, `.answer_when_stale()` only for `session.snapshot`.
- `bridge.register_snapshot(topic: &str, Fn() -> Future<Output = Option<Value>>)`: first message a newly
  connected screen gets for the topic. One per topic.
- `bridge.emit(topic: &str, data: Value)`; `bridge.emit_for_epoch(topic, data, epoch)` drops data computed for an older epoch.
- `bridge.epoch() -> u64`, `bridge.bump_epoch() -> u64` (only where Kotlin increments `currentEpoch`: sign in/out, profile switch/delete).
- `bridge.call(method, params: Value) -> BridgeResult` runs a handler directly (tests).
- `bridge.request_shutdown()` for `app.shutdown`.
- `playback.stop` and `app.shutdown` MUST be registered `CONCURRENT` (Kotlin runs them outside `rpcMutex` so they can
  interrupt a `playback.start` that is still running).
- `bridge.add_routes(axum::Router)`: extra plain HTTP routes on the same port (`/plex-art`, `/silo-art`, `/profile-background`); `bridge.port()` after start.
- `Params`: `str(key)?`, `opt_str`, `bool(key)?`, `opt_bool`, `i64(key)?`, `opt_i64`, `opt_f64`, `opt_object`, `opt_array`, `get`, `decode::<T>()?`, `.0` (raw map).
- `CallContext { id, method, epoch }`.

Method names, topic names and every JSON shape must equal `desktop-bridge/contract/schema.json`, the Kotlin
`*Bridge.kt` that builds them, and what `desktop-ui/src` reads. Port the Kotlin `dispatch` branch for your methods
literally. Not done by the foundation (the owning area must do it inside its handlers/emitters): Kids
filtering (`KidsBridge.authorize/sanitizeReply/sanitizeTopic`), the Plex art proxy rewriting of results/events, the Home event coalescing, and cancelling a
running `playback.start` from `playback.stop`.

## 4. Errors

- Handlers return `Result<Value, BridgeError>`. `BridgeError::new("CODE", "message")` = Kotlin
  `BridgeFeatureException(code, message)`; `BridgeError::failed("message")` = Kotlin `error(..)`/`require(..)`
  (code `operation_failed`); `BridgeError::stale()` = `error("STALE_EPOCH")`.
- `?` converts `anyhow::Error`, `serde_json::Error`, `std::io::Error`, `SupabaseError`, `HttpError` into `operation_failed`.
- Inside an area use `anyhow::Result<T>` or your own `thiserror` enum; never `unwrap()`/`expect()` on data from
  disk, network or the screens. Where Kotlin has `runCatching { }.getOrNull()` use `.ok()`. A panic in a handler
  is answered as `operation_failed`, but a panic in an observer task kills that observer.
- Never put URLs, tokens or response bodies in log lines. Log with `crate::core::log::line("Tag", "text")`
  (redacted, goes to the shell's diagnostics file); register secrets with `crate::core::log::add_secret(&value)`.
  Do not use `println!`: stdout carries the `NUVIO_BRIDGE_READY` line.

Deadlocks Kotlin does not have: do not touch a `Store` inside its own `store.update(|edit| ..)` (use `edit`), and do not
read or set a `StateFlow` inside its own `update`/`modify`/`with` closure.

## 5. Core (`core: Arc<Core>`, also `app.core`)

Fields: `core.real: bool`, `core.storage`, `core.http`, `core.supabase`, `core.bridge`.

### Storage (`core::storage`) = Kotlin `DesktopStorage`

Same files as the Kotlin app: `<root>/<name>.properties` in java.util.Properties format.

- `core.storage.store(name: &str) -> Arc<Store>`: use the EXACT store name from the Kotlin `*Storage.desktop.kt`
  (`DesktopStorage.store("nuvio_library")`) and the exact keys.
- `Store`: `get_string(key) -> Option<String>`, `put_string(key, Option<&str>)` (None removes),
  `put_strings(&[(key, Option<&str>)])`, `get_boolean/put_boolean`, `get_int/put_int` (i32), `get_long/put_long`,
  `get_float/put_float` (f32), `get_string_set(key) -> Option<Vec<String>>`, `put_string_set(key, &[String])`,
  `get_json::<T>(key) -> Option<T>`, `put_json(key, &T)`, `contains`, `keys`, `remove`, `remove_all`,
  `remove_profile_keys(suffix)`, `update(|edit| { edit.put_string(..); Ok::<_, E>(()) })` (one file write; Err rolls back).
- A failed write during a bridge call turns its answer into "Could not save on this computer". `try_put_string` returns whether it saved; `quietly` marks writes whose failure stays silent.
- Profile scoping: Kotlin keys ending in `_<profileId>` -> `core::storage::profile_key("items", profile_id)` gives `"items_3"`.
  Where Kotlin builds the key differently, copy Kotlin. `core.storage.clear_profile_data(profile_id)`, `core.storage.wipe()`.
- `core.storage.root_dir()`, `core.storage.cache_dir()` for files Kotlin keeps outside the stores
  (`DesktopCache`, avatars, downloads): same relative paths as Kotlin.
- JSON payloads saved in a store must stay readable by Kotlin: same field names, same defaults.

### HTTP (`core.http`) = Kotlin `httpClient` (add-ons, TMDB, debrid, everything except the Nuvio server)

Redirects are NOT followed, 30 s request / 15 s connect timeout, as in `ApiHttpClient.desktop.kt`.

- `core.http.get(url, &[(header, value)]).await -> Result<HttpResponse, HttpError>` (any status is Ok)
- `core.http.get_text(url, headers).await -> Result<String, HttpError>` (non-2xx = `HttpError::Status`)
- `core.http.get_json(url, headers).await -> Result<Value, HttpError>`
- `core.http.post_json(url, headers, &body).await -> Result<HttpResponse, HttpError>`
- `core.http.send(core.http.raw().request(..)...).await` for anything else; `core.http.raw()` is the `reqwest::Client`
  (streaming, per-request `.timeout(..)`); `core.http.raw_following()` follows redirects.
- `HttpResponse { status, headers, body }` with `.is_success()`, `.text()`, `.json()`, `.header(name)`.
- Set the same request headers (User-Agent etc.) the Kotlin call site sets; the client adds none.

### Nuvio server (`core.supabase`) = supabase-kt (`SupabaseProvider.client`)

- Session: `session() -> &StateFlow<Option<Session>>`, `current_session()`, `current_user_id()`,
  `sign_in_with_password(email, password).await`, `sign_up(email, password, data).await -> Option<Session>`,
  `sign_in_anonymously().await`, `refresh_session().await`, `sign_out().await`, `retrieve_user().await`,
  `import_session(Session)`, `clear_session()`, `access_token().await -> Option<String>` (refreshes when near expiry),
  `auth_request(method, path, body).await`.
  `Session`: `access_token()`, `refresh_token()`, `user()`, `user_id()`, `email()`, `is_anonymous()`, `expires_at_millis()`.
- Tables: `core.supabase.from("table").select("a,b").eq("col", v).order("col", true).limit(n).execute().await -> Result<Value, SupabaseError>`;
  also `.insert(json)`, `.upsert(json, Some("a,b"))`, `.update(json)`, `.delete()`, `.neq/.gt/.gte/.lt/.lte/.is_in/.is/.filter(col, op, value)`,
  `.offset`, `.param`, `.header`, `.decode_list::<T>().await`, `.decode_single_or_none::<T>().await`.
  After `insert/upsert/update/delete`, chain `.select("*")` to get the rows back.
- `rpc("name", json!({..})).await -> Value`, `invoke_function("name", body).await -> Value`,
  `storage_upload(bucket, path, bytes, content_type, upsert).await`, `storage_download(bucket, path).await -> Bytes`,
  `storage_delete(bucket, &paths).await`, `storage_public_url(bucket, path)`, `raw_request(method, path, &query, body, &headers).await`.
- `SupabaseError`: `NotConfigured`, `Refused`, `NoSession`, `Http { status, code, message, body }`, `Network`, `Decode`; `.status()`.
- Not ported in core: Realtime, the fallback-address retry and the rate-limit cooldown of `SupabaseProvider`
  (the owning area adds them around its calls if the screens depend on them).
- Writes the Kotlin engine has switched off for the official server (`OfficialServerMode.kt`) stay switched off.

### Other

- `core::time`: `now_millis()`, `now_seconds()`, `now_iso()`, `millis_to_iso(ms)`, `iso_to_millis(&str) -> Option<i64>`.
- `core::config`: compiled-in `TMDB_API_KEY`, `VERSION_NAME`, `VERSION_CODE`, `backend_user_agent()`. Never log them.
- There is no i18n module: user-visible strings the engine produces are copied from the Kotlin English text
  into the area that needs them.

## 6. Naming

- One Rust file per Kotlin file, snake_case, inside your area folder: `LibraryRepository.kt` -> `src/library/library_repository.rs`;
  `Foo.desktop.kt` and `Foo.kt` merge into `foo.rs`. Sub-folders are fine for big areas. Declare them in your `mod.rs`.
- Same type names as Kotlin (`LibraryItem`, `WatchProgressEntry`); functions and fields in snake_case
  (`toggleSaved` -> `toggle_saved`); constants in SCREAMING_SNAKE_CASE.
- Bridge method and topic names, JSON keys, store names and store keys are copied exactly, never renamed.
- No Trakt code. No Android/iOS-only code. Do not port Compose UI.

## 7. Tests (never real)

- Never set `NUVIO_ENGINE_REAL`. Never read `%APPDATA%/Nuvio`, the registry, or `local.properties`.
  Never call a real host: every URL in a test is a `FakeServer` on 127.0.0.1.
- `crate::testing::test_app(None)` gives an `Arc<App>` on a throwaway folder with an in-memory session and every
  area registered. `test_app(Some(&server.url))` points the Nuvio server client at a fake server.
  `Core::for_tests(..)` gives only the core. Both need a tokio runtime (`#[tokio::test]`).
- `FakeServer::start(|request| (status, json)).await` answers every request from your closure and records them:
  `server.url`, `server.requests()` (`method`, `path`, `query`, `header(name)`, `json()`).
  `testing::fake_session_json(user_id, email)` is a sign-in answer.
- Third-party base URLs (TMDB, add-ons, debrid, ...) must be a field or parameter with the real value as the
  default, so a test can replace it with `server.url`.
- Test handlers through `app.core.bridge.call("method", json!({..})).await` and compare whole JSON values with
  what the Kotlin bridge produces. Test storage by writing with the store and reading the `.properties` back.
- Unit tests go in `#[cfg(test)] mod tests` in the file; cross-file tests in `tests/all/<area>_*.rs` (add a `mod` line to `tests/all/main.rs`).
- Prefer in-file unit tests; a new file directly in `tests/` is another slow link.
- Check with `cargo check` (warnings in your area fixed) and `cargo test <area>::`; builds are slow, compile once per batch of edits.
- It is one crate: another area that is mid-edit can break your build. Look only at errors under `src/<your_area>/`,
  wait and retry for the others, and never fix another folder.

## 8. Real-account gate

By default the engine uses a throwaway data folder, an in-memory session and no server; it refuses the
official server address and the user's data folder. Only `NUVIO_ENGINE_REAL=1` turns on the real data folder,
the saved sign-in (Windows registry) and the official server. Other switches: `NUVIO_ENGINE_DATA_DIR`,
`NUVIO_ENGINE_CACHE_DIR`, `NUVIO_ENGINE_SUPABASE_URL`, `NUVIO_ENGINE_SUPABASE_ANON_KEY`.
Area code never checks these itself and never opens the registry or the real folders directly: go through `core`.

## 9. After the interface stage (shared types and fixed signatures)

The crate checks clean with every interface in place. Signatures are now shared: change one only together
with all its callers, and say so in your report.

- **Player controller.** Kotlin `PlayerEngineController` is the trait `crate::native::PlayerEngineController`
  (`native/engine.rs`, async-trait, `Send + Sync`, Kotlin default bodies kept). The desktop controller and
  auto sync's wrapper (`AutoSyncMpvCoordinator::wrap`) implement it. `NativePlayerController` is still
  `PlayerSession`.
- **Playback snapshot.** Kotlin `PlayerPlaybackSnapshot` has one home: `crate::player_runtime::PlayerPlaybackSnapshot`
  (`crate::native::PlayerPlaybackSnapshot` re-exports it). The native session's own `PlaybackSnapshot` is the raw
  player reading; turn it into the Kotlin type with `.into()` (`is_opening = is_loading`, as Kotlin's default).
- **mpv error log.** `MpvErrorLog`, `mpv_http_status_code` and `remember_mpv_error_log` exist once, already working,
  in `native/errors.rs`; `crate::player_settings` re-exports them. `MpvErrorLog::on_log` takes `&self`.
- **Player models** (`AudioTrack`, `SubtitleTrack`, `SubtitleStyleState`, `NightMode`, `SubtitleSyncCue`,
  `PlayerMediaInfo`, `PlayerLiveStats`) live in `crate::player_settings`; `PlayerChapter`, `PlayerLaunch`,
  `PlayerResizeMode` and the skip types in `crate::player_runtime`.
- **Auto-sync audio fallback.** `AutoSyncMpvAudioFallback` (subsync_auto) takes `Option<&str>` in `set_content`
  and `Option<AppliedListener>` (an `Arc`) in `set_applied_listener`.
- **Enum spelling.** `LibrarySourceMode` variants are `Local`, `Simkl`, `Mdblist` (stored as `LOCAL` / `SIMKL` /
  `MDBLIST`). `WatchProgressSource::default()` is `NuvioSync`.
- **Serde.** `ServerPlaybackTarget` and `ServerItemRef` serialize camelCase (they ride inside `StreamItem`).
  `ServerStreamSource` holds a loader closure: it compares by its data fields plus the same loader `Arc`, and its
  `Debug` skips the loader.
- **Send + Sync.** `app.rs` fails the build if `App` stops being `Send + Sync`. Keep shared state in
  `parking_lot::Mutex` / `StateFlow`, closures as `Arc<dyn Fn .. + Send + Sync>`, and traits with `: Send + Sync`.
- **Constructors.** `App::new` and `register_all` run in `tests/all/foundation.rs` (`test_app`): never put a `todo!()`
  in a `Service::new` or a `register`.
- **Bridge method names must be unique** or startup panics. Agreed owners: `playback.*` in player_runtime (not
  runtime); `tmdb.*`, `mdblist.*` and `debrid.*` settings methods in tracking (IntegrationsBridge), so debrid and
  metadata must not register them; `playbackSettings.*` in player_settings (not audiosync); `metadataSettings.*`
  in metadata. Before registering, search the crate for the method name.
- **Placeholders still empty** (fill from the Kotlin before relying on them): `SimklSyncSnapshot`,
  `StoredWatchedPayload` / `StoredWatchedItemGroup` / `StoredWatchedAliasGroup`, `MdbListSyncSnapshot` fields,
  `AudioSyncTracker`, `MpvSpotAudioSyncFallback`. Each area's own stage-1 report lists its other guesses
  (e.g. `PlayerLiveStats` tail fields, account's `NavBarStyle` variants, `create_profile` parameters).

## Sharing the folder with the Kotlin app

- When the Kotlin app has signed a different account in, this engine stops writing to the folder until it is restarted.
- Not covered: Kotlin switching server and back and then signing in another account can still make the next
  start here treat it as a new person and clear the folder. An install from before the server was recorded
  keeps the old data for the first different account.
