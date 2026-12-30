//! Mp4SubtitleSampleTables.kt: subtitle sample tables from an MP4 `moov` box.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mp4SubtitleCodec {
    Tx3g,
    Wvtt,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mp4SubtitleSampleTable {
    pub track_id: i32,
    pub codec: Mp4SubtitleCodec,
    /// ISO 639-2/T code from `mdhd`, as stored, or None.
    pub language: Option<String>,
    pub timestamps_us: Vec<i64>,
    pub sizes: Vec<i32>,
    pub duration_us: i64,
}

impl Mp4SubtitleSampleTable {
    pub fn sample_count(&self) -> usize {
        self.timestamps_us.len()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mp4SubtitleIndex {
    pub has_text_tracks: bool,
    pub tables: Vec<Mp4SubtitleSampleTable>,
}

pub struct Mp4SubtitleSampleTables;

impl Mp4SubtitleSampleTables {
    pub fn parse(_moov: &[u8]) -> Option<Mp4SubtitleIndex> {
        todo!()
    }
    pub fn read_u_int32(_bytes: &[u8], _offset: usize) -> i64 {
        todo!()
    }
    pub fn scale_large_timestamp(_value: i64, _multiplier: i64, _divisor: i64) -> i64 {
        todo!()
    }
}
