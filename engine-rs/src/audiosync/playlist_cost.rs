//! Port of PlaylistCost.kt: what reading one spot of an HLS or DASH stream costs.

use once_cell::sync::Lazy;
use regex::Regex;

#[derive(Clone, Debug, PartialEq)]
pub enum PlaylistCost {
    Known {
        bytes_per_ms: f64,
        /// Fetched on every open besides the spot: the start of each variant.
        overhead_bytes: i64,
        /// Audio time downloaded besides the spot.
        margin_ms: i64,
    },
    Unusable(&'static str),
}

pub struct PlaylistText {
    pub url: String,
    pub body: String,
}

const PROBE_BYTES: i64 = 1_000_000;
const MAX_PROBED_VARIANTS: usize = 5;
const MIN_MARGIN_MS: i64 = 6_000;
const MAX_MARGIN_MS: i64 = 30_000;
const DASH_MARGIN_MS: i64 = 15_000;
pub const UNREADABLE: &str = "the stream's playlist could not be read";
pub const UNKNOWN_RATE: &str = "how much data this stream needs cannot be told";
pub const LIVE: &str = "live streams cannot be sampled";

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("regex")
}

static BANDWIDTH_ATTRIBUTE: Lazy<Regex> = Lazy::new(|| re(r"(?:^|[:,\s])BANDWIDTH=(\d+)"));
static ADAPTATION_SET: Lazy<Regex> = Lazy::new(|| re(r"(?s)<AdaptationSet\b.*?</AdaptationSet>"));
static DASH_BANDWIDTH: Lazy<Regex> = Lazy::new(|| re(r#"\sbandwidth\s*=\s*["'](\d+)["']"#));
static DYNAMIC_MANIFEST: Lazy<Regex> = Lazy::new(|| re(r#"<MPD\b[^>]*\stype\s*=\s*["']dynamic["']"#));

/// `format` is mpv's "hls" or "dash". `fetch` returns a playlist's text with the address it finally
/// came from; `size_of` a segment's size in bytes. Both return None on failure.
pub fn playlist_cost(
    url: &str,
    format: &str,
    fetch: &dyn Fn(&str) -> Option<PlaylistText>,
    size_of: &dyn Fn(&str) -> Option<i64>,
) -> PlaylistCost {
    let Some(playlist) = fetch(url) else { return PlaylistCost::Unusable(UNREADABLE) };
    if format == "dash" { dash_cost(&playlist.body) } else { hls_cost(playlist, fetch, size_of) }
}

fn playlist_lines(body: &str) -> Vec<&str> {
    body.split(['\n', '\r']).map(str::trim).filter(|l| !l.is_empty()).collect()
}

fn hls_cost(
    playlist: PlaylistText,
    fetch: &dyn Fn(&str) -> Option<PlaylistText>,
    size_of: &dyn Fn(&str) -> Option<i64>,
) -> PlaylistCost {
    let lines = playlist_lines(&playlist.body);
    let variants: Vec<(i64, String)> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.starts_with("#EXT-X-STREAM-INF:"))
        .filter_map(|(index, line)| {
            let bandwidth: i64 = BANDWIDTH_ATTRIBUTE.captures(line)?.get(1)?.as_str().parse().ok()?;
            let uri = lines[index + 1..].iter().find(|l| !l.starts_with('#'))?;
            Some((bandwidth, uri.to_string()))
        })
        .collect();
    let variant_count = variants.len();
    // The reader asks mpv for the lowest variant (hls-bitrate=min).
    let lowest = variants.into_iter().min_by_key(|v| v.0);
    let media = match &lowest {
        None => playlist,
        Some((_, uri)) => match resolve(&playlist.url, uri).and_then(|u| fetch(&u)) {
            Some(media) => media,
            None => return PlaylistCost::Unusable(UNREADABLE),
        },
    };
    let media_lines = playlist_lines(&media.body);
    if !media_lines.contains(&"#EXT-X-ENDLIST") {
        return PlaylistCost::Unusable(LIVE);
    }
    let target_seconds = media_lines
        .iter()
        .find(|l| l.starts_with("#EXT-X-TARGETDURATION:"))
        .and_then(|l| l.split_once(':'))
        .and_then(|(_, v)| v.trim().parse::<f64>().ok())
        .unwrap_or(10.0);
    let margin_ms = ((target_seconds * 2_000.0) as i64 + 2_000).clamp(MIN_MARGIN_MS, MAX_MARGIN_MS);
    let bytes_per_ms = match &lowest {
        Some((bandwidth, _)) => *bandwidth as f64 / 8_000.0,
        None => match segment_rate(&media.url, &media_lines, size_of) {
            Some(rate) => rate,
            None => return PlaylistCost::Unusable(UNKNOWN_RATE),
        },
    };
    if bytes_per_ms <= 0.0 {
        return PlaylistCost::Unusable(UNKNOWN_RATE);
    }
    let probed = variant_count.clamp(1, MAX_PROBED_VARIANTS) as i64;
    PlaylistCost::Known { bytes_per_ms, overhead_bytes: probed * PROBE_BYTES, margin_ms }
}

/// The data rate of a playlist that names no bandwidth, from the size of a segment in its middle.
fn segment_rate(base: &str, lines: &[&str], size_of: &dyn Fn(&str) -> Option<i64>) -> Option<f64> {
    let after_colon = |line: &str| line.split_once(':').map(|(_, v)| v.to_string()).unwrap_or_default();
    let mut seconds: Option<f64> = None;
    let mut range: Option<i64> = None;
    let mut segments: Vec<(&str, f64, Option<i64>)> = Vec::new();
    for &line in lines {
        if line.starts_with("#EXTINF:") {
            seconds = after_colon(line).split(',').next().and_then(|v| v.trim().parse().ok());
        } else if line.starts_with("#EXT-X-BYTERANGE:") {
            range = after_colon(line).split('@').next().and_then(|v| v.parse().ok());
        } else if !line.starts_with('#') {
            if let Some(length) = seconds.filter(|l| *l > 0.0) {
                segments.push((line, length, range));
            }
            seconds = None;
            range = None;
        }
    }
    let &(uri, length, bytes) = segments.get(segments.len() / 2)?;
    let size = match bytes {
        Some(bytes) => bytes,
        None => resolve(base, uri).and_then(|u| size_of(&u))?,
    };
    (size > 0).then(|| size as f64 / (length * 1_000.0))
}

/// The lowest quality of every track set, which is more than mpv reads with video off.
fn dash_cost(manifest: &str) -> PlaylistCost {
    if DYNAMIC_MANIFEST.is_match(manifest) {
        return PlaylistCost::Unusable(LIVE);
    }
    let mut representations = 0;
    let bits_per_second: i64 = ADAPTATION_SET
        .find_iter(manifest)
        .map(|set| {
            let rates: Vec<i64> = DASH_BANDWIDTH
                .captures_iter(set.as_str())
                .filter_map(|c| c.get(1)?.as_str().parse().ok())
                .collect();
            representations += rates.len();
            rates.into_iter().min().unwrap_or(0)
        })
        .sum();
    if bits_per_second <= 0 {
        return PlaylistCost::Unusable(UNKNOWN_RATE);
    }
    let probed = representations.clamp(1, MAX_PROBED_VARIANTS) as i64;
    PlaylistCost::Known {
        bytes_per_ms: bits_per_second as f64 / 8_000.0,
        overhead_bytes: probed * PROBE_BYTES,
        margin_ms: DASH_MARGIN_MS,
    }
}

fn resolve(base: &str, reference: &str) -> Option<String> {
    url::Url::parse(base).ok()?.join(&reference.replace(' ', "%20")).ok().map(String::from)
}
