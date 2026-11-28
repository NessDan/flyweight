use crate::core::trim_crop::CropArea;
use gtk4::cairo;

#[derive(Debug, Clone, Copy, Default)]
pub struct RectF {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl RectF {
    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
    pub fn right(&self) -> f64 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }
    pub fn contains(&self, px: f64, py: f64) -> bool {
        px >= self.x && px <= self.right() && py >= self.y && py <= self.bottom()
    }
}

/// Interactive four-corner crop geometry + Cairo renderer matching Windows CropBox.cs.
pub struct CropBoxState {
    pub area: CropArea,
    pub aspect: f64,
    pub video_width: i32,
    pub video_height: i32,
    pub zoom: f64,
    pub zoomed_at: (f64, f64),

    holds_left: bool,
    holds_top: bool,
    holds_right: bool,
    holds_bottom: bool,
    holds_box: bool,
    grip: (f64, f64),
    pub still_at: (f64, f64),
}

impl CropBoxState {
    pub const LEAST_SIDE: f64 = 32.0;
    const LEAST_PIXELS_ACROSS: i32 = 160;
    const LEAST_PIXELS_DOWN: i32 = 80;
    const CORNER_REACH: f64 = 14.0;
    const SNAP_REACH: f64 = 6.0;
    const ARM: f64 = 16.0;
    const THICKNESS: f64 = 3.0;
    pub const NEARER: f64 = 4.0;
    pub const STILL_MS: u64 = 500;
    pub const DRIFT: f64 = 3.0;

    pub fn new(aspect: f64, video_width: i32, video_height: i32) -> Self {
        Self {
            area: CropArea::WHOLE,
            aspect: if aspect > 0.0 { aspect } else { 16.0 / 9.0 },
            video_width,
            video_height,
            zoom: 1.0,
            zoomed_at: (0.0, 0.0),
            holds_left: false,
            holds_top: false,
            holds_right: false,
            holds_bottom: false,
            holds_box: false,
            grip: (0.0, 0.0),
            still_at: (0.0, 0.0),
        }
    }

    pub fn is_holding(&self) -> bool {
        self.holds_left || self.holds_top || self.holds_right || self.holds_bottom || self.holds_box
    }

    pub fn holds_corner(&self) -> bool {
        self.holds_left || self.holds_right
    }

    pub fn picture_rect(&self, width: f64, height: f64) -> RectF {
        if width <= 0.0 || height <= 0.0 {
            return RectF::default();
        }
        if width / height > self.aspect {
            let across = height * self.aspect;
            RectF {
                x: (width - across) / 2.0,
                y: 0.0,
                w: across,
                h: height,
            }
        } else {
            let down = width / self.aspect;
            RectF {
                x: 0.0,
                y: (height - down) / 2.0,
                w: width,
                h: down,
            }
        }
    }

    pub fn box_rect(&self, width: f64, height: f64) -> RectF {
        let pic = self.picture_rect(width, height);
        if pic.is_empty() {
            return RectF::default();
        }
        RectF {
            x: pic.x + self.area.left * pic.w,
            y: pic.y + self.area.top * pic.h,
            w: (self.area.right - self.area.left) * pic.w,
            h: (self.area.bottom - self.area.top) * pic.h,
        }
    }

    /// Returns true if a corner hold started (so caller should arm the 0.5s zoom timer).
    pub fn press(&mut self, px: f64, py: f64, width: f64, height: f64) -> bool {
        let b = self.box_rect(width, height);
        if b.is_empty() {
            return false;
        }
        let corner = corner_near(&b, px, py);
        if corner >= 0 {
            self.holds_left = corner == 0 || corner == 2;
            self.holds_right = !self.holds_left;
            self.holds_top = corner < 2;
            self.holds_bottom = !self.holds_top;
            self.holds_box = false;
            self.still_at = (px, py);
            true
        } else if !self.area.is_whole() && b.contains(px, py) {
            self.holds_left = false;
            self.holds_top = false;
            self.holds_right = false;
            self.holds_bottom = false;
            self.holds_box = true;
            self.grip = (px - b.x, py - b.y);
            false
        } else {
            false
        }
    }

    /// Returns (changed, restart_still_timer).
    pub fn move_to(&mut self, px: f64, py: f64, width: f64, height: f64) -> (bool, bool) {
        if !self.is_holding() {
            return (false, false);
        }
        let mut restart_still = false;
        if self.holds_corner() && self.zoom == 1.0 {
            let d = ((px - self.still_at.0).powi(2) + (py - self.still_at.1).powi(2)).sqrt();
            if d > Self::DRIFT {
                self.still_at = (px, py);
                restart_still = true;
            }
        }

        // Convert screen pointer into unzoomed coordinates when zoomed in.
        let (ux, uy) = if self.zoom > 1.0 {
            (
                self.zoomed_at.0 + (px - self.zoomed_at.0) / self.zoom,
                self.zoomed_at.1 + (py - self.zoomed_at.1) / self.zoom,
            )
        } else {
            (px, py)
        };

        let pic = self.picture_rect(width, height);
        if pic.is_empty() {
            return (false, restart_still);
        }
        let x = (ux - pic.x) / pic.w;
        let y = (uy - pic.y) / pic.h;
        let snap_across = Self::SNAP_REACH / self.zoom / pic.w;
        let snap_down = Self::SNAP_REACH / self.zoom / pic.h;
        let (mut left, mut top, mut right, mut bottom) =
            (self.area.left, self.area.top, self.area.right, self.area.bottom);

        if self.holds_box {
            (left, right) = place(x - self.grip.0 / pic.w, right - left, snap_across);
            (top, bottom) = place(y - self.grip.1 / pic.h, bottom - top, snap_down);
        } else {
            let across = least(pic.w, self.video_width, Self::LEAST_PIXELS_ACROSS) / pic.w;
            let down = least(pic.h, self.video_height, Self::LEAST_PIXELS_DOWN) / pic.h;
            if self.holds_left {
                left = on_edge(x.min(right - across).max(0.0), 0.0, snap_across);
            }
            if self.holds_right {
                right = on_edge(x.max(left + across).min(1.0), 1.0, snap_across);
            }
            if self.holds_top {
                top = on_edge(y.min(bottom - down).max(0.0), 0.0, snap_down);
            }
            if self.holds_bottom {
                bottom = on_edge(y.max(top + down).min(1.0), 1.0, snap_down);
            }
        }

        if let Ok(next) = CropArea::new(left, top, right, bottom) {
            self.area = next;
            return (true, restart_still);
        }
        (false, restart_still)
    }

    pub fn rest(&mut self, width: f64, height: f64) -> bool {
        if !self.holds_corner() || self.zoom > 1.0 {
            return false;
        }
        let b = self.box_rect(width, height);
        self.zoomed_at = (
            if self.holds_left { b.x } else { b.right() },
            if self.holds_top { b.y } else { b.bottom() },
        );
        self.zoom = Self::NEARER;
        true
    }

    /// Returns true if zoom changed back to 1.0.
    pub fn release(&mut self) -> bool {
        self.holds_left = false;
        self.holds_top = false;
        self.holds_right = false;
        self.holds_bottom = false;
        self.holds_box = false;
        if self.zoom > 1.0 {
            self.zoom = 1.0;
            true
        } else {
            false
        }
    }

    pub fn reset(&mut self) -> bool {
        let zoom_changed = self.release();
        self.area = CropArea::WHOLE;
        zoom_changed
    }

    pub fn cursor_name(&self, px: f64, py: f64, width: f64, height: f64) -> &'static str {
        let b = self.box_rect(width, height);
        if b.is_empty() {
            return "default";
        }
        match corner_near(&b, px, py) {
            0 | 3 => "nwse-resize",
            1 | 2 => "nesw-resize",
            _ if !self.area.is_whole() && b.contains(px, py) => "move",
            _ => "default",
        }
    }

    pub fn draw(&self, cr: &cairo::Context, width: f64, height: f64) {
        let pic = self.picture_rect(width, height);
        if pic.is_empty() {
            return;
        }
        let b = self.box_rect(width, height);
        let scale = 1.0 / self.zoom;

        if !self.area.is_whole() {
            let _ = cr.save();
            cr.set_fill_rule(cairo::FillRule::EvenOdd);
            cr.rectangle(pic.x, pic.y, pic.w, pic.h);
            cr.rectangle(b.x, b.y, b.w, b.h);
            cr.set_source_rgba(0.0, 0.0, 0.0, 150.0 / 255.0);
            let _ = cr.fill();
            let _ = cr.restore();

            cr.set_source_rgba(1.0, 1.0, 1.0, 220.0 / 255.0);
            cr.set_line_width(scale);
            cr.rectangle(b.x, b.y, b.w, b.h);
            let _ = cr.stroke();
        }

        let arm = Self::ARM * scale;
        let thick = Self::THICKNESS * scale;
        let arms = [
            (b.x, b.y, arm, thick),
            (b.x, b.y, thick, arm),
            (b.right() - arm, b.y, arm, thick),
            (b.right() - thick, b.y, thick, arm),
            (b.x, b.bottom() - thick, arm, thick),
            (b.x, b.bottom() - arm, thick, arm),
            (b.right() - arm, b.bottom() - thick, arm, thick),
            (b.right() - thick, b.bottom() - arm, thick, arm),
        ];

        cr.set_source_rgba(0.0, 0.0, 0.0, 160.0 / 255.0);
        for &(ax, ay, aw, ah) in &arms {
            cr.rectangle(ax - scale, ay - scale, aw + 2.0 * scale, ah + 2.0 * scale);
        }
        let _ = cr.fill();

        cr.set_source_rgb(1.0, 1.0, 1.0);
        for &(ax, ay, aw, ah) in &arms {
            cr.rectangle(ax, ay, aw, ah);
        }
        let _ = cr.fill();
    }
}

fn corner_near(b: &RectF, px: f64, py: f64) -> i32 {
    let corners = [
        (b.x, b.y),
        (b.right(), b.y),
        (b.x, b.bottom()),
        (b.right(), b.bottom()),
    ];
    let mut nearest = -1;
    let mut dist = CropBoxState::CORNER_REACH;
    for (i, &(cx, cy)) in corners.iter().enumerate() {
        let d = ((cx - px).powi(2) + (cy - py).powi(2)).sqrt();
        if d <= dist {
            nearest = i as i32;
            dist = d;
        }
    }
    nearest
}

fn least(shown: f64, pixels: i32, least_pixels: i32) -> f64 {
    let l = if pixels > 0 {
        CropBoxState::LEAST_SIDE.max(least_pixels as f64 * shown / pixels as f64)
    } else {
        CropBoxState::LEAST_SIDE
    };
    l.min(shown)
}

fn place(start_raw: f64, length: f64, reach: f64) -> (f64, f64) {
    let start = start_raw.min(1.0 - length).max(0.0);
    if start <= reach {
        return (0.0, length);
    }
    if 1.0 - length - start <= reach {
        return (1.0 - length, 1.0);
    }
    (start, start + length)
}

fn on_edge(side: f64, edge: f64, reach: f64) -> f64 {
    if (side - edge).abs() <= reach {
        edge
    } else {
        side
    }
}
