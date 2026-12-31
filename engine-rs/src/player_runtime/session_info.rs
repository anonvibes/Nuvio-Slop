//! Parental guide, intro submission and the Stream info panel of the headless player runtime
//! (PlayerScreenRuntimeEffects.kt / PlaybackActions.kt parental guide, `submitIntroFromPlayerControls`,
//! StreamInfoLivePolling.kt, StreamInfoOverlay.kt `rememberStreamInfoSections`).

use std::collections::HashSet;
use std::sync::{Arc, Weak};

use serde_json::{json, Value};

use crate::app::App;
use crate::core::network::status::NetworkCondition;
use crate::native::PlayerEngineController;
use crate::player_runtime::{
    build_parental_warnings, extract_parental_guide_imdb_id, extract_parental_guide_tmdb_id, playback_match_text,
    refine_playback_text, ParentalGuideLabels, ParentalWarning,
};
use crate::player_settings::{
    format_live_bitrate, format_live_decimal, format_live_fps, language_label_res_for_code, next_stream_info_live_keys,
    stream_info_live_rows,
    PlayerLiveStats, PlayerMediaInfo, StreamInfoLiveKey, StreamInfoLiveLease, StreamInfoLiveSection, StreamInfoLiveWord,
    STREAM_INFO_LIVE_POLL_INTERVAL,
};
use crate::streams::{StreamBadgeMatcher, StreamBadgeSettingsUiState};

use super::session::PlaybackSession;

/// Per-playback state of the parental guide, the intro form and the Stream info panel.
#[derive(Default)]
pub struct InfoState {
    warnings: Vec<ParentalWarning>,
    guide_shown: bool,
    media_info: PlayerMediaInfo,
    /// What the player's badges were last worked out from.
    badge_key: Option<BadgeKey>,
    live_stats: Option<PlayerLiveStats>,
    live_keys: HashSet<StreamInfoLiveKey>,
    lease: StreamInfoLiveLease,
    polling: bool,
    /// Empty means "intro".
    intro_type: String,
    intro_start: f64,
    intro_end: f64,
    submitting: bool,
}

/// Generation, audio track, controls visible and the badge settings.
type BadgeKey = (u64, i32, bool, StreamBadgeSettingsUiState);

/// PlayerBadges.kt `rememberPlayerBadges`: the badges of what the decoder is playing and of the source's names.
fn player_badges(
    settings: &StreamBadgeSettingsUiState,
    media: &PlayerMediaInfo,
    languages: &[String],
    names: &[Option<String>],
) -> Vec<Value> {
    let names: Vec<String> =
        names.iter().flatten().map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect();
    let text = refine_playback_text(&playback_match_text(media, languages), &names);
    let filters = StreamBadgeMatcher::compile(&settings.rules.for_player(&settings.player_badge_source));
    StreamBadgeMatcher::matched_player_badges(Some(text.as_str()).filter(|t| !t.trim().is_empty()), &names, &filters)
        .into_iter()
        .filter(|b| !b.image_url.trim().is_empty())
        .map(|b| {
            json!({
                "name": b.name, "imageUrl": b.image_url, "tagColor": b.tag_color,
                "tagStyle": b.tag_style, "borderColor": b.border_color,
            })
        })
        .collect()
}

/// `formatPlayerControlsSeconds`
fn format_seconds(seconds: f64) -> String {
    let total = seconds as i64;
    format!("{:02}:{:02}", total / 60, total % 60)
}

fn non_blank(value: Option<String>) -> Option<String> {
    value.filter(|v| !v.trim().is_empty())
}

impl PlaybackSession {
    /// Returns true when `kind` belongs to the parental guide, the intro form or the Stream info panel.
    pub(super) fn handle_info_control(self: &Arc<Self>, kind: &str, value: f64) -> bool {
        let seconds = if value.is_finite() && value >= 0.0 { value } else { 0.0 };
        match kind {
            "parentalGuideComplete" => self.set_control_scalar("showParentalGuide", json!(false)),
            "submitIntro" => self.set_control_scalar("submitIntroStatusMessage", json!("")),
            "submitIntroSegment" => {
                let segment = match value as i64 {
                    1 => "recap",
                    2 => "outro",
                    _ => "intro",
                };
                self.info.lock().intro_type = segment.to_string();
                self.set_control_scalar("submitIntroSegmentType", json!(segment));
                self.set_control_scalar("submitIntroStatusMessage", json!(""));
            }
            "submitIntroStart" => {
                self.info.lock().intro_start = seconds;
                self.set_control_scalar("submitIntroStartTime", json!(format_seconds(seconds)));
                self.set_control_scalar("submitIntroStatusMessage", json!(""));
            }
            "submitIntroEnd" => {
                self.info.lock().intro_end = seconds;
                self.set_control_scalar("submitIntroEndTime", json!(format_seconds(seconds)));
                self.set_control_scalar("submitIntroStatusMessage", json!(""));
            }
            "submitIntroCommit" => self.submit_intro(),
            "streamInfo" => {
                self.refresh_stream_info();
                self.renew_stream_info_live();
            }
            "streamInfoAlive" => self.renew_stream_info_live(),
            "streamInfoClosed" => self.info.lock().lease.end(),
            _ => return false,
        }
        self.push_controls_now();
        true
    }

    /// Run when the source changes: what was read about the old file is forgotten.
    pub(super) fn reset_info_state(&self) {
        {
            let mut info = self.info.lock();
            info.media_info = PlayerMediaInfo::default();
            info.badge_key = None;
            info.live_stats = None;
            info.live_keys.clear();
        }
        self.set_control_array("streamInfoSections", json!([]));
        self.set_control_array("badges", json!([]));
        self.publish_submit_intro_fields();
    }

    /// `activeSubmitIntroImdbId`
    fn submit_intro_imdb_id(&self) -> Option<String> {
        let starts_tt = |id: &&str| id.starts_with("tt");
        let video_id = self.active().video_id;
        video_id
            .split(':')
            .next()
            .filter(starts_tt)
            .map(str::to_string)
            .or_else(|| Some(self.args.parent_meta_id.as_str()).filter(starts_tt).map(str::to_string))
            .or_else(|| {
                let app = self.app()?;
                let meta = app
                    .content
                    .meta_details_repository
                    .peek(&self.args.parent_meta_type, &self.args.parent_meta_id)?;
                Some(meta.id).filter(|id| id.starts_with("tt"))
            })
    }

    pub(super) fn publish_submit_intro_fields(&self) {
        let Some(app) = self.app() else { return };
        let settings = app.player_settings.player_settings_repository.ui_state.value();
        let imdb_id = self.submit_intro_imdb_id();
        let show = self.is_series()
            && settings.intro_submit_enabled
            && !settings.intro_db_api_key.trim().is_empty()
            && imdb_id.is_some();
        let active = self.active();
        let number = |value: Option<i32>| value.map(|v| v.to_string()).unwrap_or_else(|| "null".to_string());
        let content_key = imdb_id
            .map(|id| format!("{id}:{}:{}", number(active.season), number(active.episode)))
            .unwrap_or_default();
        self.set_control_scalar("showSubmitIntro", json!(show));
        self.set_control_scalar("submitIntroContentKey", json!(content_key));
    }

    /// `submitIntroFromPlayerControls`
    fn submit_intro(self: &Arc<Self>) {
        let Some(app) = self.app() else { return };
        let active = self.active();
        let imdb_id = self.submit_intro_imdb_id();
        let (start, end, segment) = {
            let info = self.info.lock();
            if info.submitting {
                return;
            }
            let segment = if info.intro_type.is_empty() { "intro".to_string() } else { info.intro_type.clone() };
            (info.intro_start, info.intro_end, segment)
        };
        let (Some(imdb_id), Some(season), Some(episode), true) = (imdb_id, active.season, active.episode, end > start) else {
            self.set_control_scalar("submitIntroStatusMessage", json!("Check the start and end times."));
            return;
        };
        self.info.lock().submitting = true;
        self.set_control_scalar("isSubmitIntroSubmitting", json!(true));
        self.set_control_scalar("submitIntroStatusMessage", json!(""));
        let weak = Arc::downgrade(self);
        self.spawn_session_task(async move {
            let sent = app
                .player_runtime
                .skip_intro_repository
                .submit_intro(&imdb_id, season, episode, start, end, &segment)
                .await;
            let Some(me) = weak.upgrade() else { return };
            me.info.lock().submitting = false;
            me.set_control_scalar("isSubmitIntroSubmitting", json!(false));
            if sent {
                {
                    let mut info = me.info.lock();
                    info.intro_start = 0.0;
                    info.intro_end = 0.0;
                    info.intro_type.clear();
                }
                me.set_control_scalar("submitIntroStartTime", json!("00:00"));
                me.set_control_scalar("submitIntroEndTime", json!("00:00"));
                me.set_control_scalar("submitIntroSegmentType", json!("intro"));
                me.set_control_scalar("submitIntroStatusMessage", json!(""));
                me.bump_token("closeModalsToken");
                me.bump_token("submitIntroSuccessToken");
            } else {
                me.set_control_scalar("submitIntroStatusMessage", json!("Unable to submit timestamps."));
            }
            me.push_controls_now();
        });
    }

    /// Reads the title's parental guide once, when the setting asks for it.
    pub(super) fn start_parental_guide_lookup(self: &Arc<Self>) {
        let Some(app) = self.app() else { return };
        if !app.player_settings.player_settings_repository.ui_state.value().show_parental_guide
            || !self.info.lock().warnings.is_empty()
            || app.core.network_status.ui_state.value().condition != NetworkCondition::Online
        {
            return;
        }
        let weak = Arc::downgrade(self);
        let video_id = self.active().video_id;
        let parent_id = self.args.parent_meta_id.clone();
        let parent_type = self.args.parent_meta_type.clone();
        let content_type = self.content_type();
        self.spawn_item_task(async move { load_parental_guide(weak, app, video_id, parent_id, parent_type, content_type).await });
    }

    /// The snapshot tick: the guide shows once, when playback starts.
    pub(super) fn tick_info(&self, is_playing: bool) {
        if !is_playing {
            return;
        }
        {
            let info = self.info.lock();
            if info.guide_shown || info.warnings.is_empty() {
                return;
            }
        }
        let Some(app) = self.app() else { return };
        if !app.player_settings.player_settings_repository.ui_state.value().show_parental_guide {
            return;
        }
        let warnings: Vec<Value> = {
            let mut info = self.info.lock();
            info.guide_shown = true;
            info.warnings.iter().map(|w| json!({ "label": w.label, "severity": w.severity })).collect()
        };
        self.set_control_array("parentalWarnings", json!(warnings));
        self.set_control_scalar("showParentalGuide", json!(true));
    }

    /// The snapshot tick: the badges are worked out again when what they are read from changes.
    pub(super) fn tick_badges(self: &Arc<Self>) {
        let Some(app) = self.app() else { return };
        // The decoder has nothing to say until the file has loaded.
        if self.snapshot().is_loading {
            self.info.lock().badge_key = None;
            return;
        }
        let repository = &app.streams.stream_badge_settings_repository;
        repository.ensure_loaded();
        let audio_index = self.selected_track_summary().0.map_or(-1, |a| a.index);
        let generation = self.generation();
        let controls_visible = self.controls_visible();
        let settings = {
            let mut info = self.info.lock();
            let settings = repository.ui_state.with(|s| {
                let same = info.badge_key.as_ref().is_some_and(|k| {
                    (k.0, k.1, k.2) == (generation, audio_index, controls_visible) && k.3 == *s
                });
                (!same).then(|| s.clone())
            });
            let Some(settings) = settings else { return };
            info.badge_key = Some((generation, audio_index, controls_visible, settings.clone()));
            settings
        };
        if !settings.show_in_player {
            self.set_control_array("badges", json!([]));
            return;
        }
        let Some(engine) = self.engine() else {
            self.info.lock().badge_key = None;
            return;
        };
        let weak = Arc::downgrade(self);
        self.spawn_item_task(async move {
            let media = engine.get_media_info().await;
            let Some(me) = weak.upgrade() else { return };
            if me.generation() != generation {
                return;
            }
            let language = me.selected_track_summary().0.and_then(|a| a.language);
            let label = language_label_res_for_code(language.as_deref()).map(str::to_string);
            let languages: Vec<String> = language.into_iter().chain(label).collect();
            let active = me.active();
            let badges = player_badges(&settings, &media, &languages, &[active.filename, active.stream_title]);
            me.set_control_array("badges", json!(badges));
            me.push_controls_now();
        });
    }

    /// `refreshStreamInfo`
    fn refresh_stream_info(self: &Arc<Self>) {
        self.refresh_tracks();
        self.publish_stream_info();
        let Some(engine) = self.engine() else { return };
        let generation = self.generation();
        let weak = Arc::downgrade(self);
        self.spawn_item_task(async move {
            let media_info = engine.get_media_info().await;
            let Some(me) = weak.upgrade() else { return };
            if me.generation() != generation {
                return;
            }
            me.info.lock().media_info = media_info;
            me.publish_stream_info();
            me.push_controls_now();
        });
    }

    /// Polls the live values only while the controls page keeps saying the panel is open.
    fn renew_stream_info_live(self: &Arc<Self>) {
        {
            let mut info = self.info.lock();
            info.lease.renew();
            if std::mem::replace(&mut info.polling, true) {
                return;
            }
        }
        let weak = Arc::downgrade(self);
        self.spawn_session_task(poll_live_stats(weak));
    }

    /// The panel's sections.
    fn publish_stream_info(&self) {
        let Some(app) = self.app() else { return };
        let (media, live, keys) = {
            let info = self.info.lock();
            (info.media_info.clone(), info.live_stats.clone(), info.live_keys.clone())
        };
        let (audio_track, subtitle_track, addon_subtitle) = self.selected_track_summary();
        let active = self.active();

        let section = |title: &str, items: Vec<Value>| {
            json!({ "title": title, "logo": "", "name": "", "subtitle": "", "description": "", "items": items })
        };
        let item = |label: &str, value: String| json!({ "label": label, "value": value });

        let rows = live.as_ref().map(|stats| stream_info_live_rows(stats, &keys)).unwrap_or_default();
        let live_items = |wanted: StreamInfoLiveSection| -> Vec<Value> {
            rows.iter()
                .filter(|row| row.key.section() == wanted)
                .map(|row| {
                    let value = match row.word {
                        Some(StreamInfoLiveWord::LevelsLimited) => "Limited".to_string(),
                        Some(StreamInfoLiveWord::LevelsFull) => "Full".to_string(),
                        None => row.value.clone(),
                    };
                    item(live_label(row.key), value)
                })
                .collect()
        };

        let mut sections = Vec::new();

        let provider = active.provider_name.clone().unwrap_or_default();
        let logo = active.stream.as_ref().and_then(|s| s.addon_logo.clone()).unwrap_or_default();
        let stream_name = active.stream_title.clone().unwrap_or_default();
        let subtitle = if !stream_name.trim().is_empty() && stream_name != provider { stream_name } else { String::new() };
        let description = non_blank(active.stream_subtitle.clone()).map(|d| d.replace('\n', " · ")).unwrap_or_default();
        let mut source_items = Vec::new();
        if let Some(session) = app.servers.server_playback.session(Some(active.url.as_str())) {
            let method = crate::servers::server_messages::label(session.play_method);
            let reasons = session
                .transcode_reasons
                .iter()
                .map(|r| crate::servers::server_messages::readable_transcode_reason(r))
                .collect::<Vec<_>>()
                .join(", ");
            let summary = if reasons.is_empty() { method.to_string() } else { format!("{method} · {reasons}") };
            source_items.push(item("Server", summary));
        }
        sections.push(json!({
            "title": "SOURCE", "logo": logo, "name": provider, "subtitle": subtitle,
            "description": description, "items": source_items,
        }));

        let live_video = live_items(StreamInfoLiveSection::Video);
        if media.video_codec.is_some() || media.video_width.is_some() || media.video_frame_rate.is_some() || !live_video.is_empty() {
            let mut items = Vec::new();
            if let Some(codec) = &media.video_codec {
                items.push(item("Codec", codec.clone()));
            }
            if let (Some(width), Some(height)) = (media.video_width, media.video_height) {
                items.push(item("Resolution", format_resolution(width, height)));
            }
            let frame_rate = live
                .as_ref()
                .and_then(|s| s.container_fps)
                .map(format_live_fps)
                .or_else(|| media.video_frame_rate.map(|fps| format!("{} fps", format_live_decimal(fps as f64, 3))));
            if let Some(frame_rate) = frame_rate {
                items.push(item("Frame Rate", frame_rate));
            }
            let bitrate = live
                .as_ref()
                .and_then(|s| s.video_bitrate)
                .map(format_live_bitrate)
                .or_else(|| media.video_bitrate.map(|b| format_live_bitrate(b as i64)));
            if let Some(bitrate) = bitrate {
                items.push(item("Bitrate", bitrate));
            }
            if let Some(decoder) = live.as_ref().and_then(|s| s.hwdec_current.as_deref()) {
                let label = if decoder.eq_ignore_ascii_case("no") {
                    "Software (CPU)".to_string()
                } else {
                    format!("Hardware ({decoder})")
                };
                items.push(item("Decoder", label));
            }
            items.extend(live_video);
            sections.push(section("VIDEO", items));
        }

        let live_audio = live_items(StreamInfoLiveSection::Audio);
        let audio_language = audio_track.as_ref().and_then(|t| non_blank(t.language.clone()));
        if media.audio_codec.is_some() || media.audio_channels.is_some() || audio_language.is_some() || !live_audio.is_empty() {
            let mut items = Vec::new();
            if let Some(codec) = &media.audio_codec {
                items.push(item("Codec", codec.clone()));
            }
            if let Some(channels) = media.audio_channels {
                items.push(item("Channels", format_channel_layout(channels)));
            }
            if let Some(rate) = media.audio_sample_rate {
                items.push(item("Sample Rate", format!("{} kHz", format_live_decimal(rate as f64 / 1000.0, 1))));
            }
            if let Some(language) = &audio_language {
                items.push(item("Language", crate::player_settings::language_label_for_code(Some(language))));
            }
            items.extend(live_audio);
            sections.push(section("AUDIO", items));
        }

        if addon_subtitle.is_some() || subtitle_track.is_some() {
            let mut items = Vec::new();
            let name = addon_subtitle.as_ref().map(|s| s.display.clone()).or_else(|| {
                subtitle_track.as_ref().map(|t| {
                    crate::player_settings::localized_track_display_name(Some(t.label.as_str()), t.language.as_deref(), t.index)
                })
            });
            if let Some(name) = name {
                items.push(item("Name", name));
            }
            let language = non_blank(
                addon_subtitle
                    .as_ref()
                    .map(|s| s.language.clone())
                    .or_else(|| subtitle_track.as_ref().and_then(|t| t.language.clone())),
            );
            if let Some(language) = language {
                items.push(item("Language", crate::player_settings::language_label_for_code(Some(&language))));
            }
            let origin = if addon_subtitle.is_some() { "Addon" } else { "Embedded" };
            items.push(item("Source", origin.to_string()));
            sections.push(section("SUBTITLE", items));
        }

        let network = live_items(StreamInfoLiveSection::Network);
        if !network.is_empty() {
            sections.push(section("NETWORK", network));
        }
        let file = live_items(StreamInfoLiveSection::File);
        if !file.is_empty() {
            sections.push(section("FILE", file));
        }
        self.set_control_array("streamInfoSections", json!(sections));
    }
}

async fn poll_live_stats(session: Weak<PlaybackSession>) {
    loop {
        let Some(me) = session.upgrade() else { return };
        {
            let mut info = me.info.lock();
            if !info.lease.is_held() {
                info.polling = false;
                return;
            }
        }
        let engine = me.engine();
        let generation = me.generation();
        drop(me);
        if let Some(engine) = engine {
            // None: nothing could be read now (minimised, no player); the last values stay.
            if let Some(stats) = engine.get_live_stats().await {
                let Some(me) = session.upgrade() else { return };
                if me.generation() == generation {
                    {
                        let mut info = me.info.lock();
                        let stats = stats.keeping_last_known(info.live_stats.as_ref());
                        info.live_keys = next_stream_info_live_keys(&stats, &info.live_keys);
                        info.live_stats = Some(stats);
                    }
                    me.publish_stream_info();
                    me.push_controls_now();
                }
            }
        }
        tokio::time::sleep(STREAM_INFO_LIVE_POLL_INTERVAL).await;
    }
}

async fn load_parental_guide(
    session: Weak<PlaybackSession>,
    app: Arc<App>,
    video_id: String,
    parent_id: String,
    parent_type: String,
    content_type: String,
) {
    let candidates = [parent_id.as_str(), video_id.as_str()];
    // `resolveParentalGuideImdbId`: the ids, then the add-on's meta, then TMDB.
    let mut imdb_id = candidates.iter().find_map(|c| extract_parental_guide_imdb_id(Some(c)));
    if imdb_id.is_none() {
        imdb_id = app
            .content
            .meta_details_repository
            .peek(&parent_type, &parent_id)
            .filter(|meta| meta.id == parent_id)
            .and_then(|meta| meta.imdb_id)
            .filter(|id| id.starts_with("tt"));
    }
    if imdb_id.is_none() {
        if let Some(tmdb_id) = candidates.iter().find_map(|c| extract_parental_guide_tmdb_id(Some(c))) {
            imdb_id = app.metadata.tmdb_service.tmdb_to_imdb(tmdb_id, &content_type).await;
        }
    }
    let Some(imdb_id) = imdb_id else { return };
    let Some(guide) = app.player_runtime.parental_guide_repository.get_parental_guide(&imdb_id).await else { return };
    let labels = ParentalGuideLabels {
        nudity: "Nudity".to_string(),
        violence: "Violence".to_string(),
        profanity: "Profanity".to_string(),
        alcohol: "Alcohol/Drugs".to_string(),
        frightening: "Frightening".to_string(),
        severe: "Severe".to_string(),
        moderate: "Moderate".to_string(),
        mild: "Mild".to_string(),
    };
    let warnings = build_parental_warnings(&guide, &labels);
    let Some(me) = session.upgrade() else { return };
    me.info.lock().warnings = warnings;
    let is_playing = me.snapshot().is_playing;
    me.tick_info(is_playing);
    me.push_controls_now();
}

fn format_resolution(width: i32, height: i32) -> String {
    let label = match width.max(height) {
        d if d >= 3600 => "4K".to_string(),
        d if d >= 2400 => "1440p".to_string(),
        d if d >= 1800 => "1080p".to_string(),
        d if d >= 1200 => "720p".to_string(),
        d if d >= 800 => "480p".to_string(),
        _ => format!("{}p", width.min(height)),
    };
    format!("{width} × {height} ({label})")
}

fn format_channel_layout(channels: i32) -> String {
    match channels {
        1 => "Mono".to_string(),
        2 => "Stereo".to_string(),
        6 => "5.1".to_string(),
        8 => "7.1".to_string(),
        _ => format!("{channels}ch"),
    }
}

fn live_label(key: StreamInfoLiveKey) -> &'static str {
    use StreamInfoLiveKey as K;
    match key {
        K::OutputFrameRate => "Output Frame Rate",
        K::DisplayRefresh => "Display Refresh",
        K::Renderer => "Renderer",
        K::PixelFormat => "Pixel Format",
        K::Colour => "Color",
        K::ColourRange => "Color Range",
        K::OutputColour => "Output Color",
        K::MasteringLuminance => "Mastering Luminance",
        K::ContentLight => "MaxCLL / MaxFALL",
        K::SignalPeak => "Signal Peak",
        K::DecoderDrops => "Decoder Drops",
        K::OutputDrops => "Output Drops",
        K::DelayedFrames => "Delayed Frames",
        K::AvSync => "A/V Sync",
        K::AudioBitrate => "Bitrate",
        K::AudioOutput => "Output",
        K::AudioOutputFormat => "Output Format",
        K::BufferAhead => "Buffer Ahead",
        K::CacheSize => "Cache Size",
        K::DownloadSpeed => "Download Speed",
        K::Container => "Container",
        K::FileSize => "File Size",
        K::Chapter => "Chapter",
    }
}

#[cfg(test)]
mod tests {
    //! The parental guide case of PlayerScreenRuntimeStateTest.kt.
    use super::*;
    use crate::player_runtime::session::PlaybackArgs;

    #[tokio::test]
    async fn the_parental_guide_does_not_reveal_the_controls() {
        let app = crate::testing::test_app(None);
        let session = PlaybackSession::new(&app, PlaybackArgs::default());
        session.info.lock().warnings =
            vec![ParentalWarning { label: "Violence".to_string(), severity: "Mild".to_string() }];
        session.tick_info(true);
        assert_eq!(session.control_scalar("showParentalGuide"), Some(json!(true)));
        assert!(!session.controls_visible());
    }

    #[test]
    fn player_badges_come_from_the_source_name() {
        use crate::streams::{StreamBadgeFilter, StreamBadgeImport, StreamBadgeRules};
        let filter = StreamBadgeFilter {
            name: "Atmos".to_string(),
            pattern: "(?i)atmos".to_string(),
            image_url: "https://example.com/atmos.png".to_string(),
            is_enabled: true,
            ..Default::default()
        };
        let import = StreamBadgeImport {
            source_url: "https://example.com/badges.json".to_string(),
            filters: vec![filter],
            groups: Vec::new(),
            is_active: true,
        };
        let settings = StreamBadgeSettingsUiState {
            rules: StreamBadgeRules { imports: vec![import] },
            ..Default::default()
        };
        let names = [Some("Movie.Atmos.mkv".to_string()), None];
        let badges = player_badges(&settings, &PlayerMediaInfo::default(), &[], &names);
        assert_eq!(badges.len(), 1);
        assert_eq!(badges[0]["imageUrl"], "https://example.com/atmos.png");
    }
}
