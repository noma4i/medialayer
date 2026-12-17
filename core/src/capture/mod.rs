mod coverage;
mod format;
mod profile;
mod refusal;
mod rules;
mod state;
mod upright;
mod framing;
mod machine;

pub use coverage::{audio_coverage_refusal, coverage_begin, coverage_finish, coverage_push, AudioCoverage, AudioInterval, CoverageConfig, CoverageScan, CoverageVerdict, VideoBounds};
pub use format::{format_candidates, pick_format, FormatCandidate, FormatChoice, FpsRange};
pub use profile::{capture_front_preview_mirror, capture_profile, check_capture_profile, stabilization_mode, CameraLens, CaptureAspect, CaptureKind, CaptureMode, CaptureProfile, CenterStage, OutputCrop, StartZoom, VideoStabilization};
pub use refusal::{camera_refusal_text, capture_cost, capture_file_name, is_capture_orphan, shot_cost, CameraRefusal, CaptureFileKind};
pub use rules::{capture_tick_ms, flash_plan, frame_gate, microphone_lost, photo_flash_plan, record_verdict, recovery_step, zoom_target, FaultKind, RecordEnd, RecordVerdict, RecoveryAction};
pub use upright::{capture_upright_plan, capture_video_plan, CaptureVideoPlan};
pub use framing::{capture_framing, capture_photo_edit, capture_short_field, CaptureFraming};
pub(crate) use framing::capture_preset_framing;
pub use state::{capture_run, capture_step, CameraFacts, CameraFocus, CameraPhase, CameraState, CaptureAction, CaptureEvent, CaptureRun, CaptureStep, PhotoFlash, PreviewPoint, TakeOutcome};

#[cfg(test)]
mod framing_tests;
#[cfg(test)]
mod capture_tests;
#[cfg(test)]
mod coverage_tests;
#[cfg(test)]
mod options_tests;
