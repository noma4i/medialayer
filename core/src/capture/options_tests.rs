use super::*;
use crate::api::MediaError;
use crate::ffi::PixelSize;

fn size(width: u32, height: u32) -> PixelSize {
    PixelSize { width, height }
}

const KINDS: [CaptureKind; 3] = [CaptureKind::Photo, CaptureKind::Moment, CaptureKind::Circle];

fn refused(profile: CaptureProfile) -> bool {
    matches!(check_capture_profile(profile), Err(MediaError::InvalidSpec { .. }))
}

#[test]
fn inv_capture_01_all_preset_fields() {
    let literal = |mode, video_size, photo_size, max_duration_ms, min_take_ms, audio, stabilization| CaptureProfile {
        mode,
        video_size,
        photo_size,
        fps: 30,
        max_duration_ms,
        min_take_ms,
        audio,
        mirror_front_video: false,
        mirror_front_photo: false,
        stabilization,
        photo_quality: 90,
        reduces_red_eye: false,
        capture_aspect: None,
        output_crop: None,
        output_size: None,
        start_zoom: None,
        center_stage: None,
        mirror_front_preview: None,
    };
    assert_eq!(capture_profile(CaptureKind::Photo), literal(CaptureMode::Photo, None, Some(size(1080, 1920)), 0, 0, false, VideoStabilization::Off));
    assert_eq!(capture_profile(CaptureKind::Moment), literal(CaptureMode::Video, Some(size(1280, 720)), None, 10_000, 500, true, VideoStabilization::Off));
    assert_eq!(capture_profile(CaptureKind::Circle), literal(CaptureMode::Video, Some(size(720, 1280)), None, 60_000, 0, true, VideoStabilization::Cinematic));
}

#[test]
fn inv_capture_01_options_mix_on_any_preset_and_stay_independent() {
    let aspects = [None, Some(CaptureAspect::Automatic), Some(CaptureAspect::SixteenNine), Some(CaptureAspect::FourThree), Some(CaptureAspect::Widest)];
    let crops = [None, Some(OutputCrop::None), Some(OutputCrop::Square)];
    let zooms = [None, Some(StartZoom::One), Some(StartZoom::Minimum), Some(StartZoom::Ratio { value: 1.5 })];
    let stages = [None, Some(CenterStage::System), Some(CenterStage::Off), Some(CenterStage::On)];
    let mirrors = [None, Some(true), Some(false)];
    for kind in KINDS {
        let base = capture_profile(kind);
        for aspect in aspects {
            for crop in crops {
                for zoom in zooms {
                    for stage in stages {
                        for mirror in mirrors {
                            let profile = CaptureProfile { capture_aspect: aspect, output_crop: crop, start_zoom: zoom, center_stage: stage, mirror_front_preview: mirror, ..base };
                            assert_eq!(check_capture_profile(profile).unwrap(), profile, "{kind:?} {aspect:?} {crop:?} {zoom:?} {stage:?} {mirror:?}");
                            assert_eq!((profile.mode, profile.video_size, profile.photo_size, profile.fps, profile.stabilization), (base.mode, base.video_size, base.photo_size, base.fps, base.stabilization));
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn inv_capture_01_preview_mirror_is_independent_of_the_file_mirror() {
    let mirrored_preview_plain_file = CaptureProfile { mirror_front_preview: Some(true), mirror_front_video: false, mirror_front_photo: false, ..capture_profile(CaptureKind::Moment) };
    assert_eq!(check_capture_profile(mirrored_preview_plain_file).unwrap(), mirrored_preview_plain_file);
    let plain_preview_mirrored_file = CaptureProfile { mirror_front_preview: Some(false), mirror_front_video: true, mirror_front_photo: true, ..capture_profile(CaptureKind::Photo) };
    assert_eq!(check_capture_profile(plain_preview_mirrored_file).unwrap(), plain_preview_mirrored_file);
    assert_eq!((mirrored_preview_plain_file.mirror_front_preview, mirrored_preview_plain_file.mirror_front_video), (Some(true), false));
    assert_eq!((plain_preview_mirrored_file.mirror_front_preview, plain_preview_mirrored_file.mirror_front_photo), (Some(false), true));
}

#[test]
fn inv_capture_01_a_bad_zoom_ratio_is_refused_and_a_good_one_is_not() {
    let moment = capture_profile(CaptureKind::Moment);
    for value in [0.0_f32, -1.0, -0.001, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(refused(CaptureProfile { start_zoom: Some(StartZoom::Ratio { value }), ..moment }), "{value}");
        assert!(refused(CaptureProfile { start_zoom: Some(StartZoom::Ratio { value }), ..capture_profile(CaptureKind::Photo) }), "photo {value}");
    }
    for value in [0.5_f32, 1.0, 3.0, f32::MIN_POSITIVE] {
        assert!(check_capture_profile(CaptureProfile { start_zoom: Some(StartZoom::Ratio { value }), ..moment }).is_ok(), "{value}");
    }
}

#[test]
fn inv_capture_01_an_output_size_with_a_zero_side_or_a_nonsquare_square_is_refused() {
    let circle = capture_profile(CaptureKind::Circle);
    for bad in [size(0, 640), size(640, 0), size(0, 0)] {
        assert!(refused(CaptureProfile { output_size: Some(bad), ..circle }), "{bad:?}");
        assert!(refused(CaptureProfile { output_size: Some(bad), output_crop: Some(OutputCrop::Square), ..circle }), "square {bad:?}");
    }
    assert!(refused(CaptureProfile { output_size: Some(size(640, 480)), output_crop: Some(OutputCrop::Square), ..circle }));
    assert!(refused(CaptureProfile { output_size: Some(size(480, 640)), output_crop: Some(OutputCrop::Square), ..capture_profile(CaptureKind::Photo) }));
    assert!(check_capture_profile(CaptureProfile { output_size: Some(size(640, 640)), output_crop: Some(OutputCrop::Square), ..circle }).is_ok());
    assert!(check_capture_profile(CaptureProfile { output_size: Some(size(480, 640)), output_crop: None, ..circle }).is_ok());
    assert!(check_capture_profile(CaptureProfile { output_size: Some(size(480, 640)), output_crop: Some(OutputCrop::None), ..circle }).is_ok());
    // Size against the real crop is judged at the format choice, not against the requested size.
    assert!(check_capture_profile(CaptureProfile { output_size: Some(size(4000, 3000)), ..circle }).is_ok());
}

#[test]
fn inv_capture_01_the_old_refusals_still_hold_with_options_set() {
    let options = |profile: CaptureProfile| CaptureProfile { capture_aspect: Some(CaptureAspect::Widest), output_crop: Some(OutputCrop::Square), start_zoom: Some(StartZoom::Minimum), center_stage: Some(CenterStage::Off), mirror_front_preview: Some(true), ..profile };
    let moment = options(capture_profile(CaptureKind::Moment));
    assert!(refused(CaptureProfile { fps: 0, ..moment }));
    assert!(refused(CaptureProfile { video_size: None, ..moment }));
    assert!(refused(CaptureProfile { max_duration_ms: 999, ..moment }));
    let photo = options(capture_profile(CaptureKind::Photo));
    assert!(refused(CaptureProfile { audio: true, ..photo }));
    assert!(refused(CaptureProfile { photo_quality: 101, ..photo }));
}
