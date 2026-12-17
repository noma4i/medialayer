use crate::api::MediaError;
use crate::ffi::PixelSize;

const FPS_LEAST: u32 = 1;
const FPS_MOST: u32 = 60;
const VIDEO_LEAST_MS: u64 = 1_000;
const VIDEO_MOST_MS: u64 = 600_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CaptureKind {
    Photo,
    Moment,
    Circle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CameraLens {
    Back,
    Front,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CaptureMode {
    Photo,
    Video,
    /// One preview and one bind for both: a photo while no movie runs, a movie while no photo runs.
    PhotoVideo,
}

/// How much the video is steadied. `Cinematic` is the strongest, `Off` asks for none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum VideoStabilization {
    Off,
    Standard,
    Cinematic,
}

/// The aspect the camera format is chosen for. `Automatic` keeps the size penalty, `Widest` maximizes the visible field after the crop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CaptureAspect {
    Automatic,
    SixteenNine,
    FourThree,
    Widest,
}

/// The crop of the file and the preview. `Square` centers the square on the full short side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum OutputCrop {
    None,
    Square,
}

/// The zoom set when the camera binds and when the lens changes, not at every take. The core clamps `Ratio` to the device range.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum StartZoom {
    One,
    Minimum,
    Ratio { value: f32 },
}

/// Center Stage of the device. `System` leaves the user setting alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CenterStage {
    System,
    Off,
    On,
}

/// What a camera place captures. A `Photo` profile has no video and no limit, a `Video` profile has a video size and a limit.
/// The six trailing options are independent, `None` means the default of the preset: `Automatic`, no crop, native size, zoom one, `System`, the preview follows the file.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct CaptureProfile {
    pub mode: CaptureMode,
    pub video_size: Option<PixelSize>,
    pub photo_size: Option<PixelSize>,
    pub fps: u32,
    pub max_duration_ms: u64,
    pub min_take_ms: u64,
    pub audio: bool,
    /// The preview and the video take of the front lens are mirrored.
    pub mirror_front_video: bool,
    /// The preview of a photo profile and the photo of the front lens are mirrored.
    #[uniffi(default = false)]
    pub mirror_front_photo: bool,
    pub stabilization: VideoStabilization,
    pub photo_quality: u32,
    pub reduces_red_eye: bool,
    #[uniffi(default = None)]
    pub capture_aspect: Option<CaptureAspect>,
    #[uniffi(default = None)]
    pub output_crop: Option<OutputCrop>,
    #[uniffi(default = None)]
    pub output_size: Option<PixelSize>,
    #[uniffi(default = None)]
    pub start_zoom: Option<StartZoom>,
    #[uniffi(default = None)]
    pub center_stage: Option<CenterStage>,
    #[uniffi(default = None)]
    pub mirror_front_preview: Option<bool>,
    /// The front lens lights the screen for a photo with the flash `On` when the lens has no flash unit.
    #[uniffi(default = false)]
    pub screen_flash_enabled: bool,
    /// How long the machine waits for the screen to be lit before it takes the photo anyway, 100 to 10000 ms.
    #[uniffi(default = 1000)]
    pub screen_flash_timeout_ms: u32,
    /// The back lens opens the ultra-wide camera set of the phone, so the zoom reaches 0.5 in main-lens units.
    #[uniffi(default = false)]
    pub ultra_wide: bool,
    /// The app allows a lens change during a recording. It takes effect only when `CameraFacts.can_flip_while_recording` is true, otherwise a lens change ends the take as before.
    #[uniffi(default = false)]
    pub flip_while_recording: bool,
}

/// Whether the front lens preview is mirrored: an explicit `mirror_front_preview` wins, otherwise the file flag of the mode (photo or video). The back lens is never mirrored, the platform checks the lens.
#[uniffi::export]
pub fn capture_front_preview_mirror(profile: CaptureProfile) -> bool {
    profile.mirror_front_preview.unwrap_or(if profile.mode == CaptureMode::Photo { profile.mirror_front_photo } else { profile.mirror_front_video })
}

/// The three profiles of the app: `Photo` (target 1080x1920, JPEG 90), `Moment` (1280x720, 10 s, 500 ms least take, sound) and `Circle` (720x1280, 60 s, sound, cinematic stabilization).
#[uniffi::export]
pub fn capture_profile(kind: CaptureKind) -> CaptureProfile {
    let base = CaptureProfile {
        mode: CaptureMode::Video,
        video_size: None,
        photo_size: None,
        fps: 30,
        max_duration_ms: 0,
        min_take_ms: 0,
        audio: true,
        mirror_front_video: false,
        mirror_front_photo: false,
        stabilization: VideoStabilization::Off,
        photo_quality: 90,
        reduces_red_eye: false,
        capture_aspect: None,
        output_crop: None,
        output_size: None,
        start_zoom: None,
        center_stage: None,
        mirror_front_preview: None,
        screen_flash_enabled: false,
        screen_flash_timeout_ms: 1000,
        ultra_wide: false,
        flip_while_recording: false,
    };
    match kind {
        CaptureKind::Photo => CaptureProfile { mode: CaptureMode::Photo, photo_size: Some(PixelSize { width: 1080, height: 1920 }), audio: false, ..base },
        CaptureKind::Moment => CaptureProfile { video_size: Some(PixelSize { width: 1280, height: 720 }), max_duration_ms: 10_000, min_take_ms: 500, ..base },
        CaptureKind::Circle => CaptureProfile { video_size: Some(PixelSize { width: 720, height: 1280 }), max_duration_ms: 60_000, stabilization: VideoStabilization::Cinematic, ..base },
    }
}

/// The profile itself when it is valid. A side of zero, a frame rate outside 1 to 60, a video without a size, a video limit outside 1 second to 10 minutes,
/// a photo with a limit, a sound or a stabilization, a least take that is not below the limit and a quality above 100 are `MediaError::InvalidSpec`.
#[uniffi::export]
pub fn check_capture_profile(profile: CaptureProfile) -> Result<CaptureProfile, MediaError> {
    let refuse = |detail: &str| Err(MediaError::InvalidSpec { detail: format!("capture profile: {detail}") });
    let empty = |size: Option<PixelSize>| size.is_some_and(|size| size.width == 0 || size.height == 0);
    if empty(profile.video_size) || empty(profile.photo_size) || empty(profile.output_size) {
        return refuse("a side is zero");
    }
    if let Some(StartZoom::Ratio { value }) = profile.start_zoom {
        if !value.is_finite() || value <= 0.0 {
            return refuse("the start zoom ratio is not a positive number");
        }
    }
    if profile.output_crop == Some(OutputCrop::Square) && profile.output_size.is_some_and(|size| size.width != size.height) {
        return refuse("a square crop has an output size that is not square");
    }
    if !(FPS_LEAST..=FPS_MOST).contains(&profile.fps) {
        return refuse("the frame rate is outside 1 to 60");
    }
    if !(100..=10_000).contains(&profile.screen_flash_timeout_ms) {
        return refuse("the screen flash timeout is outside 100 ms to 10 seconds");
    }
    if profile.photo_quality == 0 || profile.photo_quality > 100 {
        return refuse("the photo quality is outside 1 to 100");
    }
    match profile.mode {
        CaptureMode::Video | CaptureMode::PhotoVideo => {
            if profile.video_size.is_none() {
                return refuse("a video has no size");
            }
            if profile.mode == CaptureMode::PhotoVideo && profile.photo_size.is_none() {
                return refuse("a photo video has no photo size");
            }
            if !(VIDEO_LEAST_MS..=VIDEO_MOST_MS).contains(&profile.max_duration_ms) {
                return refuse("the video limit is outside 1 second to 10 minutes");
            }
            if profile.min_take_ms >= profile.max_duration_ms {
                return refuse("the least take is not below the limit");
            }
        }
        CaptureMode::Photo => {
            if profile.max_duration_ms != 0 || profile.min_take_ms != 0 || profile.audio || profile.video_size.is_some() || profile.stabilization != VideoStabilization::Off {
                return refuse("a photo has no limit, no least take, no sound, no video size and no stabilization");
            }
        }
    }
    Ok(profile)
}

/// The stabilization to set on the video connection: the requested one when the device offers it (`Off` always), otherwise `None` and the platform keeps its own.
#[uniffi::export]
pub fn stabilization_mode(requested: VideoStabilization, supported: Vec<VideoStabilization>) -> Option<VideoStabilization> {
    (requested == VideoStabilization::Off || supported.contains(&requested)).then_some(requested)
}
