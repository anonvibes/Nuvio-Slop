//! Kotlin features/discordrpc/* (DiscordActivity, DiscordIpcClient, DiscordPresenceManager).

use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::task::JoinHandle;

use crate::core::{log, Core};

use super::appearance::PresenceSnapshot;

/// Kotlin `DiscordConfig.CLIENT_ID`: local.properties NUVIO_DISCORD_CLIENT_ID, else the build default.
pub const DISCORD_CLIENT_ID: &str = match option_env!("NUVIO_CFG_NUVIO_DISCORD_CLIENT_ID") {
    Some(value) => value,
    None => "1538974392376369212",
};

const OPCODE_HANDSHAKE: i32 = 0;
const OPCODE_FRAME: i32 = 1;
const MAX_FRAME_LENGTH: i32 = 1_048_576;
const RECONNECT_DELAY: Duration = Duration::from_millis(15_000);
/// Discord activity type 3 = "Watching".
const WATCHING_ACTIVITY_TYPE: i32 = 3;
const MAX_ACTIVITY_TEXT_LENGTH: usize = 128;
const MAX_ACTIVITY_IMAGE_LENGTH: usize = 300;
const PAUSED_SUFFIX: &str = " • Paused";

fn is_zero(value: &i32) -> bool {
    *value == 0
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct DiscordActivity {
    #[serde(rename = "type", skip_serializing_if = "is_zero")]
    pub r#type: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamps: Option<DiscordActivityTimestamps>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assets: Option<DiscordActivityAssets>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct DiscordActivityTimestamps {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct DiscordActivityAssets {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub large_image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub large_text: Option<String>,
}

pub trait DiscordPipe: AsyncRead + AsyncWrite + Unpin + Send + Sync {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + Sync> DiscordPipe for T {}

pub type TransportFactory = Box<dyn Fn() -> Option<Box<dyn DiscordPipe>> + Send + Sync>;

#[cfg(windows)]
fn open_transport() -> Option<Box<dyn DiscordPipe>> {
    use tokio::net::windows::named_pipe::ClientOptions;
    (0..10).find_map(|i| {
        ClientOptions::new()
            .open(format!(r"\\.\pipe\discord-ipc-{i}"))
            .ok()
            .map(|pipe| Box::new(pipe) as Box<dyn DiscordPipe>)
    })
}

#[cfg(unix)]
fn open_transport() -> Option<Box<dyn DiscordPipe>> {
    let dirs = [
        std::env::var("XDG_RUNTIME_DIR").ok(),
        std::env::var("TMPDIR").ok(),
        Some("/tmp".to_string()),
        Some("/var/run".to_string()),
    ];
    for dir in dirs.into_iter().flatten() {
        for i in 0..10 {
            let path = std::path::Path::new(&dir).join(format!("discord-ipc-{i}"));
            if !path.exists() {
                continue;
            }
            let stream = std::os::unix::net::UnixStream::connect(&path).ok().and_then(|s| {
                s.set_nonblocking(true).ok()?;
                tokio::net::UnixStream::from_std(s).ok()
            });
            if let Some(stream) = stream {
                return Some(Box::new(stream));
            }
        }
    }
    None
}

async fn write_frame(pipe: &mut Box<dyn DiscordPipe>, opcode: i32, payload: &str) -> anyhow::Result<()> {
    let bytes = payload.as_bytes();
    let mut header = [0u8; 8];
    header[..4].copy_from_slice(&opcode.to_le_bytes());
    header[4..].copy_from_slice(&(bytes.len() as i32).to_le_bytes());
    pipe.write_all(&header).await?;
    pipe.write_all(bytes).await?;
    pipe.flush().await?;
    Ok(())
}

async fn read_frame(pipe: &mut Box<dyn DiscordPipe>) -> anyhow::Result<(i32, String)> {
    let mut header = [0u8; 8];
    pipe.read_exact(&mut header).await?;
    let opcode = i32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let length = i32::from_le_bytes([header[4], header[5], header[6], header[7]]);
    anyhow::ensure!((0..=MAX_FRAME_LENGTH).contains(&length), "unreasonable discord ipc frame length: {length}");
    let mut payload = vec![0u8; length as usize];
    pipe.read_exact(&mut payload).await?;
    Ok((opcode, String::from_utf8_lossy(&payload).into_owned()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetActivityResult {
    Applied,
    Rejected,
    Disconnected,
}

pub struct DiscordIpcClient {
    client_id: String,
    transport_factory: TransportFactory,
    pipe: Option<Box<dyn DiscordPipe>>,
}

impl DiscordIpcClient {
    pub fn new(client_id: &str) -> Self {
        Self::with_transport(client_id, Box::new(open_transport))
    }

    pub fn with_transport(client_id: &str, transport_factory: TransportFactory) -> Self {
        Self { client_id: client_id.to_string(), transport_factory, pipe: None }
    }

    pub async fn connect(&mut self) -> bool {
        if self.pipe.is_some() {
            return true;
        }
        let Some(mut opened) = (self.transport_factory)() else { return false };
        match self.handshake(&mut opened).await {
            Ok(()) => {
                self.pipe = Some(opened);
                true
            }
            Err(error) => {
                log::line("DiscordIpcClient", &format!("handshake failed: {error}"));
                false
            }
        }
    }

    async fn handshake(&self, pipe: &mut Box<dyn DiscordPipe>) -> anyhow::Result<()> {
        let payload = json!({ "v": 1, "client_id": self.client_id }).to_string();
        write_frame(pipe, OPCODE_HANDSHAKE, &payload).await?;
        let (opcode, payload) = read_frame(pipe).await?;
        let value: Value = serde_json::from_str(&payload)?;
        let evt = value.get("evt").and_then(Value::as_str);
        anyhow::ensure!(opcode == OPCODE_FRAME && evt == Some("READY"), "unexpected handshake response: opcode={opcode}");
        Ok(())
    }

    pub async fn set_activity(&mut self, activity: Option<&DiscordActivity>) -> SetActivityResult {
        let Some(mut pipe) = self.pipe.take() else { return SetActivityResult::Disconnected };
        // The pipe is put back only after a complete exchange, so a cancelled call drops it.
        match Self::exchange(&mut pipe, activity).await {
            Ok(result) => {
                self.pipe = Some(pipe);
                result
            }
            Err(error) => {
                log::line("DiscordIpcClient", &format!("setActivity failed: {error}"));
                SetActivityResult::Disconnected
            }
        }
    }

    async fn exchange(
        pipe: &mut Box<dyn DiscordPipe>,
        activity: Option<&DiscordActivity>,
    ) -> anyhow::Result<SetActivityResult> {
        let nonce = uuid::Uuid::new_v4().to_string();
        let command = json!({
            "cmd": "SET_ACTIVITY",
            "nonce": nonce,
            "args": { "pid": std::process::id(), "activity": activity },
        });
        write_frame(pipe, OPCODE_FRAME, &command.to_string()).await?;
        let (opcode, payload) = read_frame(pipe).await?;
        let response: Value = serde_json::from_str(&payload)?;
        let text = |key: &str| response.get(key).and_then(Value::as_str);
        anyhow::ensure!(opcode == OPCODE_FRAME, "unexpected Discord response opcode={opcode}");
        anyhow::ensure!(
            text("cmd") == Some("SET_ACTIVITY") && text("nonce") == Some(nonce.as_str()),
            "unexpected Discord response"
        );
        // A refused activity comes back as evt=ERROR and the previous one stays on show.
        if text("evt") == Some("ERROR") {
            log::line("DiscordIpcClient", "Discord rejected the activity");
            return Ok(SetActivityResult::Rejected);
        }
        Ok(SetActivityResult::Applied)
    }

    pub fn disconnect(&mut self) {
        self.pipe = None;
    }

    /// Kotlin `publishActivity`: when Discord refuses it, retry once with only the plain text fields.
    pub async fn publish_activity(&mut self, activity: &DiscordActivity) -> SetActivityResult {
        let result = self.set_activity(Some(activity)).await;
        if result != SetActivityResult::Rejected {
            return result;
        }
        let plain = DiscordActivity { name: None, assets: None, ..activity.clone() };
        self.set_activity(Some(&plain)).await
    }
}

/// Shown when nothing has been published yet, so the profile still reads "Watching Nuvio".
fn idle_activity() -> DiscordActivity {
    DiscordActivity { r#type: WATCHING_ACTIVITY_TYPE, details: Some("Browsing Nuvio".into()), ..Default::default() }
}

fn to_discord_episode_label(label: &str) -> String {
    const SPACE: &str = "[ \\t\\n\\x0B\\x0C\\r]";
    let pattern = format!("^S([0-9]+)E([0-9]+)(?:{SPACE}*-{SPACE}*(.*))?$");
    let Some(captures) = regex::Regex::new(&pattern).ok().and_then(|r| r.captures(label.trim())) else {
        return label.to_string();
    };
    let season = &captures[1];
    let episode = &captures[2];
    let title = captures.get(3).map(|m| m.as_str().trim()).unwrap_or("");
    if title.is_empty() {
        format!("S{season}, E{episode}")
    } else {
        format!("S{season}, E{episode}: {title}")
    }
}

/// Kotlin `String?.toDiscordActivityText` (lengths are UTF-16 units).
fn to_discord_activity_text(value: Option<&str>, max_length: usize) -> Option<String> {
    let text = value.unwrap_or("").trim();
    if text.is_empty() {
        return None;
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut clamped = if units.len() > max_length {
        let mut cut = units[..max_length - 1].to_vec();
        if cut.last().is_some_and(|u| (0xD800..0xDC00).contains(u)) {
            cut.pop();
        }
        format!("{}…", String::from_utf16_lossy(&cut).trim_end())
    } else {
        text.to_string()
    };
    while clamped.encode_utf16().count() < 2 {
        clamped.push(' ');
    }
    Some(clamped)
}

fn to_discord_activity_image(value: Option<&str>) -> Option<String> {
    let url = value?.trim();
    let lower = url.to_ascii_lowercase();
    (url.encode_utf16().count() <= MAX_ACTIVITY_IMAGE_LENGTH
        && (lower.starts_with("https://") || lower.starts_with("http://")))
    .then(|| url.to_string())
}

pub fn to_discord_activity(snapshot: &PresenceSnapshot) -> DiscordActivity {
    to_discord_activity_at(snapshot, crate::core::time::now_millis())
}

fn to_discord_activity_at(snapshot: &PresenceSnapshot, now_millis: i64) -> DiscordActivity {
    match snapshot {
        PresenceSnapshot::Details { title } => DiscordActivity {
            r#type: WATCHING_ACTIVITY_TYPE,
            details: to_discord_activity_text(Some(&format!("Viewing {title}")), MAX_ACTIVITY_TEXT_LENGTH),
            ..Default::default()
        },
        PresenceSnapshot::Player { title, episode_label, poster_url, is_playing, position_ms, duration_ms } => {
            let episode = episode_label.as_deref().map(to_discord_episode_label);
            let display_title = to_discord_activity_text(Some(title), MAX_ACTIVITY_TEXT_LENGTH);
            // Discord expects Unix timestamps in seconds.
            let start = (now_millis - position_ms) / 1_000;
            let state = if *is_playing {
                to_discord_activity_text(episode.as_deref(), MAX_ACTIVITY_TEXT_LENGTH)
            } else {
                // Shorten the episode first so a long label cannot cut the suffix.
                Some(
                    to_discord_activity_text(
                        episode.as_deref(),
                        MAX_ACTIVITY_TEXT_LENGTH - PAUSED_SUFFIX.encode_utf16().count(),
                    )
                    .map(|text| format!("{}{PAUSED_SUFFIX}", text.trim_end()))
                    .unwrap_or_else(|| "Paused".to_string()),
                )
            };
            DiscordActivity {
                r#type: WATCHING_ACTIVITY_TYPE,
                name: display_title.clone(),
                details: display_title.clone(),
                state,
                timestamps: is_playing.then(|| DiscordActivityTimestamps {
                    start: Some(start),
                    end: (*duration_ms > 0).then(|| start + duration_ms / 1_000),
                }),
                assets: to_discord_activity_image(poster_url.as_deref())
                    .map(|image| DiscordActivityAssets { large_image: Some(image), large_text: display_title }),
            }
        }
    }
}

pub struct DiscordPresenceManager {
    core: Arc<Core>,
    client: Arc<tokio::sync::Mutex<DiscordIpcClient>>,
    sync_job: Arc<Mutex<Option<JoinHandle<()>>>>,
    last_activity: Arc<Mutex<Option<DiscordActivity>>>,
    enabled_job: Mutex<Option<JoinHandle<()>>>,
}

impl DiscordPresenceManager {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            client: Arc::new(tokio::sync::Mutex::new(DiscordIpcClient::new(DISCORD_CLIENT_ID))),
            sync_job: Arc::new(Mutex::new(None)),
            last_activity: Arc::new(Mutex::new(None)),
            enabled_job: Mutex::new(None),
        }
    }

    /// Follows the Discord setting. Needs the tokio runtime.
    pub fn start(&self) {
        if DISCORD_CLIENT_ID.trim().is_empty() {
            return;
        }
        let core = self.core.clone();
        let job = tokio::spawn(async move {
            let app = core.app();
            app.account.discord_rich_presence_repository.ensure_loaded();
            let mut enabled = app.account.discord_rich_presence_repository.enabled.subscribe();
            drop(app);
            loop {
                let on = *enabled.borrow_and_update();
                let manager_app = core.app();
                let manager = &manager_app.social.discord_presence_manager;
                if on {
                    manager.start_sync();
                } else {
                    manager.stop_sync().await;
                }
                drop(manager_app);
                if enabled.changed().await.is_err() {
                    return;
                }
            }
        });
        if let Some(old) = self.enabled_job.lock().replace(job) {
            old.abort();
        }
    }

    pub async fn shutdown(&self) {
        self.stop_sync().await;
    }

    fn start_sync(&self) {
        let core = self.core.clone();
        let client = self.client.clone();
        let last = self.last_activity.clone();
        let job = tokio::spawn(async move {
            let mut snapshots = core.app().social.app_presence_state.current.subscribe();
            loop {
                if client.lock().await.connect().await {
                    *last.lock() = None;
                    let mut published: Option<DiscordActivity> = None;
                    loop {
                        let snapshot = snapshots.borrow_and_update().clone();
                        let activity = snapshot.as_ref().map(to_discord_activity).unwrap_or_else(idle_activity);
                        if published.as_ref() != Some(&activity) {
                            if client.lock().await.publish_activity(&activity).await == SetActivityResult::Disconnected {
                                log::line("DiscordPresenceManager", "Discord IPC disconnected, retrying");
                                break;
                            }
                            // Remembered even when refused, so the same payload is not re-sent.
                            published = Some(activity.clone());
                            *last.lock() = Some(activity);
                        }
                        if snapshots.changed().await.is_err() {
                            return;
                        }
                    }
                }
                tokio::time::sleep(RECONNECT_DELAY).await;
            }
        });
        if let Some(old) = self.sync_job.lock().replace(job) {
            old.abort();
        }
    }

    async fn stop_sync(&self) {
        let job = self.sync_job.lock().take();
        if let Some(job) = job {
            job.abort();
            let _ = job.await;
        }
        let had_activity = self.last_activity.lock().is_some();
        let mut client = self.client.lock().await;
        if had_activity {
            client.set_activity(None).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        *self.last_activity.lock() = None;
        client.disconnect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player(playing: bool, label: &str) -> PresenceSnapshot {
        PresenceSnapshot::Player {
            title: "Show".into(),
            episode_label: Some(label.into()),
            poster_url: Some("https://x/p.jpg".into()),
            is_playing: playing,
            position_ms: 10_000,
            duration_ms: 60_000,
        }
    }

    #[test]
    fn maps_player_snapshots() {
        let playing = to_discord_activity_at(&player(true, "S1E2 - Pilot"), 100_000);
        assert_eq!(playing.state.as_deref(), Some("S1, E2: Pilot"));
        assert_eq!(playing.timestamps, Some(DiscordActivityTimestamps { start: Some(90), end: Some(150) }));
        assert_eq!(playing.assets.unwrap().large_text.as_deref(), Some("Show"));
        let paused = to_discord_activity_at(&player(false, "S1E2"), 100_000);
        assert_eq!(paused.state.as_deref(), Some("S1, E2 • Paused"));
        assert_eq!(paused.timestamps, None);
    }

    #[test]
    fn clamps_text_and_pads() {
        assert_eq!(to_discord_activity_text(Some("a"), 128).as_deref(), Some("a "));
        let long = "x".repeat(200);
        assert_eq!(to_discord_activity_text(Some(&long), 128).unwrap().chars().count(), 128);
        assert_eq!(to_discord_activity_text(Some("  "), 128), None);
    }

    #[tokio::test]
    async fn handshake_and_rejection_retry() {
        let (ours, theirs) = tokio::io::duplex(4096);
        let slot = Mutex::new(Some(Box::new(ours) as Box<dyn DiscordPipe>));
        let mut client = DiscordIpcClient::with_transport("1", Box::new(move || slot.lock().take()));
        let server = tokio::spawn(async move {
            let mut pipe: Box<dyn DiscordPipe> = Box::new(theirs);
            read_frame(&mut pipe).await.unwrap();
            write_frame(&mut pipe, 1, r#"{"evt":"READY"}"#).await.unwrap();
            let mut seen = Vec::new();
            for evt in [json!("ERROR"), Value::Null] {
                let (_, body) = read_frame(&mut pipe).await.unwrap();
                let body: Value = serde_json::from_str(&body).unwrap();
                let reply = json!({ "cmd": "SET_ACTIVITY", "nonce": body["nonce"], "evt": evt });
                write_frame(&mut pipe, 1, &reply.to_string()).await.unwrap();
                seen.push(body["args"]["activity"].clone());
            }
            seen
        });
        assert!(client.connect().await);
        let activity = DiscordActivity { name: Some("n".into()), ..idle_activity() };
        assert_eq!(client.publish_activity(&activity).await, SetActivityResult::Applied);
        let seen = server.await.unwrap();
        assert_eq!(seen[0]["name"], "n");
        assert_eq!(seen[1], json!({ "type": 3, "details": "Browsing Nuvio" }));
    }
}

#[cfg(test)]
#[path = "discord_presence_manager_tests.rs"]
mod ported_tests;
