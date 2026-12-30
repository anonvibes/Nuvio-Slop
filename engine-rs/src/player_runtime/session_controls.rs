//! Port of the controls payload: PlayerControlsState defaults (PlayerEngine.kt), PlayerControlsState.toControlsJson
//! (NativePlayerController.kt), PlayerControlParty.kt and the parts of PlayerScreenRuntimeUi.kt that fill it from
//! the playback the engine knows. Key set and order follow toControlsJson: scalar fields, then the arrays, then
//! "party". Fields the screen runtime fills from parts not ported yet (sources, episodes, subtitles panels, skip
//! prompts, chapters, stream info, theme colours) keep the Kotlin defaults.

use serde::Serialize;
use serde_json::{json, Map, Value};

/// appendJsonField(Float?): null for null/NaN/inf, holdToSpeedValue clamped to 1..4, others to 0..1.
pub fn float_field(name: &str, value: Option<f32>) -> Value {
    match value {
        Some(v) if v.is_finite() => {
            let clamped = if name == "holdToSpeedValue" { v.clamp(1.0, 4.0) } else { v.clamp(0.0, 1.0) };
            json!(clamped as f64)
        }
        _ => Value::Null,
    }
}

/// java.util.Locale.getDefault().toLanguageTag()
fn app_language() -> String {
    crate::player_settings::DeviceLanguagePreferences::preferred_language_codes()
        .into_iter()
        .next()
        .unwrap_or_else(|| "en-US".to_string())
}

/// appendSubtitleStyleJson
pub fn subtitle_style_json(style: &crate::player_settings::SubtitleStyleState) -> Value {
    json!({
        "textColor": style.text_color.to_storage_hex_string(),
        "outlineColor": style.outline_color.to_storage_hex_string(),
        "backgroundColor": style.background_color.to_storage_hex_string(),
        "outlineEnabled": style.outline_enabled,
        "bold": style.bold,
        "fontSizeSp": style.font_size_sp,
        "bottomOffset": style.bottom_offset,
        "fontId": style.appearance.font_id,
        "shadowEnabled": style.appearance.shadow_enabled,
        "shadowOpacity": style.appearance.shadow_opacity,
        "shadowSize": style.appearance.shadow_size,
    })
}

/// PlayerControlParty.kt
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerControlPartyMember {
    pub id: String,
    pub name: String,
    pub initial: String,
    pub image_url: String,
    pub color: String,
    pub is_host: bool,
    pub status: String,
    pub presence: String,
    pub can_remove: bool,
    pub remove_title: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerControlChatMessage {
    pub key: String,
    pub member_id: String,
    pub name: String,
    pub initial: String,
    pub image_url: String,
    pub color: String,
    pub body: String,
    pub time: String,
    pub mine: bool,
    pub sent: bool,
    pub failed: bool,
    pub starts_group: bool,
    pub ends_group: bool,
    pub show_time: bool,
}

impl Default for PlayerControlChatMessage {
    fn default() -> Self {
        Self {
            key: String::new(),
            member_id: String::new(),
            name: String::new(),
            initial: String::new(),
            image_url: String::new(),
            color: String::new(),
            body: String::new(),
            time: String::new(),
            mine: false,
            sent: true,
            failed: false,
            starts_group: false,
            ends_group: false,
            show_time: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerControlChatState {
    pub unread: i32,
    pub ready: bool,
    pub messages: Vec<PlayerControlChatMessage>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerControlPartyState {
    pub available: bool,
    pub active: bool,
    pub synced: bool,
    pub panel_token: i64,
    pub busy: bool,
    pub can_start: bool,
    pub start_note: String,
    pub profile: PlayerControlPartyMember,
    pub code: String,
    pub connected: bool,
    pub is_host: bool,
    pub host_only: bool,
    pub sharing: bool,
    pub share_note: String,
    pub can_end: bool,
    pub seats_label: String,
    pub max_members: i32,
    pub members: Vec<PlayerControlPartyMember>,
    pub behind_title: String,
    pub now_watching: String,
    pub switch_label: String,
    pub switch_message: String,
    pub pill_message: String,
    pub pill_pinned: bool,
    pub message: String,
    pub message_token: i64,
    pub labels: std::collections::BTreeMap<String, String>,
    pub chat: PlayerControlChatState,
}

/// The scalar fields of PlayerControlsState with their Kotlin defaults, in toControlsJson order.
pub fn controls_defaults() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("title".into(), json!(""));
    m.insert("episodeText".into(), json!(""));
    m.insert("streamTitle".into(), json!(""));
    m.insert("providerName".into(), json!(""));
    m.insert("pauseOverlayEnabled".into(), json!(true));
    m.insert("pauseOverlayWatchingLabel".into(), json!("You're watching"));
    m.insert("pauseOverlayLogo".into(), json!(""));
    m.insert("pauseOverlayEpisodeInfo".into(), json!(""));
    m.insert("pauseOverlayEpisodeTitle".into(), json!(""));
    m.insert("pauseOverlayDescription".into(), json!(""));
    m.insert("resizeModeLabel".into(), json!("Fit"));
    m.insert("playbackSpeedLabel".into(), json!("1x"));
    m.insert("holdToSpeedEnabled".into(), json!(true));
    m.insert("holdToSpeedValue".into(), float_field("holdToSpeedValue", Some(2_f32)));
    m.insert("isFullscreen".into(), json!(false));
    m.insert("volumeLevel".into(), Value::Null);
    m.insert("subtitlesLabel".into(), json!("Subs"));
    m.insert("audioLabel".into(), json!("Audio"));
    m.insert("sourcesLabel".into(), json!("Sources"));
    m.insert("episodesLabel".into(), json!("Episodes"));
    m.insert("playLabel".into(), json!("Play"));
    m.insert("pauseLabel".into(), json!("Pause"));
    m.insert("closeLabel".into(), json!("Close player"));
    m.insert("appLanguage".into(), json!(app_language()));
    m.insert("mutedLabel".into(), json!(""));
    m.insert("muteLabel".into(), json!("Mute"));
    m.insert("unmuteLabel".into(), json!("Unmute"));
    m.insert("showRemainingTimeLabel".into(), json!("Show remaining time"));
    m.insert("showElapsedTimeLabel".into(), json!("Show elapsed time"));
    m.insert("showEndTimeLabel".into(), json!("Show end time"));
    m.insert("timeEndsAtTemplate".into(), json!("Ends {time}"));
    m.insert("volumeLevelLabelFormat".into(), json!(""));
    m.insert("submitIntroLabel".into(), json!("Submit Intro"));
    m.insert("videoSettingsLabel".into(), json!("Video settings"));
    m.insert("playbackErrorTitle".into(), json!("Playback error"));
    m.insert("playbackErrorMessage".into(), json!(""));
    m.insert("playbackErrorActionLabel".into(), json!("Go back"));
    m.insert("sourcesPanelTitle".into(), json!("Sources"));
    m.insert("episodesPanelTitle".into(), json!("Episodes"));
    m.insert("streamsPanelTitle".into(), json!("Streams"));
    m.insert("allFilterLabel".into(), json!("All"));
    m.insert("reloadLabel".into(), json!("Reload"));
    m.insert("backLabel".into(), json!("Back"));
    m.insert("panelCloseLabel".into(), json!("Close"));
    m.insert("cancelLabel".into(), json!("Cancel"));
    m.insert("playingLabel".into(), json!("Playing"));
    m.insert("noStreamsLabel".into(), json!("No streams found"));
    m.insert("noEpisodesLabel".into(), json!("No episodes available"));
    m.insert("submitIntroPanelTitle".into(), json!("Submit Timestamps"));
    m.insert("submitIntroSegmentTypeLabel".into(), json!("SEGMENT TYPE"));
    m.insert("submitIntroSegmentIntroLabel".into(), json!("Intro"));
    m.insert("submitIntroSegmentRecapLabel".into(), json!("Recap"));
    m.insert("submitIntroSegmentOutroLabel".into(), json!("Outro"));
    m.insert("submitIntroStartTimeLabel".into(), json!("START TIME (MM:SS)"));
    m.insert("submitIntroEndTimeLabel".into(), json!("END TIME (MM:SS)"));
    m.insert("submitIntroCaptureLabel".into(), json!("Capture"));
    m.insert("submitIntroSubmitLabel".into(), json!("Submit"));
    m.insert("p2pConsentTitle".into(), json!("P2P Streaming"));
    m.insert("p2pConsentBody".into(), json!(""));
    m.insert("p2pConsentEnableLabel".into(), json!("Enable P2P"));
    m.insert("p2pConsentCancelLabel".into(), json!("Cancel"));
    m.insert("speedPanelTitle".into(), json!("Playback Speed"));
    m.insert("audioTracksPanelTitle".into(), json!("Audio Tracks"));
    m.insert("noAudioTracksLabel".into(), json!("No audio tracks available"));
    m.insert("subtitlesPanelTitle".into(), json!("Subtitles"));
    m.insert("subtitleLanguagesLabel".into(), json!("Languages"));
    m.insert("subtitleStyleTabLabel".into(), json!("Style"));
    m.insert("customSubtitleStyleLabel".into(), json!("Customize ASS/SSA styling"));
    m.insert("noneLabel".into(), json!("None"));
    m.insert("noSubtitlesLabel".into(), json!("No subtitles found"));
    m.insert("subtitleDelayLabel".into(), json!("Subtitle Delay"));
    m.insert("resetLabel".into(), json!("Reset"));
    m.insert("autoSyncLabel".into(), json!("Auto Sync"));
    m.insert("reloadSmallLabel".into(), json!("Reload"));
    m.insert("captureLineLabel".into(), json!("Capture"));
    m.insert("selectAddonSubtitleFirstLabel".into(), json!("Select an addon subtitle first"));
    m.insert("loadingSubtitleLinesLabel".into(), json!("Loading subtitle lines..."));
    m.insert("fontSizeLabel".into(), json!("Font Size"));
    m.insert("outlineLabel".into(), json!("Outline"));
    m.insert("boldLabel".into(), json!("Bold"));
    m.insert("bottomOffsetLabel".into(), json!("Bottom Offset"));
    m.insert("colorLabel".into(), json!("Color"));
    m.insert("textOpacityLabel".into(), json!("Text Opacity"));
    m.insert("outlineColorLabel".into(), json!("Outline Color"));
    m.insert("fontLabel".into(), json!("Font"));
    m.insert("backgroundColorLabel".into(), json!("Background Color"));
    m.insert("backgroundOpacityLabel".into(), json!("Background opacity"));
    m.insert("fontImportLabel".into(), json!("Import font"));
    m.insert("fontImportHint".into(), json!(""));
    m.insert("fontImportError".into(), json!(""));
    m.insert("doneLabel".into(), json!("Done"));
    m.insert("fontRemoveLabel".into(), json!("Remove {name}"));
    m.insert("subtitleFontImportFailed".into(), json!(false));
    m.insert("shadowLabel".into(), json!("Drop shadow"));
    m.insert("shadowOpacityLabel".into(), json!("Shadow opacity"));
    m.insert("shadowSizeLabel".into(), json!("Shadow size"));
    m.insert("noSubtitleLinesFoundLabel".into(), json!("No subtitle lines found"));
    m.insert("resetDefaultsLabel".into(), json!("Reset Defaults"));
    m.insert("onLabel".into(), json!("On"));
    m.insert("offLabel".into(), json!("Off"));
    m.insert("themeAccentColor".into(), json!("#2f6fed"));
    m.insert("themeAccentStrongColor".into(), json!("#3c7bff"));
    m.insert("themeOnAccentColor".into(), json!("#ffffff"));
    m.insert("themeFocusColor".into(), json!("#9ecaff"));
    m.insert("themeSelectedSurfaceColor".into(), json!("#26384f"));
    m.insert("themeSelectedSurfaceHoverColor".into(), json!("#2d4565"));
    m.insert("themeSelectedRingColor".into(), json!("rgba(47, 111, 237, .35)"));
    m.insert("themeTimelineFillColor".into(), json!("#ffffff"));
    m.insert("themeTimelineTrackColor".into(), json!("rgba(255, 255, 255, .3)"));
    m.insert("themeBufferingColor".into(), json!("#ffffff"));
    m.insert("themeBufferingTrackColor".into(), json!("rgba(255, 255, 255, .35)"));
    m.insert("themeControlForegroundColor".into(), json!("#ffffff"));
    m.insert("themeSurfaceElevatedColor".into(), json!("#16171d"));
    m.insert("themeSurfaceCardColor".into(), json!("rgba(255, 255, 255, .08)"));
    m.insert("themeSurfacePopoverColor".into(), json!("rgba(255, 255, 255, .08)"));
    m.insert("themeTextPrimaryColor".into(), json!("#ffffff"));
    m.insert("themeTextSecondaryColor".into(), json!("rgba(255, 255, 255, .72)"));
    m.insert("themeTextMutedColor".into(), json!("rgba(255, 255, 255, .60)"));
    m.insert("themeBorderDefaultColor".into(), json!("rgba(255, 255, 255, .12)"));
    m.insert("themeDangerColor".into(), json!("#e5484d"));
    m.insert("isPlaying".into(), json!(false));
    m.insert("isLoading".into(), json!(false));
    m.insert("pipLabel".into(), json!(""));
    m.insert("lockLabel".into(), json!("Lock player controls"));
    m.insert("unlockLabel".into(), json!("Unlock player controls"));
    m.insert("isInPip".into(), json!(false));
    m.insert("controlsVisible".into(), json!(true));
    m.insert("showParentalGuide".into(), json!(false));
    m.insert("showOpeningOverlay".into(), json!(false));
    m.insert("openingArtwork".into(), json!(""));
    m.insert("openingLogo".into(), json!(""));
    m.insert("openingTitle".into(), json!(""));
    m.insert("openingMessage".into(), json!(""));
    m.insert("openingProgress".into(), Value::Null);
    m.insert("skipPromptVisible".into(), json!(false));
    m.insert("skipPromptLabel".into(), json!("Skip"));
    m.insert("skipPromptStartMs".into(), json!(0i64));
    m.insert("skipPromptEndMs".into(), json!(0i64));
    m.insert("skipPromptDismissed".into(), json!(false));
    m.insert("nextEpisodeVisible".into(), json!(false));
    m.insert("nextEpisodeHeaderLabel".into(), json!("Next episode"));
    m.insert("nextEpisodeTitle".into(), json!(""));
    m.insert("nextEpisodeThumbnail".into(), json!(""));
    m.insert("nextEpisodeThumbnailBlurred".into(), json!(false));
    m.insert("nextEpisodeStatus".into(), json!(""));
    m.insert("nextEpisodeActionLabel".into(), json!("Play"));
    m.insert("nextEpisodePlayable".into(), json!(false));
    m.insert("nextEpisodeExitLabel".into(), json!(""));
    m.insert("showSubmitIntro".into(), json!(false));
    m.insert("showVideoSettings".into(), json!(false));
    m.insert("showSources".into(), json!(false));
    m.insert("showEpisodes".into(), json!(false));
    m.insert("durationMs".into(), json!(0i64));
    m.insert("positionMs".into(), json!(0i64));
    m.insert("bufferedPositionMs".into(), json!(0i64));
    m.insert("sourceIsLoading".into(), json!(false));
    m.insert("episodeStreamsVisible".into(), json!(false));
    m.insert("episodeStreamsIsLoading".into(), json!(false));
    m.insert("selectedEpisodeLabel".into(), json!(""));
    m.insert("blurUnwatchedEpisodes".into(), json!(false));
    m.insert("submitIntroSegmentType".into(), json!("intro"));
    m.insert("submitIntroContentKey".into(), json!(""));
    m.insert("submitIntroStartTime".into(), json!("00:00"));
    m.insert("submitIntroEndTime".into(), json!("00:00"));
    m.insert("isSubmitIntroSubmitting".into(), json!(false));
    m.insert("submitIntroStatusMessage".into(), json!(""));
    m.insert("showP2pConsent".into(), json!(false));
    m.insert("selectedSubtitleLanguageKey".into(), json!("__off__"));
    m.insert("selectedSubtitleOptionId".into(), json!(""));
    m.insert("isLoadingAddonSubtitles".into(), json!(false));
    m.insert("showCustomSubtitleStyleToggle".into(), json!(false));
    m.insert("customSubtitleStylingEnabled".into(), json!(false));
    m.insert("subtitleDelayMs".into(), json!(0i64));
    m.insert("hasSelectedAddonSubtitle".into(), json!(false));
    m.insert("subtitleAutoSyncCapturedPositionMs".into(), json!(-1i64));
    m.insert("subtitleAutoSyncIsLoading".into(), json!(false));
    m.insert("subtitleAutoSyncErrorMessage".into(), json!(""));
    m.insert("subtitleStyle".into(), subtitle_style_json(&crate::player_settings::SubtitleStyleState::default()));
    m.insert("closeModalsToken".into(), json!(0i64));
    m.insert("submitIntroSuccessToken".into(), json!(0i64));
    m.insert("notificationMessage".into(), json!(""));
    m.insert("notificationToken".into(), json!(0i64));
    m.insert("chapterTitleEnabled".into(), json!(true));
    m.insert("seekPreviewThumbnails".into(), json!(false));
    m.insert("chaptersLabel".into(), json!("Chapters"));
    m.insert("chaptersPanelTitle".into(), json!("Chapters"));
    m.insert("chapterRemainingTemplate".into(), json!("{time} left"));
    m.insert("autoSyncedLabel".into(), json!("Auto synced"));
    m.insert("subtitleSyncState".into(), json!(""));
    m.insert("subtitleSyncStateLabel".into(), json!(""));
    m.insert("subtitleSyncStatusTitle".into(), json!("Auto sync status"));
    m.insert("streamInfoLabel".into(), json!("Stream info"));
    m.insert("sleepTimerLabel".into(), json!("Sleep timer"));
    m.insert("sleepTimerPanelTitle".into(), json!("Sleep timer"));
    m.insert("sleepTimerOffLabel".into(), json!("Off"));
    m.insert("sleepTimer15Label".into(), json!("15 minutes"));
    m.insert("sleepTimer30Label".into(), json!("30 minutes"));
    m.insert("sleepTimer45Label".into(), json!("45 minutes"));
    m.insert("sleepTimer60Label".into(), json!("60 minutes"));
    m.insert("sleepTimer90Label".into(), json!("90 minutes"));
    m.insert("sleepTimerEndLabel".into(), json!("End of episode"));
    m.insert("sleepTimerStopAfterLabel".into(), json!("Stop after this episode"));
    m.insert("sleepTimerShortcutLabel".into(), json!("Sleep timer (Z)"));
    m.insert("sleepTimerOption".into(), json!("off"));
    m.insert("sleepTimerStopAfter".into(), json!(false));
    m.insert("sleepTimerRemainingLabel".into(), json!(""));
    m.insert("sleepTimerFading".into(), json!(false));
    m.insert("sleepTimerActive".into(), json!(false));
    m
}

/// The array fields of toControlsJson with their defaults (empty, except the fixed colour swatches).
pub fn controls_default_arrays() -> Map<String, Value> {
    let mut m = Map::new();
    for key in [
        "subtitleFonts",
        "themeAccentGradientColors",
        "parentalWarnings",
        "sourceFilters",
        "sourceItems",
        "episodeItems",
        "episodeSeasons",
        "episodeStreamFilters",
        "episodeStreamItems",
        "subtitleLanguageItems",
        "subtitleOptionItems",
        "subtitleAutoSyncCues",
    ] {
        m.insert(key.into(), json!([]));
    }
    let swatches: Vec<String> = crate::player_settings::subtitle_color_swatches().iter().map(|c| c.to_storage_hex_string()).collect();
    m.insert("subtitleColorSwatches".into(), json!(swatches));
    for key in ["badges", "chapters", "streamInfoSections"] {
        m.insert(key.into(), json!([]));
    }
    m
}

/// toControlsJson: scalars, arrays, then party (encodeDefaults).
pub fn to_controls_json(scalars: &Map<String, Value>, arrays: &Map<String, Value>, party: &PlayerControlPartyState) -> String {
    let mut all = Map::new();
    for (k, v) in scalars {
        all.insert(k.clone(), v.clone());
    }
    for (k, v) in arrays {
        all.insert(k.clone(), v.clone());
    }
    all.insert("party".into(), serde_json::to_value(party).unwrap_or(Value::Null));
    Value::Object(all).to_string()
}

/// PlayerLayout.kt formatPlaybackSpeedLabel
pub fn format_playback_speed_label(speed: f32) -> String {
    let text = format!("{speed:?}");
    let normalized = text.trim_end_matches('0').trim_end_matches('.');
    format!("{normalized}x")
}
