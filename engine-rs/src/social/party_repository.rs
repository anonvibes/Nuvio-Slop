//! Kotlin features/party/PartyRepository.kt.
//!
//! Kotlin runs everything on one thread; here the session's state is changed at once under `inner`
//! (so calls keep their order) and only the server calls are spawned. Channel sends never block.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

use crate::account::AuthState;
use crate::app::App;
use crate::core::{log, Core, StateFlow};

use super::party_api::{self, PartyIdentity};
use super::party_channel::{ChannelEvent, PartyChannel};
use super::party_chat::PartyChatRoom;
use super::party_models::*;
use super::party_sync::{party_sync, PartyClock};

pub const PARTY_CODE_LENGTH: usize = 6;
const PARTY_CODE_ALPHABET: &str = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const DEFAULT_NAME: &str = "Nuvio";
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(120);
const PERSIST_DELAY: Duration = Duration::from_millis(1_500);
const STATUS_DELAY: Duration = Duration::from_millis(250);
const COORDINATOR_TICK: Duration = Duration::from_millis(500);
const RESUME_GRACE: Duration = Duration::from_secs(3);
const WAIT_LIMIT: Duration = Duration::from_secs(15);
const CLOCK_SAMPLE_GAP: Duration = Duration::from_millis(400);
const CLOCK_SAMPLES: usize = 4;

#[derive(Default)]
struct Inner {
    channel: Option<PartyChannel>,
    session_tasks: Vec<JoinHandle<()>>,
    persist_job: Option<JoinHandle<()>>,
    presence_job: Option<JoinHandle<()>>,
    local_presence: Option<PartyPresence>,
    wait_started_at: Option<Instant>,
    resumed_at: Option<Instant>,
    ignored_waiting: HashSet<String>,
}

pub struct PartyRepository {
    core: Arc<Core>,
    pub state: StateFlow<PartyUiState>,
    pub playback: StateFlow<Option<PartyPlayback>>,
    pub shared_stream: StateFlow<Option<PartyStream>>,
    pub available: StateFlow<bool>,
    /// Kotlin `events` and `notices` SharedFlows: call `.subscribe()`.
    pub events: broadcast::Sender<PartyEvent>,
    pub notices: broadcast::Sender<PartyNotice>,
    mutex: tokio::sync::Mutex<()>,
    inner: Mutex<Inner>,
    clock: Mutex<PartyClock>,
    enabled: AtomicBool,
    rejoining: AtomicBool,
    started: AtomicBool,
}

impl PartyRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            state: StateFlow::new(PartyUiState::default()),
            playback: StateFlow::new(None),
            shared_stream: StateFlow::new(None),
            available: StateFlow::new(false),
            events: broadcast::channel(16).0,
            notices: broadcast::channel(8).0,
            mutex: tokio::sync::Mutex::new(()),
            inner: Mutex::new(Inner::default()),
            clock: Mutex::new(PartyClock::default()),
            enabled: AtomicBool::new(true),
            rejoining: AtomicBool::new(false),
            started: AtomicBool::new(false),
        }
    }

    /// Kotlin's `init` block: leave on sign-out, and ask the server whether parties are on.
    pub fn start_observing(&self) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        self.update_available();
        // `available` follows the active server as well as the server-side switch.
        let app = self.core.app();
        tokio::spawn(async move {
            let mut server = app.core.server_configuration.active.subscribe();
            while server.changed().await.is_ok() {
                server.borrow_and_update();
                app.social.party_repository.update_available();
            }
        });
        let app = self.core.app();
        tokio::spawn(async move {
            let mut auth = app.account.auth_repository.state.subscribe();
            loop {
                let state = auth.borrow_and_update().clone();
                let signed_in = matches!(state, AuthState::Authenticated { is_anonymous: false, .. });
                let repository = &app.social.party_repository;
                repository.update_available();
                if signed_in {
                    repository.refresh_enabled().await;
                } else if repository.state.with(|s| s.party.is_some()) {
                    let _guard = repository.mutex.lock().await;
                    repository.stop_session();
                }
                if auth.changed().await.is_err() {
                    return;
                }
            }
        });
        let app = self.core.app();
        tokio::spawn(async move {
            let mut visibility = app.account.app_foreground_monitor.visibility.subscribe();
            while visibility.changed().await.is_ok() {
                let current = *visibility.borrow_and_update();
                if current == crate::account::AppVisibility::Foreground {
                    app.social.party_repository.refresh_enabled().await;
                }
            }
        });
    }

    /// Kotlin `ServerConfigurationRepository.active.capabilities.watchParty`.
    fn server_supports_parties(&self) -> bool {
        self.core.server_configuration.active.value().capabilities.watch_party
    }

    fn update_available(&self) {
        self.available.set(self.server_supports_parties() && self.enabled.load(Ordering::SeqCst));
    }

    fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::SeqCst);
        self.update_available();
    }

    async fn refresh_enabled(&self) {
        if !self.server_supports_parties() {
            return;
        }
        let Some(enabled) = run_remote(party_api::enabled(&self.core).await) else { return };
        self.set_enabled(enabled);
        if !enabled {
            self.finish(PartyEvent::Ended);
        }
    }

    pub fn is_supported(&self) -> bool {
        self.server_supports_parties() && self.enabled.load(Ordering::SeqCst)
    }

    pub fn can_use(&self) -> bool {
        self.is_supported()
            && matches!(
                self.core.app().account.auth_repository.state.value(),
                AuthState::Authenticated { is_anonymous: false, .. }
            )
    }

    pub fn now_ms(&self) -> i64 {
        self.clock.lock().now_ms()
    }

    pub async fn create(&self, media: PartyMedia) -> Option<PartyError> {
        self.start(None, Some(media)).await
    }

    pub async fn join(&self, code: &str) -> Option<PartyError> {
        self.start(Some(normalize_party_code(code)), None).await
    }

    async fn start(&self, code: Option<String>, media: Option<PartyMedia>) -> Option<PartyError> {
        if !self.is_supported() {
            return Some(PartyError::Unavailable);
        }
        if !self.can_use() {
            return Some(PartyError::SignInRequired);
        }
        let _guard = self.mutex.lock().await;
        self.set_busy(true);
        let result = self.request_and_start(code, media).await;
        self.set_busy(false);
        result
    }

    async fn request_and_start(&self, code: Option<String>, media: Option<PartyMedia>) -> Option<PartyError> {
        let sent_at = Instant::now();
        let identity = self.identity().await;
        let response = match (&code, &media) {
            (Some(code), _) => party_api::join(&self.core, code, &identity).await,
            (None, Some(media)) => party_api::create(&self.core, &identity, media, None).await,
            (None, None) => return Some(PartyError::Network),
        };
        let Some(snapshot) = run_remote(response) else { return Some(PartyError::Network) };
        if let Some(error) = party_error_of(snapshot.error.as_deref()) {
            if error == PartyError::Unavailable {
                self.set_enabled(false);
            }
            return Some(error);
        }
        let playback = snapshot.party.as_ref().and_then(|p| p.playback.clone());
        let server_time = snapshot.server_time_ms;
        let Some(party) = to_active_party(snapshot) else { return Some(PartyError::Network) };
        self.stop_session();
        {
            let mut clock = self.clock.lock();
            clock.reset();
            if let Some(server_time) = server_time {
                clock.add_sample(server_time, sent_at);
            }
        }
        self.start_session(party, playback);
        None
    }

    fn set_busy(&self, busy: bool) {
        self.state.update(|s| PartyUiState { busy, ..s.clone() });
    }

    fn start_session(&self, party: ActiveParty, playback: Option<PartyPlayback>) {
        let app = self.core.app();
        let (channel, mut events) = PartyChannel::open(self.core.clone(), &party.id, &party.member_id);
        let key = party.media.key();
        self.playback.set(playback.filter(|p| p.media_key.as_ref().is_none_or(|k| *k == key)));
        let room = PartyChatRoom {
            party_id: party.id.clone(),
            member_id: party.member_id.clone(),
            members: party.members.clone(),
        };
        self.state.set(PartyUiState { party: Some(party), busy: self.state.with(|s| s.busy) });
        let mut inner = self.inner.lock();
        inner.channel = Some(channel);
        inner.local_presence = None;
        inner.ignored_waiting.clear();
        inner.wait_started_at = None;
        inner.resumed_at = None;
        let messages = app.clone();
        inner.session_tasks.push(tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                let repository = &messages.social.party_repository;
                match event {
                    ChannelEvent::Message(event, payload) => repository.on_message(&event, &payload),
                    ChannelEvent::Presence { joins, leaves } => repository.on_presence(&joins, &leaves),
                    ChannelEvent::Connected(connected) => repository.on_connection(connected),
                }
            }
        }));
        let heartbeat = app.clone();
        inner.session_tasks.push(tokio::spawn(async move { heartbeat.social.party_repository.heartbeat_loop().await }));
        let clock = app.clone();
        inner.session_tasks.push(tokio::spawn(async move { clock.social.party_repository.refine_clock().await }));
        let coordinator = app.clone();
        inner
            .session_tasks
            .push(tokio::spawn(async move { coordinator.social.party_repository.coordinator_loop().await }));
        drop(inner);
        app.social.party_chat.start(room);
    }

    fn stop_session(&self) {
        {
            let mut inner = self.inner.lock();
            for task in inner.session_tasks.drain(..) {
                task.abort();
            }
            if let Some(job) = inner.persist_job.take() {
                job.abort();
            }
            if let Some(job) = inner.presence_job.take() {
                job.abort();
            }
            if let Some(channel) = inner.channel.take() {
                channel.close();
            }
            inner.local_presence = None;
        }
        self.playback.set(None);
        self.shared_stream.set(None);
        self.state.set(PartyUiState::default());
        self.core.app().social.party_chat.stop();
    }

    fn party(&self) -> Option<ActiveParty> {
        self.state.with(|s| s.party.clone())
    }

    fn update_party(&self, change: impl FnOnce(&mut ActiveParty)) {
        self.state.update(|s| {
            let mut next = s.clone();
            if let Some(party) = next.party.as_mut() {
                change(party);
            }
            next
        });
    }

    fn emit(&self, event: PartyEvent) {
        let _ = self.events.send(event);
    }

    fn channel_send(&self, event: &str, payload: Value) {
        if let Some(channel) = self.inner.lock().channel.as_ref() {
            channel.send(event, payload);
        }
    }

    pub fn leave(&self) {
        let app = self.core.app();
        tokio::spawn(async move {
            let repository = &app.social.party_repository;
            let _guard = repository.mutex.lock().await;
            let Some(party) = repository.party() else { return };
            let device = repository.device_id();
            repository.stop_session();
            run_remote(party_api::leave(&repository.core, &party.id, &device).await);
        });
    }

    pub fn end(&self) {
        let app = self.core.app();
        tokio::spawn(async move {
            let repository = &app.social.party_repository;
            let _guard = repository.mutex.lock().await;
            let Some(party) = repository.party() else { return };
            let result = party_api::end(&repository.core, &party.id, &repository.device_id()).await;
            let Some(result) = run_remote(result) else { return };
            if result.error.is_none() {
                repository.stop_session();
            }
        });
    }

    pub fn remove_member(&self, member_id: &str) {
        let Some(party) = self.party() else { return };
        let member_id = member_id.to_string();
        let app = self.core.app();
        tokio::spawn(async move {
            let repository = &app.social.party_repository;
            let result =
                party_api::remove_member(&repository.core, &party.id, &repository.device_id(), &member_id).await;
            if let Some(snapshot) = run_remote(result) {
                repository.apply_snapshot(snapshot);
            }
        });
    }

    pub fn set_host_only(&self, enabled: bool) {
        let Some(party) = self.party() else { return };
        if !party.is_host() || party.host_only == enabled {
            return;
        }
        self.update_party(|p| p.host_only = enabled);
        let app = self.core.app();
        tokio::spawn(async move {
            let repository = &app.social.party_repository;
            let result =
                party_api::set_host_only(&repository.core, &party.id, &repository.device_id(), enabled).await;
            let snapshot = run_remote(result);
            if snapshot.as_ref().is_none_or(|s| s.party.is_none()) {
                repository.update_party(|p| p.host_only = party.host_only);
            }
            if let Some(snapshot) = snapshot {
                repository.apply_snapshot(snapshot);
            }
        });
    }

    pub fn set_sharing(&self, enabled: bool) {
        let Some(party) = self.party() else { return };
        if !party.is_host() || party.sharing == enabled {
            return;
        }
        self.update_party(|p| p.sharing = enabled);
        if !enabled {
            self.send_stream(None);
        }
    }

    pub fn share_stream(&self, stream: Option<PartyStream>) {
        let Some(party) = self.party() else { return };
        if !party.is_host() || !party.sharing || self.shared_stream.with(|s| *s == stream) {
            return;
        }
        self.send_stream(stream);
    }

    fn send_stream(&self, stream: Option<PartyStream>) {
        let Some(party) = self.party() else { return };
        self.shared_stream.set(stream.clone());
        self.channel_send("stream", json!({ "member_id": party.member_id, "stream": to_json(&stream) }));
    }

    pub fn publish_playback(&self, paused: bool, position_ms: i64, rate: f32) {
        let at = self.now_ms();
        self.publish(paused, position_ms, rate, false, at);
    }

    pub fn publish_media(&self, media: PartyMedia, position_ms: i64) {
        let Some(party) = self.party() else { return };
        if media == party.media || !party.is_host() {
            return;
        }
        let same_content = media.key() == party.media.key();
        self.update_party(|p| p.media = media.clone());
        let next = if same_content {
            self.playback.value()
        } else {
            let next = self.next_playback(&party, false, position_ms, 1.0, false, media.key(), self.now_ms());
            self.playback.set(Some(next.clone()));
            Some(next)
        };
        if let Some(job) = self.inner.lock().persist_job.take() {
            job.abort();
        }
        let app = self.core.app();
        tokio::spawn(async move {
            let repository = &app.social.party_repository;
            let result = party_api::update(
                &repository.core,
                &party.id,
                &repository.device_id(),
                Some(&media),
                next.as_ref(),
            )
            .await;
            if let Some(snapshot) = run_remote(result) {
                repository.apply_snapshot(snapshot);
            }
        });
    }

    /// Kotlin default `behindMs = null`.
    pub fn set_local_status(&self, status: PartyMemberStatus, media_key: Option<&str>, behind_ms: Option<i64>) {
        let Some(party) = self.party() else { return };
        let next = PartyPresence {
            member_id: party.member_id.clone(),
            status,
            media_key: media_key.map(str::to_string),
            behind_ms,
        };
        {
            let mut inner = self.inner.lock();
            if inner.local_presence.as_ref() == Some(&next) {
                return;
            }
            inner.local_presence = Some(next.clone());
            if status == PartyMemberStatus::Ready {
                inner.ignored_waiting.remove(&party.member_id);
            }
        }
        self.update_party(|p| {
            p.presence.insert(p.member_id.clone(), next.clone());
        });
        let app = self.core.app();
        let job = tokio::spawn(async move {
            tokio::time::sleep(STATUS_DELAY).await;
            app.social.party_repository.channel_send("status", to_json(&next));
        });
        let mut inner = self.inner.lock();
        if let Some(old) = inner.presence_job.take() {
            old.abort();
        }
        inner.presence_job = Some(job);
    }

    /// Ends the session (if the party is still the current one) and tells the player why.
    fn finish(&self, event: PartyEvent) {
        let Some(party_id) = self.party().map(|p| p.id) else { return };
        let app = self.core.app();
        tokio::spawn(async move {
            let repository = &app.social.party_repository;
            let _guard = repository.mutex.lock().await;
            if repository.party().is_none_or(|p| p.id != party_id) {
                return;
            }
            repository.stop_session();
            repository.emit(event);
        });
    }

    fn on_connection(&self, connected: bool) {
        if !connected {
            self.update_party(|p| {
                p.connected = false;
                let own = p.member_id.clone();
                p.presence.retain(|key, _| *key == own);
            });
            return;
        }
        self.update_party(|p| p.connected = true);
        let Some(party) = self.party() else { return };
        let presence = to_json(&self.own_presence(&party));
        if let Some(channel) = self.inner.lock().channel.as_ref() {
            channel.track(presence.clone());
            channel.send("status", presence);
        }
        if let Some(current) = self.playback.value() {
            self.channel_send("state", to_json(&current));
        }
        if party.is_host() && party.sharing {
            if let Some(stream) = self.shared_stream.value() {
                self.send_stream(Some(stream));
            }
        }
        self.request_state(&party);
        self.core.app().social.party_chat.refresh();
    }

    fn on_message(&self, event: &str, payload: &Value) {
        let Some(party) = self.party() else { return };
        let string = |key: &str| content_of(payload.get(key));
        match event {
            "state" => {
                if let Some(playback) = decode(payload) {
                    self.accept(playback);
                }
            }
            "state_request" => {
                if string("member_id").as_deref() == Some(party.member_id.as_str()) {
                    return;
                }
                self.channel_send("status", to_json(&self.own_presence(&party)));
                if party.is_host() && party.sharing {
                    if let Some(stream) = self.shared_stream.value() {
                        self.send_stream(Some(stream));
                    }
                }
                if let Some(current) = self.playback.value() {
                    self.channel_send("state", to_json(&current));
                }
            }
            "status" => {
                if let Some(status) = decode(payload) {
                    self.apply_status(status);
                }
            }
            "control" => {
                let Some(host_only) = boolean_of(payload.get("host_only")) else { return };
                if party.host_only == host_only {
                    return;
                }
                self.update_party(|p| p.host_only = host_only);
                if !party.is_host() {
                    self.emit(PartyEvent::ControlChanged { host_only });
                }
            }
            "member_joined" => {
                let announce = string("member_id");
                let app = self.core.app();
                tokio::spawn(async move { app.social.party_repository.refresh_members(announce).await });
            }
            "member_left" => self.on_member_left(string("member_id"), string("reason"), string("host_member_id")),
            "ended" => {
                if string("reason").as_deref() == Some("disabled") {
                    self.set_enabled(false);
                }
                self.finish(PartyEvent::Ended);
            }
            "media" => {
                let Some(media) = payload.get("media").and_then(decode::<PartyMedia>) else { return };
                let playback = payload.get("playback").filter(|v| !v.is_null()).and_then(decode);
                self.apply_media(media, playback);
            }
            "stream" => {
                if party.is_host() || string("member_id") != party.host_member_id {
                    return;
                }
                let stream = payload
                    .get("stream")
                    .filter(|v| !v.is_null())
                    .and_then(decode::<PartyStream>)
                    .filter(|s| is_shareable_stream_url(&s.url));
                self.shared_stream.set(stream);
            }
            "chat" => self.core.app().social.party_chat.receive(payload),
            _ => {}
        }
    }

    fn on_presence(&self, joins: &serde_json::Map<String, Value>, leaves: &serde_json::Map<String, Value>) {
        let Some(party) = self.party() else { return };
        let mut presence: HashMap<String, PartyPresence> = party.presence.clone();
        let left: Vec<&String> =
            leaves.keys().filter(|k| **k != party.member_id && !joins.contains_key(*k)).collect();
        for key in &left {
            presence.remove(*key);
        }
        for (key, state) in joins {
            if *key == party.member_id || presence.contains_key(key) {
                continue;
            }
            let decoded = decode::<PartyPresence>(state).unwrap_or_else(|| PartyPresence {
                member_id: key.clone(),
                status: PartyMemberStatus::Browsing,
                media_key: None,
                behind_ms: None,
            });
            if decoded.status == PartyMemberStatus::Ready {
                self.inner.lock().ignored_waiting.remove(key);
            }
            presence.insert(key.clone(), PartyPresence { member_id: key.clone(), ..decoded });
        }
        self.update_party(|p| p.presence = presence);
        if !left.is_empty() {
            self.request_state(&party);
        }
    }

    fn request_state(&self, party: &ActiveParty) {
        self.channel_send("state_request", json!({ "member_id": party.member_id }));
    }

    fn apply_status(&self, status: PartyPresence) {
        let Some(party) = self.party() else { return };
        if status.member_id == party.member_id {
            return;
        }
        if status.status == PartyMemberStatus::Ready {
            self.inner.lock().ignored_waiting.remove(&status.member_id);
        }
        self.update_party(|p| {
            p.presence.insert(status.member_id.clone(), status);
        });
    }

    fn own_presence(&self, party: &ActiveParty) -> PartyPresence {
        self.inner.lock().local_presence.clone().unwrap_or_else(|| PartyPresence {
            member_id: party.member_id.clone(),
            status: PartyMemberStatus::Browsing,
            media_key: None,
            behind_ms: None,
        })
    }

    fn on_member_left(&self, member_id: Option<String>, reason: Option<String>, host_member_id: Option<String>) {
        let Some(party) = self.party() else { return };
        let Some(member_id) = member_id else { return };
        if member_id == party.member_id {
            if reason.as_deref() == Some("removed") {
                self.finish(PartyEvent::Removed);
            } else {
                self.rejoin_or_finish();
            }
            return;
        }
        let name = party.member(Some(&member_id)).map(|m| m.display_name.clone());
        if party.host_member_id.as_deref() == Some(member_id.as_str()) {
            self.shared_stream.set(None);
        }
        self.update_party(|p| {
            p.members.retain(|m| m.id != member_id);
            p.presence.remove(&member_id);
            if host_member_id.is_some() {
                p.host_member_id = host_member_id;
            }
        });
        self.inner.lock().ignored_waiting.remove(&member_id);
        if let Some(name) = name {
            self.emit(PartyEvent::MemberLeft { name });
        }
    }

    async fn refresh_members(&self, announce: Option<String>) {
        let Some(party) = self.party() else { return };
        let result = party_api::heartbeat(&self.core, &party.id, &self.device_id()).await;
        let Some(snapshot) = run_remote(result) else { return };
        self.apply_snapshot(snapshot);
        let name = self.party().and_then(|p| p.member(announce.as_deref()).map(|m| m.display_name.clone()));
        if let (Some(announce), Some(name)) = (announce, name) {
            if announce != party.member_id {
                self.emit(PartyEvent::MemberJoined { name });
            }
        }
    }

    fn apply_snapshot(&self, snapshot: PartySnapshot) {
        match snapshot.error.as_deref() {
            None => {}
            Some("not_member") => return self.rejoin_or_finish(),
            Some("party_ended") => return self.finish(PartyEvent::Ended),
            Some(_) => return,
        }
        let Some(info) = snapshot.party else { return };
        let members = snapshot.members;
        self.update_party(|p| {
            p.presence.retain(|key, _| members.iter().any(|m| m.id == *key));
            p.members = members;
            p.host_member_id = info.host_member_id.clone();
            p.max_members = info.max_members;
            p.host_only = info.host_only;
        });
        if self.party().map(|p| p.media.key()) != Some(info.media.key()) {
            self.apply_media(info.media, info.playback.clone());
        }
        if let Some(playback) = info.playback {
            self.accept(playback);
        }
    }

    fn apply_media(&self, media: PartyMedia, playback: Option<PartyPlayback>) {
        let Some(party) = self.party() else { return };
        let key = media.key();
        let changed = key != party.media.key();
        self.update_party(|p| p.media = media.clone());
        if changed {
            self.playback.set(playback.filter(|p| p.media_key.as_ref().is_none_or(|k| *k == key)));
            if self.shared_stream.with(|s| s.as_ref().is_some_and(|s| s.media_key != key)) {
                self.shared_stream.set(None);
            }
            {
                let mut inner = self.inner.lock();
                inner.ignored_waiting.clear();
                inner.wait_started_at = None;
            }
            self.emit(PartyEvent::MediaChanged { media });
        } else if let Some(playback) = playback {
            self.accept(playback);
        }
    }

    fn accept(&self, candidate: PartyPlayback) {
        let Some(party) = self.party() else { return };
        if candidate.media_key.as_ref().is_some_and(|k| *k != party.media.key()) {
            return;
        }
        if party.host_only && candidate.member_id != party.host_member_id {
            return;
        }
        let current = self.playback.value();
        if !party_sync::is_newer(&candidate, current.as_ref()) {
            return;
        }
        if let Some(current) = current.as_ref().filter(|c| c.paused && !candidate.paused) {
            let mut inner = self.inner.lock();
            inner.resumed_at = Some(Instant::now());
            if current.waiting {
                let ids = party_sync::waiting_member_ids(&party, &HashSet::new());
                inner.ignored_waiting.extend(ids);
            }
        }
        self.playback.set(Some(candidate.clone()));
        if candidate.member_id.as_deref() == Some(party.member_id.as_str()) {
            return;
        }
        let Some(action) = party_sync::action_of(current.as_ref(), &candidate) else { return };
        let Some(name) = party.member(candidate.member_id.as_deref()).map(|m| m.display_name.clone()) else { return };
        let _ = self.notices.send(PartyNotice {
            name,
            action,
            position_ms: candidate.position_ms,
            rate: candidate.rate,
        });
    }

    fn publish(&self, paused: bool, position_ms: i64, rate: f32, waiting: bool, at: i64) {
        let Some(party) = self.party() else { return };
        if !party.can_control() {
            return;
        }
        let current = self.playback.value();
        let next = self.next_playback(&party, paused, position_ms, rate, waiting, party.media.key(), at);
        {
            let mut inner = self.inner.lock();
            if let Some(current) = current.filter(|c| c.paused && !paused) {
                inner.resumed_at = Some(Instant::now());
                if current.waiting && !waiting {
                    let ids = party_sync::waiting_member_ids(&party, &HashSet::new());
                    inner.ignored_waiting.extend(ids);
                }
            }
            if !waiting {
                inner.wait_started_at = None;
            }
        }
        self.playback.set(Some(next.clone()));
        self.channel_send("state", to_json(&next));
        self.schedule_persist();
    }

    #[allow(clippy::too_many_arguments)]
    fn next_playback(
        &self,
        party: &ActiveParty,
        paused: bool,
        position_ms: i64,
        rate: f32,
        waiting: bool,
        media_key: String,
        at: i64,
    ) -> PartyPlayback {
        PartyPlayback {
            seq: self.playback.with(|p| p.as_ref().map(|p| p.seq).unwrap_or(0)) + 1,
            member_id: Some(party.member_id.clone()),
            paused,
            position_ms: position_ms.max(0),
            rate: rate.clamp(0.25, 4.0),
            at,
            media_key: Some(media_key),
            waiting,
        }
    }

    fn schedule_persist(&self) {
        let app = self.core.app();
        let mut inner = self.inner.lock();
        if let Some(old) = inner.persist_job.take() {
            old.abort();
        }
        if inner.channel.is_none() {
            return;
        }
        inner.persist_job = Some(tokio::spawn(async move {
            tokio::time::sleep(PERSIST_DELAY).await;
            let repository = &app.social.party_repository;
            let Some(party) = repository.party() else { return };
            let Some(playback) = repository.playback.value() else { return };
            let result = party_api::update(
                &repository.core,
                &party.id,
                &repository.device_id(),
                None,
                Some(&playback),
            )
            .await;
            if let Some(snapshot) = run_remote(result) {
                repository.apply_snapshot(snapshot);
            }
        }));
    }

    async fn heartbeat_loop(&self) {
        loop {
            tokio::time::sleep(HEARTBEAT_INTERVAL).await;
            let Some(party) = self.party() else { return };
            let result = party_api::heartbeat(&self.core, &party.id, &self.device_id()).await;
            if let Some(snapshot) = run_remote(result) {
                self.apply_snapshot(snapshot);
            }
        }
    }

    async fn refine_clock(&self) {
        for _ in 0..CLOCK_SAMPLES {
            tokio::time::sleep(CLOCK_SAMPLE_GAP).await;
            let sent_at = Instant::now();
            if let Ok(server_ms) = party_api::clock(&self.core).await {
                self.clock.lock().add_sample(server_ms, sent_at);
            }
        }
    }

    async fn coordinator_loop(&self) {
        loop {
            tokio::time::sleep(COORDINATOR_TICK).await;
            if self.party().is_none() {
                return;
            }
            self.coordinate();
        }
    }

    /// One tick: the coordinator pauses the party for a member who is loading, and resumes it.
    fn coordinate(&self) {
        let Some(party) = self.party() else { return };
        if !party.connected {
            return;
        }
        if party_sync::coordinator_id(&party).as_deref() != Some(party.member_id.as_str()) {
            self.inner.lock().wait_started_at = None;
            return;
        }
        let Some(playback) = self.playback.value() else { return };
        if playback.media_key.as_ref().is_some_and(|k| *k != party.media.key()) {
            return;
        }
        let (waiting, resumed_at) = {
            let inner = self.inner.lock();
            (party_sync::waiting_member_ids(&party, &inner.ignored_waiting), inner.resumed_at)
        };
        if !playback.paused {
            let grace_over = resumed_at.is_none_or(|t| t.elapsed() > RESUME_GRACE);
            if !waiting.is_empty() && grace_over {
                let now = self.now_ms();
                let position = party_sync::expected_position_ms(&playback, now, 0);
                self.publish(true, position, playback.rate, true, now);
                self.inner.lock().wait_started_at = Some(Instant::now());
            }
        } else if playback.waiting {
            let started = *self.inner.lock().wait_started_at.get_or_insert_with(Instant::now);
            if waiting.is_empty() || started.elapsed() > WAIT_LIMIT {
                self.inner.lock().ignored_waiting.extend(waiting);
                self.publish(false, playback.position_ms, playback.rate, false, self.now_ms());
            }
        }
    }

    fn rejoin_or_finish(&self) {
        let Some(party) = self.party() else { return };
        if self.rejoining.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = self.core.app();
        tokio::spawn(async move {
            let repository = &app.social.party_repository;
            repository.rejoin(&app, &party).await;
            repository.rejoining.store(false, Ordering::SeqCst);
        });
    }

    async fn rejoin(&self, _app: &Arc<App>, party: &ActiveParty) {
        let _guard = self.mutex.lock().await;
        if self.party().is_none_or(|p| p.id != party.id) {
            return;
        }
        let identity = self.identity().await;
        // The party may well be running; the next heartbeat asks again.
        let Some(snapshot) = run_remote(party_api::join(&self.core, &party.code, &identity).await) else { return };
        let error = snapshot.error.clone();
        if matches!(error.as_deref(), Some("party_full" | "rate_limited")) {
            return;
        }
        let rejoined = if error.is_none() { to_active_party(snapshot) } else { None };
        let Some(rejoined) = rejoined else {
            self.stop_session();
            self.emit(if error.as_deref() == Some("removed") { PartyEvent::Removed } else { PartyEvent::Ended });
            return;
        };
        if rejoined.member_id == party.member_id {
            self.update_party(|p| {
                p.members = rejoined.members;
                p.host_member_id = rejoined.host_member_id;
            });
            return;
        }
        let playback = self.playback.value();
        self.stop_session();
        self.start_session(rejoined, playback);
    }

    async fn identity(&self) -> PartyIdentity {
        let app = self.core.app();
        let profile = app.account.profile_repository.state.value().active_profile;
        let avatar_url = match &profile {
            Some(profile) => app.account.avatar_repository.shareable_image_url(profile).await,
            None => None,
        };
        PartyIdentity {
            device_id: self.device_id(),
            display_name: profile
                .as_ref()
                .map(|p| p.name.trim())
                .filter(|n| !n.is_empty())
                .map(|n| n.chars().take(40).collect())
                .unwrap_or_else(|| DEFAULT_NAME.to_string()),
            avatar_url: avatar_url.filter(|u| u.starts_with("https://") && u.len() <= 512),
            avatar_color: profile.as_ref().map(|p| p.avatar_color_hex.clone()).filter(|c| {
                c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|c| c.is_ascii_hexdigit())
            }),
            profile_index: profile.as_ref().map(|p| p.profile_index),
        }
    }

    fn device_id(&self) -> String {
        self.core.app().account.sync_client_identity.current_client_id()
    }
}

fn run_remote<T>(result: anyhow::Result<T>) -> Option<T> {
    if result.is_err() {
        log::line("Party", "Watch party call failed");
    }
    result.ok()
}

fn to_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

fn decode<T: DeserializeOwned>(value: &Value) -> Option<T> {
    serde_json::from_value(value.clone()).ok()
}

/// Kotlin `JsonPrimitive.contentOrNull`.
fn content_of(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Kotlin `JsonPrimitive.booleanOrNull`.
fn boolean_of(value: Option<&Value>) -> Option<bool> {
    let text = content_of(value)?;
    if text.eq_ignore_ascii_case("true") {
        Some(true)
    } else if text.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

fn to_active_party(snapshot: PartySnapshot) -> Option<ActiveParty> {
    let info = snapshot.party?;
    let me = snapshot.member_id?;
    Some(ActiveParty {
        id: info.id,
        code: info.code,
        member_id: me,
        host_member_id: info.host_member_id,
        members: snapshot.members,
        presence: HashMap::new(),
        media: info.media,
        max_members: info.max_members,
        connected: false,
        host_only: info.host_only,
        // On by default: the host's own link keeps everyone on the same stream.
        sharing: true,
    })
}

pub fn normalize_party_code(input: &str) -> String {
    input.to_uppercase().chars().filter(|c| PARTY_CODE_ALPHABET.contains(*c)).collect()
}

pub fn is_valid_party_code(input: &str) -> bool {
    normalize_party_code(input).chars().count() == PARTY_CODE_LENGTH
}

pub fn format_party_code(code: &str) -> String {
    let code = normalize_party_code(code);
    if code.len() == PARTY_CODE_LENGTH {
        format!("{} {}", &code[..3], &code[3..])
    } else {
        code
    }
}
