//! App presence, now-playing metadata, display sleep and picture-in-picture of the headless player
//! runtime (the presence effect of PlayerScreenRuntimeUi.kt, `EnterImmersivePlayerMode`,
//! DesktopPlayerPictureInPicture.kt).

use std::sync::Arc;

use crate::app::App;
use crate::native::PlayerEngineController;
use crate::social::PresenceSnapshot;

use super::session::PlaybackSession;

impl PlaybackSession {
    /// Publishes what is playing when the title, episode or play state changes.
    pub(super) fn tick_presence(&self, is_playing: bool) {
        let Some(app) = self.app() else { return };
        let active = self.active();
        let episode_label = match (active.season, active.episode) {
            (Some(season), Some(episode)) => {
                let base = format!("S{season}E{episode}");
                Some(match active.episode_title.as_deref().filter(|t| !t.trim().is_empty()) {
                    Some(title) => format!("{base} - {title}"),
                    None => base,
                })
            }
            _ => None,
        };
        let unchanged = app.social.app_presence_state.current.with(|current| {
            matches!(
                current,
                Some(PresenceSnapshot::Player { title, episode_label: label, is_playing: playing, .. })
                    if *title == self.args.title && *label == episode_label && *playing == is_playing
            )
        });
        if unchanged {
            return;
        }
        if let Some(player) = self.player() {
            player.set_now_playing_metadata(
                &self.args.title,
                episode_label.as_deref().unwrap_or_default(),
                self.args.poster.as_deref().unwrap_or_default(),
            );
        }
        let snapshot = self.snapshot();
        app.social.app_presence_state.publish(Some(PresenceSnapshot::Player {
            title: self.args.title.clone(),
            episode_label,
            poster_url: self.args.poster.clone(),
            is_playing,
            position_ms: snapshot.position_ms,
            duration_ms: snapshot.duration_ms,
        }));
    }

    /// The display stays awake while the video plays or loads.
    pub(super) fn update_display_sleep(&self, app: &Arc<App>) {
        let snapshot = self.snapshot();
        let awake = self.error_message().is_none()
            && (snapshot.is_playing || (self.should_play_now() && snapshot.is_loading));
        if app.native.set_display_sleep_inhibited(awake).is_err() {
            crate::core::log::line("PlayerRuntime", "could not change the display sleep setting");
        }
    }

    pub(super) fn clear_presence(&self, app: &Arc<App>) {
        app.social.app_presence_state.publish(None);
        let _ = app.native.set_display_sleep_inhibited(false);
    }

    /// `togglePlayerPictureInPicture`
    pub(super) fn toggle_picture_in_picture(self: &Arc<Self>) {
        let Some(player) = self.player() else { return };
        if player.is_picture_in_picture_active() {
            player.close_picture_in_picture();
            self.push_controls_now();
            return;
        }
        // The window takes the video's shape, which the player is asked for first.
        let engine = self.engine();
        let weak = Arc::downgrade(self);
        self.spawn_item_task(async move {
            let size = match engine {
                Some(engine) => {
                    let media = engine.get_media_info().await;
                    media.video_width.zip(media.video_height)
                }
                None => None,
            };
            let aspect = match size {
                Some((width, height)) if width > 0 && height > 0 => width as f32 / height as f32,
                _ => 16.0 / 9.0,
            };
            if !player.enter_picture_in_picture("Nuvio • Picture-in-Picture", aspect) {
                crate::core::log::line("PlayerRuntime", "picture-in-picture could not be opened");
            }
            if let Some(me) = weak.upgrade() {
                me.push_controls_now();
            }
        });
    }
}
