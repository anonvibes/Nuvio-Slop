//! Port of ServerPlayback.kt.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::sync::Notify;

use crate::core::time::now_millis;
use crate::core::{log, Core};
use crate::streams::{StreamItem, StreamProxyHeaders};

use super::server_models::*;
use super::server_provider::ServerProvider;

const PROGRESS_INTERVAL_MS: i64 = 10_000;
const PROGRESS_EVENT_BUFFER: usize = 8;
const SEEK_THRESHOLD_MS: i64 = 5_000;
const REPORT_TIMEOUT_MS: u64 = 10_000;
const RESUME_TIMEOUT_MS: u64 = 2_000;

/// Control events (start, pause, resume, stop) are never lost; progress reports keep only the newest few.
#[derive(Default)]
struct Queue {
    control: std::collections::VecDeque<(u64, ServerPlaybackEvent)>,
    progress: std::collections::VecDeque<(u64, ServerPlaybackEvent)>,
    closed: bool,
}

#[derive(Default)]
struct Progress {
    started: bool,
    last_position_ms: i64,
    paused: bool,
    last_report_position_ms: i64,
    last_report_at_ms: i64,
    sequence: u64,
}

struct ActivePlayback {
    session: ServerSession,
    playback: ServerPlaybackSession,
    provider: Arc<dyn ServerProvider>,
    label: String,
    progress: Mutex<Progress>,
    queue: Arc<Mutex<Queue>>,
    wake: Arc<Notify>,
}

impl ActivePlayback {
    fn start(
        core: &Arc<Core>,
        provider: Arc<dyn ServerProvider>,
        session: ServerSession,
        playback: ServerPlaybackSession,
    ) -> Arc<Self> {
        let label = format!("{} item {}", provider.id(), playback.target.item.item_id);
        log::line(
            "ServerPlayback",
            &format!("Prepared {label} as {} {:?}", playback.play_method.wire_name(), playback.transcode_reasons),
        );
        let queue: Arc<Mutex<Queue>> = Default::default();
        let wake = Arc::new(Notify::new());
        spawn_reporter(core.clone(), session.clone(), playback.clone(), label.clone(), queue.clone(), wake.clone());
        Arc::new(Self { session, playback, provider, label, progress: Default::default(), queue, wake })
    }

    fn started(&self) -> bool {
        self.progress.lock().started
    }

    fn on_snapshot(&self, position_ms: i64, is_playing: bool, is_loading: bool) {
        let mut progress = self.progress.lock();
        progress.last_position_ms = position_ms;
        if !progress.started {
            if is_playing && !is_loading {
                progress.started = true;
                self.send(&mut progress, ServerPlaybackEventType::Start, position_ms, false);
            }
            return;
        }
        if is_loading {
            return;
        }
        let elapsed = now_millis() - progress.last_report_at_ms;
        let expected = progress.last_report_position_ms + if progress.paused { 0 } else { elapsed };
        if progress.paused == is_playing {
            progress.paused = !is_playing;
            let paused = progress.paused;
            let kind = if paused { ServerPlaybackEventType::Pause } else { ServerPlaybackEventType::Resume };
            self.send(&mut progress, kind, position_ms, paused);
        } else if (position_ms - expected).abs() > SEEK_THRESHOLD_MS
            || (is_playing && elapsed >= PROGRESS_INTERVAL_MS)
        {
            let paused = progress.paused;
            self.send(&mut progress, ServerPlaybackEventType::Progress, position_ms, paused);
        }
    }

    fn stop(&self) {
        let mut progress = self.progress.lock();
        let position = progress.last_position_ms;
        self.send(&mut progress, ServerPlaybackEventType::Stop, position, true);
        {
            let mut queue = self.queue.lock();
            queue.progress.clear();
            queue.closed = true;
        }
        self.wake.notify_one();
    }

    fn send(&self, progress: &mut Progress, kind: ServerPlaybackEventType, position_ms: i64, is_paused: bool) {
        progress.last_report_at_ms = now_millis();
        progress.last_report_position_ms = position_ms;
        let sequence = progress.sequence;
        progress.sequence += 1;
        let event = (sequence, ServerPlaybackEvent { kind, position_ms, is_paused });
        {
            let mut queue = self.queue.lock();
            if queue.closed {
                return;
            }
            if kind == ServerPlaybackEventType::Progress {
                if queue.progress.len() == PROGRESS_EVENT_BUFFER {
                    queue.progress.pop_front();
                }
                queue.progress.push_back(event);
            } else {
                queue.control.push_back(event);
            }
        }
        self.wake.notify_one();
    }
}

fn spawn_reporter(
    core: Arc<Core>,
    session: ServerSession,
    playback: ServerPlaybackSession,
    label: String,
    queue: Arc<Mutex<Queue>>,
    wake: Arc<Notify>,
) {
    tokio::spawn(async move {
        let mut last_control: i64 = -1;
        loop {
            let next = {
                let mut queue = queue.lock();
                match queue.control.pop_front().or_else(|| queue.progress.pop_front()) {
                    Some(next) => Some(next),
                    None if queue.closed => return,
                    None => None,
                }
            };
            let Some((sequence, event)) = next else {
                wake.notified().await;
                continue;
            };
            if event.kind == ServerPlaybackEventType::Progress {
                if (sequence as i64) < last_control {
                    // Queued before the last control event: it would report a stale state.
                    continue;
                }
            } else {
                last_control = sequence as i64;
            }
            let app = core.app();
            let report_playback = playback.clone();
            let report_event = event.clone();
            let call = app.servers.server_repository.call_started(&session, move |server, current| {
                let playback = report_playback.clone();
                let event = report_event.clone();
                async move { server.report(&current, &playback, &event).await }
            });
            match tokio::time::timeout(Duration::from_millis(REPORT_TIMEOUT_MS), call).await {
                Err(_) => log::line("ServerPlayback", &format!("Playback report {:?} for {label} timed out", event.kind)),
                Ok(Err(error)) => log::line(
                    "ServerPlayback",
                    &format!("Playback report {:?} for {label} failed: {}", event.kind, error.failure.name()),
                ),
                Ok(Ok(())) => {
                    if event.kind != ServerPlaybackEventType::Progress {
                        log::line(
                            "ServerPlayback",
                            &format!("Playback report {:?} for {label} sent at {}ms", event.kind, event.position_ms),
                        );
                    }
                }
            }
        }
    });
}

fn selected_index(tracks: &[ServerTrack]) -> Option<i32> {
    tracks.iter().find(|t| t.selected).map(|t| t.index)
}

/// Desktop plays everything directly (Kotlin `isDesktop`).
fn capabilities() -> ServerPlayerCapabilities {
    ServerPlayerCapabilities { direct_play_all: true, allow_direct_play: true }
}

pub struct ServerPlayback {
    core: Arc<Core>,
    active: Mutex<HashMap<String, Arc<ActivePlayback>>>,
}

impl ServerPlayback {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, active: Default::default() }
    }

    fn current(&self, url: &str) -> Option<Arc<ActivePlayback>> {
        self.active.lock().get(url).cloned()
    }

    pub async fn prepare(&self, stream: StreamItem) -> anyhow::Result<StreamItem> {
        let Some(target) = stream.server_target.clone() else { return Ok(stream) };
        let app = self.core.app();
        let connection_id = target.item.connection_id.clone();
        let (provider, playback, session) = app
            .servers
            .server_repository
            .call(&connection_id, move |provider, session| {
                let request = ServerPlaybackRequest {
                    target: target.clone(),
                    capabilities: capabilities(),
                    audio_stream_index: None,
                    subtitle_stream_index: None,
                };
                async move {
                    let playback = provider.prepare_playback(&session, &request).await?;
                    Ok((provider, playback, session))
                }
            })
            .await?;
        let url = playback.url.clone();
        let mut subtitles = playback.subtitles.clone();
        let headers = playback.headers.clone();
        let entry = ActivePlayback::start(&self.core, provider, session, playback);
        let orphans: Vec<Arc<ActivePlayback>> = {
            let mut active = self.active.lock();
            let unstarted: Vec<String> =
                active.iter().filter(|(key, p)| !p.started() && **key != url).map(|(key, _)| key.clone()).collect();
            active.insert(url.clone(), entry);
            unstarted.iter().filter_map(|key| active.remove(key)).collect()
        };
        for orphan in orphans {
            orphan.stop();
        }
        subtitles.extend(stream.external_subtitles.clone());
        let mut hints = stream.behavior_hints.clone();
        hints.proxy_headers =
            (!headers.is_empty()).then(|| StreamProxyHeaders { request: Some(headers), response: None });
        Ok(StreamItem { url: Some(url), external_subtitles: subtitles, behavior_hints: hints, ..stream })
    }

    pub async fn fallback(&self, url: &str) -> Option<ServerPlaybackSession> {
        let failed = self.current(url)?;
        if failed.playback.play_method != ServerPlayMethod::DirectPlay {
            return None;
        }
        self.restart(url, &failed, None, None).await
    }

    pub async fn switch_audio(&self, url: &str, audio_stream_index: i32) -> Option<ServerPlaybackSession> {
        let current = self.current(url)?;
        if current.playback.play_method == ServerPlayMethod::DirectPlay {
            return None;
        }
        let subtitle = selected_index(&current.playback.burn_in_subtitles);
        self.restart(url, &current, Some(audio_stream_index), subtitle).await
    }

    pub async fn switch_subtitle(&self, url: &str, subtitle_stream_index: Option<i32>) -> Option<ServerPlaybackSession> {
        let current = self.current(url)?;
        if current.playback.play_method == ServerPlayMethod::DirectPlay {
            return None;
        }
        let audio = selected_index(&current.playback.audio_tracks);
        self.restart(url, &current, audio, subtitle_stream_index).await
    }

    pub fn audio_tracks(&self, url: Option<&str>) -> Vec<ServerTrack> {
        match self.session(url) {
            Some(p) if p.play_method != ServerPlayMethod::DirectPlay && p.audio_tracks.len() >= 2 => p.audio_tracks,
            _ => Vec::new(),
        }
    }

    pub fn burn_in_subtitles(&self, url: Option<&str>) -> Vec<ServerTrack> {
        match self.session(url) {
            Some(p) if p.play_method != ServerPlayMethod::DirectPlay => p.burn_in_subtitles,
            _ => Vec::new(),
        }
    }

    pub fn session(&self, url: Option<&str>) -> Option<ServerPlaybackSession> {
        self.current(url?).map(|p| p.playback.clone())
    }

    pub async fn newer_resume_position_ms(&self, url: Option<&str>, saved_at_epoch_ms: Option<i64>) -> Option<i64> {
        let current = self.current(url?)?;
        let app = self.core.app();
        let item_id = current.playback.target.item.item_id.clone();
        let call = app.servers.server_repository.call_started(&current.session, move |provider, session| {
            let item_id = item_id.clone();
            async move { provider.details(&session, &item_id).await }
        });
        let state = match tokio::time::timeout(Duration::from_millis(RESUME_TIMEOUT_MS), call).await {
            Err(_) => return None,
            Ok(Err(error)) => {
                log::line(
                    "ServerPlayback",
                    &format!("Reading the resume point for {} failed: {}", current.label, error.failure.name()),
                );
                return None;
            }
            Ok(Ok(details)) => details.user_states.into_iter().next()?,
        };
        let last_played =
            state.last_played_epoch_ms.filter(|_| !state.played && state.position_ms > 0 && state.duration_ms > 0)?;
        if saved_at_epoch_ms.is_some_and(|saved| saved >= last_played) {
            return None;
        }
        log::line("ServerPlayback", &format!("Resuming {} from the server at {}ms", current.label, state.position_ms));
        Some(state.position_ms)
    }

    pub fn is_server_source(&self, url: Option<&str>) -> bool {
        url.is_some_and(|u| self.active.lock().contains_key(u))
    }

    pub fn on_playback_snapshot(&self, url: Option<&str>, position_ms: i64, is_playing: bool, is_loading: bool, is_ended: bool) {
        let Some(url) = url else { return };
        let Some(playback) = self.current(url) else { return };
        if is_ended {
            playback.progress.lock().last_position_ms = position_ms;
            self.stop(Some(url));
            return;
        }
        playback.on_snapshot(position_ms, is_playing, is_loading);
    }

    pub fn stop(&self, url: Option<&str>) {
        let Some(url) = url else { return };
        let playback = self.active.lock().remove(url);
        if let Some(playback) = playback {
            playback.stop();
        }
    }

    async fn restart(
        &self,
        url: &str,
        current: &Arc<ActivePlayback>,
        audio_stream_index: Option<i32>,
        subtitle_stream_index: Option<i32>,
    ) -> Option<ServerPlaybackSession> {
        let request = ServerPlaybackRequest {
            target: current.playback.target.clone(),
            capabilities: ServerPlayerCapabilities { allow_direct_play: false, ..capabilities() },
            audio_stream_index,
            subtitle_stream_index,
        };
        let app = self.core.app();
        let result = app
            .servers
            .server_repository
            .call_started(&current.session, move |provider, session| {
                let request = request.clone();
                async move { provider.prepare_playback(&session, &request).await }
            })
            .await;
        let playback = match result {
            Ok(playback) => playback,
            Err(error) => {
                log::line(
                    "ServerPlayback",
                    &format!("Playback restart for {} failed: {}", current.label, error.failure.name()),
                );
                return None;
            }
        };
        self.stop(Some(url));
        let entry = ActivePlayback::start(&self.core, current.provider.clone(), current.session.clone(), playback.clone());
        self.active.lock().insert(playback.url.clone(), entry);
        Some(playback)
    }
}
