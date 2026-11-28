use crate::core::child_process_guard::CancelToken;
use crate::core::compressor::{CompressionProgress, CompressionResult, JobOutcome};
use crate::core::formatting::Format;
use crate::core::models::LevelSettings;
use crate::core::trim_crop::{CropArea, TrimRange};
use std::path::Path;

/// One row in the queue: mirrors Windows JobViewModel.cs word-for-word.
pub struct JobState {
    pub id: u64,
    pub input_path: String,
    pub settings: LevelSettings,
    pub trim: Option<TrimRange>,
    pub crop: Option<CropArea>,
    pub cancel_token: CancelToken,

    pub status: String,
    pub percent: f64,
    pub is_running: bool,
    pub is_finished: bool,
    pub failed: bool,
    pub cancel_requested: bool,
    pub result_path: Option<String>,
    pub details: Option<String>,
}

impl JobState {
    const FINISHING_PERCENT: f64 = 99.5;

    pub fn new(
        id: u64,
        input_path: String,
        settings: LevelSettings,
        trim: Option<TrimRange>,
        crop: Option<CropArea>,
    ) -> Self {
        Self {
            id,
            input_path,
            settings,
            trim,
            crop,
            cancel_token: CancelToken::new(),
            status: "Waiting…".into(),
            percent: 0.0,
            is_running: false,
            is_finished: false,
            failed: false,
            cancel_requested: false,
            result_path: None,
            details: None,
        }
    }

    pub fn file_name(&self) -> String {
        Path::new(&self.input_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&self.input_path)
            .to_string()
    }

    pub fn label(&self) -> String {
        let base = Format::part(&self.file_name(), self.trim.as_ref());
        if self.crop.is_some() {
            format!("{base} · cropped")
        } else {
            base
        }
    }

    pub fn can_cancel(&self) -> bool {
        !self.is_finished && !self.cancel_requested
    }

    pub fn can_show_file(&self) -> bool {
        self.result_path.is_some()
    }

    pub fn has_details(&self) -> bool {
        self.details.as_deref().is_some_and(|d| !d.is_empty())
    }

    pub fn mark_started(&mut self) {
        self.is_running = true;
        self.status = "Starting…".into();
    }

    pub fn apply_progress(&mut self, progress: &CompressionProgress) {
        if self.cancel_requested || self.is_finished {
            return;
        }
        self.percent = progress.percent;
        let state = if progress.percent >= Self::FINISHING_PERCENT {
            "Finishing…".to_string()
        } else {
            let pct = format!("{}%", progress.percent.round() as i64);
            match progress.remaining {
                Some(rem) => format!("{pct} · {} left", Format::clock(rem)),
                None => pct,
            }
        };
        self.status = match &progress.note {
            Some(note) => format!("{note} · {state}"),
            None => state,
        };
    }

    pub fn apply_result(&mut self, result: CompressionResult) {
        match result.outcome {
            JobOutcome::Done => {
                self.percent = 100.0;
                self.result_path = result.output_path;
                let summary = if let Some(kept) = result.kept_seconds {
                    Format::trimmed(kept, result.output_bytes)
                } else if result.cropped {
                    format!("Cropped · {}", Format::size(result.output_bytes))
                } else {
                    Format::savings(result.input_bytes, result.output_bytes)
                };
                self.status = match result.message {
                    Some(msg) if !msg.is_empty() => format!("{summary} · {msg}"),
                    _ => summary,
                };
            }
            JobOutcome::AlreadySmall => {
                self.result_path = Some(self.input_path.clone());
                self.status = result
                    .message
                    .unwrap_or_else(|| "Already well compressed, so the original was left as is".into());
            }
            JobOutcome::Canceled => {
                self.status = "Cancelled".into();
            }
            JobOutcome::Failed => {
                self.failed = true;
                self.details = result.details;
                self.status = result
                    .message
                    .unwrap_or_else(|| "Couldn't compress this video.".into());
            }
        }
        self.is_running = false;
        self.is_finished = true;
    }

    pub fn cancel(&mut self) {
        if !self.can_cancel() {
            return;
        }
        self.cancel_requested = true;
        self.cancel_token.cancel();
        if self.is_running {
            self.status = "Cancelling…".into();
        } else {
            self.status = "Cancelled".into();
            self.is_finished = true;
        }
    }
}
