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
        screen_flash_enabled: false,
        screen_flash_timeout_ms: 1000,
        ultra_wide: false,
        flip_while_recording: false,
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
fn inv_capture_01_preview_mirror_helper_explicit_wins_and_none_follows_the_file_flag() {
    for kind in KINDS {
        let base = capture_profile(kind);
        let photo = base.mode == CaptureMode::Photo;
        for (video, picture) in [(false, false), (true, false), (false, true), (true, true)] {
            let file = CaptureProfile { mirror_front_video: video, mirror_front_photo: picture, ..base };
            let followed = if photo { picture } else { video };
            assert_eq!(capture_front_preview_mirror(CaptureProfile { mirror_front_preview: None, ..file }), followed, "{kind:?} {video} {picture}");
            assert!(capture_front_preview_mirror(CaptureProfile { mirror_front_preview: Some(true), ..file }), "{kind:?} {video} {picture}");
            assert!(!capture_front_preview_mirror(CaptureProfile { mirror_front_preview: Some(false), ..file }), "{kind:?} {video} {picture}");
        }
    }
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

fn format(video: PixelSize, photos: &[PixelSize], rates: &[(u32, u32)]) -> FormatCandidate {
    FormatCandidate { video_size: video, photo_sizes: photos.to_vec(), frame_rates: rates.iter().map(|&(low, high)| FpsRange { low, high }).collect(), high_photo_quality: true, highest_photo_quality: false, visible_short_span: None }
}

fn pick_with(list: &[FormatCandidate], kind: CaptureKind, aspect: Option<CaptureAspect>) -> Option<u32> {
    pick_format(list.to_vec(), CaptureProfile { capture_aspect: aspect, ..capture_profile(kind) }).map(|choice| choice.index)
}

#[test]
fn inv_capture_02_an_absent_or_automatic_aspect_keeps_the_complete_choice_of_every_preset() {
    let wide = FormatCandidate { highest_photo_quality: true, ..format(size(1280, 720), &[size(1920, 1080)], &[(30, 30)]) };
    let boxy = format(size(1440, 1080), &[size(1440, 1080)], &[(30, 30)]);
    let list = vec![boxy, wide];
    let expected = [(CaptureKind::Photo, Some(size(1920, 1080))), (CaptureKind::Moment, None), (CaptureKind::Circle, None)];
    for (kind, photo_size) in expected {
        for aspect in [None, Some(CaptureAspect::Automatic), Some(CaptureAspect::Widest)] {
            let choice = pick_format(list.clone(), CaptureProfile { capture_aspect: aspect, ..capture_profile(kind) });
            assert_eq!(choice, Some(FormatChoice { index: 1, photo_size, frame_rate: FpsRange { low: 30, high: 30 } }), "{kind:?} {aspect:?}");
        }
    }
}

#[test]
fn inv_capture_02_an_explicit_four_three_picks_the_boxy_format_the_default_does_not() {
    let list = [format(size(1280, 720), &[], &[(30, 30)]), format(size(1440, 1080), &[], &[(30, 30)])];
    assert_eq!(pick_with(&list, CaptureKind::Circle, None), Some(0));
    assert_eq!(pick_with(&list, CaptureKind::Circle, Some(CaptureAspect::FourThree)), Some(1));
    assert_eq!(pick_with(&list, CaptureKind::Circle, Some(CaptureAspect::SixteenNine)), Some(0));
    assert_eq!(pick_with(&list, CaptureKind::Moment, Some(CaptureAspect::FourThree)), Some(1));
    assert_eq!(pick_with(&list, CaptureKind::Photo, Some(CaptureAspect::FourThree)), None, "a photo profile still needs photo sizes");
}

#[test]
fn inv_capture_02_rotated_formats_match_the_aspect_in_either_orientation() {
    let list = [format(size(1080, 1920), &[], &[(30, 30)]), format(size(1080, 1440), &[], &[(30, 30)]), format(size(1440, 1080), &[], &[(30, 30)])];
    assert_eq!(pick_with(&list, CaptureKind::Moment, Some(CaptureAspect::FourThree)), Some(1), "3:4 and 4:3 tie, the penalty then the first");
    assert_eq!(pick_with(&list[1..], CaptureKind::Moment, Some(CaptureAspect::SixteenNine)), Some(0), "the nearest to 16:9 when none matches");
    assert_eq!(pick_with(&list, CaptureKind::Moment, Some(CaptureAspect::SixteenNine)), Some(0));
}

#[test]
fn inv_capture_02_the_requested_rate_ranks_before_the_aspect_and_ties_keep_the_first() {
    let slow_boxy = format(size(1440, 1080), &[], &[(15, 24)]);
    let fast_wide = format(size(1280, 720), &[], &[(30, 30)]);
    assert_eq!(pick_with(&[slow_boxy.clone(), fast_wide.clone()], CaptureKind::Circle, Some(CaptureAspect::FourThree)), Some(1), "no 4:3 at the requested rate");
    let fast_boxy = format(size(1440, 1080), &[], &[(24, 60)]);
    assert_eq!(pick_with(&[fast_wide.clone(), fast_boxy.clone()], CaptureKind::Circle, Some(CaptureAspect::FourThree)), Some(1));
    assert_eq!(pick_with(&[slow_boxy.clone(), format(size(1000, 1000), &[], &[(15, 24)])], CaptureKind::Circle, Some(CaptureAspect::FourThree)), Some(0), "no format holds the rate: the aspect decides");
    assert_eq!(pick_with(&[fast_boxy.clone(), fast_boxy], CaptureKind::Circle, Some(CaptureAspect::FourThree)), Some(0));
}

#[test]
fn inv_capture_02_without_a_match_the_nearest_aspect_wins() {
    let square = format(size(1000, 1000), &[], &[(30, 30)]);
    let wide = format(size(1920, 1080), &[], &[(30, 30)]);
    let ultra = format(size(2560, 1080), &[], &[(30, 30)]);
    assert_eq!(pick_with(&[wide.clone(), square.clone(), ultra.clone()], CaptureKind::Moment, Some(CaptureAspect::FourThree)), Some(1));
    assert_eq!(pick_with(&[square, ultra, wide], CaptureKind::Moment, Some(CaptureAspect::SixteenNine)), Some(2));
}

#[test]
fn inv_capture_02_a_photo_profile_skips_formats_without_photos_and_keeps_the_list_index() {
    let boxy_bare = format(size(1440, 1080), &[], &[(30, 30)]);
    let wide = format(size(1280, 720), &[size(1920, 1080)], &[(30, 30)]);
    assert_eq!(pick_with(&[boxy_bare.clone(), wide.clone()], CaptureKind::Photo, Some(CaptureAspect::FourThree)), Some(1));
    let boxy = format(size(1440, 1080), &[size(4000, 3000), size(1440, 1080)], &[(30, 30)]);
    let choice = pick_format(vec![boxy_bare, wide, boxy], CaptureProfile { capture_aspect: Some(CaptureAspect::FourThree), ..capture_profile(CaptureKind::Photo) }).unwrap();
    assert_eq!((choice.index, choice.photo_size), (2, Some(size(4000, 3000))), "the smallest photo that covers the 1080x1920 target");
}

#[test]
fn inv_capture_02_an_explicit_aspect_beats_the_size_of_the_profile() {
    let list = [format(size(1440, 1080), &[], &[(30, 30)]), format(size(1280, 720), &[], &[(30, 30)]), format(size(1920, 1080), &[], &[(30, 30)])];
    let asking_boxy = CaptureProfile { video_size: Some(size(1440, 1080)), capture_aspect: Some(CaptureAspect::SixteenNine), ..capture_profile(CaptureKind::Moment) };
    assert_eq!(pick_format(list.to_vec(), asking_boxy).map(|choice| choice.index), Some(2), "16:9 wins, the area nearest to the requested size decides");
    let plain = CaptureProfile { capture_aspect: None, ..asking_boxy };
    assert_eq!(pick_format(list.to_vec(), plain).map(|choice| choice.index), Some(0));
}

#[test]
fn inv_capture_02_a_format_with_a_zero_side_is_ignored_for_an_explicit_aspect() {
    let broken = format(size(0, 720), &[], &[(30, 30)]);
    let boxy = format(size(1440, 1080), &[], &[(30, 30)]);
    assert_eq!(pick_with(&[broken.clone(), boxy], CaptureKind::Moment, Some(CaptureAspect::FourThree)), Some(1), "the index stays the one of the list");
    assert_eq!(pick_with(&[broken], CaptureKind::Moment, Some(CaptureAspect::SixteenNine)), None);
}

fn span(video: PixelSize, rates: &[(u32, u32)], value: Option<u32>) -> FormatCandidate {
    FormatCandidate { visible_short_span: value, ..format(video, &[size(1920, 1080)], rates) }
}

#[test]
fn inv_capture_02_widest_follows_the_measured_field_not_the_resolution() {
    let (full, cropped) = (span(size(1280, 960), &[(30, 30)], Some(3120)), span(size(1920, 1080), &[(30, 30)], Some(2367)));
    assert_eq!(pick_with(&[full.clone(), cropped.clone()], CaptureKind::Circle, Some(CaptureAspect::Widest)), Some(0), "the lower resolution sees the wider field");
    let (full, cropped) = (span(size(1280, 960), &[(30, 30)], Some(2367)), span(size(1920, 1080), &[(30, 30)], Some(3120)));
    assert_eq!(pick_with(&[full, cropped], CaptureKind::Circle, Some(CaptureAspect::Widest)), Some(1), "the data decides, not the shape");
    let square = span(size(1000, 1000), &[(30, 30)], Some(3120));
    let narrow = span(size(1920, 1080), &[(30, 30)], Some(2367));
    assert_eq!(pick_with(&[narrow, square], CaptureKind::Circle, Some(CaptureAspect::Widest)), Some(1));
    let (a, b) = (span(size(1920, 1080), &[(30, 30)], Some(3120)), span(size(1280, 720), &[(30, 30)], Some(3120)));
    assert_eq!(pick_with(&[a.clone(), b.clone()], CaptureKind::Moment, Some(CaptureAspect::Widest)), Some(1), "equal spans: the old penalty");
    assert_eq!(pick_with(&[a.clone(), a], CaptureKind::Moment, Some(CaptureAspect::Widest)), Some(0), "then the first");
}

#[test]
fn inv_capture_02_widest_ranks_the_rate_first_and_unknown_below_known() {
    let slow_wide = span(size(1280, 960), &[(15, 24)], Some(3120));
    let fast_narrow = span(size(1920, 1080), &[(30, 30)], Some(2367));
    assert_eq!(pick_with(&[slow_wide.clone(), fast_narrow.clone()], CaptureKind::Circle, Some(CaptureAspect::Widest)), Some(1));
    let unknown = span(size(1280, 720), &[(30, 30)], None);
    assert_eq!(pick_with(&[unknown.clone(), fast_narrow], CaptureKind::Circle, Some(CaptureAspect::Widest)), Some(1));
    assert_eq!(pick_with(&[unknown, span(size(1280, 960), &[(30, 30)], Some(0))], CaptureKind::Circle, Some(CaptureAspect::Widest)), Some(0), "no positive span keeps the legacy ranking");
}

#[test]
fn inv_capture_02_widest_ignores_a_format_without_photos_or_with_a_zero_side_and_the_default_ignores_spans() {
    let wide = span(size(1280, 720), &[(30, 30)], Some(2000));
    let bare = FormatCandidate { photo_sizes: vec![], ..span(size(1280, 960), &[(30, 30)], Some(3120)) };
    assert_eq!(pick_with(&[bare, wide.clone()], CaptureKind::Photo, Some(CaptureAspect::Widest)), Some(1), "no photo: excluded for a photo profile");
    let broken = span(size(0, 960), &[(30, 30)], Some(3120));
    assert_eq!(pick_with(&[broken, wide.clone()], CaptureKind::Moment, Some(CaptureAspect::Widest)), Some(1), "a zero side: excluded, the index stays");
    let big = span(size(1440, 1080), &[(30, 30)], Some(3120));
    assert_eq!(pick_with(&[big.clone(), wide.clone()], CaptureKind::Moment, None), Some(1), "no aspect: the spans are not read");
    assert_eq!(pick_with(&[big, wide], CaptureKind::Moment, Some(CaptureAspect::Automatic)), Some(1));
}

#[test]
fn inv_capture_98_the_screen_flash_timeout_is_checked() {
    let photo = capture_profile(CaptureKind::Photo);
    for timeout in [99, 10_001] {
        assert!(refused(CaptureProfile { screen_flash_timeout_ms: timeout, ..photo }), "{timeout}");
    }
    for timeout in [100, 10_000] {
        assert!(check_capture_profile(CaptureProfile { screen_flash_timeout_ms: timeout, ..photo }).is_ok(), "{timeout}");
    }
    for kind in KINDS {
        let profile = capture_profile(kind);
        assert_eq!((profile.screen_flash_enabled, profile.screen_flash_timeout_ms), (false, 1000), "{kind:?}");
    }
}
