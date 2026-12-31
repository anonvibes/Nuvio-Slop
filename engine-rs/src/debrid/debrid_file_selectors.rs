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

/// Kotlin `DebridFileSelectorTest`.
#[cfg(test)]
mod tests {
    use super::*;

    fn file(id: i32, name: &str, size: i64) -> TorboxTorrentFileDto {
        TorboxTorrentFileDto { id: Some(id), name: Some(name.to_string()), size: Some(size), ..Default::default() }
    }
    fn resolve() -> StreamClientResolve {
        StreamClientResolve {
            type_: Some("debrid".into()),
            service: Some("torbox".into()),
            is_cached: Some(true),
            info_hash: Some("hash".into()),
            ..Default::default()
        }
    }
    fn named(filename: &str) -> StreamClientResolve { StreamClientResolve { filename: Some(filename.into()), ..resolve() } }
    fn at(index: i32) -> StreamClientResolve { StreamClientResolve { file_idx: Some(index), ..resolve() } }
    fn pick(files: &[TorboxTorrentFileDto], resolve: &StreamClientResolve, season: Option<i32>, episode: Option<i32>) -> Option<i32> {
        TorboxFileSelector.select_file(files, resolve, season, episode).and_then(|f| f.id)
    }

    #[test]
    fn index_is_the_source_list_position_not_the_provider_id() {
        assert_eq!(pick(&[file(1, "small.mkv", 1), file(8, "target.mkv", 2)], &at(8), None, None), None);
        let files = [file(0, "Read Me.txt", 1), file(85, "Show.S01E01.mkv", 500), file(1, "Show.S08E13.mkv", 900)];
        assert_eq!(pick(&files, &at(1), None, None), Some(85));
        let two = [file(5, "first.mkv", 100), file(9, "second.mkv", 200)];
        assert_eq!(pick(&two, &at(2), None, None), None);
        assert_eq!(pick(&two, &at(-1), None, None), None);
        assert_eq!(pick(&two, &at(0), None, None), Some(5));
    }

    #[test]
    fn filename_hints_win_over_index_and_size() {
        let files = [file(4, "Show.S01E01.mkv", 200), file(8, "Show.S01E02.mkv", 100)];
        let mut both = named("Show.S01E02.mkv");
        both.stream = Some(crate::streams::StreamClientResolveStream {
            raw: Some(crate::streams::StreamClientResolveRaw { filename: Some("Show.S01E01.mkv".into()), ..Default::default() }),
        });
        assert_eq!(pick(&files, &both, Some(1), Some(1)), Some(8));
        both.filename = None;
        assert_eq!(pick(&files, &both, None, None), Some(4));

        let unicode = [
            file(1, "\u{4f5c}\u{54c1}\u{4e00}.mkv", 300),
            file(3, "\u{4f5c}\u{54c1}\u{4e8c}.mkv", 100),
            file(4, "Show.S01E02.mkv", 400),
            file(5, "Show-S01E02.mkv", 100),
        ];
        assert_eq!(pick(&unicode, &named("\u{4f5c}\u{54c1}\u{4e8c}.mkv"), None, None), Some(3));
        assert_eq!(pick(&unicode, &named("Show-S01E02.mkv"), None, None), Some(5));
        assert_eq!(pick(&[file(0, "Film and More.mkv", 1)], &named("Film & More.mkv"), None, None), Some(0));

        let seasons = [file(1, "Show/Season 1/Episode 02.mkv", 200), file(2, "Show/Season 2/Episode 02.mkv", 100)];
        assert_eq!(pick(&seasons, &named("Season 2\\Episode 02.mkv"), None, None), Some(2));
        assert_eq!(pick(&seasons, &named("Season 2/Episode 02"), None, None), Some(2));
        assert_eq!(pick(&seasons, &named("Episode 02.mkv"), None, None), None);

        let cased = [file(1, "Season 4/Attack on Titan - 02.mkv", 200), file(2, "Season 1/Attack On Titan - 02.mkv", 100)];
        assert_eq!(pick(&cased, &named("Attack On Titan - 02.mkv"), None, None), Some(2));
        assert_eq!(pick(&cased, &named("ATTACK ON TITAN - 02.MKV"), None, None), None);
        assert_eq!(pick(&cased[1..], &named("ATTACK ON TITAN - 02.MKV"), None, None), Some(2));
    }

    #[test]
    fn release_names_without_an_extension_match_but_never_a_lone_sample() {
        let release = "Movie.2026.2160p.WEB-DL.DDP5.1.H.265-GRP";
        let files = [file(0, &format!("{release}/Sample/{release}.sample.mkv"), 50), file(1, &format!("{release}/{release}.mkv"), 19_000)];
        assert_eq!(pick(&files, &named(release), None, None), Some(1));
        let archive = [file(0, "Movie.2026/Movie.2026.rar", 19_000), file(1, "Movie.2026/Sample/Movie.2026.sample.mkv", 50)];
        assert_eq!(pick(&archive, &named("Movie.2026.mkv"), None, None), None);
        assert_eq!(pick(&[file(0, "Show.S01E04.mkv", 900)], &named("Show.S01E05.mkv"), None, Some(5)), None);
    }

    #[test]
    fn episode_patterns_are_strict_and_the_largest_video_is_the_last_resort() {
        let files = [
            file(1, "Show.S01E02/Show.S01E20.mkv", 900),
            file(2, "Show.1x20.mkv", 800),
            file(3, "Show.1x02.mkv", 100),
        ];
        assert_eq!(pick(&files, &resolve(), Some(1), Some(2)), Some(3));
        assert_eq!(pick(&files[..2], &at(0), Some(1), Some(2)), None);
        let twice = [file(1, "Show.S01E01.mkv", 900), file(2, "Show.S01E02.720p.mkv", 200), file(3, "Show.S01E02.1080p.mkv", 400)];
        assert_eq!(pick(&twice, &resolve(), Some(1), Some(3)), None);
        assert_eq!(pick(&twice, &resolve(), Some(1), Some(2)), None);
        let plain = [file(1, "sample.txt", 999), file(2, "episode.mkv", 200), file(3, "episode-1080p.mp4", 500)];
        assert_eq!(pick(&plain, &resolve(), None, None), Some(3));
    }

    #[test]
    fn the_other_services_pick_by_episode_then_size() {
        let rd = |id, path: &str, bytes| RealDebridTorrentFileDto { id: Some(id), path: Some(path.into()), bytes: Some(bytes), selected: None };
        let files = [rd(1, "/Show.S01E01.mkv", 1_000), rd(2, "/Show.S01E02.mkv", 2_000)];
        let wanted = StreamClientResolve { season: Some(1), episode: Some(1), ..resolve() };
        assert_eq!(RealDebridFileSelector.select_file(&files, &wanted, None, None).and_then(|f| f.id), Some(1));

        let pm = |path: &str, size, link: Option<&str>| PremiumizeDirectDownloadFileDto {
            path: Some(path.into()),
            size: Some(size),
            link: link.map(str::to_string),
        };
        let files = [
            pm("small.mp4", 1_000, Some("https://pm.invalid/small")),
            pm("large.mkv", 3_000, Some("https://pm.invalid/large")),
            pm("large-without-link.mkv", 9_000, None),
        ];
        let found = PremiumizeDirectDownloadFileSelector.select_file(&files, &resolve(), None, None);
        assert_eq!(found.and_then(|f| f.path.as_deref()), Some("large.mkv"));
    }

    #[test]
    fn episode_pattern_beats_the_title_and_extensionless_hints_stay_strict() {
        let office = [file(1, "The.Office.US.S08E13.Jury.Duty.mkv", 900), file(85, "The.Office.US.S01E01.Pilot.mkv", 500)];
        let titled = StreamClientResolve { title: Some("The Office".into()), season: Some(1), episode: Some(1), ..resolve() };
        assert_eq!(pick(&office, &titled, Some(1), Some(1)), Some(85));

        let release = "Movie 2026 4K 2160p WEB DL DUAL DDP5.1 H 265-GRP";
        let mut nested = file(0, &format!("{release}/{release}.mkv"), 19_000);
        nested.mime_type = Some("video/x-matroska".into());
        assert_eq!(pick(&[nested], &named(release), None, None), Some(0));

        let two = [file(0, "Rel/Rel.mkv", 900), file(1, "Rel/Sample/Rel.mkv", 50)];
        let mut both = named("Rel");
        both.stream = Some(crate::streams::StreamClientResolveStream {
            raw: Some(crate::streams::StreamClientResolveRaw { filename: Some("Rel/Rel.mkv".into()), ..Default::default() }),
        });
        assert_eq!(pick(&two, &both, None, None), Some(0));

        let renamed = [file(0, "Tom and Jerry 2021 1080p/Tom and Jerry 2021 1080p.mkv", 900)];
        assert_eq!(pick(&renamed, &named("Tom & Jerry 2021 1080p"), None, None), Some(0));

        let token = "Movie.2026.720p.HD.TS";
        assert_eq!(pick(&[file(0, &format!("{token}/{token}.mkv"), 900)], &named(token), None, None), Some(0));

        let mut sample = file(0, "Movie.2026.1080p.Sample", 50);
        sample.mime_type = Some("video/x-matroska".into());
        let pack = [sample, file(1, "Pack/Movie.2026.1080p.mkv", 900)];
        assert_eq!(pick(&pack, &named("Movie.2026.1080p"), None, None), Some(1));
    }

    #[test]
    fn a_real_addon_filename_wins_over_the_index() {
        let files = [
            file(0, "Request High Bitrate Stuff in Here.txt", 1),
            file(85, "The Office US S01-S09/The.Office.US.S01E01.Pilot.1080p.BluRay.Remux.mkv", 5_303_936_915),
            file(1, "The Office US S01-S09/The.Office.US.S08E13.Jury.Duty.1080p.BluRay.Remux.mkv", 5_859_312_140),
        ];
        let wanted = StreamClientResolve {
            season: Some(1),
            episode: Some(1),
            file_idx: Some(1),
            ..named("The.Office.US.S01E01.Pilot.1080p.BluRay.Remux.mkv")
        };
        assert_eq!(pick(&files, &wanted, Some(1), Some(1)), Some(85));
    }
}
