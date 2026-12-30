//! Port of PlayerLanguagePreferences(.desktop).kt.

use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq)]
pub struct LanguagePreferenceOption {
    pub code: String,
    /// English label (Kotlin `labelRes`).
    pub label: String,
}

pub struct AudioLanguageOption;
impl AudioLanguageOption {
    pub const DEFAULT: &'static str = "default";
    pub const DEVICE: &'static str = "device";
    pub const ORIGINAL: &'static str = "original";
}

pub struct SubtitleLanguageOption;
impl SubtitleLanguageOption {
    pub const NONE: &'static str = "none";
    pub const DEVICE: &'static str = "device";
    pub const FORCED: &'static str = "forced";
}

const AVAILABLE: &[(&str, &str)] = &[
    ("af", "Afrikaans"), ("sq", "Albanian"), ("am", "Amharic"), ("ar", "Arabic"), ("hy", "Armenian"),
    ("az", "Azerbaijani"), ("eu", "Basque"), ("be", "Belarusian"), ("bn", "Bengali"), ("bs", "Bosnian"),
    ("bg", "Bulgarian"), ("my", "Burmese"), ("ca", "Catalan"), ("zh", "Chinese"),
    ("zh-CN", "Chinese (Simplified)"), ("zh-TW", "Chinese (Traditional)"), ("hr", "Croatian"), ("cs", "Czech"),
    ("da", "Danish"), ("nl", "Dutch"), ("en", "English"), ("et", "Estonian"), ("tl", "Filipino"),
    ("fi", "Finnish"), ("fr", "French"), ("gl", "Galician"), ("ka", "Georgian"), ("de", "German"),
    ("el", "Greek"), ("gu", "Gujarati"), ("he", "Hebrew"), ("hi", "Hindi"), ("hu", "Hungarian"),
    ("is", "Icelandic"), ("id", "Indonesian"), ("ga", "Irish"), ("it", "Italian"), ("ja", "Japanese"),
    ("kn", "Kannada"), ("kk", "Kazakh"), ("km", "Khmer"), ("ko", "Korean"), ("lo", "Lao"), ("lv", "Latvian"),
    ("lt", "Lithuanian"), ("mk", "Macedonian"), ("ms", "Malay"), ("ml", "Malayalam"), ("mt", "Maltese"),
    ("mr", "Marathi"), ("mn", "Mongolian"), ("ne", "Nepali"), ("no", "Norwegian"), ("pa", "Punjabi"),
    ("fa", "Persian"), ("pl", "Polish"), ("pt", "Portuguese (Portugal)"), ("pt-BR", "Portuguese (Brazil)"),
    ("ro", "Romanian"), ("ru", "Russian"), ("sr", "Serbian"), ("si", "Sinhala"), ("sk", "Slovak"),
    ("sl", "Slovenian"), ("es", "Spanish"), ("es-419", "Spanish (Latin America)"), ("sw", "Swahili"),
    ("sv", "Swedish"), ("ta", "Tamil"), ("te", "Telugu"), ("th", "Thai"), ("tr", "Turkish"),
    ("uk", "Ukrainian"), ("ur", "Urdu"), ("uz", "Uzbek"), ("vi", "Vietnamese"), ("cy", "Welsh"), ("zu", "Zulu"),
];

const CODE_ALIASES: &[(&str, &str)] = &[
    ("pt-pt", "pt"), ("pt-br", "pt-BR"), ("br", "pt-BR"), ("pob", "pt-BR"), ("eng", "en"), ("gb", "en"),
    ("en-gb", "en"), ("spa", "es"), ("es-la", "es-419"), ("es-lat", "es-419"), ("fra", "fr"), ("fre", "fr"),
    ("deu", "de"), ("ger", "de"), ("ita", "it"), ("por", "pt"), ("rus", "ru"), ("jpn", "ja"), ("kor", "ko"),
    ("zho", "zh"), ("chi", "zh"), ("zht", "zh-TW"), ("zhs", "zh-CN"), ("chi-tw", "zh-TW"), ("chi-cn", "zh-CN"),
    ("zh-tw", "zh-TW"), ("zh-cn", "zh-CN"), ("ara", "ar"), ("hin", "hi"), ("nld", "nl"), ("dut", "nl"),
    ("pol", "pl"), ("swe", "sv"), ("nor", "no"), ("dan", "da"), ("fin", "fi"), ("tur", "tr"), ("ell", "el"),
    ("gre", "el"), ("heb", "he"), ("tha", "th"), ("vie", "vi"), ("ind", "id"), ("msa", "ms"), ("may", "ms"),
    ("ces", "cs"), ("cze", "cs"), ("hun", "hu"), ("ron", "ro"), ("rum", "ro"), ("ukr", "uk"), ("bul", "bg"),
    ("hrv", "hr"), ("srp", "sr"), ("slk", "sk"), ("slo", "sk"), ("slv", "sl"), ("cat", "ca"), ("alb", "sq"),
    ("sqi", "sq"), ("bos", "bs"), ("mac", "mk"), ("mkd", "mk"), ("lav", "lv"), ("lit", "lt"), ("est", "et"),
    ("isl", "is"), ("ice", "is"), ("glg", "gl"), ("baq", "eu"), ("eus", "eu"), ("wel", "cy"), ("cym", "cy"),
    ("gle", "ga"), ("ben", "bn"), ("tam", "ta"), ("tel", "te"), ("mal", "ml"), ("kan", "kn"), ("mar", "mr"),
    ("pan", "pa"), ("guj", "gu"), ("urd", "ur"), ("fas", "fa"), ("per", "fa"), ("amh", "am"), ("swa", "sw"),
    ("zul", "zu"), ("afr", "af"), ("mlt", "mt"), ("bel", "be"), ("geo", "ka"), ("kat", "ka"), ("arm", "hy"),
    ("hye", "hy"), ("aze", "az"), ("kaz", "kk"), ("uzb", "uz"), ("mon", "mn"), ("khm", "km"), ("lao", "lo"),
    ("mya", "my"), ("bur", "my"), ("sin", "si"), ("nep", "ne"), ("tgl", "tl"), ("fil", "tl"),
];

const NAME_ALIASES: &[(&str, &str)] = &[
    ("afrikaans", "af"), ("albanian", "sq"), ("amharic", "am"), ("arabic", "ar"), ("armenian", "hy"),
    ("azerbaijani", "az"), ("basque", "eu"), ("belarusian", "be"), ("bengali", "bn"), ("bosnian", "bs"),
    ("bulgarian", "bg"), ("burmese", "my"), ("catalan", "ca"), ("chinese", "zh"), ("mandarin", "zh"),
    ("croatian", "hr"), ("czech", "cs"), ("danish", "da"), ("dutch", "nl"), ("english", "en"),
    ("estonian", "et"), ("filipino", "tl"), ("finnish", "fi"), ("french", "fr"), ("galician", "gl"),
    ("georgian", "ka"), ("german", "de"), ("greek", "el"), ("gujarati", "gu"), ("hebrew", "he"),
    ("hindi", "hi"), ("hungarian", "hu"), ("icelandic", "is"), ("indonesian", "id"), ("irish", "ga"),
    ("italian", "it"), ("japanese", "ja"), ("kannada", "kn"), ("kazakh", "kk"), ("khmer", "km"),
    ("korean", "ko"), ("lao", "lo"), ("latvian", "lv"), ("lithuanian", "lt"), ("macedonian", "mk"),
    ("malay", "ms"), ("malayalam", "ml"), ("maltese", "mt"), ("marathi", "mr"), ("mongolian", "mn"),
    ("nepali", "ne"), ("norwegian", "no"), ("persian", "fa"), ("polish", "pl"), ("punjabi", "pa"),
    ("romanian", "ro"), ("russian", "ru"), ("serbian", "sr"), ("sinhala", "si"), ("slovak", "sk"),
    ("slovenian", "sl"), ("swahili", "sw"), ("swedish", "sv"), ("tamil", "ta"), ("telugu", "te"),
    ("thai", "th"), ("turkish", "tr"), ("ukrainian", "uk"), ("urdu", "ur"), ("uzbek", "uz"),
    ("vietnamese", "vi"), ("welsh", "cy"), ("zulu", "zu"),
];

/// Longest names first; the sort is stable.
fn names_longest_first() -> &'static [(&'static str, &'static str)] {
    static SORTED: OnceLock<Vec<(&str, &str)>> = OnceLock::new();
    SORTED.get_or_init(|| {
        let mut list = NAME_ALIASES.to_vec();
        list.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
        list
    })
}

fn code_alias(code: &str) -> Option<&'static str> {
    CODE_ALIASES.iter().find(|(alias, _)| *alias == code).map(|(_, value)| *value)
}

/// Kotlin `AvailableLanguageOptions`.
pub fn available_language_options() -> Vec<LanguagePreferenceOption> {
    AVAILABLE
        .iter()
        .map(|(code, label)| LanguagePreferenceOption { code: code.to_string(), label: label.to_string() })
        .collect()
}

pub fn normalize_language_code(language: Option<&str>) -> Option<String> {
    let raw = language?.trim().replace('_', "-").to_lowercase();
    if raw.trim().is_empty() {
        return None;
    }
    let tokenized = raw.replace(['-', '.', '/'], " ").split_whitespace().collect::<Vec<_>>().join(" ");
    let contains_any = |values: &[&str]| values.iter().any(|value| tokenized.contains(value));

    if contains_any(&["portuguese", "portugues"]) {
        let brazil = contains_any(&["brazil", "brasil", "brazilian", "brasileiro", "pt br", "ptbr", "pob", "(br)"]);
        return Some(if brazil { "pt-br" } else { "pt" }.to_string());
    }
    if contains_any(&["spanish", "espanol", "castellano"]) {
        let latin = contains_any(&[
            "latin", "latino", "latinoamerica", "latinoamericano", "lat am", "latam", "es 419", "es419", "(419)",
        ]);
        return Some(if latin { "es-419" } else { "es" }.to_string());
    }

    let lowered = |value: &str| value.replace('_', "-").to_lowercase();
    if let Some(alias) = code_alias(&raw) {
        return Some(lowered(alias));
    }
    if let Some((_, value)) = NAME_ALIASES.iter().find(|(name, _)| *name == tokenized) {
        return Some(value.to_string());
    }
    if tokenized.contains(' ') {
        let found = names_longest_first().iter().find(|(name, _)| {
            tokenized.starts_with(&format!("{name} "))
                || tokenized.ends_with(&format!(" {name}"))
                || tokenized.contains(&format!(" {name} "))
        });
        if let Some((_, value)) = found {
            return Some(value.to_string());
        }
    }

    let primary = raw.split('-').next().unwrap_or(&raw);
    let primary_alias = code_alias(primary).map(lowered);
    let suffix = raw.split_once('-').map(|(_, s)| s).unwrap_or("");
    Some(if suffix.trim().is_empty() {
        primary_alias.unwrap_or_else(|| primary.to_string())
    } else {
        match primary_alias {
            Some(alias) if !alias.contains('-') => format!("{alias}-{suffix}"),
            Some(alias) => alias,
            None => format!("{primary}-{suffix}"),
        }
    })
}

pub fn language_matches_preference(track_language: Option<&str>, target_language: &str) -> bool {
    let Some(track) = normalize_language_code(track_language) else { return false };
    let Some(target) = normalize_language_code(Some(target_language)) else { return false };
    track == target || track.split('-').next() == target.split('-').next()
}

fn push_distinct(list: &mut Vec<String>, value: String) {
    if !list.contains(&value) {
        list.push(value);
    }
}

pub fn expand_audio_language_targets_for_mpv(targets: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for target in targets {
        let Some(normalized) = normalize_language_code(Some(target)) else { continue };
        push_distinct(&mut out, normalized.to_lowercase());
        for (alias, value) in CODE_ALIASES {
            if alias.chars().count() == 3
                && alias.chars().all(char::is_alphabetic)
                && normalize_language_code(Some(value)).as_deref() == Some(normalized.as_str())
            {
                push_distinct(&mut out, alias.to_lowercase());
            }
        }
        if normalized == "en" {
            push_distinct(&mut out, "gb".to_string());
            push_distinct(&mut out, "en-gb".to_string());
        }
    }
    out
}

/// English label of a normalized or region-qualified code (Kotlin `languageLabelResForCode`).
pub fn language_label_res_for_code(code: Option<&str>) -> Option<&'static str> {
    let normalized = normalize_language_code(code)?;
    let lookup = |wanted: &str| {
        AVAILABLE
            .iter()
            .find(|(option, _)| normalize_language_code(Some(option)).as_deref() == Some(wanted))
            .map(|(_, label)| *label)
    };
    lookup(&normalized).or_else(|| lookup(normalized.split('-').next().unwrap_or("")))
}

/// Kotlin `languageLabelForCode` / `getLanguageLabelForCode`.
pub fn language_label_for_code(code: Option<&str>) -> String {
    let label = match code {
        None => "None",
        Some(c) if c.trim().is_empty() || c.eq_ignore_ascii_case(SubtitleLanguageOption::NONE) => "None",
        Some(c) if c.eq_ignore_ascii_case(SubtitleLanguageOption::FORCED) => "Forced",
        Some(c) if c.eq_ignore_ascii_case(AudioLanguageOption::DEFAULT) => "Default (media file)",
        Some(c) if c.eq_ignore_ascii_case(AudioLanguageOption::DEVICE) => "Device language",
        Some(c) if c.eq_ignore_ascii_case(AudioLanguageOption::ORIGINAL) => "Original language",
        Some(c) => language_label_res_for_code(Some(c)).unwrap_or("Unknown"),
    };
    label.to_string()
}

fn lower_non_blank(value: Option<&str>) -> Option<String> {
    value.map(|v| v.trim().to_lowercase()).filter(|v| !v.is_empty())
}

pub fn resolve_preferred_audio_language_targets(
    preferred_audio_language: &str,
    secondary_preferred_audio_language: Option<&str>,
    device_languages: &[String],
    content_original_language: Option<&str>,
) -> Vec<String> {
    let normalize = |language: Option<&str>| -> Option<String> {
        let normalized = normalize_language_code(language)?;
        match normalized.as_str() {
            "default" | "device" | "none" | "forced" => None,
            "original" => lower_non_blank(content_original_language),
            _ => Some(normalized),
        }
    };
    let primary = normalize_language_code(Some(preferred_audio_language))
        .unwrap_or_else(|| AudioLanguageOption::DEVICE.to_string());
    let mut candidates: Vec<String> = Vec::new();
    match primary.as_str() {
        AudioLanguageOption::DEFAULT => {}
        AudioLanguageOption::DEVICE => {
            candidates.extend(device_languages.iter().filter_map(|l| normalize(Some(l))));
        }
        AudioLanguageOption::ORIGINAL => match lower_non_blank(content_original_language) {
            Some(original) => candidates.push(original),
            None => candidates.extend(device_languages.iter().filter_map(|l| normalize(Some(l)))),
        },
        _ => candidates.extend(normalize(Some(preferred_audio_language))),
    }
    candidates.extend(normalize(secondary_preferred_audio_language));
    let mut out = Vec::new();
    for c in candidates {
        push_distinct(&mut out, c);
    }
    out
}

pub fn resolve_preferred_subtitle_language_targets(
    preferred_subtitle_language: &str,
    secondary_preferred_subtitle_language: Option<&str>,
    device_languages: &[String],
) -> Vec<String> {
    let normalize = |language: Option<&str>| -> Option<String> {
        normalize_language_code(language).filter(|n| n != "none" && n != "default")
    };
    let primary = normalize_language_code(Some(preferred_subtitle_language))
        .unwrap_or_else(|| SubtitleLanguageOption::NONE.to_string());
    let mut candidates: Vec<String> = Vec::new();
    match primary.as_str() {
        SubtitleLanguageOption::NONE => {}
        SubtitleLanguageOption::DEVICE => {
            candidates.extend(device_languages.iter().filter_map(|l| normalize(Some(l))));
        }
        _ => candidates.extend(normalize(Some(preferred_subtitle_language))),
    }
    candidates.extend(normalize(secondary_preferred_subtitle_language));
    let mut out = Vec::new();
    for c in candidates {
        push_distinct(&mut out, c);
    }
    out
}

pub fn infer_forced_subtitle_track(
    label: Option<&str>,
    language: Option<&str>,
    track_id: Option<&str>,
    has_forced_selection_flag: bool,
) -> bool {
    if has_forced_selection_flag {
        return true;
    }
    if normalize_language_code(language).as_deref() == Some(SubtitleLanguageOption::FORCED) {
        return true;
    }
    let text = [label, language, track_id].into_iter().flatten().collect::<Vec<_>>().join(" ").to_lowercase();
    text.contains("forced") || (text.contains("songs") && text.contains("sign"))
}

const COUNTRY_LANGUAGES: &[(&str, &str)] = &[
    ("jp", "ja"), ("kr", "ko"), ("cn", "zh"), ("tw", "zh"), ("fr", "fr"), ("de", "de"), ("it", "it"),
    ("es", "es"), ("pt", "pt"), ("br", "pt"), ("ru", "ru"), ("in", "hi"), ("tr", "tr"), ("pl", "pl"),
    ("nl", "nl"), ("se", "sv"), ("no", "no"), ("dk", "da"), ("fi", "fi"), ("th", "th"), ("il", "he"),
    ("cz", "cs"), ("ro", "ro"), ("hu", "hu"), ("ua", "uk"), ("gr", "el"),
    ("jpn", "ja"), ("kor", "ko"), ("chn", "zh"), ("twn", "zh"), ("fra", "fr"), ("deu", "de"), ("ita", "it"),
    ("esp", "es"), ("prt", "pt"), ("bra", "pt"), ("rus", "ru"), ("ind", "hi"), ("tur", "tr"), ("pol", "pl"),
    ("nld", "nl"), ("swe", "sv"), ("nor", "no"), ("dnk", "da"), ("fin", "fi"), ("tha", "th"), ("isr", "he"),
    ("cze", "cs"), ("rou", "ro"), ("hun", "hu"), ("ukr", "uk"), ("grc", "el"),
    ("japan", "ja"), ("south korea", "ko"), ("korea", "ko"), ("china", "zh"), ("taiwan", "zh"),
    ("france", "fr"), ("germany", "de"), ("italy", "it"), ("spain", "es"), ("portugal", "pt"),
    ("brazil", "pt"), ("russia", "ru"), ("india", "hi"), ("turkey", "tr"), ("poland", "pl"),
    ("netherlands", "nl"), ("sweden", "sv"), ("norway", "no"), ("denmark", "da"), ("finland", "fi"),
    ("thailand", "th"), ("israel", "he"), ("romania", "ro"), ("hungary", "hu"), ("ukraine", "uk"),
    ("greece", "el"),
    ("us", "en"), ("usa", "en"), ("united states", "en"), ("united states of america", "en"), ("gb", "en"),
    ("gbr", "en"), ("uk", "en"), ("united kingdom", "en"), ("au", "en"), ("aus", "en"), ("australia", "en"),
    ("nz", "en"), ("nzl", "en"), ("new zealand", "en"), ("ie", "en"), ("irl", "en"), ("ireland", "en"),
];

pub fn country_to_language_code(country: Option<&str>) -> Option<String> {
    // Metadata may list several countries; the first one known decides.
    country?.split([',', '/']).find_map(|part| {
        let part = part.trim().to_lowercase();
        COUNTRY_LANGUAGES.iter().find(|(name, _)| *name == part).map(|(_, code)| code.to_string())
    })
}

pub fn resolve_content_language(language: Option<&str>, country: Option<&str>) -> Option<String> {
    normalize_language_code(language).or_else(|| country_to_language_code(country))
}

/// The user's display language as a tag such as "en-US" (Java `Locale.getDefault()`).
#[cfg(windows)]
fn device_language_tag() -> Option<String> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
        fn LCIDToLocaleName(locale: u32, name: *mut u16, len: i32, flags: u32) -> i32;
    }
    let mut buffer = [0u16; 85];
    // SAFETY: the buffer is LOCALE_NAME_MAX_LENGTH wide and its length is passed along.
    let length = unsafe {
        LCIDToLocaleName(u32::from(GetUserDefaultUILanguage()), buffer.as_mut_ptr(), buffer.len() as i32, 0)
    };
    (length > 1).then(|| String::from_utf16_lossy(&buffer[..length as usize - 1]))
}

#[cfg(not(windows))]
fn device_language_tag() -> Option<String> {
    let lang = std::env::var("LC_ALL").or_else(|_| std::env::var("LANG")).ok()?;
    let tag = lang.split(['.', '@']).next()?.replace('_', "-");
    (!tag.is_empty() && tag != "C" && tag != "POSIX").then_some(tag)
}

/// Kotlin `DeviceLanguagePreferences` (desktop actual).
pub struct DeviceLanguagePreferences;
impl DeviceLanguagePreferences {
    pub fn preferred_language_codes() -> Vec<String> {
        vec![device_language_tag().unwrap_or_else(|| "en-US".to_string())]
    }
}
