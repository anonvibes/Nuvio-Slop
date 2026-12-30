//! Port of WordAnchorMatcher.kt: matches recognised words against the words of one same-language
//! subtitle file and finds the mapping most of them agree on.

use std::collections::{HashMap, HashSet};

use once_cell::sync::Lazy;
use regex::Regex;

use crate::audiosync::subtitle_audio_aligner::CANDIDATE_SCALES;
use crate::audiosync::subtitle_speech_track::Cue;

pub const MAX_SHIFT_SEC: f64 = 60.0;
const WINDOW_SEC: f64 = 0.7;
const MAX_OCCURRENCES: usize = 6;
const MIN_RATE_SPAN_SEC: f64 = 180.0;
const MIN_RATE_SEGMENTS: i32 = 5;
pub const LOCAL_WINDOW_SEC: f64 = 120.0;
const RATE_MARGIN: f64 = 1.3;
/// A vote's weight is 1/occurrences plus whole neighbour bonuses, so in 60ths every sum is whole.
const WEIGHT_UNITS: i64 = 60;
/// Most one place adds when places are counted.
const PLACE_CAP_UNITS: i64 = 90;
const MIN_SEGMENTS: i32 = 3;
const MIN_SCORE: f64 = 3.0;
const RATIO: f64 = 2.5;

static STOP_WORDS: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    "the a an and or but to of in on at for is it i you he she we they me my your our his her its \
     be are was were am do did not no yes so that this with as what who how why oh uh um"
        .split_whitespace()
        .collect()
});
static TAG_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"<[^>]+>|\{[^}]*\}").expect("regex"));
static NON_WORD: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^\p{L}\p{Nd}']").expect("regex"));

pub fn normalize(word: &str) -> String {
    NON_WORD.replace_all(&word.to_lowercase(), "").trim_matches('\'').to_string()
}

pub fn tokenize(text: &str) -> Vec<String> {
    TAG_PATTERN
        .replace_all(text, " ")
        .split([' ', '\t', '\n', '\u{b}', '\u{c}', '\r'])
        .map(normalize)
        .filter(|w| !w.is_empty())
        .collect()
}

/// A recognised word at media time `time_sec`; `segment` groups words from one speech segment.
#[derive(Clone, Debug, PartialEq)]
pub struct HeardWord {
    pub time_sec: f64,
    pub text: String,
    pub segment: i32,
    /// `text` as the matcher compares it.
    pub key: String,
}

impl HeardWord {
    pub fn new(time_sec: f64, text: impl Into<String>, segment: i32) -> Self {
        let text = text.into();
        let key = normalize(&text);
        Self { time_sec, text, segment, key }
    }
}

/// Media = subtitle time * `scale` + `shift_sec`, plus how strongly the heard words support it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnchorFit {
    pub scale: f64,
    pub shift_sec: f64,
    pub score: f64,
    pub segments: i32,
    pub runner_up: f64,
    pub span_sec: f64,
    /// Media time (median) of the agreeing words: where `shift_sec` holds exactly.
    pub anchor_sec: f64,
    pub first_sec: f64,
    pub last_sec: f64,
}

impl AnchorFit {
    pub fn is_confident(&self) -> bool {
        self.segments >= MIN_SEGMENTS && self.score >= MIN_SCORE && self.score >= RATIO * self.runner_up.max(0.5)
    }
}

struct SubWord {
    time_sec: f64,
    word: String,
    first_in_cue: bool,
}

#[derive(Clone, Copy)]
struct Vote {
    media_sec: f64,
    sub_sec: f64,
    units: i64,
    /// Dense index of the vote's speech segment, and of its place in the film.
    segment: usize,
    place: usize,
    first: bool,
}

/// The votes of a list of heard words against one subtitle.
pub struct Votes {
    all: Vec<Vote>,
    segment_count: usize,
    place_count: usize,
}

/// Running totals of a window of votes.
struct Tally<'a> {
    votes: &'a [Vote],
    cap_units: Option<i64>,
    per_segment: Vec<i32>,
    per_place: Vec<i64>,
    segments: i32,
    units: i64,
}

impl<'a> Tally<'a> {
    fn new(votes: &'a Votes, cap_units: Option<i64>) -> Self {
        Self {
            votes: &votes.all,
            cap_units,
            per_segment: vec![0; votes.segment_count],
            per_place: vec![0; if cap_units.is_some() { votes.place_count } else { 0 }],
            segments: 0,
            units: 0,
        }
    }

    fn change(&mut self, place: usize, delta: i64) {
        match self.cap_units {
            None => self.units += delta,
            Some(cap) => {
                let old = self.per_place[place];
                let new = old + delta;
                self.per_place[place] = new;
                self.units += new.min(cap) - old.min(cap);
            }
        }
    }

    fn add(&mut self, a: usize) {
        let vote = self.votes[a];
        if self.per_segment[vote.segment] == 0 {
            self.segments += 1;
        }
        self.per_segment[vote.segment] += 1;
        self.change(vote.place, vote.units);
    }

    fn remove(&mut self, a: usize) {
        let vote = self.votes[a];
        self.per_segment[vote.segment] -= 1;
        if self.per_segment[vote.segment] == 0 {
            self.segments -= 1;
        }
        self.change(vote.place, -vote.units);
    }
}

fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 { sorted[mid] } else { (sorted[mid - 1] + sorted[mid]) / 2.0 }
}

fn rate_candidates() -> impl Iterator<Item = f64> {
    CANDIDATE_SCALES.iter().copied().filter(|s| *s != 1.0)
}

pub struct WordAnchorMatcher {
    words: Vec<SubWord>,
    index: HashMap<String, Vec<usize>>,
}

impl WordAnchorMatcher {
    pub fn new(cues: &[Cue]) -> Self {
        let mut words: Vec<SubWord> = Vec::new();
        let mut index: HashMap<String, Vec<usize>> = HashMap::new();
        let mut sorted: Vec<&Cue> = cues.iter().collect();
        sorted.sort_by_key(|c| c.0);
        for (start_ms, end_ms, text) in sorted {
            let tokens = tokenize(text);
            if tokens.is_empty() {
                continue;
            }
            let duration_ms = (end_ms - start_ms).max(1);
            let count = tokens.len();
            for (k, word) in tokens.into_iter().enumerate() {
                // Word times inside a line are interpolated; the first word is the cue start exactly.
                let time_sec = (*start_ms as f64 + duration_ms as f64 * k as f64 / count as f64) / 1_000.0;
                index.entry(word.clone()).or_default().push(words.len());
                words.push(SubWord { time_sec, word, first_in_cue: k == 0 });
            }
        }
        Self { words, index }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    pub fn votes(&self, heard: &[HeardWord]) -> Votes {
        let mut all = Vec::new();
        let mut segments: HashMap<i32, usize> = HashMap::new();
        let mut places: HashMap<i64, usize> = HashMap::new();
        for (i, h) in heard.iter().enumerate() {
            if h.key.encode_utf16().count() < 3 || STOP_WORDS.contains(h.key.as_str()) {
                continue;
            }
            let Some(occurrences) = self.index.get(&h.key) else { continue };
            if occurrences.len() > MAX_OCCURRENCES {
                continue;
            }
            let next = heard.get(i + 1);
            let previous = i.checked_sub(1).and_then(|p| heard.get(p));
            let count = segments.len();
            let segment = *segments.entry(h.segment).or_insert(count);
            let count = places.len();
            let place = *places.entry((h.time_sec / LOCAL_WINDOW_SEC) as i64).or_insert(count);
            for &j in occurrences {
                let mut weight = WEIGHT_UNITS / occurrences.len() as i64;
                if next.is_some_and(|n| {
                    n.segment == h.segment && self.words.get(j + 1).is_some_and(|w| w.word == n.key)
                }) {
                    weight += WEIGHT_UNITS;
                }
                if previous.is_some_and(|p| {
                    p.segment == h.segment
                        && j.checked_sub(1).and_then(|x| self.words.get(x)).is_some_and(|w| w.word == p.key)
                }) {
                    weight += WEIGHT_UNITS;
                }
                all.push(Vote {
                    media_sec: h.time_sec,
                    sub_sec: self.words[j].time_sec,
                    units: weight,
                    segment,
                    place,
                    first: self.words[j].first_in_cue,
                });
            }
        }
        Votes { all, segment_count: segments.len(), place_count: places.len() }
    }

    pub fn fit(&self, heard: &[HeardWord]) -> Option<AnchorFit> {
        self.fit_votes(&self.votes(heard), MAX_SHIFT_SEC)
    }

    pub fn fit_votes(&self, votes: &Votes, max_shift_sec: f64) -> Option<AnchorFit> {
        if votes.all.is_empty() {
            return None;
        }
        let anchors: Vec<usize> = (0..votes.all.len()).collect();
        let unit = cluster(votes, &anchors, 1.0, max_shift_sec, None);
        let mut min_media = f64::INFINITY;
        let mut max_media = f64::NEG_INFINITY;
        for vote in &votes.all {
            min_media = min_media.min(vote.media_sec);
            max_media = max_media.max(vote.media_sec);
        }
        // Over a short stretch every frame rate fits equally well; judge the rate only on a long span.
        if max_media - min_media < MIN_RATE_SPAN_SEC {
            return unit;
        }
        // Other rates are tried even when no word fits at 1x.
        let unit_score = unit.map_or(0.0, |u| u.score);
        let mut best = unit;
        let mut replaced = false;
        for scale in rate_candidates() {
            let Some(fit) = cluster(votes, &anchors, scale, max_shift_sec, None) else { continue };
            // A rate change drifts further every minute: it needs words from several places.
            if fit.segments < MIN_RATE_SEGMENTS {
                continue;
            }
            if fit.score > best.map_or(0.0, |b| b.score) * RATE_MARGIN && fit.score > unit_score * RATE_MARGIN {
                best = Some(fit);
                replaced = true;
            }
        }
        if replaced {
            return best;
        }
        // Counted place by place (each part of the film a capped vote), a rate that words from
        // several far-apart places agree on can still be seen.
        let unit_by_place = cluster(votes, &anchors, 1.0, max_shift_sec, Some(PLACE_CAP_UNITS));
        let mut by_place: Option<AnchorFit> = None;
        for scale in rate_candidates() {
            let Some(fit) = cluster(votes, &anchors, scale, max_shift_sec, Some(PLACE_CAP_UNITS)) else { continue };
            if fit.segments < MIN_RATE_SEGMENTS || fit.span_sec < MIN_RATE_SPAN_SEC || !fit.is_confident() {
                continue;
            }
            if fit.score > by_place.map_or(0.0, |b| b.score) * RATE_MARGIN
                && fit.score > unit_by_place.map_or(0.0, |b| b.score) * RATE_MARGIN
            {
                by_place = Some(fit);
            }
        }
        by_place.or(unit)
    }

    /// Confident fits of the words heard within each window of the film, at `scale`, sorted by anchor.
    pub fn local_fits(&self, heard: &[HeardWord], scale: f64) -> Vec<AnchorFit> {
        self.local_fits_votes(&self.votes(heard), scale)
    }

    pub fn local_fits_votes(&self, votes: &Votes, scale: f64) -> Vec<AnchorFit> {
        let mut regions: Vec<(i64, Vec<usize>)> = Vec::new();
        for (a, vote) in votes.all.iter().enumerate() {
            let key = (vote.media_sec / LOCAL_WINDOW_SEC) as i64;
            match regions.iter_mut().find(|r| r.0 == key) {
                Some(region) => region.1.push(a),
                None => regions.push((key, vec![a])),
            }
        }
        let mut fits: Vec<AnchorFit> = regions
            .iter()
            .filter_map(|r| cluster(votes, &r.1, scale, MAX_SHIFT_SEC, None).filter(AnchorFit::is_confident))
            .collect();
        fits.sort_by(|a, b| a.anchor_sec.total_cmp(&b.anchor_sec));
        fits
    }

    /// The confident fit at `scale` with places counted, not words.
    pub fn fit_by_place(&self, heard: &[HeardWord], scale: f64) -> Option<AnchorFit> {
        self.fit_by_place_votes(&self.votes(heard), scale)
    }

    pub fn fit_by_place_votes(&self, votes: &Votes, scale: f64) -> Option<AnchorFit> {
        if votes.all.is_empty() {
            return None;
        }
        let anchors: Vec<usize> = (0..votes.all.len()).collect();
        cluster(votes, &anchors, scale, MAX_SHIFT_SEC, Some(PLACE_CAP_UNITS)).filter(AnchorFit::is_confident)
    }
}

/// The tightest, best-supported group of votes at `scale`.
fn cluster(
    votes: &Votes,
    anchors: &[usize],
    scale: f64,
    max_shift_sec: f64,
    place_cap_units: Option<i64>,
) -> Option<AnchorFit> {
    let mut kept: Vec<(usize, f64)> = anchors
        .iter()
        .map(|&a| (a, votes.all[a].media_sec - scale * votes.all[a].sub_sec))
        .filter(|(_, s)| s.abs() <= max_shift_sec)
        .collect();
    if kept.is_empty() {
        return None;
    }
    // Stable: votes with equal shifts keep their order.
    kept.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut best_score = -1i64;
    let (mut best_from, mut best_to, mut best_segments) = (0, 0, 0);
    let mut from = 0;
    let mut window = Tally::new(votes, place_cap_units);
    for to in 0..kept.len() {
        window.add(kept[to].0);
        while kept[to].1 - kept[from].1 > WINDOW_SEC {
            window.remove(kept[from].0);
            from += 1;
        }
        let segments = window.segments;
        let score = window.units * segments.min(6) as i64;
        if score > best_score {
            best_score = score;
            best_from = from;
            best_to = to;
            best_segments = segments;
        }
    }
    let mut firsts = Vec::new();
    let mut in_cluster = Vec::new();
    let mut times = Vec::new();
    for &(a, shift) in &kept[best_from..=best_to] {
        in_cluster.push(shift);
        times.push(votes.all[a].media_sec);
        if votes.all[a].first {
            firsts.push(shift);
        }
    }
    let center = if firsts.len() >= 2 { median(&firsts) } else { median(&in_cluster) };
    // Strongest competing cluster more than 2 s away.
    let far: Vec<(usize, f64)> = kept.iter().copied().filter(|(_, s)| (s - center).abs() > 2.0).collect();
    let mut runner_up = 0i64;
    let mut f = 0;
    let mut far_window = Tally::new(votes, place_cap_units);
    for t in 0..far.len() {
        far_window.add(far[t].0);
        while far[t].1 - far[f].1 > WINDOW_SEC {
            far_window.remove(far[f].0);
            f += 1;
        }
        runner_up = runner_up.max(far_window.units);
    }
    let first_sec = times.iter().copied().fold(f64::INFINITY, f64::min);
    let last_sec = times.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    Some(AnchorFit {
        scale,
        shift_sec: center,
        score: best_score as f64 / (WEIGHT_UNITS as f64 * 6.0),
        segments: best_segments,
        runner_up: runner_up as f64 / WEIGHT_UNITS as f64,
        span_sec: last_sec - first_sec,
        anchor_sec: median(&times),
        first_sec,
        last_sec,
    })
}
