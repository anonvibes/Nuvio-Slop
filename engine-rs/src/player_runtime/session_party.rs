//! Watch party inside the headless player runtime: PlayerScreenRuntimeParty.kt (sync loop, shared
//! stream, events), PlayerScreenRuntimePartyControls.kt (the panel state and events) and the party
//! branches of PlayerScreenRuntimeGestureActions.kt.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::json;
use tokio::sync::broadcast;

use crate::app::App;
use crate::social::party_sync::{party_sync, OwnSeek, PartyCorrection};
use crate::social::{
    format_party_code, is_shareable_stream_url, party_media_key, ActiveParty, PartyAction, PartyChatMessage,
    PartyChatStatus, PartyError, PartyEvent, PartyMedia, PartyMember, PartyMemberStatus, PartyNotice, PartyPlayback,
    PartyPresence, PartySource, PartyStream,
};
use crate::tracking::TrackingScrobbleAction;

use super::session::PlaybackSession;
use super::session_controls::{
    PlayerControlChatMessage, PlayerControlChatState, PlayerControlPartyMember, PlayerControlPartyState,
};

const PARTY_TICK: Duration = Duration::from_millis(250);
const NOTICE_DURATION: Duration = Duration::from_millis(3_000);
const BUFFERING_REPORT_DELAY: Duration = Duration::from_millis(1_000);
const OUTSIDE_TOGGLE_DELAY: Duration = Duration::from_millis(1_200);
const SEEK_SETTLE: Duration = Duration::from_millis(2_500);
const CORRECTION_INTERVAL: Duration = Duration::from_millis(500);
const MAX_SEEK_LEAD_MS: i64 = 3_000;
const BEHIND_DISPLAY_STEP_MS: i64 = 1_000;
const DESCRIPTION_LIMIT: usize = 600;
const CHAT_TIME_GAP_MS: i64 = 10 * 60 * 1000;

const REMOVE_MEMBER_EVENT: &str = "partyRemoveMember:";
const CHAT_SEND_EVENT: &str = "partyChatSend:";
const CHAT_RETRY_EVENT: &str = "partyChatRetry:";

/// The party fields of PlayerScreenRuntime.
#[derive(Default)]
pub struct PartyPlayerState {
    behind: bool,
    behind_ms: Option<i64>,
    rate_nudge: Option<f32>,
    previous_key: Option<String>,
    message: String,
    message_token: i64,
    panel_token: i64,
    chat_visible: bool,
    notice: Option<(PartyNotice, Instant)>,
}

/// Values the sync loop keeps for one party (the locals of `LaunchedEffect(partyId)`).
#[derive(Default)]
struct SyncLoop {
    party_id: Option<String>,
    buffering_since: Option<Instant>,
    mismatch_since: Option<Instant>,
    last_seek: Option<Instant>,
    last_correction: Option<Instant>,
    last_seq: Option<(i64, Option<String>)>,
    last_status: Option<(PartyMemberStatus, String, Option<i64>)>,
    published_initial: bool,
    seek_lead_ms: i64,
    measure_seek_lead: bool,
    was_behind: bool,
}

/// `formatPlaybackTime`
fn format_time(position_ms: i64) -> String {
    let total = (position_ms / 1000).max(0);
    let (hours, minutes, seconds) = (total / 3600, (total / 60) % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

fn initial(name: &str) -> String {
    name.trim().chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default()
}

fn display_title(media: &PartyMedia) -> String {
    match (media.season, media.episode) {
        (Some(season), Some(episode)) => {
            let label = format!("S{season} E{episode}");
            if media.title.trim().is_empty() {
                label
            } else {
                format!("{} · {label}", media.title)
            }
        }
        _ => media.title.clone(),
    }
}

fn error_message(error: &PartyError) -> &'static str {
    match error {
        PartyError::NotFound => "No watch party found with that code.",
        PartyError::Full => "This watch party is full.",
        PartyError::Removed => "You can't join this watch party.",
        PartyError::Ended => "This watch party has ended.",
        PartyError::RateLimited => "Too many attempts. Try again in a few minutes.",
        PartyError::SignInRequired => "Sign in to your Nuvio account to use watch parties.",
        PartyError::Unavailable => "Watch parties aren't available right now.",
        PartyError::Network => "Couldn't reach the watch party. Check your connection.",
    }
}

fn event_message(event: &PartyEvent) -> String {
    match event {
        PartyEvent::MemberJoined { name } => format!("{name} joined the watch party"),
        PartyEvent::MemberLeft { name } => format!("{name} left the watch party"),
        PartyEvent::Removed => "You were removed from the watch party".to_string(),
        PartyEvent::Ended => "The watch party has ended".to_string(),
        PartyEvent::MediaChanged { media } => format!("The party is now watching {}", media.title),
        PartyEvent::ControlChanged { host_only: true } => "Only the host can control playback now".to_string(),
        PartyEvent::ControlChanged { host_only: false } => "Everyone can control playback now".to_string(),
    }
}

fn notice_text(notice: &PartyNotice) -> String {
    let name = &notice.name;
    match notice.action {
        PartyAction::Paused => format!("{name} paused"),
        PartyAction::Resumed => format!("{name} resumed"),
        PartyAction::Seeked => format!("{name} skipped to {}", format_time(notice.position_ms)),
        PartyAction::Speed => format!(
            "{name} changed the speed to {}",
            super::session_controls::format_playback_speed_label(notice.rate)
        ),
    }
}

/// `presenceOf`: this device counts as present before the channel echoes it.
fn presence_of(party: &ActiveParty, member: &PartyMember) -> Option<PartyPresence> {
    party.presence.get(&member.id).cloned().or_else(|| {
        (member.id == party.member_id).then(|| PartyPresence {
            member_id: member.id.clone(),
            status: PartyMemberStatus::Ready,
            media_key: None,
            behind_ms: None,
        })
    })
}

fn presence_state(party: &ActiveParty, member: &PartyMember) -> &'static str {
    let Some(presence) = presence_of(party, member) else { return "offline" };
    if presence.media_key.as_deref() != Some(party.media.key().as_str()) {
        return "away";
    }
    match presence.status {
        PartyMemberStatus::Ready => "watching",
        PartyMemberStatus::Loading | PartyMemberStatus::Buffering => "busy",
        PartyMemberStatus::Browsing | PartyMemberStatus::Behind => "away",
    }
}

fn status_label(party: &ActiveParty, member: &PartyMember) -> &'static str {
    let Some(presence) = presence_of(party, member) else { return "Offline" };
    if presence.media_key.as_deref() != Some(party.media.key().as_str()) {
        return if presence.status == PartyMemberStatus::Browsing { "Choosing a source" } else { "Watching something else" };
    }
    match presence.status {
        PartyMemberStatus::Ready | PartyMemberStatus::Behind => "Watching",
        PartyMemberStatus::Buffering => "Buffering",
        PartyMemberStatus::Loading => "Loading",
        PartyMemberStatus::Browsing => "Choosing a source",
    }
}

fn member_behind_ms(party: &ActiveParty, member: &PartyMember) -> Option<i64> {
    presence_of(party, member)
        .filter(|p| p.status == PartyMemberStatus::Behind && p.media_key.as_deref() == Some(party.media.key().as_str()))
        .map(|p| p.behind_ms.unwrap_or(0))
}

/// `partyControlLabels`
fn control_labels() -> BTreeMap<String, String> {
    [
        ("title", "Watch party"),
        ("close", "Close"),
        ("cancel", "Cancel"),
        ("startTitle", "Watch together"),
        ("startDescription", "Invite your friends. Everyone plays from their own sources and stays in sync."),
        ("startAction", "Start watch party"),
        ("experimental", "Watch parties are experimental and may not work as expected."),
        ("codeLabel", "Party code"),
        ("copyInvite", "Copy invite"),
        ("reconnecting", "Reconnecting"),
        ("host", "Host"),
        ("openSeat", "Invite a friend"),
        ("remove", "Remove"),
        ("removeMessage", "They won't be able to join this party again."),
        ("hostOnlyTitle", "Only I can control playback"),
        ("hostOnlyDescription", "Others can still pause or rewind for themselves."),
        ("hostOnlyNote", "Only the host can control playback"),
        ("shareTitle", "Share my stream"),
        ("shareDescription", "Friends can play your link instead of picking their own. It can include your debrid key."),
        ("watchWithParty", "Watch with the party"),
        ("switchTitle", "Switch the party?"),
        ("switchConfirm", "Switch"),
        ("catchUp", "Catch up"),
        ("leave", "Leave party"),
        ("end", "End for everyone"),
        ("endTitle", "End the watch party?"),
        ("endMessage", "Everyone will be disconnected from the party."),
        ("tabParty", "Party"),
        ("tabChat", "Chat"),
        ("chatEmptyTitle", "No messages yet"),
        ("chatEmptyMessage", "Only people in this party can see the chat."),
        ("chatPlaceholder", "Message"),
        ("chatSend", "Send"),
        ("chatNotSent", "Not sent. Tap to retry"),
        ("chatNewMessages", "New messages"),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_string(), value.to_string()))
    .collect()
}

/// Puts `text` on the system clipboard through the system's own tool.
async fn copy_to_clipboard(text: String) -> bool {
    use tokio::io::AsyncWriteExt;
    let mut command = tokio::process::Command::new(if cfg!(windows) { "clip" } else { "pbcopy" });
    command.stdin(std::process::Stdio::piped());
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let Ok(mut child) = command.spawn() else { return false };
    if let Some(mut stdin) = child.stdin.take() {
        if stdin.write_all(text.as_bytes()).await.is_err() {
            return false;
        }
    }
    child.wait().await.is_ok_and(|status| status.success())
}

impl PlaybackSession {
    fn party(&self) -> Option<ActiveParty> {
        self.app()?.social.party_repository.state.with(|s| s.party.clone())
    }

    fn party_key(&self) -> String {
        let active = self.active();
        party_media_key(&self.args.parent_meta_type, &self.args.parent_meta_id, active.season, active.episode)
    }

    fn is_party_synced(&self) -> bool {
        let key = self.party_key();
        self.party().is_some_and(|party| party.media.key() == key)
    }

    pub(super) fn is_party_control_locked(&self) -> bool {
        let key = self.party_key();
        self.party().is_some_and(|party| !party.can_control() && party.media.key() == key)
    }

    /// While the sync loop nudges the speed, the screens keep showing the party's own speed.
    pub(super) fn party_reported_speed(&self, speed: f32) -> f32 {
        if self.party_player.lock().rate_nudge.is_none() {
            return speed;
        }
        self.app().and_then(|app| app.social.party_repository.playback.value()).map_or(speed, |p| p.rate)
    }

    /// Synced to a party that already has a position.
    pub(super) fn party_owns_position(&self) -> bool {
        self.is_party_synced() && self.app().is_some_and(|app| app.social.party_repository.playback.value().is_some())
    }

    fn show_party_message(&self, message: &str) {
        {
            let mut state = self.party_player.lock();
            state.message = message.to_string();
            state.message_token += 1;
        }
        self.publish_party_controls();
    }

    /// True, with a note on screen, when only the host may control playback.
    pub(super) fn party_blocks_control(&self) -> bool {
        if !self.is_party_control_locked() {
            return false;
        }
        self.show_party_message("Only the host can control playback");
        true
    }

    fn publish_party_playback(&self, paused: bool, position_ms: i64, rate: Option<f32>) {
        if !self.is_party_synced() {
            return;
        }
        let Some(app) = self.app() else { return };
        let repository = &app.social.party_repository;
        let rate = rate
            .or_else(|| repository.playback.value().map(|p| p.rate))
            .unwrap_or_else(|| self.snapshot().playback_speed);
        repository.publish_playback(paused, position_ms, rate);
    }

    /// The party as it stands now is told what this player does (sleep timer).
    pub(super) fn party_publish_current(&self) {
        if !self.is_party_control_locked() {
            self.publish_party_playback(!self.should_play_now(), self.snapshot().position_ms, None);
        }
    }

    pub(super) fn party_publish_rate(&self, speed: f32) {
        self.party_player.lock().rate_nudge = None;
        self.publish_party_playback(!self.should_play_now(), self.snapshot().position_ms, Some(speed));
    }

    /// `ownSeekTarget`: where a guest without control may seek to on their own.
    fn own_seek_target(&self, target_ms: i64) -> Option<i64> {
        let Some(app) = self.app() else { return Some(target_ms) };
        let repository = &app.social.party_repository;
        let Some(playback) = repository.playback.value() else { return Some(target_ms) };
        let party_position =
            party_sync::expected_position_ms(&playback, repository.now_ms(), self.snapshot().duration_ms);
        let behind = self.party_player.lock().behind;
        match party_sync::own_seek(target_ms, party_position, behind) {
            OwnSeek::Behind { position_ms } => {
                self.party_player.lock().behind = true;
                Some(position_ms)
            }
            OwnSeek::CatchUp => {
                self.party_player.lock().behind = false;
                None
            }
            OwnSeek::Blocked => {
                self.party_blocks_control();
                None
            }
        }
    }

    /// Kotlin's `if (isPartyControlLocked) ownSeekTarget(ms) else ms`: where a seek may go. None means the
    /// party refused it, and the caller records and does nothing. Ask once per seek: it changes state.
    pub(super) fn party_seek_target(&self, target_ms: i64) -> Option<i64> {
        if !self.is_party_control_locked() {
            return Some(target_ms);
        }
        let target = self.own_seek_target(target_ms);
        if target.is_none() {
            self.clear_scrubbing();
        }
        target
    }

    /// Seeks a party playback to an allowed target and tells the party. False outside a party (the caller
    /// seeks the player itself).
    pub(super) fn party_seek_to(&self, target_ms: i64) -> bool {
        if !self.is_party_synced() {
            return false;
        }
        if let Some(player) = self.player() {
            player.seek_to(target_ms);
        }
        self.publish_party_playback(!self.should_play_now(), target_ms, None);
        true
    }

    /// An automatic seek that records nothing. True when the party rules handled it (the caller must not seek).
    pub(super) fn party_seek(&self, target_ms: i64) -> bool {
        if !self.is_party_synced() {
            return false;
        }
        if let Some(target) = self.party_seek_target(target_ms) {
            self.party_seek_to(target);
        }
        true
    }

    /// `togglePlayback` while in a party for this title. True when handled.
    pub(super) fn party_toggle(&self, snapshot: &crate::player_runtime::PlayerPlaybackSnapshot) -> bool {
        if !self.is_party_synced() {
            return false;
        }
        let Some(player) = self.player() else { return true };
        if self.is_party_control_locked() {
            // `toggleOwnPlayback`
            let behind = self.party_player.lock().behind;
            if self.should_play_now() {
                self.party_player.lock().behind = true;
                self.set_should_play(false);
                player.pause();
            } else if behind {
                self.set_should_play(true);
                player.play();
            } else {
                self.party_blocks_control();
            }
            return true;
        }
        if snapshot.is_playing {
            self.set_should_play(false);
            player.pause();
        } else {
            if snapshot.is_ended {
                player.seek_to(0);
            }
            self.set_should_play(true);
            player.play();
        }
        let position = if snapshot.is_ended { 0 } else { snapshot.position_ms };
        self.publish_party_playback(!self.should_play_now(), position, None);
        true
    }

    /// `applyNativePlaybackState`. True when a guest's own rules handled it.
    pub(super) fn party_set_playing(&self, play: bool) -> bool {
        if !self.is_party_control_locked() {
            let snapshot = self.snapshot();
            let position = if play && snapshot.is_ended { 0 } else { snapshot.position_ms };
            self.publish_party_playback(!play, position, None);
            return false;
        }
        if play == self.should_play_now() {
            return true;
        }
        let Some(player) = self.player() else { return true };
        let behind = self.party_player.lock().behind;
        if !play {
            self.party_player.lock().behind = true;
            self.set_should_play(false);
            player.pause();
        } else if behind {
            self.set_should_play(true);
            player.play();
        } else {
            player.pause();
            self.party_blocks_control();
        }
        true
    }

    /// `currentPartyMedia`
    fn current_party_media(&self) -> PartyMedia {
        let active = self.active();
        let description: String = active.pause_description.chars().take(DESCRIPTION_LIMIT).collect();
        PartyMedia {
            r#type: self.content_type(),
            meta_id: self.args.parent_meta_id.clone(),
            meta_type: self.args.parent_meta_type.clone(),
            video_id: Some(active.video_id.clone()),
            season: active.season,
            episode: active.episode,
            title: self.args.title.clone(),
            episode_title: active.episode_title.clone(),
            description: Some(description).filter(|d| !d.is_empty()),
            poster: self.args.poster.clone(),
            background: self.args.background.clone(),
            logo: self.args.logo.clone(),
            source: Some(PartySource {
                info_hash: None,
                file_idx: None,
                filename: active.filename.clone(),
                video_size: None,
                binge_group: active.binge_group.clone(),
                addon_id: active.provider_addon_id.clone(),
                name: active.stream_title.clone(),
            }),
        }
    }

    /// `currentPartyStream`
    fn current_party_stream(&self) -> Option<PartyStream> {
        let active = self.active();
        let stream = active.stream.as_ref()?;
        if !is_shareable_stream_url(&active.url) {
            return None;
        }
        // A media server stream that signs in through its headers would hand the server token to every member.
        if stream.server_target.is_some() && !active.headers.is_empty() {
            return None;
        }
        Some(PartyStream {
            media_key: self.party_key(),
            url: active.url.clone(),
            headers: active.headers.iter().cloned().collect(),
            response_headers: active.response_headers.iter().cloned().collect(),
            name: stream.name.clone(),
            description: stream.description.clone(),
            addon_name: stream.addon_name.clone(),
            addon_id: stream.addon_id.clone(),
            addon_logo: stream.addon_logo.clone(),
            filename: active.filename.clone().or_else(|| stream.behavior_hints.filename.clone()),
            video_size: stream.behavior_hints.video_size,
            binge_group: stream.behavior_hints.binge_group.clone(),
            stream_type: active.stream_type.clone(),
            badges: stream.badges.clone(),
            clear_keys: stream.behavior_hints.clear_keys.clone(),
        })
    }

    /// The host who shares hands out what plays now (the repository drops repeats).
    pub(super) fn party_share_source(&self) {
        let Some(app) = self.app() else { return };
        if self.party().is_some_and(|party| party.is_host() && party.sharing) {
            app.social.party_repository.share_stream(self.current_party_stream());
        }
    }

    /// `LaunchedEffect(partyKey)`: the host moving to another episode takes the party along.
    pub(super) fn party_publish_episode(&self) {
        let key = self.party_key();
        let previous = {
            let mut state = self.party_player.lock();
            if state.previous_key.as_deref() == Some(key.as_str()) {
                return;
            }
            state.behind = false;
            state.previous_key.replace(key.clone())
        };
        let Some(party) = self.party() else { return };
        if let Some(previous) = previous {
            if previous != key && party.media.key() == previous {
                if let Some(app) = self.app() {
                    app.social.party_repository.publish_media(self.current_party_media(), 0);
                }
            }
        }
    }

    /// Returns true when `kind` was a party event.
    pub(super) fn handle_party_control(self: &Arc<Self>, kind: &str, value: f64) -> bool {
        if !kind.starts_with("party") {
            return false;
        }
        let Some(app) = self.app() else { return true };
        let repository = &app.social.party_repository;
        if let Some(encoded) = kind.strip_prefix(CHAT_SEND_EVENT) {
            let text = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(encoded.trim_end_matches('='))
                .ok()
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
            if let Some(text) = text {
                app.social.party_chat.send(&text);
            }
        } else if let Some(key) = kind.strip_prefix(CHAT_RETRY_EVENT) {
            app.social.party_chat.retry(key);
        } else if let Some(member_id) = kind.strip_prefix(REMOVE_MEMBER_EVENT) {
            let removable = self.party().is_some_and(|party| {
                party.is_host() && member_id != party.member_id && party.members.iter().any(|m| m.id == member_id)
            });
            if removable {
                repository.remove_member(member_id);
            }
        } else {
            match kind {
                "partyStart" => self.start_party(),
                "partyCopyInvite" => self.copy_party_invite(),
                "partyHostOnly" => repository.set_host_only(value >= 0.5),
                "partySharing" => repository.set_sharing(value >= 0.5),
                "partyWatch" => self.watch_with_party(),
                "partySwitch" => repository.publish_media(self.current_party_media(), self.snapshot().position_ms),
                "partyCatchUp" => self.party_player.lock().behind = false,
                "partyLeave" => repository.leave(),
                "partyEnd" => repository.end(),
                "partyChatVisible" => {
                    let visible = value >= 0.5;
                    self.party_player.lock().chat_visible = visible;
                    app.social.party_chat.set_open(visible && self.party().is_some());
                }
                _ => return false,
            }
        }
        self.publish_party_controls();
        self.push_controls_now();
        true
    }

    fn start_party(self: &Arc<Self>) {
        let Some(app) = self.app() else { return };
        let media = self.current_party_media();
        let weak = Arc::downgrade(self);
        self.spawn_session_task(async move {
            let Some(error) = app.social.party_repository.create(media).await else { return };
            let Some(me) = weak.upgrade() else { return };
            me.show_party_message(error_message(&error));
            me.push_controls_now();
        });
    }

    fn copy_party_invite(self: &Arc<Self>) {
        let Some(party) = self.party() else { return };
        let invite = format!("Join my Nuvio watch party with code {}", format_party_code(&party.code));
        let weak = Arc::downgrade(self);
        self.spawn_session_task(async move {
            if !copy_to_clipboard(invite).await {
                return;
            }
            let Some(me) = weak.upgrade() else { return };
            me.show_party_message("Invite copied");
            me.push_controls_now();
        });
    }

    /// `watchWithParty`: the player closes and the screens open the party's title.
    fn watch_with_party(self: &Arc<Self>) {
        let Some(party) = self.party() else { return };
        let Some(app) = self.app() else { return };
        self.flush_watch_progress(&app, TrackingScrobbleAction::Stop);
        let media = party.media;
        self.open_party_media(json!({
            "metaType": media.meta_type,
            "metaId": media.meta_id,
            "videoId": media.video_id.clone().unwrap_or_else(|| media.meta_id.clone()),
        }));
    }

    /// `handlePartyMediaChange`
    fn on_party_media_changed(self: &Arc<Self>, media: &PartyMedia) {
        if media.key() == self.party_key() {
            return;
        }
        if media.meta_id == self.args.parent_meta_id && self.is_series() {
            if let (Some(season), Some(episode)) = (media.season, media.episode) {
                if self.next_episode_matches(season, episode) {
                    self.play_next_episode(false);
                    return;
                }
                let video = self
                    .episodes
                    .lock()
                    .videos
                    .iter()
                    .find(|v| v.season == Some(season) && v.episode == Some(episode))
                    .cloned();
                if let Some(video) = video {
                    self.load_episode_streams(&video, false);
                    return;
                }
            }
        }
        let mut state = self.party_player.lock();
        state.chat_visible = false;
        state.panel_token += 1;
    }

    /// Watches the party for the whole playback.
    pub(super) fn start_party_watch(self: &Arc<Self>) {
        let Some(app) = self.app() else { return };
        let events = app.social.party_repository.events.subscribe();
        let notices = app.social.party_repository.notices.subscribe();
        let weak = Arc::downgrade(self);
        self.spawn_session_task(watch_party(weak, events, notices));
    }

    /// The `onDispose` of BindPartyEffects.
    pub(super) fn party_leave_playback(&self) {
        let Some(app) = self.app() else { return };
        let Some(party) = self.party() else { return };
        let repository = &app.social.party_repository;
        app.social.party_chat.set_open(false);
        let others_watching = party.presence.values().any(|p| {
            p.member_id != party.member_id
                && p.media_key.as_deref() == Some(party.media.key().as_str())
                && p.status != PartyMemberStatus::Browsing
        });
        if let Some(playback) = repository.playback.value() {
            if party.media.key() == self.party_key() && !playback.paused && !others_watching {
                repository.publish_playback(true, self.snapshot().position_ms, playback.rate);
            }
        }
        repository.set_local_status(PartyMemberStatus::Browsing, None, None);
    }

    fn clear_party_nudge(&self, playback: Option<&PartyPlayback>) {
        if self.party_player.lock().rate_nudge.take().is_none() {
            return;
        }
        if let Some(player) = self.player() {
            player.set_playback_speed(playback.map(|p| p.rate).unwrap_or(1.0));
        }
    }

    /// One tick of the sync loop.
    fn sync_party(self: &Arc<Self>, app: &Arc<App>, sync: &mut SyncLoop) {
        let repository = &app.social.party_repository;
        let party = repository.state.with(|s| s.party.clone());
        let party_id = party.as_ref().map(|p| p.id.clone());
        if sync.party_id != party_id {
            *sync = SyncLoop { party_id, ..SyncLoop::default() };
            self.clear_party_nudge(repository.playback.value().as_ref());
        }
        let Some(party) = party else { return };
        let snapshot = self.snapshot();
        let key = self.party_key();
        let load_completed = self.initial_load_completed();
        let error = self.error_message().is_some();
        let playback = repository.playback.value();
        let behind = self.party_player.lock().behind;
        let behind_gap = playback.as_ref().filter(|_| behind && party.media.key() == key).map(|p| {
            party_sync::expected_position_ms(p, repository.now_ms(), snapshot.duration_ms) - snapshot.position_ms
        });
        let status = if error {
            PartyMemberStatus::Browsing
        } else if behind_gap.is_some() {
            PartyMemberStatus::Behind
        } else if !load_completed {
            PartyMemberStatus::Loading
        } else if snapshot.is_loading && !snapshot.is_ended {
            if sync.buffering_since.get_or_insert_with(Instant::now).elapsed() > BUFFERING_REPORT_DELAY {
                PartyMemberStatus::Buffering
            } else {
                PartyMemberStatus::Ready
            }
        } else {
            sync.buffering_since = None;
            PartyMemberStatus::Ready
        };
        let reported = (
            status,
            key.clone(),
            behind_gap.filter(|_| status == PartyMemberStatus::Behind).map(party_sync::reported_gap_ms),
        );
        if sync.last_status.as_ref() != Some(&reported) {
            repository.set_local_status(status, Some(key.as_str()), reported.2);
            sync.last_status = Some(reported);
        }

        let Some(player) = self.player() else { return };
        if party.media.key() != key || error {
            self.clear_party_nudge(playback.as_ref());
            return;
        }
        let Some(playback) = playback else {
            if load_completed && !sync.published_initial && party.is_host() {
                sync.published_initial = true;
                repository.publish_playback(!self.should_play_now(), snapshot.position_ms, snapshot.playback_speed);
            }
            return;
        };
        sync.published_initial = true;
        if !load_completed {
            return;
        }
        if party.can_control() {
            self.party_player.lock().behind = false;
        }
        if self.party_player.lock().behind {
            self.clear_party_nudge(Some(&playback));
            sync.mismatch_since = None;
            let gap = party_sync::expected_position_ms(&playback, repository.now_ms(), snapshot.duration_ms)
                - snapshot.position_ms;
            if party_sync::should_rejoin(gap, self.should_play_now() && !snapshot.is_loading) {
                self.party_player.lock().behind = false;
            } else {
                let mut state = self.party_player.lock();
                if state.behind_ms.map_or(true, |shown| (gap - shown).abs() >= BEHIND_DISPLAY_STEP_MS) {
                    state.behind_ms = Some(gap.max(0));
                }
                sync.was_behind = true;
                return;
            }
        }
        if sync.was_behind {
            sync.was_behind = false;
            sync.last_seq = None;
            self.party_player.lock().behind_ms = None;
            if !party.can_control() {
                self.show_party_message("Back in sync with the party");
            }
        }
        let expected = party_sync::expected_position_ms(&playback, repository.now_ms(), snapshot.duration_ms);
        let identity = (playback.seq, playback.member_id.clone());
        if sync.last_seq.as_ref() != Some(&identity) {
            let forced = sync.last_seq.is_none();
            sync.last_seq = Some(identity);
            // `applyPartyPaused`
            if forced || self.should_play_now() == playback.paused {
                self.set_should_play(!playback.paused);
                if playback.paused {
                    player.pause();
                } else {
                    player.play();
                }
            }
            let own = playback.member_id.as_deref() == Some(party.member_id.as_str()) && !forced;
            if (!own || playback.paused) && (snapshot.position_ms - expected).abs() > party_sync::PAUSED_TOLERANCE_MS {
                player.seek_to(if playback.paused { expected } else { expected + sync.seek_lead_ms });
                sync.measure_seek_lead = !playback.paused;
            }
            sync.last_seek = Some(Instant::now());
            if self.party_player.lock().rate_nudge.is_none() && (snapshot.playback_speed - playback.rate).abs() > 0.01 {
                player.set_playback_speed(playback.rate);
            }
            sync.mismatch_since = None;
            return;
        }

        // A start held for its track choice is paused on purpose, not by someone at the player.
        if snapshot.is_loading || self.is_scrubbing_timeline() || snapshot.is_ended || self.startup_hold().is_some() {
            sync.mismatch_since = None;
            return;
        }

        if snapshot.is_playing != self.should_play_now() {
            if sync.mismatch_since.get_or_insert_with(Instant::now).elapsed() > OUTSIDE_TOGGLE_DELAY {
                sync.mismatch_since = None;
                if party.can_control() {
                    self.set_should_play(snapshot.is_playing);
                    repository.publish_playback(!snapshot.is_playing, snapshot.position_ms, playback.rate);
                } else if snapshot.is_playing {
                    self.set_should_play(!playback.paused);
                    if playback.paused {
                        player.pause();
                    } else {
                        player.play();
                    }
                } else {
                    self.party_player.lock().behind = true;
                    self.set_should_play(false);
                }
            }
            return;
        }
        sync.mismatch_since = None;

        let settled = sync.last_seek.map_or(true, |at| at.elapsed() > SEEK_SETTLE);
        let due = sync.last_correction.map_or(true, |at| at.elapsed() >= CORRECTION_INTERVAL);
        if !settled || !due {
            return;
        }
        sync.last_correction = Some(Instant::now());
        let drift = snapshot.position_ms - expected;
        if sync.measure_seek_lead && !playback.paused {
            sync.measure_seek_lead = false;
            if drift.abs() < MAX_SEEK_LEAD_MS {
                sync.seek_lead_ms = (sync.seek_lead_ms - drift).clamp(0, MAX_SEEK_LEAD_MS);
            }
        }
        let nudging = self.party_player.lock().rate_nudge;
        match party_sync::correction(snapshot.position_ms, expected, &playback, nudging.is_some()) {
            PartyCorrection::Seek { position_ms } => {
                self.clear_party_nudge(Some(&playback));
                let target = if playback.paused { position_ms } else { position_ms + sync.seek_lead_ms };
                player.seek_to(if snapshot.duration_ms > 0 { target.min(snapshot.duration_ms) } else { target });
                sync.last_seek = Some(Instant::now());
                sync.measure_seek_lead = !playback.paused;
            }
            PartyCorrection::Nudge { rate } => {
                if nudging != Some(rate) {
                    self.party_player.lock().rate_nudge = Some(rate);
                    player.set_playback_speed(rate);
                }
            }
            PartyCorrection::InSync => self.clear_party_nudge(Some(&playback)),
        }
    }

    /// `rememberPartyControlsState`
    fn publish_party_controls(&self) {
        let Some(app) = self.app() else { return };
        let repository = &app.social.party_repository;
        let ui = repository.state.value();
        let available = repository.available.value();
        let can_start = repository.can_use();
        let (behind, behind_ms, message, message_token, panel_token, chat_visible, notice) = {
            let state = self.party_player.lock();
            (
                state.behind,
                state.behind_ms,
                state.message.clone(),
                state.message_token,
                state.panel_token,
                state.chat_visible,
                state.notice.as_ref().map(|(notice, _)| notice.clone()),
            )
        };
        let backend_url = app.core.server_configuration.active.value().backend_url;
        let profile = app.account.profile_repository.state.value().active_profile;
        let avatars = app.account.avatar_repository.avatars.value();
        let name = profile.as_ref().map(|p| p.name.clone()).unwrap_or_default();
        let unread = app.social.party_chat.unread.value();
        let start_note = if !available {
            "Watch parties aren't available right now."
        } else if !can_start {
            "Sign in to your Nuvio account to use watch parties."
        } else {
            ""
        };
        let mut controls = PlayerControlPartyState {
            available,
            panel_token,
            busy: ui.busy,
            can_start,
            start_note: start_note.to_string(),
            profile: PlayerControlPartyMember {
                initial: initial(&name),
                name,
                image_url: profile
                    .as_ref()
                    .and_then(|p| crate::account::profile_avatar_image_url(p, &avatars, &backend_url))
                    .unwrap_or_default(),
                color: profile.as_ref().map(|p| p.avatar_color_hex.clone()).unwrap_or_default(),
                ..Default::default()
            },
            message,
            message_token,
            labels: control_labels(),
            chat: PlayerControlChatState { unread, ..Default::default() },
            ..Default::default()
        };
        let Some(party) = ui.party else {
            self.set_party_controls(controls);
            return;
        };

        let player_media = self.current_party_media();
        let elsewhere = player_media.key() != party.media.key();
        let self_behind_ms = behind.then(|| behind_ms.unwrap_or(0));
        let storage = format!("{backend_url}/storage/v1/object/");
        let image = |url: Option<&String>| url.filter(|u| u.starts_with(&storage)).cloned().unwrap_or_default();
        controls.members = party
            .members
            .iter()
            .map(|member| {
                let is_self = member.id == party.member_id;
                let member_behind = if is_self { self_behind_ms } else { member_behind_ms(&party, member) };
                PlayerControlPartyMember {
                    id: member.id.clone(),
                    name: if is_self { format!("{} (You)", member.display_name) } else { member.display_name.clone() },
                    initial: initial(&member.display_name),
                    image_url: image(member.avatar_url.as_ref()),
                    color: member.avatar_color.clone().unwrap_or_default(),
                    is_host: party.host_member_id.as_ref() == Some(&member.id),
                    status: match member_behind {
                        Some(ms) => format!("{} behind", format_time(ms)),
                        None => status_label(&party, member).to_string(),
                    },
                    presence: presence_state(&party, member).to_string(),
                    can_remove: party.is_host() && !is_self,
                    remove_title: format!("Remove {}?", member.display_name),
                }
            })
            .collect();
        if chat_visible {
            let messages = app.social.party_chat.messages.value();
            controls.chat =
                PlayerControlChatState { unread, ready: true, messages: chat_rows(&messages, &party, &image) };
        }
        let can_switch = elsewhere && party.is_host();
        let playback = repository.playback.value();
        let waiting_names: Vec<String> = match &playback {
            Some(p) if p.paused && p.waiting => party_sync::waiting_member_ids(&party, &HashSet::new())
                .into_iter()
                .filter(|id| *id != party.member_id)
                .filter_map(|id| party.member(Some(id.as_str())).map(|m| m.display_name.clone()))
                .collect(),
            _ => Vec::new(),
        };
        let paused_behind = behind && !self.should_play_now();
        controls.pill_pinned = !waiting_names.is_empty() || !party.connected || notice.is_some() || paused_behind;
        controls.pill_message = if !party.connected {
            "Reconnecting".to_string()
        } else if !waiting_names.is_empty() {
            format!("Waiting for {}", waiting_names.join(", "))
        } else if playback.as_ref().is_some_and(|p| p.waiting) {
            "Waiting for everyone".to_string()
        } else if let Some(notice) = &notice {
            notice_text(notice)
        } else if paused_behind {
            "Paused for you".to_string()
        } else if behind {
            behind_ms.map(|ms| format!("{} behind", format_time(ms))).unwrap_or_default()
        } else {
            String::new()
        };
        controls.active = true;
        controls.synced = !elsewhere;
        controls.code = party.code.clone();
        controls.connected = party.connected;
        controls.is_host = party.is_host();
        controls.host_only = party.host_only;
        controls.sharing = party.sharing;
        controls.share_note = if party.sharing && self.current_party_stream().is_none() {
            "This stream can't be shared.".to_string()
        } else {
            String::new()
        };
        controls.can_end = party.is_host() && party.members.len() > 1;
        controls.seats_label = format!("{} of {} seats", party.members.len(), party.max_members);
        controls.max_members = party.max_members;
        controls.behind_title = self_behind_ms
            .map(|ms| format!("You're {} behind the party", format_time(ms)))
            .unwrap_or_default();
        controls.now_watching = if elsewhere {
            format!("The party is watching {}", display_title(&party.media))
        } else {
            String::new()
        };
        if can_switch {
            let title = display_title(&player_media);
            controls.switch_label = format!("Switch the party to {title}");
            controls.switch_message = format!("Everyone will start watching {title} with you.");
        }
        self.set_party_controls(controls);
    }
}

/// `partyChatRows` as the controls page takes them.
fn chat_rows(
    messages: &[PartyChatMessage],
    party: &ActiveParty,
    image: &dyn Fn(Option<&String>) -> String,
) -> Vec<PlayerControlChatMessage> {
    let author = |m: &PartyChatMessage| if m.mine { String::new() } else { m.member_id.clone() };
    messages
        .iter()
        .enumerate()
        .map(|(index, message)| {
            let previous = index.checked_sub(1).and_then(|i| messages.get(i));
            let next = messages.get(index + 1);
            let show_time = previous.map_or(true, |p| message.sent_at - p.sent_at > CHAT_TIME_GAP_MS);
            let next_shows_time = next.is_some_and(|n| n.sent_at - message.sent_at > CHAT_TIME_GAP_MS);
            let member = party.member(Some(message.member_id.as_str()));
            let name = member.map(|m| m.display_name.clone()).unwrap_or_else(|| message.name.clone());
            let avatar = member.map(|m| m.avatar_url.as_ref()).unwrap_or(message.avatar_url.as_ref());
            let color = member.map(|m| m.avatar_color.clone()).unwrap_or_else(|| message.avatar_color.clone());
            PlayerControlChatMessage {
                key: message.key.clone(),
                member_id: message.member_id.clone(),
                initial: initial(&name),
                name,
                image_url: image(avatar),
                color: color.unwrap_or_default(),
                body: message.body.clone(),
                time: if show_time { crate::core::format::format_local_time(message.sent_at) } else { String::new() },
                mine: message.mine,
                sent: message.status == PartyChatStatus::Sent,
                failed: message.status == PartyChatStatus::Failed,
                starts_group: show_time || previous.map(&author) != Some(author(message)),
                ends_group: next.map_or(true, |n| next_shows_time || author(n) != author(message)),
                show_time,
            }
        })
        .collect()
}

async fn watch_party(
    session: Weak<PlaybackSession>,
    mut events: broadcast::Receiver<PartyEvent>,
    mut notices: broadcast::Receiver<PartyNotice>,
) {
    let mut sync = SyncLoop::default();
    let mut had_party = false;
    loop {
        tokio::time::sleep(PARTY_TICK).await;
        let Some(me) = session.upgrade() else { return };
        let Some(app) = me.app() else { return };
        loop {
            match events.try_recv() {
                Ok(event) => {
                    me.show_party_message(&event_message(&event));
                    if let PartyEvent::MediaChanged { media } = &event {
                        me.on_party_media_changed(media);
                    }
                }
                Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
        loop {
            match notices.try_recv() {
                Ok(notice) => me.party_player.lock().notice = Some((notice, Instant::now())),
                Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
        {
            let mut state = me.party_player.lock();
            if state.notice.as_ref().is_some_and(|(_, at)| at.elapsed() >= NOTICE_DURATION) {
                state.notice = None;
            }
        }
        me.party_publish_episode();
        me.party_share_source();
        me.sync_party(&app, &mut sync);
        let has_party = sync.party_id.is_some();
        // Without a party only the start panel can change, and that rarely.
        me.publish_party_controls();
        if has_party || had_party {
            me.push_controls_now();
        }
        had_party = has_party;
    }
}
