use super::{capture_framing, capture_photo_edit, capture_short_field, capture_upright_plan, capture_video_plan, CaptureFraming};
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

#[test]
fn inv_capture_87_framed_square_of_a_turned_take() {
    let plan = capture_video_plan(size(1280, 720), -90, false, 4_000_000, 29.97, true, None, None).unwrap();
    assert_eq!(plan.framing.crop, rect(0, 280, 720, 720));
    let encode = plan.encode.unwrap();
    assert_eq!((encode.width, encode.height, encode.rotation_degrees), (720, 720, 270));
    assert_eq!((encode.bitrate, encode.frame_rate, encode.reencode), (4_000_000, 30, true));
    let scaled = capture_video_plan(size(1280, 720), -90, false, 4_000_000, 30.0, true, Some(size(480, 480)), None).unwrap();
    assert_eq!(scaled.framing.output, size(480, 480));
    let encode = scaled.encode.unwrap();
    assert_eq!((encode.width, encode.height, encode.rotation_degrees), (480, 480, 270));
}

#[test]
fn inv_capture_87_framed_whole_frame_matches_the_upright_plan() {
    for rotation in [0, 90, 180, 270] {
        for mirror in [false, true] {
            let plan = capture_video_plan(size(1280, 720), rotation, mirror, 3_000_000, 24.4, false, None, None).unwrap();
            assert_eq!(plan.encode, capture_upright_plan(1280, 720, rotation, mirror, 3_000_000, 24.4));
        }
    }
    let square_source = capture_video_plan(size(720, 720), 0, false, 1, 30.0, true, None, None).unwrap();
    assert_eq!(square_source.encode, None);
}

#[test]
fn inv_capture_87_framed_scale_alone_needs_an_encode() {
    let plan = capture_video_plan(size(1280, 720), 0, false, 2_000_000, 30.0, false, Some(size(640, 360)), None).unwrap();
    let encode = plan.encode.unwrap();
    assert_eq!((encode.width, encode.height, encode.rotation_degrees), (640, 360, 0));
}

#[test]
fn inv_capture_87_framed_invalid_input_is_refused() {
    let refused = |source, rotation, output| matches!(capture_video_plan(source, rotation, false, 1, 30.0, false, output, None), Err(MediaError::InvalidSpec { .. }));
    assert!(refused(size(0, 720), 0, None));
    assert!(refused(size(1280, 720), 45, None));
    assert!(refused(size(1280, 720), 0, Some(size(640, 361))));
    assert!(refused(size(1280, 720), 0, Some(size(2560, 1440))));
}

#[test]
fn inv_capture_100_photo_is_the_preset_size() {
    let target = size(1080, 1920);
    let exact = capture_photo_edit(size(2376, 4224), target, false).unwrap();
    assert_eq!((exact.crop, exact.output_size, exact.max_size, exact.enlarge, exact.rotation_degrees), (None, Some(target), None, true, 0));
    let cropped = capture_photo_edit(size(3024, 4032), target, true).unwrap();
    let crop = cropped.crop.unwrap();
    assert_eq!((crop.x, crop.y, crop.width, crop.height), (378.0 / 3024.0, 0.0, 2268.0 / 3024.0, 1.0));
    assert_eq!((cropped.output_size, cropped.mirror), (Some(target), true));
    let enlarged = capture_photo_edit(size(720, 1280), target, false).unwrap();
    assert_eq!((enlarged.crop, enlarged.output_size), (None, Some(target)));
    let landscape = capture_photo_edit(size(4224, 2376), target, false).unwrap();
    assert_eq!((landscape.crop, landscape.output_size), (None, Some(size(1920, 1080))));
    assert!(matches!(capture_photo_edit(size(0, 1280), target, false), Err(MediaError::InvalidSpec { .. })));
    assert!(matches!(capture_photo_edit(size(720, 1280), size(1080, 0), false), Err(MediaError::InvalidSpec { .. })));
}

#[test]
fn inv_capture_100_video_is_the_preset_size() {
    let preset = Some(size(1280, 720));
    let plan = |source, output, square| capture_video_plan(source, -90, false, 4_000_000, 30.0, square, output, preset).unwrap();
    let same = plan(size(1280, 720), None, false);
    assert_eq!((same.encode, same.framing.output), (None, size(720, 1280)));
    let smaller = plan(size(1920, 1080), None, false);
    assert_eq!((smaller.framing.crop, smaller.framing.output), (rect(0, 0, 1080, 1920), size(720, 1280)));
    let encode = smaller.encode.unwrap();
    assert_eq!((encode.width, encode.height, encode.rotation_degrees), (720, 1280, 270));
    let cropped = plan(size(1440, 1080), None, false);
    assert_eq!((cropped.framing.crop, cropped.framing.output), (rect(135, 0, 810, 1440), size(720, 1280)));
    let encode = cropped.encode.unwrap();
    assert_eq!((encode.width, encode.height), (720, 1280));
    let explicit = plan(size(1280, 720), Some(size(360, 640)), false);
    assert_eq!(explicit.framing.output, size(360, 640));
    let square = plan(size(1280, 720), None, true);
    assert_eq!((square.framing.crop, square.framing.output), (rect(0, 280, 720, 720), size(720, 720)));
}

#[test]
fn inv_capture_100_photo_source_covers_the_target() {
    use super::{capture_profile, pick_format, CaptureKind, CaptureMode, FormatCandidate, FpsRange};
    let candidate = |photos: Vec<PixelSize>| FormatCandidate { video_size: size(1280, 720), photo_sizes: photos, frame_rates: vec![FpsRange { low: 30, high: 30 }], high_photo_quality: true, highest_photo_quality: true, visible_short_span: None };
    let mut photo_video = capture_profile(CaptureKind::Photo);
    photo_video.mode = CaptureMode::PhotoVideo;
    for profile in [capture_profile(CaptureKind::Photo), photo_video] {
        let choice = pick_format(vec![candidate(vec![size(1280, 720), size(4224, 2376)])], profile.clone()).unwrap();
        assert_eq!(choice.photo_size, Some(size(4224, 2376)));
        let choice = pick_format(vec![candidate(vec![size(1080, 1920), size(3024, 4032)])], profile).unwrap();
        assert_eq!(choice.photo_size, Some(size(1080, 1920)));
    }
}
