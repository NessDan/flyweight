use crate::core::child_process_guard::{attach_pid, configure_child, detach_pid, kill_pid, CancelToken};
use crate::core::command_builder::CommandBuilder;
use crate::core::ffmpeg_locator::FFmpegTools;
use crate::core::formatting::{OutputNamer, ProgressParser};
use crate::core::media_info::MediaInfo;
use crate::core::models::{CompressionError, EncoderChoice, EncoderKind, LevelSettings, Presets};
use crate::core::trim_crop::{CropArea, TrimRange};
use std::collections::VecDeque;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobOutcome {
    Done,
    AlreadySmall,
    Canceled,
    Failed,
}

#[derive(Debug, Clone)]
pub struct CompressionResult {
    pub outcome: JobOutcome,
    pub output_path: Option<String>,
    pub input_bytes: i64,
    pub output_bytes: i64,
    pub message: Option<String>,
    pub details: Option<String>,
    pub encoder_used: Option<EncoderKind>,
    pub kept_seconds: Option<f64>,
    pub cropped: bool,
}

impl CompressionResult {
    pub fn failed(message: impl Into<String>, details: Option<String>) -> Self {
        Self {
            outcome: JobOutcome::Failed,
            output_path: None,
            input_bytes: 0,
            output_bytes: 0,
            message: Some(message.into()),
            details,
            encoder_used: None,
            kept_seconds: None,
            cropped: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CompressionProgress {
    pub percent: f64,
    pub remaining: Option<f64>,
    pub note: Option<String>,
}

#[derive(Clone)]
pub struct Compressor {
    tools: FFmpegTools,
    cpu_threads: usize,
}

impl Compressor {
    const ERROR_LINES_KEPT: usize = 20;
    const OVERSHOOT_RETRY_MARGIN: f64 = 0.97;
    const WORTHWHILE_RATIO: f64 = 0.9;
    const TRY_HARDER_STEP: i32 = 4;

    pub fn new(tools: FFmpegTools) -> Self {
        let threads = thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
        Self {
            tools,
            cpu_threads: threads,
        }
    }

    pub fn should_try_harder(settings: &LevelSettings, input_bytes: i64, output_bytes: i64) -> bool {
        settings.target_size_mb <= 0
            && Presets::is_preset_quality(settings.codec, settings.quality)
            && output_bytes as f64 >= input_bytes as f64 * Self::WORTHWHILE_RATIO
    }

    pub fn share_of(input_bytes: i64, kept_seconds: f64, duration_seconds: f64) -> i64 {
        if duration_seconds <= 0.0 || kept_seconds >= duration_seconds {
            return input_bytes;
        }
        (input_bytes as f64 * kept_seconds / duration_seconds).round_ties_even() as i64
    }

    pub fn probe_video(&self, input: &str) -> Result<MediaInfo, CompressionError> {
        if !Path::new(input).exists() {
            return Err(CompressionError::new("This file no longer exists."));
        }
        let media = self.probe(input)?;
        if media.video.is_none() {
            return Err(CompressionError::new("This file doesn't contain a video."));
        }
        Ok(media)
    }

    pub fn probe(&self, input: &str) -> Result<MediaInfo, CompressionError> {
        let mut out = String::new();
        let (code, errors) = run_process(
            &self.tools.ffprobe,
            &["-v", "error", "-show_streams", "-show_format", "-of", "json", "-i", input],
            |line| {
                out.push_str(line);
                out.push('\n');
            },
            &CancelToken::new(),
            false,
        )?;
        if code != 0 {
            return Err(CompressionError::with_details("This file couldn't be read as a video.", errors));
        }
        MediaInfo::parse(&out)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn run<F: Fn(CompressionProgress)>(
        &self,
        input: &str,
        settings: &LevelSettings,
        output_folder: Option<&str>,
        progress: F,
        cancel: &CancelToken,
        trim: Option<TrimRange>,
        crop: Option<CropArea>,
    ) -> CompressionResult {
        let mut part: Option<std::path::PathBuf> = None;
        let input_bytes = fs::metadata(input).map(|m| m.len() as i64).unwrap_or(0);

        let res = (|| -> Result<CompressionResult, RunError> {
            if cancel.is_cancelled() {
                return Err(RunError::Canceled);
            }
            let media = self.probe_video(input).map_err(RunError::Compression)?;
            let active_trim = match trim {
                Some(t) => match t.clamp_to(media.duration_seconds) {
                    Some(clamped) => Some(clamped),
                    None => {
                        return Err(RunError::Compression(CompressionError::new(
                            "The part to keep is past the end of this video.",
                        )))
                    }
                },
                None => None,
            };

            let video = media.video.as_ref().unwrap();
            let width = video.display_width();
            let height = video.display_height();
            let active_crop = crop.filter(|c| c.in_frame(width, height).is_some());
            let edited = active_trim.is_some() || active_crop.is_some();

            let mut comparable_bytes = match active_trim {
                None => input_bytes,
                Some(t) => self.kept_bytes(input, &media, &t, input_bytes, cancel)?,
            };
            if let Some(c) = active_crop {
                comparable_bytes =
                    (comparable_bytes as f64 * c.share_of(width, height)).round_ties_even() as i64;
            }

            let target_bytes = settings.target_size_mb as i64 * 1_000_000;
            if !edited && target_bytes > 0 && input_bytes <= target_bytes {
                return Ok(CompressionResult {
                    outcome: JobOutcome::AlreadySmall,
                    output_path: None,
                    input_bytes,
                    output_bytes: 0,
                    message: Some(format!(
                        "Already under {} MB, so the original was left as is",
                        settings.target_size_mb
                    )),
                    details: None,
                    encoder_used: None,
                    kept_seconds: None,
                    cropped: false,
                });
            }

            if let Some(folder) = output_folder {
                if !folder.is_empty() {
                    fs::create_dir_all(folder).map_err(RunError::Io)?;
                }
            }
            let suffix = if active_trim.is_some() {
                OutputNamer::TRIMMED_SUFFIX
            } else if active_crop.is_some() {
                OutputNamer::CROPPED_SUFFIX
            } else {
                OutputNamer::SUFFIX
            };
            let output = OutputNamer::suggest(Path::new(input), output_folder, |p| p.exists(), suffix);
            let part_path = OutputNamer::part_path(&output);
            part = Some(part_path.clone());
            let part_str = part_path.to_string_lossy().into_owned();

            let limit_is_loose = edited && target_bytes > 0 && comparable_bytes <= target_bytes;
            let mut first_try = settings.clone();
            if limit_is_loose {
                first_try.target_size_mb = 0;
            }

            let encoder = self.encode_with_fallback(
                input,
                &part_str,
                &media,
                &first_try,
                active_trim.as_ref(),
                active_crop.as_ref(),
                &progress,
                cancel,
            )?;
            let mut output_bytes = file_size(&part_path);

            if active_crop.is_none() && Self::should_try_harder(&first_try, comparable_bytes, output_bytes) {
                let mut harder = first_try.clone();
                harder.quality += Self::TRY_HARDER_STEP;
                self.encode(
                    encoder,
                    input,
                    &part_str,
                    &media,
                    &harder,
                    active_trim.as_ref(),
                    active_crop.as_ref(),
                    1.0,
                    &progress,
                    cancel,
                    Some("Already quite compressed, trying harder"),
                )?;
                output_bytes = file_size(&part_path);
            }

            let mut caveat = None;
            if limit_is_loose && output_bytes > target_bytes {
                let note = format!("Getting it under {} MB", settings.target_size_mb);
                self.encode(
                    encoder,
                    input,
                    &part_str,
                    &media,
                    settings,
                    active_trim.as_ref(),
                    active_crop.as_ref(),
                    1.0,
                    &progress,
                    cancel,
                    Some(&note),
                )?;
                output_bytes = file_size(&part_path);
            }
            if target_bytes > 0 && output_bytes > target_bytes {
                let scale = target_bytes as f64 / output_bytes as f64 * Self::OVERSHOOT_RETRY_MARGIN;
                let note = format!("Getting it under {} MB", settings.target_size_mb);
                self.encode(
                    encoder,
                    input,
                    &part_str,
                    &media,
                    settings,
                    active_trim.as_ref(),
                    active_crop.as_ref(),
                    scale,
                    &progress,
                    cancel,
                    Some(&note),
                )?;
                output_bytes = file_size(&part_path);
                if output_bytes > target_bytes {
                    caveat = Some(format!("Couldn't quite get under {} MB", settings.target_size_mb));
                }
            }

            if !edited && output_bytes >= input_bytes {
                let _ = fs::remove_file(&part_path);
                return Ok(CompressionResult {
                    outcome: JobOutcome::AlreadySmall,
                    output_path: None,
                    input_bytes,
                    output_bytes: 0,
                    message: Some("Already well compressed, so the original was left as is".into()),
                    details: None,
                    encoder_used: Some(encoder),
                    kept_seconds: None,
                    cropped: false,
                });
            }

            fs::rename(&part_path, &output).map_err(RunError::Io)?;
            copy_mtime(Path::new(input), &output);

            Ok(CompressionResult {
                outcome: JobOutcome::Done,
                output_path: Some(output.to_string_lossy().into_owned()),
                input_bytes,
                output_bytes,
                message: caveat,
                details: None,
                encoder_used: Some(encoder),
                kept_seconds: active_trim.map(|t| t.length_seconds()),
                cropped: active_crop.is_some(),
            })
        })();

        match res {
            Ok(ok) => ok,
            Err(RunError::Canceled) => {
                if let Some(p) = part {
                    let _ = fs::remove_file(p);
                }
                CompressionResult {
                    outcome: JobOutcome::Canceled,
                    output_path: None,
                    input_bytes,
                    output_bytes: 0,
                    message: None,
                    details: None,
                    encoder_used: None,
                    kept_seconds: None,
                    cropped: false,
                }
            }
            Err(RunError::Compression(err)) => {
                if let Some(p) = part {
                    let _ = fs::remove_file(p);
                }
                CompressionResult {
                    outcome: JobOutcome::Failed,
                    output_path: None,
                    input_bytes,
                    output_bytes: 0,
                    message: Some(err.message),
                    details: err.details,
                    encoder_used: None,
                    kept_seconds: None,
                    cropped: false,
                }
            }
            Err(RunError::Io(err)) => {
                if let Some(p) = part {
                    let _ = fs::remove_file(p);
                }
                CompressionResult {
                    outcome: JobOutcome::Failed,
                    output_path: None,
                    input_bytes,
                    output_bytes: 0,
                    message: Some("Couldn't save the compressed video.".into()),
                    details: Some(err.to_string()),
                    encoder_used: None,
                    kept_seconds: None,
                    cropped: false,
                }
            }
        }
    }

    fn kept_bytes(
        &self,
        input: &str,
        media: &MediaInfo,
        trim: &TrimRange,
        input_bytes: i64,
        cancel: &CancelToken,
    ) -> Result<i64, RunError> {
        let by_length = Self::share_of(input_bytes, trim.length_seconds(), media.duration_seconds);
        let from = trim.start_seconds + media.start_seconds;
        let to = trim.end_seconds + media.start_seconds;
        let total = AtomicI64::new(0);
        let counted = AtomicUsize::new(0);
        let interval = format!("{}%{}", on_file_clock(from), on_file_clock(to + 1.0));
        let args = [
            "-v",
            "error",
            "-read_intervals",
            interval.as_str(),
            "-show_entries",
            "packet=pts_time,dts_time,size",
            "-of",
            "csv=p=0",
            "-i",
            input,
        ];
        match run_process(
            &self.tools.ffprobe,
            &args,
            |line| {
                let mut fields = line.split(',');
                let pts = fields.next().unwrap_or("");
                let dts = fields.next().unwrap_or("");
                let size_str = fields.next().unwrap_or("");
                let Ok(size) = size_str.trim().parse::<i64>() else {
                    return;
                };
                let time = pts
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .or_else(|| dts.trim().parse::<f64>().ok());
                let Some(t) = time else { return };
                if t >= from && t < to {
                    total.fetch_add(size, Ordering::Relaxed);
                    counted.fetch_add(1, Ordering::Relaxed);
                }
            },
            cancel,
            false,
        ) {
            Ok((0, _)) => {
                if cancel.is_cancelled() {
                    return Err(RunError::Canceled);
                }
                if counted.load(Ordering::Relaxed) > 0 {
                    Ok(total.load(Ordering::Relaxed))
                } else {
                    Ok(by_length)
                }
            }
            Ok(_) => Ok(by_length),
            Err(_) => {
                if cancel.is_cancelled() {
                    Err(RunError::Canceled)
                } else {
                    Ok(by_length)
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_with_fallback<F: Fn(CompressionProgress)>(
        &self,
        input: &str,
        part: &str,
        media: &MediaInfo,
        settings: &LevelSettings,
        trim: Option<&TrimRange>,
        crop: Option<&CropArea>,
        progress: &F,
        cancel: &CancelToken,
    ) -> Result<EncoderKind, RunError> {
        if settings.encoder == EncoderChoice::Cpu {
            self.encode(EncoderKind::Cpu, input, part, media, settings, trim, crop, 1.0, progress, cancel, None)?;
            return Ok(EncoderKind::Cpu);
        }

        // Prefer NVENC when NVIDIA driver device exists, else VA-API when DRI render node exists.
        let preferred = if Path::new("/dev/nvidiactl").exists() {
            Some(EncoderKind::Nvenc)
        } else if Path::new("/dev/dri/renderD128").exists() {
            Some(EncoderKind::Vaapi)
        } else {
            None
        };

        if let Some(hw) = preferred {
            match self.encode(hw, input, part, media, settings, trim, crop, 1.0, progress, cancel, None) {
                Ok(()) => return Ok(hw),
                Err(RunError::Compression(err)) if !is_environment_problem(&err) => {
                    let note = "Graphics card unavailable, using the processor";
                    progress(CompressionProgress {
                        percent: 0.0,
                        remaining: None,
                        note: Some(note.into()),
                    });
                    self.encode(
                        EncoderKind::Cpu,
                        input,
                        part,
                        media,
                        settings,
                        trim,
                        crop,
                        1.0,
                        progress,
                        cancel,
                        Some(note),
                    )?;
                    return Ok(EncoderKind::Cpu);
                }
                Err(other) => return Err(other),
            }
        }

        self.encode(EncoderKind::Cpu, input, part, media, settings, trim, crop, 1.0, progress, cancel, None)?;
        Ok(EncoderKind::Cpu)
    }

    #[allow(clippy::too_many_arguments)]
    fn encode<F: Fn(CompressionProgress)>(
        &self,
        encoder: EncoderKind,
        input: &str,
        part: &str,
        media: &MediaInfo,
        settings: &LevelSettings,
        trim: Option<&TrimRange>,
        crop: Option<&CropArea>,
        target_scale: f64,
        progress: &F,
        cancel: &CancelToken,
        note: Option<&str>,
    ) -> Result<(), RunError> {
        let args = CommandBuilder::build(
            input,
            part,
            media,
            settings,
            encoder,
            self.cpu_threads,
            target_scale,
            trim,
            crop,
        )
        .map_err(RunError::Compression)?;
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut parser = ProgressParser::new();
        let seconds = trim.map(|t| t.length_seconds()).unwrap_or(media.duration_seconds);
        let mut last_percent = 0.0_f64;

        let (code, errors) = run_process(
            &self.tools.ffmpeg,
            &arg_refs,
            |line| {
                if let Some(snap) = parser.feed(line) {
                    last_percent = last_percent.max(snap.percent(seconds));
                    progress(CompressionProgress {
                        percent: last_percent,
                        remaining: snap.remaining(seconds),
                        note: note.map(String::from),
                    });
                }
            },
            cancel,
            true,
        )
        .map_err(|e| if cancel.is_cancelled() { RunError::Canceled } else { RunError::Compression(e) })?;

        if cancel.is_cancelled() {
            return Err(RunError::Canceled);
        }
        if code != 0 {
            return Err(RunError::Compression(CompressionError::with_details(
                friendly_message(&errors),
                errors,
            )));
        }
        Ok(())
    }
}

enum RunError {
    Canceled,
    Compression(CompressionError),
    Io(std::io::Error),
}

fn is_environment_problem(err: &CompressionError) -> bool {
    let lower = err.details.as_deref().unwrap_or("").to_ascii_lowercase();
    lower.contains("no space left") || lower.contains("permission denied")
}

fn friendly_message(errors: &str) -> &'static str {
    let lower = errors.to_ascii_lowercase();
    if lower.contains("no space left") {
        return "The disk is full.";
    }
    if lower.contains("permission denied") {
        return "Permission denied when saving to that folder.";
    }
    "Couldn't compress this video."
}

fn on_file_clock(seconds: f64) -> String {
    let s = format!("{seconds:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn file_size(path: &Path) -> i64 {
    fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0)
}

fn copy_mtime(from: &Path, to: &Path) {
    if let Ok(meta) = fs::metadata(from) {
        if let Ok(mtime) = meta.modified() {
            let _ = fs::File::options().write(true).open(to).and_then(|f| f.set_modified(mtime));
        }
    }
}

fn run_process<F: FnMut(&str)>(
    exe: &str,
    args: &[&str],
    mut on_output_line: F,
    cancel: &CancelToken,
    low_priority: bool,
) -> Result<(i32, String), CompressionError> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure_child(&mut cmd, low_priority);

    let mut child = cmd
        .spawn()
        .map_err(|e| CompressionError::with_details("Couldn't start ffmpeg.", e.to_string()))?;
    let pid = child.id();
    attach_pid(pid);
    cancel.on_cancel(move || kill_pid(pid));

    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let tail: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::new()));
    let tail_clone = Arc::clone(&tail);

    let err_thread = thread::spawn(move || {
        let reader = BufReader::new(stderr);
        for line in reader.lines().map_while(Result::ok) {
            if let Ok(mut q) = tail_clone.lock() {
                q.push_back(line);
                if q.len() > Compressor::ERROR_LINES_KEPT {
                    q.pop_front();
                }
            }
        }
    });

    let out_reader = BufReader::new(stdout);
    for line in out_reader.lines().map_while(Result::ok) {
        on_output_line(&line);
    }

    let status = child.wait().ok();
    let _ = err_thread.join();
    detach_pid(pid);

    let errors = tail
        .lock()
        .map(|q| q.iter().cloned().collect::<Vec<_>>().join("\n"))
        .unwrap_or_default();
    let code = status.and_then(|s| s.code()).unwrap_or(-1);
    Ok((code, errors))
}
