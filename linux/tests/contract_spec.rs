use flyweight::core::app_settings::AppSettings;
use flyweight::core::command_builder::CommandBuilder;
use flyweight::core::compressor::Compressor;
use flyweight::core::formatting::{CliArgs, Format, ProgressParser, ProgressSnapshot, WindowSizing};
use flyweight::core::frame_grabber::FrameGrabber;
use flyweight::core::media_info::{AudioStreamInfo, MediaInfo, VideoStreamInfo};
use flyweight::core::models::{
    CustomPreset, EncoderChoice, EncoderKind, LevelId, LevelSettings, LevelText, Presets, VideoCodec,
};
use flyweight::core::part_player::PartPlayer;
use flyweight::core::shell_menu::ShellMenu;
use flyweight::core::trim_crop::{CropArea, PixelRect, Seeking, TrimHandle, TrimRange, TrimSelection};
use serde::Deserialize;
use std::path::PathBuf;

fn load_spec() -> SpecRoot {
    let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    loop {
        let candidate = dir.join("spec").join("contracts.json");
        if candidate.exists() {
            let text = std::fs::read_to_string(&candidate).expect("read contracts.json");
            return serde_json::from_str(&text).expect("parse contracts.json");
        }
        assert!(dir.pop(), "Could not locate spec/contracts.json");
    }
}

fn assert_close(expected: f64, actual: f64, label: &str) {
    assert!(
        (expected - actual).abs() < 1e-6,
        "{label}: expected {expected}, got {actual}"
    );
}

#[test]
fn presets_match_contract() {
    let spec = load_spec();
    let p = spec.presets;

    assert_eq!(p.defaults.light.to_settings(), Presets::default_for(LevelId::Light));
    assert_eq!(p.defaults.balanced.to_settings(), Presets::default_for(LevelId::Balanced));
    assert_eq!(p.defaults.maximum.to_settings(), Presets::default_for(LevelId::Maximum));

    assert_eq!(p.default_quality.h264, Presets::default_quality(VideoCodec::H264));
    assert_eq!(p.default_quality.hevc, Presets::default_quality(VideoCodec::Hevc));
    assert_eq!(p.default_quality.av1, Presets::default_quality(VideoCodec::Av1));

    for c in p.cpu_crf {
        assert_eq!(c.expected, Presets::cpu_crf(parse_codec(&c.codec), c.quality));
    }
    for c in p.retired_defaults {
        assert_eq!(
            c.expected,
            Presets::is_retired_default(parse_level(&c.level), &c.settings.to_settings())
        );
    }
    for c in p.level_text {
        let level = parse_level(&c.level);
        let s = c.settings.to_settings();
        assert_eq!(c.caption, LevelText::caption(&s));
        assert_eq!(c.card_title, LevelText::card_title(level, &s));
        assert_eq!(c.card_caption, LevelText::card_caption(level, &s));
        assert_eq!(c.menu_label, LevelText::menu_label(level, &s));
        assert_eq!(c.summary, LevelText::summary(level, &s));
        assert_eq!(c.describe, LevelText::describe(&s));
    }
}

#[test]
fn media_info_matches_contract() {
    let spec = load_spec();
    for c in spec.media_info {
        let info = MediaInfo::parse(&c.ffprobe_json).expect(&c.name);
        assert_eq!(c.expected.has_video, info.video.is_some(), "{}", c.name);
        let v = info.video.as_ref().unwrap();
        assert_eq!(c.expected.video_index, v.index, "{}", c.name);
        assert_eq!(c.expected.display_width, v.display_width(), "{}", c.name);
        assert_eq!(c.expected.display_height, v.display_height(), "{}", c.name);
        assert_close(c.expected.shown_aspect, v.shown_aspect(), &c.name);
        assert_close(c.expected.fps, v.fps, &c.name);
        assert_eq!(c.expected.is_hdr, v.is_hdr(), "{}", c.name);
        assert_eq!(c.expected.is_high_bit_depth, v.is_high_bit_depth(), "{}", c.name);
        assert_eq!(c.expected.is_full_range, v.is_full_range(), "{}", c.name);
        assert_eq!(c.expected.is_interlaced, v.is_interlaced(), "{}", c.name);
        assert_eq!(c.expected.has_keyframe_index, info.has_keyframe_index(), "{}", c.name);
        assert_close(c.expected.duration_seconds, info.duration_seconds, &c.name);
        assert_close(c.expected.start_seconds, info.start_seconds, &c.name);
        assert_close(c.expected.picture_seconds, info.picture_seconds(), &c.name);
        assert_eq!(c.expected.audio_count, info.audio.len(), "{}", c.name);
        assert_eq!(c.expected.text_subtitle_indexes, info.text_subtitle_indexes, "{}", c.name);
    }
}

#[test]
fn command_builder_matches_contract() {
    let spec = load_spec();
    for c in spec.command_builder {
        let media = c.media.to_media_info();
        let settings = c.settings.to_settings();
        let encoder = parse_encoder_kind(&c.encoder);
        let trim = c.trim.map(|t| TrimRange::new(t.start, t.end).unwrap());
        let crop = c
            .crop
            .map(|cr| CropArea::new(cr.left, cr.top, cr.right, cr.bottom).unwrap());

        let actual = CommandBuilder::build(
            &c.input,
            &c.output,
            &media,
            &settings,
            encoder,
            c.cpu_threads,
            c.target_scale,
            trim.as_ref(),
            crop.as_ref(),
        )
        .expect(&c.name);

        assert_eq!(c.expected_args, actual, "Case '{}' mismatch", c.name);
    }
}

#[test]
fn vaapi_command_builder_uses_hwupload_and_cqp() {
    let media = MediaInfo {
        video: Some(VideoStreamInfo {
            index: 0,
            width: 3840,
            height: 2160,
            fps: 60.0,
            pix_fmt: Some("yuv420p".into()),
            ..Default::default()
        }),
        duration_seconds: 30.0,
        format_name: Some("mov,mp4".into()),
        audio: vec![AudioStreamInfo {
            index: 1,
            codec: Some("aac".into()),
            channels: 2,
            bitrate_bps: 128_000,
        }],
        ..Default::default()
    };
    let args = CommandBuilder::build(
        "in.mp4",
        "out.mp4",
        &media,
        &Presets::default_for(LevelId::Balanced),
        EncoderKind::Vaapi,
        8,
        1.0,
        None,
        None,
    )
    .unwrap();
    assert!(args.contains(&"-vaapi_device".to_string()));
    assert!(args.contains(&"hevc_vaapi".to_string()));
    assert!(args.contains(&"scale=1920:1080:flags=lanczos,format=nv12,hwupload".to_string()));
    assert!(args.contains(&"CQP".to_string()));
    assert!(args.contains(&"hvc1".to_string()));
}

#[test]
fn crop_area_matches_contract() {
    let spec = load_spec();
    for c in spec.crop_area {
        let crop = CropArea::new(c.left, c.top, c.right, c.bottom).unwrap();
        let kept = crop.in_frame(c.width, c.height);
        match c.expected {
            None => assert!(kept.is_none()),
            Some(e) => assert_eq!(
                Some(PixelRect {
                    x: e.x,
                    y: e.y,
                    width: e.width,
                    height: e.height
                }),
                kept
            ),
        }
        assert_close(c.share, crop.share_of(c.width, c.height), "crop share");
    }
}

#[test]
fn trim_range_and_selection_match_contract() {
    let spec = load_spec();
    for c in spec.trim_range {
        let range = TrimRange::new(c.start, c.end).unwrap();
        assert_close(c.expected_start, range.start_seconds, "start");
        assert_close(c.expected_end, range.end_seconds, "end");
        assert_close(c.expected_length, range.length_seconds(), "length");
        assert_eq!(c.formatted_start, TrimRange::seconds(range.start_seconds));

        let clamped = range.clamp_to(c.clamp_to);
        match c.clamped_end {
            Some(exp) => assert_close(exp, clamped.unwrap().end_seconds, "clamped"),
            None => assert!(clamped.is_none()),
        }
    }

    let ts = spec.trim_selection;
    let mut sel = TrimSelection::new(ts.duration, ts.fps);
    assert_close(ts.initial_min_length, sel.min_length, "min_length");
    assert!(sel.is_whole_video());
    assert!(sel.to_range(ts.tail_preserved_file_seconds).is_none());

    sel.nudge(TrimHandle::Start, 1);
    assert_close(ts.nudge_start_plus_one, sel.start, "nudge +1");
    assert_close(
        ts.tail_preserved_file_seconds,
        sel.to_range(ts.tail_preserved_file_seconds).unwrap().end_seconds,
        "tail preserved",
    );

    sel.move_handle(TrimHandle::End, 5.0);
    assert_close(ts.move_end_to_5_then_preview, sel.preview_time(TrimHandle::End), "preview end");

    assert_close(ts.frame_shown_at_1s_30fps, sel.frame_shown(1.0, 30.0), "frame_shown");
    sel.move_onto_shown(TrimHandle::Start, 1.0, 30.0);
    assert_close(ts.move_start_onto_shown_at_1s, sel.start, "move_onto_shown start");
    sel.move_onto_shown(TrimHandle::End, 2.0, 30.0);
    assert_close(ts.move_end_onto_shown_at_2s, sel.end, "move_onto_shown end");
}

#[test]
fn helpers_match_contract() {
    let spec = load_spec();
    for c in spec.seeking {
        let media = MediaInfo {
            format_name: Some(c.format_name),
            ..Default::default()
        };
        assert_close(c.expected, Seeking::run_up(Some(&media), c.seconds), "seeking");
    }

    for c in spec.format.size {
        assert_eq!(c.expected, Format::size(c.bytes));
    }
    for c in spec.format.clock {
        assert_eq!(c.expected, Format::clock(c.seconds));
    }
    for c in spec.format.timecode {
        assert_eq!(c.expected, Format::timecode(c.seconds, c.decimals));
    }
    for c in spec.format.parse_timecode {
        let parsed = Format::parse_timecode(&c.text);
        assert_eq!(c.ok, parsed.is_some(), "{}", c.text);
        if let Some(v) = parsed {
            assert_close(c.seconds, v, &c.text);
        }
    }
    for c in spec.format.savings {
        assert_eq!(c.expected, Format::savings(c.before, c.after));
    }

    let mut parser = ProgressParser::new();
    let mut snaps: Vec<ProgressSnapshot> = Vec::new();
    for line in &spec.progress_parser.lines {
        if let Some(s) = parser.feed(line) {
            snaps.push(s);
        }
    }
    assert_eq!(spec.progress_parser.expected.len(), snaps.len());
    for (exp, act) in spec.progress_parser.expected.iter().zip(snaps.iter()) {
        assert_close(exp.seconds, act.seconds, "progress seconds");
        assert_close(exp.speed, act.speed, "progress speed");
        assert_close(exp.percent, act.percent(spec.progress_parser.duration_seconds), "percent");
        assert_close(
            exp.remaining_seconds,
            act.remaining(spec.progress_parser.duration_seconds).unwrap(),
            "remaining",
        );
    }

    for c in spec.cli_args {
        let parsed = CliArgs::parse(&c.argv);
        assert_eq!(c.mode, parsed.mode.as_str());
        assert_eq!(c.quiet, parsed.quiet);
        assert_eq!(c.level.as_deref(), parsed.level.map(|l| l.display_name()));
        assert_eq!(c.preset_id, parsed.preset_id);
        assert_eq!(c.trim, parsed.trim);
        assert_eq!(c.files, parsed.files);
        assert_eq!(c.message, parsed.to_message());

        let round = CliArgs::from_message(&c.message);
        assert_eq!(c.level.as_deref(), round.level.map(|l| l.display_name()));
        assert_eq!(c.preset_id, round.preset_id);
        assert_eq!(c.trim, round.trim);
        assert_eq!(c.files, round.files);
    }

    for c in spec.window_sizing {
        assert_eq!(c.expected, WindowSizing::width(c.saved, c.min, c.screen));
    }

    for c in spec.frame_grabber_args {
        let actual = FrameGrabber::build_args(
            &c.input, c.stream_index, c.seconds, c.height, c.exact, c.tone_map, c.lean, c.run_up,
        );
        assert_eq!(c.expected_args, actual, "{}", c.name);
    }

    for c in spec.part_player.rate_for {
        assert_close(c.expected, PartPlayer::rate_for(c.fps), "rate_for");
    }

    for c in spec.should_try_harder {
        let mut s = Presets::default_for(LevelId::Balanced);
        s.codec = parse_codec(&c.codec);
        s.quality = c.quality;
        s.target_size_mb = c.target_size_mb;
        assert_eq!(
            c.expected,
            Compressor::should_try_harder(&s, c.input_bytes, c.output_bytes)
        );
    }
}

#[test]
fn settings_and_shell_menu_roundtrip() {
    let tmp = std::env::temp_dir().join(format!("flyweight-linux-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let settings_path = tmp.join("settings.json");
    let mut settings = AppSettings::default();
    let mut custom = Presets::default_for(LevelId::Balanced);
    custom.codec = VideoCodec::H264;
    custom.target_size_mb = 10;
    let preset = settings.add_custom("Discord".into(), custom);
    settings.select_custom(preset.id.clone());
    settings.window_width = 960.0;
    settings.save(&settings_path).unwrap();

    let loaded = AppSettings::load(&settings_path);
    assert_eq!(loaded.selected_custom_id.as_deref(), Some(preset.id.as_str()));
    assert_eq!(loaded.custom_presets.len(), 1);
    assert_eq!(loaded.custom_presets[0].name, "Discord");
    assert_eq!(loaded.window_width, 960.0);

    let data_home = tmp.join("share");
    let presets = vec![CustomPreset {
        id: "abc12345".into(),
        name: "Discord".into(),
        settings: Presets::default_for(LevelId::Balanced),
    }];
    ShellMenu::install("/usr/local/bin/flyweight", &presets, &data_home).unwrap();
    assert!(ShellMenu::is_installed(&data_home));
    let dolphin = std::fs::read_to_string(data_home.join("kio/servicemenus/flyweight.desktop")).unwrap();
    assert!(dolphin.contains("X-KDE-Submenu=Compress video"));
    assert!(dolphin.contains("Name=Discord"));

    ShellMenu::uninstall(&data_home).unwrap();
    assert!(!ShellMenu::is_installed(&data_home));

    let _ = std::fs::remove_dir_all(&tmp);
}

fn parse_level(s: &str) -> LevelId {
    match s {
        "Light" => LevelId::Light,
        "Balanced" => LevelId::Balanced,
        _ => LevelId::Maximum,
    }
}

fn parse_codec(s: &str) -> VideoCodec {
    match s {
        "H264" => VideoCodec::H264,
        "Hevc" => VideoCodec::Hevc,
        _ => VideoCodec::Av1,
    }
}

fn parse_encoder_kind(s: &str) -> EncoderKind {
    match s {
        "Nvenc" => EncoderKind::Nvenc,
        "Vaapi" => EncoderKind::Vaapi,
        _ => EncoderKind::Cpu,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpecRoot {
    presets: PresetsSpec,
    media_info: Vec<MediaInfoCase>,
    command_builder: Vec<CommandBuilderCase>,
    crop_area: Vec<CropAreaCase>,
    trim_range: Vec<TrimRangeCase>,
    trim_selection: TrimSelectionSpec,
    seeking: Vec<SeekingCase>,
    format: FormatSpec,
    progress_parser: ProgressSpec,
    cli_args: Vec<CliArgsCase>,
    window_sizing: Vec<WindowSizingCase>,
    frame_grabber_args: Vec<FrameGrabberCase>,
    part_player: PartPlayerSpec,
    should_try_harder: Vec<ShouldTryHarderCase>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PresetsSpec {
    defaults: DefaultsSpec,
    default_quality: DefaultQualitySpec,
    cpu_crf: Vec<CpuCrfCase>,
    retired_defaults: Vec<RetiredDefaultCase>,
    level_text: Vec<LevelTextCase>,
}

#[derive(Deserialize)]
struct DefaultsSpec {
    #[serde(rename = "Light")]
    light: SettingsDto,
    #[serde(rename = "Balanced")]
    balanced: SettingsDto,
    #[serde(rename = "Maximum")]
    maximum: SettingsDto,
}

#[derive(Deserialize)]
struct DefaultQualitySpec {
    #[serde(rename = "H264")]
    h264: i32,
    #[serde(rename = "Hevc")]
    hevc: i32,
    #[serde(rename = "Av1")]
    av1: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsDto {
    codec: String,
    encoder: String,
    quality: i32,
    max_short_side: i32,
    max_fps: i32,
    audio_kbps: i32,
    target_size_mb: i32,
    extra_args: String,
}

impl SettingsDto {
    fn to_settings(&self) -> LevelSettings {
        LevelSettings {
            codec: parse_codec(&self.codec),
            encoder: if self.encoder == "Cpu" {
                EncoderChoice::Cpu
            } else {
                EncoderChoice::Auto
            },
            quality: self.quality,
            max_short_side: self.max_short_side,
            max_fps: self.max_fps,
            audio_kbps: self.audio_kbps,
            target_size_mb: self.target_size_mb,
            extra_args: self.extra_args.clone(),
        }
    }
}

#[derive(Deserialize)]
struct CpuCrfCase {
    codec: String,
    quality: i32,
    expected: i32,
}

#[derive(Deserialize)]
struct RetiredDefaultCase {
    level: String,
    settings: SettingsDto,
    expected: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LevelTextCase {
    level: String,
    settings: SettingsDto,
    caption: String,
    card_title: String,
    card_caption: String,
    menu_label: String,
    summary: String,
    describe: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MediaInfoCase {
    name: String,
    ffprobe_json: String,
    expected: MediaInfoExpected,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MediaInfoExpected {
    has_video: bool,
    video_index: i32,
    display_width: i32,
    display_height: i32,
    shown_aspect: f64,
    fps: f64,
    is_hdr: bool,
    is_high_bit_depth: bool,
    is_full_range: bool,
    is_interlaced: bool,
    has_keyframe_index: bool,
    duration_seconds: f64,
    start_seconds: f64,
    picture_seconds: f64,
    audio_count: usize,
    text_subtitle_indexes: Vec<i32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommandBuilderCase {
    name: String,
    input: String,
    output: String,
    encoder: String,
    cpu_threads: usize,
    target_scale: f64,
    media: MediaDto,
    settings: SettingsDto,
    trim: Option<TrimDto>,
    crop: Option<CropDto>,
    expected_args: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MediaDto {
    duration_seconds: f64,
    format_name: Option<String>,
    video: VideoDto,
    audio: Vec<AudioDto>,
    text_subtitle_indexes: Vec<i32>,
}

impl MediaDto {
    fn to_media_info(&self) -> MediaInfo {
        MediaInfo {
            video: Some(VideoStreamInfo {
                index: self.video.index,
                width: self.video.width,
                height: self.video.height,
                rotation: self.video.rotation.unwrap_or(0),
                fps: self.video.fps,
                pix_fmt: self.video.pix_fmt.clone(),
                color_range: self.video.color_range.clone(),
                color_transfer: self.video.color_transfer.clone(),
                field_order: self.video.field_order.clone(),
                ..Default::default()
            }),
            duration_seconds: self.duration_seconds,
            format_name: self.format_name.clone(),
            audio: self
                .audio
                .iter()
                .map(|a| AudioStreamInfo {
                    index: a.index,
                    codec: a.codec.clone(),
                    channels: a.channels,
                    bitrate_bps: a.bitrate_bps,
                })
                .collect(),
            text_subtitle_indexes: self.text_subtitle_indexes.clone(),
            ..Default::default()
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VideoDto {
    index: i32,
    width: i32,
    height: i32,
    rotation: Option<i32>,
    fps: f64,
    pix_fmt: Option<String>,
    color_range: Option<String>,
    color_transfer: Option<String>,
    field_order: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AudioDto {
    index: i32,
    codec: Option<String>,
    channels: i32,
    bitrate_bps: i64,
}

#[derive(Deserialize)]
struct TrimDto {
    start: f64,
    end: f64,
}

#[derive(Deserialize)]
struct CropDto {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

#[derive(Deserialize)]
struct CropAreaCase {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
    width: i32,
    height: i32,
    expected: Option<PixelRectDto>,
    share: f64,
}

#[derive(Deserialize)]
struct PixelRectDto {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TrimRangeCase {
    start: f64,
    end: f64,
    clamp_to: f64,
    expected_start: f64,
    expected_end: f64,
    expected_length: f64,
    clamped_end: Option<f64>,
    formatted_start: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TrimSelectionSpec {
    duration: f64,
    fps: f64,
    initial_min_length: f64,
    nudge_start_plus_one: f64,
    #[serde(rename = "moveEndTo5ThenPreview")]
    move_end_to_5_then_preview: f64,
    #[serde(rename = "frameShownAt1s30fps")]
    frame_shown_at_1s_30fps: f64,
    #[serde(rename = "moveStartOntoShownAt1s")]
    move_start_onto_shown_at_1s: f64,
    #[serde(rename = "moveEndOntoShownAt2s")]
    move_end_onto_shown_at_2s: f64,
    tail_preserved_file_seconds: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SeekingCase {
    format_name: String,
    seconds: f64,
    expected: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FormatSpec {
    size: Vec<SizeCase>,
    clock: Vec<ClockCase>,
    timecode: Vec<TimecodeCase>,
    parse_timecode: Vec<ParseTimecodeCase>,
    savings: Vec<SavingsCase>,
}

#[derive(Deserialize)]
struct SizeCase {
    bytes: i64,
    expected: String,
}

#[derive(Deserialize)]
struct ClockCase {
    seconds: f64,
    expected: String,
}

#[derive(Deserialize)]
struct TimecodeCase {
    seconds: f64,
    decimals: usize,
    expected: String,
}

#[derive(Deserialize)]
struct ParseTimecodeCase {
    text: String,
    ok: bool,
    seconds: f64,
}

#[derive(Deserialize)]
struct SavingsCase {
    before: i64,
    after: i64,
    expected: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProgressSpec {
    lines: Vec<String>,
    duration_seconds: f64,
    expected: Vec<ProgressExpected>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProgressExpected {
    seconds: f64,
    speed: f64,
    percent: f64,
    remaining_seconds: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CliArgsCase {
    argv: Vec<String>,
    mode: String,
    quiet: bool,
    level: Option<String>,
    preset_id: Option<String>,
    trim: bool,
    files: Vec<String>,
    message: String,
}

#[derive(Deserialize)]
struct WindowSizingCase {
    saved: f64,
    min: f64,
    screen: f64,
    expected: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FrameGrabberCase {
    name: String,
    input: String,
    stream_index: i32,
    seconds: f64,
    height: i32,
    exact: bool,
    tone_map: bool,
    lean: bool,
    run_up: f64,
    expected_args: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PartPlayerSpec {
    rate_for: Vec<RateForCase>,
}

#[derive(Deserialize)]
struct RateForCase {
    fps: f64,
    expected: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ShouldTryHarderCase {
    codec: String,
    quality: i32,
    target_size_mb: i32,
    input_bytes: i64,
    output_bytes: i64,
    expected: bool,
}
