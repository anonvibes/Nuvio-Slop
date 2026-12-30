//! TmdbAgeRatings.kt

fn language_default_region(code: &str) -> Option<&'static str> {
    Some(match code {
        "ar" => "SA", "bg" => "BG", "bs" => "BA", "cs" => "CZ", "da" => "DK",
        "de" => "DE", "el" => "GR", "es" => "ES", "et" => "EE", "fi" => "FI",
        "fr" => "FR", "he" => "IL", "hi" => "IN", "hr" => "HR", "hu" => "HU",
        "id" => "ID", "it" => "IT", "ja" => "JP", "ko" => "KR", "lt" => "LT",
        "lv" => "LV", "nb" => "NO", "nl" => "NL", "no" => "NO", "pl" => "PL", "pt" => "PT",
        "ro" => "RO", "ru" => "RU", "sk" => "SK", "sl" => "SI", "sr" => "RS",
        "sv" => "SE", "th" => "TH", "tr" => "TR", "uk" => "UA", "ur" => "PK", "vi" => "VN",
        "zh" => "CN",
        _ => return None,
    })
}

pub fn preferred_age_rating_regions(normalized_language: &str) -> Vec<String> {
    let mut parts = normalized_language.splitn(2, '-');
    let code = parts.next().unwrap_or("").to_lowercase();
    let region = parts
        .next()
        .map(str::to_uppercase)
        .filter(|r| r.chars().count() == 2)
        .or_else(|| language_default_region(&code).map(str::to_string));
    let mut out: Vec<String> = Vec::new();
    for value in region.into_iter().chain(["US".to_string(), "GB".to_string()]) {
        if !out.contains(&value) { out.push(value); }
    }
    out
}
