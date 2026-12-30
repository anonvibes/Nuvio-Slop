//! Kotlin `AutomaticSubtitleSync.kt` (`object AutomaticSubtitleSync` -> `app.subsync_auto.automatic_subtitle_sync`).
//!
//! A cheap fixed-scale delay-only check comes first; if one constant offset is strong and stable it is
//! validated structurally and applied as one shift. Otherwise the whole-film affine transform is
//! discovered and the cue/group DP retimes the subtitle (both in `auto_sync_timeline_retime.rs`).
//!
//! Kotlin's child coroutines are tokio tasks held in `JoinSet`s, so dropping the search (aborting its
//! task) cancels the downloads; CPU work on the blocking pool watches a cancel flag instead.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use parking_lot::Mutex;
use tokio::sync::Semaphore;
use tokio::task::{AbortHandle, JoinSet};

use crate::core::Core;
use crate::player_settings::{SubtitleLanguageMatching, SubtitleSyncCue};
use crate::subsync_load::{AutoSyncLruCache, AutoSyncSubtitleCueParser, AutoSyncTrackFlags, IndexedEmbeddedTimeline};

use super::auto_sync_delay_preflight::{
    Evidence as PreflightEvidenceEntry, Match as PreflightMatch, Result as PreflightResult,
};
use super::auto_sync_reference_consistency::Reference as ConsistencyReference;
use super::{
    prefer_tighter_fit_on_disagreement, AutoSyncDelayPreflight, AutoSyncNoFitTracker, AutoSyncReferenceConsistency,
    AutoSyncSdhCueFilter, AutoSyncSubtitleCandidate, AutoSyncTimelineRetimeResult, AutoSyncTimelineRetimer,
    PreparedActivity,
};

const MIN_SELECTED_CUES: usize = 1;
const MAX_PARALLEL_ALTERNATIVE_DOWNLOADS: usize = 6;
const MAX_PARALLEL_ALTERNATIVE_PARSES: usize = 2;
const MAX_PARALLEL_ALTERNATIVE_MATCHES: usize = 2;
const EXCEPTIONAL_MATCH_QUALITY: f64 = 0.95;
const EXCEPTIONAL_MATCH_TARGET_COVERAGE: f64 = 0.99;
const EXCEPTIONAL_MATCH_REFERENCE_COVERAGE: f64 = 0.97;
const EXCEPTIONAL_MATCH_SIMPLE_RATIO: f64 = 0.98;
const REFERENCE_SEARCH_CHECKPOINT: usize = 2;
const STRONG_CHECKPOINT_QUALITY: f64 = 0.92;
const STRONG_CHECKPOINT_TARGET_COVERAGE: f64 = 0.98;
const STRONG_CHECKPOINT_REFERENCE_COVERAGE: f64 = 0.90;
const PASSIVE_CHECKPOINT_QUALITY: f64 = 0.88;
const PASSIVE_CHECKPOINT_TARGET_COVERAGE: f64 = 0.96;
const PASSIVE_CHECKPOINT_REFERENCE_COVERAGE: f64 = 0.85;
const ASYMMETRIC_CHECKPOINT_QUALITY: f64 = 0.94;
const ASYMMETRIC_CHECKPOINT_TARGET_COVERAGE: f64 = 0.995;
const ASYMMETRIC_CHECKPOINT_REFERENCE_COVERAGE: f64 = 0.84;
const ASYMMETRIC_CHECKPOINT_SIMPLE_RATIO: f64 = 0.97;
const ASYMMETRIC_CHECKPOINT_MAX_GROUP_COST: f64 = 0.20;
const ASYMMETRIC_CHECKPOINT_MIN_REFERENCE_RATIO: f64 = 1.15;
const ASYMMETRIC_CHECKPOINT_MAX_TARGET_SKIP_RUN: i32 = 2;

// Scheduling-only reference pre-ranker. It never accepts or rejects a match.
const CHEAP_REFERENCE_SAMPLE_CUES: usize = 24;
const CHEAP_TARGET_SAMPLE_CUES: usize = 32;
const CHEAP_REFERENCE_OFFSET_CANDIDATES: usize = 4;
const CHEAP_REFERENCE_MATCH_TOLERANCE_MS: i64 = 1_800;
const MAX_UNMATCHED_PREFLIGHT_REFERENCES: i32 = 4;

const FALLBACK_CANDIDATE_POLL_MS: u64 = 250;
const FALLBACK_CANDIDATE_WAIT_MS: u64 = 10_000;

const MIN_FULL_DIALOGUE_CUES: usize = 8;
const MIN_FULL_DIALOGUE_CLASSIFICATION_SPAN_MS: i64 = 30_000;
const MIN_FULL_DIALOGUE_DENSITY_PER_MINUTE: f64 = 2.0;
const MIN_LOW_DENSITY_DIALOGUE_CUES: usize = 20;
const MIN_LOW_DENSITY_DENSITY_PER_MINUTE: f64 = 0.4;
const MIN_INDEXED_REFERENCE_SPAN_MS: i64 = 45_000;

const HTTP_429_RETRY_DELAY_MS: u64 = 900;
const SUBTITLE_DOWNLOAD_TIMEOUT_MS: u64 = 15_000;
const MAX_SUBTITLE_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const MAX_PARSED_SUBTITLE_CACHE_ENTRIES: usize = 8;
const MAX_PREPARED_INDEXED_ENTRIES: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AutoSyncAnalysisOutcome {
    SubtitleUnavailable,
    NoSubtitleTracks,
    NoUsableReference,
    /// The selected subtitle clearly fits none of the video's references.
    NoFit,
    /// No confident match, but nothing shows that the selected subtitle does not fit.
    Inconclusive,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AutoSyncResolvedTimeline {
    pub subtitle_url: String,
    pub subtitle_headers: HashMap<String, String>,
    pub subtitle_body: Option<String>,
    pub timeline: AutoSyncTimelineRetimeResult,
}

/// Kotlin defaults: label None, selection_flags 0, role_flags 0, generation 0, estimated_end_starts_ms empty.
#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceTrack {
    pub key: String,
    pub language: Option<String>,
    pub cues: Vec<SubtitleSyncCue>,
    pub label: Option<String>,
    pub selection_flags: i32,
    pub role_flags: i32,
    pub generation: i64,
    pub estimated_end_starts_ms: HashSet<i64>,
}

pub type AlternativeSubtitlesProvider = Arc<dyn Fn() -> Vec<AutoSyncSubtitleCandidate> + Send + Sync>;
pub type AnalysisOutcomeListener = Arc<dyn Fn(AutoSyncAnalysisOutcome) + Send + Sync>;

type ActivityCache = Arc<Mutex<HashMap<String, Option<Arc<PreparedActivity>>>>>;
type ParsedSubtitleCacheKey = (String, Vec<(String, String)>);

struct LoadedSubtitle {
    cues: Vec<SubtitleSyncCue>,
    raw_body: String,
}

struct PreparedIndexedReferences {
    reference_tracks: Vec<Arc<ReferenceTrack>>,
    forced_fallback_tracks: Vec<Arc<ReferenceTrack>>,
    activity_cache: ActivityCache,
}

struct Inner {
    core: Arc<Core>,
    parsed_subtitle_cache: Mutex<AutoSyncLruCache<ParsedSubtitleCacheKey, Arc<LoadedSubtitle>>>,
    /// Held while preparing, so a second caller waits for the first one's result. Newest last.
    prepared_indexed: tokio::sync::Mutex<Vec<(IndexedEmbeddedTimeline, Arc<PreparedIndexedReferences>)>>,
}

pub struct AutomaticSubtitleSync {
    inner: Arc<Inner>,
}

/// Kotlin `preparedReferenceActivity` (the cache is passed `&mut`, so the Kotlin lock is implied).
pub(crate) fn prepared_reference_activity_impl(
    track: &ReferenceTrack,
    cache: &mut HashMap<String, Option<Arc<PreparedActivity>>>,
) -> Option<Arc<PreparedActivity>> {
    if let Some(hit) = cache.get(&track.key) {
        return hit.clone();
    }
    let built = AutoSyncTimelineRetimer::prepare_unit_activity(&track.cues).map(Arc::new);
    cache.insert(track.key.clone(), built.clone());
    built
}

pub(crate) fn is_sdh_reference_track_impl(track: &ReferenceTrack) -> bool {
    if (track.role_flags & AutoSyncTrackFlags::ROLE_FLAG_DESCRIBES_MUSIC_AND_SOUND) != 0 {
        return true;
    }
    let label = track.label.clone().unwrap_or_default().to_lowercase();
    label.contains("sdh")
        || label.contains("shd")
        || label.contains("hoh")
        || label.contains("hearing impaired")
        || label.contains("hearing-impaired")
        || label.contains("closed caption")
}

pub(crate) fn is_forced_reference_track(track: &ReferenceTrack) -> bool {
    if (track.selection_flags & AutoSyncTrackFlags::SELECTION_FLAG_FORCED) != 0 {
        return true;
    }
    let label = track.label.clone().unwrap_or_default().to_lowercase();
    label.contains("forced") || label.contains("foreign only") || label.contains("signs only") || label.contains("songs only")
}

pub(crate) fn is_commentary_reference_track(track: &ReferenceTrack) -> bool {
    if (track.role_flags & AutoSyncTrackFlags::ROLE_FLAG_COMMENTARY) != 0 {
        return true;
    }
    track.label.clone().unwrap_or_default().to_lowercase().contains("commentary")
}

pub(crate) fn is_descriptive_reference_track(track: &ReferenceTrack) -> bool {
    if (track.role_flags & AutoSyncTrackFlags::ROLE_FLAG_DESCRIBES_VIDEO) != 0 {
        return true;
    }
    let label = track.label.clone().unwrap_or_default().to_lowercase();
    label.contains("audio description") || label.contains("descriptive subtitle")
}

pub(crate) fn reference_span_ms(cues: &[SubtitleSyncCue]) -> i64 {
    if cues.len() < 2 {
        0
    } else {
        cues[cues.len() - 1].end_time_ms - cues[0].start_time_ms
    }
}

struct SubtitleResponse {
    status: u16,
    body: String,
}

fn validated_subtitle_body(response: SubtitleResponse) -> anyhow::Result<String> {
    if !(200..=299).contains(&response.status) {
        anyhow::bail!("subtitle HTTP {}", response.status);
    }
    if response.body.ends_with("\n...[truncated]") {
        anyhow::bail!("subtitle response exceeded {} bytes", MAX_SUBTITLE_RESPONSE_BYTES);
    }
    if response.body.trim().is_empty() {
        anyhow::bail!("empty subtitle response");
    }
    Ok(response.body)
}

async fn request_subtitle(
    core: &Core,
    url: &str,
    headers: &HashMap<String, String>,
    language_hint: Option<&str>,
) -> anyhow::Result<SubtitleResponse> {
    // Kotlin `mapOf("Accept" to "*/*") + headers`: the caller's headers win.
    let mut request_headers: HashMap<String, String> = HashMap::new();
    request_headers.insert("Accept".into(), "*/*".into());
    for (k, v) in headers {
        request_headers.insert(k.clone(), v.clone());
    }
    let app = core.app();
    let response = tokio::time::timeout(
        Duration::from_millis(SUBTITLE_DOWNLOAD_TIMEOUT_MS),
        app.subsync_load.auto_sync_subtitle_http.get(url, &request_headers, MAX_SUBTITLE_RESPONSE_BYTES, language_hint),
    )
    .await
    .map_err(|_| anyhow::anyhow!("subtitle request timed out after {}ms", SUBTITLE_DOWNLOAD_TIMEOUT_MS))??;
    Ok(SubtitleResponse { status: response.status, body: response.body })
}

async fn download_body(
    core: &Core,
    url: &str,
    headers: &HashMap<String, String>,
    language_hint: Option<&str>,
) -> anyhow::Result<String> {
    let first = request_subtitle(core, url, headers, language_hint).await?;
    if first.status == 429 {
        tokio::time::sleep(Duration::from_millis(HTTP_429_RETRY_DELAY_MS)).await;
        return validated_subtitle_body(request_subtitle(core, url, headers, language_hint).await?);
    }
    validated_subtitle_body(first)
}

/// Sets its flag when the owner goes away, so CPU work on the blocking pool stops.
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, AtomicOrdering::Relaxed);
    }
}

fn cancel_check(flags: Vec<Arc<AtomicBool>>) -> impl Fn() -> anyhow::Result<()> + Send + Sync {
    move || {
        if flags.iter().any(|f| f.load(AtomicOrdering::Relaxed)) {
            anyhow::bail!("cancelled");
        }
        Ok(())
    }
}

fn stable_header_identity(headers: &HashMap<String, String>) -> Vec<(String, String)> {
    let mut entries: Vec<(String, String)> = headers.iter().map(|(k, v)| (k.to_lowercase(), v.clone())).collect();
    entries.sort();
    entries
}

async fn load_selected_subtitle(
    inner: Arc<Inner>,
    url: String,
    headers: HashMap<String, String>,
    language_hint: Option<String>,
    download_semaphore: Option<Arc<Semaphore>>,
    parse_semaphore: Option<Arc<Semaphore>>,
    cancelled: Arc<AtomicBool>,
) -> Option<Arc<LoadedSubtitle>> {
    let cache_key = (url.clone(), stable_header_identity(&headers));
    if let Some(hit) = inner.parsed_subtitle_cache.lock().get(&cache_key) {
        return Some(hit);
    }

    let text = {
        let _permit = match &download_semaphore {
            Some(s) => Some(s.acquire().await.ok()?),
            None => None,
        };
        download_body(&inner.core, &url, &headers, language_hint.as_deref()).await.ok()?
    };

    let loaded = {
        let _permit = match &parse_semaphore {
            Some(s) => Some(s.acquire().await.ok()?),
            None => None,
        };
        let source_url = url.clone();
        tokio::task::spawn_blocking(move || {
            let check = cancel_check(vec![cancelled]);
            let parsed = AutoSyncSubtitleCueParser::parse(&text, Some(&source_url), Some(&check)).ok()?;
            check().ok()?;
            let normalized = AutoSyncTimelineRetimer::normalize_external_timeline(parsed);
            let cues = AutoSyncSdhCueFilter::dialogue_cues(&normalized);
            if cues.len() < MIN_SELECTED_CUES {
                return None;
            }
            Some(Arc::new(LoadedSubtitle { cues, raw_body: text }))
        })
        .await
        .ok()??
    };
    inner.parsed_subtitle_cache.lock().set(cache_key, loaded.clone());
    Some(loaded)
}

/// The subtitle downloads of one search: Kotlin's `Deferred<LoadedSubtitle?>`s, keyed by URL.
struct Loads {
    inner: Arc<Inner>,
    cancelled: Arc<AtomicBool>,
    set: JoinSet<(String, Option<Arc<LoadedSubtitle>>)>,
    handles: HashMap<String, AbortHandle>,
    results: HashMap<String, Option<Arc<LoadedSubtitle>>>,
}

impl Loads {
    fn is_started(&self, url: &str) -> bool {
        self.handles.contains_key(url)
    }

    fn is_done(&self, url: &str) -> bool {
        self.results.contains_key(url)
    }

    fn start(
        &mut self,
        url: &str,
        headers: &HashMap<String, String>,
        language_hint: Option<&str>,
        download_semaphore: Option<Arc<Semaphore>>,
        parse_semaphore: Option<Arc<Semaphore>>,
    ) {
        if self.is_started(url) {
            return;
        }
        let future = load_selected_subtitle(
            self.inner.clone(),
            url.to_string(),
            headers.clone(),
            language_hint.map(str::to_string),
            download_semaphore,
            parse_semaphore,
            self.cancelled.clone(),
        );
        let key = url.to_string();
        let handle = self.set.spawn(async move {
            let loaded = AssertUnwindSafe(future).catch_unwind().await.unwrap_or(None);
            (key, loaded)
        });
        self.handles.insert(url.to_string(), handle);
    }

    fn cancel(&mut self, url: &str) {
        if let Some(handle) = self.handles.get(url) {
            handle.abort();
        }
    }

    fn drain_ready(&mut self) {
        while let Some(joined) = self.set.try_join_next() {
            if let Ok((url, loaded)) = joined {
                self.results.insert(url, loaded);
            }
        }
    }

    /// Waits for one more download to finish. False when none is running. Cancel safe.
    async fn next(&mut self) -> bool {
        match self.set.join_next().await {
            Some(Ok((url, loaded))) => {
                self.results.insert(url, loaded);
                true
            }
            Some(Err(_)) => true,
            None => false,
        }
    }

    async fn wait_for(&mut self, url: &str) -> Option<Arc<LoadedSubtitle>> {
        while !self.is_done(url) {
            if !self.next().await {
                break;
            }
        }
        self.results.get(url).cloned().flatten()
    }
}

/// The candidate side of one search: what is selected, and which alternatives there are.
struct Pool {
    loads: Loads,
    selected_url: String,
    preferred_language: Option<String>,
    static_alternatives: Vec<AutoSyncSubtitleCandidate>,
    provider: Option<AlternativeSubtitlesProvider>,
    selected: Option<Arc<LoadedSubtitle>>,
    selected_resolved: bool,
    available: Vec<AutoSyncSubtitleCandidate>,
    language: Option<String>,
    alternatives: Vec<AutoSyncSubtitleCandidate>,
    download_semaphore: Arc<Semaphore>,
    parse_semaphore: Arc<Semaphore>,
    /// Alternative URLs whose download started before the timing search.
    prefetched: Vec<String>,
}

fn distinct_by_url(candidates: impl IntoIterator<Item = AutoSyncSubtitleCandidate>) -> Vec<AutoSyncSubtitleCandidate> {
    let mut seen = HashSet::new();
    candidates.into_iter().filter(|c| seen.insert(c.url.clone())).collect()
}

impl Pool {
    fn current_external_candidates(&self) -> Vec<AutoSyncSubtitleCandidate> {
        distinct_by_url(match &self.provider {
            Some(provider) => provider(),
            None => self.static_alternatives.clone(),
        })
    }

    fn selected_language(&self, candidates: &[AutoSyncSubtitleCandidate]) -> Option<String> {
        candidates
            .iter()
            .find(|c| c.url == self.selected_url)
            .map(|c| c.language.clone())
            .filter(|l| !l.trim().is_empty())
            .or_else(|| self.preferred_language.clone().filter(|l| !l.trim().is_empty()))
    }

    fn same_language_alternatives(
        &self,
        candidates: &[AutoSyncSubtitleCandidate],
        language: Option<&str>,
    ) -> Vec<AutoSyncSubtitleCandidate> {
        distinct_by_url(
            candidates
                .iter()
                .filter(|c| !c.url.trim().is_empty() && c.url != self.selected_url)
                .filter(|c| match language {
                    Some(l) if !l.trim().is_empty() => {
                        SubtitleLanguageMatching::matches_language_code(Some(&c.language), l)
                    }
                    _ => true,
                })
                .cloned(),
        )
    }

    fn refresh(&mut self) {
        let available = self.current_external_candidates();
        let language = self.selected_language(&available);
        self.alternatives = self.same_language_alternatives(&available, language.as_deref());
        self.available = available;
        self.language = language;
    }

    fn start_alternative(&mut self, candidate: &AutoSyncSubtitleCandidate) {
        self.loads.start(
            &candidate.url,
            &candidate.headers,
            Some(&candidate.language),
            Some(self.download_semaphore.clone()),
            Some(self.parse_semaphore.clone()),
        );
    }

    fn running_prefetches(&self) -> usize {
        self.prefetched.iter().filter(|url| !self.loads.is_done(url)).count()
    }

    fn prefetch(&mut self, candidate: &AutoSyncSubtitleCandidate) {
        self.start_alternative(candidate);
        self.prefetched.push(candidate.url.clone());
    }

    fn fill_prefetch_slots(&mut self) {
        let mut active = self.running_prefetches();
        let snapshot = self.current_external_candidates();
        let language = self.selected_language(&snapshot);
        for candidate in self.same_language_alternatives(&snapshot, language.as_deref()) {
            if active >= MAX_PARALLEL_ALTERNATIVE_DOWNLOADS {
                break;
            }
            if self.prefetched.contains(&candidate.url) {
                continue;
            }
            self.prefetch(&candidate);
            active += 1;
        }
    }

    fn consume_selected_if_completed(&mut self) -> bool {
        if self.selected_resolved {
            return true;
        }
        self.loads.drain_ready();
        let Some(loaded) = self.loads.results.get(&self.selected_url) else { return false };
        self.selected = loaded.clone();
        self.selected_resolved = true;
        true
    }

    async fn await_same_language_alternatives(&mut self) {
        if self.provider.is_none() || !self.alternatives.is_empty() || self.selected.is_some() {
            return;
        }
        let started = tokio::time::Instant::now();
        while self.alternatives.is_empty() && self.selected.is_none() {
            self.refresh();
            if !self.alternatives.is_empty() {
                break;
            }
            if self.consume_selected_if_completed() && self.selected.is_some() {
                break;
            }
            let remaining = Duration::from_millis(FALLBACK_CANDIDATE_WAIT_MS).saturating_sub(started.elapsed());
            if remaining.is_zero() {
                break;
            }
            let slice = remaining.min(Duration::from_millis(FALLBACK_CANDIDATE_POLL_MS));
            if !self.selected_resolved {
                // Polling the provider must not hide a selected request that becomes usable meanwhile.
                let url = self.selected_url.clone();
                if tokio::time::timeout(slice, self.loads.wait_for(&url)).await.is_ok() {
                    self.consume_selected_if_completed();
                }
            } else {
                tokio::time::sleep(slice).await;
            }
        }
    }

    /// The first usable timing: the selected subtitle or any same-language alternative.
    async fn seed_target(&mut self) -> Option<Arc<LoadedSubtitle>> {
        let mut seed = self.selected.clone();
        if seed.is_none() {
            let mut pending: Vec<String> = Vec::new();
            if !self.selected_resolved {
                pending.push(self.selected_url.clone());
            }
            for candidate in &self.alternatives {
                if self.prefetched.contains(&candidate.url) && !pending.contains(&candidate.url) {
                    pending.push(candidate.url.clone());
                }
            }
            if !pending.iter().any(|url| *url != self.selected_url) && !self.alternatives.is_empty() {
                let next = self.alternatives.iter().find(|c| !self.prefetched.contains(&c.url)).cloned();
                if let Some(candidate) = next {
                    self.prefetch(&candidate);
                    pending.push(candidate.url);
                }
            }
            while seed.is_none() && !pending.is_empty() {
                self.loads.drain_ready();
                let Some(position) = pending.iter().position(|url| self.loads.is_done(url)) else {
                    if !self.loads.next().await {
                        break;
                    }
                    continue;
                };
                let url = pending.remove(position);
                let loaded = self.loads.results.get(&url).cloned().flatten();
                if url == self.selected_url {
                    self.selected_resolved = true;
                    self.selected = loaded.clone();
                }
                if loaded.is_some() {
                    seed = loaded;
                }
            }
        }
        // Keep the selected-subtitle fallback when every speculative seed failed.
        if seed.is_none() && !self.selected_resolved {
            let url = self.selected_url.clone();
            self.selected = self.loads.wait_for(&url).await;
            self.selected_resolved = true;
            seed = self.selected.clone();
        }
        seed
    }
}

struct RankedReferenceCandidate {
    track: Arc<ReferenceTrack>,
    cheap_affinity: f64,
    suitability: f64,
}

struct LoadedAlternative {
    index: usize,
    candidate: AutoSyncSubtitleCandidate,
    loaded: Arc<LoadedSubtitle>,
}

#[derive(Clone)]
struct TimelineRetimeMatch {
    track: Arc<ReferenceTrack>,
    timeline: AutoSyncTimelineRetimeResult,
}

struct CandidateTimingFamilyState {
    /// `members[0]` is the representative.
    members: Vec<LoadedAlternative>,
    target_activity: Option<Arc<PreparedActivity>>,
    ranked_references: usize,
    started_reference_keys: HashSet<String>,
    completed_usable_attempts: usize,
    best: Option<TimelineRetimeMatch>,
    best_scheduling_score: f64,
    no_fit: AutoSyncNoFitTracker,
    abandoned: bool,
    evaluated_pairs: i32,
    /// Pairs that confirmed a no-fit.
    no_fit_pairs: i32,
}

struct PairHypothesis {
    family: usize,
    ranked_reference: Arc<RankedReferenceCandidate>,
    preflight_hint: Option<PreflightMatch>,
    preflight_evidence: Option<Arc<PreflightEvidenceEntry>>,
    preflight_champion: bool,
    scheduling_score: f64,
}

struct CompletedPairEvaluation {
    job_id: u32,
    family: usize,
    track: Arc<ReferenceTrack>,
    scheduling_score: f64,
    matched: Option<TimelineRetimeMatch>,
}

fn compare_pairs(a: &PairHypothesis, b: &PairHypothesis, families: &[CandidateTimingFamilyState]) -> Ordering {
    // A family with exactly one usable attempt needs one more usable reference before the checkpoint
    // can authorize stopping: prioritize only that bounded continuation.
    let continuation = |p: &PairHypothesis| {
        let attempts = families[p.family].completed_usable_attempts;
        attempts >= 1 && attempts < REFERENCE_SEARCH_CHECKPOINT
    };
    continuation(a)
        .cmp(&continuation(b))
        .then_with(|| a.scheduling_score.total_cmp(&b.scheduling_score))
        .then_with(|| a.ranked_reference.cheap_affinity.total_cmp(&b.ranked_reference.cheap_affinity))
        .then_with(|| a.ranked_reference.suitability.total_cmp(&b.ranked_reference.suitability))
        .then_with(|| a.preflight_champion.cmp(&b.preflight_champion))
        .then_with(|| families[b.family].members[0].index.cmp(&families[a.family].members[0].index))
        .then_with(|| a.ranked_reference.track.key.cmp(&b.ranked_reference.track.key))
}

fn direct_timeline_quality_score(matched: &TimelineRetimeMatch) -> f64 {
    let result = &matched.timeline;
    let cost_score = 1.0 / (1.0 + result.average_group_cost.max(0.0));
    let skip_penalty = result.longest_target_skip_run.min(20) as f64 * 0.004;
    let sdh_penalty = if is_sdh_reference_track_impl(&matched.track) { 0.010 } else { 0.0 };
    result.target_coverage * 0.42
        + result.reference_coverage * 0.15
        + cost_score * 0.23
        + result.simple_group_ratio * 0.20
        - skip_penalty
        - sdh_penalty
}

fn is_better_match(candidate: &TimelineRetimeMatch, current: Option<&TimelineRetimeMatch>, same_target: bool) -> bool {
    let Some(current) = current else { return true };
    if candidate.timeline.confident != current.timeline.confident {
        return candidate.timeline.confident;
    }
    if same_target {
        if let Some(prefer) = prefer_tighter_fit_on_disagreement(&candidate.timeline, &current.timeline) {
            return prefer;
        }
    }
    let candidate_quality = direct_timeline_quality_score(candidate);
    let current_quality = direct_timeline_quality_score(current);
    if candidate_quality != current_quality {
        return candidate_quality > current_quality;
    }
    candidate.track.key < current.track.key
}

fn is_exceptional_match(matched: &TimelineRetimeMatch) -> bool {
    let result = &matched.timeline;
    result.confident
        && direct_timeline_quality_score(matched) >= EXCEPTIONAL_MATCH_QUALITY
        && result.target_coverage >= EXCEPTIONAL_MATCH_TARGET_COVERAGE
        && result.reference_coverage >= EXCEPTIONAL_MATCH_REFERENCE_COVERAGE
        && result.simple_group_ratio >= EXCEPTIONAL_MATCH_SIMPLE_RATIO
}

fn is_strong_checkpoint_match(matched: &TimelineRetimeMatch, aggressive_mode: bool) -> bool {
    let result = &matched.timeline;
    let (quality, target_coverage, reference_coverage) = if aggressive_mode {
        (STRONG_CHECKPOINT_QUALITY, STRONG_CHECKPOINT_TARGET_COVERAGE, STRONG_CHECKPOINT_REFERENCE_COVERAGE)
    } else {
        (PASSIVE_CHECKPOINT_QUALITY, PASSIVE_CHECKPOINT_TARGET_COVERAGE, PASSIVE_CHECKPOINT_REFERENCE_COVERAGE)
    };
    result.confident
        && direct_timeline_quality_score(matched) >= quality
        && result.target_coverage >= target_coverage
        && result.reference_coverage >= reference_coverage
}

fn is_asymmetric_reference_checkpoint_match(matched: &TimelineRetimeMatch, target_cue_count: usize) -> bool {
    let result = &matched.timeline;
    let reference_ratio = matched.track.cues.len() as f64 / target_cue_count as f64;
    result.confident
        && reference_ratio >= ASYMMETRIC_CHECKPOINT_MIN_REFERENCE_RATIO
        && direct_timeline_quality_score(matched) >= ASYMMETRIC_CHECKPOINT_QUALITY
        && result.target_coverage >= ASYMMETRIC_CHECKPOINT_TARGET_COVERAGE
        && result.reference_coverage >= ASYMMETRIC_CHECKPOINT_REFERENCE_COVERAGE
        && result.average_group_cost <= ASYMMETRIC_CHECKPOINT_MAX_GROUP_COST
        && result.simple_group_ratio >= ASYMMETRIC_CHECKPOINT_SIMPLE_RATIO
        && result.longest_target_skip_run <= ASYMMETRIC_CHECKPOINT_MAX_TARGET_SKIP_RUN
}

fn constant_timeline_shift_ms(representative: &[SubtitleSyncCue], candidate: &[SubtitleSyncCue]) -> Option<i64> {
    if representative.len() < 4 || representative.len() != candidate.len() {
        return None;
    }
    let shift_ms = candidate[0].start_time_ms - representative[0].start_time_ms;
    let same = representative.iter().zip(candidate).all(|(left, right)| {
        right.start_time_ms - left.start_time_ms == shift_ms && right.end_time_ms - left.end_time_ms == shift_ms
    });
    same.then_some(shift_ms)
}

fn reuse_shift_equivalent_match(
    matched: &TimelineRetimeMatch,
    representative_target: &[SubtitleSyncCue],
    target: &[SubtitleSyncCue],
) -> Option<TimelineRetimeMatch> {
    let shift_ms = constant_timeline_shift_ms(representative_target, target)?;
    if matched.timeline.cues.len() != target.len() {
        return None;
    }
    let mut out = matched.clone();
    for (cue, target_cue) in out.timeline.cues.iter_mut().zip(target) {
        cue.original_start_time_ms = target_cue.start_time_ms;
        cue.original_end_time_ms = target_cue.end_time_ms;
    }
    out.timeline.alignment_intercept_ms -= out.timeline.alignment_scale * shift_ms as f64;
    Some(out)
}

fn deduplicate_reference_tracks(tracks: Vec<Arc<ReferenceTrack>>) -> Vec<Arc<ReferenceTrack>> {
    if tracks.len() <= 1 {
        return tracks;
    }
    let mut groups: Vec<Vec<Arc<ReferenceTrack>>> = Vec::new();
    let mut index_of: HashMap<Vec<(i64, i64)>, usize> = HashMap::new();
    for track in tracks {
        let timing: Vec<(i64, i64)> = track.cues.iter().map(|c| (c.start_time_ms, c.end_time_ms)).collect();
        match index_of.get(&timing) {
            Some(&i) => groups[i].push(track),
            None => {
                index_of.insert(timing, groups.len());
                groups.push(vec![track]);
            }
        }
    }
    groups
        .into_iter()
        .filter_map(|group| {
            group.into_iter().min_by(|a, b| {
                is_sdh_reference_track_impl(a)
                    .cmp(&is_sdh_reference_track_impl(b))
                    .then_with(|| a.key.cmp(&b.key))
            })
        })
        .collect()
}

fn reference_suitability_score(track: &ReferenceTrack, target: &[SubtitleSyncCue]) -> f64 {
    if track.cues.is_empty() || target.is_empty() {
        return 0.0;
    }
    let cue_ratio = track.cues.len().min(target.len()) as f64 / track.cues.len().max(target.len()) as f64;
    let reference_span = reference_span_ms(&track.cues).max(1);
    let target_span = reference_span_ms(target).max(1);
    let span_ratio = reference_span.min(target_span) as f64 / reference_span.max(target_span) as f64;
    let non_sdh_bonus = if is_sdh_reference_track_impl(track) { 0.0 } else { 0.08 };
    cue_ratio * 0.60 + span_ratio * 0.32 + non_sdh_bonus
}

fn evenly_sample_cue_starts(cues: &[SubtitleSyncCue], max_samples: usize) -> Vec<i64> {
    if cues.len() <= max_samples {
        return cues.iter().map(|c| c.start_time_ms).collect();
    }
    let last = cues.len() - 1;
    let mut seen = HashSet::new();
    (0..max_samples)
        .map(|sample| cues[sample * last / (max_samples - 1)].start_time_ms)
        .filter(|&start| seen.insert(start))
        .collect()
}

fn round_half_up(v: f64) -> i64 {
    (v + 0.5).floor() as i64
}

fn cheap_reference_affinity(reference: &[SubtitleSyncCue], target: &[SubtitleSyncCue]) -> f64 {
    if reference.len() < 4 || target.len() < 4 {
        return 0.0;
    }
    let reference_sample = evenly_sample_cue_starts(reference, CHEAP_REFERENCE_SAMPLE_CUES);
    let target_sample = evenly_sample_cue_starts(target, CHEAP_TARGET_SAMPLE_CUES);
    let mut scales: Vec<f64> =
        vec![1.0, 25.0 / 23.976, 23.976 / 25.0, 25.0 / 24.0, 24.0 / 25.0, 24.0 / 23.976, 23.976 / 24.0];
    let reference_span = reference[reference.len() - 1].start_time_ms - reference[0].start_time_ms;
    let target_span = target[target.len() - 1].start_time_ms - target[0].start_time_ms;
    if reference_span > 0 && target_span > 0 {
        let observed = reference_span as f64 / target_span as f64;
        if observed.is_finite() && (0.94..=1.06).contains(&observed) && !scales.iter().any(|s| (s - observed).abs() < 0.00035)
        {
            scales.push(observed);
        }
    }

    let ref_sample_last = reference_sample.len() - 1;
    let tgt_sample_last = target_sample.len() - 1;
    let mut best_score = 0.0f64;
    for scale in scales {
        let mut offsets: Vec<i64> = Vec::with_capacity(CHEAP_REFERENCE_OFFSET_CANDIDATES);
        for anchor in 0..CHEAP_REFERENCE_OFFSET_CANDIDATES {
            let reference_index = anchor * ref_sample_last / (CHEAP_REFERENCE_OFFSET_CANDIDATES - 1);
            let target_index = anchor * tgt_sample_last / (CHEAP_REFERENCE_OFFSET_CANDIDATES - 1);
            let offset =
                reference_sample[reference_index] - round_half_up(target_sample[target_index] as f64 * scale);
            if !offsets.contains(&offset) {
                offsets.push(offset);
            }
        }
        for offset_ms in offsets {
            let mut hits = 0usize;
            let mut residual_total = 0i64;
            for &start in &target_sample {
                let shifted = round_half_up(start as f64 * scale) + offset_ms;
                let insertion = reference.partition_point(|c| c.start_time_ms < shifted);
                let mut nearest = i64::MAX;
                if insertion < reference.len() {
                    nearest = (reference[insertion].start_time_ms - shifted).abs();
                }
                if insertion > 0 {
                    nearest = nearest.min((reference[insertion - 1].start_time_ms - shifted).abs());
                }
                if nearest <= CHEAP_REFERENCE_MATCH_TOLERANCE_MS {
                    hits += 1;
                    residual_total += nearest;
                }
            }
            if hits == 0 {
                continue;
            }
            let participation = hits as f64 / target_sample.len() as f64;
            let mean_residual = residual_total as f64 / hits as f64;
            let score = participation * 0.80 + (-mean_residual / 900.0).exp() * 0.20;
            if score > best_score {
                best_score = score;
            }
        }
    }
    best_score.clamp(0.0, 1.0)
}

fn rank_reference_candidates(
    target: &[SubtitleSyncCue],
    tracks: &[Arc<ReferenceTrack>],
    preferred_reference_key: Option<&str>,
) -> Vec<Arc<RankedReferenceCandidate>> {
    let mut ranked: Vec<Arc<RankedReferenceCandidate>> = tracks
        .iter()
        .map(|track| {
            Arc::new(RankedReferenceCandidate {
                track: track.clone(),
                cheap_affinity: cheap_reference_affinity(&track.cues, target),
                suitability: reference_suitability_score(track, target),
            })
        })
        .collect();
    let preferred = |c: &RankedReferenceCandidate| preferred_reference_key == Some(c.track.key.as_str());
    ranked.sort_by(|a, b| {
        preferred(b)
            .cmp(&preferred(a))
            .then_with(|| b.cheap_affinity.total_cmp(&a.cheap_affinity))
            .then_with(|| b.suitability.total_cmp(&a.suitability))
            .then_with(|| is_sdh_reference_track_impl(&a.track).cmp(&is_sdh_reference_track_impl(&b.track)))
            .then_with(|| a.track.key.cmp(&b.track.key))
    });
    ranked
}

struct ReferenceProfile {
    track: Arc<ReferenceTrack>,
    cue_count: usize,
    span_ms: i64,
    full_dialogue: bool,
    forced_candidate: bool,
    low_density_dialogue_candidate: bool,
    unflagged_sparse_candidate: bool,
    ranking_score: f64,
}

fn build_reference_profile(track: &ReferenceTrack) -> ReferenceProfile {
    let cue_count = track.cues.len();
    let span_ms = reference_span_ms(&track.cues);
    let density = if span_ms <= 0 { 0.0 } else { cue_count as f64 * 60_000.0 / span_ms as f64 };
    let base_eligible = cue_count >= MIN_FULL_DIALOGUE_CUES
        && span_ms >= MIN_FULL_DIALOGUE_CLASSIFICATION_SPAN_MS
        && !is_commentary_reference_track(track)
        && !is_descriptive_reference_track(track);
    let is_forced = is_forced_reference_track(track);
    let full_dialogue = base_eligible && density >= MIN_FULL_DIALOGUE_DENSITY_PER_MINUTE && !is_forced;
    let sdh_penalty = if is_sdh_reference_track_impl(track) { 5.0 } else { 0.0 };
    ReferenceProfile {
        track: Arc::new(track.clone()),
        cue_count,
        span_ms,
        full_dialogue,
        forced_candidate: base_eligible && is_forced,
        low_density_dialogue_candidate: base_eligible
            && !is_forced
            && !full_dialogue
            && cue_count >= MIN_LOW_DENSITY_DIALOGUE_CUES
            && density >= MIN_LOW_DENSITY_DENSITY_PER_MINUTE,
        unflagged_sparse_candidate: base_eligible && !is_forced && !full_dialogue,
        ranking_score: cue_count as f64 * 2.0 + density.min(20.0) * 1.5 - sdh_penalty,
    }
}

fn is_sparse_target(target: &[SubtitleSyncCue], reference_tracks: &[Arc<ReferenceTrack>]) -> bool {
    if target.len() < MIN_FULL_DIALOGUE_CUES {
        return false;
    }
    let span_ms = reference_span_ms(target);
    if span_ms >= 60_000 && target.len() as f64 * 60_000.0 / (span_ms as f64) < MIN_FULL_DIALOGUE_DENSITY_PER_MINUTE {
        return true;
    }
    if reference_tracks.is_empty() {
        return false;
    }
    let mut sizes: Vec<usize> = reference_tracks.iter().map(|t| t.cues.len()).collect();
    sizes.sort_unstable();
    sizes[sizes.len() / 2] >= target.len() * 3
}

fn order_reference_profiles(mut profiles: Vec<&ReferenceProfile>) -> Vec<Arc<ReferenceTrack>> {
    profiles.sort_by(|a, b| {
        b.full_dialogue
            .cmp(&a.full_dialogue)
            .then_with(|| b.ranking_score.total_cmp(&a.ranking_score))
            .then_with(|| is_sdh_reference_track_impl(&a.track).cmp(&is_sdh_reference_track_impl(&b.track)))
            .then_with(|| a.track.key.cmp(&b.track.key))
    });
    profiles.into_iter().map(|p| p.track.clone()).collect()
}

fn filter_outliers_and_deduplicate(
    reference_tracks: Vec<Arc<ReferenceTrack>>,
    forced_fallback_tracks: Vec<Arc<ReferenceTrack>>,
    activity_cache: &mut HashMap<String, Option<Arc<PreparedActivity>>>,
) -> (Vec<Arc<ReferenceTrack>>, Vec<Arc<ReferenceTrack>>) {
    let mut refs = reference_tracks;
    if refs.len() >= 3 {
        let checked: Vec<ConsistencyReference> = refs
            .iter()
            .take(AutoSyncReferenceConsistency::MAX_CHECKED_REFERENCES)
            .filter_map(|track| {
                prepared_reference_activity_impl(track, activity_cache).map(|activity| ConsistencyReference {
                    key: track.key.clone(),
                    activity,
                    cue_count: track.cues.len() as i32,
                })
            })
            .collect();
        let outliers = AutoSyncReferenceConsistency::find_outliers(&checked, None).unwrap_or_default();
        if !outliers.is_empty() {
            refs.retain(|t| !outliers.contains(&t.key));
        }
    }
    (deduplicate_reference_tracks(refs), deduplicate_reference_tracks(forced_fallback_tracks))
}

fn build_indexed_references(tracks: &[ReferenceTrack]) -> PreparedIndexedReferences {
    let profiles: Vec<ReferenceProfile> = tracks.iter().map(build_reference_profile).collect();
    let preferred: Vec<&ReferenceProfile> = profiles
        .iter()
        .filter(|p| p.full_dialogue && p.cue_count >= MIN_FULL_DIALOGUE_CUES && p.span_ms >= MIN_INDEXED_REFERENCE_SPAN_MS)
        .collect();
    let low_density: Vec<&ReferenceProfile> = profiles
        .iter()
        .filter(|p| p.low_density_dialogue_candidate && p.span_ms >= MIN_INDEXED_REFERENCE_SPAN_MS)
        .collect();
    let mut seen = HashSet::new();
    let sparse: Vec<&ReferenceProfile> = profiles
        .iter()
        .filter(|p| {
            (p.forced_candidate || p.unflagged_sparse_candidate) && p.span_ms >= MIN_INDEXED_REFERENCE_SPAN_MS
        })
        .filter(|p| seen.insert(p.track.key.clone()))
        .collect();

    let (raw_refs, raw_forced) = if !preferred.is_empty() {
        (order_reference_profiles(preferred), order_reference_profiles(sparse))
    } else if !low_density.is_empty() {
        let keys: HashSet<String> = low_density.iter().map(|p| p.track.key.clone()).collect();
        let rest = sparse.into_iter().filter(|p| !keys.contains(&p.track.key)).collect();
        (order_reference_profiles(low_density), order_reference_profiles(rest))
    } else {
        (order_reference_profiles(sparse), Vec::new())
    };

    let mut activity_cache = HashMap::new();
    let (reference_tracks, forced_fallback_tracks) =
        filter_outliers_and_deduplicate(raw_refs, raw_forced, &mut activity_cache);
    PreparedIndexedReferences {
        reference_tracks,
        forced_fallback_tracks,
        activity_cache: Arc::new(Mutex::new(activity_cache)),
    }
}

impl Inner {
    async fn prepare_indexed_references(
        &self,
        indexed_timeline: &IndexedEmbeddedTimeline,
    ) -> Option<Arc<PreparedIndexedReferences>> {
        let mut cache = self.prepared_indexed.lock().await;
        if let Some(index) = cache.iter().position(|(timeline, _)| timeline == indexed_timeline) {
            let entry = cache.remove(index);
            let prepared = entry.1.clone();
            cache.push(entry);
            return Some(prepared);
        }
        let tracks = indexed_timeline.tracks.clone();
        let prepared = Arc::new(tokio::task::spawn_blocking(move || build_indexed_references(&tracks)).await.ok()?);
        if cache.len() >= MAX_PREPARED_INDEXED_ENTRIES {
            cache.remove(0);
        }
        cache.push((indexed_timeline.clone(), prepared.clone()));
        Some(prepared)
    }
}

struct PreparedCandidate {
    ranked: Vec<Arc<RankedReferenceCandidate>>,
    target_activity: Option<Arc<PreparedActivity>>,
    preflight: Option<PreflightResult>,
}

/// Preflight on a private copy of the shared activity cache, then publish what it built.
#[allow(clippy::too_many_arguments)]
fn run_preflight(
    tracks: &[Arc<ReferenceTrack>],
    target: &[SubtitleSyncCue],
    activity_cache: &ActivityCache,
    target_activity: &PreparedActivity,
    early_stop_fast_delay: bool,
    max_unmatched_references: i32,
    cancelled: &Arc<AtomicBool>,
) -> Option<PreflightResult> {
    let mut local = activity_cache.lock().clone();
    let check = cancel_check(vec![cancelled.clone()]);
    let result = AutoSyncDelayPreflight::evaluate(
        tracks,
        target,
        &mut local,
        target_activity,
        early_stop_fast_delay,
        max_unmatched_references,
        Some(&check),
    )
    .ok();
    let mut shared = activity_cache.lock();
    for (key, value) in local {
        shared.entry(key).or_insert(value);
    }
    result
}

fn preflight_evidence(preflight: Option<&PreflightResult>) -> HashMap<String, Arc<PreflightEvidenceEntry>> {
    preflight
        .map(|p| p.evidence_by_reference_key.iter().map(|(k, v)| (k.clone(), Arc::new(v.clone()))).collect())
        .unwrap_or_default()
}

#[allow(clippy::too_many_arguments)]
fn evaluate_pair(
    target: &[SubtitleSyncCue],
    track: &Arc<ReferenceTrack>,
    activity_cache: &ActivityCache,
    preflight_hint: Option<&PreflightMatch>,
    evidence: Option<&PreflightEvidenceEntry>,
    allow_precomputed_delay_fast_path: bool,
    prepared_target_activity: Option<&PreparedActivity>,
    cancel_flags: Vec<Arc<AtomicBool>>,
) -> Option<TimelineRetimeMatch> {
    let check = cancel_check(cancel_flags);
    let prepared_reference = prepared_reference_activity_impl(track, &mut activity_cache.lock());
    let relax_delay_margin = AutoSyncTimelineRetimer::should_relax_delay_only_margin(
        is_sdh_reference_track_impl(track),
        track.cues.len() as i32,
        target.len() as i32,
    );
    let timeline = AutoSyncTimelineRetimer::retime(
        &track.cues,
        target,
        1.0,
        0.0,
        true,
        relax_delay_margin,
        &track.estimated_end_starts_ms,
        prepared_reference.as_deref(),
        prepared_target_activity,
        preflight_hint.filter(|h| h.reference_key == track.key).map(|h| &h.alignment),
        evidence.map(|e| &e.search),
        allow_precomputed_delay_fast_path,
        Some(&check),
        None,
    )
    .ok()??;
    Some(TimelineRetimeMatch { track: track.clone(), timeline })
}

/// The timing search over loaded candidates: families of equal timing, queued and running pairs.
struct Scheduler {
    reference_tracks: Vec<Arc<ReferenceTrack>>,
    forced_fallback_tracks: Vec<Arc<ReferenceTrack>>,
    activity_cache: ActivityCache,
    aggressive_mode: bool,
    cancelled: Arc<AtomicBool>,
    /// Set once the search stops early, to halt the pairs still running.
    pairs_cancelled: Arc<AtomicBool>,
    families: Vec<CandidateTimingFamilyState>,
    queued: Vec<PairHypothesis>,
    pair_jobs: JoinSet<CompletedPairEvaluation>,
    /// Job id -> scheduling score of the pairs not yet recorded.
    active_priorities: HashMap<u32, f64>,
    next_job_id: u32,
    best_family: Option<usize>,
    best_match: Option<TimelineRetimeMatch>,
}

impl Scheduler {
    async fn admit(&mut self, index: usize, candidate: AutoSyncSubtitleCandidate, loaded: Arc<LoadedSubtitle>) {
        let alternative = LoadedAlternative { index, candidate, loaded: loaded.clone() };
        let equivalent = self.families.iter_mut().find(|family| {
            constant_timeline_shift_ms(&family.members[0].loaded.cues, &loaded.cues).is_some()
        });
        if let Some(family) = equivalent {
            family.members.push(alternative);
            return;
        }

        let candidate_tracks: Vec<Arc<ReferenceTrack>> =
            if !self.forced_fallback_tracks.is_empty() && is_sparse_target(&loaded.cues, &self.reference_tracks) {
                let mut seen = HashSet::new();
                self.forced_fallback_tracks
                    .iter()
                    .chain(&self.reference_tracks)
                    .filter(|t| seen.insert(t.key.clone()))
                    .cloned()
                    .collect()
            } else {
                self.reference_tracks.clone()
            };

        let activity_cache = self.activity_cache.clone();
        let cancelled = self.cancelled.clone();
        let prepared = tokio::task::spawn_blocking(move || {
            let target = &loaded.cues;
            let ranked = rank_reference_candidates(target, &candidate_tracks, None);
            let target_activity = AutoSyncTimelineRetimer::prepare_unit_activity(target).map(Arc::new);
            let preflight = target_activity.as_deref().and_then(|activity| {
                let tracks: Vec<Arc<ReferenceTrack>> = ranked.iter().map(|r| r.track.clone()).collect();
                run_preflight(
                    &tracks,
                    target,
                    &activity_cache,
                    activity,
                    true,
                    MAX_UNMATCHED_PREFLIGHT_REFERENCES,
                    &cancelled,
                )
            });
            PreparedCandidate { ranked, target_activity, preflight }
        })
        .await;
        let Ok(PreparedCandidate { ranked, target_activity, preflight }) = prepared else { return };

        let evidence_by_key = preflight_evidence(preflight.as_ref());
        let champion = preflight.and_then(|p| p.best).map(|m| m.reference_key);
        let family = self.families.len();
        self.families.push(CandidateTimingFamilyState {
            members: vec![alternative],
            target_activity,
            ranked_references: ranked.len(),
            started_reference_keys: HashSet::new(),
            completed_usable_attempts: 0,
            best: None,
            best_scheduling_score: f64::NEG_INFINITY,
            no_fit: AutoSyncNoFitTracker::new(),
            abandoned: false,
            evaluated_pairs: 0,
            no_fit_pairs: 0,
        });

        for reference in ranked {
            let key = reference.track.key.clone();
            let evidence = evidence_by_key.get(&key).cloned();
            let hint = evidence.as_ref().and_then(|e| e.validated_alignment.clone());
            let scheduling_score =
                reference.cheap_affinity.max(hint.as_ref().map(|h| h.score).unwrap_or(f64::NEG_INFINITY));
            self.queued.push(PairHypothesis {
                family,
                preflight_champion: champion.as_deref() == Some(key.as_str()),
                preflight_hint: hint.map(|alignment| PreflightMatch { reference_key: key.clone(), alignment }),
                preflight_evidence: evidence,
                ranked_reference: reference,
                scheduling_score,
            });
        }
    }

    fn start_pair_jobs(&mut self) {
        while self.active_priorities.len() < MAX_PARALLEL_ALTERNATIVE_MATCHES && !self.queued.is_empty() {
            // The first of equal maxima (Kotlin maxWithOrNull).
            let mut best = 0;
            for i in 1..self.queued.len() {
                if compare_pairs(&self.queued[i], &self.queued[best], &self.families) == Ordering::Greater {
                    best = i;
                }
            }
            let hypothesis = self.queued.remove(best);
            let family = &mut self.families[hypothesis.family];
            let track = hypothesis.ranked_reference.track.clone();
            if !family.started_reference_keys.insert(track.key.clone()) {
                continue;
            }
            let job_id = self.next_job_id;
            self.next_job_id += 1;
            self.active_priorities.insert(job_id, hypothesis.scheduling_score);

            let target = family.members[0].loaded.clone();
            let target_activity = family.target_activity.clone();
            let activity_cache = self.activity_cache.clone();
            let flags = vec![self.cancelled.clone(), self.pairs_cancelled.clone()];
            self.pair_jobs.spawn_blocking(move || {
                let matched = std::panic::catch_unwind(AssertUnwindSafe(|| {
                    evaluate_pair(
                        &target.cues,
                        &track,
                        &activity_cache,
                        hypothesis.preflight_hint.as_ref(),
                        hypothesis.preflight_evidence.as_deref(),
                        hypothesis.preflight_hint.is_some(),
                        target_activity.as_deref(),
                        flags,
                    )
                }))
                .unwrap_or(None);
                CompletedPairEvaluation {
                    job_id,
                    family: hypothesis.family,
                    track,
                    scheduling_score: hypothesis.scheduling_score,
                    matched,
                }
            });
        }
    }

    /// Replaces the overall best with `candidate` when it is better.
    fn offer_best(&mut self, family: usize, candidate: &TimelineRetimeMatch) {
        let same_target = self.best_family == Some(family);
        if candidate.timeline.confident && is_better_match(candidate, self.best_match.as_ref(), same_target) {
            self.best_match = Some(candidate.clone());
            self.best_family = Some(family);
        }
    }

    fn record(&mut self, completed: CompletedPairEvaluation) {
        self.active_priorities.remove(&completed.job_id);
        let index = completed.family;
        let pair_match = completed.matched;
        let no_fit = AutoSyncNoFitTracker::is_no_fit(pair_match.as_ref().map(|m| &m.timeline));
        let confirms_no_fit =
            AutoSyncNoFitTracker::confirms_no_fit(pair_match.as_ref().map(|m| &m.timeline), false);

        let family = &mut self.families[index];
        family.evaluated_pairs += 1;
        if confirms_no_fit {
            family.no_fit_pairs += 1;
        }
        if let Some(matched) = pair_match {
            family.completed_usable_attempts += 1;
            if is_better_match(&matched, family.best.as_ref(), true) {
                family.best = Some(matched);
                family.best_scheduling_score = completed.scheduling_score;
            }
        }

        let family_best = family.best.clone();
        if let Some(best) = &family_best {
            self.offer_best(index, best);
        }

        let family = &mut self.families[index];
        if !family.abandoned && !family_best.is_some_and(|b| b.timeline.confident) && no_fit {
            let reference_activity =
                prepared_reference_activity_impl(&completed.track, &mut self.activity_cache.lock());
            if reference_activity.is_some_and(|a| family.no_fit.record_no_fit(&a)) {
                family.abandoned = true;
                self.queued.retain(|p| p.family != index);
            }
        }
    }

    fn drain_completed_pairs(&mut self) {
        while let Some(joined) = self.pair_jobs.try_join_next() {
            if let Ok(completed) = joined {
                self.record(completed);
            }
        }
    }

    /// Early-stop rule only: running out of work applies the best confident match all the same.
    fn can_stop_for_family(&self, family: &CandidateTimingFamilyState, matched: &TimelineRetimeMatch) -> bool {
        let required = REFERENCE_SEARCH_CHECKPOINT.min(family.ranked_references);
        if family.completed_usable_attempts < required {
            return false;
        }
        is_strong_checkpoint_match(matched, self.aggressive_mode)
            || is_asymmetric_reference_checkpoint_match(matched, family.members[0].loaded.cues.len())
    }

    fn has_equal_or_higher_priority_outstanding(&self, family: &CandidateTimingFamilyState) -> bool {
        let threshold = family.best_scheduling_score;
        self.queued.iter().any(|p| p.scheduling_score >= threshold)
            || self.active_priorities.values().any(|&p| p >= threshold)
    }

    fn should_stop(&self) -> bool {
        if self.families.iter().any(|f| f.best.as_ref().is_some_and(is_exceptional_match)) {
            return true;
        }
        self.families.iter().any(|family| {
            family.best.as_ref().is_some_and(|matched| {
                matched.timeline.confident
                    && self.can_stop_for_family(family, matched)
                    && !self.has_equal_or_higher_priority_outstanding(family)
            })
        })
    }

    async fn evaluate_forced_reference_fallback(&mut self) -> Option<(usize, TimelineRetimeMatch)> {
        if self.forced_fallback_tracks.is_empty() || self.families.is_empty() {
            return None;
        }
        let mut fallback_family = None;
        let mut fallback_match: Option<TimelineRetimeMatch> = None;

        for index in 0..self.families.len() {
            let target = self.families[index].members[0].loaded.clone();
            let target_activity = self.families[index].target_activity.clone();
            let tracks = self.forced_fallback_tracks.clone();
            let activity_cache = self.activity_cache.clone();
            let cancelled = self.cancelled.clone();
            let matches = tokio::task::spawn_blocking(move || {
                let preflight = target_activity.as_deref().and_then(|activity| {
                    run_preflight(&tracks, &target.cues, &activity_cache, activity, false, i32::MAX, &cancelled)
                });
                let evidence_by_key = preflight_evidence(preflight.as_ref());
                let champion = preflight.and_then(|p| p.best).map(|m| m.reference_key);
                let ranked = rank_reference_candidates(&target.cues, &tracks, champion.as_deref());
                let mut matches = Vec::new();
                for reference in ranked {
                    if cancelled.load(AtomicOrdering::Relaxed) {
                        break;
                    }
                    let key = reference.track.key.clone();
                    let evidence = evidence_by_key.get(&key);
                    let hint = evidence
                        .and_then(|e| e.validated_alignment.clone())
                        .map(|alignment| PreflightMatch { reference_key: key.clone(), alignment });
                    let matched = evaluate_pair(
                        &target.cues,
                        &reference.track,
                        &activity_cache,
                        hint.as_ref(),
                        evidence.map(|e| &**e),
                        champion.as_deref() == Some(key.as_str()),
                        target_activity.as_deref(),
                        vec![cancelled.clone()],
                    );
                    matches.extend(matched);
                }
                matches
            })
            .await
            .unwrap_or_default();

            for matched in matches {
                let same_target = fallback_family == Some(index);
                if matched.timeline.confident && is_better_match(&matched, fallback_match.as_ref(), same_target) {
                    fallback_match = Some(matched);
                    fallback_family = Some(index);
                }
            }
        }
        Some((fallback_family?, fallback_match?))
    }
}

impl AutomaticSubtitleSync {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            inner: Arc::new(Inner {
                core,
                parsed_subtitle_cache: Mutex::new(AutoSyncLruCache::new(MAX_PARSED_SUBTITLE_CACHE_ENTRIES)),
                prepared_indexed: tokio::sync::Mutex::new(Vec::new()),
            }),
        }
    }

    pub async fn warm_indexed_references(&self, indexed_timeline: &IndexedEmbeddedTimeline) {
        if indexed_timeline.tracks.is_empty() {
            return;
        }
        self.inner.prepare_indexed_references(indexed_timeline).await;
    }

    /// Kotlin defaults: alternative_subtitles empty, provider None, on_analysis_outcome None, source_headers empty.
    #[allow(clippy::too_many_arguments)]
    pub async fn find_timeline_retime(
        &self,
        source_key: &str,
        selected_subtitle_url: &str,
        selected_subtitle_headers: &HashMap<String, String>,
        preferred_language: Option<&str>,
        alternative_subtitles: Vec<AutoSyncSubtitleCandidate>,
        alternative_subtitles_provider: Option<AlternativeSubtitlesProvider>,
        on_analysis_outcome: Option<AnalysisOutcomeListener>,
        source_headers: &HashMap<String, String>,
    ) -> Option<AutoSyncResolvedTimeline> {
        let aggressive_mode =
            self.inner.core.app().subsync_load.auto_sync_preferences_repository.aggressive_mode.value();
        let report = |outcome: AutoSyncAnalysisOutcome| {
            if let Some(listener) = &on_analysis_outcome {
                listener(outcome);
            }
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let _cancel_on_drop = CancelOnDrop(cancelled.clone());

        let mut index_task: JoinSet<Option<IndexedEmbeddedTimeline>> = JoinSet::new();
        {
            let app = self.inner.core.app();
            let url = source_key.to_string();
            let headers = source_headers.clone();
            index_task.spawn(async move {
                app.subsync_load.embedded_subtitle_timeline_loader.load(&url, &headers).await
            });
        }

        let mut pool = Pool {
            loads: Loads {
                inner: self.inner.clone(),
                cancelled: cancelled.clone(),
                set: JoinSet::new(),
                handles: HashMap::new(),
                results: HashMap::new(),
            },
            selected_url: selected_subtitle_url.to_string(),
            preferred_language: preferred_language.map(str::to_string),
            static_alternatives: alternative_subtitles,
            provider: alternative_subtitles_provider,
            selected: None,
            selected_resolved: false,
            available: Vec::new(),
            language: None,
            alternatives: Vec::new(),
            download_semaphore: Arc::new(Semaphore::new(MAX_PARALLEL_ALTERNATIVE_DOWNLOADS)),
            parse_semaphore: Arc::new(Semaphore::new(MAX_PARALLEL_ALTERNATIVE_PARSES)),
            prefetched: Vec::new(),
        };
        pool.loads.start(selected_subtitle_url, selected_subtitle_headers, preferred_language, None, None);

        // Overlap same-language candidate downloads with embedded timeline indexing.
        let indexed_timeline = loop {
            if let Some(joined) = index_task.try_join_next() {
                break joined.ok().flatten();
            }
            pool.loads.drain_ready();
            pool.fill_prefetch_slots();
            // Candidate providers can populate later: poll only while there is spare capacity.
            let poll = pool.running_prefetches() < MAX_PARALLEL_ALTERNATIVE_DOWNLOADS;
            let has_downloads = !pool.loads.set.is_empty();
            tokio::select! {
                joined = index_task.join_next() => break joined.and_then(|j| j.ok()).flatten(),
                _ = pool.loads.next(), if has_downloads => {}
                _ = tokio::time::sleep(Duration::from_millis(FALLBACK_CANDIDATE_POLL_MS)), if poll => {}
            }
        };
        pool.consume_selected_if_completed();
        pool.refresh();
        pool.await_same_language_alternatives().await;

        if pool.seed_target().await.is_none() {
            report(AutoSyncAnalysisOutcome::SubtitleUnavailable);
            return None;
        }

        let prepared = match &indexed_timeline {
            Some(timeline) if !timeline.tracks.is_empty() => self.inner.prepare_indexed_references(timeline).await,
            _ => None,
        };
        let prepared = match prepared {
            Some(p) if !p.reference_tracks.is_empty() => p,
            _ => {
                report(if indexed_timeline.is_some_and(|t| t.no_subtitle_tracks) {
                    AutoSyncAnalysisOutcome::NoSubtitleTracks
                } else {
                    AutoSyncAnalysisOutcome::NoUsableReference
                });
                return None;
            }
        };

        // The selected subtitle is usually automatic, so it is one timing candidate, not a privileged one.
        pool.consume_selected_if_completed();
        pool.await_same_language_alternatives().await;
        let selected_metadata = pool
            .available
            .iter()
            .find(|c| c.url == selected_subtitle_url)
            .cloned()
            .unwrap_or_else(|| AutoSyncSubtitleCandidate {
                url: selected_subtitle_url.to_string(),
                language: pool.language.clone().or_else(|| pool.preferred_language.clone()).unwrap_or_default(),
                name: Some("Selected".to_string()),
                headers: HashMap::new(),
            });

        // Registration order is the candidate's index.
        let mut candidates: Vec<AutoSyncSubtitleCandidate> = Vec::new();
        fn register_candidate(candidates: &mut Vec<AutoSyncSubtitleCandidate>, candidate: AutoSyncSubtitleCandidate) {
            if !candidate.url.trim().is_empty() && !candidates.iter().any(|c| c.url == candidate.url) {
                candidates.push(candidate);
            }
        }
        for candidate in pool.alternatives.clone().into_iter().chain([selected_metadata.clone()]) {
            register_candidate(&mut candidates, candidate);
        }

        let mut scheduled: HashSet<String> = HashSet::new();
        let mut active_loads: Vec<String> = Vec::new();
        // Do not starve an already-parsed selected subtitle behind speculative prefetches.
        if pool.selected.is_some() {
            active_loads.push(pool.selected_url.clone());
            scheduled.insert(pool.selected_url.clone());
        }
        for url in pool.prefetched.clone() {
            if candidates.iter().any(|c| c.url == url) {
                active_loads.push(url.clone());
                scheduled.insert(url);
            } else {
                pool.loads.cancel(&url);
            }
        }

        let schedule_more_loads = |pool: &mut Pool,
                                   candidates: &mut Vec<AutoSyncSubtitleCandidate>,
                                   scheduled: &mut HashSet<String>,
                                   active_loads: &mut Vec<String>| {
            if pool.provider.is_some() {
                pool.refresh();
                for candidate in pool.alternatives.clone().into_iter().chain([selected_metadata.clone()]) {
                    register_candidate(candidates, candidate);
                }
            }
            for candidate in candidates.iter() {
                if scheduled.contains(&candidate.url) {
                    continue;
                }
                if active_loads.len() >= MAX_PARALLEL_ALTERNATIVE_DOWNLOADS {
                    break;
                }
                scheduled.insert(candidate.url.clone());
                active_loads.push(candidate.url.clone());
                // The selected subtitle's download is already running.
                if candidate.url != pool.selected_url {
                    pool.start_alternative(candidate);
                }
            }
        };

        let mut scheduler = Scheduler {
            reference_tracks: prepared.reference_tracks.clone(),
            forced_fallback_tracks: prepared.forced_fallback_tracks.clone(),
            activity_cache: prepared.activity_cache.clone(),
            aggressive_mode,
            cancelled: cancelled.clone(),
            pairs_cancelled: Arc::new(AtomicBool::new(false)),
            families: Vec::new(),
            queued: Vec::new(),
            pair_jobs: JoinSet::new(),
            active_priorities: HashMap::new(),
            next_job_id: 0,
            best_family: None,
            best_match: None,
        };

        schedule_more_loads(&mut pool, &mut candidates, &mut scheduled, &mut active_loads);
        scheduler.start_pair_jobs();

        loop {
            // Always consume finished pairs before launching or admitting more speculative work.
            scheduler.drain_completed_pairs();
            if scheduler.should_stop() {
                break;
            }
            scheduler.start_pair_jobs();
            schedule_more_loads(&mut pool, &mut candidates, &mut scheduled, &mut active_loads);
            scheduler.drain_completed_pairs();
            if scheduler.should_stop() {
                break;
            }
            if active_loads.is_empty() && scheduler.active_priorities.is_empty() {
                if scheduler.queued.is_empty() {
                    break;
                }
                continue;
            }

            pool.loads.drain_ready();
            if let Some(position) = active_loads.iter().position(|url| pool.loads.is_done(url)) {
                let url = active_loads.remove(position);
                let loaded = pool.loads.results.get(&url).cloned().flatten();
                let index = candidates.iter().position(|c| c.url == url);
                let candidate = index.map(|i| candidates[i].clone());
                schedule_more_loads(&mut pool, &mut candidates, &mut scheduled, &mut active_loads);
                // Candidate preparation must not hide a match that already completed.
                scheduler.drain_completed_pairs();
                if scheduler.should_stop() {
                    break;
                }
                if let (Some(index), Some(candidate), Some(loaded)) = (index, candidate, loaded) {
                    scheduler.admit(index, candidate, loaded).await;
                }
                scheduler.drain_completed_pairs();
            } else {
                let has_downloads = !pool.loads.set.is_empty();
                let has_pairs = !scheduler.pair_jobs.is_empty();
                if !has_downloads && !has_pairs {
                    break; // nothing left that could ever complete
                }
                tokio::select! {
                    _ = pool.loads.next(), if has_downloads => {}
                    joined = scheduler.pair_jobs.join_next(), if has_pairs => {
                        if let Some(Ok(completed)) = joined {
                            scheduler.record(completed);
                        }
                        scheduler.drain_completed_pairs();
                    }
                }
            }
            if scheduler.should_stop() {
                break;
            }
        }
        scheduler.pairs_cancelled.store(true, AtomicOrdering::Relaxed);
        scheduler.pair_jobs.abort_all();
        pool.loads.set.abort_all();

        let mut winning = scheduler.best_family.zip(scheduler.best_match.clone());
        if !winning.as_ref().is_some_and(|(_, m)| m.timeline.confident) {
            if let Some(fallback) = scheduler.evaluate_forced_reference_fallback().await {
                winning = Some(fallback);
            }
        }
        let Some((winning_family, winning_match)) = winning.filter(|(_, m)| m.timeline.confident) else {
            // Only a selected subtitle that clearly fits none of its references is reported out of sync.
            let confirmed_no_fit = scheduler
                .families
                .iter()
                .find(|f| f.members.iter().any(|m| m.candidate.url == selected_subtitle_url))
                .is_some_and(|f| {
                    AutoSyncNoFitTracker::is_confirmed_no_fit(
                        f.evaluated_pairs,
                        f.no_fit_pairs,
                        f.ranked_references as i32,
                        f.abandoned,
                    )
                });
            report(if confirmed_no_fit {
                AutoSyncAnalysisOutcome::NoFit
            } else {
                AutoSyncAnalysisOutcome::Inconclusive
            });
            return None;
        };

        let family = &scheduler.families[winning_family];
        let representative = &family.members[0];
        let winning_member = family.members.iter().min_by_key(|m| m.index).unwrap_or(representative);
        let member_match = if winning_member.index == representative.index {
            winning_match
        } else {
            reuse_shift_equivalent_match(&winning_match, &representative.loaded.cues, &winning_member.loaded.cues)
                .unwrap_or(winning_match)
        };
        let url = winning_member.candidate.url.clone();
        let headers = if url == selected_subtitle_url {
            selected_subtitle_headers.clone()
        } else {
            candidates.iter().find(|c| c.url == url).map(|c| c.headers.clone()).unwrap_or_default()
        };
        Some(AutoSyncResolvedTimeline {
            subtitle_url: url,
            subtitle_headers: headers,
            subtitle_body: Some(winning_member.loaded.raw_body.clone()),
            timeline: member_match.timeline,
        })
    }

    /// Kotlin `synchronized(referenceActivityLock)` around the cache.
    pub fn prepared_reference_activity(
        &self,
        track: &ReferenceTrack,
        cache: &mut HashMap<String, Option<Arc<PreparedActivity>>>,
    ) -> Option<Arc<PreparedActivity>> {
        prepared_reference_activity_impl(track, cache)
    }

    pub async fn download_subtitle_body(
        &self,
        url: &str,
        headers: &HashMap<String, String>,
        language_hint: Option<&str>,
    ) -> anyhow::Result<String> {
        download_body(&self.inner.core, url, headers, language_hint).await
    }

    pub fn is_sdh_reference_track(&self, track: &ReferenceTrack) -> bool {
        is_sdh_reference_track_impl(track)
    }
}
