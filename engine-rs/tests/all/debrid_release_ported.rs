//! DebridFileSelectorReleaseTest.kt (the recorded releases are copied from the Kotlin file).

use nuvio_engine::debrid::{
    PremiumizeDirectDownloadFileDto, PremiumizeDirectDownloadFileSelector, RealDebridFileSelector,
    RealDebridTorrentFileDto, TorboxFileSelector, TorboxTorrentFileDto,
};
use nuvio_engine::streams::StreamClientResolve;

struct Release {
    title: &'static str,
    season: i32,
    episode: i32,
    file_idx: i32,
    filename: &'static str,
    description: &'static str,
    expected_id: i32,
    files: &'static [(i32, &'static str, i64)],
}

const RELEASES: &[Release] = &[
    Release {
        title: "The Office",
        season: 1,
        episode: 2,
        file_idx: 5,
        filename: "The.Office.S01E02.720p.BluRay.x264.DUAL-WWW.BLUDV.TV.mkv",
        description: "Vida de Escritório (The Office) 2005 - 1ª Temporada Completa Acesse o ORIGINAL WWW.BLUDV.TV 720P\nThe.Office.S01E02.720p.BluRay.x264.DUAL-WWW.BLUDV.TV.mkv\n👤 1 💾 541.09 MB ⚙️ Comando\nDual Audio / 🇬🇧 / 🇵🇹",
        expected_id: 3,
        files: &[
            (11, "Vida de Escritório (The Office) 2005 - 1ª Temporada Completa Acesse o ORIGINAL WWW.BLUDV.TV/BLUDV.TV.mp4", 53346313),
            (3, "Vida de Escritório (The Office) 2005 - 1ª Temporada Completa Acesse o ORIGINAL WWW.BLUDV.TV/The.Office.S01E02.720p.BluRay.x264.DUAL-WWW.BLUDV.TV.mkv", 567375172),
        ],
    },
    Release {
        title: "Breaking Bad",
        season: 1,
        episode: 2,
        file_idx: 246,
        filename: "Breaking Bad (2008) - S01E02 - Cat's in the Bag... (1080p BluRay x265 Silence).mkv",
        description: "Breaking Bad (2008) Season 1-5 S01-S05 (1080p BluRay x265 HEVC 10bit AAC 5 1 Silence) [QxR]\nSeason 1/Breaking Bad (2008) - S01E02 - Cat's in the Bag... (1080p BluRay x265 Silence).mkv\n👤 391 💾 2.04 GB ⚙️ ThePirateBay",
        expected_id: 3,
        files: &[
            (78, "Breaking Bad (2008) Season 1-5 S01-S05 (1080p BluRay x265 HEVC 10bit AAC 5.1 Silence)/Featurettes/Season 5/Featurettes 5.1/Deleted Scenes/1.mkv", 12515022),
            (3, "Breaking Bad (2008) Season 1-5 S01-S05 (1080p BluRay x265 HEVC 10bit AAC 5.1 Silence)/Season 1/Breaking Bad (2008) - S01E02 - Cat's in the Bag... (1080p BluRay x265 Silence).mkv", 2185130378),
        ],
    },
    Release {
        title: "Game of Thrones",
        season: 1,
        episode: 2,
        file_idx: 6,
        filename: "Game.Of.Thrones.S01E02.BluRay.720p.DUAL.WWW.COMANDOTORRENTS.COM.mkv",
        description: "] Game of Thrones 1ª a 7ª Temporada Completa [720p] [BluRay] [DUAL\n[COMANDOTORRENTS.COM] Game of Thrones 1ª Temporada Completa 2011 [720p] [DUAL]/Game.Of.Thrones.S01E02.BluRay.720p.DUAL.WWW.COMANDOTORRENTS.COM.mkv\n👤 46 💾 750.52 MB ⚙️ Comando\nDual Audio / 🇬🇧 / 🇵🇹",
        expected_id: 42,
        files: &[
            (5, "[ACESSE COMANDOTORRENTS.COM] Game of Thrones 1ª a 7ª Temporada Completa [720p] [BluRay] [DUAL]/[COMANDOTORRENTS.COM] Game of Thrones 7ª Temporada Completa 2017 [1080p] [DUAL]/COMANDOTORRENTS.COM.mp4", 7767348),
            (42, "[ACESSE COMANDOTORRENTS.COM] Game of Thrones 1ª a 7ª Temporada Completa [720p] [BluRay] [DUAL]/[COMANDOTORRENTS.COM] Game of Thrones 1ª Temporada Completa 2011 [720p] [DUAL]/Game.Of.Thrones.S01E02.BluRay.720p.DUAL.WWW.COMANDOTORRENTS.COM.mkv", 786979890),
        ],
    },
    Release {
        title: "Attack on Titan",
        season: 1,
        episode: 2,
        file_idx: 3,
        filename: "[TatakaeFuniSubs] Attack on Titan - S01E02 (BD 1080p AV1) [Dual Audio] [7B6EA33D].mkv",
        description: "[TatakaeFuniSubs] Attack on Titan S01-04 (BD 1080p) [Dual Audio] | OAD (OVA) | Shingeki no Kyojin (Full Series Batch)\nSeason 1/[TatakaeFuniSubs] Attack on Titan - S01E02 (BD 1080p AV1) [Dual Audio] [7B6EA33D].mkv\n👤 195 💾 497.32 MB ⚙️ NyaaSi\nDubbed / Dual Audio",
        expected_id: 15,
        files: &[
            (2, "Attack on Titan S01-04 (BD 1080p) [Dual Audio] [TatakaeFuniSubs]/Season 1/[TatakaeFuniSubs] Attack on Titan - S01E14 (BD 1080p AV1) [Dual Audio] [6981699D].mkv", 356036376),
            (15, "Attack on Titan S01-04 (BD 1080p) [Dual Audio] [TatakaeFuniSubs]/Season 1/[TatakaeFuniSubs] Attack on Titan - S01E02 (BD 1080p AV1) [Dual Audio] [7B6EA33D].mkv", 521477716),
        ],
    },
    Release {
        title: "Stranger Things",
        season: 2,
        episode: 3,
        file_idx: 24,
        filename: "Stranger.Things.S02E03.720p.WEB-DL.6CH.x264.DUAL-WWW.BLUDV.COM.mkv",
        description: "Stranger Things 2017 - 2ª Temporada Completa [WEB-DL] WWW.BLUDV.COM\nStranger.Things.S02E03.720p.WEB-DL.6CH.x264.DUAL-WWW.BLUDV.COM.mkv\n👤 5 💾 879.54 MB ⚙️ Comando\nDual Audio / 🇬🇧 / 🇵🇹",
        expected_id: 6,
        files: &[
            (2, "Stranger Things 2017 - 2ª Temporada Completa [WEB-DL] WWW.BLUDV.COM/BLUDV.mp4", 33957794),
            (6, "Stranger Things 2017 - 2ª Temporada Completa [WEB-DL] WWW.BLUDV.COM/Stranger.Things.S02E03.720p.WEB-DL.6CH.x264.DUAL-WWW.BLUDV.COM.mkv", 922263595),
        ],
    },
    Release {
        title: "Sentenced to Be a Hero",
        season: 1,
        episode: 2,
        file_idx: 1,
        filename: "Sentenced to Be a Hero - S01E02 (BD 1080p x265 Opus) [Dual Audio] [PMR].mkv",
        description: "[PMR] Sentenced to Be a Hero Season 1 (S01) (BD 1080p x265 Opus) [Dual Audio] | Yuusha Kei ni Shosu: Choubatsu Yuusha 9004-tai Keimu Kiroku\nSentenced to Be a Hero - S01E02 (BD 1080p x265 Opus) [Dual Audio] [PMR].mkv\n👤 20 💾 4.49 GB ⚙️ NyaaSi\nDubbed / Dual Audio",
        expected_id: 4,
        files: &[
            (3, "Sentenced to Be a Hero S01 (BD 1080p x265 Opus) [Dual Audio] [PMR]/Sentenced to Be a Hero - S01E01 (BD 1080p x265 Opus) [Dual Audio] [PMR].mkv", 12359794201),
            (4, "Sentenced to Be a Hero S01 (BD 1080p x265 Opus) [Dual Audio] [PMR]/Sentenced to Be a Hero - S01E02 (BD 1080p x265 Opus) [Dual Audio] [PMR].mkv", 4817912734),
        ],
    },
];

#[test]
fn recorded_releases_select_the_requested_file_across_providers_and_file_orders() {
    assert_eq!(RELEASES.len(), 6);
    for release in RELEASES {
        let resolve = StreamClientResolve {
            filename: Some(release.filename.to_string()),
            torrent_name: Some(release.description.to_string()),
            file_idx: Some(release.file_idx),
            season: Some(release.season),
            episode: Some(release.episode),
            ..Default::default()
        };
        let (season, episode) = (Some(release.season), Some(release.episode));
        let expected = release.files.iter().find(|f| f.0 == release.expected_id).unwrap();
        let mut reversed = release.files.to_vec();
        reversed.reverse();
        for files in [release.files.to_vec(), reversed] {
            let torbox: Vec<TorboxTorrentFileDto> = files
                .iter()
                .map(|f| TorboxTorrentFileDto { id: Some(f.0), name: Some(f.1.to_string()), size: Some(f.2), ..Default::default() })
                .collect();
            let selected = TorboxFileSelector.select_file(&torbox, &resolve, season, episode);
            assert_eq!(selected.and_then(|f| f.id), Some(expected.0), "{}", release.title);

            let real_debrid: Vec<RealDebridTorrentFileDto> = files
                .iter()
                .map(|f| RealDebridTorrentFileDto { id: Some(f.0), path: Some(f.1.to_string()), bytes: Some(f.2), ..Default::default() })
                .collect();
            let selected = RealDebridFileSelector.select_file(&real_debrid, &resolve, season, episode);
            assert_eq!(selected.and_then(|f| f.id), Some(expected.0), "{}", release.title);

            let premiumize: Vec<PremiumizeDirectDownloadFileDto> = files
                .iter()
                .map(|f| PremiumizeDirectDownloadFileDto {
                    path: Some(f.1.to_string()),
                    size: Some(f.2),
                    link: Some(format!("https://example.com/{}", f.0)),
                })
                .collect();
            let selected = PremiumizeDirectDownloadFileSelector.select_file(&premiumize, &resolve, season, episode);
            assert_eq!(selected.and_then(|f| f.path.as_deref()), Some(expected.1), "{}", release.title);
        }
    }
}
