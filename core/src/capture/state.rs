use super::profile::{CameraLens, CaptureProfile, VideoStabilization};
use crate::ffi::PixelSize;
use super::refusal::CameraRefusal;
use super::rules::{FaultKind, RecordEnd};

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CameraPhase {
    Idle,
    Opening,
    Ready,
    Recording,
    Stopping,
    Failed,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TakeOutcome { Captured { take: u64 }, Refused { reason: CameraRefusal }, Lost { reason: CameraRefusal } }

/// The flash of a photo. The platform reads it when it takes the photo: no action is sent for it. Without a flash unit it is `Off`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, uniffi::Enum)]
pub enum PhotoFlash { #[default] Off, On, Auto }

/// What the native camera measured on open. `stop_*` are computed by core only (`CaptureEvent::Opened` overwrites the supplied values): the zoom stops reachable on the lens inside the zoom bounds.
/// A measurement the platform did not take (`center_stage_active`, `stabilization`, sizes, `visible_short_span`) stays `None`.
#[derive(Debug, Clone, Copy, Default, PartialEq, uniffi::Record)]
pub struct CameraFacts {
    pub has_torch: bool,
    pub has_photo_flash: bool,
    pub can_flip_while_recording: bool,
    pub can_lock_focus: bool,
    pub center_stage_supported: bool,
    pub has_ultra_wide: bool,
    pub center_stage_active: Option<bool>,
    pub stabilization: Option<VideoStabilization>,
    pub video_size: Option<PixelSize>,
    pub photo_size: Option<PixelSize>,
    pub visible_short_span: Option<u32>,
    pub stop_half: bool,
    pub stop_one: bool,
    pub stop_two: bool,
    pub stop_five: bool,
}

/// A point of the visible preview, normalized 0..=1, origin top left. The platform maps it through its preview layer.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct PreviewPoint { pub x: f32, pub y: f32 }

/// The tap focus of the camera. `id` grows with every accepted focus and never repeats in a run. `locked` is true only when the lens can lock focus. `done` is true once the native focus settled.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct CameraFocus {
    pub id: u64,
    pub point: PreviewPoint,
    pub locked: bool,
    pub done: bool,
}

/// What the app sees of a camera. `shooting` is true while a photo is taken, `recorded_ms` grows only in `Recording`, `refused_ms` is the length of the recording a `TooShort` fault refused.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct CameraState {
    pub phase: CameraPhase,
    pub lens: CameraLens,
    pub torch: bool,
    pub photo_flash: PhotoFlash,
    pub zoom: f32,
    pub zoom_min: f32,
    pub zoom_max: f32,
    pub recorded_ms: u64,
    pub shooting: bool,
    pub fault: Option<CameraRefusal>,
    pub refused_ms: Option<u64>,
    pub take: Option<u64>,
    pub outcome: Option<TakeOutcome>,
    /// Present from `Opened` until the camera closes, rebinds, fails, goes off or the layer closes.
    #[uniffi(default = None)]
    pub facts: Option<CameraFacts>,
    /// The tap focus. Cleared with the facts and on every lens change.
    #[uniffi(default = None)]
    pub focus: Option<CameraFocus>,
    /// The id of the screen flash a photo waits for. Present from the photo command until the photo is done, the timeout fires or the session ends.
    #[uniffi(default = None)]
    pub screen_flash: Option<u64>,
}

/// The state of a camera and what the machine remembers between steps. The platform keeps one run per camera and replaces it with the step result.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct CaptureRun {
    pub state: CameraState,
    pub open: bool,
    pub streaming: bool,
    pub audio_flowing: Option<bool>,
    pub starting: bool,
    pub started: bool,
    pub discard: bool,
    /// The microphone stopped delivering after the take had its sound: the take is ended and delivered with the sound it has.
    pub microphone_lost: bool,
    pub end: Option<RecordEnd>,
    pub recovery_spent: bool,
    pub pending_lens: Option<CameraLens>,
    /// The lens the running or last take was started on. A delivered clip carries this lens, not `state.lens`, which a lens change may already have moved on.
    pub take_lens: CameraLens,
    /// The id of the last accepted focus. It stays monotonic across releases.
    #[uniffi(default = 0)]
    pub focus_seq: u64,
    /// The id of the last screen flash. It stays monotonic across sessions.
    #[uniffi(default = 0)]
    pub screen_seq: u64,
    /// The screen is lit and the photo is taken: a late timeout does nothing.
    #[uniffi(default = false)]
    pub screen_exposing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum CaptureEvent {
    DemandOn,
    DemandOff,
    LayerClosed,
    Opened { zoom_min: f32, zoom_max: f32, facts: CameraFacts },
    CameraClosed,
    Streaming { on: bool },
    Fault { kind: FaultKind },
    Refuse { reason: CameraRefusal },
    Photo,
    PhotoDone { ok: bool },
    Start,
    RecordStarted,
    Tick { recorded_ms: u64 },
    Stop,
    Cancel,
    Revoked { reason: CameraRefusal },
    AudioFlow { flowing: bool },
    RecordFinished { end: RecordEnd },
    RecordSettled { duration_ms: Option<u64> },
    SetLens { lens: CameraLens },
    SetTorch { on: bool },
    SetPhotoFlash { mode: PhotoFlash },
    ZoomBy { factor: f32 },
    ZoomTo { factor: f32, ramp_ms: u32 },
    Focus { point: PreviewPoint, lock: bool },
    ReleaseFocus,
    FocusDone { id: u64, ok: bool },
    ScreenFlashReady { id: u64 },
    ScreenFlashTimeout { id: u64 },
}

/// A delivered clip belongs to its take: the platform keeps the clip of every `Captured { take }` until the app fetches it with `clip(take)` or the layer closes (`LayerClosed`).
/// Starting the next take, `DemandOff`, a lens change and `Unbind` never drop it. Only a running or unsettled take is thrown away by `Unbind` and `Restart`.
/// What the platform does after a step. `Unbind` and `Restart` also stop a running recording and delete its file.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum CaptureAction {
    Bind { lens: CameraLens },
    Unbind,
    Restart { lens: CameraLens },
    TakePhoto,
    BeginRecording,
    EndRecording { discard: bool },
    ReadClip,
    Deliver,
    Discard,
    SetTorch { on: bool },
    SetZoom { ratio: f32 },
    RampZoom { ratio: f32, ramp_ms: u32 },
    Focus { id: u64, point: PreviewPoint, lock: bool },
    ReleaseFocus,
    ScreenFlash { id: u64, timeout_ms: u32 },
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CaptureStep {
    pub run: CaptureRun,
    pub actions: Vec<CaptureAction>,
}

/// A camera at rest on `lens`.
#[uniffi::export]
pub fn capture_run(lens: CameraLens) -> CaptureRun {
    CaptureRun {
        state: CameraState { phase: CameraPhase::Idle, lens, torch: false, photo_flash: PhotoFlash::Off, zoom: 1.0, zoom_min: 1.0, zoom_max: 1.0, recorded_ms: 0, shooting: false, fault: None, refused_ms: None, take: None, outcome: None, facts: None, focus: None, screen_flash: None },
        open: false,
        streaming: false,
        audio_flowing: None,
        starting: false,
        started: false,
        discard: false,
        microphone_lost: false,
        end: None,
        recovery_spent: false,
        pending_lens: None,
        take_lens: lens,
        focus_seq: 0,
        screen_seq: 0,
        screen_exposing: false,
    }
}

/// The one machine of a camera: the next run and the actions for a platform event or an app command. A command that does not fit the phase changes nothing.
#[uniffi::export]
pub fn capture_step(run: CaptureRun, event: CaptureEvent, profile: CaptureProfile) -> CaptureStep {
    super::machine::step(run, event, profile)
}
