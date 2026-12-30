//! Port of AsrTokens.kt.

pub fn merge(tokens: &[String], timestamps: &[f64]) -> Vec<(f64, String)> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut start = 0.0;
    for (i, token) in tokens.iter().enumerate() {
        let starts_word = token.starts_with('▁') || token.starts_with(' ') || current.is_empty();
        if starts_word {
            if !current.is_empty() {
                words.push((start, std::mem::take(&mut current)));
            }
            start = timestamps.get(i).copied().unwrap_or(0.0);
        }
        current.push_str(token.trim_start_matches(['▁', ' ']));
    }
    if !current.is_empty() {
        words.push((start, current));
    }
    words
}
