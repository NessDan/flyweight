use crate::core::media_info::MediaInfo;
use crate::core::models::CompressionError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CropArea {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl CropArea {
    pub const WHOLE: CropArea = CropArea {
        left: 0.0,
        top: 0.0,
        right: 1.0,
        bottom: 1.0,
    };

    pub fn new(left: f64, top: f64, right: f64, bottom: f64) -> Result<Self, CompressionError> {
        if !is_fraction(left)
            || !is_fraction(top)
            || !is_fraction(right)
            || !is_fraction(bottom)
            || right <= left
            || bottom <= top
        {
            return Err(CompressionError::new("A crop has to be a box inside the picture."));
        }
        Ok(Self {
            left: settle(left),
            top: settle(top),
            right: settle(right),
            bottom: settle(bottom),
        })
    }

    pub fn is_whole(&self) -> bool {
        self.left <= 0.0 && self.top <= 0.0 && self.right >= 1.0 && self.bottom >= 1.0
    }

    pub fn in_frame(&self, width: i32, height: i32) -> Option<PixelRect> {
        if width < 2 || height < 2 {
            return None;
        }
        let mut x = even(self.left * width as f64);
        let mut y = even(self.top * height as f64);
        let w = 2.max(if self.right >= 1.0 {
            even((width - x) as f64)
        } else {
            even((self.right - self.left) * width as f64)
        });
        let h = 2.max(if self.bottom >= 1.0 {
            even((height - y) as f64)
        } else {
            even((self.bottom - self.top) * height as f64)
        });
        x = x.min(even((width - w) as f64));
        y = y.min(even((height - h) as f64));

        if x == 0 && y == 0 && w >= even(width as f64) && h >= even(height as f64) {
            return None;
        }
        Some(PixelRect {
            x,
            y,
            width: w,
            height: h,
        })
    }

    pub fn share_of(&self, width: i32, height: i32) -> f64 {
        if width <= 0 || height <= 0 {
            return 1.0;
        }
        match self.in_frame(width, height) {
            Some(keep) => (keep.width as f64 * keep.height as f64) / (width as f64 * height as f64),
            None => 1.0,
        }
    }
}

fn even(value: f64) -> i32 {
    (value / 2.0 + 1e-6).floor() as i32 * 2
}

fn settle(fraction: f64) -> f64 {
    if fraction < 1e-9 {
        0.0
    } else if fraction > 1.0 - 1e-9 {
        1.0
    } else {
        fraction
    }
}

fn is_fraction(value: f64) -> bool {
    (0.0..=1.0).contains(&value)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrimRange {
    pub start_seconds: f64,
    pub end_seconds: f64,
}

impl TrimRange {
    const SHORTEST_SECONDS: f64 = 0.001;

    pub fn new(start_seconds: f64, end_seconds: f64) -> Result<Self, CompressionError> {
        if !start_seconds.is_finite() || start_seconds < 0.0 || !end_seconds.is_finite() {
            return Err(CompressionError::new("Invalid trim time."));
        }
        let s = round_ms(start_seconds);
        let e = round_ms(end_seconds);
        if e - s < Self::SHORTEST_SECONDS / 2.0 {
            return Err(CompressionError::new("The end has to come after the start."));
        }
        Ok(Self {
            start_seconds: s,
            end_seconds: e,
        })
    }

    pub fn length_seconds(&self) -> f64 {
        round_ms(self.end_seconds - self.start_seconds)
    }

    pub fn clamp_to(&self, duration_seconds: f64) -> Option<Self> {
        if duration_seconds <= 0.0 || self.end_seconds <= duration_seconds {
            return Some(*self);
        }
        let end = round_ms(duration_seconds);
        if end - self.start_seconds < Self::SHORTEST_SECONDS {
            None
        } else {
            Self::new(self.start_seconds, end).ok()
        }
    }

    pub fn seconds(seconds: f64) -> String {
        let rounded = round_ms(seconds);
        let normalized = if rounded == 0.0 { 0.0 } else { rounded };
        let s = format!("{normalized:.3}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        trimmed.to_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrimHandle {
    Start,
    End,
}

#[derive(Debug, Clone)]
pub struct TrimSelection {
    pub duration: f64,
    pub frame_seconds: f64,
    pub min_length: f64,
    pub start: f64,
    pub end: f64,
}

impl TrimSelection {
    const ASSUMED_FPS: f64 = 30.0;
    const SHORTEST_SECONDS: f64 = 0.1;
    const SLACK: f64 = 1e-6;

    pub fn new(duration_seconds: f64, fps: f64) -> Self {
        let duration = round_ms(duration_seconds.max(0.0));
        let frame_seconds = 1.0 / if fps > 0.0 { fps } else { Self::ASSUMED_FPS };
        let min_length = duration.min(round_ms(frame_seconds.max(Self::SHORTEST_SECONDS)));
        Self {
            duration,
            frame_seconds,
            min_length,
            start: 0.0,
            end: duration,
        }
    }

    pub fn length(&self) -> f64 {
        round_ms(self.end - self.start)
    }

    pub fn is_whole_video(&self) -> bool {
        self.start <= 0.0 && self.end >= self.duration
    }

    pub fn get(&self, handle: TrimHandle) -> f64 {
        match handle {
            TrimHandle::Start => self.start,
            TrimHandle::End => self.end,
        }
    }

    pub fn move_handle(&mut self, handle: TrimHandle, seconds: f64) {
        if seconds.is_nan() {
            return;
        }
        match handle {
            TrimHandle::Start => {
                self.start = round_ms(seconds.min(self.end - self.min_length).max(0.0));
            }
            TrimHandle::End => {
                self.end = round_ms(seconds.max(self.start + self.min_length).min(self.duration));
            }
        }
    }

    pub fn nudge(&mut self, handle: TrimHandle, frames: i32) {
        let frame = (self.get(handle) / self.frame_seconds - Self::SLACK).ceil() + frames as f64;
        self.move_handle(handle, just_before(frame * self.frame_seconds));
    }

    pub fn move_onto(&mut self, handle: TrimHandle, seconds: f64) {
        match handle {
            TrimHandle::Start => self.move_handle(handle, just_before(seconds)),
            TrimHandle::End => {
                let target = ((seconds / self.frame_seconds - Self::SLACK).ceil() + 1.0) * self.frame_seconds;
                self.move_handle(handle, just_before(target));
            }
        }
    }

    pub fn frame_shown(&self, seconds: f64, pictures_per_second: f64) -> f64 {
        let next = next_picture(seconds, pictures_per_second);
        just_before(((next / self.frame_seconds - Self::SLACK).ceil() - 1.0) * self.frame_seconds)
    }

    pub fn move_onto_shown(&mut self, handle: TrimHandle, seconds: f64, pictures_per_second: f64) {
        let target = match handle {
            TrimHandle::Start => self.frame_shown(seconds, pictures_per_second),
            TrimHandle::End => just_before(next_picture(seconds, pictures_per_second)),
        };
        self.move_handle(handle, target);
    }

    pub fn preview_time(&self, handle: TrimHandle) -> f64 {
        match handle {
            TrimHandle::Start => self.start,
            TrimHandle::End => just_before(self.end - self.frame_seconds).max(0.0),
        }
    }

    pub fn to_range(&self, file_seconds: f64) -> Option<TrimRange> {
        if self.is_whole_video() {
            return None;
        }
        let target_end = if self.end >= self.duration {
            self.end.max(file_seconds)
        } else {
            self.end
        };
        TrimRange::new(self.start, target_end).ok()
    }
}

fn next_picture(seconds: f64, pictures_per_second: f64) -> f64 {
    seconds + 0.5 / pictures_per_second
}

fn just_before(seconds: f64) -> f64 {
    (seconds * 1000.0 + TrimSelection::SLACK).floor() / 1000.0
}

fn round_ms(seconds: f64) -> f64 {
    (seconds * 1000.0).round() / 1000.0
}

pub struct Seeking;

impl Seeking {
    pub const LONGEST_RUN_UP: f64 = 10.0;

    pub fn run_up(media: Option<&MediaInfo>, seconds: f64) -> f64 {
        if media.is_some_and(|m| m.has_keyframe_index()) {
            0.0
        } else {
            seconds.min(Self::LONGEST_RUN_UP).max(0.0)
        }
    }
}
