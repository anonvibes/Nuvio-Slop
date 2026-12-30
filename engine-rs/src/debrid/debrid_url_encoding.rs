//! Port of DebridUrlEncoding.kt.
use crate::content::encode_addon_path_segment;

pub fn encode_path_segment(value: &str) -> String {
    encode_addon_path_segment(value)
}

pub fn encode_form_value(value: &str) -> String {
    encode_addon_path_segment(value).replace("%20", "+")
}

pub fn query_string(pairs: &[(&str, Option<&str>)]) -> String {
    pairs
        .iter()
        .filter_map(|(key, value)| value.map(|value| format!("{}={}", encode_path_segment(key), encode_path_segment(value))))
        .collect::<Vec<_>>()
        .join("&")
}
