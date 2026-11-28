use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FFmpegTools {
    pub ffmpeg: String,
    pub ffprobe: String,
}

pub struct FFmpegLocator;

impl FFmpegLocator {
    pub fn find() -> Option<FFmpegTools> {
        Self::find_in(&Self::search_folders())
    }

    pub fn find_in(folders: &[PathBuf]) -> Option<FFmpegTools> {
        for folder in folders {
            if folder.as_os_str().is_empty() {
                continue;
            }
            let ffmpeg = folder.join("ffmpeg");
            let ffprobe = folder.join("ffprobe");
            if is_executable(&ffmpeg) && is_executable(&ffprobe) {
                return Some(FFmpegTools {
                    ffmpeg: ffmpeg.to_string_lossy().into_owned(),
                    ffprobe: ffprobe.to_string_lossy().into_owned(),
                });
            }
        }
        None
    }

    pub fn search_folders() -> Vec<PathBuf> {
        let mut folders = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                folders.push(dir.to_path_buf());
            }
        }
        if let Ok(path) = std::env::var("PATH") {
            for p in std::env::split_paths(&path) {
                folders.push(p);
            }
        }
        for fallback in ["/usr/local/bin", "/usr/bin", "/snap/bin", "/app/bin"] {
            folders.push(PathBuf::from(fallback));
        }
        folders
    }
}

fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && (m.permissions().mode() & 0o111) != 0)
        .unwrap_or(false)
}
