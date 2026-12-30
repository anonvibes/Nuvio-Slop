//! Port of DebridFileSelectors.kt.
use regex::Regex;

use super::{PremiumizeDirectDownloadFileDto, RealDebridTorrentFileDto, TorboxTorrentFileDto};
use crate::streams::StreamClientResolve;

pub struct TorboxFileSelector;
impl TorboxFileSelector {
    pub fn select_file<'a>(&self, files: &'a [TorboxTorrentFileDto], resolve: &StreamClientResolve, season: Option<i32>, episode: Option<i32>) -> Option<&'a TorboxTorrentFileDto> {
        select_debrid_file(
            files, resolve, season, episode,
            |f| f.display_name(),
            |f| f.mime_type.as_deref().unwrap_or("").to_lowercase().starts_with("video/") || has_video_extension(&f.display_name()),
            |f| f.size.unwrap_or(0),
        )
    }
}

pub struct RealDebridFileSelector;
impl RealDebridFileSelector {
    pub fn select_file<'a>(&self, files: &'a [RealDebridTorrentFileDto], resolve: &StreamClientResolve, season: Option<i32>, episode: Option<i32>) -> Option<&'a RealDebridTorrentFileDto> {
        select_debrid_file(
            files, resolve, season, episode,
            |f| f.path.clone().unwrap_or_default(),
            |f| has_video_extension(&f.display_name()),
            |f| f.bytes.unwrap_or(0),
        )
    }
}

pub struct PremiumizeDirectDownloadFileSelector;
impl PremiumizeDirectDownloadFileSelector {
    pub fn select_file<'a>(&self, files: &'a [PremiumizeDirectDownloadFileDto], resolve: &StreamClientResolve, season: Option<i32>, episode: Option<i32>) -> Option<&'a PremiumizeDirectDownloadFileDto> {
        select_debrid_file(
            files, resolve, season, episode,
            |f| f.path.clone().unwrap_or_default(),
            |f| f.link.as_deref().is_some_and(|l| !l.trim().is_empty()) && has_video_extension(&f.display_name()),
            |f| f.size.unwrap_or(0),
        )
    }
}

impl PremiumizeDirectDownloadFileDto {
    pub fn display_name(&self) -> String {
        let path = self.path.clone().unwrap_or_default();
        let name = path.rsplit('/').next().unwrap_or("").rsplit('\\').next().unwrap_or("");
        if name.trim().is_empty() { path.clone() } else { name.to_string() }
    }
}

/// `matches.singleOrNull()`.
fn single<T>(mut matches: Vec<T>) -> Option<T> {
    if matches.len() == 1 { matches.pop() } else { None }
}

fn select_debrid_file<'a, T>(
    files: &'a [T],
    resolve: &StreamClientResolve,
    season: Option<i32>,
    episode: Option<i32>,
    path: impl Fn(&T) -> String,
    is_playable: impl Fn(&T) -> bool,
    size: impl Fn(&T) -> i64,
) -> Option<&'a T> {
    let playable: Vec<&'a T> = files.iter().filter(|f| is_playable(f)).collect();
    if playable.is_empty() {
        return None;
    }

    let raw_filename = resolve.stream.as_ref().and_then(|s| s.raw.as_ref()).and_then(|r| r.filename.as_deref());
    let mut names: Vec<String> = Vec::new();
    for name in [resolve.filename.as_deref(), raw_filename].into_iter().flatten() {
        let name = normalized_path(name);
        if !name.trim().is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    for name in &names {
        let matches = matching_files(&playable, name, &path);
        if !matches.is_empty() {
            return single(matches);
        }
    }
    // Some addons send the release/folder name without an extension; try only after every strict match.
    for name in &names {
        let matches = matching_release_name(&playable, name, &path);
        if !matches.is_empty() {
            return single(matches);
        }
    }

    let pattern = build_episode_pattern(season.or(resolve.season), episode.or(resolve.episode));
    if let Some(pattern) = &pattern {
        let matches: Vec<&'a T> = playable
            .iter()
            .copied()
            .filter(|f| pattern.is_match(after_slash(&normalized_path(&path(f)))))
            .collect();
        if !matches.is_empty() {
            return single(matches);
        }
    }

    if !names.is_empty() || pattern.is_some() {
        return None;
    }

    if let Some(index) = resolve.file_idx {
        return usize::try_from(index).ok().and_then(|i| files.get(i)).filter(|f| is_playable(f));
    }

    // maxByOrNull keeps the first of equal sizes.
    let mut best: Option<&'a T> = None;
    for file in playable {
        if best.is_none_or(|b| size(file) > size(b)) {
            best = Some(file);
        }
    }
    best
}

fn after_slash(value: &str) -> &str {
    value.rsplit('/').next().unwrap_or(value)
}

fn normalized_path(value: &str) -> String {
    let value = value.trim().replace('\\', "/");
    value.strip_prefix('/').map(str::to_string).unwrap_or(value)
}

fn equals(a: &str, b: &str, ignore_case: bool) -> bool {
    if ignore_case { a.to_lowercase() == b.to_lowercase() } else { a == b }
}

fn ends_with(a: &str, b: &str, ignore_case: bool) -> bool {
    if ignore_case { a.to_lowercase().ends_with(&b.to_lowercase()) } else { a.ends_with(b) }
}

type Normalize = fn(&str) -> String;
const NORMALIZERS: [Normalize; 2] = [|s| s.to_string(), |s| s.replace(" & ", " and ")];

fn matching_files<'a, T>(files: &[&'a T], name: &str, path: &impl Fn(&T) -> String) -> Vec<&'a T> {
    for normalize in NORMALIZERS {
        let wanted = normalize(name);
        for ignore_case in [false, true] {
            let matches: Vec<&'a T> = files
                .iter()
                .copied()
                .filter(|f| {
                    let file_path = normalize(&normalized_path(&path(f)));
                    equals(&file_path, &wanted, ignore_case)
                        || (wanted.contains('/') && ends_with(&file_path, &format!("/{wanted}"), ignore_case))
                })
                .collect();
            if !matches.is_empty() {
                return matches;
            }
        }
        let basename = after_slash(&wanted);
        for ignore_case in [false, true] {
            let matches: Vec<&'a T> = files
                .iter()
                .copied()
                .filter(|f| equals(&normalize(after_slash(&normalized_path(&path(f)))), basename, ignore_case))
                .collect();
            if !matches.is_empty() {
                return matches;
            }
        }
    }
    Vec::new()
}

fn matching_release_name<'a, T>(files: &[&'a T], name: &str, path: &impl Fn(&T) -> String) -> Vec<&'a T> {
    for normalize in NORMALIZERS {
        let release = normalize(name);
        for ignore_case in [false, true] {
            let matches: Vec<&'a T> = files
                .iter()
                .copied()
                .filter(|f| {
                    let file = normalize(&remove_video_extension(&normalized_path(&path(f))));
                    if release.contains('/') {
                        equals(&file, &release, ignore_case) || ends_with(&file, &format!("/{release}"), ignore_case)
                    } else {
                        equals(after_slash(&file), &release, ignore_case)
                    }
                })
                .collect();
            if !matches.is_empty() {
                return matches;
            }
        }
    }
    Vec::new()
}

const VIDEO_EXTENSIONS: [&str; 10] = [".mp4", ".mkv", ".webm", ".avi", ".mov", ".m4v", ".ts", ".m2ts", ".wmv", ".flv"];

fn ends_with_extension(value: &str, extension: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= extension.len() && bytes[bytes.len() - extension.len()..].eq_ignore_ascii_case(extension.as_bytes())
}

fn remove_video_extension(value: &str) -> String {
    match VIDEO_EXTENSIONS.iter().find(|e| ends_with_extension(value, e)) {
        Some(extension) => value[..value.len() - extension.len()].to_string(),
        None => value.to_string(),
    }
}

fn has_video_extension(value: &str) -> bool {
    VIDEO_EXTENSIONS.iter().any(|e| ends_with_extension(value, e))
}

fn build_episode_pattern(season: Option<i32>, episode: Option<i32>) -> Option<Regex> {
    let (season, episode) = (season?, episode?);
    // Kotlin uses lookarounds; only "is there a match" is asked, so consuming the neighbours is the same.
    Regex::new(&format!("(?i)(?:^|[^a-z0-9])(?:s0*{season}e0*{episode}|0*{season}x0*{episode})(?:[^0-9]|$)")).ok()
}
