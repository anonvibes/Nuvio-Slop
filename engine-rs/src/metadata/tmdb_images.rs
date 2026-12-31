//! TmdbImages.kt and `buildImageUrl` of TmdbMetadataService.kt.

pub fn build_image_url(path: Option<&str>, size: &str) -> Option<String> {
    let clean = path.map(str::trim).filter(|p| !p.is_empty())?;
    Some(format!("https://image.tmdb.org/t/p/{size}{clean}"))
}

pub fn tmdb_image_languages(language: &str) -> String {
    let normalized = super::tmdb_metadata_service::normalize_tmdb_language(Some(language));
    let short = normalized.split('-').next().unwrap_or("").to_string();
    let mut out: Vec<String> = Vec::new();
    for value in [short, normalized, "en".to_string(), "null".to_string()] {
        if !out.contains(&value) { out.push(value); }
    }
    out.join(",")
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
pub(crate) struct TmdbImagesResponse {
    #[serde(default)]
    pub logos: Vec<TmdbImage>,
    #[serde(default)]
    #[allow(dead_code)]
    pub backdrops: Vec<TmdbImage>,
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
pub(crate) struct TmdbImage {
    #[serde(rename = "file_path", default)]
    pub file_path: Option<String>,
    #[serde(rename = "iso_639_1", default)]
    pub iso6391: Option<String>,
    #[serde(rename = "iso_3166_1", default)]
    pub iso31661: Option<String>,
}

pub(crate) fn select_best_localized_image_path(images: &[TmdbImage], normalized_language: &str) -> Option<String> {
    let mut parts = normalized_language.splitn(2, '-');
    let language = parts.next().unwrap_or("").to_string();
    let region = parts
        .next()
        .map(str::to_uppercase)
        .filter(|r| r.chars().count() == 2)
        .or_else(|| match language.as_str() {
            "pt" => Some("PT".to_string()),
            "es" => Some("ES".to_string()),
            _ => None,
        });
    let mut usable: Vec<&TmdbImage> =
        images.iter().filter(|i| i.file_path.as_deref().is_some_and(|p| !p.trim().is_empty())).collect();
    usable.sort_by_key(|i| {
        let same = i.iso6391.as_deref() == Some(language.as_str());
        std::cmp::Reverse((
            same && i.iso31661 == region,
            same && i.iso31661.is_none(),
            same,
            i.iso6391.as_deref() == Some("en"),
            i.iso6391.is_none(),
        ))
    });
    usable.first().and_then(|i| i.file_path.as_deref()).map(|p| p.trim().to_string())
}

/// Kotlin `TmdbImagesTest`.
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn images(value: serde_json::Value) -> Vec<TmdbImage> { serde_json::from_value(value).expect("images") }
    fn best(list: &[TmdbImage], language: &str) -> Option<String> { select_best_localized_image_path(list, language) }

    #[test]
    fn localized_artwork_wins_with_fallbacks() {
        let regional = images(json!([
            {"file_path": "/brazil.jpg", "iso_639_1": "pt", "iso_3166_1": "BR"},
            {"file_path": "/portuguese.jpg", "iso_639_1": "pt"},
            {"file_path": "/portugal.jpg", "iso_639_1": "pt", "iso_3166_1": "PT"},
        ]));
        assert_eq!(best(&regional, "pt-PT").as_deref(), Some("/portugal.jpg"));
        assert_eq!(best(&regional, "pt-BR").as_deref(), Some("/brazil.jpg"));
        assert_eq!(best(&regional, "pt").as_deref(), Some("/portugal.jpg"));

        let fallback = images(json!([
            {"file_path": "/textless.jpg"},
            {"file_path": "/english.jpg", "iso_639_1": "en"},
            {"file_path": "/brazil.jpg", "iso_639_1": "pt", "iso_3166_1": "BR"},
            {"file_path": "/portuguese.jpg", "iso_639_1": "pt"},
        ]));
        assert_eq!(best(&fallback, "pt-PT").as_deref(), Some("/portuguese.jpg"));
        assert_eq!(best(&fallback[..3], "pt-PT").as_deref(), Some("/brazil.jpg"));
        assert_eq!(best(&fallback[..2], "pt-PT").as_deref(), Some("/english.jpg"));
        assert_eq!(best(&fallback[..1], "pt-PT").as_deref(), Some("/textless.jpg"));

        let unusable = images(json!([
            {"file_path": " ", "iso_639_1": "ml"},
            {"iso_639_1": "ml"},
            {"file_path": "/english.jpg", "iso_639_1": "en"},
        ]));
        assert_eq!(best(&unusable, "ml").as_deref(), Some("/english.jpg"));
        assert_eq!(best(&[], "ml"), None);
        assert_eq!(best(&unusable[..2], "ml"), None);
    }

    #[test]
    fn the_image_language_query_includes_fallbacks() {
        assert_eq!(tmdb_image_languages("ml"), "ml,en,null");
        assert_eq!(tmdb_image_languages("pt_BR"), "pt,pt-BR,en,null");
        assert_eq!(tmdb_image_languages("es-419"), "es,es-MX,en,null");
        assert_eq!(tmdb_image_languages("en"), "en,null");
    }
}
