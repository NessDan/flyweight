use crate::core::app_settings::AppSettings;
use crate::core::child_process_guard::kill_all;
use crate::core::compressor::{CompressionProgress, CompressionResult, Compressor};
use crate::core::ffmpeg_locator::{FFmpegLocator, FFmpegTools};
use crate::core::formatting::{CliArgs, VideoFiles, WindowSizing};
use crate::core::media_info::MediaInfo;
use crate::core::models::{CustomPreset, EncoderChoice, LevelId, LevelSettings, LevelText, Presets, VideoCodec};
use crate::core::shell_menu::ShellMenu;
use crate::core::single_instance::SingleInstance;
use crate::ui::job::JobState;
use crate::ui::theme;
use crate::ui::trim_panel::{TrimAnswer, TrimPanelWidget};
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::Path;
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

const AUTO_CLOSE_SECONDS: i32 = 8;
const MIN_QUALITY: i32 = 10;
const MAX_QUALITY_OTHER: i32 = 51;
const MAX_QUALITY_AV1: i32 = 63;
const FULL_WINDOW_MIN_WIDTH: i32 = 480;
const WIDE_LAYOUT_WIDTH: i32 = 920;
const SIDE_PANEL_WIDTH: i32 = 460;
const TRIM_WIDTH: i32 = 592;

const CODEC_VALUES: [VideoCodec; 3] = [VideoCodec::Hevc, VideoCodec::H264, VideoCodec::Av1];
const ENCODER_VALUES: [EncoderChoice; 2] = [EncoderChoice::Auto, EncoderChoice::Cpu];
const RESOLUTION_VALUES: [i32; 7] = [0, 2160, 1440, 1080, 720, 480, 360];
const FPS_VALUES: [i32; 4] = [0, 60, 30, 24];
const AUDIO_VALUES: [i32; 6] = [LevelSettings::AUDIO_KEEP, 192, 128, 96, 64, LevelSettings::AUDIO_REMOVE];

enum MainEvent {
    JobProgress(u64, CompressionProgress),
    JobFinished(u64, CompressionResult),
    ProbeFinished(String, Result<MediaInfo, (String, Option<String>)>),
    IpcRequest(CliArgs),
}

thread_local! {
    static MAIN_DRAIN: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

fn wake_main_ui() {
    glib::MainContext::default().invoke(|| {
        MAIN_DRAIN.with(|slot| {
            if let Some(f) = slot.borrow().as_ref() {
                f();
            }
        });
    });
}

struct JobRowWidgets {
    id: u64,
    status_label: gtk4::Label,
    progress_bar: gtk4::ProgressBar,
    show_btn: gtk4::Button,
    details_btn: gtk4::Button,
    cancel_btn: gtk4::Button,
}

struct MainState {
    settings: AppSettings,
    settings_path: std::path::PathBuf,
    tools: Option<FFmpegTools>,
    compressor: Option<Compressor>,
    next_job_id: u64,
    jobs: Vec<JobState>,
    job_rows: Vec<JobRowWidgets>,
    is_compact: bool,
    is_queue_running: bool,
    close_when_queue_stops: bool,
    auto_close_seconds_left: i32,
    auto_close_timer: Option<glib::SourceId>,
    is_pointer_over: bool,
    delete_armed: bool,
    advanced_expanded: bool,
    is_closed: bool,

    to_trim: VecDeque<String>,
    is_asking_trim: bool,
    open_trim: Option<TrimPanelWidget>,
    before_trim_compact: bool,
    before_trim_width: i32,
    before_trim_title: String,
    custom_cards: Vec<(String, gtk4::Button, gtk4::Label, gtk4::Label)>,
    last_builtin_menu_stamp: String,
}

struct MainUi {
    window: gtk4::ApplicationWindow,
    state: RefCell<MainState>,
    is_loading: Cell<bool>,
    tx: Sender<MainEvent>,

    side_slot: gtk4::Box,
    stacked_slot: gtk4::Box,
    missing_banner: gtk4::Box,
    main_controls: gtk4::Box,
    trim_slot: gtk4::Box,
    drop_zones_row: gtk4::Box,
    drop_hint: gtk4::Label,

    light_card: gtk4::Button,
    light_title_lbl: gtk4::Label,
    light_cap_lbl: gtk4::Label,
    balanced_card: gtk4::Button,
    balanced_title_lbl: gtk4::Label,
    balanced_cap_lbl: gtk4::Label,
    maximum_card: gtk4::Button,
    maximum_title_lbl: gtk4::Label,
    maximum_cap_lbl: gtk4::Label,
    custom_cards_grid: gtk4::Grid,
    level_summary: gtk4::Label,
    advanced_toggle: gtk4::Button,
    reset_btn: gtk4::Button,
    delete_preset_btn: gtk4::Button,

    advanced_panel: gtk4::Box,
    preset_name_row: gtk4::Box,
    preset_name_entry: gtk4::Entry,
    codec_dd: gtk4::DropDown,
    encoder_dd: gtk4::DropDown,
    quality_scale: gtk4::Scale,
    quality_value: gtk4::Label,
    resolution_dd: gtk4::DropDown,
    fps_dd: gtk4::DropDown,
    audio_dd: gtk4::DropDown,
    target_size_entry: gtk4::Entry,
    extra_args_entry: gtk4::Entry,
    output_folder_label: gtk4::Label,
    output_folder_clear: gtk4::Button,

    trim_note: gtk4::Label,
    queue_area: gtk4::Box,
    queue_list: gtk4::Box,
    closing_note: gtk4::Label,
}

pub fn build_and_present(app: &gtk4::Application, cli: CliArgs, instance: Rc<RefCell<SingleInstance>>) {
    theme::install_css();

    let settings_path = AppSettings::default_path();
    let settings = AppSettings::load(&settings_path);
    let tools = FFmpegLocator::find();
    let compact = !cli.files.is_empty();

    let window = gtk4::ApplicationWindow::builder()
        .application(app)
        .title("Flyweight")
        .default_width(FULL_WINDOW_MIN_WIDTH)
        .resizable(!compact)
        .build();
    window.add_css_class("flyweight-window");
    window.set_size_request(FULL_WINDOW_MIN_WIDTH, -1);

    let (tx, rx): (Sender<MainEvent>, Receiver<MainEvent>) = mpsc::channel();

    let scroller = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vscrollbar_policy(gtk4::PolicyType::Automatic)
        .propagate_natural_height(true)
        .max_content_height(780)
        .build();

    let page_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 16);
    page_box.set_margin_top(16);
    page_box.set_margin_bottom(10);
    page_box.set_margin_start(16);
    page_box.set_margin_end(16);

    let main_column = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    main_column.set_hexpand(true);

    let side_slot = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    side_slot.set_size_request(SIDE_PANEL_WIDTH, -1);
    side_slot.set_visible(false);

    page_box.append(&main_column);
    page_box.append(&side_slot);
    scroller.set_child(Some(&page_box));
    window.set_child(Some(&scroller));

    // Missing ffmpeg banner
    let missing_banner = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    missing_banner.add_css_class("fw-banner");
    missing_banner.set_visible(tools.is_none());
    let banner_text = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    banner_text.set_hexpand(true);
    let banner_title = gtk4::Label::new(Some("ffmpeg is needed but isn't installed"));
    banner_title.add_css_class("fw-card-title");
    banner_title.set_xalign(0.0);
    let banner_sub = gtk4::Label::new(Some(
        "Install ffmpeg with your package manager (e.g. sudo apt install ffmpeg), then click Check again.",
    ));
    banner_sub.add_css_class("fw-muted");
    banner_sub.set_wrap(true);
    banner_sub.set_xalign(0.0);
    banner_text.append(&banner_title);
    banner_text.append(&banner_sub);
    let recheck_btn = gtk4::Button::with_label("Check again");
    recheck_btn.add_css_class("fw-primary");
    recheck_btn.set_valign(gtk4::Align::Center);
    missing_banner.append(&banner_text);
    missing_banner.append(&recheck_btn);
    main_column.append(&missing_banner);

    // Main controls container
    let main_controls = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    main_controls.set_visible(!compact);
    main_column.append(&main_controls);

    let trim_slot = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    trim_slot.set_visible(false);
    main_controls.append(&trim_slot);

    // Drop zones
    let drop_zones_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let drop_zone = make_drop_zone("↓", "Drop videos here", "or click to choose files", false);
    drop_zone.set_hexpand(true);
    let trim_zone = make_drop_zone("✂", "Trim or crop first", "drop or click", true);
    trim_zone.set_size_request(124, -1);
    trim_zone.set_tooltip_text(Some("Pick the part of a video to keep, or crop its picture, before it's compressed"));
    drop_zones_row.append(&drop_zone);
    drop_zones_row.append(&trim_zone);
    main_controls.append(&drop_zones_row);

    let drop_hint = gtk4::Label::new(Some("That doesn't look like a video, so nothing was added."));
    drop_hint.add_css_class("fw-danger");
    drop_hint.set_xalign(0.0);
    drop_hint.set_visible(false);
    main_controls.append(&drop_hint);

    // Built-in level cards
    let levels_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    levels_row.set_homogeneous(true);
    let (light_card, light_title_lbl, light_cap_lbl) = make_level_card("Light", "Full resolution");
    let (balanced_card, balanced_title_lbl, balanced_cap_lbl) = make_level_card("Balanced", "Up to 1080p");
    let (maximum_card, maximum_title_lbl, maximum_cap_lbl) = make_level_card("Maximum", "720p, 30 fps");
    levels_row.append(&light_card);
    levels_row.append(&balanced_card);
    levels_row.append(&maximum_card);
    main_controls.append(&levels_row);

    // Custom cards 3-column grid
    let custom_cards_grid = gtk4::Grid::new();
    custom_cards_grid.set_column_spacing(8);
    custom_cards_grid.set_row_spacing(8);
    custom_cards_grid.set_column_homogeneous(true);
    main_controls.append(&custom_cards_grid);

    let level_summary = gtk4::Label::new(None);
    level_summary.add_css_class("fw-muted");
    level_summary.set_wrap(true);
    level_summary.set_xalign(0.0);
    main_controls.append(&level_summary);

    // Action bar
    let action_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let advanced_toggle = gtk4::Button::with_label("▸ Advanced options");
    advanced_toggle.add_css_class("fw-link");
    let action_spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    action_spacer.set_hexpand(true);
    let reset_btn = gtk4::Button::with_label("Reset this level");
    reset_btn.add_css_class("fw-link");
    let delete_preset_btn = gtk4::Button::with_label("Delete this preset");
    delete_preset_btn.add_css_class("fw-link");
    let new_preset_btn = gtk4::Button::with_label("+ New preset");
    new_preset_btn.add_css_class("fw-link");
    action_bar.append(&advanced_toggle);
    action_bar.append(&action_spacer);
    action_bar.append(&reset_btn);
    action_bar.append(&delete_preset_btn);
    action_bar.append(&new_preset_btn);
    main_controls.append(&action_bar);

    // Advanced panel
    let stacked_slot = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    main_controls.append(&stacked_slot);

    let advanced_panel = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    advanced_panel.add_css_class("fw-surface");
    advanced_panel.set_margin_top(4);
    advanced_panel.set_visible(false);
    let adv_inner = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    adv_inner.set_margin_top(12);
    adv_inner.set_margin_bottom(12);
    adv_inner.set_margin_start(14);
    adv_inner.set_margin_end(14);
    advanced_panel.append(&adv_inner);
    stacked_slot.append(&advanced_panel);

    let preset_name_entry = gtk4::Entry::new();
    preset_name_entry.set_max_length(40);
    preset_name_entry.set_hexpand(true);
    let preset_name_row = make_field_row("Preset name", &preset_name_entry);
    preset_name_row.set_visible(false);
    adv_inner.append(&preset_name_row);

    let codec_dd = gtk4::DropDown::from_strings(&[
        "H.265: smaller files, plays on most devices",
        "H.264: bigger files, plays on everything",
        "AV1: smallest files, newer devices only",
    ]);
    codec_dd.set_hexpand(true);
    adv_inner.append(&make_field_row("Format", &codec_dd));

    let encoder_dd = gtk4::DropDown::from_strings(&[
        "Graphics card: fast, leaves your PC free",
        "Processor: smaller files, but slower and busier",
    ]);
    encoder_dd.set_hexpand(true);
    adv_inner.append(&make_field_row("Encode with", &encoder_dd));

    let quality_row_ctrl = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    quality_row_ctrl.set_hexpand(true);
    let smaller_lbl = gtk4::Label::new(Some("Smaller"));
    smaller_lbl.add_css_class("fw-muted");
    let quality_scale = gtk4::Scale::with_range(
        gtk4::Orientation::Horizontal,
        MIN_QUALITY as f64,
        MAX_QUALITY_OTHER as f64,
        1.0,
    );
    quality_scale.set_draw_value(false);
    quality_scale.set_digits(0);
    quality_scale.set_hexpand(true);
    let better_lbl = gtk4::Label::new(Some("Better"));
    better_lbl.add_css_class("fw-muted");
    let quality_value = gtk4::Label::new(Some("34"));
    quality_value.add_css_class("fw-muted");
    quality_value.set_width_chars(3);
    quality_row_ctrl.append(&smaller_lbl);
    quality_row_ctrl.append(&quality_scale);
    quality_row_ctrl.append(&better_lbl);
    quality_row_ctrl.append(&quality_value);
    adv_inner.append(&make_field_row("Quality", &quality_row_ctrl));

    let resolution_dd = gtk4::DropDown::from_strings(&[
        "Same as original",
        "4K (2160p)",
        "1440p",
        "1080p",
        "720p",
        "480p",
        "360p",
    ]);
    resolution_dd.set_hexpand(true);
    adv_inner.append(&make_field_row("Max resolution", &resolution_dd));

    let fps_dd = gtk4::DropDown::from_strings(&["Same as original", "60 fps", "30 fps", "24 fps"]);
    fps_dd.set_hexpand(true);
    adv_inner.append(&make_field_row("Frame rate", &fps_dd));

    let audio_dd = gtk4::DropDown::from_strings(&[
        "Keep original",
        "192 kbps",
        "128 kbps",
        "96 kbps",
        "64 kbps",
        "Remove audio",
    ]);
    audio_dd.set_hexpand(true);
    adv_inner.append(&make_field_row("Audio", &audio_dd));

    let fit_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let target_size_entry = gtk4::Entry::new();
    target_size_entry.set_width_chars(6);
    let mb_lbl = gtk4::Label::new(Some("MB (leave empty for no limit)"));
    mb_lbl.add_css_class("fw-muted");
    fit_box.append(&target_size_entry);
    fit_box.append(&mb_lbl);
    adv_inner.append(&make_field_row("Fit under", &fit_box));

    let extra_args_entry = gtk4::Entry::new();
    extra_args_entry.add_css_class("fw-mono");
    extra_args_entry.set_hexpand(true);
    adv_inner.append(&make_field_row("Extra ffmpeg options", &extra_args_entry));

    let folder_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    folder_box.set_hexpand(true);
    let output_folder_label = gtk4::Label::new(Some("Same folder as the original"));
    output_folder_label.set_xalign(0.0);
    output_folder_label.set_hexpand(true);
    output_folder_label.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    let output_folder_clear = gtk4::Button::with_label("Clear");
    output_folder_clear.add_css_class("fw-link");
    let output_folder_change = gtk4::Button::with_label("Change…");
    output_folder_change.add_css_class("fw-link");
    folder_box.append(&output_folder_label);
    folder_box.append(&output_folder_clear);
    folder_box.append(&output_folder_change);
    adv_inner.append(&make_field_row("Save to", &folder_box));

    // Right-click menu integration shortcut in Advanced panel
    let menu_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let install_menu_btn = gtk4::Button::with_label("Install file manager menu");
    install_menu_btn.add_css_class("fw-link");
    let remove_menu_btn = gtk4::Button::with_label("Remove");
    remove_menu_btn.add_css_class("fw-link");
    menu_box.append(&install_menu_btn);
    menu_box.append(&remove_menu_btn);
    adv_inner.append(&make_field_row("Right-click menu", &menu_box));

    // Trim opening note + queue area
    let trim_note = gtk4::Label::new(None);
    trim_note.add_css_class("fw-muted");
    trim_note.set_xalign(0.0);
    trim_note.set_visible(false);
    main_column.append(&trim_note);

    let queue_area = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    queue_area.set_visible(false);
    let queue_list = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    let closing_note = gtk4::Label::new(None);
    closing_note.add_css_class("fw-muted");
    closing_note.set_xalign(0.0);
    closing_note.set_visible(false);
    queue_area.append(&queue_list);
    queue_area.append(&closing_note);
    main_column.append(&queue_area);

    let compressor = tools.clone().map(Compressor::new);
    let restored_w = WindowSizing::width(settings.window_width, FULL_WINDOW_MIN_WIDTH as f64, 3840.0);
    if !compact {
        if let Some(w) = restored_w {
            window.set_default_size(w as i32, -1);
        }
    }

    let last_builtin_menu_stamp = builtin_menu_stamp(&settings);
    let ui = Rc::new(MainUi {
        window: window.clone(),
        state: RefCell::new(MainState {
            settings,
            settings_path,
            tools,
            compressor,
            next_job_id: 1,
            jobs: Vec::new(),
            job_rows: Vec::new(),
            is_compact: compact,
            is_queue_running: false,
            close_when_queue_stops: false,
            auto_close_seconds_left: 0,
            auto_close_timer: None,
            is_pointer_over: false,
            delete_armed: false,
            advanced_expanded: false,
            is_closed: false,
            to_trim: VecDeque::new(),
            is_asking_trim: false,
            open_trim: None,
            before_trim_compact: false,
            before_trim_width: FULL_WINDOW_MIN_WIDTH,
            before_trim_title: "Flyweight".into(),
            custom_cards: Vec::new(),
            last_builtin_menu_stamp,
        }),
        is_loading: Cell::new(false),
        tx: tx.clone(),
        side_slot,
        stacked_slot,
        missing_banner,
        main_controls,
        trim_slot,
        drop_zones_row,
        drop_hint,
        light_card: light_card.clone(),
        light_title_lbl,
        light_cap_lbl,
        balanced_card: balanced_card.clone(),
        balanced_title_lbl,
        balanced_cap_lbl,
        maximum_card: maximum_card.clone(),
        maximum_title_lbl,
        maximum_cap_lbl,
        custom_cards_grid,
        level_summary,
        advanced_toggle: advanced_toggle.clone(),
        reset_btn: reset_btn.clone(),
        delete_preset_btn: delete_preset_btn.clone(),
        advanced_panel,
        preset_name_row,
        preset_name_entry: preset_name_entry.clone(),
        codec_dd: codec_dd.clone(),
        encoder_dd: encoder_dd.clone(),
        quality_scale: quality_scale.clone(),
        quality_value,
        resolution_dd: resolution_dd.clone(),
        fps_dd: fps_dd.clone(),
        audio_dd: audio_dd.clone(),
        target_size_entry: target_size_entry.clone(),
        extra_args_entry: extra_args_entry.clone(),
        output_folder_label,
        output_folder_clear: output_folder_clear.clone(),
        trim_note,
        queue_area,
        queue_list,
        closing_note,
    });

    // Wire events
    let ui_ev = Rc::clone(&ui);
    MAIN_DRAIN.with(|slot| {
        *slot.borrow_mut() = Some(Box::new(move || {
            while let Ok(ev) = rx.try_recv() {
                ui_ev.handle_event(ev);
            }
        }));
    });

    // SingleInstance IPC listener
    let tx_ipc = tx.clone();
    instance.borrow().start_listening(move |msg| {
        let _ = tx_ipc.send(MainEvent::IpcRequest(CliArgs::from_message(&msg)));
        wake_main_ui();
    });

    // Hover tracking for auto-close pause
    let hover = gtk4::EventControllerMotion::new();
    let ui_h1 = Rc::clone(&ui);
    hover.connect_enter(move |_, _, _| ui_h1.state.borrow_mut().is_pointer_over = true);
    let ui_h2 = Rc::clone(&ui);
    hover.connect_leave(move |_| ui_h2.state.borrow_mut().is_pointer_over = false);
    window.add_controller(hover);

    // Wide layout detection on width change
    let ui_w = Rc::clone(&ui);
    window.connect_notify_local(Some("default-width"), move |win, _| {
        ui_w.arrange_for_width(win.width().max(win.default_width()));
    });

    // Drag & drop on main window and trim zone
    attach_drop_target(&drop_zone, Rc::clone(&ui), false);
    attach_drop_target(&trim_zone, Rc::clone(&ui), true);
    attach_drop_target(&window, Rc::clone(&ui), false);

    let ui_dz = Rc::clone(&ui);
    drop_zone.connect_clicked(move |_| ui_dz.choose_files(false));
    let ui_tz = Rc::clone(&ui);
    trim_zone.connect_clicked(move |_| ui_tz.choose_files(true));

    let ui_rc = Rc::clone(&ui);
    recheck_btn.connect_clicked(move |_| ui_rc.set_tools(FFmpegLocator::find()));

    let ui_l = Rc::clone(&ui);
    light_card.connect_clicked(move |_| ui_l.select_level(LevelId::Light));
    let ui_b = Rc::clone(&ui);
    balanced_card.connect_clicked(move |_| ui_b.select_level(LevelId::Balanced));
    let ui_m = Rc::clone(&ui);
    maximum_card.connect_clicked(move |_| ui_m.select_level(LevelId::Maximum));

    let ui_adv = Rc::clone(&ui);
    advanced_toggle.connect_clicked(move |_| ui_adv.toggle_advanced());
    let ui_rst = Rc::clone(&ui);
    reset_btn.connect_clicked(move |_| ui_rst.reset_level());
    let ui_del = Rc::clone(&ui);
    delete_preset_btn.connect_clicked(move |_| ui_del.delete_preset());
    let ui_new = Rc::clone(&ui);
    new_preset_btn.connect_clicked(move |_| ui_new.new_preset());

    let ui_pn = Rc::clone(&ui);
    preset_name_entry.connect_changed(move |e| ui_pn.on_preset_name_changed(e.text().as_str()));
    let ui_cd = Rc::clone(&ui);
    codec_dd.connect_selected_notify(move |_| ui_cd.on_codec_changed());
    let ui_en = Rc::clone(&ui);
    encoder_dd.connect_selected_notify(move |_| ui_en.read_panel());
    let ui_qs = Rc::clone(&ui);
    quality_scale.connect_value_changed(move |_| ui_qs.read_panel());
    let ui_rs = Rc::clone(&ui);
    resolution_dd.connect_selected_notify(move |_| ui_rs.read_panel());
    let ui_fp = Rc::clone(&ui);
    fps_dd.connect_selected_notify(move |_| ui_fp.read_panel());
    let ui_au = Rc::clone(&ui);
    audio_dd.connect_selected_notify(move |_| ui_au.read_panel());
    let ui_ts = Rc::clone(&ui);
    target_size_entry.connect_changed(move |_| ui_ts.read_panel());
    let ui_ea = Rc::clone(&ui);
    extra_args_entry.connect_changed(move |_| ui_ea.read_panel());

    let ui_oc = Rc::clone(&ui);
    output_folder_clear.connect_clicked(move |_| {
        ui_oc.state.borrow_mut().settings.output_folder = None;
        ui_oc.save();
        ui_oc.refresh_output_folder();
    });
    let ui_of = Rc::clone(&ui);
    output_folder_change.connect_clicked(move |_| ui_of.choose_output_folder());

    let ui_im = Rc::clone(&ui);
    install_menu_btn.connect_clicked(move |_| ui_im.install_menus());
    let ui_rm = Rc::clone(&ui);
    remove_menu_btn.connect_clicked(move |_| ui_rm.remove_menus());

    // Close confirmation while jobs are running
    let ui_cl = Rc::clone(&ui);
    window.connect_close_request(move |_| ui_cl.on_close_request());

    let ui_dest = Rc::clone(&ui);
    window.connect_destroy(move |_| {
        let mut st = ui_dest.state.borrow_mut();
        st.is_closed = true;
        if let Some(id) = st.auto_close_timer.take() {
            id.remove();
        }
        st.to_trim.clear();
        if let Some(trim) = st.open_trim.take() {
            trim.force_close();
        }
        drop(st);
        MAIN_DRAIN.with(|slot| *slot.borrow_mut() = None);
        kill_all();
    });

    ui.rebuild_custom_cards();
    ui.sync_cards();
    ui.load_level_into_panel();
    ui.refresh_output_folder();

    window.present();

    if compact && cli.trim {
        ui.trim_first(&cli.files);
    } else if compact {
        ui.add_paths(&cli.files, cli.level, cli.preset_id.as_deref());
    }
}

impl MainUi {
    fn handle_event(self: &Rc<Self>, ev: MainEvent) {
        match ev {
            MainEvent::JobProgress(id, p) => {
                let mut st = self.state.borrow_mut();
                if let Some(job) = st.jobs.iter_mut().find(|j| j.id == id) {
                    job.apply_progress(&p);
                }
                refresh_job_row(&st, id);
            }
            MainEvent::JobFinished(id, result) => {
                {
                    let mut st = self.state.borrow_mut();
                    if let Some(job) = st.jobs.iter_mut().find(|j| j.id == id) {
                        job.apply_result(result);
                    }
                    refresh_job_row(&st, id);
                }
                self.run_next_job();
            }
            MainEvent::ProbeFinished(file, res) => {
                self.trim_note.set_visible(false);
                if self.state.borrow().is_closed {
                    return;
                }
                match res {
                    Err((msg, details)) => {
                        let settings = self.state.borrow().settings.selected();
                        let id = self.append_job(file, settings, None, None);
                        {
                            let mut st = self.state.borrow_mut();
                            if let Some(job) = st.jobs.iter_mut().find(|j| j.id == id) {
                                job.apply_result(CompressionResult::failed(msg, details));
                            }
                            refresh_job_row(&st, id);
                        }
                        self.ask_next_trim();
                    }
                    Ok(media) => {
                        if media.picture_seconds() <= 0.0 {
                            let settings = self.state.borrow().settings.selected();
                            let id = self.append_job(file, settings, None, None);
                            {
                                let mut st = self.state.borrow_mut();
                                if let Some(job) = st.jobs.iter_mut().find(|j| j.id == id) {
                                    job.apply_result(CompressionResult::failed(
                                        "This video doesn't say how long it is, so it can't be trimmed or cropped here. Dropped on the main area, it can still be compressed.",
                                        None,
                                    ));
                                }
                                refresh_job_row(&st, id);
                            }
                            self.ask_next_trim();
                            return;
                        }
                        self.put_up_trim(file, media);
                    }
                }
            }
            MainEvent::IpcRequest(req) => {
                if !req.files.is_empty() && req.trim {
                    self.trim_first(&req.files);
                } else if !req.files.is_empty() {
                    self.add_paths(&req.files, req.level, req.preset_id.as_deref());
                } else {
                    {
                        let mut st = self.state.borrow_mut();
                        if st.open_trim.is_some() {
                            st.before_trim_compact = false;
                        }
                    }
                    self.set_compact(false);
                    self.window.present();
                }
            }
        }
    }

    fn add_paths(self: &Rc<Self>, paths: &[String], level: Option<LevelId>, preset_id: Option<&str>) {
        let files = VideoFiles::expand(paths);
        if files.is_empty() {
            if self.state.borrow().jobs.is_empty() {
                self.set_compact(false);
            }
            self.drop_hint.set_visible(true);
            return;
        }
        self.drop_hint.set_visible(false);
        let chosen = {
            let st = self.state.borrow();
            st.settings
                .find_custom(preset_id)
                .map(|c| c.settings.clone())
                .or_else(|| level.map(|l| st.settings.get(l)))
                .unwrap_or_else(|| st.settings.selected())
        };
        for file in files {
            self.append_job(file, chosen.clone(), None, None);
        }
        self.run_queue();
    }

    fn append_job(
        self: &Rc<Self>,
        path: String,
        settings: LevelSettings,
        trim: Option<crate::core::trim_crop::TrimRange>,
        crop: Option<crate::core::trim_crop::CropArea>,
    ) -> u64 {
        let id = {
            let mut st = self.state.borrow_mut();
            let id = st.next_job_id;
            st.next_job_id += 1;
            let job = JobState::new(id, path, settings, trim, crop);
            let label = job.label();
            let tooltip = job.input_path.clone();
            st.jobs.push(job);

            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
            row.add_css_class("fw-job-row");

            let left = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
            left.set_hexpand(true);
            let title_lbl = gtk4::Label::new(Some(&label));
            title_lbl.add_css_class("fw-card-title");
            title_lbl.set_xalign(0.0);
            title_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            title_lbl.set_tooltip_text(Some(&tooltip));
            let status_label = gtk4::Label::new(Some("Waiting…"));
            status_label.add_css_class("fw-muted");
            status_label.set_xalign(0.0);
            status_label.set_wrap(true);
            let progress_bar = gtk4::ProgressBar::new();
            progress_bar.set_visible(false);
            progress_bar.set_margin_top(4);
            left.append(&title_lbl);
            left.append(&status_label);
            left.append(&progress_bar);

            let right = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            right.set_valign(gtk4::Align::Center);
            let show_btn = gtk4::Button::with_label("Show in folder");
            show_btn.add_css_class("fw-link");
            show_btn.set_visible(false);
            let details_btn = gtk4::Button::with_label("Details");
            details_btn.add_css_class("fw-link");
            details_btn.set_visible(false);
            let cancel_btn = gtk4::Button::with_label("×");
            cancel_btn.add_css_class("fw-link");
            cancel_btn.set_tooltip_text(Some("Cancel"));

            right.append(&show_btn);
            right.append(&details_btn);
            right.append(&cancel_btn);
            row.append(&left);
            row.append(&right);
            self.queue_list.append(&row);
            self.queue_area.set_visible(true);

            let ui_sh = Rc::clone(self);
            show_btn.connect_clicked(move |_| {
                if let Some(p) = ui_sh
                    .state
                    .borrow()
                    .jobs
                    .iter()
                    .find(|j| j.id == id)
                    .and_then(|j| j.result_path.clone())
                {
                    reveal_in_file_manager(&p);
                }
            });

            let ui_dt = Rc::clone(self);
            details_btn.connect_clicked(move |_| {
                if let Some(d) = ui_dt
                    .state
                    .borrow()
                    .jobs
                    .iter()
                    .find(|j| j.id == id)
                    .and_then(|j| j.details.clone())
                {
                    let dlg = gtk4::AlertDialog::builder()
                        .message("What ffmpeg said")
                        .detail(&d)
                        .build();
                    dlg.set_buttons(&["OK"]);
                    dlg.show(Some(&ui_dt.window));
                }
            });

            let ui_cn = Rc::clone(self);
            cancel_btn.connect_clicked(move |_| {
                let mut st = ui_cn.state.borrow_mut();
                if let Some(job) = st.jobs.iter_mut().find(|j| j.id == id) {
                    job.cancel();
                }
                refresh_job_row(&st, id);
            });

            st.job_rows.push(JobRowWidgets {
                id,
                status_label,
                progress_bar,
                show_btn,
                details_btn,
                cancel_btn,
            });
            id
        };
        id
    }

    fn run_queue(self: &Rc<Self>) {
        let should_start = {
            let mut st = self.state.borrow_mut();
            if st.is_queue_running || st.compressor.is_none() {
                false
            } else {
                st.is_queue_running = true;
                true
            }
        };
        if should_start {
            self.stop_auto_close();
            self.run_next_job();
        }
    }

    fn run_next_job(self: &Rc<Self>) {
        let next = {
            let mut st = self.state.borrow_mut();
            let comp = st.compressor.clone();
            let folder = st.settings.output_folder.clone();
            if let (Some(comp), Some(job)) = (comp, st.jobs.iter_mut().find(|j| !j.is_finished)) {
                job.mark_started();
                let tuple = (
                    comp,
                    job.id,
                    job.input_path.clone(),
                    job.settings.clone(),
                    folder,
                    job.cancel_token.clone(),
                    job.trim,
                    job.crop,
                );
                let id = job.id;
                refresh_job_row(&st, id);
                Some(tuple)
            } else {
                st.is_queue_running = false;
                None
            }
        };

        let Some((comp, id, input, settings, folder, cancel, trim, crop)) = next else {
            self.on_queue_stopped();
            return;
        };

        let tx = self.tx.clone();
        thread::spawn(move || {
            let tx_p = tx.clone();
            let result = comp.run(
                &input,
                &settings,
                folder.as_deref(),
                move |p| {
                    let _ = tx_p.send(MainEvent::JobProgress(id, p));
                    wake_main_ui();
                },
                &cancel,
                trim,
                crop,
            );
            let _ = tx.send(MainEvent::JobFinished(id, result));
            wake_main_ui();
        });
    }

    fn on_queue_stopped(self: &Rc<Self>) {
        let (close_now, start_auto) = {
            let st = self.state.borrow();
            (
                st.close_when_queue_stops,
                st.is_compact
                    && !st.is_asking_trim
                    && st.to_trim.is_empty()
                    && st.jobs.iter().all(|j| !j.failed),
            )
        };
        if close_now {
            self.window.destroy();
        } else if start_auto {
            self.start_auto_close();
        }
    }

    fn start_auto_close(self: &Rc<Self>) {
        self.stop_auto_close();
        self.state.borrow_mut().auto_close_seconds_left = AUTO_CLOSE_SECONDS;
        self.closing_note
            .set_text(&format!("All done. Closing in {AUTO_CLOSE_SECONDS}s."));
        self.closing_note.set_visible(true);

        let ui = Rc::clone(self);
        let id = glib::timeout_add_local(Duration::from_secs(1), move || {
            let left = {
                let mut st = ui.state.borrow_mut();
                st.auto_close_seconds_left = if st.is_pointer_over {
                    AUTO_CLOSE_SECONDS
                } else {
                    st.auto_close_seconds_left - 1
                };
                st.auto_close_seconds_left
            };
            if left <= 0 {
                ui.state.borrow_mut().auto_close_timer = None;
                ui.window.destroy();
                return glib::ControlFlow::Break;
            }
            ui.closing_note
                .set_text(&format!("All done. Closing in {left}s."));
            glib::ControlFlow::Continue
        });
        self.state.borrow_mut().auto_close_timer = Some(id);
    }

    fn stop_auto_close(&self) {
        if let Some(id) = self.state.borrow_mut().auto_close_timer.take() {
            id.remove();
        }
        self.closing_note.set_visible(false);
    }

    fn on_close_request(self: &Rc<Self>) -> glib::Propagation {
        self.remember_width();
        let has_unfinished = self.state.borrow().jobs.iter().any(|j| !j.is_finished);
        if !has_unfinished {
            return glib::Propagation::Proceed;
        }
        let dlg = gtk4::AlertDialog::builder()
            .message("Stop compressing and close?")
            .detail("Your original videos aren't affected.")
            .cancel_button(1)
            .default_button(1)
            .build();
        dlg.set_buttons(&["Stop and close", "Keep going"]);
        let ui = Rc::clone(self);
        dlg.choose(Some(&self.window), gio::Cancellable::NONE, move |res| {
            if res == Ok(0) {
                let running = {
                    let mut st = ui.state.borrow_mut();
                    let ids: Vec<u64> = st
                        .jobs
                        .iter_mut()
                        .filter(|j| !j.is_finished)
                        .map(|j| {
                            j.cancel();
                            j.id
                        })
                        .collect();
                    for id in ids {
                        refresh_job_row(&st, id);
                    }
                    if st.is_queue_running {
                        st.close_when_queue_stops = true;
                        true
                    } else {
                        false
                    }
                };
                if !running {
                    ui.window.destroy();
                }
            }
        });
        glib::Propagation::Stop
    }

    // ---- Trim flow ----

    fn trim_first(self: &Rc<Self>, paths: &[String]) {
        let files = VideoFiles::expand(paths);
        if files.is_empty() {
            if self.state.borrow().jobs.is_empty() {
                self.set_compact(false);
            }
            self.drop_hint.set_visible(true);
            return;
        }
        self.drop_hint.set_visible(false);
        {
            let mut st = self.state.borrow_mut();
            for f in files {
                st.to_trim.push_back(f);
            }
        }
        self.stop_auto_close();
        self.show_how_many_wait();
        if self.state.borrow().tools.is_none() {
            self.set_compact(false);
            return;
        }
        if !self.state.borrow().is_asking_trim {
            self.state.borrow_mut().is_asking_trim = true;
            self.ask_next_trim();
        }
    }

    fn ask_next_trim(self: &Rc<Self>) {
        let next = {
            let mut st = self.state.borrow_mut();
            if st.is_closed {
                st.is_asking_trim = false;
                return;
            }
            match (st.to_trim.pop_front(), st.compressor.clone()) {
                (Some(f), Some(c)) => Some((f, c)),
                _ => {
                    st.is_asking_trim = false;
                    None
                }
            }
        };

        let Some((file, comp)) = next else {
            self.after_trims_answered();
            return;
        };

        let name = Path::new(&file)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&file);
        self.trim_note.set_text(&format!("Opening {name}…"));
        self.trim_note.set_visible(true);

        let tx = self.tx.clone();
        thread::spawn(move || {
            let res = comp
                .probe_video(&file)
                .map_err(|e| (e.message, e.details));
            let _ = tx.send(MainEvent::ProbeFinished(file, res));
            wake_main_ui();
        });
    }

    fn put_up_trim(self: &Rc<Self>, file: String, media: MediaInfo) {
        let tools = match self.state.borrow().tools.clone() {
            Some(t) => t,
            None => return,
        };
        let first_trim = self.state.borrow().open_trim.is_none();
        if first_trim {
            let was_compact = self.state.borrow().is_compact;
            {
                let mut st = self.state.borrow_mut();
                st.before_trim_compact = was_compact;
                st.before_trim_title = self
                    .window
                    .title()
                    .map(|t| t.to_string())
                    .unwrap_or_else(|| "Flyweight".into());
                st.before_trim_width = self.window.width().max(FULL_WINDOW_MIN_WIDTH);
            }
            if was_compact {
                self.set_compact(false);
            }
            self.drop_zones_row.set_visible(false);
            self.trim_slot.set_visible(true);
            let adv = self.state.borrow().advanced_expanded;
            let needed = if adv { TRIM_WIDTH + SIDE_PANEL_WIDTH } else { TRIM_WIDTH };
            self.window.set_default_size(needed.max(self.window.width()), -1);
            self.arrange_for_width(needed.max(self.window.width()));
        }

        while let Some(child) = self.trim_slot.first_child() {
            self.trim_slot.remove(&child);
        }

        let ui = Rc::clone(self);
        let file_clone = file.clone();
        let panel = TrimPanelWidget::new(file, media, tools, move |answer: TrimAnswer| {
            {
                let mut st = ui.state.borrow_mut();
                st.open_trim = None;
                if answer.skip_rest {
                    st.to_trim.clear();
                }
            }
            if answer.confirmed {
                let settings = ui.state.borrow().settings.selected();
                ui.append_job(file_clone, settings, answer.range, answer.crop);
                ui.run_queue();
            }
            ui.ask_next_trim();
        });
        self.trim_slot.append(&panel.widget);
        self.state.borrow_mut().open_trim = Some(panel);
        self.show_how_many_wait();
        self.window.present();
    }

    fn after_trims_answered(self: &Rc<Self>) {
        if self.state.borrow().is_closed {
            return;
        }
        while let Some(child) = self.trim_slot.first_child() {
            self.trim_slot.remove(&child);
        }
        self.trim_slot.set_visible(false);
        self.drop_zones_row.set_visible(true);

        let (before_compact, before_width, before_title, no_jobs, running) = {
            let st = self.state.borrow();
            (
                st.before_trim_compact,
                st.before_trim_width,
                st.before_trim_title.clone(),
                st.jobs.is_empty(),
                st.is_queue_running,
            )
        };
        self.window.set_title(Some(&before_title));
        if before_compact {
            self.set_compact(true);
            if no_jobs {
                self.window.destroy();
                return;
            }
        } else {
            self.window.set_default_size(before_width, -1);
            self.arrange_for_width(before_width);
        }
        if !running {
            self.on_queue_stopped();
        }
    }

    fn show_how_many_wait(&self) {
        let st = self.state.borrow();
        let Some(trim) = &st.open_trim else { return };
        let waiting = st.to_trim.len();
        trim.show_waiting(waiting);
        let more = if waiting > 0 {
            format!(" · {waiting} more after this")
        } else {
            String::new()
        };
        self.window
            .set_title(Some(&format!("{} · trimming {}{more}", st.before_trim_title, trim.file_name)));
    }

    // ---- Tools & Layout ----

    fn set_tools(self: &Rc<Self>, tools: Option<FFmpegTools>) {
        let (has_jobs, has_trims) = {
            let mut st = self.state.borrow_mut();
            st.compressor = tools.clone().map(Compressor::new);
            st.tools = tools;
            (
                st.tools.is_some() && !st.jobs.is_empty(),
                st.tools.is_some() && !st.to_trim.is_empty(),
            )
        };
        self.missing_banner.set_visible(self.state.borrow().tools.is_none());
        if has_jobs {
            self.run_queue();
        }
        if has_trims && !self.state.borrow().is_asking_trim {
            self.state.borrow_mut().is_asking_trim = true;
            self.ask_next_trim();
        }
    }

    fn set_compact(&self, compact: bool) {
        self.state.borrow_mut().is_compact = compact;
        self.main_controls.set_visible(!compact);
        self.window.set_resizable(!compact);
        if compact {
            self.window.set_default_size(FULL_WINDOW_MIN_WIDTH, -1);
        } else {
            self.stop_auto_close();
        }
        self.arrange_for_width(self.window.width().max(FULL_WINDOW_MIN_WIDTH));
    }

    fn arrange_for_width(&self, width: i32) {
        let (compact, expanded) = {
            let st = self.state.borrow();
            (st.is_compact, st.advanced_expanded)
        };
        let wide = !compact && width >= WIDE_LAYOUT_WIDTH;
        let show_side = wide && expanded;
        let target = if wide { &self.side_slot } else { &self.stacked_slot };

        if self.advanced_panel.parent().as_ref() != Some(target.upcast_ref::<gtk4::Widget>()) {
            if let Some(prev) = self.advanced_panel.parent().and_downcast::<gtk4::Box>() {
                prev.remove(&self.advanced_panel);
            }
            target.append(&self.advanced_panel);
        }
        self.side_slot.set_visible(show_side);
    }

    fn remember_width(&self) {
        let mut st = self.state.borrow_mut();
        if st.is_compact || st.open_trim.is_some() {
            return;
        }
        let width = self.window.width() as f64;
        let chosen = if width > FULL_WINDOW_MIN_WIDTH as f64 { width } else { 0.0 };
        let remembered = if st.settings.window_width > FULL_WINDOW_MIN_WIDTH as f64 {
            st.settings.window_width
        } else {
            0.0
        };
        if (chosen - remembered).abs() >= 1.0 {
            st.settings.window_width = chosen;
            let path = st.settings_path.clone();
            let _ = st.settings.save(&path);
        }
    }

    // ---- Levels & Presets ----

    fn select_level(&self, level: LevelId) {
        self.state.borrow_mut().settings.select_level(level);
        self.after_selection_changed();
    }

    fn select_custom(&self, id: String) {
        self.state.borrow_mut().settings.select_custom(id);
        self.after_selection_changed();
    }

    fn after_selection_changed(&self) {
        self.disarm_delete();
        self.sync_cards();
        self.save();
        self.load_level_into_panel();
    }

    fn sync_cards(&self) {
        let st = self.state.borrow();
        let custom_id = st.settings.selected_custom_id.as_deref();
        let sel = st.settings.selected_level;
        set_selected(&self.light_card, custom_id.is_none() && sel == LevelId::Light);
        set_selected(&self.balanced_card, custom_id.is_none() && sel == LevelId::Balanced);
        set_selected(&self.maximum_card, custom_id.is_none() && sel == LevelId::Maximum);
        for (id, btn, _, _) in &st.custom_cards {
            set_selected(btn, custom_id == Some(id.as_str()));
        }
    }

    fn rebuild_custom_cards(self: &Rc<Self>) {
        while let Some(child) = self.custom_cards_grid.first_child() {
            self.custom_cards_grid.remove(&child);
        }
        let presets: Vec<CustomPreset> = self.state.borrow().settings.custom_presets.clone();
        self.custom_cards_grid.set_visible(!presets.is_empty());

        let mut cards = Vec::new();
        for (idx, preset) in presets.iter().enumerate() {
            let (btn, title_lbl, cap_lbl) = make_level_card(&preset.name, &LevelText::caption(&preset.settings));
            btn.set_tooltip_text(Some(&preset.name));
            let ui_c = Rc::clone(self);
            let pid = preset.id.clone();
            btn.connect_clicked(move |_| ui_c.select_custom(pid.clone()));
            self.custom_cards_grid
                .attach(&btn, (idx % 3) as i32, (idx / 3) as i32, 1, 1);
            cards.push((preset.id.clone(), btn, title_lbl, cap_lbl));
        }
        self.state.borrow_mut().custom_cards = cards;
    }

    fn new_preset(self: &Rc<Self>) {
        let preset = {
            let mut st = self.state.borrow_mut();
            let name = st.settings.suggest_preset_name();
            let copy = st.settings.selected();
            let preset = st.settings.add_custom(name, copy);
            st.settings.select_custom(preset.id.clone());
            preset
        };
        self.rebuild_custom_cards();
        self.after_selection_changed();
        self.sync_shell_menus();
        if !self.state.borrow().advanced_expanded {
            self.toggle_advanced();
        }
        self.preset_name_entry.grab_focus();
        self.preset_name_entry.select_region(0, -1);
        let _ = preset;
    }

    fn on_preset_name_changed(&self, typed: &str) {
        if self.is_loading.get() {
            return;
        }
        let updated = {
            let mut st = self.state.borrow_mut();
            let Some(id) = st.settings.selected_custom_id.clone() else {
                return;
            };
            let clean = typed.trim();
            let name = if clean.is_empty() { "Untitled".to_string() } else { clean.to_string() };
            st.settings.rename_custom(&id, name.clone());
            if let Some((_, btn, title_lbl, _)) = st.custom_cards.iter().find(|(cid, _, _, _)| cid == &id) {
                title_lbl.set_text(&name);
                btn.set_tooltip_text(Some(&name));
            }
            true
        };
        if updated {
            self.save();
            self.sync_shell_menus();
        }
    }

    fn delete_preset(self: &Rc<Self>) {
        let armed = self.state.borrow().delete_armed;
        if !armed {
            self.state.borrow_mut().delete_armed = true;
            self.delete_preset_btn.set_label("Click again to delete");
            return;
        }
        {
            let mut st = self.state.borrow_mut();
            let id = st.settings.selected_custom_id.clone();
            st.settings.remove_custom(id.as_deref());
        }
        self.rebuild_custom_cards();
        self.after_selection_changed();
        self.sync_shell_menus();
    }

    fn disarm_delete(&self) {
        self.state.borrow_mut().delete_armed = false;
        self.delete_preset_btn.set_label("Delete this preset");
    }

    fn reset_level(&self) {
        {
            let mut st = self.state.borrow_mut();
            let sel = st.settings.selected_level;
            st.settings.reset(sel);
        }
        self.save();
        self.load_level_into_panel();
        self.sync_builtin_menu_if_changed();
    }

    fn toggle_advanced(&self) {
        let expanded = {
            let mut st = self.state.borrow_mut();
            st.advanced_expanded = !st.advanced_expanded;
            st.advanced_expanded
        };
        self.advanced_toggle
            .set_label(if expanded { "▾ Advanced options" } else { "▸ Advanced options" });
        self.advanced_panel.set_visible(expanded);
        let width = if self.state.borrow().open_trim.is_some() {
            let target = if expanded { TRIM_WIDTH + SIDE_PANEL_WIDTH } else { TRIM_WIDTH };
            self.window.set_default_size(target, -1);
            target
        } else {
            self.window.width().max(FULL_WINDOW_MIN_WIDTH)
        };
        self.arrange_for_width(width);
    }

    fn load_level_into_panel(&self) {
        let (level, custom_name) = {
            let st = self.state.borrow();
            (
                st.settings.selected(),
                st.settings
                    .find_custom(st.settings.selected_custom_id.as_deref())
                    .map(|c| c.name.clone()),
            )
        };
        self.is_loading.set(true);
        self.preset_name_entry.set_text(custom_name.as_deref().unwrap_or(""));
        self.codec_dd
            .set_selected(CODEC_VALUES.iter().position(|&c| c == level.codec).unwrap_or(0) as u32);
        self.encoder_dd
            .set_selected(ENCODER_VALUES.iter().position(|&e| e == level.encoder).unwrap_or(0) as u32);

        let max_q = if level.codec == VideoCodec::Av1 { MAX_QUALITY_AV1 } else { MAX_QUALITY_OTHER };
        self.quality_scale.set_range(MIN_QUALITY as f64, max_q as f64);
        self.quality_scale
            .set_value((max_q + MIN_QUALITY - level.quality) as f64);

        self.resolution_dd.set_selected(
            RESOLUTION_VALUES
                .iter()
                .position(|&r| r == level.max_short_side)
                .unwrap_or(0) as u32,
        );
        self.fps_dd
            .set_selected(FPS_VALUES.iter().position(|&f| f == level.max_fps).unwrap_or(0) as u32);
        self.audio_dd
            .set_selected(AUDIO_VALUES.iter().position(|&a| a == level.audio_kbps).unwrap_or(2) as u32);
        self.target_size_entry.set_text(&if level.target_size_mb > 0 {
            level.target_size_mb.to_string()
        } else {
            String::new()
        });
        self.extra_args_entry.set_text(&level.extra_args);
        self.is_loading.set(false);
        self.refresh_level_text();
    }

    fn refresh_level_text(&self) {
        let st = self.state.borrow();
        self.refresh_builtin_cards(&st.settings);
        let level = st.settings.selected();
        if let Some(custom) = st.settings.find_custom(st.settings.selected_custom_id.as_deref()) {
            let cap = LevelText::caption(&custom.settings);
            if let Some((_, _, _, cap_lbl)) = st.custom_cards.iter().find(|(cid, _, _, _)| cid == &custom.id) {
                cap_lbl.set_text(&cap);
            }
            self.level_summary.set_text(&LevelText::describe(&custom.settings));
            self.level_summary.remove_css_class("fw-summary-custom");
            self.level_summary.add_css_class("fw-muted");
            self.reset_btn.set_visible(false);
            self.delete_preset_btn.set_visible(true);
            self.preset_name_row.set_visible(true);
        } else {
            let is_custom = !st.settings.is_default(st.settings.selected_level);
            self.level_summary
                .set_text(&LevelText::summary(st.settings.selected_level, &level));
            if is_custom {
                self.level_summary.remove_css_class("fw-muted");
                self.level_summary.add_css_class("fw-summary-custom");
            } else {
                self.level_summary.remove_css_class("fw-summary-custom");
                self.level_summary.add_css_class("fw-muted");
            }
            self.reset_btn.set_visible(is_custom);
            self.delete_preset_btn.set_visible(false);
            self.preset_name_row.set_visible(false);
        }
        self.quality_value.set_text(&level.quality.to_string());
        self.quality_scale.set_sensitive(level.target_size_mb <= 0);
    }

    fn refresh_builtin_cards(&self, settings: &AppSettings) {
        let cards = [
            (LevelId::Light, &self.light_card, &self.light_title_lbl, &self.light_cap_lbl),
            (LevelId::Balanced, &self.balanced_card, &self.balanced_title_lbl, &self.balanced_cap_lbl),
            (LevelId::Maximum, &self.maximum_card, &self.maximum_title_lbl, &self.maximum_cap_lbl),
        ];
        for (lvl, btn, title_lbl, cap_lbl) in cards {
            let s = settings.get(lvl);
            let is_custom = !settings.is_default(lvl);
            title_lbl.set_text(&LevelText::card_title(lvl, &s));
            if is_custom {
                title_lbl.add_css_class("fw-card-title-custom");
                btn.set_tooltip_text(Some(&LevelText::summary(lvl, &s)));
            } else {
                title_lbl.remove_css_class("fw-card-title-custom");
                btn.set_tooltip_text(None);
            }
            cap_lbl.set_text(&LevelText::card_caption(lvl, &s));
        }
    }

    fn sync_builtin_menu_if_changed(&self) {
        let changed = {
            let mut st = self.state.borrow_mut();
            let stamp = builtin_menu_stamp(&st.settings);
            if stamp == st.last_builtin_menu_stamp {
                false
            } else {
                st.last_builtin_menu_stamp = stamp;
                true
            }
        };
        if changed {
            self.sync_shell_menus();
        }
    }

    fn on_codec_changed(&self) {
        if self.is_loading.get() {
            return;
        }
        let codec = CODEC_VALUES
            .get(self.codec_dd.selected() as usize)
            .copied()
            .unwrap_or(VideoCodec::Hevc);
        self.state.borrow_mut().settings.update_selected(|s| {
            s.codec = codec;
            s.quality = Presets::default_quality(codec);
        });
        self.save();
        self.load_level_into_panel();
        self.sync_builtin_menu_if_changed();
    }

    fn read_panel(&self) {
        if self.is_loading.get() {
            return;
        }
        let codec = CODEC_VALUES
            .get(self.codec_dd.selected() as usize)
            .copied()
            .unwrap_or(VideoCodec::Hevc);
        let max_q = if codec == VideoCodec::Av1 { MAX_QUALITY_AV1 } else { MAX_QUALITY_OTHER };
        let quality = (max_q + MIN_QUALITY - self.quality_scale.value().round() as i32)
            .clamp(MIN_QUALITY, max_q);
        let encoder = ENCODER_VALUES
            .get(self.encoder_dd.selected() as usize)
            .copied()
            .unwrap_or(EncoderChoice::Auto);
        let max_short = RESOLUTION_VALUES
            .get(self.resolution_dd.selected() as usize)
            .copied()
            .unwrap_or(0);
        let max_fps = FPS_VALUES
            .get(self.fps_dd.selected() as usize)
            .copied()
            .unwrap_or(0);
        let audio = AUDIO_VALUES
            .get(self.audio_dd.selected() as usize)
            .copied()
            .unwrap_or(128);
        let mb = self
            .target_size_entry
            .text()
            .trim()
            .parse::<i32>()
            .ok()
            .filter(|&v| v > 0)
            .unwrap_or(0);
        let extra = self.extra_args_entry.text().trim().to_string();

        self.state.borrow_mut().settings.update_selected(|s| {
            s.encoder = encoder;
            s.quality = quality;
            s.max_short_side = max_short;
            s.max_fps = max_fps;
            s.audio_kbps = audio;
            s.target_size_mb = mb;
            s.extra_args = extra;
        });
        self.save();
        self.refresh_level_text();
        self.sync_builtin_menu_if_changed();
    }

    // ---- Dialogs & menus ----

    fn choose_files(self: &Rc<Self>, for_trim: bool) {
        let filter = gtk4::FileFilter::new();
        filter.set_name(Some("Videos"));
        for ext in VideoFiles::EXTENSIONS {
            filter.add_suffix(ext.trim_start_matches('.'));
        }
        let all = gtk4::FileFilter::new();
        all.set_name(Some("All files"));
        all.add_pattern("*");
        let filters = gio::ListStore::new::<gtk4::FileFilter>();
        filters.append(&filter);
        filters.append(&all);

        let dialog = gtk4::FileDialog::builder()
            .title(if for_trim { "Choose a video to trim" } else { "Choose videos to compress" })
            .filters(&filters)
            .build();

        let ui = Rc::clone(self);
        if for_trim {
            dialog.open(Some(&self.window), gio::Cancellable::NONE, move |res| {
                if let Ok(file) = res {
                    if let Some(p) = file.path() {
                        ui.trim_first(&[p.to_string_lossy().into_owned()]);
                    }
                }
            });
        } else {
            dialog.open_multiple(Some(&self.window), gio::Cancellable::NONE, move |res| {
                if let Ok(list) = res {
                    let mut paths = Vec::new();
                    for i in 0..list.n_items() {
                        if let Some(file) = list.item(i).and_downcast::<gio::File>() {
                            if let Some(p) = file.path() {
                                paths.push(p.to_string_lossy().into_owned());
                            }
                        }
                    }
                    if !paths.is_empty() {
                        ui.add_paths(&paths, None, None);
                    }
                }
            });
        }
    }

    fn choose_output_folder(self: &Rc<Self>) {
        let dialog = gtk4::FileDialog::builder()
            .title("Where should compressed videos be saved?")
            .build();
        let ui = Rc::clone(self);
        dialog.select_folder(Some(&self.window), gio::Cancellable::NONE, move |res| {
            if let Ok(folder) = res {
                if let Some(p) = folder.path() {
                    ui.state.borrow_mut().settings.output_folder = Some(p.to_string_lossy().into_owned());
                    ui.save();
                    ui.refresh_output_folder();
                }
            }
        });
    }

    fn refresh_output_folder(&self) {
        let folder = self.state.borrow().settings.output_folder.clone();
        match folder {
            Some(f) if !f.is_empty() => {
                self.output_folder_label.set_text(&f);
                self.output_folder_label.set_tooltip_text(Some(&f));
                self.output_folder_clear.set_visible(true);
            }
            _ => {
                self.output_folder_label.set_text("Same folder as the original");
                self.output_folder_label.set_tooltip_text(None);
                self.output_folder_clear.set_visible(false);
            }
        }
    }

    fn install_menus(&self) {
        let exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "flyweight".into());
        let res = {
            let st = self.state.borrow();
            ShellMenu::install_with_settings(&exe, &st.settings, &ShellMenu::data_home())
        };
        let (title, detail) = match res {
            Ok(()) => (
                "File manager menus installed",
                "Right-click a video in Dolphin (Compress video) or Nautilus (Scripts > Compress video).",
            ),
            Err(_) => (
                "Couldn't install file manager menus",
                "Check permissions for ~/.local/share.",
            ),
        };
        let dlg = gtk4::AlertDialog::builder()
            .message(title)
            .detail(detail)
            .build();
        dlg.set_buttons(&["OK"]);
        dlg.show(Some(&self.window));
    }

    fn remove_menus(&self) {
        let _ = ShellMenu::uninstall(&ShellMenu::data_home());
        let dlg = gtk4::AlertDialog::builder()
            .message("File manager menus removed")
            .detail("Flyweight's right-click menus were removed.")
            .build();
        dlg.set_buttons(&["OK"]);
        dlg.show(Some(&self.window));
    }

    fn sync_shell_menus(&self) {
        let exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "flyweight".into());
        let st = self.state.borrow();
        let _ = ShellMenu::update_menu(&exe, &st.settings, &ShellMenu::data_home());
    }

    fn save(&self) {
        let mut st = self.state.borrow_mut();
        let path = st.settings_path.clone();
        let _ = st.settings.save(&path);
    }
}

fn attach_drop_target<W: IsA<gtk4::Widget>>(widget: &W, ui: Rc<MainUi>, on_trim_zone: bool) {
    let target = gtk4::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    let w_enter = widget.clone();
    target.connect_enter(move |_, _, _| {
        w_enter.add_css_class("drop-hover");
        gdk::DragAction::COPY
    });
    let w_leave = widget.clone();
    target.connect_leave(move |_| {
        w_leave.remove_css_class("drop-hover");
    });
    let w_drop = widget.clone();
    target.connect_drop(move |_, value, _, _| {
        w_drop.remove_css_class("drop-hover");
        let Ok(list) = value.get::<gdk::FileList>() else {
            return false;
        };
        let paths: Vec<String> = list
            .files()
            .into_iter()
            .filter_map(|f| f.path())
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        if paths.is_empty() {
            return false;
        }
        let trimming = ui.state.borrow().open_trim.is_some();
        if on_trim_zone || trimming {
            ui.trim_first(&paths);
        } else {
            ui.add_paths(&paths, None, None);
        }
        true
    });
    widget.add_controller(target);
}

fn make_drop_zone(symbol: &str, title: &str, subtitle: &str, small: bool) -> gtk4::Button {
    let btn = gtk4::Button::new();
    btn.add_css_class("fw-dropzone");
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
    bx.set_valign(gtk4::Align::Center);
    bx.set_halign(gtk4::Align::Center);
    let sym = gtk4::Label::new(Some(symbol));
    sym.add_css_class("fw-drop-symbol");
    let t = gtk4::Label::new(Some(title));
    t.add_css_class(if small { "fw-drop-title-sm" } else { "fw-drop-title" });
    let s = gtk4::Label::new(Some(subtitle));
    s.add_css_class("fw-muted");
    bx.append(&sym);
    bx.append(&t);
    bx.append(&s);
    btn.set_child(Some(&bx));
    btn
}

fn builtin_menu_stamp(settings: &AppSettings) -> String {
    format!(
        "{}|{}|{}",
        LevelText::menu_label(LevelId::Light, &settings.get(LevelId::Light)),
        LevelText::menu_label(LevelId::Balanced, &settings.get(LevelId::Balanced)),
        LevelText::menu_label(LevelId::Maximum, &settings.get(LevelId::Maximum)),
    )
}

fn make_level_card(title: &str, caption: &str) -> (gtk4::Button, gtk4::Label, gtk4::Label) {
    let btn = gtk4::Button::new();
    btn.add_css_class("fw-level-card");
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    let t = gtk4::Label::new(Some(title));
    t.add_css_class("fw-card-title");
    t.set_xalign(0.0);
    t.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    let c = gtk4::Label::new(Some(caption));
    c.add_css_class("fw-muted");
    c.set_xalign(0.0);
    c.set_wrap(true);
    bx.append(&t);
    bx.append(&c);
    btn.set_child(Some(&bx));
    (btn, t, c)
}

fn make_field_row<W: IsA<gtk4::Widget>>(label: &str, control: &W) -> gtk4::Box {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let lbl = gtk4::Label::new(Some(label));
    lbl.add_css_class("fw-muted");
    lbl.set_xalign(0.0);
    lbl.set_size_request(132, -1);
    row.append(&lbl);
    row.append(control);
    row
}

fn set_selected(btn: &gtk4::Button, selected: bool) {
    if selected {
        btn.add_css_class("selected");
    } else {
        btn.remove_css_class("selected");
    }
}

fn refresh_job_row(st: &MainState, id: u64) {
    let Some(job) = st.jobs.iter().find(|j| j.id == id) else { return };
    let Some(row) = st.job_rows.iter().find(|r| r.id == id) else { return };
    row.status_label.set_text(&job.status);
    if job.failed {
        row.status_label.add_css_class("fw-danger");
    } else {
        row.status_label.remove_css_class("fw-danger");
    }
    row.progress_bar.set_fraction((job.percent / 100.0).clamp(0.0, 1.0));
    row.progress_bar.set_visible(job.is_running);
    row.show_btn.set_visible(job.can_show_file());
    row.details_btn.set_visible(job.has_details());
    row.cancel_btn.set_visible(job.can_cancel());
}

fn reveal_in_file_manager(path: &str) {
    let uri = format!("file://{path}");
    let dbus = Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.FileManager1",
            "--object-path",
            "/org/freedesktop/FileManager1",
            "--method",
            "org.freedesktop.FileManager1.ShowItems",
            &format!("['{uri}']"),
            "",
        ])
        .status();
    if dbus.is_ok_and(|s| s.success()) {
        return;
    }
    if let Some(parent) = Path::new(path).parent() {
        let _ = Command::new("xdg-open").arg(parent).spawn();
    }
}
