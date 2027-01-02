//! Port of features/simkl/SimklRewatchConsentRepository.kt: what the user said about recording
//! rewatches, asked before the playback. The screens ask before they call `playback.start`, so
//! nothing here waits for the answer. Answers are per series and live only as long as the app.
use std::collections::HashSet;

use parking_lot::Mutex;

use crate::tracking::tracking_media::TrackingMediaReference;

#[derive(Default)]
struct Answers {
    question: Option<TrackingMediaReference>,
    granted: HashSet<String>,
    declined: HashSet<String>,
    dismissed: HashSet<String>,
}

#[derive(Default)]
pub struct SimklRewatchConsentRepository(Mutex<Answers>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimklRewatchAnswer {
    Yes,
    No,
    Dismiss,
}

/// An answer is about the series, whatever episode the question was raised for.
fn series_key(media: &TrackingMediaReference) -> String {
    TrackingMediaReference { episode: None, ..media.clone() }.stable_key()
}

impl SimklRewatchConsentRepository {
    /// Opens the question unless the series was already answered. True when it should be shown.
    pub fn ask(&self, media: &TrackingMediaReference) -> bool {
        let key = series_key(media);
        let mut answers = self.0.lock();
        if answers.granted.contains(&key) || answers.declined.contains(&key) || answers.dismissed.contains(&key) {
            return false;
        }
        answers.question = Some(media.clone());
        true
    }

    pub fn answer(&self, answer: SimklRewatchAnswer) {
        let mut answers = self.0.lock();
        let Some(key) = answers.question.take().map(|m| series_key(&m)) else { return };
        match answer {
            SimklRewatchAnswer::Yes => answers.granted.insert(key),
            SimklRewatchAnswer::No => answers.declined.insert(key),
            // Only for the playback that raised it: cleared when that playback stops.
            SimklRewatchAnswer::Dismiss => answers.dismissed.insert(key),
        };
    }

    pub fn clear_dismissal(&self, media: &TrackingMediaReference) {
        self.0.lock().dismissed.remove(&series_key(media));
    }

    pub fn granted_for(&self, media: &TrackingMediaReference) -> bool {
        self.0.lock().granted.contains(&series_key(media))
    }

    /// The account runs this series now, so the yes has done its job.
    pub fn release_grant(&self, media: &TrackingMediaReference) {
        self.0.lock().granted.remove(&series_key(media));
    }

    pub fn clear(&self) {
        *self.0.lock() = Answers::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tracking::tracking_media::{TrackingEpisode, TrackingExternalIds, TrackingMediaKind};

    fn episode(number: i32) -> TrackingMediaReference {
        TrackingMediaReference {
            kind: TrackingMediaKind::Show,
            title: Some("Dark".into()),
            year: Some(2017),
            ids: TrackingExternalIds { imdb: Some("tt5753856".into()), ..Default::default() },
            episode: Some(TrackingEpisode {
                season: Some(1),
                number,
                title: None,
                tmdb_id: None,
                tvdb_id: None,
                uses_tvdb_season_mapping: false,
            }),
            catalog: None,
            poster_url: None,
        }
    }

    #[test]
    fn an_answer_stands_for_the_series() {
        let consent = SimklRewatchConsentRepository::default();
        assert!(consent.ask(&episode(1)));
        consent.answer(SimklRewatchAnswer::Yes);
        assert!(consent.granted_for(&episode(2)));
        assert!(!consent.ask(&episode(2)));
        consent.release_grant(&episode(3));
        assert!(consent.ask(&episode(3)));
        consent.answer(SimklRewatchAnswer::No);
        assert!(!consent.ask(&episode(4)) && !consent.granted_for(&episode(4)));
    }

    #[test]
    fn a_dismissal_lasts_until_the_playback_stops() {
        let consent = SimklRewatchConsentRepository::default();
        assert!(consent.ask(&episode(1)));
        consent.answer(SimklRewatchAnswer::Dismiss);
        assert!(!consent.ask(&episode(1)));
        consent.clear_dismissal(&episode(1));
        assert!(consent.ask(&episode(1)));
        consent.clear();
        consent.answer(SimklRewatchAnswer::Yes);
        assert!(!consent.granted_for(&episode(1)));
    }
}
