use super::framing::{capture_framing, capture_preset_framing, CaptureFraming};
use crate::api::MediaError;
use crate::ffi::PixelSize;
use crate::media_info::display_frame_size;
use crate::send_prep::VideoPlan;

/// What the platform read from a finished take: the stored pixel size, the turn its matrix asks for (a multiple of 90), and the bitrate and frame rate it was recorded at.
/// Only a mirrored take is re-encoded: the reflection matrix of an iOS front take breaks the server, so it is baked into the pixels. A plain turn (90, 180, 270) stays as the metadata tag, every player and the server read it.
/// `None` when `mirror` is false, whatever the turn: the take goes as it is.
/// With `mirror` a plan that re-encodes at the size the viewer sees (sides swapped on 90 and 270), the bitrate and frame rate of the take, and the turn to bake together with the mirror.
#[uniffi::export]
pub fn capture_upright_plan(width: u32, height: u32, rotation_degrees: i32, mirror: bool, bitrate: u32, frame_rate: f32) -> Option<VideoPlan> {
    let rotation = rotation_degrees.rem_euclid(360) as u32;
    if !mirror {
        return None;
    }
    let (width, height) = if rotation % 180 == 90 { (height, width) } else { (width, height) };
    Some(encode_plan(width, height, rotation, bitrate, frame_rate))
}

fn encode_plan(width: u32, height: u32, rotation: u32, bitrate: u32, frame_rate: f32) -> VideoPlan {
    VideoPlan { reencode: true, width, height, bitrate, frame_rate: frame_rate.round().max(1.0) as u32, rotation_degrees: rotation }
}

/// The framing of a take and the one encode it needs.
/// `encode` is `None` when the take is delivered as it is: no mirror, the crop is the whole upright frame and the output keeps its size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct CaptureVideoPlan {
    pub framing: CaptureFraming,
    pub encode: Option<VideoPlan>,
}

/// Plan for a take of stored size `source` that the viewer sees turned by `rotation_degrees` (a multiple of 90).
/// The framing is computed on the upright size. One encode writes `framing.output` with the turn to bake and the mirror.
/// Without `output_size` and `square`, a `preset` frames the take: the centered crop to the preset aspect (oriented like the take), scaled to the preset exactly. A take already that size is delivered as it is.
/// Zero sides, a turn that is not a multiple of 90, a wrong ratio and a larger output give `InvalidSpec`.
#[uniffi::export]
#[allow(clippy::too_many_arguments)]
pub fn capture_video_plan(source: PixelSize, rotation_degrees: i32, mirror: bool, bitrate: u32, frame_rate: f32, square: bool, output_size: Option<PixelSize>, preset: Option<PixelSize>) -> Result<CaptureVideoPlan, MediaError> {
    if rotation_degrees.rem_euclid(90) != 0 {
        return Err(MediaError::InvalidSpec { detail: "the turn is not a multiple of 90".to_string() });
    }
    let Some(upright) = display_frame_size(source.width, source.height, rotation_degrees) else {
        return Err(MediaError::InvalidSpec { detail: "the source has a zero side".to_string() });
    };
    let frame = PixelSize { width: upright.width, height: upright.height };
    let framing = match preset {
        Some(preset) if output_size.is_none() && !square => capture_preset_framing(frame, preset)?,
        _ => capture_framing(frame, square, output_size)?,
    };
    let whole = framing.crop.width == upright.width && framing.crop.height == upright.height;
    let scaled = framing.output.width != framing.crop.width || framing.output.height != framing.crop.height;
    let encode = if mirror || !whole || scaled {
        Some(encode_plan(framing.output.width, framing.output.height, rotation_degrees.rem_euclid(360) as u32, bitrate, frame_rate))
    } else {
        None
    };
    Ok(CaptureVideoPlan { framing, encode })
}
