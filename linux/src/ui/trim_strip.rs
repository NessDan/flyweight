use crate::core::trim_crop::{TrimHandle, TrimSelection};
use crate::ui::theme::Palette;
use gtk4::cairo;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

pub const STRIP_CELLS: usize = 12;
const INSET: f64 = 8.0;
const PICTURE_MARGIN: f64 = 5.0;
const HANDLE_WIDTH: f64 = 8.0;
const CELL_GAP: f64 = 2.0;
const GRAB: f64 = 12.0;

struct StripState {
    selection: Rc<RefCell<TrimSelection>>,
    pictures: Vec<Option<cairo::ImageSurface>>,
    position: Option<f64>,
    dragging: bool,
    pressed_at: Option<f64>,
    drag_start_x: f64,
    active: TrimHandle,
}

#[derive(Clone)]
pub struct TrimStripWidget {
    pub widget: gtk4::DrawingArea,
    state: Rc<RefCell<StripState>>,
}

impl TrimStripWidget {
    pub fn new<FM, FP>(selection: Rc<RefCell<TrimSelection>>, on_moved: FM, on_picked: FP) -> Self
    where
        FM: Fn(TrimHandle, bool) + 'static,
        FP: Fn(f64) + 'static,
    {
        let area = gtk4::DrawingArea::new();
        area.set_content_height(52);
        area.set_hexpand(true);

        let state = Rc::new(RefCell::new(StripState {
            selection,
            pictures: (0..STRIP_CELLS).map(|_| None).collect(),
            position: None,
            dragging: false,
            pressed_at: None,
            drag_start_x: 0.0,
            active: TrimHandle::Start,
        }));

        let st_draw = Rc::clone(&state);
        area.set_draw_func(move |_area, cr, width, height| {
            draw_strip(&st_draw.borrow(), cr, width as f64, height as f64);
        });

        let on_moved = Rc::new(on_moved);
        let on_picked = Rc::new(on_picked);

        let motion = gtk4::EventControllerMotion::new();
        let st_mot = Rc::clone(&state);
        let area_mot = area.clone();
        motion.connect_motion(move |_, x, _| {
            let st = st_mot.borrow();
            let w = area_mot.width() as f64;
            let cursor = if is_between_handles(&st, x, w) { "pointer" } else { "ew-resize" };
            area_mot.set_cursor_from_name(Some(cursor));
        });
        area.add_controller(motion);

        let drag = gtk4::GestureDrag::new();
        let st_beg = Rc::clone(&state);
        let area_beg = area.clone();
        let moved_beg = Rc::clone(&on_moved);
        drag.connect_drag_begin(move |_, x, _| {
            let w = area_beg.width() as f64;
            let mut st = st_beg.borrow_mut();
            st.drag_start_x = x;
            if is_between_handles(&st, x, w) {
                st.pressed_at = Some(x);
                st.dragging = false;
            } else {
                st.pressed_at = None;
                st.dragging = true;
                let handle = handle_near(&st, x, w);
                st.active = handle;
                let secs = seconds_at(&st, x, w);
                st.selection.borrow_mut().move_handle(handle, secs);
                drop(st);
                area_beg.queue_draw();
                moved_beg(handle, false);
            }
        });

        let st_upd = Rc::clone(&state);
        let area_upd = area.clone();
        let moved_upd = Rc::clone(&on_moved);
        drag.connect_drag_update(move |_, dx, _| {
            let w = area_upd.width() as f64;
            let mut st = st_upd.borrow_mut();
            if st.pressed_at.is_some() || !st.dragging {
                return;
            }
            let x = st.drag_start_x + dx;
            let handle = st.active;
            let secs = seconds_at(&st, x, w);
            st.selection.borrow_mut().move_handle(handle, secs);
            drop(st);
            area_upd.queue_draw();
            moved_upd(handle, false);
        });

        let st_end = Rc::clone(&state);
        let area_end = area.clone();
        let moved_end = Rc::clone(&on_moved);
        let picked_end = Rc::clone(&on_picked);
        drag.connect_drag_end(move |_, dx, _| {
            let w = area_end.width() as f64;
            let mut st = st_end.borrow_mut();
            if let Some(at) = st.pressed_at.take() {
                let secs = seconds_at(&st, at, w);
                drop(st);
                picked_end(secs);
            } else if st.dragging {
                st.dragging = false;
                let x = st.drag_start_x + dx;
                let handle = st.active;
                let secs = seconds_at(&st, x, w);
                st.selection.borrow_mut().move_handle(handle, secs);
                drop(st);
                area_end.queue_draw();
                moved_end(handle, true);
            }
        });
        area.add_controller(drag);

        Self { widget: area, state }
    }

    pub fn set_position(&self, pos: Option<f64>) {
        let mut st = self.state.borrow_mut();
        if st.position != pos {
            st.position = pos;
            drop(st);
            self.widget.queue_draw();
        }
    }

    pub fn set_picture_bgra(&self, cell: usize, width: i32, height: i32, bgra: Vec<u8>) {
        if cell >= STRIP_CELLS {
            return;
        }
        if let Ok(surface) =
            cairo::ImageSurface::create_for_data(bgra, cairo::Format::ARgb32, width, height, width * 4)
        {
            self.state.borrow_mut().pictures[cell] = Some(surface);
            self.widget.queue_draw();
        }
    }

    pub fn refresh(&self) {
        self.widget.queue_draw();
    }
}

fn track_width(width: f64) -> f64 {
    (width - 2.0 * INSET).max(1.0)
}

fn x_of(st: &StripState, seconds: f64, width: f64) -> f64 {
    let dur = st.selection.borrow().duration;
    if dur <= 0.0 {
        return INSET;
    }
    INSET + seconds / dur * track_width(width)
}

fn seconds_at(st: &StripState, x: f64, width: f64) -> f64 {
    let dur = st.selection.borrow().duration;
    (x - INSET) / track_width(width) * dur
}

fn handle_near(st: &StripState, x: f64, width: f64) -> TrimHandle {
    let sel = st.selection.borrow();
    let sx = x_of(st, sel.start, width);
    let ex = x_of(st, sel.end, width);
    if (x - sx).abs() <= (x - ex).abs() {
        TrimHandle::Start
    } else {
        TrimHandle::End
    }
}

fn is_between_handles(st: &StripState, x: f64, width: f64) -> bool {
    let sel = st.selection.borrow();
    x > x_of(st, sel.start, width) + GRAB && x < x_of(st, sel.end, width) - GRAB
}

fn draw_strip(st: &StripState, cr: &cairo::Context, width: f64, height: f64) {
    if width <= 2.0 * INSET || height <= 2.0 * PICTURE_MARGIN {
        return;
    }
    let palette = Palette::current();
    let tw = track_width(width);
    let th = height - 2.0 * PICTURE_MARGIN;
    let cell_w = (tw - CELL_GAP * (STRIP_CELLS - 1) as f64) / STRIP_CELLS as f64;

    for i in 0..STRIP_CELLS {
        let cx = INSET + i as f64 * (cell_w + CELL_GAP);
        let cy = PICTURE_MARGIN;
        cr.set_source_rgb(palette.track.0, palette.track.1, palette.track.2);
        cr.rectangle(cx, cy, cell_w, th);
        let _ = cr.fill();

        if let Some(surface) = &st.pictures[i] {
            let sw = surface.width() as f64;
            let sh = surface.height() as f64;
            if sw > 0.0 && sh > 0.0 {
                let scale = (cell_w / sw).max(th / sh);
                let dw = sw * scale;
                let dh = sh * scale;
                let _ = cr.save();
                cr.rectangle(cx, cy, cell_w, th);
                cr.clip();
                cr.translate(cx + (cell_w - dw) / 2.0, cy + (th - dh) / 2.0);
                cr.scale(scale, scale);
                let _ = cr.set_source_surface(surface, 0.0, 0.0);
                let _ = cr.paint();
                let _ = cr.restore();
            }
        }
    }

    let (start_s, end_s) = {
        let sel = st.selection.borrow();
        (sel.start, sel.end)
    };
    let start_x = x_of(st, start_s, width);
    let end_x = x_of(st, end_s, width);

    cr.set_source_rgba(palette.bg.0, palette.bg.1, palette.bg.2, 200.0 / 255.0);
    if start_x > INSET {
        cr.rectangle(INSET, PICTURE_MARGIN, start_x - INSET, th);
    }
    if end_x < INSET + tw {
        cr.rectangle(end_x, PICTURE_MARGIN, INSET + tw - end_x, th);
    }
    let _ = cr.fill();

    cr.set_source_rgb(palette.accent.0, palette.accent.1, palette.accent.2);
    cr.set_line_width(2.0);
    cr.move_to(start_x, PICTURE_MARGIN - 1.0);
    cr.line_to(end_x, PICTURE_MARGIN - 1.0);
    cr.move_to(start_x, PICTURE_MARGIN + th + 1.0);
    cr.line_to(end_x, PICTURE_MARGIN + th + 1.0);
    let _ = cr.stroke();

    if let Some(pos) = st.position {
        let at = x_of(st, pos, width);
        cr.set_source_rgb(0.0, 0.0, 0.0);
        cr.rectangle(at - 2.0, PICTURE_MARGIN, 4.0, th);
        let _ = cr.fill();
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.rectangle(at - 1.0, PICTURE_MARGIN, 2.0, th);
        let _ = cr.fill();
    }

    for hx in [start_x, end_x] {
        rounded_rect(cr, hx - HANDLE_WIDTH / 2.0, 0.0, HANDLE_WIDTH, height, 3.0);
        cr.set_source_rgb(palette.accent.0, palette.accent.1, palette.accent.2);
        let _ = cr.fill();

        cr.set_source_rgb(palette.on_accent.0, palette.on_accent.1, palette.on_accent.2);
        cr.rectangle(hx - 1.0, height / 2.0 - 7.0, 2.0, 14.0);
        let _ = cr.fill();
    }
}

fn rounded_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let pi = std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -pi / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, pi / 2.0);
    cr.arc(x + r, y + h - r, r, pi / 2.0, pi);
    cr.arc(x + r, y + r, r, pi, 3.0 * pi / 2.0);
    cr.close_path();
}
