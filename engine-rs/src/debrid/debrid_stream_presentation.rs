//! Port of DebridStreamPresentation.kt, DebridStreamFormatter.kt, DebridStreamTemplateEngine.kt,
//! DebridStreamLanguageDetector.kt.
use crate::streams::{AddonStreamGroup, StreamItem};
use super::DebridSettings;

/// Kotlin `object DebridStreamPresentation`.
pub struct DebridStreamPresentation;
impl DebridStreamPresentation {
    pub fn apply(_groups: &[AddonStreamGroup], _settings: &DebridSettings, _content_title: Option<&str>) -> Vec<AddonStreamGroup> { todo!() }
    pub fn is_managed_debrid_stream(_stream: &StreamItem) -> bool { todo!() }
}
