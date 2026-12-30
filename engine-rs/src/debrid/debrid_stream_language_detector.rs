//! Port of DebridStreamLanguageDetector.kt. Words that collide with titles or other tags only count
//! in uppercase, a language next to a subtitle marker is a subtitle language, and a bare "Dub" is
//! an English dub.
use super::debrid_stream_language_tables::{ALIASES, FLAGS};
use super::DebridStreamLanguage;

#[derive(Clone, Debug, PartialEq)]
pub struct DebridLanguageDetection {
    pub audio: Vec<DebridStreamLanguage>,
    pub untagged_is_foreign: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Language(DebridStreamLanguage),
    Subtitle,
    Dub,
    Multi,
    Unlisted,
    Word(String),
    Break,
}

const SUBTITLE_MARKERS: [&str; 10] = ["sub", "subs", "subbed", "subtitle", "subtitles", "subtitled", "hardsub", "hardsubs", "softsub", "softsubs"];
const DUB_MARKERS: [&str; 4] = ["dub", "dubs", "dubbed", "dubbing"];
const MULTI_MARKERS: [&str; 5] = ["multi", "dual", "multiaudio", "dualaudio", "multilang"];
const UNLISTED_MARKERS: [&str; 18] = [
    "bulgarian", "serbian", "croatian", "slovenian", "slovak", "estonian", "latvian", "lithuanian",
    "persian", "farsi", "urdu", "bengali", "punjabi", "marathi", "gujarati", "malay", "filipino", "tagalog",
];

fn marker(word: &str) -> Option<Token> {
    if SUBTITLE_MARKERS.contains(&word) {
        Some(Token::Subtitle)
    } else if DUB_MARKERS.contains(&word) {
        Some(Token::Dub)
    } else if MULTI_MARKERS.contains(&word) {
        Some(Token::Multi)
    } else if UNLISTED_MARKERS.contains(&word) {
        Some(Token::Unlisted)
    } else {
        None
    }
}

fn alias(word: &str) -> Option<(DebridStreamLanguage, bool)> {
    // Later entries win, as Kotlin's map does.
    ALIASES.iter().rev().find(|(_, _, words)| words.contains(&word)).map(|(l, upper, _)| (*l, *upper))
}

pub struct DebridStreamLanguageDetector;
impl DebridStreamLanguageDetector {
    pub fn detect(sources: &[String], parsed_languages: &[String]) -> DebridLanguageDetection {
        let mut audio: Vec<DebridStreamLanguage> = Vec::new();
        fn add(audio: &mut Vec<DebridStreamLanguage>, language: DebridStreamLanguage) {
            if !audio.contains(&language) {
                audio.push(language);
            }
        }
        for language in parsed_languages.iter().filter_map(|v| Self::language_for(v)) {
            add(&mut audio, language);
        }

        let tokens = tokenize(sources);
        let mut bare_subtitles = false;
        let mut unlisted = false;
        for (index, token) in tokens.iter().enumerate() {
            let previous = index.checked_sub(1).and_then(|i| tokens.get(i));
            let next = tokens.get(index + 1);
            let beside_subtitle = previous == Some(&Token::Subtitle) || next == Some(&Token::Subtitle);
            let previous_language = matches!(previous, Some(Token::Language(_)));
            let next_language = matches!(next, Some(Token::Language(_)));
            match token {
                Token::Language(language) if !beside_subtitle => add(&mut audio, *language),
                Token::Multi if next != Some(&Token::Subtitle) => add(&mut audio, DebridStreamLanguage::MULTI),
                Token::Dub if !previous_language && !next_language => add(&mut audio, DebridStreamLanguage::EN),
                Token::Subtitle if !previous_language && previous != Some(&Token::Multi) && !next_language => bare_subtitles = true,
                Token::Unlisted if !beside_subtitle => unlisted = true,
                _ => {}
            }
        }
        audio.retain(|l| *l != DebridStreamLanguage::UNKNOWN);
        DebridLanguageDetection { audio, untagged_is_foreign: bare_subtitles || unlisted }
    }

    /// Maps a parser-supplied value ("en", "Hungarian", "dual audio") to a language.
    pub fn language_for(value: &str) -> Option<DebridStreamLanguage> {
        let normalized = value.trim().to_lowercase();
        if ["multi", "multi audio", "dual audio"].contains(&normalized.as_str()) {
            return Some(DebridStreamLanguage::MULTI);
        }
        DebridStreamLanguage::ENTRIES
            .into_iter()
            .find(|l| normalized == l.code() || normalized == l.label().to_lowercase())
            .or_else(|| alias(&normalized).filter(|(_, upper)| !upper).map(|(l, _)| l))
    }
}

fn tokenize(sources: &[String]) -> Vec<Token> {
    fn flush(word: &mut String, tokens: &mut Vec<Token>) {
        if word.is_empty() {
            return;
        }
        let new = word_tokens(word, tokens.last());
        tokens.extend(new);
        word.clear();
    }
    let mut tokens = Vec::new();
    let mut word = String::new();
    for text in sources {
        tokens.push(Token::Break);
        let chars: Vec<char> = text.chars().collect();
        let mut index = 0;
        while index < chars.len() {
            let c = chars[index];
            if c.is_alphabetic() || c.is_numeric() {
                word.push(c);
                index += 1;
                continue;
            }
            flush(&mut word, &mut tokens);
            if let Some((token, length)) = emoji_at(&chars, index) {
                tokens.push(token);
                index += length;
            } else {
                index += 1;
            }
        }
        flush(&mut word, &mut tokens);
    }
    tokens
}

fn word_tokens(word: &str, previous: Option<&Token>) -> Vec<Token> {
    if let Some(token) = classify(word, previous, true) {
        return vec![token];
    }
    if let Some(tokens) = compound(word) {
        return tokens;
    }
    // "SubsPlease", "ITAEng": only trust the longer pieces of a camel-cased word.
    let parts = camel_parts(word);
    if parts.len() > 1 {
        let classified: Vec<Option<Token>> = parts.iter().map(|p| classify(p, None, false)).collect();
        if classified.iter().any(Option::is_some) {
            return classified
                .into_iter()
                .zip(parts)
                .map(|(token, part)| token.unwrap_or(Token::Word(part)))
                .collect();
        }
    }
    vec![Token::Word(word.to_string())]
}

fn classify(word: &str, previous: Option<&Token>, allow_short_codes: bool) -> Option<Token> {
    let lower = word.to_lowercase();
    if let Some(token) = marker(&lower) {
        return Some(token);
    }
    let (language, uppercase_only) = alias(&lower)?;
    if uppercase_only && word != word.to_uppercase() {
        return None;
    }
    if lower.chars().count() <= 2 && !allow_short_codes {
        return None;
    }
    let previous_word = match previous {
        Some(Token::Word(text)) => Some(text.as_str()),
        _ => None,
    };
    // "14.4 GB" is a size, "DTS-ES" an audio format.
    if lower == "gb" && previous_word.is_some_and(|w| w.chars().all(char::is_numeric)) {
        return None;
    }
    if lower == "es" && previous_word.is_some_and(|w| w.eq_ignore_ascii_case("dts")) {
        return None;
    }
    Some(Token::Language(language))
}

/// "HebDub", "ESub", "PLDUB", "MultiSubs": a language glued to a dub/sub marker.
fn compound(word: &str) -> Option<Vec<Token>> {
    let lower = word.to_lowercase();
    // Longest first, so "subbed" wins over "sub".
    let suffix = ["subbed", "dubbed", "subs", "sub", "dub"]
        .into_iter()
        .find(|s| lower.len() > s.len() && lower.ends_with(s))?;
    let prefix = &lower[..lower.len() - suffix.len()];
    let head = if prefix == "e" {
        Token::Language(DebridStreamLanguage::EN)
    } else {
        match marker(prefix).filter(|t| *t == Token::Multi) {
            Some(token) => token,
            None => Token::Language(alias(prefix)?.0),
        }
    };
    Some(vec![head, marker(suffix)?])
}

fn camel_parts(word: &str) -> Vec<String> {
    let chars: Vec<char> = word.chars().collect();
    let mut parts = Vec::new();
    let mut start = 0;
    for index in 1..chars.len() {
        let previous = chars[index - 1];
        let current = chars[index];
        let next = chars.get(index + 1);
        let boundary = (previous.is_lowercase() && current.is_uppercase())
            || (previous.is_uppercase() && current.is_uppercase() && next.is_some_and(|c| c.is_lowercase()))
            || previous.is_numeric() != current.is_numeric();
        if boundary {
            parts.push(chars[start..index].iter().collect());
            start = index;
        }
    }
    parts.push(chars[start..].iter().collect());
    parts
}

fn regional_letter(c: char) -> Option<char> {
    let code = c as u32;
    (0x1F1E6..=0x1F1FF).contains(&code).then(|| (b'A' + (code - 0x1F1E6) as u8) as char)
}

/// Flag emoji are two regional indicators; globes mark multi-audio.
fn emoji_at(chars: &[char], index: usize) -> Option<(Token, usize)> {
    let c = chars[index];
    if ('\u{1F30D}'..='\u{1F310}').contains(&c) {
        return Some((Token::Multi, 1));
    }
    let first = regional_letter(c)?;
    let second = regional_letter(*chars.get(index + 1)?)?;
    let country: String = [first, second].iter().collect();
    let token = FLAGS
        .iter()
        .find(|(_, countries)| countries.contains(&country.as_str()))
        .map(|(l, _)| Token::Language(*l))
        .unwrap_or(Token::Unlisted);
    Some((token, 2))
}
