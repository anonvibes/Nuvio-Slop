//! Seekr (https://seekr.tv) seek-bar previews: SeekrPreviews.kt. The lookup, VTT parsing and cue choice are
//! adapted from the Seekr previews SDK (tv.seekr:seekr-core, Apache License 2.0). One difference: the controls
//! page cuts the picture out of the sprite sheet, where Kotlin did it with Skia.
//!
//! Without the user's own Seekr key nothing here is built, so Seekr is never contacted.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use parking_lot::Mutex;

use super::thumbnails::{FrameSource, OpenSource, RETRY_LATER, UNAVAILABLE};
use crate::core::Core;

const MAX_SHEETS: usize = 3;
const MAX_LOOKUPS: u32 = 3;
const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;
const MAX_SHEET_BYTES: usize = 8 * 1024 * 1024;

/// Seekr is busy or unreachable for now: worth asking again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Busy;

/// (address, API key, size limit) -> the body; `Ok(None)` when there is nothing there.
pub type Fetch = Arc<dyn Fn(&str, Option<&str>, usize) -> Result<Option<Vec<u8>>, Busy> + Send + Sync>;

/// What to look up for the running title. Holds the key, so it has no `Debug`.
#[derive(Clone)]
pub struct SeekrLookup {
    api_key: String,
    query: String,
    duration_ms: i64,
    fetch: Fetch,
}

impl SeekrLookup {
    pub fn new(api_key: String, query: String, duration_ms: i64, fetch: Fetch) -> Self {
        Self { api_key, query, duration_ms, fetch }
    }

    pub fn query(&self) -> &str {
        &self.query
    }
}

/// The `/sprites` query for a title, or None when Seekr cannot identify it.
pub fn seekr_query(content_id: &str, content_type: &str, season: Option<i32>, episode: Option<i32>) -> Option<String> {
    let mut id = content_id;
    for prefix in ["tmdb:", "movie:", "series:"] {
        id = id.strip_prefix(prefix).unwrap_or(id);
    }
    let id = id.split(':').next().unwrap_or_default();
    let id = id.split('/').next().unwrap_or_default().trim();
    let imdb = Some(id).filter(|id| id.strip_prefix("tt").is_some_and(|d| d.chars().all(|c| c.is_ascii_digit())));
    let tmdb = id.parse::<i32>().ok();
    if imdb.is_none() && tmdb.is_none() {
        return None;
    }
    if let (Some(season), Some(episode)) = (season, episode) {
        let show = match (imdb, tmdb) {
            (Some(imdb), _) => format!("show_imdb_id={imdb}"),
            (None, tmdb) => format!("show_tmdb_id={}", tmdb?),
        };
        return Some(format!("{show}&season={season}&episode={episode}"));
    }
    // A series without an episode would be looked up as a film.
    if ["series", "tv", "show"].contains(&content_type.to_lowercase().as_str()) {
        return None;
    }
    match (imdb, tmdb) {
        (Some(imdb), _) => Some(format!("imdb_id={imdb}")),
        (None, tmdb) => Some(format!("tmdb_id={}", tmdb?)),
    }
}

/// HTTPS only and size-limited. The key is sent only when given, and then redirects are refused.
pub fn http_fetch(core: Arc<Core>, runtime: tokio::runtime::Handle) -> Fetch {
    // Called from the thumbnailer thread, which is outside the runtime.
    Arc::new(move |url: &str, key: Option<&str>, limit: usize| runtime.block_on(download(&core, url, key, limit)))
}

async fn download(core: &Core, url: &str, key: Option<&str>, limit: usize) -> Result<Option<Vec<u8>>, Busy> {
    if !url.get(..8).is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://")) {
        return Ok(None);
    }
    let client = if key.is_some() { core.http.raw() } else { core.http.raw_following() };
    let mut request = client.get(url).timeout(Duration::from_secs(15));
    if let Some(key) = key {
        request = request.header("X-API-Key", key);
    }
    let mut response = request.send().await.map_err(|_| Busy)?;
    let status = response.status().as_u16();
    if status == 429 || (500..600).contains(&status) {
        return Err(Busy);
    }
    if status != 200 {
        return Ok(None);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Busy)? {
        if body.len() + chunk.len() > limit {
            return Ok(None);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Some(body))
}

#[derive(Debug, Clone, PartialEq)]
struct Cue {
    start_ms: i64,
    sheet_url: String,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

/// `[hh:]mm:ss.mmm`
fn parse_time(time: &str) -> Option<i64> {
    let parts: Vec<&str> = time.split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    let (seconds, rest) = parts.split_last()?;
    let seconds: f64 = seconds.parse().ok()?;
    let mut minutes = 0i64;
    for part in rest {
        minutes = minutes.checked_mul(60)?.checked_add(part.parse().ok()?)?;
    }
    minutes.checked_mul(60_000)?.checked_add((seconds * 1000.0) as i64)
}

fn parse_vtt(vtt: &str) -> Vec<Cue> {
    let lines: Vec<&str> = vtt.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let mut cues: Vec<Cue> = lines
        .windows(2)
        .filter_map(|pair| {
            let (timing, payload) = (pair[0], pair[1]);
            let start_ms = parse_time(timing.split_once("-->")?.0.trim())?;
            let rect: Vec<i32> =
                payload.rsplit_once("#xywh=")?.1.split(',').filter_map(|n| n.trim().parse().ok()).collect();
            let [x, y, w, h] = rect[..] else { return None };
            let sheet_url = payload.rsplit_once('#')?.0.to_string();
            Some(Cue { start_ms, sheet_url, x, y, w, h })
        })
        .collect();
    cues.sort_by_key(|cue| cue.start_ms);
    cues
}

fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG") {
        Some("image/png")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

/// Runs in the controls page: keeps the named sheets, cuts the cue's rectangle out (at most 320 wide) and hands
/// it to seek-preview.js.
const PAGE_SCRIPT: &str = r#"(function(bucket,id,data,keep,x,y,w,h){
var sheets=window.nuvioSeekrSheets||(window.nuvioSeekrSheets={});
Object.keys(sheets).forEach(function(k){if(keep.indexOf(Number(k))<0)delete sheets[k];});
if(data){var added=new Image();added.src=data;sheets[id]=added;}
var sheet=sheets[id];
if(!sheet)return;
function draw(){
var W=sheet.naturalWidth,H=sheet.naturalHeight;
if(!W||!H||W*H>16000000)return;
var sx=Math.max(0,Math.min(x,W-1)),sy=Math.max(0,Math.min(y,H-1));
var sw=Math.max(1,Math.min(w,W-sx)),sh=Math.max(1,Math.min(h,H-sy));
var ow=Math.min(sw,320),oh=Math.max(1,Math.min(320,Math.floor(sh*ow/sw)));
var canvas=document.createElement('canvas');canvas.width=ow;canvas.height=oh;
canvas.getContext('2d').drawImage(sheet,sx,sy,sw,sh,0,0,ow,oh);
if(window.seekPreviewFrame)window.seekPreviewFrame({bucketMs:bucket,src:canvas.toDataURL('image/jpeg',0.8)});
}
if(sheet.complete&&sheet.naturalWidth)draw();else sheet.addEventListener('load',draw,{once:true});
})"#;

#[derive(Default)]
struct State {
    cues: Option<Vec<Cue>>,
    failed_lookups: u32,
    /// The sheets the page holds, the least recently used first.
    sent: Vec<(String, u64)>,
    next_id: u64,
}

/// One playback's Seekr previews: the track is looked up for the first picture, sprite sheets are downloaded
/// only when a position on them is asked for. Every failure is silent. `script` blocks and is only called from
/// the thumbnailer thread.
pub struct SeekrSession {
    lookup: SeekrLookup,
    state: Mutex<State>,
    closed: AtomicBool,
}

impl SeekrSession {
    pub fn new(lookup: SeekrLookup) -> Self {
        Self { lookup, state: Mutex::new(State::default()), closed: AtomicBool::new(false) }
    }

    /// True after a lookup that failed to get through, while another try is still allowed.
    pub fn lookup_pending(&self) -> bool {
        let state = self.state.lock();
        state.cues.is_none() && state.failed_lookups > 0
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }

    fn load_track(&self) -> Result<Vec<Cue>, Busy> {
        let SeekrLookup { api_key, query, duration_ms, fetch } = &self.lookup;
        // The only request that carries the key; redirects are not followed, so it stays on api.seekr.tv.
        let url = format!("https://api.seekr.tv/sprites?{query}&duration_ms={duration_ms}");
        let Some(body) = fetch(&url, Some(api_key.as_str()), MAX_TEXT_BYTES)? else { return Ok(Vec::new()) };
        let body: serde_json::Value = serde_json::from_slice(&body).map_err(|_| Busy)?;
        let vtt_url = body.get("vtt_url").and_then(|v| v.as_str()).ok_or(Busy)?;
        // st=1 asks for cue times already on the player's timeline.
        let separator = if vtt_url.contains('?') { '&' } else { '?' };
        let Some(vtt) = fetch(&format!("{vtt_url}{separator}st=1"), None, MAX_TEXT_BYTES)? else {
            return Ok(Vec::new());
        };
        Ok(parse_vtt(&String::from_utf8_lossy(&vtt)))
    }

    /// The page script showing the picture at `position_ms`; None when Seekr has nothing for it.
    pub fn script(&self, position_ms: i64) -> Option<String> {
        if self.closed.load(Ordering::Acquire) {
            return None;
        }
        let mut state = self.state.lock();
        if state.cues.is_none() {
            match self.load_track() {
                Ok(cues) => state.cues = Some(cues),
                Err(Busy) => {
                    state.failed_lookups += 1;
                    if state.failed_lookups >= MAX_LOOKUPS {
                        state.cues = Some(Vec::new());
                    }
                }
            }
        }
        let cues = state.cues.as_ref()?;
        let cue = cues.iter().rev().find(|c| c.start_ms <= position_ms).or_else(|| cues.first())?.clone();
        let held = state.sent.iter().position(|(url, _)| *url == cue.sheet_url);
        let (id, data) = match held {
            Some(at) => {
                let entry = state.sent.remove(at);
                let id = entry.1;
                state.sent.push(entry);
                (id, String::new())
            }
            None => {
                let bytes = (self.lookup.fetch)(&cue.sheet_url, None, MAX_SHEET_BYTES).ok()??;
                let kind = image_type(&bytes)?;
                let id = state.next_id;
                state.next_id += 1;
                state.sent.push((cue.sheet_url.clone(), id));
                if state.sent.len() > MAX_SHEETS {
                    state.sent.remove(0);
                }
                let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
                (id, format!("data:{kind};base64,{encoded}"))
            }
        };
        if self.closed.load(Ordering::Acquire) {
            return None;
        }
        let keep = state.sent.iter().map(|(_, id)| id.to_string()).collect::<Vec<_>>().join(",");
        Some(format!(
            "{PAGE_SCRIPT}({position_ms},{id},\"{data}\",[{keep}],{},{},{},{})",
            cue.x, cue.y, cue.w, cue.h
        ))
    }
}

/// Seekr first; the local decoder only for what Seekr cannot show, and it is not opened until then. `close`
/// does not close the Seekr session: the thumbnailer closes idle sources, while the track stays for the rest of
/// the playback.
pub struct SeekrFirstSource {
    seekr: Option<Arc<SeekrSession>>,
    open_local: Option<OpenSource>,
    local: Mutex<Option<Arc<dyn FrameSource>>>,
    closed: AtomicBool,
}

impl SeekrFirstSource {
    pub fn new(seekr: Option<Arc<SeekrSession>>, open_local: Option<OpenSource>) -> Self {
        Self { seekr, open_local, local: Mutex::new(None), closed: AtomicBool::new(false) }
    }
}

impl FrameSource for SeekrFirstSource {
    fn page_script(&self, position_ms: i64) -> Option<String> {
        self.seekr.as_ref()?.script(position_ms)
    }

    fn frame(&self, position_ms: i64, output: &Path, timeout_ms: i64) -> i64 {
        if self.closed.load(Ordering::Acquire) {
            return RETRY_LATER;
        }
        let existing = self.local.lock().clone();
        let decoder = existing.or_else(|| {
            let opened = self.open_local.as_ref().and_then(|open| open());
            *self.local.lock() = opened.clone();
            opened
        });
        let Some(decoder) = decoder else {
            let pending = self.seekr.as_ref().is_some_and(|s| s.lookup_pending());
            return if pending { RETRY_LATER } else { UNAVAILABLE };
        };
        // close() may have run while opening.
        if self.closed.load(Ordering::Acquire) {
            self.close();
            return RETRY_LATER;
        }
        decoder.frame(position_ms, output, timeout_ms)
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        let local = self.local.lock().take();
        if let Some(local) = local {
            local.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_seekr_can_identify() {
        assert_eq!(seekr_query("tt0133093", "movie", None, None).as_deref(), Some("imdb_id=tt0133093"));
        assert_eq!(seekr_query("tmdb:603", "movie", None, None).as_deref(), Some("tmdb_id=603"));
        assert_eq!(
            seekr_query("tt0903747:2:3", "series", Some(2), Some(3)).as_deref(),
            Some("show_imdb_id=tt0903747&season=2&episode=3")
        );
        assert_eq!(seekr_query("tt0903747", "series", None, None), None);
        assert_eq!(seekr_query("kitsu:1", "movie", None, None), None);
    }

    #[test]
    fn a_picture_is_cut_from_its_sheet_and_the_sheet_is_sent_once() {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        let fetch: Fetch = Arc::new(move |url: &str, key: Option<&str>, _: usize| -> Result<Option<Vec<u8>>, Busy> {
            log.lock().push((url.to_string(), key.map(str::to_string)));
            Ok(Some(if url.contains("/sprites?") {
                br#"{"vtt_url":"https://s.example/t.vtt"}"#.to_vec()
            } else if url.contains("t.vtt") {
                b"WEBVTT\n\n00:00.000 --> 00:10.000\nhttps://s.example/1.jpg#xywh=0,0,160,90\n\n\
                  00:10.000 --> 00:20.000\nhttps://s.example/1.jpg#xywh=160,0,160,90\n"
                    .to_vec()
            } else {
                vec![0xFF, 0xD8, 0xFF, 0x00]
            }))
        });
        let session = SeekrSession::new(SeekrLookup::new("key".into(), "imdb_id=tt1".into(), 20_000, fetch));
        let first = session.script(1_000).expect("picture");
        assert!(first.ends_with("(1000,0,\"data:image/jpeg;base64,/9j/AA==\",[0],0,0,160,90)"), "{first}");
        let second = session.script(12_000).expect("picture");
        assert!(second.ends_with("(12000,0,\"\",[0],160,0,160,90)"), "{second}");
        let asked = asked.lock();
        assert_eq!(asked.len(), 3);
        assert_eq!(asked[0].0, "https://api.seekr.tv/sprites?imdb_id=tt1&duration_ms=20000");
        assert_eq!(asked[1].0, "https://s.example/t.vtt?st=1");
        // Only the lookup carries the key.
        assert_eq!(asked.iter().filter(|(_, key)| key.is_some()).count(), 1);
    }

    #[test]
    fn a_busy_seekr_is_asked_three_times_then_left_alone() {
        let fetch: Fetch = Arc::new(|_: &str, _: Option<&str>, _: usize| Err(Busy));
        let session = SeekrSession::new(SeekrLookup::new("key".into(), "imdb_id=tt1".into(), 1, fetch));
        assert!(session.script(0).is_none());
        assert!(session.lookup_pending());
        assert!(session.script(0).is_none());
        assert!(session.script(0).is_none());
        assert!(!session.lookup_pending());
    }
}
