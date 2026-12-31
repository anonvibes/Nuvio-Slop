//! Port of ExternalPlayerPlatform(.desktop).kt, VideoHandler.kt, WindowsVideoPlayers.kt, DesktopPlayerIntent.kt
//! (launch and command line) and the pure helpers of ExternalPlayerLauncherEffect.kt /
//! ExternalPlayerLaunchCoordinator.kt. Progress tracking is in external_playback.rs.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use md5::{Digest, Md5};
use parking_lot::Mutex;
use regex::Regex;

use crate::core::Core;
use crate::player_runtime::{PlayerLaunch, SkipInterval};
use crate::watch::WatchProgressPlaybackSession;

use super::player_settings_storage::PlayerSettingsStorage;

#[derive(Clone, Debug, PartialEq)]
pub struct ExternalPlayerApp {
    pub id: String,
    pub name: String,
    pub supported_headers: Option<BTreeSet<String>>,
}

impl ExternalPlayerApp {
    pub fn supports_playback_options(&self) -> bool {
        self.supported_headers.as_ref().map_or(true, |headers| !headers.is_empty())
    }

    pub fn accepts_headers(&self, headers: Option<&HashMap<String, String>>) -> bool {
        headers.map_or(true, |headers| {
            sanitized_headers(headers).iter().all(|(key, value)| {
                let key = key.to_lowercase();
                self.supported_headers.as_ref().map_or(true, |supported| supported.contains(&key))
                    && !value.chars().any(|c| c.is_control() || c == '"')
                    && !value.ends_with('\\')
                    && !(key == "origin" && value.contains(','))
            })
        })
    }
}

/// Kotlin `sanitizePlaybackHeaders`.
fn sanitized_headers(headers: &HashMap<String, String>) -> Vec<(String, String)> {
    let mut entries: Vec<(String, String)> = headers
        .iter()
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .filter(|(k, v)| !k.is_empty() && !v.is_empty() && !k.eq_ignore_ascii_case("Range"))
        .collect();
    entries.sort();
    entries
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleInput {
    pub url: String,
    pub name: String,
    pub lang: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ExternalPlayerPlaybackRequest {
    pub source_url: String,
    pub title: String,
    pub stream_title: Option<String>,
    pub source_headers: HashMap<String, String>,
    pub resume_position_ms: i64,
    pub subtitles: Option<Vec<SubtitleInput>>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub episode_title: Option<String>,
    pub skip_segments_json: Option<String>,
    pub duration_ms: Option<i64>,
    pub playback_session: Option<WatchProgressPlaybackSession>,
}

impl ExternalPlayerPlaybackRequest {
    pub fn build_player_title(&self, include_episode_title: bool) -> String {
        let (Some(season), Some(episode)) = (self.season, self.episode) else { return self.title.clone() };
        let season_episode = format!("S{season:0>2}E{episode:0>2}");
        match self.episode_title.as_deref() {
            Some(episode_title) if include_episode_title && !episode_title.trim().is_empty() => {
                format!("{} - {season_episode} - {episode_title}", self.title)
            }
            _ => format!("{} - {season_episode}", self.title),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalPlayerOpenResult {
    Opened,
    NoPlayerAvailable,
    Failed,
    NotConfigured,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExternalPlaybackResult {
    pub position_ms: i64,
    pub duration_ms: Option<i64>,
    pub ended_by_user: bool,
    pub playback_session: Option<WatchProgressPlaybackSession>,
    pub callback_id: Option<String>,
}

#[derive(Clone, Debug)]
struct VideoHandler {
    executable: PathBuf,
    name: String,
    arguments: Vec<String>,
}

#[derive(Clone, Debug)]
struct InstalledPlayer {
    app: ExternalPlayerApp,
    executable: PathBuf,
    arguments: Vec<String>,
    protocol: Option<String>,
}

impl InstalledPlayer {
    fn new(app: ExternalPlayerApp, executable: PathBuf, arguments: Vec<String>, protocol: Option<String>) -> Self {
        let supported: &[&str] = match protocol.as_deref() {
            Some("mpv") | Some("iina") => &["user-agent", "referer", "referrer", "origin"],
            Some("vlc") => &["user-agent", "referer", "referrer"],
            _ => &[],
        };
        let app = ExternalPlayerApp {
            supported_headers: Some(supported.iter().map(|s| s.to_string()).collect()),
            ..app
        };
        Self { app, executable, arguments, protocol }
    }

    fn command(&self, request: &ExternalPlayerPlaybackRequest) -> Option<Vec<String>> {
        let source = encode_illegal_url_characters(request.source_url.trim());
        let uri = url::Url::parse(&source).ok()?;
        let media = match uri.scheme() {
            // The URL parser reads "http:///name" as a host; players do not.
            "http" | "https" => {
                let no_host = source.split_once("://").map_or(true, |(_, rest)| rest.starts_with('/'));
                uri.host_str().filter(|_| !no_host).map(|_| source.clone())?
            }
            "file" => local_path(&source)?,
            _ => return None,
        };
        if !self.app.accepts_headers(Some(&request.source_headers)) {
            return None;
        }
        let executable = self.executable.to_string_lossy().into_owned();
        if !self.app.supports_playback_options() {
            let mut command = vec![executable];
            command.extend(self.arguments.iter().cloned());
            command.push(media);
            return Some(command);
        }
        let headers: HashMap<String, String> =
            sanitized_headers(&request.source_headers).into_iter().map(|(k, v)| (k.to_lowercase(), v)).collect();
        let user_agent = headers.get("user-agent").filter(|v| !v.trim().is_empty()).map(|v| v.trim().to_string());
        let referrer = headers.get("referer").or_else(|| headers.get("referrer"));
        let is_iina = self.protocol.as_deref() == Some("iina");
        let is_mpv = self.protocol.as_deref() == Some("mpv") || is_iina;
        let start = (request.resume_position_ms > 0)
            .then(|| format!("{:?}", request.resume_position_ms as f64 / 1000.0));
        let title: String = request
            .build_player_title(true)
            .chars()
            .filter(|c| !c.is_control() && *c != '"')
            .collect::<String>()
            .trim_end_matches('\\')
            .to_string();
        let mut subtitles: Vec<String> = Vec::new();
        for path in request.subtitles.iter().flatten().filter_map(|s| local_path(&s.url)) {
            if !subtitles.contains(&path) {
                subtitles.push(path);
            }
        }
        let mut command = vec![executable];
        if is_mpv {
            let prefix = if is_iina { "--mpv-" } else { "--" };
            if is_iina {
                command.push("--no-stdin".into());
                command.push("--keep-running".into());
                if start.is_some() {
                    command.push("--mpv-resume-playback=no".into());
                }
            } else {
                command.push("--no-terminal".into());
            }
            if !title.trim().is_empty() {
                command.push(format!("{prefix}force-media-title={title}"));
            }
            if let Some(start) = &start {
                command.push(format!("{prefix}start={start}"));
            }
            if let Some(user_agent) = &user_agent {
                command.push(format!("{prefix}user-agent={user_agent}"));
            }
            if let Some(referrer) = referrer {
                command.push(format!("{prefix}referrer={referrer}"));
            }
            if is_iina {
                if let Some(origin) = headers.get("origin") {
                    command.push(format!("--mpv-http-header-fields=Origin: {origin}"));
                }
                if !subtitles.is_empty() {
                    let paths: Vec<String> = subtitles.iter().map(|p| p.replace(':', "\\:")).collect();
                    command.push(format!("--mpv-sub-files={}", paths.join(":")));
                }
            } else {
                if let Some(origin) = headers.get("origin") {
                    command.push(format!("--http-header-fields-append=Origin: {origin}"));
                }
                command.extend(subtitles.iter().map(|s| format!("--sub-file={s}")));
            }
        } else {
            if !cfg!(target_os = "macos") {
                command.push("--no-one-instance".into());
            }
            command.push("--play-and-exit".into());
            if !title.trim().is_empty() {
                command.push(format!("--meta-title={title}"));
            }
            if let Some(start) = &start {
                command.push(format!("--start-time={start}"));
            }
            if let Some(referrer) = referrer {
                command.push(format!("--http-referrer={referrer}"));
            }
            if let Some(first) = subtitles.first() {
                command.push(format!("--sub-file={first}"));
            }
        }
        if !is_iina {
            command.push("--".into());
        }
        command.push(media);
        if !is_mpv {
            if let Some(user_agent) = &user_agent {
                command.push(format!(":http-user-agent={user_agent}"));
            }
        }
        Some(command)
    }
}

fn local_path(value: &str) -> Option<String> {
    let path = url::Url::parse(value).ok().filter(|u| u.scheme() == "file")?.to_file_path().ok()?;
    path.is_file().then(|| path.to_string_lossy().into_owned())
}

/// Add-on links may carry raw spaces or brackets after the host, which a URI parser rejects.
pub(crate) fn encode_illegal_url_characters(value: &str) -> String {
    let Some(scheme) = value.find("://") else { return value.to_string() };
    let Some(offset) = value[scheme + 3..].find(['/', '?', '#']) else { return value.to_string() };
    let path = scheme + 3 + offset;
    let bytes = value.as_bytes();
    let mut out = value[..path].to_string();
    for (i, c) in value[path..].char_indices() {
        let at = path + i;
        let illegal = match c {
            ' ' | '[' | ']' | '{' | '}' | '|' | '^' | '`' | '"' | '<' | '>' | '\\' => true,
            '%' => !(bytes.get(at + 1).is_some_and(u8::is_ascii_hexdigit)
                && bytes.get(at + 2).is_some_and(u8::is_ascii_hexdigit)),
            _ => false,
        };
        if illegal {
            out.push_str(&format!("%{:02X}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// Java `UUID.nameUUIDFromBytes`.
fn name_uuid(bytes: &[u8]) -> String {
    let mut digest: [u8; 16] = Md5::digest(bytes).into();
    digest[6] = (digest[6] & 0x0f) | 0x30;
    digest[8] = (digest[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(digest).to_string()
}

fn to_player(handler: &VideoHandler, custom: bool) -> Option<InstalledPlayer> {
    let executable = &handler.executable;
    if !executable.is_absolute() {
        return None;
    }
    if cfg!(windows) && !executable.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
        return None;
    }
    if !executable.is_file() {
        return None;
    }
    let file_name = executable.file_name()?.to_string_lossy().to_lowercase();
    let protocol = match file_name.strip_suffix(".exe").unwrap_or(&file_name) {
        "mpv" => Some("mpv"),
        "vlc" => Some("vlc"),
        _ => None,
    };
    let mut key = vec![executable.to_string_lossy().into_owned()];
    key.extend(handler.arguments.iter().cloned());
    let key_id = name_uuid(key.join("\0").as_bytes());
    let id = if custom {
        format!("custom-{key_id}")
    } else {
        protocol.map(str::to_string).unwrap_or_else(|| format!("app-{key_id}"))
    };
    let label = match protocol {
        Some("mpv") => "mpv".to_string(),
        Some("vlc") => "VLC".to_string(),
        _ => handler.name.clone(),
    };
    let name = if custom && protocol.is_some() {
        let parent = executable.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned());
        format!("{label} ({})", parent.unwrap_or_default())
    } else {
        label
    };
    Some(InstalledPlayer::new(
        ExternalPlayerApp { id, name, supported_headers: None },
        executable.clone(),
        handler.arguments.clone(),
        protocol.map(str::to_string),
    ))
}

fn installed_players(handlers: &[VideoHandler]) -> Vec<InstalledPlayer> {
    let env = |key: &str| std::env::var_os(key).map(PathBuf::from);
    let search_path: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).filter(|d| d.is_absolute()).collect())
        .unwrap_or_default();
    let home = env(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let mut known_apps = vec![("mpv", "mpv"), ("vlc", "VLC")];
    if cfg!(target_os = "macos") {
        known_apps.push(("iina", "IINA"));
    }
    let mut players: Vec<InstalledPlayer> = Vec::new();
    for (id, name) in known_apps {
        let binary = if id == "iina" { "iina-cli" } else { id };
        let mut candidates: Vec<PathBuf> = Vec::new();
        if cfg!(target_os = "macos") {
            let executable = if id == "vlc" { "VLC" } else { binary };
            let bundle = format!("{name}.app/Contents/MacOS/{executable}");
            candidates.push(Path::new("/Applications").join(&bundle));
            if let Some(home) = &home {
                candidates.push(home.join("Applications").join(&bundle));
            }
            candidates.push(Path::new("/opt/homebrew/bin").join(binary));
            candidates.push(Path::new("/usr/local/bin").join(binary));
        } else if cfg!(windows) {
            let path = if id == "vlc" { "VideoLAN/VLC/vlc.exe" } else { "mpv/mpv.exe" };
            for key in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
                if let Some(root) = env(key) {
                    candidates.push(root.join(path));
                }
            }
            if let Some(root) = env("LOCALAPPDATA") {
                candidates.push(root.join("Programs").join(path));
            }
            if let Some(home) = &home {
                candidates.push(home.join(format!("scoop/apps/{id}/current/{id}.exe")));
            }
        }
        let file = if cfg!(windows) { format!("{binary}.exe") } else { binary.to_string() };
        candidates.extend(search_path.iter().map(|d| d.join(&file)));
        if let Some(executable) = candidates.into_iter().find(|c| c.is_absolute() && c.is_file()) {
            let app = ExternalPlayerApp { id: id.into(), name: name.into(), supported_headers: None };
            players.push(InstalledPlayer::new(app, executable, Vec::new(), Some(id.to_string())));
        }
    }
    let mut discovered: Vec<InstalledPlayer> = handlers.iter().filter_map(|h| to_player(h, false)).collect();
    discovered.sort_by_key(|p| p.app.name.to_lowercase());
    for player in discovered {
        if !players.iter().any(|p| p.app.id == player.app.id) {
            players.push(player);
        }
    }
    players
}

const VIDEO_EXTENSIONS: &[&str] = &[".mp4", ".mkv", ".avi", ".mov", ".webm", ".m4v", ".m3u8"];

fn windows_video_handler(command: &str, name: Option<&str>) -> Option<VideoHandler> {
    let open = Regex::new(r#"(?i)^(?:"([^"]+\.exe)"|([^\s"]+\.exe))\s+((?:[-/][\w.=:/-]+\s+)*)(?:"%[1l*]"|%[1l*])$"#)
        .ok()?;
    let found = open.captures(command.trim())?;
    let path = found.get(1).or_else(|| found.get(2))?.as_str();
    if path.starts_with("\\\\") || path.starts_with("//") {
        return None;
    }
    let executable = PathBuf::from(path);
    if !executable.is_absolute() || !executable.is_file() {
        return None;
    }
    let stem = executable.file_stem()?.to_string_lossy().into_owned();
    let shells = ["cmd", "explorer", "rundll32", "powershell", "pwsh", "mshta", "cscript", "wscript"];
    if shells.contains(&stem.to_lowercase().as_str()) {
        return None;
    }
    let label = name.filter(|n| !n.trim().is_empty() && !n.starts_with('@')).unwrap_or(&stem).to_string();
    let unrelated = Regex::new(
        r"(?i)browser|editor|chrome|msedge|firefox|brave|opera|vivaldi|iexplore|notepad|photos|premiere|resolve|avidemux|handbrake|ffmpeg",
    )
    .ok()?;
    if unrelated.is_match(&label) || unrelated.is_match(&executable.file_name()?.to_string_lossy()) {
        return None;
    }
    let arguments = found.get(3).map_or("", |m| m.as_str()).split_whitespace().map(str::to_string).collect();
    Some(VideoHandler { executable, name: label, arguments })
}

#[cfg(windows)]
fn registered_video_players() -> Vec<VideoHandler> {
    use winreg::enums::{HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;

    let classes = RegKey::predef(HKEY_CLASSES_ROOT);
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let machine = RegKey::predef(HKEY_LOCAL_MACHINE);
    let read = |root: &RegKey, path: &str, name: &str| -> Option<String> {
        let value: String = root.open_subkey(path).ok()?.get_value(name).ok()?;
        Some(expand_environment(&value)).filter(|v| !v.is_empty())
    };
    let value_names = |root: &RegKey, path: &str| -> Vec<String> {
        root.open_subkey(path).map(|k| k.enum_values().flatten().map(|(n, _)| n).collect()).unwrap_or_default()
    };
    let key_names = |root: &RegKey, path: &str| -> Vec<String> {
        root.open_subkey(path).map(|k| k.enum_keys().flatten().collect()).unwrap_or_default()
    };
    let mut handlers: Vec<(String, Option<String>)> = Vec::new();
    fn put(handlers: &mut Vec<(String, Option<String>)>, id: String, name: Option<String>) {
        if !handlers.iter().any(|(existing, _)| *existing == id) {
            handlers.push((id, name));
        }
    }
    for root in [&user, &machine] {
        let apps = "Software\\RegisteredApplications";
        let clients = "Software\\Clients\\Media";
        let mut paths: Vec<(String, Option<String>)> = value_names(root, apps)
            .into_iter()
            .map(|app| {
                let path = read(root, apps, &app);
                (app, path)
            })
            .collect();
        for client in key_names(root, clients) {
            let path = Some(format!("{clients}\\{client}\\Capabilities"));
            match paths.iter_mut().find(|(app, _)| *app == client) {
                Some(entry) => entry.1 = path,
                None => paths.push((client, path)),
            }
        }
        for (app, path) in paths {
            let Some(path) = path else { continue };
            for ext in VIDEO_EXTENSIONS {
                if let Some(id) = read(root, &format!("{path}\\FileAssociations"), ext) {
                    put(&mut handlers, id, Some(app.clone()));
                }
            }
        }
    }
    for ext in VIDEO_EXTENSIONS {
        let choice = format!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\{ext}\\UserChoice");
        if let Some(id) = read(&user, &choice, "ProgId") {
            put(&mut handlers, id, None);
        }
        if let Some(id) = read(&classes, ext, "") {
            put(&mut handlers, id, None);
        }
        for id in value_names(&classes, &format!("{ext}\\OpenWithProgids")) {
            put(&mut handlers, id, None);
        }
    }
    for exe in key_names(&classes, "Applications") {
        let app = format!("Applications\\{exe}");
        let supported = value_names(&classes, &format!("{app}\\SupportedTypes"));
        if supported.iter().any(|t| VIDEO_EXTENSIONS.contains(&t.to_lowercase().as_str())) {
            let friendly = read(&classes, &app, "FriendlyAppName");
            put(&mut handlers, app, friendly);
        }
    }
    let mut seen = std::collections::HashSet::new();
    handlers
        .into_iter()
        .filter_map(|(id, name)| {
            let command = read(&classes, &format!("{id}\\shell\\open\\command"), "")?;
            windows_video_handler(&command, name.as_deref())
        })
        .filter(|h| seen.insert(h.executable.to_string_lossy().to_lowercase()))
        .collect()
}

/// `RegGetValueW` expands REG_EXPAND_SZ values; winreg does not.
#[cfg(windows)]
fn expand_environment(value: &str) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some(start) = rest.find('%') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else { break };
        match std::env::var(&after[..end]) {
            Ok(replacement) if end > 0 => {
                out.push_str(&rest[..start]);
                out.push_str(&replacement);
                rest = &after[end + 1..];
            }
            _ => {
                out.push_str(&rest[..start + 1]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(not(windows))]
fn registered_video_players() -> Vec<VideoHandler> {
    Vec::new()
}

#[cfg(not(test))]
static CORE: Mutex<Option<Weak<Core>>> = Mutex::new(None);
// Tests each build their own app and run side by side, so each test thread keeps its own.
#[cfg(test)]
thread_local! {
    static CORE: std::cell::RefCell<Option<Weak<Core>>> = const { std::cell::RefCell::new(None) };
}
static HANDLERS: Mutex<Option<Vec<VideoHandler>>> = Mutex::new(None);

/// Gives the platform object the settings storage (for the program the user picked). Called by `Service::new`.
pub(crate) fn attach(core: &Arc<Core>) {
    #[cfg(not(test))]
    {
        *CORE.lock() = Some(Arc::downgrade(core));
    }
    #[cfg(test)]
    CORE.with(|held| *held.borrow_mut() = Some(Arc::downgrade(core)));
}

fn attached_core() -> Option<Arc<Core>> {
    #[cfg(not(test))]
    {
        CORE.lock().as_ref().and_then(Weak::upgrade)
    }
    #[cfg(test)]
    CORE.with(|held| held.borrow().as_ref().and_then(Weak::upgrade))
}

fn custom_player(file: &Path) -> Option<InstalledPlayer> {
    let is_program = file.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("app"));
    let name = if is_program { file.file_stem() } else { file.file_name() }?.to_string_lossy().into_owned();
    to_player(&VideoHandler { executable: file.to_path_buf(), name, arguments: Vec::new() }, true)
}

fn players() -> Vec<InstalledPlayer> {
    let handlers = HANDLERS.lock().get_or_insert_with(registered_video_players).clone();
    let mut installed = installed_players(&handlers);
    let custom = attached_core()
        .and_then(|core| PlayerSettingsStorage::new(core).load_custom_player_path())
        .and_then(|path| custom_player(Path::new(&path)));
    if let Some(custom) = custom {
        installed.retain(|p| p.executable != custom.executable);
        installed.push(custom);
    }
    installed
}

/// Kotlin `ExternalPlayerPlatform` (desktop actual).
pub struct ExternalPlayerPlatform;
impl ExternalPlayerPlatform {
    pub fn default_player_id() -> Option<String> {
        None
    }

    /// A player installed since the last look is found again on the next one.
    pub fn rescan() {
        *HANDLERS.lock() = None;
    }

    pub fn available_players() -> Vec<ExternalPlayerApp> {
        players().into_iter().map(|p| p.app).collect()
    }

    /// Starts the player; mpv and VLC also report their position back (see external_playback.rs).
    /// Call inside the tokio runtime (`spawn_blocking` is fine).
    pub fn open(request: &ExternalPlayerPlaybackRequest, player_id: Option<&str>) -> ExternalPlayerOpenResult {
        let Some(player) = players().into_iter().find(|p| player_id.map_or(true, |id| p.app.id == id)) else {
            return ExternalPlayerOpenResult::NotConfigured;
        };
        let Some(command) = player.command(request) else { return ExternalPlayerOpenResult::Failed };
        let app = attached_core().map(|core| core.app());
        if super::external_playback::launch_external_player(command, player.protocol.as_deref(), request, app) {
            ExternalPlayerOpenResult::Opened
        } else {
            ExternalPlayerOpenResult::Failed
        }
    }

    /// Kotlin `chooseCustomPlayer`: blocks on the system file dialog. `Ok(None)` when cancelled.
    pub fn choose_custom_player(title: &str) -> Result<Option<ExternalPlayerApp>, String> {
        let Some(file) = choose_program_file(title) else { return Ok(None) };
        Self::select_custom_player(&file).map(Some).ok_or_else(|| "That file is not a video player.".to_string())
    }

    /// Kotlin `selectCustomPlayer`: none when the file is not a program that can be started.
    pub(crate) fn select_custom_player(file: &Path) -> Option<ExternalPlayerApp> {
        let player = custom_player(file)?;
        if let Some(existing) = players().into_iter().find(|p| p.executable == player.executable) {
            return Some(existing.app);
        }
        PlayerSettingsStorage::new(attached_core()?).save_custom_player_path(Some(&file.to_string_lossy()));
        Some(player.app)
    }
}

fn choose_program_file(title: &str) -> Option<PathBuf> {
    choose_file(title, "Programs\0*.exe\0\0")
}

/// The system "open file" dialog; `filter` is the Win32 double-NUL list. Blocks until it closes.
#[cfg(windows)]
pub(crate) fn choose_file(title: &str, filter: &str) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;

    #[repr(C)]
    struct OpenFileNameW {
        struct_size: u32,
        owner: *mut core::ffi::c_void,
        instance: *mut core::ffi::c_void,
        filter: *const u16,
        custom_filter: *mut u16,
        max_custom_filter: u32,
        filter_index: u32,
        file: *mut u16,
        max_file: u32,
        file_title: *mut u16,
        max_file_title: u32,
        initial_dir: *const u16,
        title: *const u16,
        flags: u32,
        file_offset: u16,
        file_extension: u16,
        def_ext: *const u16,
        cust_data: isize,
        hook: *mut core::ffi::c_void,
        template_name: *const u16,
        reserved: *mut core::ffi::c_void,
        reserved2: u32,
        flags_ex: u32,
    }
    #[link(name = "comdlg32")]
    extern "system" {
        fn GetOpenFileNameW(value: *mut OpenFileNameW) -> i32;
    }

    let filter: Vec<u16> = filter.encode_utf16().collect();
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
    let mut file = vec![0u16; 32_768];
    // SAFETY: every field may be zero; the buffers outlive the call and their sizes are passed with them.
    let mut dialog: OpenFileNameW = unsafe { std::mem::zeroed() };
    dialog.struct_size = std::mem::size_of::<OpenFileNameW>() as u32;
    dialog.filter = filter.as_ptr();
    dialog.title = title.as_ptr();
    dialog.file = file.as_mut_ptr();
    dialog.max_file = file.len() as u32;
    // OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR
    dialog.flags = 0x0008_0000 | 0x1000 | 0x0800 | 0x0008;
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        return None;
    }
    let length = file.iter().position(|&c| c == 0).unwrap_or(0);
    (length > 0).then(|| PathBuf::from(std::ffi::OsString::from_wide(&file[..length])))
}

#[cfg(not(windows))]
pub(crate) fn choose_file(_title: &str, _filter: &str) -> Option<PathBuf> {
    None
}

/// Kotlin `PlayerLaunch.externalPlaybackSession()`.
pub fn external_playback_session(launch: &PlayerLaunch) -> WatchProgressPlaybackSession {
    WatchProgressPlaybackSession {
        profile_id: launch.profile_id,
        content_type: launch.content_type.clone().unwrap_or_else(|| launch.parent_meta_type.clone()),
        parent_meta_id: launch.parent_meta_id.clone(),
        parent_meta_type: launch.parent_meta_type.clone(),
        video_id: launch.video_id.clone().unwrap_or_else(|| launch.parent_meta_id.clone()),
        title: launch.title.clone(),
        logo: launch.logo.clone(),
        poster: launch.poster.clone(),
        background: launch.background.clone(),
        season_number: launch.season_number,
        episode_number: launch.episode_number,
        episode_title: launch.episode_title.clone(),
        episode_thumbnail: launch.episode_thumbnail.clone(),
        provider_name: Some(launch.provider_name.clone()),
        provider_addon_id: launch.provider_addon_id.clone(),
        last_stream_title: Some(launch.stream_title.clone()),
        last_stream_subtitle: launch.stream_subtitle.clone(),
        pause_description: launch.pause_description.clone(),
        last_source_url: Some(launch.source_url.clone()),
    }
}

/// Kotlin `List<SkipInterval>.toSkipSegmentsJson()`.
pub fn to_skip_segments_json(intervals: &[SkipInterval]) -> String {
    let entries: Vec<serde_json::Value> = intervals
        .iter()
        .map(|interval| {
            let kind = if interval.r#type == "movie-credits" { "end-credits" } else { interval.r#type.as_str() };
            serde_json::json!({ "type": kind, "start": interval.start_time, "end": interval.end_time })
        })
        .collect();
    serde_json::Value::Array(entries).to_string()
}

/// Kotlin `object ExternalPlayerLaunchCoordinator`.
pub struct ExternalPlayerLaunchCoordinator;

#[cfg(test)]
mod tests {
    use super::*;

    fn app(headers: &[&str]) -> ExternalPlayerApp {
        ExternalPlayerApp {
            id: "x".into(),
            name: "x".into(),
            supported_headers: Some(headers.iter().map(|s| s.to_string()).collect()),
        }
    }

    #[test]
    fn headers_must_be_supported_and_safe() {
        let headers = |k: &str, v: &str| HashMap::from([(k.to_string(), v.to_string())]);
        assert!(app(&["referer"]).accepts_headers(Some(&headers("Referer", "https://a/"))));
        assert!(!app(&["referer"]).accepts_headers(Some(&headers("Cookie", "a=1"))));
        assert!(!app(&["referer"]).accepts_headers(Some(&headers("Referer", "a\"b"))));
        assert!(!app(&[]).supports_playback_options());
    }

    #[test]
    fn raw_characters_after_the_host_are_encoded() {
        assert_eq!(encode_illegal_url_characters("http://h/a b[1]%zz%20"), "http://h/a%20b%5B1%5D%25zz%20");
        assert_eq!(encode_illegal_url_characters("http://[::1]"), "http://[::1]");
    }
}

#[cfg(test)]
#[path = "external_player_command_tests.rs"]
mod command_tests;
