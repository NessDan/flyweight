use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// A problem worth showing to the user as-is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressionError {
    pub message: String,
    pub details: Option<String>,
}

impl CompressionError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            details: None,
        }
    }

    pub fn with_details(message: impl Into<String>, details: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            details: Some(details.into()),
        }
    }
}

impl fmt::Display for CompressionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CompressionError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LevelId {
    Light = 0,
    Balanced = 1,
    Maximum = 2,
}

impl LevelId {
    pub const ALL: [LevelId; 3] = [LevelId::Light, LevelId::Balanced, LevelId::Maximum];

    pub fn display_name(self) -> &'static str {
        match self {
            LevelId::Light => "Light",
            LevelId::Balanced => "Balanced",
            LevelId::Maximum => "Maximum",
        }
    }

    pub fn cli_name(self) -> &'static str {
        match self {
            LevelId::Light => "light",
            LevelId::Balanced => "balanced",
            LevelId::Maximum => "maximum",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "light" => Some(LevelId::Light),
            "balanced" => Some(LevelId::Balanced),
            "maximum" => Some(LevelId::Maximum),
            _ => None,
        }
    }
}

impl Serialize for LevelId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i32(*self as i32)
    }
}

impl<'de> Deserialize<'de> for LevelId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let v = i32::deserialize(deserializer)?;
        Ok(match v {
            0 => LevelId::Light,
            2 => LevelId::Maximum,
            _ => LevelId::Balanced,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VideoCodec {
    H264 = 0,
    Hevc = 1,
    Av1 = 2,
}

impl VideoCodec {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "H264" => Some(VideoCodec::H264),
            "Hevc" => Some(VideoCodec::Hevc),
            "Av1" => Some(VideoCodec::Av1),
            _ => None,
        }
    }
}

impl Serialize for VideoCodec {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i32(*self as i32)
    }
}

impl<'de> Deserialize<'de> for VideoCodec {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let v = i32::deserialize(deserializer)?;
        Ok(match v {
            0 => VideoCodec::H264,
            2 => VideoCodec::Av1,
            _ => VideoCodec::Hevc,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EncoderChoice {
    Auto = 0,
    Cpu = 1,
}

impl Serialize for EncoderChoice {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i32(*self as i32)
    }
}

impl<'de> Deserialize<'de> for EncoderChoice {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let v = i32::deserialize(deserializer)?;
        Ok(if v == 1 {
            EncoderChoice::Cpu
        } else {
            EncoderChoice::Auto
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncoderKind {
    Nvenc,
    Vaapi,
    Cpu,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LevelSettings {
    #[serde(rename = "Codec", default = "default_codec")]
    pub codec: VideoCodec,
    #[serde(rename = "Encoder", default = "default_encoder")]
    pub encoder: EncoderChoice,
    #[serde(rename = "Quality", default = "default_quality")]
    pub quality: i32,
    #[serde(rename = "MaxShortSide", default)]
    pub max_short_side: i32,
    #[serde(rename = "MaxFps", default)]
    pub max_fps: i32,
    #[serde(rename = "AudioKbps", default = "default_audio_kbps")]
    pub audio_kbps: i32,
    #[serde(rename = "TargetSizeMb", default)]
    pub target_size_mb: i32,
    #[serde(rename = "ExtraArgs", default)]
    pub extra_args: String,
}

fn default_codec() -> VideoCodec {
    VideoCodec::Hevc
}
fn default_encoder() -> EncoderChoice {
    EncoderChoice::Auto
}
fn default_quality() -> i32 {
    34
}
fn default_audio_kbps() -> i32 {
    128
}

impl LevelSettings {
    pub const AUDIO_KEEP: i32 = 0;
    pub const AUDIO_REMOVE: i32 = -1;

    pub fn same_as(&self, other: &LevelSettings) -> bool {
        self == other
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomPreset {
    #[serde(rename = "Id")]
    pub id: String,
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(rename = "Settings")]
    pub settings: LevelSettings,
}

pub struct Presets;

impl Presets {
    const DEFAULT_CODEC: VideoCodec = VideoCodec::Hevc;
    const DEFAULT_AUDIO_KBPS: i32 = 128;
    const QUALITY_BY_CODEC: [i32; 3] = [32, 34, 44];
    const CPU_CRF_OFFSET: [i32; 3] = [-6, -7, 3];

    pub fn default_quality(codec: VideoCodec) -> i32 {
        Self::QUALITY_BY_CODEC[codec as usize]
    }

    pub fn cpu_crf(codec: VideoCodec, quality: i32) -> i32 {
        quality + Self::CPU_CRF_OFFSET[codec as usize]
    }

    /// Maps Flyweight's GPU quality scale to VA-API CQP (-qp).
    pub fn vaapi_qp(codec: VideoCodec, quality: i32) -> i32 {
        let offset = match codec {
            VideoCodec::H264 => -4,
            VideoCodec::Hevc => -4,
            VideoCodec::Av1 => 0,
        };
        (quality + offset).clamp(1, 51)
    }

    pub fn is_preset_quality(codec: VideoCodec, quality: i32) -> bool {
        Self::default_quality(codec) == quality
    }

    pub fn is_retired_default(level: LevelId, settings: &LevelSettings) -> bool {
        let mut retired = LevelSettings {
            codec: VideoCodec::Hevc,
            encoder: EncoderChoice::Auto,
            quality: 0,
            max_short_side: 0,
            max_fps: 0,
            audio_kbps: 0,
            target_size_mb: 0,
            extra_args: String::new(),
        };
        match level {
            LevelId::Light => {
                retired.quality = 28;
                retired.audio_kbps = 192;
            }
            LevelId::Balanced => {
                retired.quality = 31;
                retired.max_short_side = 1080;
                retired.audio_kbps = 128;
            }
            LevelId::Maximum => {
                retired.quality = 34;
                retired.max_short_side = 720;
                retired.max_fps = 30;
                retired.audio_kbps = 96;
            }
        }
        settings.same_as(&retired)
    }

    pub fn default_for(level: LevelId) -> LevelSettings {
        let mut settings = LevelSettings {
            codec: Self::DEFAULT_CODEC,
            encoder: EncoderChoice::Auto,
            quality: Self::default_quality(Self::DEFAULT_CODEC),
            max_short_side: 0,
            max_fps: 0,
            audio_kbps: Self::DEFAULT_AUDIO_KBPS,
            target_size_mb: 0,
            extra_args: String::new(),
        };
        match level {
            LevelId::Light => {}
            LevelId::Balanced => {
                settings.max_short_side = 1080;
            }
            LevelId::Maximum => {
                settings.max_short_side = 720;
                settings.max_fps = 30;
            }
        }
        settings
    }
}

pub struct LevelText;

impl LevelText {
    pub fn caption(settings: &LevelSettings) -> String {
        let muted = settings.audio_kbps == LevelSettings::AUDIO_REMOVE;
        if settings.target_size_mb > 0 {
            return if muted {
                format!("Under {} MB, no audio", settings.target_size_mb)
            } else {
                format!("Under {} MB", settings.target_size_mb)
            };
        }
        let has_fps = settings.max_fps > 0;
        let mut text = if settings.max_short_side > 0 {
            if has_fps || muted {
                format!("{}p", settings.max_short_side)
            } else {
                format!("Up to {}p", settings.max_short_side)
            }
        } else {
            "Full resolution".to_string()
        };
        if has_fps {
            text.push_str(&format!(", {} fps", settings.max_fps));
        }
        if muted {
            text.push_str(", no audio");
        }
        text
    }

    pub fn level_name(level: LevelId) -> &'static str {
        level.display_name()
    }

    pub fn card_title(level: LevelId, settings: &LevelSettings) -> String {
        let name = Self::level_name(level);
        if settings.same_as(&Presets::default_for(level)) {
            name.to_string()
        } else {
            format!("{name} · custom")
        }
    }

    pub fn card_caption(level: LevelId, settings: &LevelSettings) -> String {
        let def = Presets::default_for(level);
        let cap = Self::caption(settings);
        if settings.same_as(&def) || cap != Self::caption(&def) {
            return cap;
        }

        let mut extras: Vec<String> = Vec::new();
        if settings.codec != def.codec {
            extras.push(match settings.codec {
                VideoCodec::H264 => "H.264".to_string(),
                VideoCodec::Hevc => "H.265".to_string(),
                VideoCodec::Av1 => "AV1".to_string(),
            });
        }
        if settings.encoder == EncoderChoice::Cpu {
            extras.push("processor".to_string());
        }
        if settings.audio_kbps != def.audio_kbps && settings.audio_kbps != LevelSettings::AUDIO_REMOVE {
            extras.push(if settings.audio_kbps == LevelSettings::AUDIO_KEEP {
                "original audio".to_string()
            } else {
                format!("{} kbps audio", settings.audio_kbps)
            });
        }
        if settings.quality != Presets::default_quality(settings.codec) {
            extras.push(format!("quality {}", settings.quality));
        }
        if !settings.extra_args.trim().is_empty() {
            extras.push("extra options".to_string());
        }

        if extras.is_empty() {
            cap
        } else {
            format!("{cap} · {}", extras.join(", "))
        }
    }

    pub fn menu_label(level: LevelId, settings: &LevelSettings) -> String {
        let name = Self::level_name(level);
        let cap = Self::card_caption(level, settings);
        let mut chars = cap.chars();
        let detail = match chars.next() {
            Some(first) => format!("{}{}", first.to_lowercase(), chars.as_str()),
            None => String::new(),
        };
        if settings.same_as(&Presets::default_for(level)) {
            format!("{name} ({detail})")
        } else {
            format!("{name} (custom: {detail})")
        }
    }

    pub fn summary(level: LevelId, settings: &LevelSettings) -> String {
        if settings.same_as(&Presets::default_for(level)) {
            return match level {
                LevelId::Light => "Keeps the full resolution and frame rate, and still shrinks the file a lot.".to_string(),
                LevelId::Balanced => "Keeps the frame rate, and brings anything larger down to 1080p.".to_string(),
                LevelId::Maximum => "The smallest files: brings video down to 720p at 30 fps.".to_string(),
            };
        }
        format!("Custom: {}", Self::describe(settings))
    }

    pub fn describe(settings: &LevelSettings) -> String {
        let codec_name = match settings.codec {
            VideoCodec::H264 => "H.264",
            VideoCodec::Hevc => "H.265",
            VideoCodec::Av1 => "AV1",
        };
        let mut parts = vec![codec_name.to_string()];
        if settings.max_short_side > 0 {
            parts.push(format!("up to {}p", settings.max_short_side));
        } else {
            parts.push("full resolution".to_string());
        }
        if settings.max_fps > 0 {
            parts.push(format!("{} fps", settings.max_fps));
        }
        if settings.audio_kbps == LevelSettings::AUDIO_REMOVE {
            parts.push("no audio".to_string());
        } else if settings.audio_kbps == LevelSettings::AUDIO_KEEP {
            parts.push("original audio".to_string());
        } else {
            parts.push(format!("{} kbps audio", settings.audio_kbps));
        }
        if settings.target_size_mb > 0 {
            parts.push(format!("under {} MB", settings.target_size_mb));
        }
        if settings.encoder == EncoderChoice::Cpu {
            parts.push("on the processor".to_string());
        }
        parts.join(" · ")
    }
}
