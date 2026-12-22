use crate::core::app_settings::AppSettings;
use crate::core::models::{CustomPreset, LevelId, LevelText, Presets};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Installs and updates zero-daemon Linux desktop & file manager right-click menus:
/// - KDE Dolphin cascading Service Menu (`~/.local/share/kio/servicemenus/flyweight.desktop`)
/// - GNOME Files (Nautilus) scripts (`~/.local/share/nautilus/scripts/Compress video/`)
/// - XDG desktop application launcher (`~/.local/share/applications/flyweight.desktop`)
pub struct ShellMenu;

const VIDEO_MIMES: &str = "video/mp4;video/x-matroska;video/quicktime;video/webm;video/x-msvideo;\
video/mpeg;video/x-flv;video/3gpp;video/3gpp2;video/ogg;video/x-ms-wmv;video/x-ms-asf;video/mp2t;video/mxf;";

impl ShellMenu {
    pub fn data_home() -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg);
            }
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".local").join("share")
    }

    pub fn install(exe_path: &str, custom_presets: &[CustomPreset], data_home: &Path) -> std::io::Result<()> {
        Self::write_desktop_launcher(exe_path, data_home)?;
        Self::write_dolphin_menu(exe_path, custom_presets, None, data_home)?;
        Self::write_nautilus_scripts(exe_path, custom_presets, None, data_home)?;
        Ok(())
    }

    pub fn install_with_settings(exe_path: &str, settings: &AppSettings, data_home: &Path) -> std::io::Result<()> {
        Self::write_desktop_launcher(exe_path, data_home)?;
        Self::write_dolphin_menu(exe_path, &settings.custom_presets, Some(settings), data_home)?;
        Self::write_nautilus_scripts(exe_path, &settings.custom_presets, Some(settings), data_home)?;
        Ok(())
    }

    pub fn update_menu(exe_path: &str, settings: &AppSettings, data_home: &Path) -> std::io::Result<()> {
        if Self::is_installed(data_home) {
            Self::write_dolphin_menu(exe_path, &settings.custom_presets, Some(settings), data_home)?;
            Self::write_nautilus_scripts(exe_path, &settings.custom_presets, Some(settings), data_home)?;
        }
        Ok(())
    }

    pub fn update_custom_presets(exe_path: &str, custom_presets: &[CustomPreset], data_home: &Path) -> std::io::Result<()> {
        if Self::is_installed(data_home) {
            Self::write_dolphin_menu(exe_path, custom_presets, None, data_home)?;
            Self::write_nautilus_scripts(exe_path, custom_presets, None, data_home)?;
        }
        Ok(())
    }

    pub fn uninstall(data_home: &Path) -> std::io::Result<()> {
        let _ = fs::remove_file(data_home.join("applications/flyweight.desktop"));
        let _ = fs::remove_file(data_home.join("kio/servicemenus/flyweight.desktop"));
        let nautilus_dir = data_home.join("nautilus/scripts/Compress video");
        if nautilus_dir.join(".flyweight-managed").exists() {
            let _ = fs::remove_dir_all(nautilus_dir);
        }
        Ok(())
    }

    pub fn is_installed(data_home: &Path) -> bool {
        data_home.join("kio/servicemenus/flyweight.desktop").exists()
            || data_home.join("nautilus/scripts/Compress video/.flyweight-managed").exists()
    }

    fn write_desktop_launcher(exe_path: &str, data_home: &Path) -> std::io::Result<()> {
        let dir = data_home.join("applications");
        fs::create_dir_all(&dir)?;
        let content = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Flyweight\n\
             Comment=Heavyweight videos. Flyweight files.\n\
             Exec={exe} %F\n\
             Icon=video-x-generic\n\
             Terminal=false\n\
             Categories=AudioVideo;Video;\n\
             MimeType={VIDEO_MIMES}\n",
            exe = desktop_quote(exe_path)
        );
        fs::write(dir.join("flyweight.desktop"), content)
    }

    fn level_label(level: LevelId, settings: Option<&AppSettings>) -> String {
        let s = match settings {
            Some(app) => app.get(level),
            None => Presets::default_for(level),
        };
        LevelText::menu_label(level, &s).replace('\n', " ")
    }

    fn write_dolphin_menu(
        exe_path: &str,
        custom_presets: &[CustomPreset],
        settings: Option<&AppSettings>,
        data_home: &Path,
    ) -> std::io::Result<()> {
        let dir = data_home.join("kio/servicemenus");
        fs::create_dir_all(&dir)?;

        let mut actions = vec!["light".to_string(), "balanced".to_string(), "maximum".to_string()];
        for (i, _) in custom_presets.iter().enumerate() {
            actions.push(format!("custom_{i}"));
        }
        actions.push("trim".to_string());

        let light_name = Self::level_label(LevelId::Light, settings);
        let balanced_name = Self::level_label(LevelId::Balanced, settings);
        let maximum_name = Self::level_label(LevelId::Maximum, settings);

        let exe = desktop_quote(exe_path);
        let mut out = format!(
            "[Desktop Entry]\n\
             Type=Service\n\
             MimeType={VIDEO_MIMES}\n\
             X-KDE-Submenu=Compress video\n\
             Actions={};\n\n\
             [Desktop Action light]\n\
             Name={light_name}\n\
             Exec={exe} --level light %F\n\n\
             [Desktop Action balanced]\n\
             Name={balanced_name}\n\
             Exec={exe} --level balanced %F\n\n\
             [Desktop Action maximum]\n\
             Name={maximum_name}\n\
             Exec={exe} --level maximum %F\n",
            actions.join(";")
        );

        for (i, preset) in custom_presets.iter().enumerate() {
            out.push_str(&format!(
                "\n[Desktop Action custom_{i}]\n\
                 Name={}\n\
                 Exec={exe} --preset {} %F\n",
                preset.name.replace('\n', " "),
                preset.id
            ));
        }

        out.push_str(&format!(
            "\n[Desktop Action trim]\n\
             Name=Trim or crop first…\n\
             Exec={exe} --trim %F\n"
        ));

        let path = dir.join("flyweight.desktop");
        fs::write(&path, out)?;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o755));
        Ok(())
    }

    fn write_nautilus_scripts(
        exe_path: &str,
        custom_presets: &[CustomPreset],
        settings: Option<&AppSettings>,
        data_home: &Path,
    ) -> std::io::Result<()> {
        let dir = data_home.join("nautilus/scripts/Compress video");
        if dir.join(".flyweight-managed").exists() {
            let _ = fs::remove_dir_all(&dir);
        }
        fs::create_dir_all(&dir)?;
        fs::write(dir.join(".flyweight-managed"), "flyweight\n")?;

        let write_script = |name: &str, flags: &str| -> std::io::Result<()> {
            let script_path = dir.join(sanitize_name(name));
            let content = format!(
                "#!/bin/sh\n# flyweight-managed\nexec {} {flags} \"$@\"\n",
                shell_quote(exe_path)
            );
            fs::write(&script_path, content)?;
            fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755))
        };

        write_script(&format!("1. {}", Self::level_label(LevelId::Light, settings)), "--level light")?;
        write_script(&format!("2. {}", Self::level_label(LevelId::Balanced, settings)), "--level balanced")?;
        write_script(&format!("3. {}", Self::level_label(LevelId::Maximum, settings)), "--level maximum")?;
        for (i, preset) in custom_presets.iter().enumerate() {
            write_script(
                &format!("4.{:02} {}", i + 1, preset.name),
                &format!("--preset {}", shell_quote(&preset.id)),
            )?;
        }
        write_script("9. Trim or crop first…", "--trim")?;
        Ok(())
    }
}

fn desktop_quote(s: &str) -> String {
    if s.contains(' ') {
        format!("\"{}\"", s.replace('"', "\\\""))
    } else {
        s.to_string()
    }
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn sanitize_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c == '/' || c == '\0' { '-' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "Untitled".to_string()
    } else {
        trimmed.to_string()
    }
}
