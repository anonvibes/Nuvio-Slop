//! Ports of the Kotlin DesktopExternalPlayerTest, WindowsVideoPlayersTest and
//! DesktopExternalSubtitleCacheTest.

use super::*;
use crate::player_settings::PlayerSettingsUiState;

fn map(entries: &[(&str, &str)]) -> HashMap<String, String> {
    entries.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn request() -> ExternalPlayerPlaybackRequest {
    ExternalPlayerPlaybackRequest {
        source_url: "https://example.invalid/video%20clip.mp4?part=4&format=hd".to_string(),
        title: "Episode & credits".to_string(),
        source_headers: map(&[("user-agent", "Playback test"), ("Referer", "https://example.invalid/")]),
        resume_position_ms: 12_500,
        season: Some(1),
        episode: Some(2),
        ..Default::default()
    }
}

fn player(id: &str) -> InstalledPlayer {
    InstalledPlayer::new(
        ExternalPlayerApp { id: id.to_string(), name: id.to_string(), supported_headers: None },
        PathBuf::from(id),
        Vec::new(),
        Some(id.to_string()),
    )
}

fn has(command: &[String], argument: &str) -> bool {
    command.iter().any(|a| a == argument)
}

fn subtitle(path: &Path) -> SubtitleInput {
    SubtitleInput {
        url: url::Url::from_file_path(path).unwrap().to_string(),
        name: "English".to_string(),
        lang: "en".to_string(),
    }
}

#[test]
fn mpv_gets_resume_position_and_headers_as_separate_arguments() {
    let command = player("mpv").command(&request()).unwrap();
    for argument in [
        "--start=12.5",
        "--force-media-title=Episode & credits - S01E02",
        "--user-agent=Playback test",
        "--referrer=https://example.invalid/",
    ] {
        assert!(has(&command, argument), "{argument} in {command:?}");
    }
    assert_eq!(command[command.len() - 2..], ["--".to_string(), request().source_url]);
}

#[test]
fn iina_uses_its_own_options_and_escapes_subtitle_paths() {
    let dir = tempfile::tempdir().unwrap();
    let track = dir.path().join("English.srt");
    std::fs::write(&track, "").unwrap();
    let mut request = request();
    request.source_headers.insert("Origin".to_string(), "https://example.invalid".to_string());
    request.subtitles = Some(vec![subtitle(&track)]);
    let command = player("iina").command(&request).unwrap();
    for argument in [
        "--no-stdin",
        "--keep-running",
        "--mpv-start=12.5",
        "--mpv-resume-playback=no",
        "--mpv-force-media-title=Episode & credits - S01E02",
        "--mpv-user-agent=Playback test",
        "--mpv-referrer=https://example.invalid/",
        "--mpv-http-header-fields=Origin: https://example.invalid",
    ] {
        assert!(has(&command, argument), "{argument} in {command:?}");
    }
    let subtitles = format!("--mpv-sub-files={}", track.to_string_lossy().replace(':', "\\:"));
    assert!(has(&command, &subtitles), "{subtitles} in {command:?}");
    assert!(!has(&command, "--"));
    assert_eq!(command.last(), Some(&request.source_url));
}

#[test]
fn vlc_uses_a_per_item_user_agent() {
    let command = player("vlc").command(&request()).unwrap();
    assert!(has(&command, "--start-time=12.5"));
    assert!(has(&command, "--http-referrer=https://example.invalid/"));
    assert_eq!(has(&command, "--no-one-instance"), !cfg!(target_os = "macos"));
    assert_eq!(
        command[command.len() - 3..],
        ["--".to_string(), request().source_url, ":http-user-agent=Playback test".to_string()]
    );
}

#[test]
fn local_files_are_decoded_and_missing_files_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Movie trailer.mp4");
    let track = dir.path().join("Movie trailer.en.srt");
    std::fs::write(&file, "").unwrap();
    std::fs::write(&track, "").unwrap();
    let local = ExternalPlayerPlaybackRequest {
        source_url: url::Url::from_file_path(&file).unwrap().to_string(),
        source_headers: HashMap::new(),
        subtitles: Some(vec![subtitle(&track)]),
        resume_position_ms: 0,
        ..request()
    };
    let path = track.to_string_lossy().into_owned();
    for id in ["mpv", "vlc", "iina"] {
        let command = player(id).command(&local).unwrap();
        assert_eq!(command.last().map(String::as_str), Some(file.to_string_lossy().as_ref()));
        let option = if id == "iina" {
            format!("--mpv-sub-files={}", path.replace(':', "\\:"))
        } else {
            format!("--sub-file={path}")
        };
        assert!(has(&command, &option), "{option} in {command:?}");
        assert!(!command.iter().any(|a| a.starts_with("--start")));
    }
    std::fs::remove_file(&file).unwrap();
    assert!(player("mpv").command(&local).is_none());
}

#[test]
fn hand_off_is_offered_only_when_all_headers_can_be_sent() {
    let origin = map(&[("OrIgIn", "https://example.invalid")]);
    for id in ["mpv", "iina", "vlc"] {
        let state = PlayerSettingsUiState {
            external_player_id: Some(id.to_string()),
            external_player_app: Some(player(id).app),
            ..Default::default()
        };
        assert!(state.can_open_externally(Some(&request().source_headers)));
        assert_eq!(state.can_open_externally(Some(&origin)), id != "vlc");
        assert!(!state.can_open_externally(Some(&map(&[("Authorization", "private")]))));
        assert!(!state.can_open_externally(Some(&map(&[("user-agent", "line\nbreak")]))));
    }
    let none = PlayerSettingsUiState { external_player_app: None, ..Default::default() };
    assert!(!none.can_open_externally(Some(&HashMap::new())));
}

#[test]
fn unplayable_links_and_unsafe_headers_do_not_launch() {
    for id in ["mpv", "vlc", "iina"] {
        let player = player(id);
        for source in ["", "--version", "javascript:void(0)", "http:///missing-host", "magnet:?xt=abc"] {
            let request = ExternalPlayerPlaybackRequest { source_url: source.to_string(), ..request() };
            assert!(player.command(&request).is_none(), "{source}");
        }
        for headers in [
            map(&[("User-Agent", "invalid\r\nvalue")]),
            map(&[("Origin", "https://example.invalid,Extra: x")]),
            map(&[("Authorization", "private")]),
        ] {
            let request = ExternalPlayerPlaybackRequest { source_headers: headers, ..request() };
            assert!(player.command(&request).is_none());
        }
    }
}

#[test]
fn raw_spaces_and_brackets_are_encoded() {
    let request = ExternalPlayerPlaybackRequest {
        source_url: "https://example.invalid/Movie [1080p].mkv".to_string(),
        ..request()
    };
    let command = player("mpv").command(&request).unwrap();
    assert_eq!(command.last().map(String::as_str), Some("https://example.invalid/Movie%20%5B1080p%5D.mkv"));
}

#[cfg(windows)]
#[test]
fn registered_windows_players() {
    let folder = tempfile::Builder::new().prefix("Program Files ").tempdir().unwrap();
    let make = |name: &str| {
        let file = folder.path().join(name);
        std::fs::write(&file, "").unwrap();
        file
    };

    let video = make("Video Player.exe");
    let shown = video.to_string_lossy().into_owned();
    let handler = windows_video_handler(&format!("\"{shown}\" /prefetch:6 /Play \"%L\""), Some("Media Player")).unwrap();
    assert_eq!(handler.executable, video);
    assert_eq!(handler.name, "Media Player");
    assert_eq!(handler.arguments, ["/prefetch:6", "/Play"]);
    let handler = windows_video_handler(&format!("\"{shown}\" %1"), Some("@app.dll,-1")).unwrap();
    assert_eq!(handler.name, "Video Player");
    assert!(handler.arguments.is_empty());

    let mpc = make("mpc-hc64.exe").to_string_lossy().into_owned();
    for command in [
        "mpc-hc64.exe %1".to_string(),
        format!("\"{mpc}\" \"%1\" /queue"),
        format!("\"{mpc}\" \"%1\" & echo hello"),
        format!("\"{mpc}\" --open=%1"),
        format!("\"{mpc}\""),
        format!("\"{mpc}.missing.exe\" \"%1\""),
    ] {
        assert!(windows_video_handler(&command, None).is_none(), "{command}");
    }

    for name in ["msedge.exe", "chrome.exe", "Video Editor.exe", "rundll32.exe", "cmd.exe"] {
        let file = make(name).to_string_lossy().into_owned();
        assert!(windows_video_handler(&format!("\"{file}\" \"%1\""), None).is_none(), "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn web_subtitles_become_local_files_and_failed_ones_are_left_out() {
    let server = crate::testing::FakeServer::start(|request| {
        if request.path == "/en.srt" {
            (200, serde_json::Value::String("1".to_string()))
        } else {
            (404, serde_json::Value::Null)
        }
    })
    .await;
    let app = crate::testing::test_app(None);
    let input = |path: &str, name: &str| SubtitleInput {
        url: format!("{}{path}", server.url),
        name: name.to_string(),
        lang: "en".to_string(),
    };
    let cached = app
        .player_settings
        .subtitle_cache_provider
        .cache_for_external_player(vec![input("/missing.srt", "Missing"), input("/en.srt", "English")])
        .await
        .unwrap_or_default();
    assert_eq!(cached.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["English"]);
    let file = url::Url::parse(&cached[0].url).unwrap().to_file_path().unwrap();
    assert_eq!(std::fs::read_to_string(file).unwrap(), "1");
}

/// DesktopCustomPlayerTest.kt
mod custom_player {
    use super::*;
    use crate::app::App;
    use crate::core::Core;

    struct Setup {
        app: Arc<App>,
        folder: tempfile::TempDir,
    }

    impl Setup {
        fn new() -> Self {
            let folder = tempfile::Builder::new().prefix("Player path ").tempdir().unwrap();
            Self { app: App::new(Core::for_tests(None)), folder }
        }

        fn binary(&self, name: &str) -> PathBuf {
            let name = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
            let file = self.folder.path().join(name);
            std::fs::write(&file, b"").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            file
        }

        fn storage(&self) -> PlayerSettingsStorage {
            PlayerSettingsStorage::new(self.app.core.clone())
        }

        fn stored_path(&self) -> Option<String> {
            self.storage().load_custom_player_path()
        }
    }

    fn custom_request() -> ExternalPlayerPlaybackRequest {
        ExternalPlayerPlaybackRequest {
            source_url: "https://example.invalid/video%20clip?quality=hd&name=two".to_string(),
            title: "A series".to_string(),
            resume_position_ms: 12_500,
            ..Default::default()
        }
    }

    /// None when no player with this id is configured.
    fn command(id: &str) -> Option<Vec<String>> {
        let player = players().into_iter().find(|p| p.app.id == id)?;
        Some(player.command(&custom_request()).expect("command"))
    }

    fn text(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    #[tokio::test]
    async fn custom_player_survives_reload_and_stays_on_this_device() {
        let setup = Setup::new();
        let repository = &setup.app.player_settings.player_settings_repository;
        let player = setup.binary("My player");
        let app = ExternalPlayerPlatform::select_custom_player(&player).expect("app");
        assert_eq!(app.name, "My player");
        assert!(!app.supports_playback_options());

        repository.set_external_player_id(Some(app.id.clone()));
        repository.set_external_player_enabled(true);
        repository.set_external_player_forward_subtitles(true);
        let payload = setup.storage().export_to_sync_payload();
        assert!(payload
            .keys()
            .all(|k| !k.starts_with("desktop_external_player") && k != "desktop_custom_player_path"));
        assert!(!serde_json::Value::Object(payload.clone()).to_string().contains(&text(&player).replace('\\', "\\\\")));

        let mut incoming = payload;
        incoming.insert("desktop_custom_player_path".into(), text(&setup.folder.path().join("other")).into());
        incoming.insert("desktop_external_player_id".into(), "other".into());
        incoming.insert("desktop_external_player_enabled".into(), false.into());
        setup.storage().replace_from_sync_payload(&incoming);
        repository.on_profile_changed();

        let state = repository.ui_state.value();
        assert!(state.external_player_enabled);
        assert!(!state.external_player_forward_subtitles);
        assert!(state.can_open_externally(Some(&HashMap::new())));
        assert!(state.can_open_externally(Some(&map(&[("Range", "bytes=0-")]))));
        assert!(!state.can_open_externally(Some(&map(&[("Referer", "https://example.invalid/")]))));
        assert_eq!(state.external_player_id.as_ref(), Some(&app.id));
        assert_eq!(setup.stored_path(), Some(text(&player)));
        assert_eq!(command(&app.id), Some(vec![text(&player), custom_request().source_url]));
        assert_eq!(ExternalPlayerPlatform::select_custom_player(&player), Some(app.clone()));
        assert_eq!(ExternalPlayerPlatform::available_players().iter().filter(|p| p.id == app.id).count(), 1);

        std::fs::remove_file(&player).unwrap();
        assert_eq!(command(&app.id), None);
        repository.on_profile_changed();
        assert!(!repository.ui_state.value().external_player_enabled);
    }

    #[tokio::test]
    async fn choosing_a_binary_outside_search_paths_keeps_its_own_player_options() {
        let setup = Setup::new();
        let mpv = setup.binary("mpv");
        let app = ExternalPlayerPlatform::select_custom_player(&mpv).expect("app");
        assert!(app.supports_playback_options());
        let folder = setup.folder.path().file_name().unwrap().to_string_lossy().into_owned();
        assert!(app.name.contains(&folder));
        let started = command(&app.id).expect("command");
        assert_eq!(started[0], text(&mpv));
        assert!(has(&started, "--start=12.5"));

        assert_eq!(ExternalPlayerPlatform::select_custom_player(setup.folder.path()), None);
        assert_eq!(ExternalPlayerPlatform::select_custom_player(&setup.folder.path().join("missing")), None);
        assert_eq!(ExternalPlayerPlatform::select_custom_player(Path::new("relative")), None);
        assert_eq!(setup.stored_path(), Some(text(&mpv)));

        let other = setup.binary("Other & viewer");
        let replacement = ExternalPlayerPlatform::select_custom_player(&other).expect("app");
        assert_eq!(command(&replacement.id), Some(vec![text(&other), custom_request().source_url]));
        assert_eq!(command(&app.id), None);
    }
}

/// The cause of the one-off "core.app() used before App::new finished": tests run side by side and, while the
/// platform held one shared Core, another test's half-built app could be picked up here.
#[tokio::test]
async fn another_threads_half_built_app_is_not_seen_by_this_thread() {
    let _app = crate::testing::test_app(None);
    let runtime = tokio::runtime::Handle::current();
    // Only the player settings service is built, as in the middle of App::new: its Core has no App yet.
    let half_built = std::thread::spawn(move || {
        let _guard = runtime.enter();
        crate::player_settings::Service::new(crate::core::Core::for_tests(None))
    })
    .join()
    .unwrap();
    crate::player_settings::ExternalPlayerPlatform::available_players();
    drop(half_built);
}
