//! Mp4SubtitleSampleTables.kt: subtitle sample tables from an MP4 `moov` box. It follows Media3's
//! BoxParser (1.8.0) for text tracks: sample timing, ctts offsets, sync samples, truncated chunk
//! data, edit lists and rounding. Arithmetic wraps like Java's.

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

const fn fourcc(name: &[u8; 4]) -> i32 {
    i32::from_be_bytes(*name)
}

const HEADER_SIZE: usize = 8;
const FULL_HEADER_SIZE: usize = 12;
const INDEX_UNSET: i32 = -1;
const MICROS_PER_SECOND: i64 = 1_000_000;
/// Kotlin would fail with OutOfMemoryError on absurd counts; Rust would abort the process.
const MAX_SAMPLES: usize = 4_000_000;

const TYPE_MOOV: i32 = fourcc(b"moov");
const TYPE_MVHD: i32 = fourcc(b"mvhd");
const TYPE_MVEX: i32 = fourcc(b"mvex");
const TYPE_TRAK: i32 = fourcc(b"trak");
const TYPE_TKHD: i32 = fourcc(b"tkhd");
const TYPE_EDTS: i32 = fourcc(b"edts");
const TYPE_ELST: i32 = fourcc(b"elst");
const TYPE_MDIA: i32 = fourcc(b"mdia");
const TYPE_MDHD: i32 = fourcc(b"mdhd");
const TYPE_HDLR: i32 = fourcc(b"hdlr");
const TYPE_MINF: i32 = fourcc(b"minf");
const TYPE_STBL: i32 = fourcc(b"stbl");
const TYPE_STSD: i32 = fourcc(b"stsd");
const TYPE_STTS: i32 = fourcc(b"stts");
const TYPE_CTTS: i32 = fourcc(b"ctts");
const TYPE_STSS: i32 = fourcc(b"stss");
const TYPE_STSC: i32 = fourcc(b"stsc");
const TYPE_STSZ: i32 = fourcc(b"stsz");
const TYPE_STZ2: i32 = fourcc(b"stz2");
const TYPE_STCO: i32 = fourcc(b"stco");
const TYPE_CO64: i32 = fourcc(b"co64");

// Text sample entries Media3 recognises; only tx3g and wvtt can be indexed.
const TYPE_TTML: i32 = fourcc(b"TTML");
const TYPE_TX3G: i32 = fourcc(b"tx3g");
const TYPE_WVTT: i32 = fourcc(b"wvtt");
const TYPE_STPP: i32 = fourcc(b"stpp");
const TYPE_C608: i32 = fourcc(b"c608");
const TYPE_MP4S: i32 = fourcc(b"mp4s");

// Handler types of text tracks.
const TEXT_HANDLERS: [i32; 5] = [fourcc(b"text"), fourcc(b"sbtl"), fourcc(b"subt"), fourcc(b"clcp"), fourcc(b"subp")];

/// The box or one of its text tracks is malformed.
struct Malformed;
type Parsed<T> = Result<T, Malformed>;

#[derive(Clone, Copy)]
struct BoxAt {
    kind: i32,
    start: usize,
    end: usize,
    header_size: usize,
}

/// Big-endian reader over one box; `position` is relative to the box start.
struct Reader<'a> {
    bytes: &'a [u8],
    start: usize,
    end: usize,
    position: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8], at: BoxAt) -> Self {
        Reader { bytes, start: at.start, end: at.end, position: 0 }
    }

    fn take(&mut self, count: usize) -> Parsed<usize> {
        let at = self.start.checked_add(self.position).ok_or(Malformed)?;
        if at.checked_add(count).ok_or(Malformed)? > self.end {
            return Err(Malformed);
        }
        self.position += count;
        Ok(at)
    }

    fn skip(&mut self, count: usize) -> Parsed<()> {
        self.take(count).map(|_| ())
    }

    fn array<const N: usize>(&mut self) -> Parsed<[u8; N]> {
        let at = self.take(N)?;
        self.bytes[at..at + N].try_into().map_err(|_| Malformed)
    }

    fn unsigned_byte(&mut self) -> Parsed<i32> {
        Ok(i32::from(self.array::<1>()?[0]))
    }

    fn unsigned_short(&mut self) -> Parsed<i32> {
        Ok(i32::from(u16::from_be_bytes(self.array()?)))
    }

    fn int(&mut self) -> Parsed<i32> {
        Ok(i32::from_be_bytes(self.array()?))
    }

    fn unsigned_int(&mut self) -> Parsed<i64> {
        Ok(i64::from(u32::from_be_bytes(self.array()?)))
    }

    fn unsigned_int_to_int(&mut self) -> Parsed<i32> {
        let value = self.int()?;
        if value >= 0 {
            Ok(value)
        } else {
            Err(Malformed)
        }
    }

    fn long(&mut self) -> Parsed<i64> {
        Ok(i64::from_be_bytes(self.array()?))
    }

    fn unsigned_long_to_long(&mut self) -> Parsed<i64> {
        let value = self.long()?;
        if value >= 0 {
            Ok(value)
        } else {
            Err(Malformed)
        }
    }
}

fn full_box_version(full_box_int: i32) -> u32 {
    (full_box_int as u32) >> 24
}

/// Reads the box header at `offset`, or None when it does not fit before `limit`.
fn read_box_at(bytes: &[u8], offset: usize, limit: usize) -> Option<BoxAt> {
    if offset + HEADER_SIZE > limit {
        return None;
    }
    let size32 = Mp4SubtitleSampleTables::read_u_int32(bytes, offset);
    let kind = Mp4SubtitleSampleTables::read_u_int32(bytes, offset + 4) as i32;
    let (size, header_size) = match size32 {
        0 => ((limit - offset) as i64, HEADER_SIZE),
        1 => {
            if offset + 16 > limit {
                return None;
            }
            let high = Mp4SubtitleSampleTables::read_u_int32(bytes, offset + 8);
            let low = Mp4SubtitleSampleTables::read_u_int32(bytes, offset + 12);
            ((high << 32) | low, 16)
        }
        _ => (size32, HEADER_SIZE),
    };
    if size < header_size as i64 || size > (limit - offset) as i64 {
        return None;
    }
    Some(BoxAt { kind, start: offset, end: offset + size as usize, header_size })
}

fn children(bytes: &[u8], parent: BoxAt) -> Parsed<Vec<BoxAt>> {
    let mut result = Vec::new();
    let mut position = parent.start + parent.header_size;
    while position < parent.end {
        let found = read_box_at(bytes, position, parent.end).ok_or(Malformed)?;
        result.push(found);
        position = found.end;
    }
    Ok(result)
}

fn child(bytes: &[u8], parent: BoxAt, kind: i32) -> Parsed<Option<BoxAt>> {
    Ok(children(bytes, parent)?.into_iter().find(|b| b.kind == kind))
}

fn required(bytes: &[u8], parent: BoxAt, kind: i32) -> Parsed<BoxAt> {
    child(bytes, parent, kind)?.ok_or(Malformed)
}

struct Mdhd {
    timescale: i64,
    language: Option<String>,
}

struct EditList {
    durations: Vec<i64>,
    media_times: Vec<i64>,
}

pub struct Mp4SubtitleSampleTables;

impl Mp4SubtitleSampleTables {
    /// Parses the text tracks of `moov`, a complete `moov` box. None when the box or one of its
    /// text tracks is malformed, or when the file is fragmented (`mvex`).
    pub fn parse(moov: &[u8]) -> Option<Mp4SubtitleIndex> {
        parse_or_fail(moov).ok()
    }

    pub fn read_u_int32(bytes: &[u8], offset: usize) -> i64 {
        bytes
            .get(offset..offset + 4)
            .and_then(|s| <[u8; 4]>::try_from(s).ok())
            .map_or(0, |s| i64::from(u32::from_be_bytes(s)))
    }

    /// Media3 `Util.scaleLargeTimestamp`, truncating toward zero. 0 for a zero divisor.
    pub fn scale_large_timestamp(value: i64, multiplier: i64, divisor: i64) -> i64 {
        if value == 0 || multiplier == 0 || divisor == 0 {
            return 0;
        }
        if divisor >= multiplier && divisor.wrapping_rem(multiplier) == 0 {
            value.wrapping_div(divisor.wrapping_div(multiplier))
        } else if divisor < multiplier && multiplier.wrapping_rem(divisor) == 0 {
            value.saturating_mul(multiplier.wrapping_div(divisor))
        } else if divisor >= value && divisor.wrapping_rem(value) == 0 {
            multiplier.wrapping_div(divisor.wrapping_div(value))
        } else if divisor < value && value.wrapping_rem(divisor) == 0 {
            multiplier.saturating_mul(value.wrapping_div(divisor))
        } else {
            scale_fallback(value, multiplier, divisor)
        }
    }
}

fn scale_fallback(value: i64, multiplier: i64, divisor: i64) -> i64 {
    let numerator = value.saturating_mul(multiplier);
    if numerator != i64::MAX && numerator != i64::MIN {
        return numerator.wrapping_div(divisor);
    }
    let gcd_md = gcd(multiplier.wrapping_abs(), divisor.wrapping_abs());
    let multiplier = multiplier / gcd_md;
    let mut divisor = divisor / gcd_md;
    let gcd_vd = gcd(value.wrapping_abs(), divisor.wrapping_abs());
    let value = value / gcd_vd;
    divisor /= gcd_vd;
    let numerator = value.saturating_mul(multiplier);
    if numerator != i64::MAX && numerator != i64::MIN {
        return numerator.wrapping_div(divisor);
    }
    let factor = multiplier as f64 / divisor as f64;
    (value as f64 * factor) as i64
}

fn gcd(a: i64, b: i64) -> i64 {
    let (mut x, mut y) = (a, b);
    while y != 0 {
        let t = x.wrapping_rem(y);
        x = y;
        y = t;
    }
    if x == 0 {
        1
    } else {
        x
    }
}

/// Kotlin would throw ArithmeticException for a zero timescale.
fn scale(value: i64, multiplier: i64, divisor: i64) -> Parsed<i64> {
    if divisor == 0 && value != 0 && multiplier != 0 {
        return Err(Malformed);
    }
    Ok(Mp4SubtitleSampleTables::scale_large_timestamp(value, multiplier, divisor))
}

fn parse_or_fail(bytes: &[u8]) -> Parsed<Mp4SubtitleIndex> {
    let root = read_box_at(bytes, 0, bytes.len()).ok_or(Malformed)?;
    if root.kind != TYPE_MOOV || root.end != bytes.len() {
        return Err(Malformed);
    }
    let top = children(bytes, root)?;
    if top.iter().any(|b| b.kind == TYPE_MVEX) {
        return Err(Malformed);
    }
    let mvhd = top.iter().copied().find(|b| b.kind == TYPE_MVHD);

    let mut tables = Vec::new();
    let mut has_text_tracks = false;
    let mut total_samples = 0usize;
    for trak in top.iter().copied().filter(|b| b.kind == TYPE_TRAK) {
        // Tracks whose handler cannot be read are not text tracks; skip them like other media.
        let Some(mdia) = text_track_mdia(bytes, trak) else { continue };
        has_text_tracks = true;
        let mvhd = mvhd.ok_or(Malformed)?;
        if let Some(table) = parse_text_track(bytes, trak, mdia, mvhd)? {
            total_samples = total_samples.saturating_add(table.sample_count());
            if total_samples > MAX_SAMPLES {
                return Err(Malformed);
            }
            tables.push(table);
        }
    }
    Ok(Mp4SubtitleIndex { has_text_tracks, tables })
}

/// The `mdia` of `trak` when its handler is a text handler, otherwise None.
fn text_track_mdia(bytes: &[u8], trak: BoxAt) -> Option<BoxAt> {
    let mdia = child(bytes, trak, TYPE_MDIA).ok().flatten()?;
    let hdlr = child(bytes, mdia, TYPE_HDLR).ok().flatten()?;
    let mut reader = Reader::new(bytes, hdlr);
    reader.position = FULL_HEADER_SIZE + 4;
    let handler = reader.int().ok()?;
    TEXT_HANDLERS.contains(&handler).then_some(mdia)
}

fn parse_text_track(bytes: &[u8], trak: BoxAt, mdia: BoxAt, mvhd: BoxAt) -> Parsed<Option<Mp4SubtitleSampleTable>> {
    let track_id = parse_tkhd_track_id(Reader::new(bytes, required(bytes, trak, TYPE_TKHD)?))?;
    let movie_timescale = parse_mvhd_timescale(Reader::new(bytes, mvhd))?;
    let minf = required(bytes, mdia, TYPE_MINF)?;
    let stbl = required(bytes, minf, TYPE_STBL)?;
    let mdhd = parse_mdhd(Reader::new(bytes, required(bytes, mdia, TYPE_MDHD)?))?;
    let stsd = required(bytes, stbl, TYPE_STSD)?;
    let codec = parse_stsd_codec(Reader::new(bytes, stsd))?;
    let mut edits = None;
    if let Some(edts) = child(bytes, trak, TYPE_EDTS)? {
        if let Some(elst) = child(bytes, edts, TYPE_ELST)? {
            edits = Some(parse_elst(Reader::new(bytes, elst))?);
        }
    }
    // Media3 keeps the last recognised text entry; only tx3g and wvtt are indexed.
    let Some(codec) = codec else { return Ok(None) };
    parse_stbl(bytes, stbl, track_id, codec, mdhd, movie_timescale, edits).map(Some)
}

fn parse_tkhd_track_id(mut tkhd: Reader<'_>) -> Parsed<i32> {
    tkhd.position = HEADER_SIZE;
    let version = full_box_version(tkhd.int()?);
    tkhd.skip(if version == 0 { 8 } else { 16 })?;
    tkhd.int()
}

fn parse_mvhd_timescale(mut mvhd: Reader<'_>) -> Parsed<i64> {
    mvhd.position = HEADER_SIZE;
    let version = full_box_version(mvhd.int()?);
    mvhd.skip(if version == 0 { 8 } else { 16 })?;
    mvhd.unsigned_int()
}

fn parse_mdhd(mut mdhd: Reader<'_>) -> Parsed<Mdhd> {
    mdhd.position = HEADER_SIZE;
    let version = full_box_version(mdhd.int()?);
    mdhd.skip(if version == 0 { 8 } else { 16 })?;
    let timescale = mdhd.unsigned_int()?;
    mdhd.skip(if version == 0 { 4 } else { 8 })?;
    let code = mdhd.unsigned_short()?;
    let chars: Vec<char> = [10, 5, 0]
        .iter()
        .map(|shift| char::from((((code >> shift) & 0x1F) + 0x60) as u8))
        .collect();
    let language = chars.iter().all(char::is_ascii_lowercase).then(|| chars.iter().collect());
    Ok(Mdhd { timescale, language })
}

/// The codec of the last text sample entry, or None when it cannot be indexed.
fn parse_stsd_codec(mut stsd: Reader<'_>) -> Parsed<Option<Mp4SubtitleCodec>> {
    stsd.position = FULL_HEADER_SIZE;
    let entry_count = stsd.int()?;
    let mut last_text_type = 0;
    for _ in 0..entry_count.max(0) {
        let entry_start = stsd.position;
        let entry_size = stsd.int()?;
        if entry_size <= 0 {
            return Err(Malformed);
        }
        let entry_type = stsd.int()?;
        if [TYPE_TTML, TYPE_TX3G, TYPE_WVTT, TYPE_STPP, TYPE_C608, TYPE_MP4S].contains(&entry_type) {
            last_text_type = entry_type;
        }
        stsd.position = entry_start.saturating_add(entry_size as usize);
    }
    Ok(match last_text_type {
        TYPE_TX3G => Some(Mp4SubtitleCodec::Tx3g),
        TYPE_WVTT => Some(Mp4SubtitleCodec::Wvtt),
        _ => None,
    })
}

fn parse_elst(mut elst: Reader<'_>) -> Parsed<EditList> {
    elst.position = HEADER_SIZE;
    let version = full_box_version(elst.int()?);
    let entry_count = elst.unsigned_int_to_int()? as usize;
    // Each entry takes at least 12 bytes.
    if entry_count > elst.end.saturating_sub(elst.start) / 12 {
        return Err(Malformed);
    }
    let mut durations = Vec::with_capacity(entry_count);
    let mut media_times = Vec::with_capacity(entry_count);
    for _ in 0..entry_count {
        durations.push(if version == 1 { elst.unsigned_long_to_long()? } else { elst.unsigned_int()? });
        media_times.push(if version == 1 { elst.long()? } else { i64::from(elst.int()?) });
        let media_rate_integer = elst.unsigned_short()? as i16;
        // Media3 does not handle dwell edits and rejects the whole file.
        if media_rate_integer != 1 {
            return Err(Malformed);
        }
        elst.skip(2)?;
    }
    Ok(EditList { durations, media_times })
}

enum SampleSizes<'a> {
    Stsz { data: Reader<'a>, fixed: i32 },
    Stz2 { data: Reader<'a>, field_size: i32, index: usize, current: i32 },
}

impl SampleSizes<'_> {
    fn next(&mut self) -> Parsed<i32> {
        match self {
            SampleSizes::Stsz { data, fixed } => {
                if *fixed == 0 {
                    data.unsigned_int_to_int()
                } else {
                    Ok(*fixed)
                }
            }
            SampleSizes::Stz2 { data, field_size, index, current } => match *field_size {
                8 => data.unsigned_byte(),
                16 => data.unsigned_short(),
                _ => {
                    let first_half = *index % 2 == 0;
                    *index += 1;
                    if first_half {
                        *current = data.unsigned_byte()?;
                        Ok((*current & 0xF0) >> 4)
                    } else {
                        Ok(*current & 0x0F)
                    }
                }
            },
        }
    }
}

struct ChunkIterator<'a> {
    stsc: Reader<'a>,
    chunk_offsets: Reader<'a>,
    offsets_are_longs: bool,
    length: i64,
    index: i64,
    num_samples: i32,
    next_change_index: i32,
    remaining_changes: i32,
}

impl<'a> ChunkIterator<'a> {
    fn new(mut stsc: Reader<'a>, mut chunk_offsets: Reader<'a>, offsets_are_longs: bool) -> Parsed<Self> {
        chunk_offsets.position = FULL_HEADER_SIZE;
        let length = i64::from(chunk_offsets.unsigned_int_to_int()?);
        stsc.position = FULL_HEADER_SIZE;
        let remaining_changes = stsc.unsigned_int_to_int()?;
        if stsc.int()? != 1 {
            return Err(Malformed);
        }
        Ok(ChunkIterator {
            stsc,
            chunk_offsets,
            offsets_are_longs,
            length,
            index: -1,
            num_samples: 0,
            next_change_index: 0,
            remaining_changes,
        })
    }

    fn move_next(&mut self) -> Parsed<bool> {
        self.index += 1;
        if self.index == self.length {
            return Ok(false);
        }
        if self.offsets_are_longs {
            self.chunk_offsets.unsigned_long_to_long()?;
        } else {
            self.chunk_offsets.unsigned_int()?;
        }
        if self.index == i64::from(self.next_change_index) {
            self.num_samples = self.stsc.unsigned_int_to_int()?;
            self.stsc.skip(4)?; // sample_description_index
            self.remaining_changes = self.remaining_changes.wrapping_sub(1);
            self.next_change_index = if self.remaining_changes > 0 {
                self.stsc.unsigned_int_to_int()?.wrapping_sub(1)
            } else {
                INDEX_UNSET
            };
        }
        Ok(true)
    }
}

fn parse_stbl(
    bytes: &[u8],
    stbl: BoxAt,
    track_id: i32,
    codec: Mp4SubtitleCodec,
    mdhd: Mdhd,
    movie_timescale: i64,
    edits: Option<EditList>,
) -> Parsed<Mp4SubtitleSampleTable> {
    let (mut sample_sizes, sample_count) = if let Some(stsz) = child(bytes, stbl, TYPE_STSZ)? {
        let mut data = Reader::new(bytes, stsz);
        data.position = FULL_HEADER_SIZE;
        let fixed = data.unsigned_int_to_int()?;
        let count = data.unsigned_int_to_int()?;
        (SampleSizes::Stsz { data, fixed }, count)
    } else if let Some(stz2) = child(bytes, stbl, TYPE_STZ2)? {
        let mut data = Reader::new(bytes, stz2);
        data.position = FULL_HEADER_SIZE;
        let field_size = data.unsigned_int_to_int()? & 0xFF;
        let count = data.unsigned_int_to_int()?;
        (SampleSizes::Stz2 { data, field_size, index: 0, current: 0 }, count)
    } else {
        return Err(Malformed);
    };
    let table = |timestamps_us, sizes, duration_us| Mp4SubtitleSampleTable {
        track_id,
        codec,
        language: mdhd.language.clone(),
        timestamps_us,
        sizes,
        duration_us,
    };
    let sample_count = sample_count as usize;
    if sample_count == 0 {
        return Ok(table(Vec::new(), Vec::new(), 0));
    }
    if sample_count > MAX_SAMPLES {
        return Err(Malformed);
    }

    let stco = child(bytes, stbl, TYPE_STCO)?;
    let offsets_are_longs = stco.is_none();
    let chunk_offsets = match stco {
        Some(found) => found,
        None => required(bytes, stbl, TYPE_CO64)?,
    };
    let stsc = Reader::new(bytes, required(bytes, stbl, TYPE_STSC)?);
    let mut stts = Reader::new(bytes, required(bytes, stbl, TYPE_STTS)?);
    let mut stss = child(bytes, stbl, TYPE_STSS)?.map(|b| Reader::new(bytes, b));
    let mut ctts = child(bytes, stbl, TYPE_CTTS)?.map(|b| Reader::new(bytes, b));

    let mut chunks = ChunkIterator::new(stsc, Reader::new(bytes, chunk_offsets), offsets_are_longs)?;

    stts.position = FULL_HEADER_SIZE;
    let mut remaining_delta_changes = stts.unsigned_int_to_int()?.wrapping_sub(1);
    let mut remaining_samples_at_delta = stts.unsigned_int_to_int()?;
    let mut timestamp_delta = stts.unsigned_int_to_int()?;

    let mut remaining_samples_at_offset = 0i32;
    let mut remaining_offset_changes = 0i32;
    let mut timestamp_offset = 0i32;
    if let Some(ctts) = ctts.as_mut() {
        ctts.position = FULL_HEADER_SIZE;
        remaining_offset_changes = ctts.unsigned_int_to_int()?;
    }

    let mut next_sync_index = INDEX_UNSET;
    let mut remaining_sync_samples = 0i32;
    if let Some(reader) = stss.as_mut() {
        reader.position = FULL_HEADER_SIZE;
        remaining_sync_samples = reader.unsigned_int_to_int()?;
        if remaining_sync_samples > 0 {
            next_sync_index = reader.unsigned_int_to_int()?.wrapping_sub(1);
        } else {
            // An empty stss makes every sample a sync sample.
            stss = None;
        }
    }

    let mut sizes: Vec<i32> = Vec::new();
    let mut timestamps: Vec<i64> = Vec::new();
    let mut key_frames: Vec<bool> = Vec::new();
    let mut time_units = 0i64;
    let mut remaining_in_chunk = 0i32;

    for i in 0..sample_count {
        let mut chunk_data_complete = true;
        while remaining_in_chunk == 0 {
            chunk_data_complete = chunks.move_next()?;
            if !chunk_data_complete {
                break;
            }
            remaining_in_chunk = chunks.num_samples;
        }
        if !chunk_data_complete {
            // Unexpected end of chunk data: keep the samples read so far.
            break;
        }

        if let Some(ctts) = ctts.as_mut() {
            while remaining_samples_at_offset == 0 && remaining_offset_changes > 0 {
                remaining_samples_at_offset = ctts.unsigned_int_to_int()?;
                // Read as signed, like Media3: some streams store negative offsets in version 0.
                timestamp_offset = ctts.int()?;
                remaining_offset_changes -= 1;
            }
            remaining_samples_at_offset = remaining_samples_at_offset.wrapping_sub(1);
        }

        sizes.push(sample_sizes.next()?);
        timestamps.push(time_units.wrapping_add(i64::from(timestamp_offset)));

        let mut key_frame = stss.is_none();
        if i as i64 == i64::from(next_sync_index) {
            key_frame = true;
            remaining_sync_samples -= 1;
            if remaining_sync_samples > 0 {
                let reader = stss.as_mut().ok_or(Malformed)?;
                next_sync_index = reader.unsigned_int_to_int()?.wrapping_sub(1);
            }
        }
        key_frames.push(key_frame);

        time_units = time_units.wrapping_add(i64::from(timestamp_delta));
        remaining_samples_at_delta = remaining_samples_at_delta.wrapping_sub(1);
        if remaining_samples_at_delta == 0 && remaining_delta_changes > 0 {
            remaining_samples_at_delta = stts.unsigned_int_to_int()?;
            // Read as signed, like Media3: some streams store negative deltas.
            timestamp_delta = stts.int()?;
            remaining_delta_changes -= 1;
        }
        remaining_in_chunk = remaining_in_chunk.wrapping_sub(1);
    }
    let duration = time_units.wrapping_add(i64::from(timestamp_offset));
    let timescale = mdhd.timescale;
    let mut duration_us = scale(duration, MICROS_PER_SECOND, timescale)?;

    let Some(edits) = edits else {
        for value in timestamps.iter_mut() {
            *value = scale(*value, MICROS_PER_SECOND, timescale)?;
        }
        return Ok(table(timestamps, sizes, duration_us));
    };

    if edits.durations.len() == 1 && edits.durations[0] == 0 {
        // An edit with zero duration includes every sample, shifted by its media time.
        let edit_start = edits.media_times[0];
        for value in timestamps.iter_mut() {
            *value = scale(value.wrapping_sub(edit_start), MICROS_PER_SECOND, timescale)?;
        }
        duration_us = scale(duration.wrapping_sub(edit_start), MICROS_PER_SECOND, timescale)?;
        return Ok(table(timestamps, sizes, duration_us));
    }

    let mut ranges = Vec::with_capacity(edits.durations.len());
    let mut edited_count = 0usize;
    for (&edit_duration, &media_time) in edits.durations.iter().zip(&edits.media_times) {
        if media_time == -1 {
            ranges.push((0usize, 0usize));
            continue;
        }
        let edit_duration = scale(edit_duration, timescale, movie_timescale)?;
        let mut start = binary_search_floor(&timestamps, media_time) as i64;
        // Text keeps a sample that starts exactly at the end of an edit.
        let end = binary_search_ceil(&timestamps, media_time.wrapping_add(edit_duration)) as i64;

        let initial_start = start;
        while start >= 0 && !*key_frames.get(start as usize).ok_or(Malformed)? {
            start -= 1;
        }
        if start < 0 {
            start = initial_start;
            while start < end && !*key_frames.get(start as usize).ok_or(Malformed)? {
                start += 1;
            }
        }
        if end < start {
            return Err(Malformed);
        }
        edited_count = edited_count.saturating_add((end - start) as usize);
        if edited_count > MAX_SAMPLES {
            return Err(Malformed);
        }
        ranges.push((start as usize, end as usize));
    }

    let mut edited_sizes = Vec::with_capacity(edited_count);
    let mut edited_timestamps = Vec::with_capacity(edited_count);
    let mut pts = 0i64;
    for (i, &(start, end)) in ranges.iter().enumerate() {
        let media_time = edits.media_times[i];
        // An empty edit (media time -1) keeps start = end = 0, so it only advances pts.
        for j in start..end {
            let pts_us = scale(pts, MICROS_PER_SECOND, movie_timescale)?;
            let timestamp = *timestamps.get(j).ok_or(Malformed)?;
            let in_segment_us = scale(timestamp.wrapping_sub(media_time), MICROS_PER_SECOND, timescale)?;
            edited_timestamps.push(pts_us.wrapping_add(in_segment_us));
            edited_sizes.push(sizes[j]);
        }
        pts = pts.wrapping_add(edits.durations[i]);
    }
    let edited_duration_us = scale(pts, MICROS_PER_SECOND, movie_timescale)?;
    Ok(table(edited_timestamps, edited_sizes, edited_duration_us))
}

// Media3 Util.binarySearchFloor / binarySearchCeil over a long array.
fn binary_search_floor(array: &[i64], value: i64) -> usize {
    match array.binary_search(&value) {
        // The first of equal values.
        Ok(_) => array.partition_point(|&x| x < value),
        Err(insertion) => insertion.saturating_sub(1),
    }
}

fn binary_search_ceil(array: &[i64], value: i64) -> usize {
    match array.binary_search(&value) {
        // Just past the last of equal values.
        Ok(mut index) => {
            index += 1;
            while index < array.len() && array[index] == value {
                index += 1;
            }
            index
        }
        Err(insertion) => insertion,
    }
}
