use crate::core::models::{CustomPreset, LevelId, LevelSettings, Presets};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(rename = "SelectedLevel", default = "default_level")]
    pub selected_level: LevelId,
    #[serde(rename = "OutputFolder", default, skip_serializing_if = "Option::is_none")]
    pub output_folder: Option<String>,
    #[serde(rename = "Light", default, skip_serializing_if = "Option::is_none")]
    light: Option<LevelSettings>,
    #[serde(rename = "Balanced", default, skip_serializing_if = "Option::is_none")]
    balanced: Option<LevelSettings>,
    #[serde(rename = "Maximum", default, skip_serializing_if = "Option::is_none")]
    maximum: Option<LevelSettings>,
    #[serde(rename = "SelectedCustomId", default, skip_serializing_if = "Option::is_none")]
    pub selected_custom_id: Option<String>,
    #[serde(rename = "CustomPresets", default)]
    pub custom_presets: Vec<CustomPreset>,
    #[serde(rename = "WindowWidth", default)]
    pub window_width: f64,
}

fn default_level() -> LevelId {
    LevelId::Balanced
}

impl Default for AppSettings {
    fn default() -> Self {
        let mut s = Self {
            selected_level: LevelId::Balanced,
            output_folder: None,
            light: None,
            balanced: None,
            maximum: None,
            selected_custom_id: None,
            custom_presets: Vec::new(),
            window_width: 0.0,
        };
        s.fill_missing();
        s
    }
}

impl AppSettings {
    pub const FILE_NAME: &'static str = "settings.json";

    pub fn default_path() -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg).join("flyweight").join(Self::FILE_NAME);
            }
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home)
            .join(".config")
            .join("flyweight")
            .join(Self::FILE_NAME)
    }

    pub fn selected(&self) -> LevelSettings {
        if let Some(c) = self.find_custom(self.selected_custom_id.as_deref()) {
            return c.settings.clone();
        }
        self.get(self.selected_level)
    }

    pub fn update_selected<F: FnOnce(&mut LevelSettings)>(&mut self, mutate: F) {
        if let Some(id) = self.selected_custom_id.clone() {
            if let Some(preset) = self.custom_presets.iter_mut().find(|p| p.id == id) {
                mutate(&mut preset.settings);
                return;
            }
        }
        self.fill_missing();
        let target = match self.selected_level {
            LevelId::Light => self.light.as_mut().unwrap(),
            LevelId::Balanced => self.balanced.as_mut().unwrap(),
            LevelId::Maximum => self.maximum.as_mut().unwrap(),
        };
        mutate(target);
    }

    pub fn select_level(&mut self, level: LevelId) {
        self.selected_level = level;
        self.selected_custom_id = None;
    }

    pub fn select_custom(&mut self, id: String) {
        self.selected_custom_id = Some(id);
    }

    pub fn find_custom(&self, id: Option<&str>) -> Option<&CustomPreset> {
        let id = id?;
        self.custom_presets.iter().find(|p| p.id == id)
    }

    pub fn add_custom(&mut self, name: String, copy_from: LevelSettings) -> CustomPreset {
        let preset = CustomPreset {
            id: short_random_id(),
            name,
            settings: copy_from,
        };
        self.custom_presets.push(preset.clone());
        preset
    }

    pub fn rename_custom(&mut self, id: &str, name: String) {
        if let Some(preset) = self.custom_presets.iter_mut().find(|p| p.id == id) {
            preset.name = name;
        }
    }

    pub fn remove_custom(&mut self, id: Option<&str>) {
        let Some(id) = id else { return };
        self.custom_presets.retain(|p| p.id != id);
        if self.selected_custom_id.as_deref() == Some(id) {
            self.selected_custom_id = None;
        }
    }

    pub fn suggest_preset_name(&self) -> String {
        let stem = "My preset";
        let mut candidate = stem.to_string();
        let mut n = 2;
        while self
            .custom_presets
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(&candidate))
        {
            candidate = format!("{stem} {n}");
            n += 1;
        }
        candidate
    }

    pub fn get(&self, level: LevelId) -> LevelSettings {
        match level {
            LevelId::Light => self.light.clone().unwrap_or_else(|| Presets::default_for(LevelId::Light)),
            LevelId::Balanced => self.balanced.clone().unwrap_or_else(|| Presets::default_for(LevelId::Balanced)),
            LevelId::Maximum => self.maximum.clone().unwrap_or_else(|| Presets::default_for(LevelId::Maximum)),
        }
    }

    pub fn reset(&mut self, level: LevelId) {
        let def = Some(Presets::default_for(level));
        match level {
            LevelId::Light => self.light = def,
            LevelId::Balanced => self.balanced = def,
            LevelId::Maximum => self.maximum = def,
        }
    }

    pub fn is_default(&self, level: LevelId) -> bool {
        self.get(level).same_as(&Presets::default_for(level))
    }

    pub fn load(path: &Path) -> Self {
        let mut settings = fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<AppSettings>(&s).ok())
            .unwrap_or_default();
        settings.tidy_after_loading();
        settings
    }

    pub fn save(&mut self, path: &Path) -> std::io::Result<()> {
        self.fill_missing();
        let changes_only = AppSettings {
            selected_level: self.selected_level,
            output_folder: self.output_folder.clone(),
            light: if self.is_default(LevelId::Light) { None } else { self.light.clone() },
            balanced: if self.is_default(LevelId::Balanced) { None } else { self.balanced.clone() },
            maximum: if self.is_default(LevelId::Maximum) { None } else { self.maximum.clone() },
            selected_custom_id: self.selected_custom_id.clone(),
            custom_presets: self.custom_presets.clone(),
            window_width: self.window_width,
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(&changes_only)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    fn tidy_after_loading(&mut self) {
        if self.light.as_ref().is_some_and(|l| Presets::is_retired_default(LevelId::Light, l)) {
            self.light = None;
        }
        if self.balanced.as_ref().is_some_and(|b| Presets::is_retired_default(LevelId::Balanced, b)) {
            self.balanced = None;
        }
        if self.maximum.as_ref().is_some_and(|m| Presets::is_retired_default(LevelId::Maximum, m)) {
            self.maximum = None;
        }
        self.fill_missing();
        if self.find_custom(self.selected_custom_id.as_deref()).is_none() {
            self.selected_custom_id = None;
        }
    }

    fn fill_missing(&mut self) {
        if self.light.is_none() {
            self.light = Some(Presets::default_for(LevelId::Light));
        }
        if self.balanced.is_none() {
            self.balanced = Some(Presets::default_for(LevelId::Balanced));
        }
        if self.maximum.is_none() {
            self.maximum = Some(Presets::default_for(LevelId::Maximum));
        }
    }
}

fn short_random_id() -> String {
    let mut bytes = [0u8; 4];
    if let Ok(mut f) = fs::File::open("/dev/urandom") {
        if f.read_exact(&mut bytes).is_ok() {
            return format!("{:02x}{:02x}{:02x}{:02x}", bytes[0], bytes[1], bytes[2], bytes[3]);
        }
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u32)
        .unwrap_or(0)
        ^ std::process::id();
    format!("{nanos:08x}")
}
