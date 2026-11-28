use crate::core::child_process_guard::CancelToken;
use crate::core::ffmpeg_locator::FFmpegTools;
use crate::core::formatting::Format;
use crate::core::frame_grabber::{decode_bmp_to_bgra, FrameGrabber};
use crate::core::media_info::MediaInfo;
use crate::core::part_player::PartPlayer;
use crate::core::trim_crop::{CropArea, PixelRect, TrimHandle, TrimRange, TrimSelection};
use crate::ui::crop_box::CropBoxState;
use crate::ui::trim_strip::{TrimStripWidget, STRIP_CELLS};
use gtk4::prelude::*;
use gtk4::{cairo, gdk, glib};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

const PREVIEW_HEIGHT: i32 = 540;
const TALL_PREVIEW_HEIGHT: i32 = 720;
const WIDE_PREVIEW_BOX: i32 = 315;
const TALL_PREVIEW_BOX: i32 = 440;
const TALL_FROM_RATIO: f64 = 1.2;
const STRIP_HEIGHT: i32 = 72;
const STRIP_AT_ONCE: usize = 4;
const LOOKS_BACK: usize = 5;
const EXACT_STRIP_UP_TO_SECONDS: f64 = 120.0;
const END_RUN_IN: f64 = 3.0;

#[derive(Debug, Clone)]
pub struct TrimAnswer {
    pub confirmed: bool,
    pub range: Option<TrimRange>,
    pub crop: Option<CropArea>,
    pub skip_rest: bool,
}

enum TrimEvent {
    Still {
        generation: u64,
        image: Option<(i32, i32, Vec<u8>)>,
        seconds: f64,
        paused_at: Option<f64>,
    },
    StripCell {
        cell: usize,
        width: i32,
        height: i32,
        bgra: Vec<u8>,
    },
}

thread_local! {
    static TRIM_DRAIN: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

fn wake_trim_ui() {
    glib::MainContext::default().invoke(|| {
        TRIM_DRAIN.with(|slot| {
            if let Some(f) = slot.borrow().as_ref() {
                f();
            }
        });
    });
}

struct Semaphore {
    count: Mutex<usize>,
    cv: Condvar,
}

impl Semaphore {
    fn new(max: usize) -> Self {
        Self {
            count: Mutex::new(max),
            cv: Condvar::new(),
        }
    }
    fn acquire(&self) {
        let mut c = self.count.lock().unwrap();
        while *c == 0 {
            c = self.cv.wait(c).unwrap();
        }
        *c -= 1;
    }
    fn release(&self) {
        let mut c = self.count.lock().unwrap();
        *c += 1;
        self.cv.notify_one();
    }
}

struct TrimPanelState {
    file_seconds: f64,
    video_width: i32,
    video_height: i32,
    is_tall: bool,
    grabber: FrameGrabber,
    player: PartPlayer,
    selection: Rc<RefCell<TrimSelection>>,
    crop_box: CropBoxState,
    closing: CancelToken,
    exact_cancel: Option<CancelToken>,
    fetch_gen: u64,

    frame_surface: Option<cairo::ImageSurface>,
    shown_seconds: Option<f64>,
    playing_from: f64,
    paused_at: Option<f64>,
    playhead: f64,
    is_showing_move: bool,
    last_asked: Option<(f64, Option<f64>)>,
    playback_timer: Option<glib::SourceId>,
    still_timer: Option<glib::SourceId>,
    drag_start: (f64, f64),
    answered: bool,
    skip_rest: bool,
}

#[derive(Clone)]
pub struct TrimPanelWidget {
    pub widget: gtk4::Box,
    pub file_name: String,
    state: Rc<RefCell<TrimPanelState>>,
    waiting_row: gtk4::Box,
    waiting_text: gtk4::Label,
    cancel_button: gtk4::Button,
    on_finished: Rc<RefCell<Option<Box<dyn FnOnce(TrimAnswer)>>>>,
}

impl TrimPanelWidget {
    pub fn new<F: FnOnce(TrimAnswer) + 'static>(
        path: String,
        media: MediaInfo,
        tools: FFmpegTools,
        on_finished: F,
    ) -> Self {
        let file_name = Path::new(&path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&path)
            .to_string();
        let video = media.video.as_ref().unwrap();
        let video_width = video.display_width();
        let video_height = video.display_height();
        let is_tall = video_height as f64 >= video_width as f64 * TALL_FROM_RATIO;
        let selection = Rc::new(RefCell::new(TrimSelection::new(media.picture_seconds(), video.fps)));
        let crop_box = CropBoxState::new(video.shown_aspect(), video_width, video_height);
        let grabber = FrameGrabber::new(&tools, &path, media.clone());
        let player = PartPlayer::new(tools, path, media.clone());

        let state = Rc::new(RefCell::new(TrimPanelState {
            file_seconds: media.duration_seconds,
            video_width,
            video_height,
            is_tall,
            grabber,
            player,
            selection: Rc::clone(&selection),
            crop_box,
            closing: CancelToken::new(),
            exact_cancel: None,
            fetch_gen: 0,
            frame_surface: None,
            shown_seconds: None,
            playing_from: 0.0,
            paused_at: None,
            playhead: 0.0,
            is_showing_move: false,
            last_asked: None,
            playback_timer: None,
            still_timer: None,
            drag_start: (0.0, 0.0),
            answered: false,
            skip_rest: false,
        }));

        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.set_hexpand(true);

        // Preview box (video frame + CropBox drawn together in one DrawingArea, buttons in Overlay)
        let preview_overlay = gtk4::Overlay::new();
        preview_overlay.add_css_class("fw-preview-box");
        preview_overlay.set_overflow(gtk4::Overflow::Hidden);

        let canvas = gtk4::DrawingArea::new();
        canvas.set_content_height(if is_tall { TALL_PREVIEW_BOX } else { WIDE_PREVIEW_BOX });
        canvas.set_hexpand(true);
        preview_overlay.set_child(Some(&canvas));

        let preview_note = gtk4::Label::new(Some("Getting the picture…"));
        preview_note.set_halign(gtk4::Align::Center);
        preview_note.set_valign(gtk4::Align::Center);
        preview_note.set_can_target(false);
        preview_overlay.add_overlay(&preview_note);

        let start_here_btn = gtk4::Button::with_label("[");
        start_here_btn.add_css_class("fw-on-picture");
        start_here_btn.set_tooltip_text(Some("Start the part here (I)"));
        start_here_btn.set_focusable(false);

        let play_btn = gtk4::Button::with_label("▶ Play");
        play_btn.add_css_class("fw-on-picture");
        play_btn.set_tooltip_text(Some("Space plays and pauses. A click on the strip plays from there."));
        play_btn.set_focusable(false);

        let end_here_btn = gtk4::Button::with_label("]");
        end_here_btn.add_css_class("fw-on-picture");
        end_here_btn.set_tooltip_text(Some("End the part here (O)"));
        end_here_btn.set_focusable(false);

        let preview_label = gtk4::Label::new(None);
        preview_label.add_css_class("fw-preview-pill");
        preview_label.set_can_target(false);

        let overlay_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        overlay_bar.set_halign(gtk4::Align::Center);
        overlay_bar.set_valign(gtk4::Align::End);
        overlay_bar.set_margin_bottom(8);
        overlay_bar.append(&start_here_btn);
        overlay_bar.append(&play_btn);
        overlay_bar.append(&end_here_btn);
        preview_label.set_margin_start(6);
        overlay_bar.append(&preview_label);
        preview_overlay.add_overlay(&overlay_bar);
        root.append(&preview_overlay);

        // Time row + crop info
        let start_entry = gtk4::Entry::new();
        start_entry.set_width_chars(10);
        start_entry.set_max_width_chars(12);
        start_entry.set_tooltip_text(Some("Up and Down step one frame. Hold Shift for one second."));

        let end_entry = gtk4::Entry::new();
        end_entry.set_width_chars(10);
        end_entry.set_max_width_chars(12);
        end_entry.set_tooltip_text(Some("Up and Down step one frame. Hold Shift for one second."));

        let crop_size_text = gtk4::Label::new(None);
        crop_size_text.add_css_class("fw-muted");
        crop_size_text.set_visible(false);

        let reset_crop_btn = gtk4::Button::with_label("Reset crop");
        reset_crop_btn.add_css_class("fw-link");
        reset_crop_btn.set_focusable(false);
        reset_crop_btn.set_visible(false);

        let play_note = gtk4::Label::new(Some(
            "This video couldn't be played here. It can still be trimmed, cropped and compressed.",
        ));
        play_note.add_css_class("fw-muted");
        play_note.set_wrap(true);
        play_note.set_xalign(0.0);
        play_note.set_margin_top(6);
        play_note.set_visible(false);

        let keeps_text = gtk4::Label::new(None);
        keeps_text.add_css_class("fw-muted");
        keeps_text.set_xalign(0.0);
        keeps_text.set_hexpand(true);
        keeps_text.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        let cancel_button = gtk4::Button::with_label("Cancel");
        cancel_button.add_css_class("fw-secondary");

        let confirm_button = gtk4::Button::with_label("Trim and compress");
        confirm_button.add_css_class("fw-primary");

        let waiting_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        waiting_row.set_margin_top(10);
        waiting_row.set_visible(false);
        let waiting_text = gtk4::Label::new(None);
        waiting_text.add_css_class("fw-muted");
        waiting_text.set_xalign(0.0);
        waiting_text.set_hexpand(true);
        let skip_all_btn = gtk4::Button::with_label("Skip them all");
        skip_all_btn.add_css_class("fw-link");
        waiting_row.append(&waiting_text);
        waiting_row.append(&skip_all_btn);

        let is_updating_boxes = Rc::new(Cell::new(false));
        let on_finished: Rc<RefCell<Option<Box<dyn FnOnce(TrimAnswer)>>>> =
            Rc::new(RefCell::new(Some(Box::new(on_finished))));
        let (tx, rx): (Sender<TrimEvent>, Receiver<TrimEvent>) = mpsc::channel();

        let ui = Rc::new(TrimUi {
            state: Rc::clone(&state),
            canvas: canvas.clone(),
            preview_note: preview_note.clone(),
            play_btn: play_btn.clone(),
            preview_label: preview_label.clone(),
            start_entry: start_entry.clone(),
            end_entry: end_entry.clone(),
            crop_size_text: crop_size_text.clone(),
            reset_crop_btn: reset_crop_btn.clone(),
            play_note: play_note.clone(),
            keeps_text: keeps_text.clone(),
            confirm_button: confirm_button.clone(),
            is_updating_boxes: Rc::clone(&is_updating_boxes),
            tx: tx.clone(),
            strip: RefCell::new(None),
            on_finished: Rc::clone(&on_finished),
        });

        let ui_move = Rc::clone(&ui);
        let ui_pick = Rc::clone(&ui);
        let strip = TrimStripWidget::new(
            Rc::clone(&selection),
            move |handle, settled| ui_move.on_moved(handle, settled),
            move |seconds| ui_pick.play_from(seconds),
        );
        strip.widget.set_margin_top(12);
        *ui.strip.borrow_mut() = Some(strip.clone());
        root.append(&strip.widget);

        // Assemble time row
        let time_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        time_row.set_margin_top(10);
        let start_lbl = gtk4::Label::new(Some("Start"));
        let end_lbl = gtk4::Label::new(Some("End"));
        end_lbl.set_margin_start(8);
        let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        time_row.append(&start_lbl);
        time_row.append(&start_entry);
        time_row.append(&end_lbl);
        time_row.append(&end_entry);
        time_row.append(&spacer);
        time_row.append(&crop_size_text);
        time_row.append(&reset_crop_btn);
        root.append(&time_row);
        root.append(&play_note);

        // Footer row
        let footer = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        footer.set_margin_top(12);
        footer.append(&keeps_text);
        footer.append(&cancel_button);
        footer.append(&confirm_button);
        root.append(&footer);
        root.append(&waiting_row);

        // Canvas draw: video frame + CropBox under shared 4x loupe transform
        let st_draw = Rc::clone(&state);
        canvas.set_draw_func(move |_area, cr, width, height| {
            let w = width as f64;
            let h = height as f64;
            cr.set_source_rgb(16.0 / 255.0, 16.0 / 255.0, 16.0 / 255.0);
            cr.rectangle(0.0, 0.0, w, h);
            let _ = cr.fill();

            let st = st_draw.borrow();
            let zoom = st.crop_box.zoom;
            let _ = cr.save();
            if zoom > 1.0 {
                let (zx, zy) = st.crop_box.zoomed_at;
                cr.translate(zx, zy);
                cr.scale(zoom, zoom);
                cr.translate(-zx, -zy);
            }
            if let Some(surf) = &st.frame_surface {
                let pic = st.crop_box.picture_rect(w, h);
                let sw = surf.width() as f64;
                let sh = surf.height() as f64;
                if !pic.is_empty() && sw > 0.0 && sh > 0.0 {
                    let _ = cr.save();
                    cr.translate(pic.x, pic.y);
                    cr.scale(pic.w / sw, pic.h / sh);
                    let _ = cr.set_source_surface(surf, 0.0, 0.0);
                    let _ = cr.paint();
                    let _ = cr.restore();
                }
            }
            st.crop_box.draw(cr, w, h);
            let _ = cr.restore();
        });

        // CropBox mouse hover cursor + drag + 0.5s hold-still loupe zoom
        let motion = gtk4::EventControllerMotion::new();
        let st_mot = Rc::clone(&state);
        let canvas_mot = canvas.clone();
        motion.connect_motion(move |_, x, y| {
            let cursor = st_mot
                .borrow()
                .crop_box
                .cursor_name(x, y, canvas_mot.width() as f64, canvas_mot.height() as f64);
            canvas_mot.set_cursor_from_name(Some(cursor));
        });
        canvas.add_controller(motion);

        let drag = gtk4::GestureDrag::new();
        let ui_db = Rc::clone(&ui);
        drag.connect_drag_begin(move |_, x, y| {
            ui_db.crop_drag_begin(x, y);
        });
        let ui_du = Rc::clone(&ui);
        drag.connect_drag_update(move |_, dx, dy| {
            ui_du.crop_drag_update(dx, dy);
        });
        let ui_de = Rc::clone(&ui);
        drag.connect_drag_end(move |_, _, _| {
            ui_de.crop_drag_end();
        });
        canvas.add_controller(drag);

        // Button clicks
        let ui_s = Rc::clone(&ui);
        start_here_btn.connect_clicked(move |_| ui_s.move_here(TrimHandle::Start));
        let ui_p = Rc::clone(&ui);
        play_btn.connect_clicked(move |_| ui_p.play_or_pause());
        let ui_e = Rc::clone(&ui);
        end_here_btn.connect_clicked(move |_| ui_e.move_here(TrimHandle::End));
        let ui_rc = Rc::clone(&ui);
        reset_crop_btn.connect_clicked(move |_| ui_rc.reset_crop());
        let ui_ca = Rc::clone(&ui);
        cancel_button.connect_clicked(move |_| ui_ca.close(false));
        let ui_ok = Rc::clone(&ui);
        confirm_button.connect_clicked(move |_| ui_ok.confirm());
        let ui_sk = Rc::clone(&ui);
        skip_all_btn.connect_clicked(move |_| {
            ui_sk.state.borrow_mut().skip_rest = true;
            ui_sk.close(false);
        });

        // Time box changes & keyboard controls
        for (entry, handle) in [
            (start_entry.clone(), TrimHandle::Start),
            (end_entry.clone(), TrimHandle::End),
        ] {
            let ui_ch = Rc::clone(&ui);
            entry.connect_changed(move |_| {
                if !ui_ch.is_updating_boxes.get() {
                    ui_ch.show_what_confirm_does();
                }
            });
            let ui_act = Rc::clone(&ui);
            let e_act = entry.clone();
            entry.connect_activate(move |_| {
                ui_act.take_in(&e_act, handle);
                e_act.select_region(0, -1);
            });

            let key_ctrl = gtk4::EventControllerKey::new();
            let ui_k = Rc::clone(&ui);
            let e_k = entry.clone();
            key_ctrl.connect_key_pressed(move |_, key, _, mods| {
                let by_sec = mods.contains(gdk::ModifierType::SHIFT_MASK);
                match key {
                    gdk::Key::Up => {
                        ui_k.take_in(&e_k, handle);
                        ui_k.step(handle, 1, by_sec);
                        glib::Propagation::Stop
                    }
                    gdk::Key::Down => {
                        ui_k.take_in(&e_k, handle);
                        ui_k.step(handle, -1, by_sec);
                        glib::Propagation::Stop
                    }
                    gdk::Key::Escape => {
                        let cur = Format::timecode(ui_k.state.borrow().selection.borrow().get(handle), 3);
                        if e_k.text().as_str() != cur {
                            ui_k.is_updating_boxes.set(true);
                            e_k.set_text(&cur);
                            ui_k.is_updating_boxes.set(false);
                            e_k.select_region(0, -1);
                        } else {
                            ui_k.close(false);
                        }
                        glib::Propagation::Stop
                    }
                    gdk::Key::space => {
                        ui_k.play_or_pause();
                        glib::Propagation::Stop
                    }
                    gdk::Key::i | gdk::Key::I => {
                        ui_k.move_here(TrimHandle::Start);
                        glib::Propagation::Stop
                    }
                    gdk::Key::o | gdk::Key::O => {
                        ui_k.move_here(TrimHandle::End);
                        glib::Propagation::Stop
                    }
                    _ => glib::Propagation::Proceed,
                }
            });
            entry.add_controller(key_ctrl);
        }

        // Panel-wide shortcuts (Space, I, O, Enter, Escape)
        let panel_key = gtk4::EventControllerKey::new();
        let ui_pk = Rc::clone(&ui);
        panel_key.connect_key_pressed(move |_, key, _, _| match key {
            gdk::Key::Return | gdk::Key::KP_Enter => {
                ui_pk.confirm();
                glib::Propagation::Stop
            }
            gdk::Key::Escape => {
                ui_pk.close(false);
                glib::Propagation::Stop
            }
            gdk::Key::space => {
                ui_pk.play_or_pause();
                glib::Propagation::Stop
            }
            gdk::Key::i | gdk::Key::I => {
                ui_pk.move_here(TrimHandle::Start);
                glib::Propagation::Stop
            }
            gdk::Key::o | gdk::Key::O => {
                ui_pk.move_here(TrimHandle::End);
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        });
        root.add_controller(panel_key);

        // Register thread-safe event drainer
        let ui_ev = Rc::clone(&ui);
        TRIM_DRAIN.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move || {
                while let Ok(ev) = rx.try_recv() {
                    ui_ev.handle_event(ev);
                }
            }));
        });

        ui.show_times();
        ui.show_label(TrimHandle::Start);
        let initial_start = selection.borrow().start;
        ui.park(initial_start);
        ui.show_play_state();
        ui.want(TrimHandle::Start, true);
        ui.load_strip();

        Self {
            widget: root,
            file_name,
            state,
            waiting_row,
            waiting_text,
            cancel_button,
            on_finished,
        }
    }

    pub fn show_waiting(&self, count: usize) {
        self.waiting_text.set_text(&if count == 1 {
            "1 more video after this one.".to_string()
        } else {
            format!("{count} more videos after this one.")
        });
        self.waiting_row.set_visible(count > 0);
        self.cancel_button
            .set_label(if count > 0 { "Skip this one" } else { "Cancel" });
    }

    pub fn force_close(&self) {
        let mut st = self.state.borrow_mut();
        st.closing.cancel();
        if let Some(c) = st.exact_cancel.take() {
            c.cancel();
        }
        if let Some(id) = st.playback_timer.take() {
            id.remove();
        }
        if let Some(id) = st.still_timer.take() {
            id.remove();
        }
        st.player.stop();
        st.answered = true;
        drop(st);
        TRIM_DRAIN.with(|slot| *slot.borrow_mut() = None);
        let _ = self.on_finished.borrow_mut().take();
    }
}

struct TrimUi {
    state: Rc<RefCell<TrimPanelState>>,
    canvas: gtk4::DrawingArea,
    preview_note: gtk4::Label,
    play_btn: gtk4::Button,
    preview_label: gtk4::Label,
    start_entry: gtk4::Entry,
    end_entry: gtk4::Entry,
    crop_size_text: gtk4::Label,
    reset_crop_btn: gtk4::Button,
    play_note: gtk4::Label,
    keeps_text: gtk4::Label,
    confirm_button: gtk4::Button,
    is_updating_boxes: Rc<Cell<bool>>,
    tx: Sender<TrimEvent>,
    strip: RefCell<Option<TrimStripWidget>>,
    on_finished: Rc<RefCell<Option<Box<dyn FnOnce(TrimAnswer)>>>>,
}

impl TrimUi {
    fn handle_event(&self, ev: TrimEvent) {
        match ev {
            TrimEvent::Still {
                generation,
                image,
                seconds,
                paused_at,
            } => {
                let mut st = self.state.borrow_mut();
                if st.closing.is_cancelled()
                    || st.player.is_playing()
                    || st.paused_at != paused_at
                    || generation != st.fetch_gen
                {
                    return;
                }
                if let Some((w, h, bgra)) = image {
                    if let Ok(surf) =
                        cairo::ImageSurface::create_for_data(bgra, cairo::Format::ARgb32, w, h, w * 4)
                    {
                        st.frame_surface = Some(surf);
                        st.is_showing_move = false;
                        st.shown_seconds = Some(seconds);
                        drop(st);
                        self.preview_note.set_visible(false);
                        self.canvas.queue_draw();
                        return;
                    }
                }
                let has_frame = st.frame_surface.is_some();
                drop(st);
                if !has_frame {
                    self.preview_note.set_text("No picture to show for this video.");
                }
            }
            TrimEvent::StripCell {
                cell,
                width,
                height,
                bgra,
            } => {
                if self.state.borrow().closing.is_cancelled() {
                    return;
                }
                if let Some(strip) = self.strip.borrow().as_ref() {
                    strip.set_picture_bgra(cell, width, height, bgra);
                }
            }
        }
    }

    fn kept_rect(&self) -> Option<PixelRect> {
        let st = self.state.borrow();
        st.crop_box.area.in_frame(st.video_width, st.video_height)
    }

    fn crop_drag_begin(self: &Rc<Self>, x: f64, y: f64) {
        let w = self.canvas.width() as f64;
        let h = self.canvas.height() as f64;
        let holds_corner = {
            let mut st = self.state.borrow_mut();
            st.drag_start = (x, y);
            st.crop_box.press(x, y, w, h)
        };
        if holds_corner {
            self.arm_still_timer();
        }
    }

    fn crop_drag_update(self: &Rc<Self>, dx: f64, dy: f64) {
        let w = self.canvas.width() as f64;
        let h = self.canvas.height() as f64;
        let (changed, restart) = {
            let mut st = self.state.borrow_mut();
            let (sx, sy) = st.drag_start;
            st.crop_box.move_to(sx + dx, sy + dy, w, h)
        };
        if restart {
            self.arm_still_timer();
        }
        if changed {
            self.canvas.queue_draw();
            self.show_crop();
        }
    }

    fn crop_drag_end(&self) {
        let zoom_changed = {
            let mut st = self.state.borrow_mut();
            if let Some(id) = st.still_timer.take() {
                id.remove();
            }
            st.crop_box.release()
        };
        if zoom_changed {
            self.canvas.queue_draw();
        }
        self.show_crop();
    }

    fn arm_still_timer(self: &Rc<Self>) {
        let mut st = self.state.borrow_mut();
        if let Some(id) = st.still_timer.take() {
            id.remove();
        }
        let ui = Rc::clone(self);
        let id = glib::timeout_add_local_once(Duration::from_millis(CropBoxState::STILL_MS), move || {
            let zoomed = {
                let mut st = ui.state.borrow_mut();
                st.still_timer = None;
                st.crop_box
                    .rest(ui.canvas.width() as f64, ui.canvas.height() as f64)
            };
            if zoomed {
                ui.canvas.queue_draw();
                ui.sharpen();
            }
        });
        st.still_timer = Some(id);
    }

    fn reset_crop(&self) {
        {
            let mut st = self.state.borrow_mut();
            if let Some(id) = st.still_timer.take() {
                id.remove();
            }
            st.crop_box.reset();
        }
        self.canvas.queue_draw();
        self.show_crop();
    }

    fn show_crop(&self) {
        if let Some(kept) = self.kept_rect() {
            self.crop_size_text
                .set_text(&format!("Cropped to {} × {}", kept.width, kept.height));
            self.crop_size_text.set_visible(true);
            self.reset_crop_btn.set_visible(true);
        } else {
            self.crop_size_text.set_visible(false);
            self.reset_crop_btn.set_visible(false);
        }
        self.show_keeps();
        self.show_what_confirm_does();
    }

    fn show_keeps(&self) {
        let (is_whole, len, dur) = {
            let st = self.state.borrow();
            let sel = st.selection.borrow();
            (sel.is_whole_video(), sel.length(), sel.duration)
        };
        let cropped = self.kept_rect().is_some();
        let whole = Format::timecode(dur, 1);
        let text = if !is_whole {
            format!("Keeps {} of {whole}", Format::timecode(len, 1))
        } else if cropped {
            format!("Keeps the whole length ({whole})")
        } else {
            format!("Keeps the whole video ({whole})")
        };
        self.keeps_text.set_text(&text);
    }

    fn show_what_confirm_does(&self) {
        let trimmed = self.will_trim();
        let cropped = self.kept_rect().is_some();
        let label = if trimmed && cropped {
            "Trim, crop and compress"
        } else if trimmed {
            "Trim and compress"
        } else if cropped {
            "Crop and compress"
        } else {
            "Compress"
        };
        self.confirm_button.set_label(label);
    }

    fn will_trim(&self) -> bool {
        let (sel_start, sel_end, dur) = {
            let st = self.state.borrow();
            let sel = st.selection.borrow();
            (sel.start, sel.end, sel.duration)
        };
        let start = Format::parse_timecode(&self.start_entry.text()).unwrap_or(sel_start);
        let end = Format::parse_timecode(&self.end_entry.text()).unwrap_or(sel_end);
        ((start * 1000.0).round() / 1000.0) > 0.0 || ((end * 1000.0).round() / 1000.0) < dur
    }

    fn on_moved(&self, handle: TrimHandle, settled: bool) {
        self.stop_playing();
        self.park_for(handle);
        self.show_times();
        self.show_label(handle);
        self.show_play_state();
        self.want(handle, settled);
    }

    fn show_times(&self) {
        let (start, end) = {
            let st = self.state.borrow();
            let sel = st.selection.borrow();
            (sel.start, sel.end)
        };
        self.is_updating_boxes.set(true);
        self.start_entry.set_text(&Format::timecode(start, 3));
        self.end_entry.set_text(&Format::timecode(end, 3));
        self.is_updating_boxes.set(false);
        self.show_keeps();
        self.show_what_confirm_does();
        if let Some(strip) = self.strip.borrow().as_ref() {
            strip.refresh();
        }
    }

    fn show_label(&self, handle: TrimHandle) {
        let t = self.state.borrow().selection.borrow().get(handle);
        let prefix = if handle == TrimHandle::Start { "Start" } else { "End" };
        self.preview_label
            .set_text(&format!("{prefix} · {}", Format::timecode(t, 3)));
    }

    fn step(&self, handle: TrimHandle, direction: i32, by_second: bool) {
        {
            let st = self.state.borrow();
            let mut sel = st.selection.borrow_mut();
            if by_second {
                let target = sel.get(handle) + direction as f64;
                sel.move_handle(handle, target);
            } else {
                sel.nudge(handle, direction);
            }
        }
        self.on_moved(handle, true);
    }

    fn take_in(&self, entry: &gtk4::Entry, handle: TrimHandle) {
        let current = Format::timecode(self.state.borrow().selection.borrow().get(handle), 3);
        let typed = entry.text().to_string();
        if typed == current {
            return;
        }
        if let Some(secs) = Format::parse_timecode(&typed) {
            self.state.borrow().selection.borrow_mut().move_handle(handle, secs);
            self.on_moved(handle, true);
        } else {
            self.is_updating_boxes.set(true);
            entry.set_text(&current);
            self.is_updating_boxes.set(false);
        }
    }

    fn want(&self, handle: TrimHandle, exact: bool) {
        let (secs, before) = {
            let st = self.state.borrow();
            let sel = st.selection.borrow();
            (
                sel.preview_time(handle),
                if handle == TrimHandle::End { Some(sel.end) } else { None },
            )
        };
        self.ask_still(secs, exact, before, None);
    }

    fn sharpen(&self) {
        let (playing, paused, asked, fps) = {
            let st = self.state.borrow();
            (
                st.player.is_playing(),
                st.paused_at,
                st.last_asked,
                st.player.frames_per_second,
            )
        };
        if playing {
            return;
        }
        if let Some(p) = paused {
            let secs = self.state.borrow().selection.borrow().frame_shown(p, fps);
            self.ask_still(secs, true, None, Some(p));
        } else if let Some((secs, before)) = asked {
            self.ask_still(secs, true, before, None);
        }
    }

    fn ask_still(&self, seconds: f64, exact: bool, before: Option<f64>, paused_at: Option<f64>) {
        let (gen_id, grabber, token, target_height, frame_secs) = {
            let mut st = self.state.borrow_mut();
            if st.closing.is_cancelled() {
                return;
            }
            if let Some(old) = st.exact_cancel.take() {
                old.cancel();
            }
            st.fetch_gen += 1;
            st.last_asked = Some((seconds, before));
            let token = CancelToken::new();
            let t_clone = token.clone();
            st.closing.on_cancel(move || t_clone.cancel());
            if exact {
                st.exact_cancel = Some(token.clone());
            }
            let full = if st.is_tall { TALL_PREVIEW_HEIGHT } else { PREVIEW_HEIGHT };
            let mut h = if exact { full } else { full / 2 };
            if exact && st.crop_box.zoom > 1.0 {
                let pic_h = st
                    .crop_box
                    .picture_rect(self.canvas.width() as f64, self.canvas.height() as f64)
                    .h;
                let scale = self.canvas.scale_factor() as f64;
                let zoom_h = ((pic_h * st.crop_box.zoom * scale.min(2.0) / 2.0) as i32 * 2).max(2);
                h = h.max(zoom_h);
            }
            let fs = st.selection.borrow().frame_seconds;
            (st.fetch_gen, st.grabber.clone(), token, h, fs)
        };

        let tx = self.tx.clone();
        thread::spawn(move || {
            let mut secs = seconds;
            if exact {
                if let Some(end) = before {
                    if let Some(last) = grabber.last_frame_before(end, &token) {
                        secs = last;
                    }
                }
            }
            let mut step = frame_secs;
            let mut decoded = None;
            let mut at = secs;
            for tries in 0..=LOOKS_BACK {
                if token.is_cancelled() {
                    return;
                }
                at = secs;
                if let Ok(Some(bmp)) = grabber.grab(at, target_height, exact, &token) {
                    if let Some(img) = decode_bmp_to_bgra(&bmp) {
                        decoded = Some(img);
                        break;
                    }
                }
                if !exact || tries == LOOKS_BACK || secs <= 0.0 {
                    break;
                }
                secs = (secs - step).max(0.0);
                step *= 2.0;
            }
            if !token.is_cancelled() {
                let _ = tx.send(TrimEvent::Still {
                    generation: gen_id,
                    image: decoded,
                    seconds: at,
                    paused_at,
                });
                wake_trim_ui();
            }
        });
    }

    fn load_strip(&self) {
        let (grabber, cancel, duration) = {
            let st = self.state.borrow();
            let res = (st.grabber.clone(), st.closing.clone(), st.selection.borrow().duration);
            res
        };
        let tx = self.tx.clone();
        thread::spawn(move || {
            fill_strip_pass(&grabber, &cancel, duration, false, &tx);
            if !cancel.is_cancelled() && duration <= EXACT_STRIP_UP_TO_SECONDS {
                fill_strip_pass(&grabber, &cancel, duration, true, &tx);
            }
        });
    }

    fn park(&self, seconds: f64) {
        self.state.borrow_mut().playhead = seconds;
        if let Some(strip) = self.strip.borrow().as_ref() {
            strip.set_position(Some(seconds));
        }
    }

    fn park_for(&self, handle: TrimHandle) {
        let target = {
            let st = self.state.borrow();
            let sel = st.selection.borrow();
            if handle == TrimHandle::End {
                sel.start.max(sel.end - END_RUN_IN)
            } else {
                sel.start
            }
        };
        self.park(target);
    }

    fn move_here(&self, handle: TrimHandle) {
        let (shown, line, fps, was_playing) = {
            let st = self.state.borrow();
            (
                if st.is_showing_move { st.shown_seconds } else { st.paused_at },
                st.playhead,
                st.player.frames_per_second,
                st.player.is_playing(),
            )
        };
        self.take_in(&self.start_entry, TrimHandle::Start);
        self.take_in(&self.end_entry, TrimHandle::End);

        {
            let st = self.state.borrow();
            let mut sel = st.selection.borrow_mut();
            if let Some(s) = shown {
                sel.move_onto_shown(handle, s, fps);
            } else {
                sel.move_onto(handle, line);
            }
        }
        if handle == TrimHandle::Start && was_playing {
            self.show_times();
            return;
        }
        self.on_moved(handle, true);
    }

    fn play_or_pause(self: &Rc<Self>) {
        let is_playing = self.state.borrow().player.is_playing();
        if is_playing {
            let at = {
                let st = self.state.borrow();
                if st.is_showing_move { st.shown_seconds } else { None }
            };
            self.stop_playing();
            if let Some(at_s) = at {
                self.state.borrow_mut().paused_at = Some(at_s);
                self.park(at_s);
                if self.state.borrow().crop_box.zoom > 1.0 {
                    self.sharpen();
                }
            }
            self.show_play_state();
            return;
        }
        self.take_in(&self.start_entry, TrimHandle::Start);
        self.take_in(&self.end_entry, TrimHandle::End);
        let head = self.state.borrow().playhead;
        self.play_from(head);
    }

    fn play_from(self: &Rc<Self>, seconds: f64) {
        self.stop_playing();
        self.play_note.set_visible(false);

        let scale = (self.canvas.scale_factor() as f64).min(2.0);
        let cw = self.canvas.width() as f64;
        let ch = self.canvas.height() as f64;
        {
            let mut st = self.state.borrow_mut();
            if st.closing.is_cancelled() {
                return;
            }
            let (end, dur, min_len) = {
                let sel = st.selection.borrow();
                (sel.end, sel.duration, sel.min_length)
            };
            let until = if end >= dur { end.max(st.file_seconds) } else { end };
            st.playing_from = seconds.min(until - min_len).max(0.0);
            st.playhead = st.playing_from;

            let pic = st.crop_box.picture_rect(cw, ch);
            let pw = if pic.is_empty() { cw } else { pic.w };
            let ph = if pic.is_empty() { ch } else { pic.h };
            let w = ((pw * scale / 2.0) as i32 * 2).max(2);
            let h = ((ph * scale / 2.0) as i32 * 2).max(2);
            let tone_map = st.grabber.tone_maps();
            let from = st.playing_from;
            st.player.play(from, until - from, w, h, tone_map);

            let ui = Rc::clone(self);
            let id = glib::timeout_add_local(Duration::from_millis(16), move || {
                ui.tick_playback()
            });
            st.playback_timer = Some(id);
        }
        self.show_play_state();
    }

    fn tick_playback(&self) -> glib::ControlFlow {
        let mut drew_at: Option<f64> = None;
        let (failed, ended) = {
            let mut st = self.state.borrow_mut();
            if let Some(bytes) = st.player.next_picture() {
                let w = st.player.width;
                let h = st.player.height;
                if let Ok(surf) =
                    cairo::ImageSurface::create_for_data(bytes, cairo::Format::ARgb32, w, h, w * 4)
                {
                    st.frame_surface = Some(surf);
                    st.is_showing_move = true;
                    let t = st.playing_from + st.player.seconds;
                    st.shown_seconds = Some(t);
                    drew_at = Some(t);
                }
            }
            (st.player.has_failed(), st.player.has_ended())
        };

        if let Some(t) = drew_at {
            self.preview_note.set_visible(false);
            self.canvas.queue_draw();
            if let Some(strip) = self.strip.borrow().as_ref() {
                strip.set_position(Some(t));
            }
            self.show_play_state();
        }

        if failed {
            self.stop_playing();
            self.play_note.set_visible(true);
            return glib::ControlFlow::Break;
        }
        if ended {
            let start = self.state.borrow().selection.borrow().start;
            self.state.borrow_mut().playhead = start;
            self.stop_playing();
            self.show_label(TrimHandle::End);
            self.want(TrimHandle::End, true);
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    }

    fn stop_playing(&self) {
        let head = {
            let mut st = self.state.borrow_mut();
            st.paused_at = None;
            st.is_showing_move = false;
            if let Some(id) = st.playback_timer.take() {
                id.remove();
            }
            if st.player.is_playing() {
                st.player.stop();
            }
            st.playhead
        };
        if let Some(strip) = self.strip.borrow().as_ref() {
            strip.set_position(Some(head));
        }
        self.show_play_state();
    }

    fn show_play_state(&self) {
        let (playing, showing_move, shown, paused) = {
            let st = self.state.borrow();
            (st.player.is_playing(), st.is_showing_move, st.shown_seconds, st.paused_at)
        };
        self.play_btn.set_label(if playing { "❚❚ Pause" } else { "▶ Play" });
        if showing_move {
            self.preview_label
                .set_text(&format!("Playing · {}", Format::timecode(shown.unwrap_or(0.0), 3)));
        } else if let Some(p) = paused {
            self.preview_label
                .set_text(&format!("Paused · {}", Format::timecode(p, 3)));
        }
    }

    fn confirm(&self) {
        if self.state.borrow().answered {
            return;
        }
        self.take_in(&self.start_entry, TrimHandle::Start);
        self.take_in(&self.end_entry, TrimHandle::End);
        self.close(true);
    }

    fn close(&self, confirmed: bool) {
        self.stop_playing();
        let (range, crop, skip_rest) = {
            let mut st = self.state.borrow_mut();
            if st.answered {
                return;
            }
            st.answered = true;
            st.closing.cancel();
            if let Some(c) = st.exact_cancel.take() {
                c.cancel();
            }
            if let Some(id) = st.still_timer.take() {
                id.remove();
            }
            let range = if confirmed {
                st.selection.borrow().to_range(st.file_seconds)
            } else {
                None
            };
            let crop = if confirmed && st.crop_box.area.in_frame(st.video_width, st.video_height).is_some() {
                Some(st.crop_box.area)
            } else {
                None
            };
            (range, crop, st.skip_rest)
        };
        TRIM_DRAIN.with(|slot| *slot.borrow_mut() = None);
        if let Some(cb) = self.on_finished.borrow_mut().take() {
            cb(TrimAnswer {
                confirmed,
                range,
                crop,
                skip_rest,
            });
        }
    }
}

fn fill_strip_pass(
    grabber: &FrameGrabber,
    cancel: &CancelToken,
    duration: f64,
    exact: bool,
    tx: &Sender<TrimEvent>,
) {
    let sem = Arc::new(Semaphore::new(STRIP_AT_ONCE));
    let mut handles = Vec::new();
    for cell in 0..STRIP_CELLS {
        let g = grabber.clone();
        let c = cancel.clone();
        let s = Arc::clone(&sem);
        let tx_c = tx.clone();
        handles.push(thread::spawn(move || {
            s.acquire();
            if !c.is_cancelled() {
                let secs = (cell as f64 + 0.5) / STRIP_CELLS as f64 * duration;
                if let Ok(Some(bmp)) = g.grab(secs, STRIP_HEIGHT, exact, &c) {
                    if let Some((w, h, bgra)) = decode_bmp_to_bgra(&bmp) {
                        let _ = tx_c.send(TrimEvent::StripCell {
                            cell,
                            width: w,
                            height: h,
                            bgra,
                        });
                        wake_trim_ui();
                    }
                }
            }
            s.release();
        }));
    }
    for h in handles {
        let _ = h.join();
    }
}
