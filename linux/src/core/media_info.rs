use crate::core::formatting::Format;
use crate::core::models::CompressionError;
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq)]
pub struct VideoStreamInfo {
    pub index: i32,
    pub codec: Option<String>,
    pub width: i32,
    pub height: i32,
    pub rotation: i32,
    pub fps: f64,
    pub pix_fmt: Option<String>,
    pub color_range: Option<String>,
    pub color_transfer: Option<String>,
    pub color_primaries: Option<String>,
    pub field_order: Option<String>,
    pub end_seconds: f64,
    pub start_seconds: f64,
    pub pixel_aspect: f64,
}

impl Default for VideoStreamInfo {
    fn default() -> Self {
        Self {
            index: 0,
            codec: None,
            width: 0,
            height: 0,
            rotation: 0,
            fps: 0.0,
            pix_fmt: None,
            color_range: None,
            color_transfer: None,
            color_primaries: None,
            field_order: None,
            end_seconds: 0.0,
            start_seconds: 0.0,
            pixel_aspect: 1.0,
        }
    }
}

impl VideoStreamInfo {
    fn is_sideways(&self) -> bool {
        self.rotation.abs() % 180 == 90
    }

    pub fn display_width(&self) -> i32 {
        if self.is_sideways() {
            self.height
        } else {
            self.width
        }
    }

    pub fn display_height(&self) -> i32 {
        if self.is_sideways() {
            self.width
        } else {
            self.height
        }
    }

    pub fn shown_aspect(&self) -> f64 {
        let dw = self.display_width();
        let dh = self.display_height();
        if dw <= 0 || dh <= 0 {
            return 16.0 / 9.0;
        }
        if self.is_sideways() {
            dw as f64 / (dh as f64 * self.pixel_aspect)
        } else {
            dw as f64 * self.pixel_aspect / dh as f64
        }
    }

    pub fn cropped_to(&self, display_width: i32, display_height: i32) -> Self {
        let mut cropped = self.clone();
        if self.is_sideways() {
            cropped.width = display_height;
            cropped.height = display_width;
        } else {
            cropped.width = display_width;
            cropped.height = display_height;
        }
        cropped
    }

    pub fn is_full_range(&self) -> bool {
        self.color_range.as_deref() == Some("pc")
            || self.pix_fmt.as_deref().is_some_and(|p| p.starts_with("yuvj"))
    }

    pub fn is_hdr(&self) -> bool {
        matches!(
            self.color_transfer.as_deref(),
            Some("smpte2084") | Some("arib-std-b67")
        )
    }

    pub fn is_high_bit_depth(&self) -> bool {
        let Some(fmt) = self.pix_fmt.as_deref() else {
            return false;
        };
        let Some(prefix) = fmt.strip_suffix("le").or_else(|| fmt.strip_suffix("be")) else {
            return false;
        };
        // Matches (9|1[0-6]|48|64)(le|be)$
        if let Some(last2) = prefix.get(prefix.len().saturating_sub(2)..) {
            if matches!(last2, "10" | "11" | "12" | "13" | "14" | "15" | "16" | "48" | "64") {
                return true;
            }
        }
        prefix.ends_with('9')
    }

    pub fn is_interlaced(&self) -> bool {
        matches!(
            self.field_order.as_deref(),
            Some("tt") | Some("bb") | Some("tb") | Some("bt")
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AudioStreamInfo {
    pub index: i32,
    pub codec: Option<String>,
    pub channels: i32,
    pub bitrate_bps: i64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct MediaInfo {
    pub video: Option<VideoStreamInfo>,
    pub duration_seconds: f64,
    pub start_seconds: f64,
    pub format_name: Option<String>,
    pub audio: Vec<AudioStreamInfo>,
    pub text_subtitle_indexes: Vec<i32>,
}

const TEXT_SUBTITLE_CODECS: &[&str] = &["subrip", "srt", "ass", "ssa", "mov_text", "webvtt", "text"];
const INDEXED_FORMATS: &[&str] = &["mov", "mp4", "matroska", "webm", "avi", "flv", "asf"];

impl MediaInfo {
    pub fn has_keyframe_index(&self) -> bool {
        self.format_name
            .as_deref()
            .unwrap_or("")
            .split(',')
            .any(|part| INDEXED_FORMATS.contains(&part))
    }

    pub fn with_video(&self, video: VideoStreamInfo) -> Self {
        let mut copy = self.clone();
        copy.video = Some(video);
        copy
    }

    pub fn picture_seconds(&self) -> f64 {
        match &self.video {
            Some(v) if v.end_seconds > 0.0 => {
                if self.duration_seconds > 0.0 {
                    self.duration_seconds.min(v.end_seconds)
                } else {
                    v.end_seconds
                }
            }
            _ => self.duration_seconds,
        }
    }

    pub fn parse(json: &str) -> Result<Self, CompressionError> {
        let root: ProbeRoot = serde_json::from_str(json)
            .map_err(|_| CompressionError::new("This file couldn't be read as a video."))?;

        let streams = root.streams.unwrap_or_default();
        let format = root.format.unwrap_or_default();
        let file_start = parse_f64(format.start_time.as_deref());
        let duration = parse_f64(format.duration.as_deref());

        let video = streams
            .iter()
            .find(|s| {
                s.codec_type.as_deref() == Some("video")
                    && s.disposition.as_ref().and_then(|d| d.attached_pic).unwrap_or(0) != 1
            })
            .map(|s| to_video(s, file_start));

        let audio = streams
            .iter()
            .filter(|s| s.codec_type.as_deref() == Some("audio"))
            .map(to_audio)
            .collect();

        let text_subtitle_indexes = streams
            .iter()
            .filter(|s| {
                s.codec_type.as_deref() == Some("subtitle")
                    && s.codec_name
                        .as_deref()
                        .is_some_and(|c| TEXT_SUBTITLE_CODECS.contains(&c))
            })
            .map(|s| s.index)
            .collect();

        Ok(MediaInfo {
            video,
            duration_seconds: duration,
            start_seconds: file_start,
            format_name: format.format_name,
            audio,
            text_subtitle_indexes,
        })
    }
}

fn to_video(s: &ProbeStream, file_start: f64) -> VideoStreamInfo {
    let mut fps = parse_rate(s.avg_frame_rate.as_deref());
    if fps <= 0.0 {
        fps = parse_rate(s.r_frame_rate.as_deref());
    }
    let mut length = parse_f64(s.duration.as_deref());
    if length <= 0.0 {
        if let Some(tag_dur) = s.tags.as_ref().and_then(|t| t.duration.as_deref()) {
            if let Some(parsed) = Format::parse_timecode(tag_dur) {
                length = parsed;
            }
        }
    }
    let rotation = s
        .side_data_list
        .as_ref()
        .and_then(|list| list.iter().find_map(|d| d.rotation))
        .unwrap_or(0.0);
    let stream_start = parse_f64(s.start_time.as_deref());

    VideoStreamInfo {
        index: s.index,
        codec: s.codec_name.clone(),
        width: s.width.unwrap_or(0),
        height: s.height.unwrap_or(0),
        rotation: rotation.round_ties_even() as i32,
        fps,
        pix_fmt: s.pix_fmt.clone(),
        color_range: s.color_range.clone(),
        color_transfer: s.color_transfer.clone(),
        color_primaries: s.color_primaries.clone(),
        field_order: s.field_order.clone(),
        pixel_aspect: parse_aspect(s.sample_aspect_ratio.as_deref()),
        start_seconds: stream_start,
        end_seconds: if length > 0.0 {
            (stream_start - file_start).max(0.0) + length
        } else {
            0.0
        },
    }
}

fn to_audio(s: &ProbeStream) -> AudioStreamInfo {
    AudioStreamInfo {
        index: s.index,
        codec: s.codec_name.clone(),
        channels: s.channels.unwrap_or(0),
        bitrate_bps: parse_f64(s.bit_rate.as_deref()) as i64,
    }
}

fn parse_f64(text: Option<&str>) -> f64 {
    text.and_then(|t| t.trim().parse::<f64>().ok()).unwrap_or(0.0)
}

fn parse_aspect(ratio: Option<&str>) -> f64 {
    let Some(r) = ratio else { return 1.0 };
    let mut parts = r.split(':');
    let w = parse_f64(parts.next());
    let h = parse_f64(parts.next());
    if parts.next().is_none() && w > 0.0 && h > 0.0 {
        w / h
    } else {
        1.0
    }
}

fn parse_rate(rate: Option<&str>) -> f64 {
    let Some(r) = rate else { return 0.0 };
    if r.is_empty() {
        return 0.0;
    }
    let mut parts = r.split('/');
    let num = parse_f64(parts.next());
    let den = parts.next().map(|d| parse_f64(Some(d))).unwrap_or(1.0);
    if den > 0.0 {
        num / den
    } else {
        0.0
    }
}

#[derive(Deserialize)]
struct ProbeRoot {
    streams: Option<Vec<ProbeStream>>,
    format: Option<ProbeFormat>,
}

#[derive(Deserialize, Default)]
struct ProbeFormat {
    duration: Option<String>,
    start_time: Option<String>,
    format_name: Option<String>,
}

#[derive(Deserialize)]
struct ProbeStream {
    #[serde(default)]
    index: i32,
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<i32>,
    height: Option<i32>,
    pix_fmt: Option<String>,
    color_range: Option<String>,
    color_transfer: Option<String>,
    color_primaries: Option<String>,
    field_order: Option<String>,
    sample_aspect_ratio: Option<String>,
    avg_frame_rate: Option<String>,
    r_frame_rate: Option<String>,
    bit_rate: Option<String>,
    start_time: Option<String>,
    duration: Option<String>,
    tags: Option<ProbeTags>,
    channels: Option<i32>,
    disposition: Option<ProbeDisposition>,
    side_data_list: Option<Vec<ProbeSideData>>,
}

#[derive(Deserialize)]
struct ProbeTags {
    #[serde(rename = "DURATION")]
    duration: Option<String>,
}

#[derive(Deserialize)]
struct ProbeDisposition {
    attached_pic: Option<i32>,
}

#[derive(Deserialize)]
struct ProbeSideData {
    rotation: Option<f64>,
}
