use gtk4::gdk;

/// Palette RGB tuples (0..1) used by Cairo custom drawing (TrimStrip & CropBox).
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg: (f64, f64, f64),
    pub track: (f64, f64, f64),
    pub accent: (f64, f64, f64),
    pub on_accent: (f64, f64, f64),
}

impl Palette {
    pub const LIGHT: Self = Self {
        bg: (0xF6 as f64 / 255.0, 0xF6 as f64 / 255.0, 0xF3 as f64 / 255.0),
        track: (0xE4 as f64 / 255.0, 0xE3 as f64 / 255.0, 0xDD as f64 / 255.0),
        accent: (0x0E as f64 / 255.0, 0x6E as f64 / 255.0, 0x67 as f64 / 255.0),
        on_accent: (1.0, 1.0, 1.0),
    };

    pub const DARK: Self = Self {
        bg: (0x1A as f64 / 255.0, 0x1B as f64 / 255.0, 0x1D as f64 / 255.0),
        track: (0x3A as f64 / 255.0, 0x3B as f64 / 255.0, 0x40 as f64 / 255.0),
        accent: (0x38 as f64 / 255.0, 0xCD as f64 / 255.0, 0xBB as f64 / 255.0),
        on_accent: (0x06 as f64 / 255.0, 0x23 as f64 / 255.0, 0x1F as f64 / 255.0),
    };

    pub fn current() -> Self {
        if system_uses_dark_mode() {
            Self::DARK
        } else {
            Self::LIGHT
        }
    }
}

pub fn system_uses_dark_mode() -> bool {
    if let Ok(theme) = std::env::var("GTK_THEME") {
        if theme.to_ascii_lowercase().contains("dark") {
            return true;
        }
    }
    gtk4::Settings::default()
        .map(|s| {
            s.is_gtk_application_prefer_dark_theme()
                || s.gtk_theme_name()
                    .map(|n| n.to_ascii_lowercase().contains("dark"))
                    .unwrap_or(false)
        })
        .unwrap_or(false)
}

pub fn install_css() {
    let dark = system_uses_dark_mode();
    let css = if dark { DARK_VARS } else { LIGHT_VARS }.to_string() + SHARED_CSS;
    let provider = gtk4::CssProvider::new();
    #[allow(deprecated)]
    provider.load_from_data(&css);
    if let Some(display) = gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

const LIGHT_VARS: &str = r#"
@define-color fw_bg #F6F6F3;
@define-color fw_surface #FFFFFF;
@define-color fw_surface_hover #EFEEEA;
@define-color fw_line #E1E0DA;
@define-color fw_line_strong #B3B1A8;
@define-color fw_ink #1D1D1B;
@define-color fw_ink_muted #64635C;
@define-color fw_accent #0E6E67;
@define-color fw_accent_hover #0A5751;
@define-color fw_accent_soft #E1F1EE;
@define-color fw_on_accent #FFFFFF;
@define-color fw_danger #B42318;
@define-color fw_danger_soft #FCEBE8;
@define-color fw_track #E4E3DD;
"#;

const DARK_VARS: &str = r#"
@define-color fw_bg #1A1B1D;
@define-color fw_surface #242529;
@define-color fw_surface_hover #2E2F34;
@define-color fw_line #38393E;
@define-color fw_line_strong #66676D;
@define-color fw_ink #EDEDEA;
@define-color fw_ink_muted #A6A69F;
@define-color fw_accent #38CDBB;
@define-color fw_accent_hover #66DFD0;
@define-color fw_accent_soft #123B37;
@define-color fw_on_accent #06231F;
@define-color fw_danger #FF8A7A;
@define-color fw_danger_soft #3A1F1C;
@define-color fw_track #3A3B40;
"#;

const SHARED_CSS: &str = r#"
window.flyweight-window {
    background-color: @fw_bg;
    color: @fw_ink;
    font-size: 13px;
}

.fw-muted {
    color: @fw_ink_muted;
    font-size: 12px;
}

.fw-summary-custom {
    color: @fw_ink;
    font-size: 12px;
}

.fw-danger {
    color: @fw_danger;
}

.fw-banner {
    background-color: @fw_danger_soft;
    border-radius: 8px;
    padding: 10px 12px;
}

.fw-surface {
    background-color: @fw_surface;
    border: 1px solid @fw_line;
    border-radius: 8px;
}

.fw-dropzone {
    background-color: @fw_surface;
    border: 1.5px dashed @fw_line_strong;
    border-radius: 10px;
    padding: 12px;
    min-height: 108px;
}
.fw-dropzone:hover {
    background-color: @fw_surface_hover;
    border-color: @fw_accent;
}
.fw-dropzone.drop-hover {
    background-color: @fw_accent_soft;
    border: 2px dashed @fw_accent;
}

.fw-drop-symbol {
    color: @fw_accent;
    font-size: 20px;
    font-weight: 600;
}
.fw-drop-title {
    font-size: 15px;
    font-weight: 600;
    color: @fw_ink;
}
.fw-drop-title-sm {
    font-size: 13px;
    font-weight: 600;
    color: @fw_ink;
}

.fw-level-card {
    background-color: @fw_surface;
    border: 1px solid @fw_line;
    border-radius: 8px;
    padding: 8px 10px;
}
.fw-level-card:hover {
    background-color: @fw_surface_hover;
}
.fw-level-card.selected {
    background-color: @fw_accent_soft;
    border: 1.5px solid @fw_accent;
}
.fw-card-title {
    font-weight: 600;
    color: @fw_ink;
}
.fw-card-title-custom {
    color: @fw_accent;
}

button.fw-primary {
    background-color: @fw_accent;
    background-image: none;
    color: @fw_on_accent;
    border: none;
    border-radius: 6px;
    font-weight: 600;
    padding: 6px 14px;
}
button.fw-primary:hover {
    background-color: @fw_accent_hover;
}

button.fw-secondary {
    background-color: @fw_surface;
    background-image: none;
    color: @fw_ink;
    border: 1px solid @fw_line_strong;
    border-radius: 6px;
    padding: 6px 14px;
}
button.fw-secondary:hover {
    background-color: @fw_surface_hover;
}

button.fw-link {
    background: transparent;
    background-image: none;
    border: none;
    box-shadow: none;
    color: @fw_accent;
    font-size: 12px;
    font-weight: 500;
    padding: 2px 4px;
    min-height: 0;
}
button.fw-link:hover {
    color: @fw_accent_hover;
}

button.fw-on-picture {
    background-color: rgba(0, 0, 0, 0.7);
    background-image: none;
    color: #FFFFFF;
    border: none;
    border-radius: 6px;
    font-size: 12px;
    font-weight: 600;
    padding: 4px 9px;
    min-height: 0;
}
button.fw-on-picture:hover {
    background-color: #000000;
}

.fw-preview-pill {
    background-color: rgba(0, 0, 0, 0.7);
    color: #FFFFFF;
    border-radius: 6px;
    font-size: 12px;
    padding: 4px 8px;
}

.fw-preview-box {
    background-color: #101010;
    border-radius: 8px;
}

.fw-job-row {
    background-color: @fw_surface;
    border: 1px solid @fw_line;
    border-radius: 8px;
    padding: 8px 11px;
}

.fw-mono {
    font-family: monospace;
    font-size: 12px;
}
"#;
