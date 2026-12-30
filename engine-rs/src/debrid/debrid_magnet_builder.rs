//! Port of DebridMagnetBuilder.kt.
use crate::streams::StreamItem;

pub struct DebridMagnetBuilder;
impl DebridMagnetBuilder {
    pub fn from_stream(_stream: &StreamItem) -> Option<String> { todo!() }
    pub fn build(_hash: &str, _sources: &[String], _filename: Option<&str>) -> String { todo!() }
}
