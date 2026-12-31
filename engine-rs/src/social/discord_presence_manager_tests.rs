//! Ports of DiscordActivityMappingTest.kt and DiscordIpcClientTest.kt.

use super::*;

fn text(value: &str) -> Option<String> {
    to_discord_activity_text(Some(value), MAX_ACTIVITY_TEXT_LENGTH)
}

fn units(value: &Option<String>) -> usize {
    value.as_deref().map_or(0, |v| v.encode_utf16().count())
}

#[test]
fn text_fields_stay_within_discord_limits() {
    assert_eq!(units(&text(&"x".repeat(300))), 128);
    assert_eq!(units(&text("x")), 2);
    assert_eq!(text("   "), None);
    assert_eq!(text(" Dune ").as_deref(), Some("Dune"));
}

#[test]
fn truncation_never_splits_a_surrogate_pair() {
    let split = text(&format!("{}\u{1F600}B", "x".repeat(126)));
    assert_eq!(split, Some(format!("{}\u{2026}", "x".repeat(126))));
    let kept = text(&format!("{}\u{1F600}{}", "x".repeat(125), "y".repeat(10)));
    assert_eq!(kept, Some(format!("{}\u{1F600}\u{2026}", "x".repeat(125))));
    assert_eq!(units(&kept), 128);
}

#[test]
fn only_short_http_images_are_sent() {
    let image = |value: &str| to_discord_activity_image(Some(value));
    assert_eq!(image("https://img.example/p.jpg").as_deref(), Some("https://img.example/p.jpg"));
    let longest = format!("https://img.example/{}", "a".repeat(300 - "https://img.example/".len()));
    assert_eq!(image(&longest), Some(longest.clone()));
    assert_eq!(image(&format!("{longest}a")), None);
    assert_eq!(image("data:image/png;base64,AAAA"), None);
    assert_eq!(to_discord_activity_image(None), None);
}

fn player(title: &str, episode: Option<String>, poster: Option<String>, playing: bool, position_ms: i64) -> PresenceSnapshot {
    PresenceSnapshot::Player {
        title: title.into(),
        episode_label: episode,
        poster_url: poster,
        is_playing: playing,
        position_ms,
        duration_ms: 60_000,
    }
}

#[test]
fn player_activity_with_long_metadata_is_clamped() {
    let activity = to_discord_activity(&player(
        &"T".repeat(200),
        Some(format!("S1E2 - {}", "E".repeat(200))),
        Some(format!("https://img.example/{}", "a".repeat(300))),
        true,
        10_000,
    ));
    assert_eq!(units(&activity.details), 128);
    assert!(units(&activity.state) <= 128);
    assert_eq!(activity.assets, None);
    assert!(activity.timestamps.is_some());
}

#[test]
fn paused_suffix_survives_a_long_episode_label() {
    let label = format!("S1E2 - {}", "E".repeat(200));
    let state = |label: Option<&str>, playing: bool| {
        to_discord_activity(&player("Dune", label.map(Into::into), None, playing, 0)).state
    };
    let playing = state(Some(&label), true);
    let paused = state(Some(&label), false);
    assert!(paused.as_deref().is_some_and(|s| s.ends_with("\u{2026} \u{2022} Paused")));
    assert!(units(&paused) <= 128);
    assert!(!playing.unwrap_or_default().ends_with("Paused"));
    assert_eq!(state(Some("S1E2"), false).as_deref(), Some("S1, E2 \u{2022} Paused"));
    assert_eq!(state(None, false).as_deref(), Some("Paused"));
}

#[tokio::test]
async fn rejected_episode_is_retried_without_name_and_assets_on_the_same_connection() {
    let (ours, theirs) = tokio::io::duplex(65_536);
    let slot = Mutex::new(Some(Box::new(ours) as Box<dyn DiscordPipe>));
    let opened = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = opened.clone();
    let mut client = DiscordIpcClient::with_transport(
        "test-client",
        Box::new(move || {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            slot.lock().take()
        }),
    );
    // Discord's side: READY, then each SET_ACTIVITY answered with the next scripted evt on its own nonce.
    let server = tokio::spawn(async move {
        let mut pipe: Box<dyn DiscordPipe> = Box::new(theirs);
        read_frame(&mut pipe).await.unwrap();
        let ready = json!({ "cmd": "DISPATCH", "evt": "READY" }).to_string();
        write_frame(&mut pipe, OPCODE_FRAME, &ready).await.unwrap();
        let mut sent = Vec::new();
        for event in [None, Some("ERROR"), None] {
            let (_, payload) = read_frame(&mut pipe).await.unwrap();
            let request: Value = serde_json::from_str(&payload).unwrap();
            let response = json!({
                "cmd": "SET_ACTIVITY", "evt": event, "nonce": request["nonce"],
                "data": { "code": 4000, "message": "child \"activity\" fails" },
            });
            write_frame(&mut pipe, OPCODE_FRAME, &response.to_string()).await.unwrap();
            sent.push(request["args"]["activity"].clone());
        }
        sent
    });

    assert!(client.connect().await);
    let home = to_discord_activity(&PresenceSnapshot::Details { title: "Home".into() });
    let episode = to_discord_activity(&PresenceSnapshot::Player {
        title: "Dune: Prophecy".into(),
        episode_label: Some("S1E2 - Two Wolves".into()),
        poster_url: Some("https://img.example/dune.jpg".into()),
        is_playing: true,
        position_ms: 600_000,
        duration_ms: 3_600_000,
    });
    assert_eq!(client.publish_activity(&home).await, SetActivityResult::Applied);
    assert_eq!(client.publish_activity(&episode).await, SetActivityResult::Applied);
    let sent = server.await.unwrap();

    assert_eq!(opened.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[0]["details"], "Viewing Home");
    assert_eq!(sent[1]["name"], "Dune: Prophecy");
    assert!(sent[1].get("assets").is_some());
    let retry = &sent[2];
    assert!(retry.get("name").is_none());
    assert!(retry.get("assets").is_none());
    assert_eq!(retry["details"], "Dune: Prophecy");
    assert_eq!(retry["state"], "S1, E2: Two Wolves");
    assert_eq!(sent[1]["timestamps"], retry["timestamps"]);
    let seconds = |key: &str| retry["timestamps"][key].as_i64().unwrap();
    assert_eq!(seconds("end") - seconds("start"), 3_600);
}
