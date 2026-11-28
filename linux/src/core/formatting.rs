use crate::core::models::LevelId;
use crate::core::trim_crop::TrimRange;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub struct Format;

impl Format {
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = Self::MB * 1024.0;

    pub fn size(bytes: i64) -> String {
        let b = bytes as f64;
        if b >= Self::GB {
            return format!("{:.1} GB", b / Self::GB);
        }
        if b >= 10.0 * Self::MB {
            return format!("{:.0} MB", (b / Self::MB).round());
        }
        if b >= Self::MB {
            return format!("{:.1} MB", b / Self::MB);
        }
        format!("{:.0} KB", (b / 1024.0).round())
    }

    pub fn clock(seconds: f64) -> String {
        let total = seconds.round_ties_even() as i64;
        let hours = total / 3600;
        let minutes = (total / 60) % 60;
        let secs = total % 60;
        if hours > 0 {
            format!("{hours}:{minutes:02}:{secs:02}")
        } else {
            format!("{minutes}:{secs:02}")
        }
    }

    pub fn timecode(seconds: f64, decimals: usize) -> String {
        let factor = 10f64.powi(decimals as i32);
        let rounded = (seconds.max(0.0) * factor).round() / factor;
        let whole = rounded.floor() as i64;
        let hours = whole / 3600;
        let minutes = (whole / 60) % 60;
        let sec_part = (whole % 60) as f64 + (rounded - whole as f64);
        let width = if decimals > 0 { 3 + decimals } else { 2 };
        let rest = format!("{sec_part:0>width$.decimals$}");
        if hours > 0 {
            format!("{hours}:{minutes:02}:{rest}")
        } else {
            format!("{minutes}:{rest}")
        }
    }

    pub fn parse_timecode(text: &str) -> Option<f64> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }
        let normalized = trimmed.replace(',', ".");
        let parts: Vec<&str> = normalized.split(':').collect();
        if parts.len() > 3 {
            return None;
        }

        let mut total = 0.0;
        for (i, part) in parts.iter().enumerate() {
            if part.is_empty() {
                return None;
            }
            let is_last = i == parts.len() - 1;
            let value = if is_last {
                if !part.chars().all(|c| c.is_ascii_digit() || c == '.')
                    || part.chars().filter(|&c| c == '.').count() > 1
                {
                    return None;
                }
                part.parse::<f64>().ok()?
            } else {
                if !part.chars().all(|c| c.is_ascii_digit()) {
                    return None;
                }
                part.parse::<f64>().ok()?
            };
            if i > 0 && value >= 60.0 {
                return None;
            }
            total = total * 60.0 + value;
        }
        Some(total)
    }

    pub fn part(name: &str, range: Option<&TrimRange>) -> String {
        match range {
            None => name.to_string(),
            Some(r) => format!(
                "{name} · {} to {}",
                Self::clock(r.start_seconds),
                Self::clock(r.end_seconds)
            ),
        }
    }

    pub fn trimmed(kept_seconds: f64, bytes: i64) -> String {
        format!("Trimmed to {} · {}", Self::clock(kept_seconds), Self::size(bytes))
    }

    pub fn savings(before: i64, after: i64) -> String {
        let percent = if before > 0 {
            ((1.0 - after as f64 / before as f64) * 100.0).round_ties_even() as i64
        } else {
            0
        };
        format!(
            "{} → {} · {percent}% smaller",
            Self::size(before),
            Self::size(after)
        )
    }
}

pub struct OutputNamer;

impl OutputNamer {
    pub const SUFFIX: &'static str = "_compressed";
    pub const TRIMMED_SUFFIX: &'static str = "_trimmed";
    pub const CROPPED_SUFFIX: &'static str = "_cropped";

    pub fn suggest<F: Fn(&Path) -> bool>(
        input: &Path,
        output_folder: Option<&str>,
        exists: F,
        suffix: &str,
    ) -> PathBuf {
        let folder = match output_folder {
            Some(f) if !f.is_empty() => PathBuf::from(f),
            _ => input
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from(".")),
        };
        let stem = format!(
            "{}{}",
            input.file_stem().and_then(|s| s.to_str()).unwrap_or("video"),
            suffix
        );
        let mut candidate = folder.join(format!("{stem}.mp4"));
        let mut n = 2;
        while exists(&candidate) {
            candidate = folder.join(format!("{stem} ({n}).mp4"));
            n += 1;
        }
        candidate
    }

    pub fn part_path(output: &Path) -> PathBuf {
        let mut s = output.as_os_str().to_os_string();
        s.push(".part");
        PathBuf::from(s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProgressSnapshot {
    pub seconds: f64,
    pub speed: f64,
}

impl ProgressSnapshot {
    pub fn percent(&self, duration_seconds: f64) -> f64 {
        if duration_seconds <= 0.0 {
            return 0.0;
        }
        (self.seconds / duration_seconds * 100.0).clamp(0.0, 100.0)
    }

    pub fn remaining(&self, duration_seconds: f64) -> Option<f64> {
        if self.speed <= 0.0 {
            return None;
        }
        Some(((duration_seconds - self.seconds) / self.speed).max(0.0))
    }
}

#[derive(Default)]
pub struct ProgressParser {
    seconds: f64,
    speed: f64,
}

impl ProgressParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, line: &str) -> Option<ProgressSnapshot> {
        let (key, raw_val) = line.split_once('=')?;
        if key.is_empty() {
            return None;
        }
        let val = raw_val.trim();
        match key {
            "out_time_us" => {
                if let Ok(micros) = val.parse::<f64>() {
                    self.seconds = micros / 1_000_000.0;
                }
                None
            }
            "speed" => {
                if let Ok(s) = val.trim_end_matches('x').parse::<f64>() {
                    self.speed = s;
                }
                None
            }
            "progress" => Some(ProgressSnapshot {
                seconds: self.seconds,
                speed: self.speed,
            }),
            _ => None,
        }
    }
}

pub struct ProcessArgs;

impl ProcessArgs {
    pub fn split(text: &str) -> Vec<String> {
        if text.trim().is_empty() {
            return Vec::new();
        }
        let mut parts = Vec::new();
        let mut current = String::new();
        let mut in_quotes = false;
        let mut has_part = false;

        for ch in text.chars() {
            if ch == '"' {
                in_quotes = !in_quotes;
                has_part = true;
            } else if ch.is_whitespace() && !in_quotes {
                if has_part {
                    parts.push(std::mem::take(&mut current));
                }
                has_part = false;
            } else {
                current.push(ch);
                has_part = true;
            }
        }
        if has_part {
            parts.push(current);
        }
        parts
    }
}

pub struct VideoFiles;

impl VideoFiles {
    pub const EXTENSIONS: &'static [&'static str] = &[
        ".mp4", ".m4v", ".mov", ".mkv", ".avi", ".wmv", ".webm", ".mpg", ".mpeg", ".mpe", ".m2v",
        ".ts", ".mts", ".m2ts", ".flv", ".f4v", ".3gp", ".3g2", ".ogv", ".vob", ".mxf", ".asf",
        ".divx",
    ];

    pub fn menu_extensions() -> Vec<&'static str> {
        Self::EXTENSIONS
            .iter()
            .copied()
            .filter(|&e| e != ".ts" && e != ".mts")
            .collect()
    }

    pub fn is_video(path: &Path) -> bool {
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            return false;
        };
        let dotted = format!(".{}", ext.to_ascii_lowercase());
        Self::EXTENSIONS.contains(&dotted.as_str())
    }

    pub fn is_made_by_this_app(path: &Path) -> bool {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        let lower = name.to_ascii_lowercase();
        let Some(stem) = lower.strip_suffix(".mp4") else {
            return false;
        };
        let base = if let Some(open) = stem.rfind(" (") {
            if stem.ends_with(')')
                && stem[open + 2..stem.len() - 1]
                    .chars()
                    .all(|c| c.is_ascii_digit())
                && stem.len() > open + 3
            {
                &stem[..open]
            } else {
                stem
            }
        } else {
            stem
        };
        base.ends_with(OutputNamer::SUFFIX) || base.ends_with(OutputNamer::TRIMMED_SUFFIX)
    }

    pub fn expand(paths: &[String]) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut result = Vec::new();

        for raw in paths {
            let p = Path::new(raw);
            let mut candidates: Vec<PathBuf> = Vec::new();
            if p.is_dir() {
                if let Ok(entries) = std::fs::read_dir(p) {
                    for entry in entries.flatten() {
                        let child = entry.path();
                        if child.is_file()
                            && Self::is_video(&child)
                            && !Self::is_made_by_this_app(&child)
                        {
                            candidates.push(child);
                        }
                    }
                    candidates.sort_by(|a, b| {
                        a.to_string_lossy()
                            .to_ascii_lowercase()
                            .cmp(&b.to_string_lossy().to_ascii_lowercase())
                    });
                }
            } else if p.is_file() && Self::is_video(p) {
                candidates.push(p.to_path_buf());
            }

            for file in candidates {
                let s = file.to_string_lossy().into_owned();
                if seen.insert(s.to_ascii_lowercase()) {
                    result.push(s);
                }
            }
        }
        result
    }
}

pub struct WindowSizing;

impl WindowSizing {
    pub fn width(saved: f64, min: f64, screen: f64) -> Option<f64> {
        if !(saved > 0.0) || saved.is_infinite() {
            return None;
        }
        Some(saved.min(screen).max(min))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliMode {
    Run,
    Install,
    Uninstall,
}

impl CliMode {
    pub fn as_str(self) -> &'static str {
        match self {
            CliMode::Run => "Run",
            CliMode::Install => "Install",
            CliMode::Uninstall => "Uninstall",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliArgs {
    pub mode: CliMode,
    pub quiet: bool,
    pub level: Option<LevelId>,
    pub preset_id: Option<String>,
    pub trim: bool,
    pub files: Vec<String>,
}

impl Default for CliArgs {
    fn default() -> Self {
        Self {
            mode: CliMode::Run,
            quiet: false,
            level: None,
            preset_id: None,
            trim: false,
            files: Vec::new(),
        }
    }
}

impl CliArgs {
    const LEVEL_PREFIX: &'static str = "level=";
    const PRESET_PREFIX: &'static str = "preset=";
    const TRIM_PREFIX: &'static str = "trim=";

    pub fn parse<S: AsRef<str>>(args: &[S]) -> Self {
        let mut result = CliArgs::default();
        let mut i = 0;
        while i < args.len() {
            let arg = args[i].as_ref();
            match arg.to_ascii_lowercase().as_str() {
                "--install" => result.mode = CliMode::Install,
                "--uninstall" => result.mode = CliMode::Uninstall,
                "--quiet" => result.quiet = true,
                "--level" => {
                    if i + 1 < args.len() {
                        i += 1;
                        result.level = LevelId::parse(args[i].as_ref());
                    }
                }
                "--preset" => {
                    if i + 1 < args.len() {
                        i += 1;
                        result.preset_id = Some(args[i].as_ref().to_string());
                    }
                }
                "--trim" => result.trim = true,
                _ => result.files.push(arg.to_string()),
            }
            i += 1;
        }
        result
    }

    pub fn to_message(&self) -> String {
        let mut lines = vec![
            format!(
                "{}{}",
                Self::LEVEL_PREFIX,
                self.level.map(|l| l.display_name()).unwrap_or("")
            ),
            format!(
                "{}{}",
                Self::PRESET_PREFIX,
                self.preset_id.as_deref().unwrap_or("")
            ),
        ];
        if self.trim {
            for f in &self.files {
                lines.push(format!("{}{f}", Self::TRIM_PREFIX));
            }
        } else {
            lines.extend(self.files.iter().cloned());
        }
        lines.join("\n")
    }

    pub fn from_message(message: &str) -> Self {
        let mut lines: Vec<&str> = message.split('\n').filter(|l| !l.is_empty()).collect();
        let mut result = CliArgs::default();
        if let Some(first) = lines.first().copied() {
            if let Some(rest) = first.strip_prefix(Self::LEVEL_PREFIX) {
                result.level = LevelId::parse(rest);
                lines.remove(0);
            }
        }
        if let Some(first) = lines.first().copied() {
            if let Some(rest) = first.strip_prefix(Self::PRESET_PREFIX) {
                if !rest.is_empty() {
                    result.preset_id = Some(rest.to_string());
                }
                lines.remove(0);
            }
        }
        result.trim = !lines.is_empty() && lines.iter().all(|l| l.starts_with(Self::TRIM_PREFIX));
        result.files = if result.trim {
            lines
                .iter()
                .map(|l| l[Self::TRIM_PREFIX.len()..].to_string())
                .collect()
        } else {
            lines.iter().map(|l| (*l).to_string()).collect()
        };
        result
    }
}
