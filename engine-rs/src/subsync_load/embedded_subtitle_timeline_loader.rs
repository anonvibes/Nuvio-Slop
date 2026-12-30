//! EmbeddedSubtitleTimelineLoader.kt: reads subtitle cue timings from the video container index
//! (Matroska cues / MP4 moov) via HTTP range requests. Best effort.

use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use parking_lot::Mutex;
use tokio::sync::watch;

use super::{
    auto_sync_http_get, auto_sync_nano_time, auto_sync_put_if_absent, AutoSyncHttpClientKind, AutoSyncHttpResponse,
    AutoSyncLruCache, AutoSyncTrackFlags, Mp4SubtitleCodec, Mp4SubtitleSampleTable, Mp4SubtitleSampleTables,
};
use crate::core::Core;
use crate::player_settings::SubtitleSyncCue;
use crate::subsync_auto::{AutoSyncAssDialogueFilter, ReferenceTrack};

const TOTAL_TIMEOUT_MS: i64 = 7_000;
const INITIAL_PROBE_BYTES: usize = 512 * 1024;
const HEADER_PROBE_BYTES: usize = 64;
const METADATA_ELEMENT_PROBE_BYTES: usize = 16 * 1024;
const CUES_FALLBACK_PROBE_BYTES: usize = 128 * 1024;
const MAX_CUES_DIRECT_FETCH_BYTES: usize = 2 * 1024 * 1024;
const MAX_MP4_DIRECT_MOOV_BYTES: usize = 4 * 1024 * 1024;
const TAIL_PROBE_BYTES: usize = 4 * 1024 * 1024;
const MAX_SEEK_HEAD_BYTES: usize = 2 * 1024 * 1024;
const MAX_INFO_BYTES: usize = 512 * 1024;
const MAX_TRACKS_BYTES: usize = 4 * 1024 * 1024;
const MAX_CUES_BYTES: usize = 8 * 1024 * 1024;
const MAX_TOTAL_DOWNLOAD_BYTES: i64 = 24 * 1024 * 1024;
const MAX_RANGE_REQUESTS: u32 = 16;
const MAX_SEEK_HEAD_HOPS: u32 = 4;
const DEFAULT_TIMESTAMP_SCALE_NS: i64 = 1_000_000;
const DEFAULT_CUE_DURATION_MS: i64 = 5_000;
const LAST_MKV_CUE_ESTIMATED_DURATION_MS: i64 = 2_000;
const MAX_MKV_INTER_CUE_ESTIMATED_DURATION_MS: i64 = 4_000;
const PGS_SILENCE_BOUNDARY_MS: i64 = 10_000;
const PGS_MIN_DISPLAY_DURATION_MS: i64 = 150;
const PGS_MAX_DISPLAY_DURATION_MS: i64 = 10_000;
const PGS_MIN_EXPLICIT_DIALOGUE_DURATION_MS: i64 = 400;
const MATROSKA_PGS_CODEC_ID: &str = "S_HDMV/PGS";
const MATROSKA_ASS_CODEC_IDS: [&str; 4] = ["S_TEXT/ASS", "S_TEXT/SSA", "S_ASS", "S_SSA"];
const MIN_INDEXED_CUES: usize = 8;
const MIN_INDEXED_SPAN_MS: i64 = 30_000;
const MAX_CACHE_ENTRIES: usize = 2;
const NEGATIVE_CACHE_TTL_MS: i64 = 120_000;
const MAX_MP4_MOOV_BYTES: i64 = 24 * 1024 * 1024;
const MAX_MP4_TOP_LEVEL_BOXES: u32 = 64;
const MP4_BOX_HEADER_BYTES: usize = 16;
const MP4_TYPE_MOOV: i32 = i32::from_be_bytes(*b"moov");

// Top-level Matroska/EBML IDs.
const ID_SEGMENT: i64 = 0x18538067;
const ID_SEEK_HEAD: i64 = 0x114D9B74;
const ID_INFO: i64 = 0x1549A966;
const ID_TRACKS: i64 = 0x1654AE6B;
const ID_CUES: i64 = 0x1C53BB6B;
const ID_CLUSTER: i64 = 0x1F43B675;

// SeekHead.
const ID_SEEK: i64 = 0x4DBB;
const ID_SEEK_ID: i64 = 0x53AB;
const ID_SEEK_POSITION: i64 = 0x53AC;

// Info.
const ID_TIMESTAMP_SCALE: i64 = 0x2AD7B1;

// Tracks.
const ID_TRACK_ENTRY: i64 = 0xAE;
const ID_TRACK_NUMBER: i64 = 0xD7;
const ID_TRACK_TYPE: i64 = 0x83;
const ID_FLAG_FORCED: i64 = 0x55AA;
const ID_FLAG_HEARING_IMPAIRED: i64 = 0x55AB;
const ID_FLAG_VISUAL_IMPAIRED: i64 = 0x55AC;
const ID_FLAG_TEXT_DESCRIPTIONS: i64 = 0x55AD;
const ID_FLAG_COMMENTARY: i64 = 0x55AF;
const ID_NAME: i64 = 0x536E;
const ID_LANGUAGE: i64 = 0x22B59C;
const ID_LANGUAGE_IETF: i64 = 0x22B59D;
const ID_CODEC_ID: i64 = 0x86;
const TRACK_TYPE_SUBTITLE: i64 = 17;

// Cues.
const ID_CUE_POINT: i64 = 0xBB;
const ID_CUE_TIME: i64 = 0xB3;
const ID_CUE_TRACK_POSITIONS: i64 = 0xB7;
const ID_CUE_TRACK: i64 = 0xF7;
const ID_CUE_DURATION: i64 = 0xB2;

#[derive(Clone, Debug, PartialEq)]
pub struct IndexedEmbeddedTimeline {
    pub tracks: Vec<ReferenceTrack>,
    pub source: String,
    pub skip_live_fallback_wait: bool,
    pub no_subtitle_tracks: bool,
}

#[derive(Clone)]
struct CachedLoadResult {
    timeline: Option<IndexedEmbeddedTimeline>,
    created_at_ns: i64,
}

/// None while the owning load runs; a dropped sender means it was cancelled.
type InFlight = watch::Receiver<Option<Option<IndexedEmbeddedTimeline>>>;

struct LoaderState {
    cache: AutoSyncLruCache<String, CachedLoadResult>,
    in_flight: HashMap<String, (u64, InFlight)>,
}

struct Shared {
    core: Arc<Core>,
    state: Mutex<LoaderState>,
    next_load_id: AtomicU64,
}

/// Removes the owner's in-flight entry, also when the owning future is dropped.
struct InFlightGuard<'a> {
    shared: &'a Shared,
    key: &'a str,
    id: u64,
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        self.shared.remove_in_flight(self.key, self.id);
    }
}

struct RangeResponse {
    bytes: Vec<u8>,
    total_length: Option<i64>,
}

struct RangeStats {
    requests: u32,
    bytes_downloaded: i64,
    deadline_ns: i64,
    max_bytes: i64,
    max_requests: u32,
}

impl RangeStats {
    fn remaining_budget_ms(&self) -> i64 {
        ((self.deadline_ns - auto_sync_nano_time()) / 1_000_000).max(0)
    }

    fn remaining_byte_budget(&self) -> i64 {
        (self.max_bytes - self.bytes_downloaded).max(0)
    }

    fn can_request(&self, length: usize) -> bool {
        length > 0
            && self.requests < self.max_requests
            && length as i64 <= self.remaining_byte_budget()
            && self.remaining_budget_ms() > 0
    }
}

struct Source<'a> {
    url: &'a str,
    headers: &'a HashMap<String, String>,
}

#[derive(Clone, Copy)]
struct EbmlElement {
    id: i64,
    size: Option<i64>,
    data_start: usize,
    header_size: usize,
}

impl EbmlElement {
    fn end_within(&self, limit: usize) -> Option<usize> {
        let size = self.size?;
        if !(0..=i64::from(i32::MAX)).contains(&size) {
            return None;
        }
        let end = self.data_start as i64 + size;
        (end <= limit as i64).then_some(end as usize)
    }
}

struct MatroskaSubtitleTrack {
    number: i32,
    name: Option<String>,
    language: Option<String>,
    language_ietf: Option<String>,
    codec_id: Option<String>,
    forced: bool,
    hearing_impaired: bool,
    visual_impaired: bool,
    text_descriptions: bool,
    commentary: bool,
}

impl MatroskaSubtitleTrack {
    fn is_pgs(&self) -> bool {
        self.codec_id.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(MATROSKA_PGS_CODEC_ID))
    }
}

struct IndexedSubtitleTimeline {
    cues: Vec<SubtitleSyncCue>,
    estimated_end_starts_ms: HashSet<i64>,
}

struct Mp4BoxLocation {
    position: i64,
    size: i64,
    prefetched_bytes: Option<Vec<u8>>,
}

#[derive(Clone, Copy)]
struct Mp4BoxHeader {
    kind: i32,
    size: i64,
}

fn cue(start_time_ms: i64, end_time_ms: i64) -> SubtitleSyncCue {
    SubtitleSyncCue { start_time_ms, end_time_ms, text: String::new() }
}

fn not_blank(value: &Option<String>) -> Option<String> {
    value.clone().filter(|v| !v.trim().is_empty())
}

pub struct EmbeddedSubtitleTimelineLoader {
    shared: Arc<Shared>,
}

impl EmbeddedSubtitleTimelineLoader {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            shared: Arc::new(Shared {
                core,
                state: Mutex::new(LoaderState {
                    cache: AutoSyncLruCache::new(MAX_CACHE_ENTRIES),
                    in_flight: HashMap::new(),
                }),
                next_load_id: AtomicU64::new(1),
            }),
        }
    }

    /// Starts loading the index in the background so a later `load` finds it cached or joins it.
    /// (Kotlin's `scope` parameter becomes `tokio::spawn`.)
    pub fn prefetch(&self, source_url: &str, source_headers: &HashMap<String, String>) {
        let shared = self.shared.clone();
        let url = source_url.to_string();
        let headers = source_headers.clone();
        tokio::spawn(async move {
            if let Some(loaded) = shared.load(&url, &headers).await {
                if !loaded.tracks.is_empty() {
                    shared.core.app().subsync_auto.automatic_subtitle_sync.warm_indexed_references(&loaded).await;
                }
            }
        });
    }

    pub async fn load(
        &self,
        source_url: &str,
        source_headers: &HashMap<String, String>,
    ) -> Option<IndexedEmbeddedTimeline> {
        self.shared.load(source_url, source_headers).await
    }

    pub fn is_matroska_ass_codec(codec_id: Option<&str>) -> bool {
        codec_id.is_some_and(|id| MATROSKA_ASS_CODEC_IDS.iter().any(|known| id.eq_ignore_ascii_case(known)))
    }
}

fn starts_with_ignore_case(value: &str, prefix: &str) -> bool {
    value.as_bytes().get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix.as_bytes()))
}

impl Shared {
    async fn load(&self, source_url: &str, source_headers: &HashMap<String, String>) -> Option<IndexedEmbeddedTimeline> {
        if !starts_with_ignore_case(source_url, "http://") && !starts_with_ignore_case(source_url, "https://") {
            return None;
        }
        let mut sorted: Vec<(&String, &String)> = source_headers.iter().collect();
        sorted.sort();
        let cache_key = format!("{source_url}#{sorted:?}");

        loop {
            let (sender, receiver) = watch::channel(None);
            let id = self.next_load_id.fetch_add(1, Ordering::Relaxed);
            let (active_id, mut active) = {
                let mut state = self.state.lock();
                if let Some(cached) = state.cache.get(&cache_key) {
                    if cached.timeline.is_some() {
                        return cached.timeline;
                    }
                    let age_ms = (auto_sync_nano_time() - cached.created_at_ns).max(0) / 1_000_000;
                    if age_ms < NEGATIVE_CACHE_TTL_MS {
                        return None;
                    }
                    state.cache.remove(&cache_key);
                }
                state.in_flight.entry(cache_key.clone()).or_insert((id, receiver)).clone()
            };

            if active_id == id {
                let _guard = InFlightGuard { shared: self, key: &cache_key, id };
                let loaded = self.load_and_cache(&cache_key, source_url, source_headers).await;
                sender.send_replace(Some(loaded.clone()));
                return loaded;
            }

            match active.wait_for(Option::is_some).await {
                Ok(value) => return value.clone().flatten(),
                // The owning load was cancelled (e.g. its player closed): load for this caller.
                Err(_) => self.remove_in_flight(&cache_key, active_id),
            };
        }
    }

    fn remove_in_flight(&self, key: &str, id: u64) {
        let mut state = self.state.lock();
        if state.in_flight.get(key).is_some_and(|(owner, _)| *owner == id) {
            state.in_flight.remove(key);
        }
    }

    fn cache_result(&self, cache_key: &str, timeline: Option<IndexedEmbeddedTimeline>) {
        let entry = CachedLoadResult { timeline, created_at_ns: auto_sync_nano_time() };
        self.state.lock().cache.set(cache_key.to_string(), entry);
    }

    async fn load_and_cache(
        &self,
        cache_key: &str,
        source_url: &str,
        source_headers: &HashMap<String, String>,
    ) -> Option<IndexedEmbeddedTimeline> {
        let source = Source { url: source_url, headers: source_headers };
        let work = AssertUnwindSafe(self.load_matroska_cue_index(&source)).catch_unwind();
        match tokio::time::timeout(Duration::from_millis(TOTAL_TIMEOUT_MS as u64), work).await {
            // A transient deadline is not evidence that the container is unsupported.
            Err(_) => None,
            Ok(Ok(Ok(loaded))) => {
                self.cache_result(cache_key, loaded.clone());
                loaded
            }
            Ok(Ok(Err(error))) => {
                // A network error says nothing about the container either.
                let network = error.downcast_ref::<reqwest::Error>().is_some_and(|e| !e.is_builder())
                    || error.downcast_ref::<std::io::Error>().is_some();
                if !network {
                    self.cache_result(cache_key, None);
                }
                None
            }
            Ok(Err(_panic)) => {
                self.cache_result(cache_key, None);
                None
            }
        }
    }

    async fn load_matroska_cue_index(&self, source: &Source<'_>) -> anyhow::Result<Option<IndexedEmbeddedTimeline>> {
        let mut stats = RangeStats {
            requests: 0,
            bytes_downloaded: 0,
            deadline_ns: auto_sync_nano_time() + TOTAL_TIMEOUT_MS * 1_000_000,
            max_bytes: MAX_TOTAL_DOWNLOAD_BYTES,
            max_requests: MAX_RANGE_REQUESTS,
        };
        let Some(initial) = self.fetch_range(source, 0, INITIAL_PROBE_BYTES, &mut stats, false).await? else {
            return Ok(None);
        };

        let Some(segment) = find_segment(&initial.bytes) else {
            return self.load_mp4_sample_table_index(source, &initial, &mut stats).await;
        };

        let segment_data_start = segment.data_start as i64;
        let direct = find_initial_top_level_positions(&initial.bytes, segment);
        let total_length = initial.total_length;

        // Resolve SeekHead chains. SeekPosition is relative to Segment payload start.
        let mut resolved: HashMap<i64, i64> = direct.clone();
        let mut queue = std::collections::VecDeque::new();
        if let Some(&position) = direct.get(&ID_SEEK_HEAD) {
            queue.push_back(position);
        }
        let mut visited = HashSet::new();
        let mut hops = 0;
        while hops < MAX_SEEK_HEAD_HOPS {
            let Some(position) = queue.pop_front() else { break };
            if !visited.insert(position) {
                continue;
            }
            hops += 1;

            let Some(bytes) = self
                .element(source, &initial.bytes, position, ID_SEEK_HEAD, MAX_SEEK_HEAD_BYTES, &mut stats, total_length)
                .await?
            else {
                continue;
            };
            for (id, relative) in parse_seek_head(&bytes) {
                let absolute = segment_data_start.wrapping_add(relative);
                auto_sync_put_if_absent(&mut resolved, id, absolute);
                if id == ID_SEEK_HEAD {
                    queue.push_back(absolute);
                }
            }
        }

        let timestamp_scale_ns = match resolved.get(&ID_INFO) {
            Some(&position) => self
                .element(source, &initial.bytes, position, ID_INFO, MAX_INFO_BYTES, &mut stats, total_length)
                .await?
                .map_or(DEFAULT_TIMESTAMP_SCALE_NS, |bytes| parse_timestamp_scale_ns(&bytes)),
            None => DEFAULT_TIMESTAMP_SCALE_NS,
        };

        let Some(&tracks_position) = resolved.get(&ID_TRACKS) else { return Ok(None) };
        let Some(tracks_bytes) = self
            .element(source, &initial.bytes, tracks_position, ID_TRACKS, MAX_TRACKS_BYTES, &mut stats, total_length)
            .await?
        else {
            return Ok(None);
        };
        let subtitle_tracks = parse_subtitle_tracks(&tracks_bytes);
        if subtitle_tracks.is_empty() {
            return Ok(Some(IndexedEmbeddedTimeline {
                tracks: Vec::new(),
                source: "matroska-no-subtitle-tracks".to_string(),
                skip_live_fallback_wait: true,
                no_subtitle_tracks: true,
            }));
        }

        let mut parsed = None;
        if let Some(&position) = resolved.get(&ID_CUES) {
            parsed = self
                .element(source, &initial.bytes, position, ID_CUES, MAX_CUES_BYTES, &mut stats, total_length)
                .await?
                .map(|bytes| parse_subtitle_cue_timelines(&bytes, &subtitle_tracks, timestamp_scale_ns));
        }
        if parsed.is_none() {
            parsed = self
                .find_and_parse_cues_near_file_end(source, total_length, &subtitle_tracks, timestamp_scale_ns, &mut stats)
                .await?;
        }
        let Some(parsed) = parsed else { return Ok(None) };

        if subtitle_tracks.iter().all(|t| parsed.get(&t.number).map_or(true, |p| p.cues.is_empty())) {
            return Ok(Some(IndexedEmbeddedTimeline {
                tracks: Vec::new(),
                source: "matroska-cues-no-subtitle-entries".to_string(),
                skip_live_fallback_wait: true,
                no_subtitle_tracks: false,
            }));
        }

        let mut reference_tracks = Vec::new();
        for track in &subtitle_tracks {
            let Some(timeline) = parsed.get(&track.number) else { continue };
            // Cues are already sorted and deduplicated by start time.
            // ASS/SSA tracks index every sign and karaoke event along with the dialogue.
            let cues = if EmbeddedSubtitleTimelineLoader::is_matroska_ass_codec(track.codec_id.as_deref()) {
                AutoSyncAssDialogueFilter::indexed_dialogue_cues(&timeline.cues, &timeline.estimated_end_starts_ms)
            } else {
                timeline.cues.clone()
            };
            if cues.len() < MIN_INDEXED_CUES {
                continue;
            }
            let (Some(first), Some(last)) = (cues.first(), cues.last()) else { continue };
            if last.start_time_ms.saturating_sub(first.start_time_ms) < MIN_INDEXED_SPAN_MS {
                continue;
            }

            let selection_flags = if track.forced { AutoSyncTrackFlags::SELECTION_FLAG_FORCED } else { 0 };
            let mut role_flags = 0;
            if track.commentary {
                role_flags |= AutoSyncTrackFlags::ROLE_FLAG_COMMENTARY;
            }
            if track.hearing_impaired {
                role_flags |= AutoSyncTrackFlags::ROLE_FLAG_DESCRIBES_MUSIC_AND_SOUND;
            }
            if track.visual_impaired || track.text_descriptions {
                role_flags |= AutoSyncTrackFlags::ROLE_FLAG_DESCRIBES_VIDEO;
            }

            reference_tracks.push(ReferenceTrack {
                key: format!("mkv-cues:{}", track.number),
                language: not_blank(&track.language_ietf).or_else(|| not_blank(&track.language)),
                label: Some(not_blank(&track.name).unwrap_or_else(|| build_fallback_track_label(track))),
                cues,
                selection_flags,
                role_flags,
                generation: -1,
                estimated_end_starts_ms: timeline.estimated_end_starts_ms.clone(),
            });
        }

        if reference_tracks.is_empty() {
            return Ok(None);
        }
        Ok(Some(IndexedEmbeddedTimeline {
            tracks: reference_tracks,
            source: "matroska-cues".to_string(),
            skip_live_fallback_wait: false,
            no_subtitle_tracks: false,
        }))
    }

    /// MP4/MOV: the complete subtitle timing lives in moov, so mdat is never scanned.
    async fn load_mp4_sample_table_index(
        &self,
        source: &Source<'_>,
        initial: &RangeResponse,
        stats: &mut RangeStats,
    ) -> anyhow::Result<Option<IndexedEmbeddedTimeline>> {
        let Some(location) = self.find_mp4_moov(source, initial, stats).await? else { return Ok(None) };
        if location.size <= 0 || location.size > MAX_MP4_MOOV_BYTES {
            return Ok(None);
        }
        let Some(moov_end) = location.position.checked_add(location.size) else { return Ok(None) };
        let size = location.size as usize;

        let moov: Vec<u8> = match location.prefetched_bytes {
            Some(mut prefetched) if prefetched.len() >= size => {
                prefetched.truncate(size);
                prefetched
            }
            _ if moov_end <= initial.bytes.len() as i64 => {
                initial.bytes[location.position as usize..moov_end as usize].to_vec()
            }
            Some(mut already) if !already.is_empty() => {
                let start = location.position + already.len() as i64;
                let wanted = size - already.len();
                let Some(remainder) = self.fetch_range(source, start, wanted, stats, true).await? else {
                    return Ok(None);
                };
                already.extend_from_slice(&remainder.bytes);
                already
            }
            _ => {
                let Some(fetched) = self.fetch_range(source, location.position, size, stats, true).await? else {
                    return Ok(None);
                };
                fetched.bytes
            }
        };

        let Some(index) = Mp4SubtitleSampleTables::parse(&moov) else { return Ok(None) };
        if !index.has_text_tracks {
            return Ok(Some(IndexedEmbeddedTimeline {
                tracks: Vec::new(),
                source: "mp4-no-text-tracks".to_string(),
                skip_live_fallback_wait: true,
                no_subtitle_tracks: true,
            }));
        }
        let tracks: Vec<ReferenceTrack> = index.tables.iter().filter_map(build_mp4_reference_track).collect();
        if tracks.is_empty() {
            return Ok(None);
        }
        Ok(Some(IndexedEmbeddedTimeline {
            tracks,
            source: "mp4-sample-table".to_string(),
            skip_live_fallback_wait: false,
            no_subtitle_tracks: false,
        }))
    }

    /// Jump over top-level boxes by declared size; a huge mdat costs only its header.
    async fn find_mp4_moov(
        &self,
        source: &Source<'_>,
        initial: &RangeResponse,
        stats: &mut RangeStats,
    ) -> anyhow::Result<Option<Mp4BoxLocation>> {
        let mut position = 0i64;
        let mut box_count = 0;
        let mut first_box = true;
        let mut tail_start = -1i64;
        let mut tail: Option<Vec<u8>> = None;
        let header_bytes_needed = MP4_BOX_HEADER_BYTES as i64;

        while box_count < MAX_MP4_TOP_LEVEL_BOXES {
            box_count += 1;
            let total_length = initial.total_length;
            if total_length.is_some_and(|total| position >= total) {
                return Ok(None);
            }
            let extends_to_end = total_length.map(|t| t - position).filter(|&n| n > 0).unwrap_or(i64::MAX);

            let in_initial = position >= 0
                && position <= i64::from(i32::MAX)
                && position + header_bytes_needed <= initial.bytes.len() as i64;

            let cached_offset = match &tail {
                Some(bytes) if position >= tail_start => {
                    let offset = position - tail_start;
                    let fits = offset <= i64::from(i32::MAX)
                        && (offset + header_bytes_needed <= bytes.len() as i64
                            || (total_length.is_some_and(|t| tail_start + bytes.len() as i64 >= t)
                                && offset + 8 <= bytes.len() as i64));
                    fits.then_some(offset as usize)
                }
                _ => None,
            };

            let header = if in_initial {
                read_mp4_box_header(&initial.bytes, position as usize, extends_to_end)
            } else if let (Some(bytes), Some(offset)) = (&tail, cached_offset) {
                read_mp4_box_header(bytes, offset, extends_to_end)
            } else {
                // Near EOF (typical trailing moov after mdat), fetch the tail once and reuse it
                // across any trailer boxes before moov.
                let remaining = total_length.map(|t| t - position).filter(|&n| n > 0);
                let request_length = match remaining {
                    Some(n) if n <= MAX_MP4_DIRECT_MOOV_BYTES as i64 && n <= stats.remaining_byte_budget() => n as usize,
                    _ => MP4_BOX_HEADER_BYTES,
                };
                let Some(fetched) = self.fetch_range(source, position, request_length, stats, false).await? else {
                    return Ok(None);
                };
                let header = read_mp4_box_header(&fetched.bytes, 0, extends_to_end);
                if fetched.bytes.len() > MP4_BOX_HEADER_BYTES {
                    tail_start = position;
                    tail = Some(fetched.bytes);
                }
                header
            };
            let Some(header) = header else { return Ok(None) };

            if first_box {
                if !is_plausible_mp4_top_level_type(header.kind) {
                    return Ok(None);
                }
                first_box = false;
            }

            if header.kind == MP4_TYPE_MOOV {
                let prefetched = match &tail {
                    Some(bytes) if position >= tail_start && position - tail_start < bytes.len() as i64 => {
                        let offset = (position - tail_start) as usize;
                        let end = bytes.len().min(offset + header.size.min(bytes.len() as i64) as usize);
                        (offset < end).then(|| bytes[offset..end].to_vec())
                    }
                    _ => None,
                };
                return Ok(Some(Mp4BoxLocation { position, size: header.size, prefetched_bytes: prefetched }));
            }
            if header.size <= 0 {
                return Ok(None);
            }
            let Some(next) = position.checked_add(header.size) else { return Ok(None) };
            position = next;
        }
        Ok(None)
    }

    async fn find_and_parse_cues_near_file_end(
        &self,
        source: &Source<'_>,
        total_length: Option<i64>,
        subtitle_tracks: &[MatroskaSubtitleTrack],
        timestamp_scale_ns: i64,
        stats: &mut RangeStats,
    ) -> anyhow::Result<Option<HashMap<i32, IndexedSubtitleTimeline>>> {
        let Some(file_length) = total_length.filter(|&n| n > INITIAL_PROBE_BYTES as i64) else { return Ok(None) };
        let start = (INITIAL_PROBE_BYTES as i64).max(file_length - TAIL_PROBE_BYTES as i64);
        let tail_length = (file_length - start).min(TAIL_PROBE_BYTES as i64) as usize;
        let Some(tail) = self.fetch_range(source, start, tail_length, stats, false).await? else { return Ok(None) };

        for relative in find_element_id_offsets(&tail.bytes, ID_CUES).into_iter().rev() {
            let cues = match extract_element_from_initial_probe(&tail.bytes, relative as i64, ID_CUES, MAX_CUES_BYTES) {
                Some(bytes) => Some(bytes),
                None => {
                    let absolute = start + relative as i64;
                    self.fetch_element_at(source, absolute, ID_CUES, MAX_CUES_BYTES, stats, Some(file_length)).await?
                }
            };
            let Some(cues) = cues else { continue };
            let parsed = parse_subtitle_cue_timelines(&cues, subtitle_tracks, timestamp_scale_ns);
            if parsed.values().any(|t| t.cues.len() >= MIN_INDEXED_CUES) {
                return Ok(Some(parsed));
            }
        }
        Ok(None)
    }

    /// The element from the initial probe when it is complete there, otherwise fetched.
    #[allow(clippy::too_many_arguments)]
    async fn element(
        &self,
        source: &Source<'_>,
        initial_bytes: &[u8],
        position: i64,
        expected_id: i64,
        max_element_bytes: usize,
        stats: &mut RangeStats,
        total_length: Option<i64>,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        if let Some(bytes) = extract_element_from_initial_probe(initial_bytes, position, expected_id, max_element_bytes) {
            return Ok(Some(bytes));
        }
        self.fetch_element_at(source, position, expected_id, max_element_bytes, stats, total_length).await
    }

    async fn fetch_element_at(
        &self,
        source: &Source<'_>,
        position: i64,
        expected_id: i64,
        max_element_bytes: usize,
        stats: &mut RangeStats,
        total_length: Option<i64>,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        if position < 0 {
            return Ok(None);
        }
        let budget = stats.remaining_byte_budget().min(i64::from(i32::MAX)) as usize;
        if budget == 0 {
            return Ok(None);
        }

        let remaining = total_length.map(|t| t - position).filter(|&n| n > 0);
        let limit = max_element_bytes.min(budget);
        let probe_length = match remaining {
            Some(n) if expected_id == ID_CUES && n <= MAX_CUES_DIRECT_FETCH_BYTES as i64 => (n as usize).min(limit),
            _ if expected_id == ID_CUES => CUES_FALLBACK_PROBE_BYTES.min(limit),
            Some(n) if n <= METADATA_ELEMENT_PROBE_BYTES as i64 => (n as usize).min(limit),
            _ => METADATA_ELEMENT_PROBE_BYTES.min(limit),
        }
        .max(HEADER_PROBE_BYTES.min(budget));

        let Some(probe) = self.fetch_range(source, position, probe_length, stats, false).await? else {
            return Ok(None);
        };
        let mut bytes = probe.bytes;
        let Some(header) = read_element(&bytes, 0, bytes.len()) else { return Ok(None) };
        let Some(size) = header.size.filter(|_| header.id == expected_id) else { return Ok(None) };
        let total = header.header_size as i64 + size;
        if total <= 0 || total > max_element_bytes as i64 {
            return Ok(None);
        }

        let total = total as usize;
        if total <= bytes.len() {
            bytes.truncate(total);
            return Ok(Some(bytes));
        }
        if (total - bytes.len()) as i64 > stats.remaining_byte_budget() {
            return Ok(None);
        }

        // Fetch only the unread tail; loop for proxies that cap single 206 responses.
        while bytes.len() < total {
            let start = position + bytes.len() as i64;
            let wanted = total - bytes.len();
            let Some(chunk) = self.fetch_range(source, start, wanted, stats, false).await? else { return Ok(None) };
            if chunk.bytes.is_empty() {
                return Ok(None);
            }
            bytes.extend_from_slice(&chunk.bytes[..chunk.bytes.len().min(wanted)]);
        }
        Ok(Some(bytes))
    }

    async fn fetch_range(
        &self,
        source: &Source<'_>,
        start: i64,
        length: usize,
        stats: &mut RangeStats,
        require_exact_length: bool,
    ) -> anyhow::Result<Option<RangeResponse>> {
        if length == 0 || start < 0 || !stats.can_request(length) {
            return Ok(None);
        }
        let Some(end) = start.checked_add(length as i64 - 1) else { return Ok(None) };

        const DROPPED: [&str; 4] = ["Range", "Accept-Encoding", "Content-Length", "Host"];
        let mut headers: HashMap<String, String> = source
            .headers
            .iter()
            .filter(|(name, _)| !DROPPED.iter().any(|d| name.eq_ignore_ascii_case(d)))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        headers.insert("Range".to_string(), format!("bytes={start}-{end}"));
        headers.insert("Accept-Encoding".to_string(), "identity".to_string());

        let budget_ms = stats.remaining_budget_ms();
        if budget_ms <= 0 {
            return Ok(None);
        }

        stats.requests += 1;
        auto_sync_http_get(
            &self.core,
            source.url,
            &headers,
            AutoSyncHttpClientKind::ContainerIndex,
            Some(budget_ms.clamp(1, 5_000)),
            |response| read_range_response(response, start, length, require_exact_length, stats),
        )
        .await
    }
}

async fn read_range_response(
    mut current: AutoSyncHttpResponse,
    start: i64,
    length: usize,
    require_exact_length: bool,
    stats: &mut RangeStats,
) -> anyhow::Result<Option<RangeResponse>> {
    if !(200..=299).contains(&current.status) || (start > 0 && current.status != 206) {
        return Ok(None);
    }
    let content_range = parse_content_range(current.header("Content-Range"));
    if current.status == 206 && content_range.as_ref().map_or(true, |(range_start, _)| *range_start != Some(start)) {
        return Ok(None);
    }

    let mut bytes = vec![0u8; length];
    let mut offset = 0;
    while offset < length {
        if stats.remaining_budget_ms() <= 0 || stats.remaining_byte_budget() <= 0 {
            return Ok(None);
        }
        let allowed = (length - offset).min(stats.remaining_byte_budget().min(i64::from(i32::MAX)) as usize);
        let read = current.body.read(&mut bytes, offset, allowed).await?;
        if read < 0 {
            break;
        }
        offset += read as usize;
        stats.bytes_downloaded += i64::from(read);
    }
    if offset == 0 || (require_exact_length && offset != length) {
        return Ok(None);
    }
    bytes.truncate(offset);

    let total_length = content_range.and_then(|(_, total)| total).or_else(|| {
        if current.status == 200 {
            current.header("Content-Length").and_then(|v| v.parse().ok())
        } else {
            None
        }
    });
    Ok(Some(RangeResponse { bytes, total_length }))
}

/// (start, total) of a `Content-Range: bytes a-b/total` header.
fn parse_content_range(value: Option<&str>) -> Option<(Option<i64>, Option<i64>)> {
    let trimmed = value?.trim();
    if !starts_with_ignore_case(trimmed, "bytes ") {
        return None;
    }
    let (bounds, total) = trimmed.split_once(' ')?.1.split_once('/')?;
    let mut parts = bounds.splitn(2, '-');
    let start: Option<i64> = parts.next().and_then(|v| v.parse().ok());
    let end: Option<i64> = parts.next().and_then(|v| v.parse().ok());
    if let (Some(start), Some(end)) = (start, end) {
        if end < start {
            return None;
        }
    }
    Some((start, total.parse().ok()))
}

fn build_mp4_reference_track(table: &Mp4SubtitleSampleTable) -> Option<ReferenceTrack> {
    let count = table.sample_count();
    let mut cues = Vec::with_capacity(count);
    for index in 0..count {
        if is_empty_mp4_subtitle_sample(table.codec, *table.sizes.get(index)?) {
            continue;
        }
        let start_us = table.timestamps_us[index];
        if start_us < 0 {
            continue;
        }
        let next_us = table.timestamps_us.get(index + 1).copied().unwrap_or(table.duration_us);
        let end_us = if next_us <= start_us {
            start_us.saturating_add(DEFAULT_CUE_DURATION_MS * 1_000)
        } else {
            next_us
        };
        let start_ms = start_us / 1_000;
        cues.push(cue(start_ms, (start_ms + 1).max(end_us / 1_000)));
    }

    cues.sort_by_key(|c| c.start_time_ms);
    cues.dedup_by_key(|c| c.start_time_ms);
    if cues.len() < MIN_INDEXED_CUES {
        return None;
    }
    if cues.last()?.start_time_ms - cues.first()?.start_time_ms < MIN_INDEXED_SPAN_MS {
        return None;
    }

    let language = not_blank(&table.language);
    // MP4 sample entries carry no label or selection/role flags.
    Some(ReferenceTrack {
        key: format!("mp4-samples:{}", table.track_id),
        label: Some(format!("{} [Full]", language.as_deref().unwrap_or("Subtitle"))),
        language,
        cues,
        selection_flags: 0,
        role_flags: 0,
        generation: -1,
        estimated_end_starts_ms: HashSet::new(),
    })
}

/// Gap samples stay as timing boundaries but are not dialogue cues.
fn is_empty_mp4_subtitle_sample(codec: Mp4SubtitleCodec, sample_size: i32) -> bool {
    match codec {
        Mp4SubtitleCodec::Tx3g => sample_size <= 2,
        Mp4SubtitleCodec::Wvtt => sample_size <= 8,
    }
}

fn is_plausible_mp4_top_level_type(kind: i32) -> bool {
    [b"ftyp", b"moov", b"mdat", b"free", b"skip", b"wide", b"pnot", b"uuid", b"pdin", b"moof", b"sidx", b"styp"]
        .iter()
        .any(|name| i32::from_be_bytes(**name) == kind)
}

fn read_mp4_box_header(bytes: &[u8], offset: usize, extends_to_end_size: i64) -> Option<Mp4BoxHeader> {
    let limit = bytes.len();
    if offset.checked_add(8)? > limit {
        return None;
    }
    let size32 = Mp4SubtitleSampleTables::read_u_int32(bytes, offset);
    let kind = Mp4SubtitleSampleTables::read_u_int32(bytes, offset + 4) as i32;
    let mut header_size = 8;
    let size = match size32 {
        0 => extends_to_end_size,
        1 => {
            if offset + 16 > limit {
                return None;
            }
            header_size = 16;
            let value = i64::from_be_bytes(bytes[offset + 8..offset + 16].try_into().ok()?);
            if value < 0 {
                return None;
            }
            value
        }
        other => other,
    };
    (size >= header_size).then_some(Mp4BoxHeader { kind, size })
}

fn find_segment(bytes: &[u8]) -> Option<EbmlElement> {
    let mut position = 0;
    let mut count = 0;
    while position < bytes.len() && count < 32 {
        count += 1;
        let element = read_element(bytes, position, bytes.len())?;
        if element.id == ID_SEGMENT {
            return Some(element);
        }
        position = element.end_within(bytes.len())?;
    }
    None
}

fn find_initial_top_level_positions(bytes: &[u8], segment: EbmlElement) -> HashMap<i64, i64> {
    let mut result = HashMap::new();
    let mut position = segment.data_start;
    let mut count = 0;
    while position < bytes.len() && count < 128 {
        count += 1;
        let Some(element) = read_element(bytes, position, bytes.len()) else { break };
        match element.id {
            ID_SEEK_HEAD | ID_INFO | ID_TRACKS | ID_CUES => {
                auto_sync_put_if_absent(&mut result, element.id, position as i64);
            }
            ID_CLUSTER => break,
            _ => {}
        }
        let Some(end) = element.end_within(bytes.len()) else { break };
        position = end;
    }
    result
}

/// The root element's (data start, end) when it has the expected id.
fn root_of(bytes: &[u8], id: i64) -> Option<(usize, usize)> {
    let root = read_element(bytes, 0, bytes.len()).filter(|r| r.id == id)?;
    Some((root.data_start, root.end_within(bytes.len())?))
}

/// SeekHead entries in file order, first occurrence of each id.
fn parse_seek_head(bytes: &[u8]) -> Vec<(i64, i64)> {
    let mut result: Vec<(i64, i64)> = Vec::new();
    let Some((start, end)) = root_of(bytes, ID_SEEK_HEAD) else { return result };
    let mut seen = HashSet::new();
    for_each_child(bytes, start, end, |seek| {
        if seek.id != ID_SEEK {
            return;
        }
        let Some(seek_end) = seek.end_within(end) else { return };
        let mut target = None;
        let mut position = None;
        for_each_child(bytes, seek.data_start, seek_end, |child| match child.id {
            ID_SEEK_ID => target = read_binary_id(bytes, child),
            ID_SEEK_POSITION => position = read_unsigned(bytes, child),
            _ => {}
        });
        if let (Some(id), Some(position)) = (target, position) {
            if seen.insert(id) {
                result.push((id, position));
            }
        }
    });
    result
}

fn parse_timestamp_scale_ns(bytes: &[u8]) -> i64 {
    let mut scale = DEFAULT_TIMESTAMP_SCALE_NS;
    let Some((start, end)) = root_of(bytes, ID_INFO) else { return scale };
    for_each_child(bytes, start, end, |child| {
        if child.id == ID_TIMESTAMP_SCALE {
            if let Some(value) = read_unsigned(bytes, child).filter(|&v| v > 0) {
                scale = value;
            }
        }
    });
    scale
}

fn parse_subtitle_tracks(bytes: &[u8]) -> Vec<MatroskaSubtitleTrack> {
    let mut result = Vec::new();
    let Some((start, end)) = root_of(bytes, ID_TRACKS) else { return result };

    for_each_child(bytes, start, end, |entry| {
        if entry.id != ID_TRACK_ENTRY {
            return;
        }
        let Some(entry_end) = entry.end_within(end) else { return };
        let mut track = MatroskaSubtitleTrack {
            number: 0,
            name: None,
            language: None,
            language_ietf: None,
            codec_id: None,
            forced: false,
            hearing_impaired: false,
            visual_impaired: false,
            text_descriptions: false,
            commentary: false,
        };
        let mut number = None;
        let mut kind = None;

        for_each_child(bytes, entry.data_start, entry_end, |child| {
            let flag = || read_unsigned(bytes, child) == Some(1);
            match child.id {
                ID_TRACK_NUMBER => number = read_unsigned(bytes, child).map(|v| v as i32),
                ID_TRACK_TYPE => kind = read_unsigned(bytes, child),
                ID_NAME => track.name = read_utf8(bytes, child),
                ID_LANGUAGE => track.language = read_utf8(bytes, child),
                ID_LANGUAGE_IETF => track.language_ietf = read_utf8(bytes, child),
                ID_CODEC_ID => track.codec_id = read_utf8(bytes, child),
                ID_FLAG_FORCED => track.forced = flag(),
                ID_FLAG_HEARING_IMPAIRED => track.hearing_impaired = flag(),
                ID_FLAG_VISUAL_IMPAIRED => track.visual_impaired = flag(),
                ID_FLAG_TEXT_DESCRIPTIONS => track.text_descriptions = flag(),
                ID_FLAG_COMMENTARY => track.commentary = flag(),
                _ => {}
            }
        });

        if let Some(number) = number {
            if kind == Some(TRACK_TYPE_SUBTITLE) {
                track.number = number;
                result.push(track);
            }
        }
    });
    result
}

fn parse_subtitle_cue_timelines(
    cues: &[u8],
    subtitle_tracks: &[MatroskaSubtitleTrack],
    timestamp_scale_ns: i64,
) -> HashMap<i32, IndexedSubtitleTimeline> {
    let mut out = HashMap::new();
    let Some((start, end)) = root_of(cues, ID_CUES) else { return out };

    // (start ms, duration ms; <= 0 means absent) per subtitle track.
    let mut buffers: HashMap<i32, Vec<(i64, i64)>> =
        subtitle_tracks.iter().map(|t| (t.number, Vec::new())).collect();
    // CueTrackPositions met before CueTime (rare in Matroska).
    let mut deferred: Vec<(i32, i64)> = Vec::new();

    for_each_ebml_child(cues, start, end, 1_000_000, |id, point_start, point_end| {
        if id != ID_CUE_POINT {
            return;
        }
        let mut cue_time = None;
        deferred.clear();

        for_each_ebml_child(cues, point_start, point_end, usize::MAX, |id, data_start, data_end| {
            if id == ID_CUE_TIME {
                let ticks = read_unsigned_inline(cues, data_start, data_end - data_start);
                if let Some(ms) = ticks_to_ms(ticks, timestamp_scale_ns) {
                    cue_time = Some(ms);
                }
            } else if id == ID_CUE_TRACK_POSITIONS {
                let mut track_number = -1i32;
                let mut duration_ticks = -1i64;
                for_each_ebml_child(cues, data_start, data_end, usize::MAX, |id, from, to| {
                    let value = read_unsigned_inline(cues, from, to - from);
                    if value >= 0 {
                        if id == ID_CUE_TRACK {
                            track_number = value as i32;
                        } else if id == ID_CUE_DURATION {
                            duration_ticks = value;
                        }
                    }
                });
                if track_number < 0 {
                    return;
                }
                let Some(buffer) = buffers.get_mut(&track_number) else { return };
                let duration_ms = if duration_ticks > 0 {
                    ticks_to_ms(duration_ticks, timestamp_scale_ns).filter(|&v| v > 0).unwrap_or(0)
                } else {
                    0
                };
                match cue_time {
                    Some(time) => buffer.push((time, duration_ms)),
                    None => deferred.push((track_number, duration_ms)),
                }
            }
        });

        if let Some(time) = cue_time {
            for &(track_number, duration_ms) in &deferred {
                if let Some(buffer) = buffers.get_mut(&track_number) {
                    buffer.push((time, duration_ms));
                }
            }
        }
    });

    let mut peer_counts: Vec<usize> = subtitle_tracks
        .iter()
        .filter(|t| !t.is_pgs() && !t.forced && !t.commentary)
        .filter_map(|t| buffers.get(&t.number).map(Vec::len).filter(|&n| n >= MIN_INDEXED_CUES))
        .collect();
    peer_counts.sort_unstable();
    let peer_count = peer_counts.get(peer_counts.len() / 2).copied();

    for (number, mut buffer) in buffers {
        // Stable, so the first of duplicate start times wins.
        buffer.sort_by_key(|&(start, _)| start);
        buffer.dedup_by_key(|&mut (start, _)| start);
        let meta = subtitle_tracks.iter().rev().find(|t| t.number == number);
        let timeline = match meta {
            Some(track) if track.is_pgs() => {
                build_pgs_indexed_timeline(&buffer, if track.forced { None } else { peer_count })
            }
            _ => build_default_indexed_timeline(&buffer),
        };
        out.insert(number, timeline);
    }
    out
}

/// PGS indexes visible and clear display sets, but also back-to-back transitions and rapid
/// multi-object updates. Runs split at long silences are paired directly when clean, otherwise
/// decided by a small OFF_SCREEN / ON_SCREEN DP so one unpaired event never inverts the rest.
fn build_pgs_indexed_timeline(entries: &[(i64, i64)], peer_dialogue_cue_count: Option<usize>) -> IndexedSubtitleTimeline {
    let count = entries.len();
    if count < 2 {
        return IndexedSubtitleTimeline { cues: Vec::new(), estimated_end_starts_ms: HashSet::new() };
    }

    let paired_count = count / 2;
    let plausible = entries.iter().filter(|e| e.1 >= PGS_MIN_EXPLICIT_DIALOGUE_DURATION_MS).count();
    // Treat explicit durations as pre-paired cues only when most are dialogue-length.
    let has_plausible_explicit_durations = plausible as i64 * 4 >= count as i64 * 3;

    let should_pair = match peer_dialogue_cue_count {
        Some(peer) if !has_plausible_explicit_durations => {
            let raw_delta = (count as i64 - peer as i64).abs();
            let paired_delta = (paired_count as i64 - peer as i64).abs();
            paired_delta * 3 <= raw_delta * 2
        }
        _ => !has_plausible_explicit_durations,
    };
    if !should_pair {
        return build_default_indexed_timeline(entries);
    }

    let mut cues = Vec::with_capacity(paired_count + 16);
    let mut estimated = HashSet::new();
    let mut run_start = 0;
    while run_start < count {
        let mut run_end = run_start;
        while run_end + 1 < count && entries[run_end + 1].0.saturating_sub(entries[run_end].0) <= PGS_SILENCE_BOUNDARY_MS {
            run_end += 1;
        }
        emit_pgs_run_cues(&entries[run_start..=run_end], &mut cues, &mut estimated);
        run_start = run_end + 1;
    }
    IndexedSubtitleTimeline { cues, estimated_end_starts_ms: estimated }
}

fn emit_pgs_run_cues(run: &[(i64, i64)], out: &mut Vec<SubtitleSyncCue>, estimated: &mut HashSet<i64>) {
    let len = run.len();
    let display_range = PGS_MIN_DISPLAY_DURATION_MS..=PGS_MAX_DISPLAY_DURATION_MS;
    if len == 1 {
        let (start, explicit) = run[0];
        let duration = if explicit >= PGS_MIN_EXPLICIT_DIALOGUE_DURATION_MS {
            explicit
        } else {
            estimated.insert(start);
            LAST_MKV_CUE_ESTIMATED_DURATION_MS
        };
        out.push(cue(start, start.saturating_add(duration)));
        return;
    }

    // Fast path: clean even-length run where every pair is a normal display -> clear.
    if len % 2 == 0 && run.chunks(2).all(|p| display_range.contains(&p[1].0.saturating_sub(p[0].0))) {
        for pair in run.chunks(2) {
            let (display_start, explicit) = pair[0];
            let clear_start = pair[1].0;
            let end = if explicit >= PGS_MIN_EXPLICIT_DIALOGUE_DURATION_MS && display_start <= i64::MAX - explicit {
                (display_start + explicit).min(clear_start)
            } else {
                clear_start
            };
            if end > display_start {
                out.push(cue(display_start, end));
            }
        }
        return;
    }

    // General path: 2-state DP.
    let mut cost_off = vec![f64::INFINITY; len];
    let mut cost_on = vec![f64::INFINITY; len];
    let mut prev_off_from_on: Vec<Option<usize>> = vec![None; len];
    let mut prev_on_replace = vec![false; len];
    cost_on[0] = 0.0;

    for k in 1..len {
        let dt = run[k].0.saturating_sub(run[k - 1].0);
        let penalty = pgs_duration_penalty(dt);
        if cost_on[k - 1].is_finite() && dt <= PGS_MAX_DISPLAY_DURATION_MS {
            let cost = cost_on[k - 1] + penalty;
            if cost < cost_off[k] {
                cost_off[k] = cost;
                prev_off_from_on[k] = Some(k - 1);
            }
        }
        if k >= 2 && cost_on[k - 2].is_finite() {
            let update = run[k - 1].0.saturating_sub(run[k - 2].0);
            let total = run[k].0.saturating_sub(run[k - 2].0);
            if update < 300 && display_range.contains(&total) {
                let cost = cost_on[k - 2] + 0.6 + pgs_duration_penalty(total);
                if cost < cost_off[k] {
                    cost_off[k] = cost;
                    prev_off_from_on[k] = Some(k - 2);
                }
            }
        }
        if k < len - 1 {
            if cost_off[k - 1].is_finite() {
                let cost = cost_off[k - 1] + if dt < 40 { 0.4 } else { 0.0 };
                if cost < cost_on[k] {
                    cost_on[k] = cost;
                    prev_on_replace[k] = false;
                }
            }
            if cost_on[k - 1].is_finite() && dt <= PGS_MAX_DISPLAY_DURATION_MS {
                let cost = cost_on[k - 1] + 1.15 + penalty;
                if cost < cost_on[k] {
                    cost_on[k] = cost;
                    prev_on_replace[k] = true;
                }
            }
        }
    }

    if !cost_off[len - 1].is_finite() {
        for pair in run.windows(2) {
            let start = pair[0].0;
            let end = pair[1].0.min(start.saturating_add(MAX_MKV_INTER_CUE_ESTIMATED_DURATION_MS));
            if end > start {
                out.push(cue(start, end));
            }
        }
        return;
    }

    let mut run_cues = Vec::with_capacity(len / 2 + 2);
    let mut k = len - 1;
    let mut state_off = true;
    while k > 0 {
        if state_off {
            let Some(display) = prev_off_from_on[k] else { break };
            let (start, end) = (run[display].0, run[k].0);
            if end > start {
                run_cues.push(cue(start, end));
            }
            k = display;
            state_off = false;
        } else if prev_on_replace[k] {
            let (start, end) = (run[k - 1].0, run[k].0);
            if end > start {
                run_cues.push(cue(start, end));
            }
            k -= 1;
        } else {
            k -= 1;
            state_off = true;
        }
    }
    out.extend(run_cues.into_iter().rev());
}

fn pgs_duration_penalty(duration_ms: i64) -> f64 {
    if duration_ms < 150 {
        2.5
    } else if duration_ms < 350 {
        0.5
    } else if duration_ms <= 6_500 {
        0.0
    } else if duration_ms <= 8_500 {
        0.35
    } else {
        1.0
    }
}

fn build_default_indexed_timeline(entries: &[(i64, i64)]) -> IndexedSubtitleTimeline {
    let mut estimated = HashSet::new();
    let mut cues = Vec::with_capacity(entries.len());
    for (index, &(start, explicit)) in entries.iter().enumerate() {
        let duration = if explicit > 0 {
            explicit
        } else {
            estimated.insert(start);
            match entries.get(index + 1) {
                Some(&(next, _)) if next > start => {
                    next.saturating_sub(start).min(MAX_MKV_INTER_CUE_ESTIMATED_DURATION_MS).max(1)
                }
                _ => LAST_MKV_CUE_ESTIMATED_DURATION_MS,
            }
        };
        cues.push(cue(start, start.saturating_add(duration)));
    }
    IndexedSubtitleTimeline { cues, estimated_end_starts_ms: estimated }
}

/// Allocation-free EBML scan: `on_element(id, data_start, data_end)`.
fn for_each_ebml_child(
    bytes: &[u8],
    start: usize,
    end: usize,
    max_count: usize,
    mut on_element: impl FnMut(i64, usize, usize),
) {
    let mut position = start;
    let mut count = 0;
    while position < end && count < max_count {
        count += 1;
        let Some(element) = read_element(bytes, position, end) else { break };
        let Some(size) = element.size.filter(|&s| s <= i64::from(i32::MAX)) else { break };
        let element_end = element.data_start as i64 + size;
        if element_end > end as i64 || element_end as usize <= position {
            break;
        }
        position = element_end as usize;
        on_element(element.id, element.data_start, position);
    }
}

fn vint_length(first_byte: u8) -> usize {
    if first_byte == 0 {
        0
    } else {
        first_byte.leading_zeros() as usize + 1
    }
}

fn read_raw_id(bytes: &[u8], offset: usize, length: usize) -> i64 {
    bytes[offset..offset + length].iter().fold(0i64, |id, &b| (id << 8) | i64::from(b))
}

/// None for the reserved "unknown size" value.
fn read_vint_size(bytes: &[u8], offset: usize, size_length: usize) -> Option<i64> {
    let marker_mask = 1i64 << (8 - size_length);
    let mut value = i64::from(bytes[offset]) & (marker_mask - 1);
    for &b in &bytes[offset + 1..offset + size_length] {
        value = (value << 8) | i64::from(b);
    }
    let unknown = (1i64 << (7 * size_length)) - 1;
    (value != unknown).then_some(value)
}

fn read_element(bytes: &[u8], offset: usize, limit: usize) -> Option<EbmlElement> {
    if offset >= limit || limit > bytes.len() {
        return None;
    }
    let id_length = vint_length(bytes[offset]);
    if !(1..=4).contains(&id_length) || offset + id_length >= limit {
        return None;
    }
    let size_offset = offset + id_length;
    let size_length = vint_length(bytes[size_offset]);
    if !(1..=8).contains(&size_length) || size_offset + size_length > limit {
        return None;
    }
    let data_start = size_offset + size_length;
    Some(EbmlElement {
        id: read_raw_id(bytes, offset, id_length),
        size: read_vint_size(bytes, size_offset, size_length),
        data_start,
        header_size: data_start - offset,
    })
}


/// -1 when the value cannot be read.
fn read_unsigned_inline(bytes: &[u8], offset: usize, size: usize) -> i64 {
    if size == 0 {
        return if offset <= bytes.len() { 0 } else { -1 };
    }
    if size > 8 || offset + size > bytes.len() {
        return -1;
    }
    read_raw_id(bytes, offset, size)
}

fn ticks_to_ms(ticks: i64, timestamp_scale_ns: i64) -> Option<i64> {
    if ticks < 0 || timestamp_scale_ns <= 0 {
        return None;
    }
    if ticks > i64::MAX / timestamp_scale_ns {
        let ms = ticks as f64 * timestamp_scale_ns as f64 / 1_000_000.0;
        return (ms.is_finite() && ms >= 0.0 && ms <= i64::MAX as f64).then_some(ms as i64);
    }
    Some(ticks * timestamp_scale_ns / 1_000_000)
}

fn build_fallback_track_label(track: &MatroskaSubtitleTrack) -> String {
    let language = not_blank(&track.language_ietf)
        .or_else(|| not_blank(&track.language))
        .unwrap_or_else(|| "Subtitle".to_string());
    let suffix = if track.commentary {
        " [Commentary]"
    } else if track.forced {
        " [Forced]"
    } else if track.hearing_impaired {
        " [SDH]"
    } else {
        " [Full]"
    };
    language + suffix
}

/// Matroska SeekHead/Info/Tracks are commonly inside the first probe: reuse it.
fn extract_element_from_initial_probe(
    initial: &[u8],
    position: i64,
    expected_id: i64,
    max_element_bytes: usize,
) -> Option<Vec<u8>> {
    if !(0..=i64::from(i32::MAX)).contains(&position) || position as usize >= initial.len() {
        return None;
    }
    let start = position as usize;
    let header = read_element(initial, start, initial.len())?;
    let size = header.size.filter(|_| header.id == expected_id)?;
    let total = header.header_size as i64 + size;
    if total <= 0 || total > max_element_bytes as i64 {
        return None;
    }
    initial.get(start..start.checked_add(total as usize)?).map(<[u8]>::to_vec)
}

fn find_element_id_offsets(bytes: &[u8], id: i64) -> Vec<usize> {
    let all = id.to_be_bytes();
    let skip = all.iter().take(7).take_while(|&&b| b == 0).count();
    let id_bytes = &all[skip..];
    bytes
        .windows(id_bytes.len())
        .enumerate()
        .filter(|(index, window)| {
            *window == id_bytes
                && read_element(bytes, *index, bytes.len()).is_some_and(|e| e.id == id && e.size.is_some())
        })
        .map(|(index, _)| index)
        .collect()
}

fn for_each_child(bytes: &[u8], start: usize, end_exclusive: usize, mut action: impl FnMut(EbmlElement)) {
    let mut position = start;
    let mut count = 0;
    while position < end_exclusive && count < 1_000_000 {
        count += 1;
        let Some(child) = read_element(bytes, position, end_exclusive) else { break };
        let Some(end) = child.end_within(end_exclusive) else { break };
        action(child);
        if end <= position {
            break;
        }
        position = end;
    }
}

fn read_unsigned(bytes: &[u8], element: EbmlElement) -> Option<i64> {
    let size = element.size?;
    if size == 0 {
        return (element.data_start <= bytes.len()).then_some(0);
    }
    if !(1..=8).contains(&size) || element.data_start + size as usize > bytes.len() {
        return None;
    }
    Some(read_raw_id(bytes, element.data_start, size as usize))
}

fn read_binary_id(bytes: &[u8], element: EbmlElement) -> Option<i64> {
    let size = element.size?;
    if !(1..=4).contains(&size) || element.data_start + size as usize > bytes.len() {
        return None;
    }
    Some(read_raw_id(bytes, element.data_start, size as usize))
}

fn read_utf8(bytes: &[u8], element: EbmlElement) -> Option<String> {
    let size = element.size?;
    if !(0..=i64::from(i32::MAX)).contains(&size) {
        return None;
    }
    let raw = bytes.get(element.data_start..element.data_start + size as usize)?;
    Some(String::from_utf8_lossy(raw).trim_end_matches('\0').to_string())
}

#[cfg(test)]
mod tests;
