use crate::core::child_process_guard::{attach_pid, configure_child, detach_pid, kill_pid, CancelToken};
use crate::core::command_builder::CommandBuilder;
use crate::core::ffmpeg_locator::FFmpegTools;
use crate::core::media_info::MediaInfo;
use crate::core::trim_crop::{Seeking, TrimRange};
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

#[derive(Debug)]
pub struct FrameGrabTimeout;

#[derive(Clone)]
pub struct FrameGrabber {
    ffmpeg: String,
    ffprobe: String,
    input: String,
    media: MediaInfo,
    stream_index: i32,
    tone_map: Arc<AtomicBool>,
    lean: Arc<AtomicBool>,
    quick_works: Arc<AtomicBool>,
    pub time_limit: Duration,
}

impl FrameGrabber {
    const FIRST_REACH: f64 = 2.0;
    const REACH_GROWTH: f64 = 5.0;
    const HAIR: f64 = 0.0000005;

    pub fn new(tools: &FFmpegTools, input: &str, media: MediaInfo) -> Self {
        let stream_index = media.video.as_ref().map(|v| v.index).unwrap_or(0);
        let is_hdr = media.video.as_ref().is_some_and(|v| v.is_hdr());
        Self {
            ffmpeg: tools.ffmpeg.clone(),
            ffprobe: tools.ffprobe.clone(),
            input: input.to_string(),
            media,
            stream_index,
            tone_map: Arc::new(AtomicBool::new(is_hdr)),
            lean: Arc::new(AtomicBool::new(true)),
            quick_works: Arc::new(AtomicBool::new(true)),
            time_limit: Duration::from_secs(30),
        }
    }

    pub fn tone_maps(&self) -> bool {
        self.tone_map.load(Ordering::Relaxed)
    }

    pub fn grab(
        &self,
        seconds: f64,
        height: i32,
        mut exact: bool,
        cancel: &CancelToken,
    ) -> Result<Option<Vec<u8>>, FrameGrabTimeout> {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        if !self.quick_works.load(Ordering::Relaxed) {
            exact = true;
        }
        loop {
            let tone_map = self.tone_map.load(Ordering::Relaxed);
            let lean = self.lean.load(Ordering::Relaxed);
            let run_up = Seeking::run_up(Some(&self.media), seconds);
            let args = Self::build_args(
                &self.input,
                self.stream_index,
                seconds,
                height,
                exact,
                tone_map,
                lean,
                run_up,
            );
            let (data, worked) = self.run_raw(&self.ffmpeg, &args, cancel)?;
            if worked {
                return Ok(if data.is_empty() { None } else { Some(data) });
            }
            if !exact {
                self.quick_works.store(false, Ordering::Relaxed);
                exact = true;
            } else if tone_map {
                self.tone_map.store(false, Ordering::Relaxed);
            } else if lean {
                self.lean.store(false, Ordering::Relaxed);
            } else {
                return Ok(None);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn build_args(
        input: &str,
        stream_index: i32,
        raw_seconds: f64,
        height: i32,
        exact: bool,
        tone_map: bool,
        lean: bool,
        raw_run_up: f64,
    ) -> Vec<String> {
        let mut args: Vec<String> = vec!["-hide_banner", "-nostdin", "-loglevel", "error"]
            .into_iter()
            .map(String::from)
            .collect();
        let seconds = raw_seconds.max(0.0);
        let run_up = if exact { raw_run_up } else { 0.0 };

        if lean {
            args.extend(["-probesize".into(), "2M".into(), "-analyzeduration".into(), "200000".into()]);
        }
        if !exact {
            args.extend(["-skip_frame".into(), "nokey".into(), "-noaccurate_seek".into()]);
        }
        args.extend(["-ss".into(), TrimRange::seconds(seconds - run_up), "-i".into(), input.to_string()]);
        if run_up > 0.0 {
            args.extend(["-ss".into(), TrimRange::seconds(run_up)]);
        }
        args.extend(["-map".into(), format!("0:{stream_index}"), "-an".into(), "-sn".into(), "-dn".into()]);
        if !exact {
            args.extend(["-fps_mode".into(), "passthrough".into()]);
        }
        let filters = format!(
            "scale='max(2,round(oh*dar/2)*2)':'min({height},ih)',setsar=1{},format=bgr24",
            if tone_map {
                format!(",{}", CommandBuilder::TONE_MAP_TO_SDR)
            } else {
                String::new()
            }
        );
        args.extend([
            "-frames:v".into(),
            "1".into(),
            "-vf".into(),
            filters,
            "-f".into(),
            "image2pipe".into(),
            "-c:v".into(),
            "bmp".into(),
            "-".into(),
        ]);
        args
    }

    pub fn last_frame_before(&self, seconds: f64, cancel: &CancelToken) -> Option<f64> {
        if cancel.is_cancelled() || seconds <= 0.0 {
            return None;
        }
        let file_start = self.media.start_seconds;
        let mut reach = Self::FIRST_REACH;

        loop {
            let from = (seconds - reach).max(0.0);
            let args = vec![
                "-v".into(),
                "error".into(),
                "-select_streams".into(),
                self.stream_index.to_string(),
                "-read_intervals".into(),
                format!("{}%{}", clock(from + file_start), clock(seconds + file_start)),
                "-show_entries".into(),
                "packet=pts_time".into(),
                "-of".into(),
                "csv=p=0".into(),
                "-i".into(),
                self.input.clone(),
            ];
            let Ok((data, true)) = self.run_raw(&self.ffprobe, &args, cancel) else {
                return None;
            };
            let listed = String::from_utf8_lossy(&data);
            let mut last: Option<f64> = None;
            for line in listed.lines() {
                let first = line.split(',').next().unwrap_or("").trim();
                let Ok(on_file_clock) = first.parse::<f64>() else {
                    continue;
                };
                let time = on_file_clock - file_start;
                if time < seconds - Self::HAIR && last.map_or(true, |l| time > l) {
                    last = Some(time);
                }
            }
            if let Some(l) = last {
                return Some(((l * 1000.0 + 0.001).floor() / 1000.0).max(0.0));
            }
            if from <= 0.0 {
                return None;
            }
            reach *= Self::REACH_GROWTH;
        }
    }

    fn run_raw(&self, program: &str, args: &[String], cancel: &CancelToken) -> Result<(Vec<u8>, bool), FrameGrabTimeout> {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        configure_child(&mut cmd, false);

        let Ok(mut child) = cmd.spawn() else {
            return Ok((Vec::new(), false));
        };
        let pid = child.id();
        attach_pid(pid);
        cancel.on_cancel(move || kill_pid(pid));

        let finished = Arc::new(AtomicBool::new(false));
        let timed_out = Arc::new(AtomicBool::new(false));
        let f_clone = Arc::clone(&finished);
        let t_clone = Arc::clone(&timed_out);
        let limit = self.time_limit;
        thread::spawn(move || {
            thread::sleep(limit);
            if !f_clone.load(Ordering::SeqCst) {
                t_clone.store(true, Ordering::SeqCst);
                kill_pid(pid);
            }
        });

        let mut data = Vec::new();
        if let Some(mut out) = child.stdout.take() {
            let _ = out.read_to_end(&mut data);
        }
        let status = child.wait().ok();
        finished.store(true, Ordering::SeqCst);
        detach_pid(pid);

        if cancel.is_cancelled() {
            return Ok((Vec::new(), false));
        }
        if timed_out.load(Ordering::SeqCst) {
            return Err(FrameGrabTimeout);
        }
        Ok((data, status.is_some_and(|s| s.success())))
    }
}

/// Decodes an uncompressed 24-bit or 32-bit BMP (as written by ffmpeg `-c:v bmp`) into top-down BGRA (`bgr0`) bytes.
pub fn decode_bmp_to_bgra(bytes: &[u8]) -> Option<(i32, i32, Vec<u8>)> {
    if bytes.len() < 54 || &bytes[0..2] != b"BM" {
        return None;
    }
    let offset = u32::from_le_bytes(bytes[10..14].try_into().ok()?) as usize;
    let width = i32::from_le_bytes(bytes[18..22].try_into().ok()?);
    let raw_height = i32::from_le_bytes(bytes[22..26].try_into().ok()?);
    let bpp = u16::from_le_bytes(bytes[28..30].try_into().ok()?);
    if width <= 0 || raw_height == 0 || (bpp != 24 && bpp != 32) {
        return None;
    }
    let height = raw_height.abs();
    let top_down = raw_height < 0;
    let src_bpp = (bpp / 8) as usize;
    let src_stride = (width as usize * src_bpp + 3) & !3;
    if offset + src_stride * height as usize > bytes.len() {
        return None;
    }

    let mut out = vec![255u8; width as usize * height as usize * 4];
    for y in 0..height as usize {
        let src_y = if top_down { y } else { height as usize - 1 - y };
        let src_row = &bytes[offset + src_y * src_stride..];
        let dst_row = &mut out[y * width as usize * 4..];
        for x in 0..width as usize {
            dst_row[x * 4] = src_row[x * src_bpp];
            dst_row[x * 4 + 1] = src_row[x * src_bpp + 1];
            dst_row[x * 4 + 2] = src_row[x * src_bpp + 2];
            dst_row[x * 4 + 3] = 255;
        }
    }
    Some((width, height, out))
}

fn clock(seconds: f64) -> String {
    let s = format!("{seconds:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}
