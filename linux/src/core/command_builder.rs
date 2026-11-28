use crate::core::formatting::ProcessArgs;
use crate::core::media_info::{AudioStreamInfo, MediaInfo, VideoStreamInfo};
use crate::core::models::{CompressionError, EncoderKind, LevelSettings, Presets, VideoCodec};
use crate::core::trim_crop::{CropArea, Seeking, TrimRange};

pub struct CommandBuilder;

impl CommandBuilder {
    pub const TONE_MAP_TO_SDR: &'static str =
        "zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv";

    const COPY_WITHIN_CAP: &'static [&'static str] = &["aac", "mp3"];
    const COPY_WHEN_KEEPING: &'static [&'static str] = &["aac", "mp3", "ac3", "eac3"];
    const KEEP_FALLBACK_KBPS: i32 = 256;
    const COPY_TOLERANCE: f64 = 1.1;

    #[allow(clippy::too_many_arguments)]
    pub fn build(
        input: &str,
        output: &str,
        original_media: &MediaInfo,
        settings: &LevelSettings,
        encoder: EncoderKind,
        cpu_threads: usize,
        target_scale: f64,
        trim: Option<&TrimRange>,
        crop: Option<&CropArea>,
    ) -> Result<Vec<String>, CompressionError> {
        let Some(mut video) = original_media.video.clone() else {
            return Err(CompressionError::new("This file doesn't contain a video."));
        };
        let mut media = original_media.clone();

        let keep = crop.and_then(|c| c.in_frame(video.display_width(), video.display_height()));
        if let Some(k) = keep {
            video = video.cropped_to(k.width, k.height);
            media = media.with_video(video.clone());
        }

        let plan = TargetPlan::compute(
            &media,
            settings,
            target_scale,
            trim.map(|t| t.length_seconds()).unwrap_or(media.duration_seconds),
        )?;

        let mut args: Vec<String> = vec![
            "-hide_banner", "-nostdin", "-y", "-loglevel", "error", "-progress", "pipe:1", "-nostats",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        match encoder {
            EncoderKind::Nvenc => {
                args.push("-hwaccel".into());
                args.push("cuda".into());
            }
            EncoderKind::Vaapi => {
                args.push("-vaapi_device".into());
                args.push("/dev/dri/renderD128".into());
            }
            EncoderKind::Cpu => {}
        }

        let run_up = trim
            .map(|t| Seeking::run_up(Some(&media), t.start_seconds))
            .unwrap_or(0.0);
        if let Some(t) = trim {
            args.push("-ss".into());
            args.push(TrimRange::seconds(t.start_seconds - run_up));
            args.push("-t".into());
            args.push(TrimRange::seconds(run_up + t.length_seconds()));
        }
        args.push("-i".into());
        args.push(input.to_string());

        if run_up > 0.0 {
            args.push("-ss".into());
            args.push(TrimRange::seconds(run_up));
        }

        let audio_tracks: Vec<&AudioStreamInfo> = if plan.is_active {
            media.audio.iter().take(1).collect()
        } else {
            media.audio.iter().collect()
        };
        let remove_audio = settings.audio_kbps == LevelSettings::AUDIO_REMOVE;

        args.push("-map".into());
        args.push(format!("0:{}", video.index));
        if !remove_audio {
            for track in &audio_tracks {
                args.push("-map".into());
                args.push(format!("0:{}", track.index));
            }
        }

        let subtitles: &[i32] = if trim.is_none() {
            &media.text_subtitle_indexes
        } else {
            &[]
        };
        for idx in subtitles {
            args.push("-map".into());
            args.push(format!("0:{idx}"));
        }
        args.extend([
            "-map_metadata".into(),
            "0".into(),
            "-map_chapters".into(),
            if trim.is_none() { "0" } else { "-1" }.into(),
        ]);

        let max_short_side = if plan.is_active {
            plan.max_short_side
        } else {
            settings.max_short_side
        };
        let max_fps = if plan.is_active {
            plan.max_fps
        } else {
            settings.max_fps
        };
        let tone_map = video.is_hdr() && settings.codec == VideoCodec::H264;
        let ten_bit = video.is_high_bit_depth() && settings.codec != VideoCodec::H264 && !tone_map;

        let crop_filter = keep.map(|k| format!("crop={}:{}:{}:{}", k.width, k.height, k.x, k.y));
        let mut filters = build_filters(
            &video,
            crop_filter.as_deref(),
            max_short_side,
            max_fps,
            tone_map,
            ten_bit,
            encoder,
        );
        if let Some(t) = trim {
            filters = format!("trim=end={},{}", TrimRange::seconds(run_up + t.length_seconds()), filters);
        }
        args.push("-vf".into());
        args.push(filters);

        add_video_encoder(&mut args, settings, encoder, &plan, cpu_threads);

        if remove_audio {
            args.push("-an".into());
        } else {
            let audio_cap = if plan.is_active {
                plan.audio_kbps
            } else {
                settings.audio_kbps
            };
            add_audio(&mut args, &audio_tracks, audio_cap, trim.is_some());
        }

        if !subtitles.is_empty() {
            args.push("-c:s".into());
            args.push("mov_text".into());
        }

        args.extend([
            "-movflags".into(),
            "+faststart".into(),
            "-max_muxing_queue_size".into(),
            "4096".into(),
        ]);
        args.extend(ProcessArgs::split(&settings.extra_args));
        args.extend(["-f".into(), "mp4".into(), output.to_string()]);
        Ok(args)
    }

    pub fn output_size(width: i32, height: i32, max_short_side: i32) -> (i32, i32) {
        let short_side = width.min(height);
        if max_short_side > 0 && short_side > max_short_side {
            let factor = max_short_side as f64 / short_side as f64;
            return (
                nearest_even(width as f64 * factor),
                nearest_even(height as f64 * factor),
            );
        }
        (width & !1, height & !1)
    }
}

fn nearest_even(value: f64) -> i32 {
    (value / 2.0).round_ties_even() as i32 * 2
}

fn build_filters(
    video: &VideoStreamInfo,
    crop_filter: Option<&str>,
    max_short_side: i32,
    max_fps: i32,
    tone_map: bool,
    ten_bit: bool,
    encoder: EncoderKind,
) -> String {
    let mut filters: Vec<String> = Vec::new();
    if video.is_interlaced() {
        filters.push("bwdif=mode=send_frame:parity=auto:deint=all".into());
    }
    if let Some(c) = crop_filter {
        filters.push(c.into());
    }
    if max_fps > 0 && video.fps > max_fps as f64 + 0.5 {
        filters.push(format!("fps={max_fps}"));
    }
    if tone_map {
        filters.push(CommandBuilder::TONE_MAP_TO_SDR.into());
    }

    let dw = video.display_width();
    let dh = video.display_height();
    let (width, height) = CommandBuilder::output_size(dw, dh, max_short_side);
    let shrinks = max_short_side > 0 && dw.min(dh) > max_short_side;
    let convert_range = video.is_full_range() && !tone_map;

    if shrinks {
        filters.push(format!(
            "scale={width}:{height}:flags=lanczos{}",
            if convert_range { ":out_range=tv" } else { "" }
        ));
    } else {
        if width != dw || height != dh {
            filters.push(format!("crop={width}:{height}:0:0"));
        }
        if convert_range {
            filters.push("scale=out_range=tv".into());
        }
    }

    match encoder {
        EncoderKind::Vaapi => {
            filters.push(format!("format={},hwupload", if ten_bit { "p010" } else { "nv12" }));
        }
        EncoderKind::Nvenc => {
            filters.push(format!("format={}", if ten_bit { "p010le" } else { "yuv420p" }));
        }
        EncoderKind::Cpu => {
            filters.push(format!(
                "format={}",
                if ten_bit { "yuv420p10le" } else { "yuv420p" }
            ));
        }
    }
    filters.join(",")
}

fn add_video_encoder(
    args: &mut Vec<String>,
    settings: &LevelSettings,
    encoder: EncoderKind,
    plan: &TargetPlan,
    cpu_threads: usize,
) {
    match encoder {
        EncoderKind::Nvenc => add_nvenc(args, settings, plan),
        EncoderKind::Vaapi => add_vaapi(args, settings, plan),
        EncoderKind::Cpu => add_cpu_encoder(args, settings, plan, cpu_threads),
    }
    if settings.codec == VideoCodec::Hevc {
        args.push("-tag:v".into());
        args.push("hvc1".into());
    }
}

fn add_vaapi(args: &mut Vec<String>, settings: &LevelSettings, plan: &TargetPlan) {
    let name = match settings.codec {
        VideoCodec::H264 => "h264_vaapi",
        VideoCodec::Hevc => "hevc_vaapi",
        VideoCodec::Av1 => "av1_vaapi",
    };
    args.push("-c:v".into());
    args.push(name.into());
    if plan.is_active {
        args.extend(["-rc_mode".into(), "VBR".into()]);
        add_bitrate(args, plan.video_kbps);
    } else {
        let qp = Presets::vaapi_qp(settings.codec, settings.quality);
        args.extend(["-rc_mode".into(), "CQP".into(), "-qp".into(), qp.to_string()]);
    }
}

fn add_nvenc(args: &mut Vec<String>, settings: &LevelSettings, plan: &TargetPlan) {
    let name = match settings.codec {
        VideoCodec::H264 => "h264_nvenc",
        VideoCodec::Hevc => "hevc_nvenc",
        VideoCodec::Av1 => "av1_nvenc",
    };
    args.extend([
        "-c:v".into(),
        name.into(),
        "-preset".into(),
        "p5".into(),
        "-tune".into(),
        "hq".into(),
        "-rc".into(),
        "vbr".into(),
    ]);
    if plan.is_active {
        add_bitrate(args, plan.video_kbps);
        args.extend(["-multipass".into(), "fullres".into()]);
    } else {
        args.extend([
            "-cq".into(),
            settings.quality.to_string(),
            "-b:v".into(),
            "0".into(),
        ]);
    }
    args.extend([
        "-rc-lookahead".into(),
        "32".into(),
        "-spatial-aq".into(),
        "1".into(),
        "-temporal-aq".into(),
        "1".into(),
        "-bf".into(),
        "3".into(),
        "-b_ref_mode".into(),
        "middle".into(),
    ]);
    if settings.codec != VideoCodec::H264 {
        args.extend(["-split_encode_mode".into(), "2".into()]);
    }
}

fn add_cpu_encoder(
    args: &mut Vec<String>,
    settings: &LevelSettings,
    plan: &TargetPlan,
    threads: usize,
) {
    let count = threads.to_string();
    match settings.codec {
        VideoCodec::H264 => {
            args.extend([
                "-c:v".into(),
                "libx264".into(),
                "-preset".into(),
                "medium".into(),
                "-threads".into(),
                count,
            ]);
        }
        VideoCodec::Hevc => {
            args.extend([
                "-c:v".into(),
                "libx265".into(),
                "-preset".into(),
                "medium".into(),
                "-x265-params".into(),
                format!("log-level=error:pools={count}"),
            ]);
        }
        VideoCodec::Av1 => {
            args.extend([
                "-c:v".into(),
                "libsvtav1".into(),
                "-preset".into(),
                "6".into(),
                "-svtav1-params".into(),
                format!("lp={count}"),
            ]);
        }
    }
    if plan.is_active {
        if settings.codec == VideoCodec::Av1 {
            args.extend(["-b:v".into(), kbps(plan.video_kbps)]);
        } else {
            add_bitrate(args, plan.video_kbps);
        }
    } else {
        args.extend([
            "-crf".into(),
            Presets::cpu_crf(settings.codec, settings.quality).to_string(),
        ]);
    }
}

fn add_bitrate(args: &mut Vec<String>, video_kbps: i32) {
    args.extend([
        "-b:v".into(),
        kbps(video_kbps),
        "-maxrate".into(),
        kbps(video_kbps * 3 / 2),
        "-bufsize".into(),
        kbps(video_kbps * 2),
    ]);
}

fn add_audio(
    args: &mut Vec<String>,
    tracks: &[&AudioStreamInfo],
    stereo_kbps: i32,
    must_encode: bool,
) {
    for (i, track) in tracks.iter().enumerate() {
        let bitrate = if stereo_kbps == LevelSettings::AUDIO_KEEP {
            keep_bitrate(track, must_encode)
        } else {
            capped_bitrate(track, stereo_kbps, must_encode)
        };
        match bitrate {
            None => {
                args.push(format!("-c:a:{i}"));
                args.push("copy".into());
            }
            Some(b) => {
                args.push(format!("-c:a:{i}"));
                args.push("aac".into());
                args.push(format!("-b:a:{i}"));
                args.push(kbps(b));
            }
        }
    }
}

fn keep_bitrate(track: &AudioStreamInfo, must_encode: bool) -> Option<i32> {
    let generous = for_channels(CommandBuilder::KEEP_FALLBACK_KBPS, track.channels);
    if !CommandBuilder::COPY_WHEN_KEEPING.contains(&track.codec.as_deref().unwrap_or("")) {
        return Some(generous);
    }
    if !must_encode {
        return None;
    }
    Some(generous.max((track.bitrate_bps / 1000) as i32))
}

fn capped_bitrate(track: &AudioStreamInfo, stereo_kbps: i32, must_encode: bool) -> Option<i32> {
    let cap = for_channels(stereo_kbps, track.channels);
    let source_kbps = (track.bitrate_bps / 1000) as i32;
    let could_copy = CommandBuilder::COPY_WITHIN_CAP.contains(&track.codec.as_deref().unwrap_or(""))
        && source_kbps > 0
        && (source_kbps as f64) <= (cap as f64) * CommandBuilder::COPY_TOLERANCE;
    if could_copy {
        return if must_encode { Some(cap) } else { None };
    }
    Some(if source_kbps > 0 { cap.min(source_kbps) } else { cap })
}

fn for_channels(stereo_kbps: i32, channels: i32) -> i32 {
    if channels > 2 {
        stereo_kbps * channels / 2
    } else {
        stereo_kbps
    }
}

fn kbps(value: i32) -> String {
    format!("{value}k")
}

#[derive(Default)]
struct TargetPlan {
    is_active: bool,
    video_kbps: i32,
    audio_kbps: i32,
    max_short_side: i32,
    max_fps: i32,
}

impl TargetPlan {
    const SAFETY_MARGIN: f64 = 0.95;
    const MAX_AUDIO_SHARE: f64 = 0.2;
    const MIN_AUDIO_KBPS: i32 = 32;
    const MIN_VIDEO_KBPS: i32 = 30;
    const SHORT_SIDE_STEPS: &'static [i32] = &[1080, 720, 540, 480, 360, 240];

    fn compute(
        media: &MediaInfo,
        settings: &LevelSettings,
        scale: f64,
        length_seconds: f64,
    ) -> Result<Self, CompressionError> {
        if settings.target_size_mb <= 0 {
            return Ok(Self::default());
        }
        let video = media.video.as_ref().unwrap();
        let seconds = length_seconds.max(1.0);
        let total_kbps = settings.target_size_mb as f64 * 8000.0 / seconds * Self::SAFETY_MARGIN * scale;

        let has_audio = !media.audio.is_empty() && settings.audio_kbps != LevelSettings::AUDIO_REMOVE;
        let wanted_audio = if settings.audio_kbps == LevelSettings::AUDIO_KEEP {
            128
        } else {
            settings.audio_kbps
        };
        let audio_kbps = if has_audio {
            wanted_audio.min(Self::MIN_AUDIO_KBPS.max((total_kbps * Self::MAX_AUDIO_SHARE) as i32))
        } else {
            0
        };

        let video_kbps = (total_kbps - audio_kbps as f64).round_ties_even() as i32;
        if video_kbps < Self::MIN_VIDEO_KBPS {
            return Err(CompressionError::new(format!(
                "This video is too long to fit in {} MB. Try a larger size.",
                settings.target_size_mb
            )));
        }

        let mut plan = TargetPlan {
            is_active: true,
            video_kbps,
            audio_kbps: if settings.audio_kbps == LevelSettings::AUDIO_REMOVE {
                LevelSettings::AUDIO_REMOVE
            } else {
                audio_kbps
            },
            max_short_side: settings.max_short_side,
            max_fps: settings.max_fps,
        };
        plan.fit_picture_to_bitrate(video, Self::min_bits_per_pixel(settings.codec));
        Ok(plan)
    }

    fn fit_picture_to_bitrate(&mut self, video: &VideoStreamInfo, min_bpp: f64) {
        let mut fps = if self.max_fps > 0 {
            video.fps.min(self.max_fps as f64)
        } else {
            video.fps
        };
        if fps <= 0.0 {
            fps = 30.0;
        }
        if fps > 30.5 && self.bits_per_pixel(video, self.max_short_side, fps) < min_bpp {
            fps = 30.0;
            self.max_fps = 30;
        }
        if self.bits_per_pixel(video, self.max_short_side, fps) >= min_bpp {
            return;
        }
        let source_short = video.display_width().min(video.display_height());
        let current = if self.max_short_side > 0 {
            self.max_short_side.min(source_short)
        } else {
            source_short
        };
        for &step in Self::SHORT_SIDE_STEPS {
            if step < current {
                self.max_short_side = step;
                if self.bits_per_pixel(video, step, fps) >= min_bpp {
                    return;
                }
            }
        }
    }

    fn bits_per_pixel(&self, video: &VideoStreamInfo, max_short_side: i32, fps: f64) -> f64 {
        let (w, h) = CommandBuilder::output_size(video.display_width(), video.display_height(), max_short_side);
        self.video_kbps as f64 * 1000.0 / (w as f64 * h as f64 * fps)
    }

    fn min_bits_per_pixel(codec: VideoCodec) -> f64 {
        match codec {
            VideoCodec::H264 => 0.04,
            VideoCodec::Hevc => 0.025,
            VideoCodec::Av1 => 0.02,
        }
    }
}
