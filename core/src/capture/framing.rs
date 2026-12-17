use crate::api::MediaError;
use crate::ffi::PixelSize;
use crate::send_prep::{CropFractions, PhotoEdit, PixelRect};

/// The crop of a captured frame and the size the written pixels get.
/// `crop` is in the frame as the viewer sees it: after the turn, before the mirror.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct CaptureFraming {
    pub crop: PixelRect,
    pub output: PixelSize,
}

fn invalid(detail: &str) -> MediaError {
    MediaError::InvalidSpec { detail: detail.to_string() }
}

/// Short-side field of view of a native frame in micro-degrees, from the horizontal field the camera reports.
/// `frame` is the native size before any turn: its width is the horizontal side. A frame not wider than high keeps the horizontal field.
/// `None` for a zero side, a field that is not finite or outside (0, 180) degrees, or a result that rounds to 0.
#[uniffi::export]
pub fn capture_short_field(frame: PixelSize, horizontal_degrees: f64) -> Option<u32> {
    if frame.width == 0 || frame.height == 0 || !horizontal_degrees.is_finite() || horizontal_degrees <= 0.0 || horizontal_degrees >= 180.0 {
        return None;
    }
    let degrees = if frame.width <= frame.height {
        horizontal_degrees
    } else {
        let half = (horizontal_degrees / 2.0).to_radians();
        let ratio = f64::from(frame.height) / f64::from(frame.width);
        2.0 * (half.tan() * ratio).atan().to_degrees()
    };
    let micro = (degrees * 1_000_000.0).round();
    if micro >= 1.0 { Some(micro as u32) } else { None }
}

/// Geometry of the preview and the file for one frame (the displayed sides, after the turn, before the mirror).
/// Without `square` the crop is the whole frame. With `square` it is the centered square of the short side, offsets floored.
/// `output_size` defaults to the crop size. A given size keeps the crop ratio exactly and never exceeds the crop (no upscaling).
/// Zero sides, a wrong ratio and a larger size give `InvalidSpec`.
#[uniffi::export]
pub fn capture_framing(frame: PixelSize, square: bool, output_size: Option<PixelSize>) -> Result<CaptureFraming, MediaError> {
    if frame.width == 0 || frame.height == 0 {
        return Err(invalid("the frame has a zero side"));
    }
    let crop = if square {
        let side = frame.width.min(frame.height);
        PixelRect { x: (frame.width - side) / 2, y: (frame.height - side) / 2, width: side, height: side }
    } else {
        PixelRect { x: 0, y: 0, width: frame.width, height: frame.height }
    };
    let output = match output_size {
        None => PixelSize { width: crop.width, height: crop.height },
        Some(size) => {
            if size.width == 0 || size.height == 0 {
                return Err(invalid("the output size has a zero side"));
            }
            if u64::from(size.width) * u64::from(crop.height) != u64::from(size.height) * u64::from(crop.width) {
                return Err(invalid("the output size does not keep the crop ratio"));
            }
            if size.width > crop.width || size.height > crop.height {
                return Err(invalid("the output size is larger than the crop"));
            }
            size
        }
    };
    Ok(CaptureFraming { crop, output })
}

fn orient_like(frame: PixelSize, target: PixelSize) -> PixelSize {
    let swap = (frame.width > frame.height && target.height > target.width) || (frame.height > frame.width && target.width > target.height);
    if swap { PixelSize { width: target.height, height: target.width } } else { target }
}

/// The centered crop of `frame` that has the aspect of `preset` (sides swapped to the orientation of the frame) and that size as the output, up or down.
/// The crop sides are rounded down to whole pixels. Zero sides give `InvalidSpec`.
pub fn capture_preset_framing(frame: PixelSize, preset: PixelSize) -> Result<CaptureFraming, MediaError> {
    if frame.width == 0 || frame.height == 0 {
        return Err(invalid("the frame has a zero side"));
    }
    if preset.width == 0 || preset.height == 0 {
        return Err(invalid("the preset size has a zero side"));
    }
    let output = orient_like(frame, preset);
    let (frame_w, frame_h) = (u64::from(frame.width), u64::from(frame.height));
    let (out_w, out_h) = (u64::from(output.width), u64::from(output.height));
    let (width, height) = if frame_w * out_h > out_w * frame_h { ((frame_h * out_w / out_h).max(1), frame_h) } else { (frame_w, (frame_w * out_h / out_w).max(1)) };
    let (width, height) = (width as u32, height as u32);
    let crop = PixelRect { x: (frame.width - width) / 2, y: (frame.height - height) / 2, width, height };
    Ok(CaptureFraming { crop, output })
}

/// The photo edit that makes a frame the preset size: the centered crop of the upright frame to the preset aspect (oriented like the frame), scaled to the preset exactly.
/// A crop that is the whole frame gives `crop` `None`. Zero sides give `InvalidSpec`.
#[uniffi::export]
pub fn capture_photo_edit(upright: PixelSize, target: PixelSize, mirror: bool) -> Result<PhotoEdit, MediaError> {
    let framing = capture_preset_framing(upright, target)?;
    let crop = framing.crop;
    let whole = crop.width == upright.width && crop.height == upright.height;
    let fractions = (!whole).then(|| CropFractions {
        x: f64::from(crop.x) / f64::from(upright.width),
        y: f64::from(crop.y) / f64::from(upright.height),
        width: f64::from(crop.width) / f64::from(upright.width),
        height: f64::from(crop.height) / f64::from(upright.height),
    });
    Ok(PhotoEdit { max_size: None, enlarge: true, crop: fractions, output_size: Some(framing.output), mirror, rotation_degrees: 0 })
}
