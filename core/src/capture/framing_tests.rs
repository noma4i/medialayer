use super::{capture_framing, capture_short_field, CaptureFraming};
use crate::api::MediaError;
use crate::ffi::PixelSize;
use crate::send_prep::PixelRect;

fn size(width: u32, height: u32) -> PixelSize {
    PixelSize { width, height }
}

fn rect(x: u32, y: u32, width: u32, height: u32) -> PixelRect {
    PixelRect { x, y, width, height }
}

fn is_invalid(result: Result<CaptureFraming, MediaError>) -> bool {
    matches!(result, Err(MediaError::InvalidSpec { .. }))
}

#[test]
fn inv_capture_02_framing_square_landscape_and_portrait() {
    let landscape = capture_framing(size(1440, 1080), true, None).unwrap();
    assert_eq!(landscape.crop, rect(180, 0, 1080, 1080));
    assert_eq!(landscape.output, size(1080, 1080));
    let portrait = capture_framing(size(1080, 1440), true, None).unwrap();
    assert_eq!(portrait.crop, rect(0, 180, 1080, 1080));
    let tall = capture_framing(size(720, 1280), true, None).unwrap();
    assert_eq!(tall.crop, rect(0, 280, 720, 720));
}

#[test]
fn inv_capture_02_framing_odd_floors_offset() {
    let framing = capture_framing(size(1001, 600), true, None).unwrap();
    assert_eq!(framing.crop, rect(200, 0, 600, 600));
}

#[test]
fn inv_capture_02_framing_square_frame_and_full_frame_unchanged() {
    let square = capture_framing(size(800, 800), true, None).unwrap();
    assert_eq!(square.crop, rect(0, 0, 800, 800));
    let full = capture_framing(size(1440, 1080), false, None).unwrap();
    assert_eq!(full.crop, rect(0, 0, 1440, 1080));
    assert_eq!(full.output, size(1440, 1080));
}

#[test]
fn inv_capture_02_framing_native_output_is_accepted() {
    let framing = capture_framing(size(1440, 1080), true, Some(size(1080, 1080))).unwrap();
    assert_eq!(framing.output, size(1080, 1080));
}

#[test]
fn inv_capture_02_framing_valid_downscale() {
    let square = capture_framing(size(1440, 1080), true, Some(size(480, 480))).unwrap();
    assert_eq!(square.output, size(480, 480));
    let full = capture_framing(size(1920, 1080), false, Some(size(960, 540))).unwrap();
    assert_eq!(full.output, size(960, 540));
}

#[test]
fn inv_capture_02_framing_wrong_ratio_is_invalid() {
    assert!(is_invalid(capture_framing(size(1440, 1080), true, Some(size(480, 360)))));
    assert!(is_invalid(capture_framing(size(1920, 1080), false, Some(size(960, 541)))));
}

#[test]
fn inv_capture_02_framing_zero_sides_are_invalid() {
    assert!(is_invalid(capture_framing(size(0, 1080), true, None)));
    assert!(is_invalid(capture_framing(size(1080, 0), false, None)));
    assert!(is_invalid(capture_framing(size(1080, 1080), true, Some(size(0, 480)))));
    assert!(is_invalid(capture_framing(size(1080, 1080), true, Some(size(480, 0)))));
}

#[test]
fn inv_capture_02_framing_oversize_is_invalid() {
    assert!(is_invalid(capture_framing(size(1440, 1080), true, Some(size(1081, 1081)))));
    assert!(is_invalid(capture_framing(size(1920, 1080), false, Some(size(3840, 2160)))));
}

#[test]
fn inv_capture_02_framing_u32_boundary() {
    let max = u32::MAX;
    let full = capture_framing(size(max, max - 1), false, Some(size(max, max - 1))).unwrap();
    assert_eq!(full.crop, rect(0, 0, max, max - 1));
    let square = capture_framing(size(max, max - 1), true, None).unwrap();
    assert_eq!(square.crop, rect(0, 0, max - 1, max - 1));
    assert_eq!(capture_framing(size(max, 2), true, None).unwrap().crop, rect((max - 2) / 2, 0, 2, 2));
    assert!(is_invalid(capture_framing(size(max, max - 1), false, Some(size(max - 1, max - 1)))));
}

#[test]
fn inv_capture_02_field_native_landscape_sizes() {
    assert_eq!(capture_short_field(size(1440, 1080), 90.0), Some(73_739_795));
    assert_eq!(capture_short_field(size(1920, 1080), 90.0), Some(58_715_507));
}

#[test]
fn inv_capture_02_field_portrait_and_square_keep_horizontal() {
    assert_eq!(capture_short_field(size(1080, 1440), 90.0), Some(90_000_000));
    assert_eq!(capture_short_field(size(1080, 1080), 90.0), Some(90_000_000));
}

#[test]
fn inv_capture_02_field_reduced_size_same_angle() {
    assert_eq!(capture_short_field(size(720, 540), 90.0), capture_short_field(size(1440, 1080), 90.0));
    assert_eq!(capture_short_field(size(960, 540), 90.0), capture_short_field(size(1920, 1080), 90.0));
}

#[test]
fn inv_capture_02_field_invalid_inputs_are_none() {
    let frame = size(1440, 1080);
    for degrees in [0.0, -1.0, -90.0, 180.0, 181.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(capture_short_field(frame, degrees), None);
    }
    assert_eq!(capture_short_field(size(0, 1080), 90.0), None);
    assert_eq!(capture_short_field(size(1440, 0), 90.0), None);
    assert_eq!(capture_short_field(size(u32::MAX, 1), 1e-9), None);
}
