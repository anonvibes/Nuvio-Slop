//! Port of ExternalPlaybackTracker.kt, ExternalPlaybackProgress.kt, PlaybackMonitor.kt,
//! MpvPlaybackMonitor.kt, VlcPlaybackMonitor.kt and `launchExternalPlayer` (DesktopPlayerIntent.kt):
//! Continue Watching and scrobbling follow mpv and VLC while they play.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

use crate::app::App;
use crate::content::{AddonPlayerAction, AddonPlayerEventTarget};
use crate::tracking::{build_tracking_media_reference, TrackingScrobbleAction, TrackingScrobbleEvent};
use crate::watch::{is_short_placeholder_duration, should_store_progress, WatchProgressPlaybackSession};

use super::external_player_platform::{ExternalPlaybackResult, ExternalPlayerPlaybackRequest};

const SEEK_DEBOUNCE_MS: u64 = 700;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExternalPlaybackSample {
    pub position_ms: i64,
    pub duration_ms: i64,
    pub playing: bool,
    pub ended: bool,
}

/// Kotlin `sendExternalPlaybackEvent`.
pub async fn send_external_playback_event(
    app: &Arc<App>,
    session: &WatchProgressPlaybackSession,
    action: TrackingScrobbleAction,
    position_ms: i64,
    duration_ms: i64,
    seek: bool,
) {
    if session.profile_id != app.account.profile_repository.active_profile_id() || duration_ms <= 0 {
        return;
    }
    if !seek {
        app.content.addon_event_dispatcher.player(
            AddonPlayerEventTarget { type_: session.content_type.clone(), video_id: session.video_id.clone() },
            match action {
                TrackingScrobbleAction::Start => AddonPlayerAction::Start,
                TrackingScrobbleAction::Pause => AddonPlayerAction::Pause,
                TrackingScrobbleAction::Stop => AddonPlayerAction::Stop,
            },
            position_ms,
            duration_ms,
        );
    }
    let media = build_tracking_media_reference(
        &session.parent_meta_type,
        &session.parent_meta_id,
        Some(session.video_id.as_str()),
        Some(session.title.as_str()),
        None,
        session.season_number,
        session.episode_number,
        session.episode_title.as_deref(),
    );
    if !media.has_resolvable_identity() {
        return;
    }
    let event = TrackingScrobbleEvent {
        media,
        progress_percent: (position_ms as f64 / duration_ms as f64 * 100.0).clamp(0.0, 100.0),
    };
    let coordinator = &app.tracking.tracking_scrobble_coordinator;
    if seek {
        coordinator.scrobble_seek(session.profile_id, action, &event).await;
    } else {
        coordinator.scrobble(session.profile_id, action, &event).await;
    }
}

fn upsert(app: &Arc<App>, session: &WatchProgressPlaybackSession, position_ms: i64, duration_ms: i64, playing: bool, ended: bool, sync_remote: bool) {
    let snapshot = crate::player_runtime::PlayerPlaybackSnapshot {
        position_ms,
        duration_ms,
        is_playing: playing,
        is_loading: false,
        is_ended: ended,
        ..Default::default()
    };
    app.watch.watch_progress_repository.upsert_playback_progress(session, &snapshot, sync_remote);
}

/// Kotlin `recordExternalPlaybackProgress`.
pub async fn record_external_playback_progress(
    app: &Arc<App>,
    result: &ExternalPlaybackResult,
    fallback_session: Option<&WatchProgressPlaybackSession>,
) {
    let Some(session) = result.playback_session.as_ref().or(fallback_session) else { return };
    // A completed playback may carry no position at all, so only drop position-less results that were
    // not reported as played to the end.
    if result.position_ms <= 0 && result.ended_by_user {
        return;
    }
    if result.duration_ms.is_some_and(is_short_placeholder_duration) {
        return;
    }
    upsert(app, session, result.position_ms, result.duration_ms.unwrap_or(0), false, !result.ended_by_user, true);
    if let Some(duration) = result.duration_ms.filter(|d| *d > 0) {
        let position = if result.ended_by_user { result.position_ms } else { duration };
        send_external_playback_event(app, session, TrackingScrobbleAction::Stop, position, duration, false).await;
    }
}

struct QueuedEvent {
    action: TrackingScrobbleAction,
    position_ms: i64,
    duration_ms: i64,
    seek: bool,
}

struct Tracker {
    app: Arc<App>,
    session: WatchProgressPlaybackSession,
    last: Option<ExternalPlaybackSample>,
    sampled_at: Instant,
    saved_at: Option<Instant>,
    seek_due: Option<Instant>,
    events: UnboundedSender<QueuedEvent>,
}

impl Tracker {
    /// The tracker and the task that sends its events in order, one at a time.
    fn new(app: Arc<App>, session: WatchProgressPlaybackSession) -> (Self, tokio::task::JoinHandle<()>) {
        let (events, mut queue) = unbounded_channel::<QueuedEvent>();
        let sender_app = app.clone();
        let sender_session = session.clone();
        let sender = tokio::spawn(async move {
            while let Some(event) = queue.recv().await {
                send_external_playback_event(&sender_app, &sender_session, event.action, event.position_ms, event.duration_ms, event.seek).await;
            }
        });
        let tracker =
            Tracker { app, session, last: None, sampled_at: Instant::now(), saved_at: None, seek_due: None, events };
        (tracker, sender)
    }

    fn update(&mut self, sample: ExternalPlaybackSample) {
        self.update_at(sample, Instant::now());
    }

    fn update_at(&mut self, sample: ExternalPlaybackSample, now: Instant) {
        if sample.duration_ms <= 0 || is_short_placeholder_duration(sample.duration_ms) {
            return;
        }
        let previous = self.last;
        if previous.is_some_and(|p| p.ended) || sample.position_ms < 0 {
            return;
        }
        if previous.is_none() && !sample.ended && (!sample.playing || sample.position_ms == 0) {
            return;
        }
        let elapsed = now.saturating_duration_since(self.sampled_at).as_millis() as i64;
        let position = if sample.ended { sample.duration_ms } else { sample.position_ms.min(sample.duration_ms) };
        let current = ExternalPlaybackSample { position_ms: position, ..sample };
        self.last = Some(current);
        self.sampled_at = now;
        if current.ended {
            self.seek_due = None;
            return;
        }
        let transition = previous.map(|p| p.playing) != Some(current.playing);
        let jump = current.position_ms - previous.map_or(current.position_ms, |p| p.position_ms);
        let sought = if current.playing { jump < -2_000 || jump > elapsed * 2 + 2_000 } else { jump != 0 };
        if transition {
            self.seek_due = None;
            let action = if current.playing { TrackingScrobbleAction::Start } else { TrackingScrobbleAction::Pause };
            self.enqueue(current, action, false);
        } else if sought {
            self.seek_due = Some(now + Duration::from_millis(SEEK_DEBOUNCE_MS));
        }
        let due = self.saved_at.map_or(true, |at| now.saturating_duration_since(at) >= Duration::from_secs(10));
        if transition || (current.playing && due && self.seek_due.is_none()) {
            self.save(current, !current.playing);
        }
    }

    fn seek_settled(&mut self) {
        self.seek_due = None;
        let Some(latest) = self.last else { return };
        self.save(latest, true);
        let percent = latest.position_ms as f32 / latest.duration_ms as f32 * 100.0;
        if latest.playing && (1.0..80.0).contains(&percent) {
            self.enqueue(latest, TrackingScrobbleAction::Stop, true);
            self.enqueue(latest, TrackingScrobbleAction::Start, true);
        }
    }

    fn save(&mut self, sample: ExternalPlaybackSample, sync_remote: bool) {
        if !should_store_progress(sample.position_ms, sample.duration_ms) {
            return;
        }
        self.saved_at = Some(self.sampled_at);
        upsert(&self.app, &self.session, sample.position_ms, sample.duration_ms, sample.playing, false, sync_remote);
    }

    fn enqueue(&self, sample: ExternalPlaybackSample, action: TrackingScrobbleAction, seek: bool) {
        let _ = self.events.send(QueuedEvent {
            action,
            position_ms: sample.position_ms,
            duration_ms: sample.duration_ms,
            seek,
        });
    }

    /// Kotlin `ExternalPlaybackTracker.finish`: none when nothing was played.
    async fn finish(mut self, sender: tokio::task::JoinHandle<()>) -> Option<ExternalPlaybackResult> {
        self.seek_due = None;
        let sample = self.last.take()?;
        // Kept even if the last tracker event is still on its way.
        self.save(sample, false);
        let Tracker { app, session, events, .. } = self;
        drop(events);
        let _ = sender.await;
        if sample.position_ms == 0 {
            send_external_playback_event(&app, &session, TrackingScrobbleAction::Stop, 0, sample.duration_ms, false).await;
        }
        Some(ExternalPlaybackResult {
            position_ms: sample.position_ms,
            duration_ms: Some(sample.duration_ms),
            ended_by_user: !sample.ended,
            playback_session: Some(session),
            callback_id: None,
        })
    }
}

/// `ExternalPlaybackTracker` over the monitor's samples, then `finish()` and the recorded result.
async fn track(app: Arc<App>, session: WatchProgressPlaybackSession, mut samples: UnboundedReceiver<ExternalPlaybackSample>) {
    let (mut tracker, sender) = Tracker::new(app.clone(), session);
    loop {
        let due = tracker.seek_due;
        tokio::select! {
            sample = samples.recv() => match sample {
                Some(sample) => tracker.update(sample),
                None => break,
            },
            _ = tokio::time::sleep_until(tokio::time::Instant::from_std(due.unwrap_or_else(Instant::now))), if due.is_some() => {
                tracker.seek_settled();
            }
        }
    }
    if let Some(result) = tracker.finish(sender).await {
        record_external_playback_progress(&app, &result, None).await;
    }
}

/// MpvPlaybackMonitor.kt `MpvEvents`: mpv's JSON IPC property changes to samples.
struct MpvEvents {
    source: String,
    matched: bool,
    duration: i64,
    position: Option<i64>,
    paused: bool,
    last_update: Instant,
    previous: Option<ExternalPlaybackSample>,
    out: UnboundedSender<ExternalPlaybackSample>,
}

impl MpvEvents {
    fn new(request: &ExternalPlayerPlaybackRequest, out: UnboundedSender<ExternalPlaybackSample>) -> Self {
        Self {
            source: request.source_url.trim().to_string(),
            matched: false,
            duration: request.duration_ms.unwrap_or(0),
            position: None,
            paused: false,
            last_update: Instant::now(),
            previous: None,
            out,
        }
    }

    /// True once the playback this monitor follows is over.
    fn accept(&mut self, line: &str) -> bool {
        let Ok(event) = serde_json::from_str::<Value>(line) else { return false };
        let value = |key: &str| match event.get(key) {
            Some(Value::String(s)) => Some(s.clone()),
            Some(Value::Null) | None => None,
            Some(other) => Some(other.to_string()),
        };
        match value("event").as_deref() {
            Some("shutdown") => return self.finish(false),
            Some("start-file") => {
                if self.matched {
                    return self.finish(false);
                }
            }
            Some("end-file") => {
                if self.matched {
                    return self.finish(value("reason").as_deref() == Some("eof"));
                }
            }
            Some("property-change") => {
                let Some(data) = value("data") else { return false };
                match value("name").as_deref() {
                    Some("path") => {
                        if !self.matches_source(&data) {
                            return self.finish(false);
                        }
                        self.matched = true;
                    }
                    Some("duration") => match milliseconds(&data).filter(|d| *d > 0) {
                        Some(duration) => self.duration = duration,
                        None => return false,
                    },
                    Some("time-pos") => match milliseconds(&data) {
                        Some(position) => self.position = Some(position),
                        None => return false,
                    },
                    Some("pause") => match data.as_str() {
                        "true" => self.paused = true,
                        "false" => self.paused = false,
                        _ => return false,
                    },
                    Some("eof-reached") => {
                        return self.matched && data == "true" && self.finish(true);
                    }
                    _ => return false,
                }
            }
            _ => {}
        }
        false
    }

    fn matches_source(&self, path: &str) -> bool {
        if path == self.source {
            return true;
        }
        let Ok(uri) = url::Url::parse(&self.source) else { return false };
        if uri.scheme() == "file" {
            let Ok(expected) = uri.to_file_path() else { return false };
            let actual = if path.to_ascii_lowercase().starts_with("file:") {
                match url::Url::parse(path).ok().and_then(|u| u.to_file_path().ok()) {
                    Some(p) => p,
                    None => return false,
                }
            } else {
                std::path::PathBuf::from(path)
            };
            actual == expected
        } else {
            path == uri.as_str() || path == super::external_player_platform::encode_illegal_url_characters(&self.source)
        }
    }

    fn finish(&mut self, ended: bool) -> bool {
        self.flush(true, ended);
        true
    }

    fn flush(&mut self, finishing: bool, ended: bool) {
        let Some(current) = self.position else { return };
        if !self.matched || self.duration <= 0 {
            return;
        }
        let now = Instant::now();
        if !finishing
            && !self.paused
            && self.previous.is_some_and(|p| p.playing)
            && now.saturating_duration_since(self.last_update) < Duration::from_millis(500)
        {
            return;
        }
        let playing = if ended { self.previous.map_or(!self.paused, |p| p.playing) } else { !self.paused };
        let sample = ExternalPlaybackSample {
            position_ms: if ended { self.duration } else { current.min(self.duration) },
            duration_ms: self.duration,
            playing,
            ended,
        };
        if Some(sample) == self.previous {
            return;
        }
        let _ = self.out.send(sample);
        self.previous = Some(sample);
        self.last_update = now;
    }
}

fn milliseconds(data: &str) -> Option<i64> {
    data.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0).map(|v| (v * 1000.0).round() as i64)
}

/// VlcPlaybackMonitor.kt `VlcEvents`: the luacli replies and log lines to samples.
struct VlcEvents {
    source: String,
    fallback_duration: i64,
    matched: bool,
    playing: Option<bool>,
    position: Option<i64>,
    last: Option<ExternalPlaybackSample>,
    playlist_ended: bool,
    interrupted: bool,
    detached: bool,
    out: UnboundedSender<ExternalPlaybackSample>,
}

impl VlcEvents {
    fn new(request: &ExternalPlayerPlaybackRequest, out: UnboundedSender<ExternalPlaybackSample>) -> Self {
        let url = request.source_url.trim();
        let input = url::Url::parse(url)
            .ok()
            .filter(|u| u.scheme() == "file")
            .map(|u| u.to_string())
            .unwrap_or_else(|| url.to_string());
        Self {
            source: percent_encoding::percent_decode_str(&input).decode_utf8_lossy().into_owned(),
            fallback_duration: request.duration_ms.unwrap_or(0),
            matched: false,
            playing: None,
            position: None,
            last: None,
            playlist_ended: false,
            interrupted: false,
            detached: false,
            out,
        }
    }

    fn log(&mut self, line: &str) {
        if line.ends_with("] main playlist: end of playlist, exiting") {
            self.playlist_ended = true;
        }
        if line.ends_with("] lua interface: Requested shutdown.") || line.contains("] main input error:") {
            self.interrupted = true;
        }
    }

    /// True when the line answered the status question.
    fn accept(&mut self, raw: &str) -> bool {
        if self.detached {
            return false;
        }
        let line = raw.trim_start_matches(['>', ' ']);
        if line.starts_with("( new input: ") {
            self.matched = line == format!("( new input: {} )", self.source);
            if !self.matched {
                self.detached = true;
            }
            self.playing = None;
        } else if line.starts_with("( state ") {
            if line == "( state stopped )" && self.last.is_some() {
                self.detached = true;
            }
            self.playing = match line {
                "( state playing )" if self.matched => Some(true),
                "( state paused )" if self.matched => Some(false),
                _ => None,
            };
            self.matched = false;
            self.position = None;
            return true;
        } else {
            let Some(active) = self.playing else { return false };
            let Ok(seconds) = line.parse::<i32>() else { return false };
            let ms = seconds as i64 * 1000;
            match self.position {
                None => self.position = Some(ms),
                Some(current) => {
                    self.playing = None;
                    let duration = if ms > 0 { ms } else { self.fallback_duration };
                    if duration > 0 && current >= 0 && (current > 0 || self.last.is_some()) {
                        let sample = ExternalPlaybackSample {
                            position_ms: current.min(duration),
                            duration_ms: duration,
                            playing: active,
                            ended: false,
                        };
                        self.last = Some(sample);
                        let _ = self.out.send(sample);
                    }
                }
            }
        }
        false
    }

    fn finish(&mut self) {
        let Some(sample) = self.last else { return };
        if !self.detached
            && self.playlist_ended
            && !self.interrupted
            && sample.playing
            && sample.duration_ms - sample.position_ms <= 1_000
        {
            let _ = self.out.send(ExternalPlaybackSample { position_ms: sample.duration_ms, ended: true, ..sample });
        }
    }
}

enum Monitor {
    Mpv { endpoint: String, iina: bool },
    Vlc { port: Option<u16>, password: String },
}

impl Monitor {
    /// The monitor for a player protocol, with the arguments it adds to the command line.
    fn configure(protocol: &str, command: &mut Vec<String>) -> Option<Self> {
        let at = 1.min(command.len());
        match protocol {
            "mpv" | "iina" => {
                let iina = protocol == "iina";
                let id = uuid::Uuid::new_v4();
                let endpoint = if cfg!(windows) {
                    format!("\\\\.\\pipe\\mpv-{id}")
                } else {
                    let directory = std::path::Path::new("/tmp").join(format!("mpv-{id}"));
                    std::fs::create_dir(&directory).ok()?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700));
                    }
                    directory.join("ipc").to_string_lossy().into_owned()
                };
                let prefix = if iina { "--mpv-" } else { "--" };
                command.insert(at, format!("{prefix}input-ipc-server={endpoint}"));
                Some(Self::Mpv { endpoint, iina })
            }
            "vlc" => {
                let password = uuid::Uuid::new_v4().to_string();
                let (port, config) = if cfg!(windows) {
                    let port = std::net::TcpListener::bind("127.0.0.1:0").ok()?.local_addr().ok()?.port();
                    (Some(port), format!("cli={{host='telnet://127.0.0.1:{port}',password='{password}'}}"))
                } else {
                    (None, "cli={host='*console'}".to_string())
                };
                command.insert(at, "--extraintf=luacli".to_string());
                command.insert(at + 1, format!("--lua-config={config}"));
                Some(Self::Vlc { port, password })
            }
            _ => None,
        }
    }

    /// Blocks until the followed playback ends.
    fn observe(self, child: &mut Child, request: &ExternalPlayerPlaybackRequest, out: UnboundedSender<ExternalPlaybackSample>) {
        match self {
            Self::Mpv { endpoint, iina } => observe_mpv(&endpoint, iina, child, MpvEvents::new(request, out)),
            Self::Vlc { port, password } => observe_vlc(port, &password, child, VlcEvents::new(request, out)),
        }
    }
}

fn mpv_observations() -> Vec<u8> {
    ["path", "duration", "pause", "time-pos", "eof-reached"]
        .iter()
        .enumerate()
        .map(|(index, name)| format!("{{\"command\":[\"observe_property\",{index},\"{name}\"]}}\n"))
        .collect::<String>()
        .into_bytes()
}

fn alive(child: &mut Child) -> bool {
    matches!(child.try_wait(), Ok(None))
}

/// The IPC pipe (Windows) or socket (macOS) is opened once it exists, then read line by line; the read
/// ends when the player closes it.
fn observe_mpv(endpoint: &str, iina: bool, child: &mut Child, events: MpvEvents) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline && (iina || alive(child)) {
        #[cfg(windows)]
        let stream = std::fs::OpenOptions::new().read(true).write(true).open(endpoint);
        #[cfg(unix)]
        let stream = std::os::unix::net::UnixStream::connect(endpoint);
        if let Ok(mut stream) = stream {
            if stream.write_all(&mpv_observations()).is_ok() {
                read_mpv(stream, events);
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    #[cfg(unix)]
    {
        let _ = std::fs::remove_file(endpoint);
        if let Some(parent) = std::path::Path::new(endpoint).parent() {
            let _ = std::fs::remove_dir(parent);
        }
    }
}

fn read_mpv(mut stream: impl Read, mut events: MpvEvents) {
    let mut bytes = [0u8; 8192];
    let mut line: Vec<u8> = Vec::new();
    loop {
        let read = match stream.read(&mut bytes) {
            Ok(0) | Err(_) => {
                events.finish(false);
                return;
            }
            Ok(read) => read,
        };
        for &byte in &bytes[..read] {
            if byte == b'\n' {
                if events.accept(&String::from_utf8_lossy(&line)) {
                    return;
                }
                line.clear();
            } else if line.len() < 65_536 {
                line.push(byte);
            } else {
                return;
            }
        }
        events.flush(false, false);
    }
}

/// Lines of `stream`, read on their own thread so a silent player never blocks the monitor. The thread
/// keeps draining after the monitor stops, so a full pipe never stalls the player.
fn line_channel(stream: impl Read + Send + 'static) -> std::sync::mpsc::Receiver<String> {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stream);
        let mut buffer = Vec::new();
        loop {
            buffer.clear();
            match reader.read_until(b'\n', &mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let _ = sender.send(String::from_utf8_lossy(&buffer).trim_end_matches(['\r', '\n']).to_string());
                }
            }
        }
    });
    receiver
}

fn observe_vlc(port: Option<u16>, password: &str, child: &mut Child, mut events: VlcEvents) {
    let Some(log) = child.stderr.take().map(line_channel) else { return };
    let (replies, mut output): (std::sync::mpsc::Receiver<String>, Box<dyn Write>) = match port {
        Some(port) => {
            let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
            let socket = loop {
                if !alive(child) {
                    return;
                }
                while let Ok(line) = log.try_recv() {
                    events.log(&line);
                }
                if let Ok(mut socket) = std::net::TcpStream::connect_timeout(&address, Duration::from_millis(250)) {
                    if socket.write_all(format!("{password}\n").as_bytes()).is_ok() {
                        break socket;
                    }
                }
                std::thread::sleep(Duration::from_millis(150));
            };
            let Ok(reader) = socket.try_clone() else { return };
            (line_channel(reader), Box::new(socket))
        }
        None => {
            let (Some(stdout), Some(stdin)) = (child.stdout.take(), child.stdin.take()) else { return };
            (line_channel(stdout), Box::new(stdin))
        }
    };
    let mut pending = false;
    loop {
        let running = alive(child);
        while let Ok(line) = log.try_recv() {
            events.log(&line);
        }
        while let Ok(line) = replies.try_recv() {
            if events.accept(&line) {
                pending = false;
            }
        }
        if events.detached {
            return;
        }
        if !running {
            if child.try_wait().ok().flatten().is_some_and(|status| status.success()) {
                events.finish();
            }
            return;
        }
        if !pending {
            if output.write_all(b"status\nget_time\nget_length\n").and_then(|()| output.flush()).is_err() && alive(child) {
                return;
            }
            pending = true;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Kotlin `launchExternalPlayer`. False when the player could not be started.
pub(crate) fn launch_external_player(
    mut command: Vec<String>,
    protocol: Option<&str>,
    request: &ExternalPlayerPlaybackRequest,
    app: Option<Arc<App>>,
) -> bool {
    let runtime = tokio::runtime::Handle::try_current().ok();
    let session = request.playback_session.clone();
    let tracking = match (app, runtime, session) {
        (Some(app), Some(runtime), Some(session)) => Some((app, runtime, session)),
        _ => None,
    };
    let monitor = match (&tracking, protocol) {
        (Some(_), Some(protocol)) => Monitor::configure(protocol, &mut command),
        _ => None,
    };
    let Some((program, arguments)) = command.split_first() else { return false };
    let mut process = Command::new(program);
    process.args(arguments).stdout(Stdio::null()).stderr(Stdio::null());
    if let Some(Monitor::Vlc { port, .. }) = &monitor {
        process.stderr(Stdio::piped());
        if port.is_none() {
            process.stdout(Stdio::piped()).stdin(Stdio::piped());
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        process.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let Ok(mut child) = process.spawn() else { return false };
    let request = request.clone();
    match (monitor, tracking) {
        (Some(monitor), Some((app, runtime, session))) => {
            let (samples, receiver) = unbounded_channel();
            runtime.spawn(track(app, session, receiver));
            std::thread::spawn(move || {
                monitor.observe(&mut child, &request, samples);
                let _ = child.wait();
            });
        }
        _ => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
    }
    true
}

#[cfg(test)]
#[path = "external_progress_tests.rs"]
mod external_progress_tests;
