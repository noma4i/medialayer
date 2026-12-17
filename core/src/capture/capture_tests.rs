use super::*;
use crate::api::MediaError;
use crate::ffi::PixelSize;

fn size(width: u32, height: u32) -> PixelSize {
    PixelSize { width, height }
}

fn flash_unit(has: bool) -> CameraFacts {
    CameraFacts { has_torch: has, has_photo_flash: has, ..CameraFacts::default() }
}

fn range(low: u32, high: u32) -> FpsRange {
    FpsRange { low, high }
}

fn photo_profile() -> CaptureProfile {
    capture_profile(CaptureKind::Photo)
}

fn moment() -> CaptureProfile {
    capture_profile(CaptureKind::Moment)
}

#[test]
fn inv_capture_01_the_three_profiles_are_the_table_and_a_bad_profile_is_refused() {
    let photo = photo_profile();
    assert_eq!((photo.mode, photo.photo_size, photo.video_size, photo.fps, photo.max_duration_ms, photo.audio, photo.photo_quality), (CaptureMode::Photo, Some(size(1080, 1920)), None, 30, 0, false, 90));
    let moment = moment();
    assert_eq!((moment.video_size, moment.fps, moment.max_duration_ms, moment.min_take_ms, moment.audio), (Some(size(1280, 720)), 30, 10_000, 500, true));
    let circle = capture_profile(CaptureKind::Circle);
    assert_eq!((circle.video_size, circle.fps, circle.max_duration_ms, circle.min_take_ms, circle.audio), (Some(size(720, 1280)), 30, 60_000, 0, true));
    for kind in [CaptureKind::Photo, CaptureKind::Moment, CaptureKind::Circle] {
        assert_eq!(check_capture_profile(capture_profile(kind)).unwrap(), capture_profile(kind));
    }
    let broken: Vec<(&str, CaptureProfile)> = vec![
        ("a side is zero", CaptureProfile { video_size: Some(size(0, 720)), ..moment }),
        ("a photo side is zero", CaptureProfile { photo_size: Some(size(10, 0)), ..photo }),
        ("fps 0", CaptureProfile { fps: 0, ..moment }),
        ("fps 61", CaptureProfile { fps: 61, ..moment }),
        ("quality 0", CaptureProfile { photo_quality: 0, ..photo }),
        ("quality 101", CaptureProfile { photo_quality: 101, ..photo }),
        ("video without a size", CaptureProfile { video_size: None, ..moment }),
        ("limit under 1 s", CaptureProfile { max_duration_ms: 999, ..moment }),
        ("limit over 10 min", CaptureProfile { max_duration_ms: 600_001, ..moment }),
        ("least take at the limit", CaptureProfile { min_take_ms: 10_000, ..moment }),
        ("photo with a limit", CaptureProfile { max_duration_ms: 5_000, ..photo }),
        ("photo with sound", CaptureProfile { audio: true, ..photo }),
        ("photo with a video size", CaptureProfile { video_size: Some(size(1, 1)), ..photo }),
        ("photo with a stabilization", CaptureProfile { stabilization: VideoStabilization::Standard, ..photo }),
    ];
    for (name, profile) in broken {
        assert!(matches!(check_capture_profile(profile), Err(MediaError::InvalidSpec { .. })), "{name}");
    }
}

#[test]
fn inv_capture_02_the_format_is_picked_by_one_table_of_penalties() {
    let candidate = |video: PixelSize, photos: Vec<PixelSize>, rates: Vec<FpsRange>, high: bool, highest: bool| FormatCandidate { video_size: video, photo_sizes: photos, frame_rates: rates, high_photo_quality: high, highest_photo_quality: highest, visible_short_span: None };
    let sd = candidate(size(640, 480), vec![size(640, 480)], vec![range(15, 30)], false, false);
    let hd = candidate(size(1280, 720), vec![size(4000, 2250)], vec![range(15, 30)], true, true);
    let tall = candidate(size(1080, 1920), vec![size(1080, 1920)], vec![range(24, 60)], true, false);
    let no_photo = candidate(size(1280, 720), vec![], vec![range(30, 30)], false, false);
    let circle = capture_profile(CaptureKind::Circle);
    let pick = |list: &[FormatCandidate], profile| pick_format(list.to_vec(), profile).map(|choice| choice.index);
    let full = candidate(size(1920, 1080), vec![size(1920, 1080)], vec![range(30, 30)], true, false);
    assert_eq!(pick(&[sd.clone(), tall.clone(), hd.clone()], circle), Some(2), "the side order does not matter, the 16:9 area of 720x1280 is the area of 1280x720");
    assert_eq!(pick(&[full, sd.clone(), hd.clone()], moment()), Some(2), "the area nearest to the target wins among formats of one aspect");
    assert_eq!(pick(&[sd.clone(), hd.clone()], moment()), Some(1), "a 4:3 format pays the aspect penalty");
    assert_eq!(pick(&[no_photo.clone(), hd.clone()], photo_profile()), Some(1), "a photo profile skips a format without photo sizes");
    assert_eq!(pick(std::slice::from_ref(&no_photo), photo_profile()), None);
    assert_eq!(pick(&[no_photo], moment()), Some(0), "a video profile does not need photo sizes");
    assert_eq!(pick(&[], moment()), None);
    let choice = pick_format(vec![hd.clone(), tall.clone()], photo_profile()).unwrap();
    assert_eq!((choice.index, choice.photo_size), (1, Some(size(1080, 1920))));
    let rates = candidate(size(1280, 720), vec![], vec![range(60, 120), range(24, 30), range(10, 40)], false, false);
    assert_eq!(pick_format(vec![rates.clone()], moment()).unwrap().frame_rate, range(24, 30), "the range that holds 30 and is the narrowest");
    let slow = candidate(size(1280, 720), vec![], vec![range(10, 24)], false, false);
    assert_eq!(pick_format(vec![slow], moment()).unwrap().frame_rate, range(10, 24), "the nearest range when none holds the target");
    assert_eq!(pick_format(vec![candidate(size(1280, 720), vec![], vec![], false, false)], moment()).unwrap().frame_rate, range(30, 30));
    let ties = [hd.clone(), hd];
    assert_eq!(pick(&ties, moment()), Some(0), "equal penalties keep the first");
}

#[test]
fn inv_capture_03_photo_sizes_follow_the_aspect_of_the_video_and_the_flags_follow_the_pixels() {
    let video = vec![size(1280, 720), size(1920, 1080), size(640, 480)];
    let jpeg = vec![size(4000, 3000), size(4032, 2268), size(1920, 1080), size(1080, 1920), size(640, 480)];
    let list = format_candidates(video, jpeg, vec![range(30, 30)]);
    assert_eq!(list[0].photo_sizes, vec![size(4032, 2268), size(1920, 1080), size(1080, 1920)], "16:9 and 9:16 sit in one aspect, 4:3 does not");
    assert_eq!((list[0].high_photo_quality, list[0].highest_photo_quality), (true, false));
    assert_eq!(list[2].photo_sizes, vec![size(4000, 3000), size(640, 480)]);
    assert_eq!((list[2].high_photo_quality, list[2].highest_photo_quality), (true, true));
    assert!(list.iter().all(|candidate| candidate.frame_rates == vec![range(30, 30)]));
    let none = format_candidates(vec![size(1280, 720)], vec![], vec![]);
    assert_eq!((none[0].photo_sizes.len(), none[0].high_photo_quality, none[0].highest_photo_quality), (0, false, false));
}

#[test]
fn inv_capture_04_the_zoom_stays_between_the_minimum_and_the_ceiling() {
    for (current, factor, min, max, expected) in [
        (1.0, 2.0, 1.0, 10.0, 2.0),
        (4.0, 10.0, 1.0, 30.0, 15.0),
        (4.0, 0.1, 1.0, 10.0, 1.0),
        (2.0, 1.5, 1.0, 2.5, 2.5),
        (2.0, f32::NAN, 1.0, 10.0, 2.0),
        (2.0, 0.0, 1.0, 10.0, 2.0),
        (2.0, -3.0, 1.0, 10.0, 2.0),
        (2.0, f32::INFINITY, 1.0, 10.0, 2.0),
        (1.0, 2.0, 3.0, 2.0, 3.0),
    ] {
        assert_eq!(zoom_target(current, factor, min, max), expected, "{current} * {factor} in {min}..{max}");
    }
}

#[test]
fn inv_capture_06_the_verdict_of_a_recording_follows_the_table() {
    use RecordEnd::{Completed, Failed, LimitReached};
    use RecordVerdict as V;
    for (started, closed, discard, end, length, expected) in [
        (true, true, false, Completed, Some(900), V::Skip),
        (true, false, true, Completed, Some(900), V::Skip),
        (false, true, false, Failed, None, V::Skip),
        (false, false, false, Completed, Some(900), V::CameraNotReady),
        (true, false, false, Failed, Some(900), V::Failed),
        (true, false, false, Completed, None, V::Failed),
        (true, false, false, Completed, Some(500), V::TooShort),
        (true, false, false, Completed, Some(0), V::TooShort),
        (true, false, false, Completed, Some(501), V::Deliver),
        (true, false, false, LimitReached, Some(10_000), V::Deliver),
    ] {
        assert_eq!(record_verdict(started, closed, discard, end, length, 500), expected, "{started} {closed} {discard} {end:?} {length:?}");
    }
    assert_eq!(record_verdict(true, false, false, Completed, Some(1), 0), V::Deliver);
    assert_eq!(record_verdict(true, false, false, Completed, Some(0), 0), V::TooShort);
}

#[test]
fn the_microphone_is_lost_when_the_video_runs_over_a_second_ahead_of_the_sound() {
    for (audio, video, expected) in [(-1, 5_000_000, false), (4_000_000, 5_000_000, false), (4_000_000, 5_000_001, true), (5_000_000, 4_000_000, false), (0, 1_000_000, false), (0, 1_000_001, true)] {
        assert_eq!(microphone_lost(audio, video), expected, "{audio} {video}");
    }
}

#[test]
fn a_take_ended_by_a_lost_microphone_is_judged_like_the_limit() {
    let profile = moment();
    let recording = drive(profile, ready(profile), &[CaptureEvent::Start, CaptureEvent::RecordStarted]).0;
    for (length, delivered) in [(Some(10_000), true), (Some(501), true), (Some(500), false), (Some(400), false)] {
        let (lost, lost_actions) = drive(profile, recording, &[CaptureEvent::RecordFinished { end: RecordEnd::MicrophoneLost }, CaptureEvent::RecordSettled { duration_ms: length }]);
        let (limit, limit_actions) = drive(profile, recording, &[CaptureEvent::RecordFinished { end: RecordEnd::LimitReached }, CaptureEvent::RecordSettled { duration_ms: length }]);
        assert_eq!((lost.state.outcome, lost.state.refused_ms), (limit.state.outcome, limit.state.refused_ms), "{length:?}");
        assert_eq!(lost_actions, limit_actions, "{length:?}");
        assert_eq!(matches!(lost.state.outcome, Some(TakeOutcome::Captured { .. })), delivered, "{length:?}");
        if !delivered { assert_eq!(lost.state.outcome, Some(TakeOutcome::Refused { reason: CameraRefusal::TooShort })); }
    }
}

#[test]
fn inv_capture_08_the_frame_gate_passes_the_first_frame_and_then_the_rate() {
    assert!(frame_gate(None, 5, 12.0));
    assert!(!frame_gate(Some(1000), 1050, 12.0));
    assert!(!frame_gate(Some(1000), 1083, 12.0));
    assert!(frame_gate(Some(1000), 1084, 12.0));
    assert!(frame_gate(Some(1000), 900, 12.0), "a clock that went back resets the mark");
    assert!(!frame_gate(Some(1000), 5000, 0.0));
    assert!(!frame_gate(Some(1000), 5000, f64::NAN));
    assert_eq!(capture_tick_ms(), 100);
}

fn drive(profile: CaptureProfile, run: CaptureRun, events: &[CaptureEvent]) -> (CaptureRun, Vec<CaptureAction>) {
    let mut run = run;
    let mut actions = Vec::new();
    for event in events {
        let step = capture_step(run, *event, profile);
        run = step.run;
        actions.extend(step.actions);
    }
    (run, actions)
}

fn opened(profile: CaptureProfile) -> CaptureRun {
    let open = [CaptureEvent::DemandOn, CaptureEvent::Opened { zoom_min: 1.0, zoom_max: 30.0, facts: flash_unit(true) }, CaptureEvent::Streaming { on: true }];
    drive(profile, capture_run(CameraLens::Back), &open).0
}

fn ready(profile: CaptureProfile) -> CaptureRun {
    drive(profile, opened(profile), &[CaptureEvent::AudioFlow { flowing: true }]).0
}

fn recording(profile: CaptureProfile) -> CaptureRun {
    drive(profile, ready(profile), &[CaptureEvent::Start, CaptureEvent::RecordStarted]).0
}

fn phase(run: &CaptureRun) -> CameraPhase {
    run.state.phase
}

#[test]
fn inv_capture_09_a_command_acts_only_in_the_phase_that_takes_it() {
    let photo = photo_profile();
    let moment = moment();
    let idle = capture_run(CameraLens::Back);
    let opening = drive(photo, idle, &[CaptureEvent::DemandOn]).0;
    for (name, profile, run, event) in [
        ("photo in idle", photo, idle, CaptureEvent::Photo),
        ("photo while opening", photo, opening, CaptureEvent::Photo),
        ("start in idle", moment, idle, CaptureEvent::Start),
        ("stop in ready", moment, ready(moment), CaptureEvent::Stop),
        ("photo with a video profile", moment, ready(moment), CaptureEvent::Photo),
        ("start with a photo profile", photo, ready(photo), CaptureEvent::Start),
        ("start while recording", moment, recording(moment), CaptureEvent::Start),
        ("photo while recording", moment, recording(moment), CaptureEvent::Photo),
        ("zoom while opening", photo, opening, CaptureEvent::ZoomBy { factor: 2.0 }),
        ("cancel in ready", moment, ready(moment), CaptureEvent::Cancel),
    ] {
        let step = capture_step(run, event, profile);
        assert_eq!((step.run, step.actions), (run, vec![]), "{name}");
    }
    let shot = drive(photo, ready(photo), &[CaptureEvent::Photo]);
    assert_eq!(shot.1, vec![CaptureAction::TakePhoto]);
    assert!(shot.0.state.shooting);
    let again = drive(photo, shot.0, &[CaptureEvent::Photo]);
    assert_eq!((again.0, again.1.len()), (shot.0, 0), "a second shot waits for the first photo");
    let done = drive(photo, shot.0, &[CaptureEvent::PhotoDone { ok: false }]).0;
    assert_eq!((done.state.shooting, done.state.fault, phase(&done)), (false, Some(CameraRefusal::PhotoFailed), CameraPhase::Ready));
    let good = drive(photo, done, &[CaptureEvent::Photo, CaptureEvent::PhotoDone { ok: true }]).0;
    assert_eq!(good.state.fault, None);
}

#[test]
fn inv_capture_10_a_lens_change_during_a_recording_throws_it_away_and_switches_after_its_end() {
    let profile = moment();
    let (run, actions) = drive(profile, recording(profile), &[CaptureEvent::SetLens { lens: CameraLens::Front }]);
    assert_eq!((phase(&run), actions), (CameraPhase::Stopping, vec![CaptureAction::EndRecording { discard: true }]));
    assert_eq!(run.state.lens, CameraLens::Back, "the lens stays until the recording ended");
    let (after, actions) = drive(profile, run, &[CaptureEvent::RecordFinished { end: RecordEnd::Completed }]);
    assert_eq!(actions, vec![CaptureAction::Discard, CaptureAction::Bind { lens: CameraLens::Front }]);
    assert_eq!((phase(&after), after.state.lens, after.state.fault), (CameraPhase::Opening, CameraLens::Front, None));

    let photo = photo_profile();
    let mut flashed = ready(photo);
    flashed = drive(photo, flashed, &[CaptureEvent::SetTorch { on: true }]).0;
    assert!(flashed.state.torch);
    let (flipped, actions) = drive(photo, flashed, &[CaptureEvent::SetLens { lens: CameraLens::Front }]);
    assert_eq!((phase(&flipped), flipped.state.torch, actions), (CameraPhase::Opening, false, vec![CaptureAction::Bind { lens: CameraLens::Front }]));

    let mut torch = ready(profile);
    torch = drive(profile, torch, &[CaptureEvent::SetTorch { on: true }]).0;
    let flipped = drive(profile, torch, &[CaptureEvent::SetLens { lens: CameraLens::Front }]).0;
    assert!(flipped.state.torch, "the torch of a video stays on a lens change");
    let (reopened, actions) = drive(profile, flipped, &[CaptureEvent::Opened { zoom_min: 1.0, zoom_max: 8.0, facts: flash_unit(true) }]);
    assert_eq!(actions, vec![CaptureAction::SetTorch { on: true }]);
    assert_eq!(reopened.state.zoom_max, 8.0);
    let (no_unit, actions) = drive(profile, flipped, &[CaptureEvent::Opened { zoom_min: 1.0, zoom_max: 8.0, facts: flash_unit(false) }]);
    assert_eq!((no_unit.state.torch, actions.len()), (false, 0), "a camera without a flash unit drops the torch");
}

#[test]
fn inv_capture_11_leaving_the_screen_unbinds_in_every_phase_and_throws_a_recording_away() {
    let profile = moment();
    let idle = capture_run(CameraLens::Front);
    let runs = [
        ("opening", drive(profile, idle, &[CaptureEvent::DemandOn]).0),
        ("ready", ready(profile)),
        ("recording", recording(profile)),
        ("stopping", drive(profile, recording(profile), &[CaptureEvent::Stop]).0),
        ("failed", drive(profile, idle, &[CaptureEvent::DemandOn, CaptureEvent::Refuse { reason: CameraRefusal::NoCamera }]).0),
    ];
    for (name, run) in runs {
        let (after, actions) = drive(profile, run, &[CaptureEvent::DemandOff]);
        assert_eq!(actions, vec![CaptureAction::Unbind], "{name}");
        assert_eq!((phase(&after), after.state.recorded_ms, after.state.fault, after.starting, after.started, after.open), (CameraPhase::Idle, 0, None, false, false, false), "{name}");
        let late = drive(profile, after, &[CaptureEvent::RecordFinished { end: RecordEnd::Completed }, CaptureEvent::RecordSettled { duration_ms: Some(9000) }, CaptureEvent::Streaming { on: true }]);
        assert_eq!((late.0, late.1.len()), (after, 0), "{name}: late platform events do nothing");
    }
    let (again, actions) = drive(profile, capture_run(CameraLens::Back), &[CaptureEvent::DemandOff]);
    assert_eq!((phase(&again), actions.len()), (CameraPhase::Idle, 0));
    let (back, actions) = drive(profile, runs_lens_front(), &[CaptureEvent::DemandOff, CaptureEvent::DemandOn]);
    assert_eq!((back.state.lens, actions.last().copied()), (CameraLens::Front, Some(CaptureAction::Bind { lens: CameraLens::Front })), "the lens survives a leave");
}

fn runs_lens_front() -> CaptureRun {
    drive(photo_profile(), capture_run(CameraLens::Back), &[CaptureEvent::SetLens { lens: CameraLens::Front }, CaptureEvent::DemandOn]).0
}

#[test]
fn inv_capture_12_ready_needs_an_open_camera_and_a_running_preview() {
    let profile = photo_profile();
    let open = CaptureEvent::Opened { zoom_min: 1.0, zoom_max: 5.0, facts: flash_unit(false) };
    let phases = |events: &[CaptureEvent]| phase(&drive(profile, capture_run(CameraLens::Back), events).0);
    assert_eq!(phases(&[CaptureEvent::DemandOn, open]), CameraPhase::Opening);
    assert_eq!(phases(&[CaptureEvent::DemandOn, CaptureEvent::Streaming { on: true }]), CameraPhase::Opening);
    assert_eq!(phases(&[CaptureEvent::DemandOn, CaptureEvent::Streaming { on: true }, open]), CameraPhase::Ready);
    assert_eq!(phases(&[CaptureEvent::DemandOn, open, CaptureEvent::Streaming { on: true }]), CameraPhase::Ready);
    assert_eq!(phases(&[CaptureEvent::DemandOn, open, CaptureEvent::Streaming { on: true }, CaptureEvent::Streaming { on: false }]), CameraPhase::Opening);
    assert_eq!(phases(&[CaptureEvent::DemandOn, open, CaptureEvent::Streaming { on: true }, CaptureEvent::CameraClosed]), CameraPhase::Opening);
    assert_eq!(phases(&[CaptureEvent::DemandOn, open, CaptureEvent::Streaming { on: true }, CaptureEvent::CameraClosed, open]), CameraPhase::Ready);
    let moment = moment();
    let during = drive(moment, recording(moment), &[CaptureEvent::Streaming { on: false }]).0;
    assert_eq!(phase(&during), CameraPhase::Recording, "a recording does not stop because the preview stalls");
}

#[test]
fn inv_capture_19_a_reset_restarts_once_per_demand_and_the_second_one_fails() {
    let profile = moment();
    let reset = CaptureEvent::Fault { kind: FaultKind::Reset };
    let (restarted, actions) = drive(profile, recording(profile), &[reset]);
    assert_eq!(actions, vec![CaptureAction::Restart { lens: CameraLens::Back }]);
    assert_eq!((phase(&restarted), restarted.recovery_spent, restarted.started, restarted.state.recorded_ms), (CameraPhase::Opening, true, false, 0));
    let (failed, actions) = drive(profile, restarted, &[reset]);
    assert_eq!((phase(&failed), failed.state.fault, actions), (CameraPhase::Failed, Some(CameraRefusal::Busy), vec![CaptureAction::Unbind]));
    let (other, _) = drive(profile, ready(profile), &[CaptureEvent::Fault { kind: FaultKind::Other }]);
    assert_eq!((phase(&other), other.state.fault), (CameraPhase::Failed, Some(CameraRefusal::ConfigureFailed)));
    let (again, actions) = drive(profile, failed, &[CaptureEvent::DemandOn]);
    assert_eq!((phase(&again), again.recovery_spent, again.state.fault, actions), (CameraPhase::Opening, false, None, vec![CaptureAction::Bind { lens: CameraLens::Back }]));
    let idle_fault = drive(profile, capture_run(CameraLens::Back), &[reset]);
    assert_eq!((idle_fault.0, idle_fault.1.len()), (capture_run(CameraLens::Back), 0));
}

#[test]
fn inv_capture_20_a_recording_runs_start_to_verdict_and_the_limit_ends_it_by_itself() {
    let profile = moment();
    let (starting, actions) = drive(profile, ready(profile), &[CaptureEvent::Start]);
    assert_eq!((phase(&starting), starting.starting, actions), (CameraPhase::Ready, true, vec![CaptureAction::BeginRecording]));
    assert!(drive(profile, starting, &[CaptureEvent::Start]).1.is_empty(), "no second start before the start event");
    let running = drive(profile, starting, &[CaptureEvent::RecordStarted, CaptureEvent::Tick { recorded_ms: 300 }]).0;
    assert_eq!((phase(&running), running.state.recorded_ms), (CameraPhase::Recording, 300));
    assert_eq!(drive(profile, ready(profile), &[CaptureEvent::Tick { recorded_ms: 9 }]).0.state.recorded_ms, 0, "no length outside a recording");

    let stopped = drive(profile, running, &[CaptureEvent::Stop, CaptureEvent::RecordFinished { end: RecordEnd::Completed }]);
    assert_eq!((phase(&stopped.0), stopped.1.clone()), (CameraPhase::Stopping, vec![CaptureAction::EndRecording { discard: false }, CaptureAction::ReadClip]));
    let delivered = drive(profile, stopped.0, &[CaptureEvent::RecordSettled { duration_ms: Some(2_000) }]);
    assert_eq!((delivered.1, phase(&delivered.0), delivered.0.state.fault, delivered.0.state.recorded_ms), (vec![CaptureAction::Deliver], CameraPhase::Ready, None, 0));

    let by_limit = drive(profile, running, &[CaptureEvent::RecordFinished { end: RecordEnd::LimitReached }, CaptureEvent::RecordSettled { duration_ms: Some(10_000) }]);
    assert_eq!((by_limit.1, phase(&by_limit.0)), (vec![CaptureAction::ReadClip, CaptureAction::Deliver], CameraPhase::Ready));

    for (name, end, length, action, fault) in [
        ("too short", RecordEnd::Completed, Some(400), CaptureAction::Discard, Some(CameraRefusal::TooShort)),
        ("no length", RecordEnd::Completed, None, CaptureAction::Discard, Some(CameraRefusal::RecordFailed)),
        ("failed end", RecordEnd::Failed, Some(2_000), CaptureAction::Discard, Some(CameraRefusal::RecordFailed)),
    ] {
        let (after, actions) = drive(profile, running, &[CaptureEvent::RecordFinished { end }, CaptureEvent::RecordSettled { duration_ms: length }]);
        assert_eq!((actions.last().copied(), after.state.fault, phase(&after)), (Some(action), fault, CameraPhase::Ready), "{name}");
    }
    let (never, actions) = drive(profile, starting, &[CaptureEvent::RecordFinished { end: RecordEnd::Failed }]);
    assert_eq!((actions, never.state.fault, phase(&never)), (vec![CaptureAction::Discard], Some(CameraRefusal::NotReady), CameraPhase::Ready));

    let (cancelled, actions) = drive(profile, running, &[CaptureEvent::Cancel, CaptureEvent::RecordFinished { end: RecordEnd::Completed }]);
    assert_eq!((actions, cancelled.state.fault, phase(&cancelled)), (vec![CaptureAction::EndRecording { discard: true }, CaptureAction::Discard], None, CameraPhase::Ready));
    let (early, actions) = drive(profile, starting, &[CaptureEvent::Cancel, CaptureEvent::RecordStarted, CaptureEvent::RecordFinished { end: RecordEnd::Completed }]);
    assert_eq!((actions, phase(&early)), (vec![CaptureAction::EndRecording { discard: true }, CaptureAction::Discard], CameraPhase::Ready), "a cancel before the start event never records");
}

#[test]
fn inv_capture_05_the_flash_and_the_zoom_of_a_camera_follow_its_unit_and_its_range() {
    let profile = moment();
    let (on, actions) = drive(profile, ready(profile), &[CaptureEvent::SetTorch { on: true }, CaptureEvent::SetTorch { on: true }]);
    assert_eq!((on.state.torch, actions), (true, vec![CaptureAction::SetTorch { on: true }]));
    let open = [CaptureEvent::DemandOn, CaptureEvent::Opened { zoom_min: 1.0, zoom_max: 4.0, facts: flash_unit(false) }, CaptureEvent::Streaming { on: true }, CaptureEvent::SetTorch { on: true }];
    let (without, actions) = drive(profile, capture_run(CameraLens::Back), &open);
    assert_eq!((without.state.torch, actions.len()), (false, 1), "the Bind is the only action: no unit, no torch");
    let (zoomed, actions) = drive(profile, ready(profile), &[CaptureEvent::ZoomBy { factor: 2.0 }, CaptureEvent::ZoomBy { factor: 100.0 }, CaptureEvent::ZoomBy { factor: 100.0 }]);
    assert_eq!((zoomed.state.zoom, actions), (15.0, vec![CaptureAction::SetZoom { ratio: 2.0 }, CaptureAction::SetZoom { ratio: 15.0 }]));
    let wide = drive(profile, capture_run(CameraLens::Back), &[CaptureEvent::DemandOn, CaptureEvent::Opened { zoom_min: 2.0, zoom_max: 6.0, facts: flash_unit(false) }]).0;
    assert_eq!((wide.state.zoom, wide.state.zoom_min, wide.state.zoom_max), (2.0, 2.0, 6.0), "the start zoom is inside the range");
}

#[test]
fn inv_capture_05_start_zoom_resolves_on_each_open_and_sends_one_action() {
    let open = |low: f32, high: f32| CaptureEvent::Opened { zoom_min: low, zoom_max: high, facts: flash_unit(true) };
    let bind = CaptureAction::Bind { lens: CameraLens::Back };
    for base in [photo_profile(), moment()] {
        let with = |start_zoom: Option<StartZoom>| CaptureProfile { start_zoom, ..base };
        let start = |start_zoom: Option<StartZoom>, low: f32, high: f32| drive(with(start_zoom), capture_run(CameraLens::Back), &[CaptureEvent::DemandOn, open(low, high)]);
        for unchanged in [None, Some(StartZoom::One)] {
            let (run, actions) = start(unchanged, 0.5, 8.0);
            assert_eq!((run.state.zoom, actions), (1.0, vec![bind]), "{unchanged:?}");
        }
        let (minimum, actions) = start(Some(StartZoom::Minimum), 0.5, 8.0);
        assert_eq!(minimum.state.zoom, 0.5);
        assert!(actions.starts_with(&[bind]) && actions.iter().filter(|action| **action == CaptureAction::SetZoom { ratio: 0.5 }).count() == 1);
        let (flat, actions) = start(Some(StartZoom::Minimum), 1.0, 8.0);
        assert_eq!((flat.state.zoom, actions), (1.0, vec![bind]), "the minimum at unity needs no action");
        let (capped, actions) = start(Some(StartZoom::Ratio { value: 20.0 }), 1.0, 30.0);
        assert_eq!((capped.state.zoom, actions), (15.0, vec![bind, CaptureAction::SetZoom { ratio: 15.0 }]));
        let (raised, actions) = start(Some(StartZoom::Ratio { value: 0.2 }), 0.5, 8.0);
        assert_eq!((raised.state.zoom, actions), (0.5, vec![bind, CaptureAction::SetZoom { ratio: 0.5 }]));
        let (unity, actions) = start(Some(StartZoom::Ratio { value: 1.0 }), 0.5, 8.0);
        assert_eq!((unity.state.zoom, actions), (1.0, vec![bind]));

        let profile = with(Some(StartZoom::Minimum));
        let (waiting, actions) = drive(profile, capture_run(CameraLens::Back), &[CaptureEvent::DemandOn, open(0.5, 8.0), open(0.5, 8.0)]);
        assert_eq!((waiting.state.zoom, actions.iter().filter(|action| matches!(action, CaptureAction::SetZoom { .. })).count()), (0.5, 1), "a second Opened before Streaming sends nothing");
        let (pinched, actions) = drive(profile, waiting, &[CaptureEvent::Streaming { on: true }, CaptureEvent::ZoomBy { factor: 2.0 }]);
        assert_eq!((pinched.state.zoom, actions), (1.0, vec![CaptureAction::SetZoom { ratio: 1.0 }]), "the pinch is relative to the applied zoom");

        let (front, actions) = drive(profile, pinched, &[CaptureEvent::SetLens { lens: CameraLens::Front }, open(1.0, 4.0)]);
        assert_eq!((front.state.zoom, front.state.zoom_max, actions.iter().any(|action| matches!(action, CaptureAction::SetZoom { .. }))), (1.0, 4.0, false), "the new lens resolves its own range");
        let ratio = with(Some(StartZoom::Ratio { value: 3.0 }));
        let (second, actions) = drive(ratio, opened(ratio), &[CaptureEvent::SetLens { lens: CameraLens::Front }, open(1.0, 2.0)]);
        assert_eq!((second.state.zoom, actions.last().copied()), (2.0, Some(CaptureAction::SetZoom { ratio: 2.0 })), "the ratio is clamped to the rebound range");
    }
    let torch = CaptureProfile { start_zoom: Some(StartZoom::Minimum), ..moment() };
    let flashed = drive(torch, ready(torch), &[CaptureEvent::SetTorch { on: true }, CaptureEvent::SetLens { lens: CameraLens::Front }]).0;
    let (_, actions) = drive(torch, flashed, &[open(0.5, 8.0)]);
    assert_eq!(actions, vec![CaptureAction::SetTorch { on: true }, CaptureAction::SetZoom { ratio: 0.5 }], "the torch keeps its place before the zoom");
}

#[test]
fn inv_capture_14_capture_files_have_one_name_scheme_and_only_those_names_are_orphans() {
    assert_eq!(capture_file_name(CaptureFileKind::Photo, "a1".to_string()), "capture-a1.jpg");
    assert_eq!(capture_file_name(CaptureFileKind::Clip, "a1".to_string()), "capture-a1.mp4");
    for (name, expected) in [("capture-a1.jpg", true), ("capture-a1.mp4", true), ("capture-.jpg", true), ("voice-a1.m4a", false), ("capture-a1.mov", false), ("moment-a1.mp4", false), ("capture-a1", false)] {
        assert_eq!(is_capture_orphan(name.to_string()), expected, "{name}");
    }
}

#[test]
fn inv_capture_13_the_costs_are_rasters_of_the_session_and_of_the_shot() {
    let px = |width: u64, height: u64| width * height * 4;
    assert_eq!(capture_cost(moment()), px(1280, 720) * 3);
    assert_eq!(capture_cost(capture_profile(CaptureKind::Circle)), px(720, 1280) * 3);
    assert_eq!(capture_cost(photo_profile()), px(1080, 1920) * 2);
    assert_eq!(shot_cost(4000, 3000), Some(px(4000, 3000) * 2));
    assert_eq!((shot_cost(0, 10), shot_cost(16_385, 1)), (None, None));
    for reason in [CameraRefusal::PermissionDenied, CameraRefusal::NoCamera, CameraRefusal::Busy, CameraRefusal::MicrophoneBusy, CameraRefusal::ConfigureFailed, CameraRefusal::NotReady, CameraRefusal::TooShort, CameraRefusal::RecordFailed, CameraRefusal::PhotoFailed, CameraRefusal::Memory, CameraRefusal::InCall] {
        assert!(!camera_refusal_text(reason).is_empty());
    }
}

#[test]
fn inv_capture_26_the_stabilization_is_set_only_when_the_device_offers_it() {
    use VideoStabilization::{Cinematic, Off, Standard};
    for (requested, supported, expected) in [
        (Cinematic, vec![Standard, Cinematic], Some(Cinematic)),
        (Cinematic, vec![Standard], None),
        (Standard, vec![], None),
        (Off, vec![], Some(Off)),
    ] {
        assert_eq!(stabilization_mode(requested, supported.clone()), expected, "{requested:?} in {supported:?}");
    }
}

#[test]
fn inv_capture_28_a_too_short_recording_keeps_its_length_in_the_state() {
    let profile = moment();
    let recording = drive(profile, ready(profile), &[CaptureEvent::Start, CaptureEvent::RecordStarted]).0;
    for (name, end, length, refused) in [
        ("under the least take", RecordEnd::Completed, Some(400), Some(400)),
        ("at the least take", RecordEnd::Completed, Some(500), Some(500)),
        ("zero length", RecordEnd::Completed, Some(0), Some(0)),
        ("above the least take", RecordEnd::Completed, Some(501), None),
        ("by the limit", RecordEnd::LimitReached, Some(10_000), None),
        ("no length", RecordEnd::Completed, None, None),
        ("failed end", RecordEnd::Failed, Some(400), None),
    ] {
        let (after, _) = drive(profile, recording, &[CaptureEvent::RecordFinished { end }, CaptureEvent::RecordSettled { duration_ms: length }]);
        assert_eq!((after.state.refused_ms, after.state.recorded_ms), (refused, 0), "{name}");
    }
    let (short, _) = drive(profile, recording, &[CaptureEvent::RecordFinished { end: RecordEnd::Completed }, CaptureEvent::RecordSettled { duration_ms: Some(400) }]);
    assert_eq!(drive(profile, short, &[CaptureEvent::Start]).0.state.refused_ms, None, "a new recording starts without the old length");
    let (cancelled, _) = drive(profile, recording, &[CaptureEvent::Cancel, CaptureEvent::RecordFinished { end: RecordEnd::Completed }]);
    assert_eq!(cancelled.state.refused_ms, None, "a thrown away recording refuses nothing");
}

#[test]
fn inv_call_08_a_call_throws_a_running_recording_away_and_ends_it_with_the_in_call_refusal() {
    let profile = moment();
    let recording = drive(profile, ready(profile), &[CaptureEvent::Start, CaptureEvent::RecordStarted]).0;

    let (ended, actions) = drive(profile, recording, &[CaptureEvent::Revoked { reason: CameraRefusal::InCall }, CaptureEvent::RecordFinished { end: RecordEnd::Completed }]);
    assert_eq!((actions, ended.state.fault, phase(&ended)), (vec![CaptureAction::EndRecording { discard: true }, CaptureAction::Discard], Some(CameraRefusal::InCall), CameraPhase::Ready));

    let idle = ready(profile);
    let (untouched, actions) = drive(profile, idle, &[CaptureEvent::Revoked { reason: CameraRefusal::InCall }]);
    assert_eq!((actions, untouched.state.fault, phase(&untouched)), (Vec::new(), None, CameraPhase::Ready), "a call without a recording changes nothing");
}

#[test]
fn inv_capture_30_a_lens_change_in_a_passing_phase_is_applied_when_that_phase_settles() {
    let profile = moment();
    let front = CaptureEvent::SetLens { lens: CameraLens::Front };
    let back = CaptureEvent::SetLens { lens: CameraLens::Back };
    let finished = CaptureEvent::RecordFinished { end: RecordEnd::Completed };

    let (cancelled, actions) = drive(profile, recording(profile), &[CaptureEvent::Cancel, front]);
    assert_eq!((actions, cancelled.state.lens), (vec![CaptureAction::EndRecording { discard: true }], CameraLens::Back), "the lens waits for the cancel to settle");
    let (after, actions) = drive(profile, cancelled, &[finished]);
    assert_eq!((actions, after.state.lens, phase(&after)), (vec![CaptureAction::Discard, CaptureAction::Bind { lens: CameraLens::Front }], CameraLens::Front, CameraPhase::Opening), "cancel then lens");

    let (stopped, _) = drive(profile, recording(profile), &[CaptureEvent::Stop, front, finished]);
    let (after, actions) = drive(profile, stopped, &[CaptureEvent::RecordSettled { duration_ms: Some(2_000) }]);
    assert_eq!((actions, after.state.lens), (vec![CaptureAction::Deliver, CaptureAction::Bind { lens: CameraLens::Front }], CameraLens::Front), "stop then lens keeps the clip and switches");

    let (after, actions) = drive(profile, cancelled, &[back, finished]);
    assert_eq!((actions, after.state.lens), (vec![CaptureAction::Discard], CameraLens::Back), "a lens asked back to the current one switches nothing");

    let starting = drive(profile, ready(profile), &[CaptureEvent::Start]).0;
    let (after, actions) = drive(profile, starting, &[front, CaptureEvent::RecordStarted, finished]);
    assert_eq!((actions.last().copied(), after.state.lens), (Some(CaptureAction::Bind { lens: CameraLens::Front }), CameraLens::Front), "a lens asked before the start event throws the take away and switches");
    assert!(actions.contains(&CaptureAction::Discard), "{actions:?}");

    let photo = photo_profile();
    let shooting = drive(photo, ready(photo), &[CaptureEvent::Photo]).0;
    let (waiting, actions) = drive(photo, shooting, &[front]);
    assert_eq!((actions.len(), waiting.state.lens), (0, CameraLens::Back), "the lens waits for the photo");
    let (after, actions) = drive(photo, waiting, &[CaptureEvent::PhotoDone { ok: true }]);
    assert_eq!((actions, after.state.lens), (vec![CaptureAction::Bind { lens: CameraLens::Front }], CameraLens::Front), "photo then lens");
}

#[test]
fn inv_capture_32_a_take_starts_only_while_its_microphone_sound_flows_and_losing_it_before_the_take_has_sound_refuses_it() {
    let profile = moment();
    let silent = drive(profile, ready(profile), &[CaptureEvent::AudioFlow { flowing: false }]).0;
    let (waiting, actions) = drive(profile, silent, &[CaptureEvent::Start, CaptureEvent::RecordStarted]);
    assert_eq!((actions, waiting.state.fault, phase(&waiting)), (vec![CaptureAction::BeginRecording], None, CameraPhase::Ready), "a silent microphone is retried by the start: the take waits for its sound");
    let (heard, _) = drive(profile, waiting, &[CaptureEvent::AudioFlow { flowing: true }]);
    assert_eq!(phase(&heard), CameraPhase::Recording, "the sound of a retry starts the take");
    let (cut, actions) = drive(profile, drive(profile, silent, &[CaptureEvent::Start, CaptureEvent::RecordStarted]).0, &[CaptureEvent::AudioFlow { flowing: false }, CaptureEvent::RecordFinished { end: RecordEnd::Completed }]);
    assert_eq!((actions, cut.state.outcome), (vec![CaptureAction::EndRecording { discard: true }, CaptureAction::Discard], Some(TakeOutcome::Refused { reason: CameraRefusal::MicrophoneSilent })), "the silence of the last attempt ends the start microphone silent");

    let flowing = drive(profile, cut, &[CaptureEvent::AudioFlow { flowing: true }]).0;
    let (started, actions) = drive(profile, flowing, &[CaptureEvent::Start, CaptureEvent::RecordStarted]);
    assert_eq!((actions, phase(&started)), (vec![CaptureAction::BeginRecording], CameraPhase::Recording));


    let quiet = CaptureProfile { audio: false, ..moment() };
    let muted = drive(quiet, ready(quiet), &[CaptureEvent::AudioFlow { flowing: false }]).0;
    assert_eq!(drive(quiet, muted, &[CaptureEvent::Start]).1, vec![CaptureAction::BeginRecording], "a profile without sound does not wait for the microphone");
}

#[test]
fn inv_capture_84_a_take_that_lost_its_microphone_ends_and_delivers_the_sound_so_far() {
    let profile = moment();
    let flowing = drive(profile, ready(profile), &[CaptureEvent::AudioFlow { flowing: true }]).0;
    let started = drive(profile, flowing, &[CaptureEvent::Start, CaptureEvent::RecordStarted]).0;
    assert_eq!(phase(&started), CameraPhase::Recording);

    let (stopping, actions) = drive(profile, started, &[CaptureEvent::AudioFlow { flowing: false }]);
    assert_eq!((actions, stopping.state.fault, phase(&stopping), stopping.microphone_lost), (vec![CaptureAction::EndRecording { discard: false }], None, CameraPhase::Stopping, true));
    let (read, actions) = drive(profile, stopping, &[CaptureEvent::RecordFinished { end: RecordEnd::MicrophoneLost }]);
    assert_eq!((actions, read.microphone_lost), (vec![CaptureAction::ReadClip], false));
    let (done, actions) = drive(profile, read, &[CaptureEvent::RecordSettled { duration_ms: Some(2_000) }]);
    assert_eq!((actions, done.state.outcome), (vec![CaptureAction::Deliver], Some(TakeOutcome::Captured { take: 1 })));

    let (completed, actions) = drive(profile, stopping, &[CaptureEvent::RecordFinished { end: RecordEnd::Completed }, CaptureEvent::RecordSettled { duration_ms: Some(2_000) }]);
    assert_eq!((actions, completed.state.fault), (vec![CaptureAction::ReadClip, CaptureAction::Deliver], None), "the platform may report the stop as completed: the lost microphone still delivers");

    let (short, actions) = drive(profile, stopping, &[CaptureEvent::RecordFinished { end: RecordEnd::MicrophoneLost }, CaptureEvent::RecordSettled { duration_ms: Some(300) }]);
    assert_eq!((actions, short.state.outcome), (vec![CaptureAction::ReadClip, CaptureAction::Discard], Some(TakeOutcome::Refused { reason: CameraRefusal::TooShort })));

    let silent = drive(profile, ready(profile), &[CaptureEvent::AudioFlow { flowing: false }]).0;
    let waiting = drive(profile, silent, &[CaptureEvent::Start, CaptureEvent::RecordStarted]).0;
    let (cut, actions) = drive(profile, waiting, &[CaptureEvent::AudioFlow { flowing: false }, CaptureEvent::RecordFinished { end: RecordEnd::Completed }]);
    assert_eq!((actions, cut.state.outcome), (vec![CaptureAction::EndRecording { discard: true }, CaptureAction::Discard], Some(TakeOutcome::Refused { reason: CameraRefusal::MicrophoneSilent })), "a take that never had sound keeps the refusal");
}

#[test]
fn inv_capture_33_the_silence_of_a_take_ends_with_it_and_the_next_start_follows_the_sensor() {
    let profile = moment();
    let silent_take = || {
        let flowing = drive(profile, ready(profile), &[CaptureEvent::AudioFlow { flowing: true }]).0;
        drive(profile, flowing, &[CaptureEvent::Start, CaptureEvent::RecordStarted, CaptureEvent::AudioFlow { flowing: false }, CaptureEvent::RecordFinished { end: RecordEnd::MicrophoneLost }, CaptureEvent::RecordSettled { duration_ms: Some(2_000) }]).0
    };
    let (_, actions) = drive(profile, silent_take(), &[CaptureEvent::Start]);
    assert_eq!(actions, vec![CaptureAction::BeginRecording], "a sensor that reports only during a take (CameraX AudioStats) does not lock the camera after a silent take");

    let (still, actions) = drive(profile, silent_take(), &[CaptureEvent::AudioFlow { flowing: false }, CaptureEvent::Start]);
    assert_eq!((actions, still.state.fault), (vec![CaptureAction::BeginRecording], None), "a sensor that still hears silence after the take is retried by the next start, not refused");
}

#[test]
fn inv_capture_35_every_take_ends_with_one_outcome_that_names_it() {
    let profile = moment();
    let started = |run: CaptureRun| drive(profile, run, &[CaptureEvent::AudioFlow { flowing: true }, CaptureEvent::Start, CaptureEvent::RecordStarted]).0;
    let first = started(ready(profile));
    let take = first.state.take.expect("a started take has an id");
    assert_eq!(first.state.outcome, None, "a running take has no outcome yet");

    let (limited, actions) = drive(profile, first, &[CaptureEvent::RecordFinished { end: RecordEnd::LimitReached }, CaptureEvent::RecordSettled { duration_ms: Some(10_000) }]);
    assert_eq!((actions, limited.state.take, limited.state.outcome), (vec![CaptureAction::ReadClip, CaptureAction::Deliver], Some(take), Some(TakeOutcome::Captured { take })), "the limit delivers the clip without a stop");

    let second = started(limited);
    let next = second.state.take.expect("the next take has an id");
    assert_ne!(next, take, "a new take has a new id");
    assert_eq!(second.state.outcome, None, "a new take clears the outcome of the last one");
    let (revoked, _) = drive(profile, second, &[CaptureEvent::Revoked { reason: CameraRefusal::InCall }, CaptureEvent::RecordFinished { end: RecordEnd::Completed }]);
    assert_eq!((revoked.state.take, revoked.state.outcome), (Some(next), Some(TakeOutcome::Refused { reason: CameraRefusal::InCall })));

    let third = started(revoked);
    let lost_take = third.state.take.expect("the third take has an id");
    let (lost, actions) = drive(profile, third, &[CaptureEvent::Fault { kind: FaultKind::Reset }]);
    assert_eq!((actions, phase(&lost), lost.state.take, lost.state.outcome), (vec![CaptureAction::Restart { lens: CameraLens::Back }], CameraPhase::Opening, Some(lost_take), Some(TakeOutcome::Lost { reason: CameraRefusal::Interrupted })), "a recoverable reset loses the take before the camera opens again");
    let reopened = drive(profile, lost, &[CaptureEvent::Opened { zoom_min: 1.0, zoom_max: 30.0, facts: flash_unit(true) }, CaptureEvent::Streaming { on: true }]).0;
    assert_eq!((phase(&reopened), reopened.state.take, reopened.state.outcome), (CameraPhase::Ready, Some(lost_take), Some(TakeOutcome::Lost { reason: CameraRefusal::Interrupted })), "the outcome survives the recovery");
    let (failed, _) = drive(profile, started(reopened), &[CaptureEvent::Fault { kind: FaultKind::Reset }]);
    assert_eq!((phase(&failed), failed.state.outcome), (CameraPhase::Failed, Some(TakeOutcome::Refused { reason: CameraRefusal::Busy })), "a reset past the recovery refuses the take with the fault");
}

#[test]
fn inv_capture_38_a_take_records_only_after_positive_microphone_sound() {
    let profile = moment();
    let (pending, actions) = drive(profile, opened(profile), &[CaptureEvent::Start, CaptureEvent::RecordStarted]);
    assert_eq!((actions, phase(&pending)), (vec![CaptureAction::BeginRecording], CameraPhase::Ready), "a microphone not heard yet keeps the take out of Recording (CameraX reports sound only during a take)");
    assert_eq!(phase(&drive(profile, pending, &[CaptureEvent::AudioFlow { flowing: true }]).0), CameraPhase::Recording);

    let (silent, actions) = drive(profile, pending, &[CaptureEvent::RecordFinished { end: RecordEnd::Completed }]);
    assert_eq!((actions, silent.state.fault, silent.state.outcome, phase(&silent)), (vec![CaptureAction::Discard], Some(CameraRefusal::MicrophoneSilent), Some(TakeOutcome::Refused { reason: CameraRefusal::MicrophoneSilent }), CameraPhase::Ready), "a take that ends without sound gives no clip");

    let quiet = CaptureProfile { audio: false, ..moment() };
    assert_eq!(phase(&drive(quiet, opened(quiet), &[CaptureEvent::Start, CaptureEvent::RecordStarted]).0), CameraPhase::Recording, "a profile without sound does not wait for the microphone");
}

#[test]
fn inv_capture_39_closing_the_layer_ends_a_running_take_closes_the_camera_and_ignores_later_events() {
    let profile = moment();
    let running = drive(profile, ready(profile), &[CaptureEvent::Start, CaptureEvent::RecordStarted]).0;
    let take = running.state.take;

    let (closed, actions) = drive(profile, running, &[CaptureEvent::LayerClosed]);
    assert_eq!((actions, phase(&closed), closed.state.take, closed.state.outcome), (vec![CaptureAction::EndRecording { discard: true }, CaptureAction::Unbind], CameraPhase::Closed, take, Some(TakeOutcome::Refused { reason: CameraRefusal::Interrupted })));

    let (after, actions) = drive(profile, closed, &[CaptureEvent::DemandOn, CaptureEvent::Start, CaptureEvent::Photo]);
    assert_eq!((actions, phase(&after)), (vec![], CameraPhase::Closed), "a closed camera never opens again");

    let (idle, actions) = drive(profile, capture_run(CameraLens::Back), &[CaptureEvent::LayerClosed]);
    assert_eq!((actions, phase(&idle)), (vec![], CameraPhase::Closed), "an idle camera closes without unbinding");
}

#[test]
fn inv_capture_43_a_failed_camera_is_settled_and_a_lens_change_starts_a_new_attempt() {
    let profile = moment();
    let failed = drive(profile, ready(profile), &[CaptureEvent::Fault { kind: FaultKind::Other }]).0;
    assert_eq!((phase(&failed), failed.state.fault), (CameraPhase::Failed, Some(CameraRefusal::ConfigureFailed)));
    let (same, actions) = drive(profile, failed, &[CaptureEvent::SetLens { lens: CameraLens::Back }]);
    assert_eq!((phase(&same), same.state.fault, actions.len()), (CameraPhase::Failed, Some(CameraRefusal::ConfigureFailed), 0), "the same lens changes nothing");
    let (again, actions) = drive(profile, failed, &[CaptureEvent::SetLens { lens: CameraLens::Front }]);
    assert_eq!((phase(&again), again.state.lens, again.state.fault, again.recovery_spent, actions), (CameraPhase::Opening, CameraLens::Front, None, false, vec![CaptureAction::Bind { lens: CameraLens::Front }]));
}

#[test]
fn inv_capture_43_random_lens_and_fault_sequences_bind_once_per_lens_change_out_of_failed() {
    let mut dice = crate::seeded::Dice::new("inv_capture_43_random_lens_and_fault_sequences_bind_once_per_lens_change_out_of_failed");
    let profile = moment();
    for _ in 0..2_000 {
        let mut run = capture_run(CameraLens::Back);
        for _ in 0..40 {
            let event = match dice.below(7) {
                0 => CaptureEvent::DemandOn,
                1 => CaptureEvent::SetLens { lens: CameraLens::Front },
                2 => CaptureEvent::SetLens { lens: CameraLens::Back },
                3 => CaptureEvent::Fault { kind: FaultKind::Other },
                4 => CaptureEvent::Fault { kind: FaultKind::Reset },
                5 => CaptureEvent::Opened { zoom_min: 1.0, zoom_max: 30.0, facts: flash_unit(true) },
                _ => CaptureEvent::Streaming { on: true },
            };
            let before = run;
            let step = capture_step(before, event, profile);
            let binds = step.actions.iter().filter(|action| matches!(action, CaptureAction::Bind { .. })).count();
            if phase(&before) == CameraPhase::Failed {
                if let CaptureEvent::SetLens { lens } = event {
                    if lens != before.state.lens {
                        assert_eq!((phase(&step.run), binds, step.run.state.lens, step.run.state.fault), (CameraPhase::Opening, 1, lens, None), "{before:?} {event:?}");
                    } else {
                        assert_eq!((phase(&step.run), binds, step.run.state.fault), (CameraPhase::Failed, 0, before.state.fault), "{before:?} {event:?}");
                    }
                } else if !matches!(event, CaptureEvent::DemandOn) {
                    assert_eq!((phase(&step.run), step.run.state.fault), (CameraPhase::Failed, before.state.fault), "fault changes only with a new attempt: {event:?}");
                }
            }
            if phase(&step.run) == CameraPhase::Failed { assert!(step.run.state.fault.is_some()); }
            run = step.run;
        }
    }
}

fn started_take(profile: CaptureProfile) -> CaptureRun {
    drive(profile, ready(profile), &[CaptureEvent::Start, CaptureEvent::RecordStarted]).0
}

#[test]
fn inv_capture_52_leaving_the_screen_mid_take_gives_the_take_its_outcome() {
    let profile = moment();
    let take = started_take(profile).state.take;
    for (name, run) in [
        ("recording", started_take(profile)),
        ("stopping", drive(profile, started_take(profile), &[CaptureEvent::Stop]).0),
        ("reading the clip", drive(profile, started_take(profile), &[CaptureEvent::Stop, CaptureEvent::RecordFinished { end: RecordEnd::Completed }]).0),
    ] {
        let (after, actions) = drive(profile, run, &[CaptureEvent::DemandOff]);
        assert_eq!((phase(&after), actions, after.state.take, after.state.outcome), (CameraPhase::Idle, vec![CaptureAction::Unbind], take, Some(TakeOutcome::Refused { reason: CameraRefusal::Interrupted })), "{name}");
    }
    let settled = drive(profile, started_take(profile), &[CaptureEvent::RecordFinished { end: RecordEnd::LimitReached }, CaptureEvent::RecordSettled { duration_ms: Some(9_000) }]).0;
    let kept = drive(profile, settled, &[CaptureEvent::DemandOff]).0;
    assert_eq!(kept.state.outcome, Some(TakeOutcome::Captured { take: take.unwrap() }), "a take that already ended keeps its outcome");
}

#[test]
fn inv_capture_53_a_delivered_clip_carries_the_lens_of_its_take() {
    let profile = moment();
    let run = started_take(profile);
    assert_eq!(run.take_lens, CameraLens::Back);
    let (after, actions) = drive(profile, run, &[
        CaptureEvent::Stop,
        CaptureEvent::RecordFinished { end: RecordEnd::Completed },
        CaptureEvent::SetLens { lens: CameraLens::Front },
        CaptureEvent::RecordSettled { duration_ms: Some(9_000) },
    ]);
    assert_eq!(actions, vec![CaptureAction::EndRecording { discard: false }, CaptureAction::ReadClip, CaptureAction::Deliver, CaptureAction::Bind { lens: CameraLens::Front }]);
    assert_eq!((after.state.lens, after.take_lens), (CameraLens::Front, CameraLens::Back), "the next session lens does not rewrite the lens of the delivered take");
    let next = drive(profile, after, &[CaptureEvent::Opened { zoom_min: 1.0, zoom_max: 30.0, facts: flash_unit(true) }, CaptureEvent::Streaming { on: true }, CaptureEvent::AudioFlow { flowing: true }, CaptureEvent::Start]).0;
    assert_eq!(next.take_lens, CameraLens::Front, "a new take takes the lens it starts on");
}

#[test]
fn inv_capture_54_a_stop_during_a_pending_start_ends_the_take() {
    let profile = moment();
    let starting = drive(profile, ready(profile), &[CaptureEvent::Start]).0;
    assert!(starting.starting && phase(&starting) == CameraPhase::Ready);
    let (stopped, actions) = drive(profile, starting, &[CaptureEvent::Stop]);
    assert_eq!((phase(&stopped), actions), (CameraPhase::Stopping, vec![CaptureAction::EndRecording { discard: false }]));
    let (late, actions) = drive(profile, stopped, &[CaptureEvent::RecordStarted]);
    assert_eq!((phase(&late), actions.len()), (CameraPhase::Stopping, 0), "a start that lands after the stop does not begin recording");
    let (done, actions) = drive(profile, late, &[CaptureEvent::RecordFinished { end: RecordEnd::Completed }, CaptureEvent::RecordSettled { duration_ms: Some(50) }]);
    assert_eq!((phase(&done), actions.last().copied()), (CameraPhase::Ready, Some(CaptureAction::Discard)));
    assert_eq!(done.state.outcome, Some(TakeOutcome::Refused { reason: CameraRefusal::TooShort }));
    let never = drive(profile, stopped, &[CaptureEvent::RecordFinished { end: RecordEnd::Completed }]).0;
    assert_eq!(never.state.outcome, Some(TakeOutcome::Refused { reason: CameraRefusal::NotReady }));
}

#[test]
fn inv_capture_55_torch_and_zoom_reach_the_platform_only_with_an_open_camera() {
    let profile = moment();
    let idle = capture_run(CameraLens::Back);
    let opening = drive(profile, idle, &[CaptureEvent::DemandOn]).0;
    let failed = drive(profile, opening, &[CaptureEvent::Refuse { reason: CameraRefusal::NoCamera }]).0;
    for (name, run) in [("idle", idle), ("opening", opening), ("failed", failed)] {
        let (after, actions) = drive(profile, run, &[CaptureEvent::SetTorch { on: true }, CaptureEvent::ZoomBy { factor: 2.0 }]);
        assert_eq!((actions.len(), after.state.zoom), (0, 1.0), "{name}: nothing is sent to a camera that is not bound");
    }
    let (reopened, actions) = drive(profile, opening, &[CaptureEvent::SetTorch { on: true }, CaptureEvent::Opened { zoom_min: 1.0, zoom_max: 8.0, facts: flash_unit(true) }]);
    assert_eq!((actions, reopened.state.torch), (vec![CaptureAction::SetTorch { on: true }], true), "the flash asked before the camera opened is applied when it opens");
    let (_, actions) = drive(profile, ready(profile), &[CaptureEvent::SetTorch { on: true }, CaptureEvent::ZoomBy { factor: 2.0 }]);
    assert_eq!(actions, vec![CaptureAction::SetTorch { on: true }, CaptureAction::SetZoom { ratio: 2.0 }]);
}

#[test]
fn inv_capture_56_the_next_take_and_a_lens_change_never_drop_a_delivered_clip() {
    let profile = moment();
    let delivered = drive(profile, started_take(profile), &[CaptureEvent::RecordFinished { end: RecordEnd::LimitReached }, CaptureEvent::RecordSettled { duration_ms: Some(9_000) }]).0;
    let first = delivered.state.take.unwrap();
    let (second, actions) = drive(profile, delivered, &[CaptureEvent::Start]);
    assert_eq!(actions, vec![CaptureAction::BeginRecording], "starting the next take drops nothing");
    assert_eq!(second.state.take, Some(first + 1));
    let (_, actions) = drive(profile, delivered, &[CaptureEvent::SetLens { lens: CameraLens::Front }, CaptureEvent::DemandOff]);
    assert!(actions.iter().all(|action| !matches!(action, CaptureAction::Discard | CaptureAction::EndRecording { .. })), "a lens change and a leave touch no settled clip: {actions:?}");
}

fn model_event(dice: &mut crate::seeded::Dice) -> CaptureEvent {
    match dice.below(20) {
        0 => CaptureEvent::DemandOn,
        1 => CaptureEvent::DemandOff,
        2 => CaptureEvent::Opened { zoom_min: 1.0, zoom_max: 30.0, facts: flash_unit(true) },
        3 => CaptureEvent::Streaming { on: dice.below(4) != 0 },
        4 => CaptureEvent::Fault { kind: if dice.below(2) == 0 { FaultKind::Reset } else { FaultKind::Other } },
        5 => CaptureEvent::Refuse { reason: CameraRefusal::NoCamera },
        6 | 7 => CaptureEvent::Start,
        8 => CaptureEvent::RecordStarted,
        9 => CaptureEvent::Stop,
        10 => CaptureEvent::Cancel,
        11 => CaptureEvent::Revoked { reason: CameraRefusal::InCall },
        12 => CaptureEvent::AudioFlow { flowing: dice.below(5) != 0 },
        13 => CaptureEvent::RecordFinished { end: [RecordEnd::Completed, RecordEnd::LimitReached, RecordEnd::Failed][dice.below(3) as usize] },
        14 => CaptureEvent::RecordSettled { duration_ms: if dice.below(4) == 0 { None } else { Some(dice.below(12_000) as u64) } },
        15 => CaptureEvent::SetLens { lens: if dice.below(2) == 0 { CameraLens::Front } else { CameraLens::Back } },
        16 => CaptureEvent::SetTorch { on: dice.below(2) == 0 },
        17 => CaptureEvent::ZoomBy { factor: 1.5 },
        18 => CaptureEvent::CameraClosed,
        _ => CaptureEvent::LayerClosed,
    }
}

#[test]
fn inv_capture_05_zoom_to_is_absolute_clamped_and_ramped_by_the_platform() {
    let profile = moment();
    let to = |factor: f32, ramp_ms: u32| CaptureEvent::ZoomTo { factor, ramp_ms };
    let (two, _) = drive(profile, ready(profile), &[CaptureEvent::ZoomBy { factor: 2.0 }]);
    let (three, actions) = drive(profile, two, &[to(3.0, 200)]);
    assert_eq!((three.state.zoom, actions), (3.0, vec![CaptureAction::RampZoom { ratio: 3.0, ramp_ms: 200 }]), "absolute 3, not 6");
    let (_, actions) = drive(profile, three, &[to(3.0, 200), to(3.0, 0)]);
    assert!(actions.is_empty(), "a duplicate target sends nothing");
    let (zero, actions) = drive(profile, three, &[to(2.0, 0)]);
    assert_eq!((zero.state.zoom, actions), (2.0, vec![CaptureAction::SetZoom { ratio: 2.0 }]), "zero duration is immediate");
    let (pinched, actions) = drive(profile, three, &[to(2.0, 150), CaptureEvent::ZoomBy { factor: 2.0 }]);
    assert_eq!((pinched.state.zoom, actions), (4.0, vec![CaptureAction::RampZoom { ratio: 2.0, ramp_ms: 150 }, CaptureAction::SetZoom { ratio: 4.0 }]), "the next pinch is immediate");
    for bad in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let (kept, actions) = drive(profile, three, &[to(bad, 100), to(bad, 0)]);
        assert_eq!((kept.state.zoom, actions.len()), (3.0, 0), "invalid {bad} keeps the zoom");
    }
    let (low, actions) = drive(profile, three, &[to(0.01, 300)]);
    assert_eq!((low.state.zoom, actions), (1.0, vec![CaptureAction::RampZoom { ratio: 1.0, ramp_ms: 300 }]), "the minimum of the range");
    let (high, actions) = drive(profile, three, &[to(100.0, 300)]);
    assert_eq!((high.state.zoom, actions), (15.0, vec![CaptureAction::RampZoom { ratio: 15.0, ramp_ms: 300 }]), "the ceiling of 15");
    let wide = drive(profile, capture_run(CameraLens::Back), &[CaptureEvent::DemandOn, CaptureEvent::Opened { zoom_min: 0.5, zoom_max: 6.0, facts: flash_unit(false) }, CaptureEvent::Streaming { on: true }, CaptureEvent::AudioFlow { flowing: true }]).0;
    let (wide, actions) = drive(profile, wide, &[to(2.0, 0), to(0.1, 0)]);
    assert_eq!((wide.state.zoom, actions), (0.5, vec![CaptureAction::SetZoom { ratio: 2.0 }, CaptureAction::SetZoom { ratio: 0.5 }]), "0.5 minimum of a wide lens");

    let idle = capture_run(CameraLens::Back);
    let opening = drive(profile, idle, &[CaptureEvent::DemandOn]).0;
    let closed = drive(profile, ready(profile), &[CaptureEvent::LayerClosed]).0;
    for (name, run) in [("idle", idle), ("opening", opening), ("closed", closed)] {
        let step = capture_step(run, to(2.0, 100), profile);
        assert_eq!((step.run, step.actions), (run, vec![]), "{name} ignores ZoomTo");
    }
    let recording = recording(profile);
    let (recording, actions) = drive(profile, recording, &[to(2.0, 100)]);
    assert_eq!((recording.state.zoom, actions), (2.0, vec![CaptureAction::RampZoom { ratio: 2.0, ramp_ms: 100 }]), "recording supports ZoomTo");
    let (stopping, _) = drive(profile, recording, &[CaptureEvent::Stop]);
    assert_eq!(phase(&stopping), CameraPhase::Stopping);
    let (stopping, actions) = drive(profile, stopping, &[to(5.0, 0)]);
    assert_eq!((stopping.state.zoom, actions), (5.0, vec![CaptureAction::SetZoom { ratio: 5.0 }]), "stopping supports ZoomTo");
}

#[test]
fn inv_capture_57_random_sequences_give_every_started_take_one_outcome_and_its_own_lens() {
    let name = "inv_capture_57_random_sequences_give_every_started_take_one_outcome_and_its_own_lens";
    let mut dice = crate::seeded::Dice::new(name);
    let profile = moment();
    for round in 0..3_000 {
        let mut run = capture_run(CameraLens::Back);
        let mut trail: Vec<CaptureEvent> = Vec::new();
        for _ in 0..60 {
            let event = model_event(&mut dice);
            trail.push(event);
            let before = run;
            let step = capture_step(before, event, profile);
            let after = step.run;
            let context = format!("round {round}: {trail:?}\nbefore {before:?}\nafter {after:?}");
            let running = |r: &CaptureRun| r.starting || r.started;
            if event == CaptureEvent::Start && !running(&before) && running(&after) {
                assert_eq!((after.state.outcome, after.take_lens), (None, before.state.lens), "a new take starts clean on its lens\n{context}");
            } else {
                assert_eq!(after.take_lens, before.take_lens, "only Start sets the lens of a take\n{context}");
                assert_eq!(after.state.take, before.state.take, "only Start numbers a take\n{context}");
                if running(&before) && !running(&after) {
                    assert!(after.state.outcome.is_some(), "a take that stopped running has an outcome\n{context}");
                }
                if before.state.outcome.is_some() {
                    assert_eq!(after.state.outcome, before.state.outcome, "an outcome is written once\n{context}");
                }
            }
            if matches!(event, CaptureEvent::Start) && running(&after) && !running(&before) {
                assert!(step.actions.contains(&CaptureAction::BeginRecording), "{context}");
            }
            for action in &step.actions {
                match action {
                    CaptureAction::SetTorch { .. } | CaptureAction::SetZoom { .. } | CaptureAction::RampZoom { .. } => assert!(after.open, "torch and zoom need an open camera\n{context}"),
                    CaptureAction::Deliver => assert!(after.state.outcome == Some(TakeOutcome::Captured { take: after.state.take.unwrap() }), "{context}"),
                    _ => {}
                }
            }
            if event == CaptureEvent::Stop && before.starting && phase(&before) == CameraPhase::Ready {
                assert_eq!((phase(&after), &step.actions), (CameraPhase::Stopping, &vec![CaptureAction::EndRecording { discard: false }]), "a stop in a pending start ends the take\n{context}");
            }
            if phase(&after) == CameraPhase::Recording { assert!(after.started, "{context}"); }
            if phase(&before) == CameraPhase::Closed { assert_eq!((after, step.actions.len()), (before, 0), "{context}"); }
            run = after;
        }
    }
}

#[test]
fn inv_capture_90_an_upright_take_without_mirror_is_delivered_as_it_is() {
    assert_eq!(capture_upright_plan(720, 1280, 0, false, 4_000_000, 30.0), None);
    assert_eq!(capture_upright_plan(1280, 720, 360, false, 4_000_000, 30.0), None);
}

#[test]
fn inv_capture_86_a_mirrored_take_is_re_encoded_at_its_own_size_and_bitrate() {
    let plan = capture_upright_plan(720, 1280, 0, true, 3_500_000, 29.97).unwrap();
    assert_eq!((plan.reencode, plan.width, plan.height, plan.bitrate, plan.frame_rate, plan.rotation_degrees), (true, 720, 1280, 3_500_000, 30, 0));
}

#[test]
fn inv_capture_87_a_quarter_turn_without_mirror_is_delivered_as_it_is() {
    for turn in [90, 180, 270, -90, -270] {
        assert_eq!(capture_upright_plan(1280, 720, turn, false, 5_000_000, 30.0), None, "turn {turn}");
    }
}

#[test]
fn inv_capture_88_a_half_turn_keeps_the_sides_and_a_turn_with_mirror_keeps_both() {
    let half = capture_upright_plan(1280, 720, 180, true, 5_000_000, 60.0).unwrap();
    assert_eq!((half.width, half.height, half.rotation_degrees, half.frame_rate), (1280, 720, 180, 60));
    let both = capture_upright_plan(1280, 720, 90, true, 5_000_000, 30.0).unwrap();
    assert_eq!((both.width, both.height, both.rotation_degrees), (720, 1280, 90));
}

fn photo_video() -> CaptureProfile {
    CaptureProfile { mode: CaptureMode::PhotoVideo, photo_size: Some(size(1080, 1920)), video_size: Some(size(1280, 720)), max_duration_ms: 60_000, min_take_ms: 0, ..moment() }
}

#[test]
fn inv_capture_94_a_photo_video_profile_needs_both_sizes_and_the_video_limits() {
    let both = photo_video();
    assert_eq!(check_capture_profile(both).unwrap(), both);
    let broken: Vec<(&str, CaptureProfile)> = vec![
        ("no photo size", CaptureProfile { photo_size: None, ..both }),
        ("no video size", CaptureProfile { video_size: None, ..both }),
        ("limit under 1 s", CaptureProfile { max_duration_ms: 999, ..both }),
        ("limit over 10 min", CaptureProfile { max_duration_ms: 600_001, ..both }),
        ("least take at the limit", CaptureProfile { min_take_ms: 60_000, ..both }),
        ("photo side zero", CaptureProfile { photo_size: Some(size(0, 10)), ..both }),
        ("quality 0", CaptureProfile { photo_quality: 0, ..both }),
    ];
    for (name, profile) in broken {
        assert!(matches!(check_capture_profile(profile), Err(MediaError::InvalidSpec { .. })), "{name}");
    }
    assert!(both.is_video());
}

#[test]
fn inv_capture_94_one_open_preview_gives_photo_then_movie_then_photo_without_a_rebind() {
    let profile = photo_video();
    let run = ready(profile);
    let events = [
        CaptureEvent::Photo,
        CaptureEvent::PhotoDone { ok: true },
        CaptureEvent::Start,
        CaptureEvent::RecordStarted,
        CaptureEvent::Stop,
        CaptureEvent::RecordFinished { end: RecordEnd::Completed },
        CaptureEvent::RecordSettled { duration_ms: Some(2_000) },
        CaptureEvent::Photo,
    ];
    let (last, actions) = drive(profile, run, &events);
    assert_eq!(
        actions,
        vec![CaptureAction::TakePhoto, CaptureAction::BeginRecording, CaptureAction::EndRecording { discard: false }, CaptureAction::ReadClip, CaptureAction::Deliver, CaptureAction::TakePhoto],
        "no Bind or Unbind between the takes"
    );
    assert_eq!((phase(&last), last.state.shooting, last.state.outcome), (CameraPhase::Ready, true, Some(TakeOutcome::Captured { take: 1 })));
}

#[test]
fn inv_capture_94_photo_and_movie_exclude_each_other_until_the_exclusion_is_released() {
    let profile = photo_video();
    let none = |run: CaptureRun, event: CaptureEvent, name: &str| {
        let step = capture_step(run, event, profile);
        assert_eq!((step.run, step.actions), (run, vec![]), "{name}");
    };
    let shot = drive(profile, ready(profile), &[CaptureEvent::Photo]).0;
    none(shot, CaptureEvent::Start, "start during a photo");
    let freed = drive(profile, shot, &[CaptureEvent::PhotoDone { ok: true }]);
    assert_eq!(drive(profile, freed.0, &[CaptureEvent::Start]).1, vec![CaptureAction::BeginRecording], "start after the photo");

    let starting = drive(profile, opened(profile), &[CaptureEvent::Start]).0;
    none(starting, CaptureEvent::Photo, "photo while starting");
    let awaiting = drive(profile, starting, &[CaptureEvent::RecordStarted]).0;
    assert_eq!(phase(&awaiting), CameraPhase::Ready, "the take waits for its sound");
    none(awaiting, CaptureEvent::Photo, "photo while awaiting audio");
    let rolling = drive(profile, awaiting, &[CaptureEvent::AudioFlow { flowing: true }]).0;
    none(rolling, CaptureEvent::Photo, "photo while recording");
    let stopping = drive(profile, rolling, &[CaptureEvent::Stop]).0;
    assert_eq!(phase(&stopping), CameraPhase::Stopping);
    none(stopping, CaptureEvent::Photo, "photo while stopping");
    let finished = drive(profile, stopping, &[CaptureEvent::RecordFinished { end: RecordEnd::Completed }]).0;
    none(finished, CaptureEvent::Photo, "photo while settling");
    let settled = drive(profile, finished, &[CaptureEvent::RecordSettled { duration_ms: Some(2_000) }]).0;
    assert_eq!(drive(profile, settled, &[CaptureEvent::Photo]).1, vec![CaptureAction::TakePhoto], "photo after the settlement");
}

#[test]
fn inv_capture_94_single_modes_keep_their_commands_and_a_photo_video_torch_follows_the_flash() {
    let video = moment();
    let still = photo_profile();
    none_for(video, ready(video), CaptureEvent::Photo);
    none_for(still, ready(still), CaptureEvent::Start);
    let profile = photo_video();
    assert_eq!(drive(profile, opened(profile), &[CaptureEvent::SetTorch { on: true }]).1, vec![CaptureAction::SetTorch { on: true }]);
}

#[test]
fn inv_capture_96_torch_and_photo_flash_are_independent() {
    let profile = photo_video();
    let open = opened(profile);
    let (auto, actions) = drive(profile, open, &[CaptureEvent::SetPhotoFlash { mode: PhotoFlash::Auto }]);
    assert_eq!((auto.state.photo_flash, actions), (PhotoFlash::Auto, vec![]), "a photo flash sends no action");
    let (lit, actions) = drive(profile, auto, &[CaptureEvent::SetTorch { on: true }]);
    assert_eq!((lit.state.torch, lit.state.photo_flash, actions), (true, PhotoFlash::Auto, vec![CaptureAction::SetTorch { on: true }]));
    let (dark, actions) = drive(profile, lit, &[CaptureEvent::SetTorch { on: false }]);
    assert_eq!((dark.state.torch, dark.state.photo_flash, actions), (false, PhotoFlash::Auto, vec![CaptureAction::SetTorch { on: false }]));
    let video = moment();
    let (ignored, _) = drive(video, ready(video), &[CaptureEvent::SetPhotoFlash { mode: PhotoFlash::On }]);
    assert_eq!(ignored.state.photo_flash, PhotoFlash::Off, "a video profile ignores the photo flash");
    let front = drive(profile, lit, &[CaptureEvent::SetPhotoFlash { mode: PhotoFlash::On }, CaptureEvent::SetLens { lens: CameraLens::Front }]).0;
    let (reopened, _) = drive(profile, front, &[CaptureEvent::Opened { zoom_min: 1.0, zoom_max: 8.0, facts: flash_unit(false) }]);
    assert_eq!((reopened.state.photo_flash, reopened.state.torch), (PhotoFlash::Off, false), "a lens without units drops both");
}

#[test]
fn inv_capture_96_photo_profile_torch_reaches_the_platform() {
    let photo = photo_profile();
    let (lit, actions) = drive(photo, ready(photo), &[CaptureEvent::SetTorch { on: true }]);
    assert_eq!((lit.state.torch, actions), (true, vec![CaptureAction::SetTorch { on: true }]));
}

fn none_for(profile: CaptureProfile, run: CaptureRun, event: CaptureEvent) {
    let step = capture_step(run, event, profile);
    assert_eq!((step.run, step.actions), (run, vec![]));
}

fn measured() -> CameraFacts {
    CameraFacts { has_torch: true, has_photo_flash: true, can_flip_while_recording: true, can_lock_focus: true, center_stage_supported: true, has_ultra_wide: true, center_stage_active: Some(false), stabilization: Some(VideoStabilization::Cinematic), video_size: Some(size(1280, 720)), photo_size: Some(size(1080, 1920)), visible_short_span: Some(720), ..CameraFacts::default() }
}

fn open_with(low: f32, high: f32, facts: CameraFacts) -> CaptureEvent {
    CaptureEvent::Opened { zoom_min: low, zoom_max: high, facts }
}

fn stops(facts: Option<CameraFacts>) -> [bool; 4] {
    let facts = facts.expect("facts are present");
    [facts.stop_half, facts.stop_one, facts.stop_two, facts.stop_five]
}

#[test]
fn inv_capture_95_opened_and_streaming_in_either_order_make_ready_with_the_measured_facts() {
    let profile = photo_video();
    assert_eq!(capture_run(CameraLens::Back).state.facts, None);
    let wide = measured();
    for order in [[CaptureEvent::Opened { zoom_min: 0.5, zoom_max: 8.0, facts: wide }, CaptureEvent::Streaming { on: true }], [CaptureEvent::Streaming { on: true }, CaptureEvent::Opened { zoom_min: 0.5, zoom_max: 8.0, facts: wide }]] {
        let (waiting, _) = drive(profile, capture_run(CameraLens::Back), &[CaptureEvent::DemandOn]);
        assert_eq!(waiting.state.facts, None, "unknown stays None before the open");
        let (run, _) = drive(profile, waiting, &order);
        assert_eq!(run.state.phase, CameraPhase::Ready);
        let facts = run.state.facts.expect("the first ready state has facts");
        assert_eq!(CameraFacts { stop_half: false, stop_one: false, stop_two: false, stop_five: false, ..facts }, wide, "measured values and optional dimensions are kept");
        assert_eq!(stops(run.state.facts), [true, true, true, true]);
    }
    let unmeasured = CameraFacts { center_stage_active: None, video_size: None, photo_size: None, ..wide };
    let (run, _) = drive(profile, capture_run(CameraLens::Back), &[CaptureEvent::DemandOn, open_with(1.0, 8.0, unmeasured)]);
    let facts = run.state.facts.unwrap();
    assert_eq!((facts.center_stage_active, facts.video_size, facts.photo_size), (None, None, None));
}

#[test]
fn inv_capture_95_unknown_stabilization_and_span_stay_absent_not_off() {
    let profile = photo_video();
    let default = CameraFacts::default();
    assert_eq!((default.stabilization, default.visible_short_span), (None, None));
    let open = |facts: CameraFacts| drive(profile, capture_run(CameraLens::Back), &[CaptureEvent::DemandOn, open_with(1.0, 8.0, facts)]).0.state.facts.unwrap();
    let unknown = open(CameraFacts { stabilization: None, visible_short_span: None, ..measured() });
    assert_eq!((unknown.stabilization, unknown.visible_short_span), (None, None));
    let zero = open(CameraFacts { stabilization: Some(VideoStabilization::Off), visible_short_span: Some(0), ..measured() });
    assert_eq!((zero.stabilization, zero.visible_short_span), (Some(VideoStabilization::Off), Some(0)));
}

#[test]
fn inv_capture_95_stops_come_from_the_lens_the_ultra_wide_and_the_clamped_bounds() {
    let profile = photo_video();
    let wide = measured();
    let plain = CameraFacts { has_ultra_wide: false, ..wide };
    let stale = CameraFacts { stop_half: true, stop_one: true, stop_two: true, stop_five: true, ..plain };
    // (lens, low, high, facts, [0.5, 1, 2, 5])
    let table = [
        (CameraLens::Back, 0.5, 8.0, wide, [true, true, true, true]),
        (CameraLens::Back, 0.5, 8.0, plain, [false, true, true, true]),
        (CameraLens::Back, 1.0, 1.9, wide, [false, true, false, false]),
        (CameraLens::Back, 2.0, 4.0, wide, [false, false, true, false]),
        (CameraLens::Back, 0.5, 30.0, wide, [true, true, true, true]),
        (CameraLens::Back, 6.0, 30.0, wide, [false, false, false, false]),
        (CameraLens::Front, 0.5, 8.0, wide, [false, true, true, false]),
        (CameraLens::Front, 1.0, 1.5, plain, [false, true, false, false]),
        (CameraLens::Back, 3.0, 4.0, stale, [false, false, false, false]),
        (CameraLens::Front, 3.0, 4.0, stale, [false, false, false, false]),
    ];
    for (lens, low, high, facts, expected) in table {
        let (run, _) = drive(profile, capture_run(lens), &[CaptureEvent::DemandOn, open_with(low, high, facts)]);
        assert_eq!(stops(run.state.facts), expected, "{lens:?} {low}..{high}");
    }
    let clamped = drive(profile, capture_run(CameraLens::Back), &[CaptureEvent::DemandOn, open_with(1.0, 30.0, wide)]).0;
    assert_eq!((clamped.state.zoom_max, stops(clamped.state.facts)), (15.0, [false, true, true, true]), "the bound is the clamped one");
}

#[test]
fn inv_capture_95_a_second_opened_replaces_the_facts_and_a_lens_switch_clears_them_until_the_next_open() {
    let profile = photo_video();
    let wide = measured();
    let (run, _) = drive(profile, capture_run(CameraLens::Back), &[CaptureEvent::DemandOn, open_with(0.5, 8.0, wide)]);
    assert_eq!((run.state.phase, stops(run.state.facts)), (CameraPhase::Opening, [true, true, true, true]));
    let (again, _) = drive(profile, run, &[open_with(1.0, 3.0,CameraFacts { has_torch: false, ..wide }), CaptureEvent::Streaming { on: true }]);
    assert_eq!((stops(again.state.facts), again.state.facts.map(|facts| facts.has_torch)), ([false, true, true, false], Some(false)), "range exclusion and replacement");
    let (switching, actions) = drive(profile, again, &[CaptureEvent::SetLens { lens: CameraLens::Front }]);
    assert_eq!((switching.state.facts, actions), (None, vec![CaptureAction::Bind { lens: CameraLens::Front }]));
    let (front, _) = drive(profile, switching, &[open_with(0.5, 8.0, wide), CaptureEvent::Streaming { on: true }]);
    assert_eq!((front.state.phase, stops(front.state.facts)), (CameraPhase::Ready, [false, true, true, false]));
}

#[test]
fn inv_capture_95_recording_takes_and_ticks_keep_the_facts() {
    let profile = photo_video();
    let run = drive(profile, capture_run(CameraLens::Back), &[CaptureEvent::DemandOn, open_with(0.5, 8.0, measured()), CaptureEvent::Streaming { on: true }, CaptureEvent::AudioFlow { flowing: true }]).0;
    let facts = run.state.facts;
    assert!(facts.is_some());
    let events = [
        CaptureEvent::Photo,
        CaptureEvent::PhotoDone { ok: true },
        CaptureEvent::Start,
        CaptureEvent::RecordStarted,
        CaptureEvent::Tick { recorded_ms: 400 },
        CaptureEvent::SetTorch { on: true },
        CaptureEvent::ZoomTo { factor: 2.0, ramp_ms: 100 },
        CaptureEvent::Stop,
        CaptureEvent::RecordFinished { end: RecordEnd::Completed },
        CaptureEvent::RecordSettled { duration_ms: Some(400) },
    ];
    let mut run = run;
    for event in events {
        run = capture_step(run, event, profile).run;
        assert_eq!(run.state.facts, facts, "{event:?}");
    }
    assert_eq!(run.state.phase, CameraPhase::Ready);
}

#[test]
fn inv_capture_95_every_end_of_the_open_camera_clears_the_facts() {
    let profile = photo_video();
    let open = [CaptureEvent::DemandOn, open_with(0.5, 8.0, measured()), CaptureEvent::Streaming { on: true }, CaptureEvent::AudioFlow { flowing: true }];
    let from_ready = |ends: &[CaptureEvent]| drive(profile, drive(profile, capture_run(CameraLens::Back), &open).0, ends).0;
    let table: [(&str, Vec<CaptureEvent>); 8] = [
        ("camera closed", vec![CaptureEvent::CameraClosed]),
        ("lens switch", vec![CaptureEvent::SetLens { lens: CameraLens::Front }]),
        ("failure", vec![CaptureEvent::Refuse { reason: CameraRefusal::ConfigureFailed }]),
        ("fault", vec![CaptureEvent::Fault { kind: FaultKind::Reset }, CaptureEvent::Fault { kind: FaultKind::Reset }]),
        ("restart", vec![CaptureEvent::Fault { kind: FaultKind::Reset }]),
        ("demand off", vec![CaptureEvent::DemandOff]),
        ("layer closed", vec![CaptureEvent::LayerClosed]),
        ("recording interrupted", vec![CaptureEvent::Start, CaptureEvent::RecordStarted, CaptureEvent::LayerClosed]),
    ];
    for (name, ends) in table {
        assert_eq!(from_ready(&ends).state.facts, None, "{name}");
    }
    let off = from_ready(&[CaptureEvent::DemandOff]);
    assert_eq!(drive(profile, off, &[CaptureEvent::DemandOn]).0.state.facts, None, "a new demand starts without facts");
}

fn focus_ready(can_lock_focus: bool) -> CaptureRun {
    let facts = CameraFacts { can_lock_focus, ..measured() };
    let open = [CaptureEvent::DemandOn, open_with(1.0, 8.0, facts), CaptureEvent::Streaming { on: true }, CaptureEvent::AudioFlow { flowing: true }];
    drive(photo_video(), capture_run(CameraLens::Back), &open).0
}

fn point(x: f32, y: f32) -> PreviewPoint {
    PreviewPoint { x, y }
}

fn tap(x: f32, y: f32, lock: bool) -> CaptureEvent {
    CaptureEvent::Focus { point: point(x, y), lock }
}

#[test]
fn inv_capture_97_focus_follows_the_point_and_the_lock_only_when_the_lens_can_lock() {
    let profile = photo_video();
    let (unlocked, actions) = drive(profile, focus_ready(false), &[tap(0.25, 0.75, true)]);
    assert_eq!(unlocked.state.focus, Some(CameraFocus { id: 1, point: point(0.25, 0.75), locked: false, done: false }));
    assert_eq!(actions, vec![CaptureAction::Focus { id: 1, point: point(0.25, 0.75), lock: false }]);
    let (locked, actions) = drive(profile, focus_ready(true), &[tap(0.0, 1.0, true)]);
    assert_eq!(locked.state.focus, Some(CameraFocus { id: 1, point: point(0.0, 1.0), locked: true, done: false }));
    assert_eq!(actions, vec![CaptureAction::Focus { id: 1, point: point(0.0, 1.0), lock: true }]);
    let (tapped, _) = drive(profile, focus_ready(true), &[tap(0.5, 0.5, false)]);
    assert_eq!(tapped.state.focus.map(|focus| focus.locked), Some(false), "a tap without lock does not lock");
    let idle = capture_run(CameraLens::Back);
    let opening = drive(profile, idle, &[CaptureEvent::DemandOn]).0;
    for (name, run) in [("idle", idle), ("opening", opening)] {
        let step = capture_step(run, tap(0.5, 0.5, false), profile);
        assert_eq!((step.run, step.actions), (run, vec![]), "{name} ignores Focus");
    }
    let ready = focus_ready(true);
    for (name, event) in [("nan x", tap(f32::NAN, 0.5, false)), ("infinite y", tap(0.5, f32::INFINITY, false)), ("negative", tap(-0.01, 0.5, false)), ("above one", tap(0.5, 1.01, false))] {
        let step = capture_step(ready, event, profile);
        assert_eq!((step.run, step.actions), (ready, vec![]), "{name} is ignored");
    }
    let recording = drive(profile, ready, &[CaptureEvent::Start, CaptureEvent::RecordStarted]).0;
    assert_eq!(drive(profile, recording, &[tap(0.5, 0.5, false)]).0.state.focus.map(|focus| focus.id), Some(1), "recording takes Focus");
    let stopping = drive(profile, recording, &[CaptureEvent::Stop]).0;
    assert_eq!(phase(&stopping), CameraPhase::Stopping);
    assert_eq!(drive(profile, stopping, &[tap(0.5, 0.5, false)]).0.state.focus.map(|focus| focus.id), Some(1), "stopping takes Focus");
}

#[test]
fn inv_capture_97_a_stale_focus_result_changes_nothing() {
    let profile = photo_video();
    let two = drive(profile, focus_ready(true), &[tap(0.1, 0.1, false), tap(0.9, 0.9, false)]).0;
    assert_eq!(two.state.focus.map(|focus| (focus.id, focus.done)), Some((2, false)));
    let stale = capture_step(two, CaptureEvent::FocusDone { id: 1, ok: true }, profile);
    assert_eq!((stale.run, stale.actions), (two, vec![]), "focus A result after focus B changes nothing");
    let done = drive(profile, two, &[CaptureEvent::FocusDone { id: 2, ok: true }]).0;
    assert_eq!(done.state.focus.map(|focus| (focus.id, focus.done)), Some((2, true)));
    let failed = drive(profile, two, &[CaptureEvent::FocusDone { id: 2, ok: false }]).0;
    assert_eq!(failed.state.focus, None, "a failed focus clears the state");
    let none = focus_ready(true);
    let step = capture_step(none, CaptureEvent::FocusDone { id: 1, ok: true }, profile);
    assert_eq!((step.run, step.actions), (none, vec![]), "a result without focus changes nothing");
}

#[test]
fn inv_capture_97_lens_change_release_and_close_clear_the_focus() {
    let profile = photo_video();
    let focused = drive(profile, focus_ready(true), &[tap(0.5, 0.5, true)]).0;
    let released = capture_step(focused, CaptureEvent::ReleaseFocus, profile);
    assert_eq!((released.run.state.focus, released.actions), (None, vec![CaptureAction::ReleaseFocus]));
    let again = capture_step(released.run, CaptureEvent::ReleaseFocus, profile);
    assert_eq!((again.run, again.actions), (released.run, vec![]), "a release without focus does nothing");
    let next = drive(profile, released.run, &[tap(0.5, 0.5, false)]).0;
    assert_eq!(next.state.focus.map(|focus| focus.id), Some(2), "ids keep growing after a release");
    for (name, event) in [("lens change", CaptureEvent::SetLens { lens: CameraLens::Front }), ("demand off", CaptureEvent::DemandOff), ("camera closed", CaptureEvent::CameraClosed), ("layer closed", CaptureEvent::LayerClosed)] {
        assert_eq!(capture_step(focused, event, profile).run.state.focus, None, "{name}");
    }
    let off = drive(profile, focused, &[CaptureEvent::DemandOff]).0;
    let reopened = drive(profile, off, &[CaptureEvent::DemandOn, open_with(1.0, 8.0, measured()), CaptureEvent::Streaming { on: true }, tap(0.5, 0.5, false)]).0;
    assert_eq!(reopened.state.focus.map(|focus| focus.id), Some(2), "ids keep growing across a reopen");
}

fn screen_profile(enabled: bool) -> CaptureProfile {
    CaptureProfile { screen_flash_enabled: enabled, ..photo_profile() }
}

fn lens_ready(profile: CaptureProfile, lens: CameraLens, unit: bool, mode: PhotoFlash) -> CaptureRun {
    let open = [CaptureEvent::DemandOn, CaptureEvent::Opened { zoom_min: 1.0, zoom_max: 5.0, facts: flash_unit(unit) }, CaptureEvent::Streaming { on: true }, CaptureEvent::SetPhotoFlash { mode }];
    drive(profile, capture_run(lens), &open).0
}

#[test]
fn inv_capture_98_screen_flash_waits_for_the_matching_ready_then_takes_one_photo() {
    let profile = screen_profile(true);
    let front = lens_ready(profile, CameraLens::Front, false, PhotoFlash::On);
    assert_eq!(front.state.photo_flash, PhotoFlash::On, "the screen counts as a flash unit");
    let asked = capture_step(front, CaptureEvent::Photo, profile);
    assert_eq!(asked.actions, vec![CaptureAction::ScreenFlash { id: 1, timeout_ms: 1000 }]);
    assert_eq!((asked.run.state.screen_flash, asked.run.state.shooting), (Some(1), true));
    let other = capture_step(asked.run, CaptureEvent::ScreenFlashReady { id: 2 }, profile);
    assert_eq!((other.run, other.actions), (asked.run, vec![]), "another id changes nothing");
    let ready = capture_step(asked.run, CaptureEvent::ScreenFlashReady { id: 1 }, profile);
    assert_eq!(ready.actions, vec![CaptureAction::TakePhoto]);
    assert_eq!(ready.run.state.screen_flash, Some(1), "the flash stays until the photo is done");
    let again = capture_step(ready.run, CaptureEvent::ScreenFlashReady { id: 1 }, profile);
    assert_eq!((again.run, again.actions), (ready.run, vec![]), "a second ready takes no second photo");
    let late = capture_step(ready.run, CaptureEvent::ScreenFlashTimeout { id: 1 }, profile);
    assert_eq!((late.run, late.actions), (ready.run, vec![]), "a timeout after the exposure does nothing");
    let done = capture_step(ready.run, CaptureEvent::PhotoDone { ok: true }, profile);
    assert_eq!((done.run.state.screen_flash, done.run.state.shooting), (None, false));
}

#[test]
fn inv_capture_98_timeout_takes_the_photo_without_the_screen() {
    let profile = screen_profile(true);
    let asked = capture_step(lens_ready(profile, CameraLens::Front, false, PhotoFlash::On), CaptureEvent::Photo, profile);
    let timed = capture_step(asked.run, CaptureEvent::ScreenFlashTimeout { id: 1 }, profile);
    assert_eq!((timed.run.state.screen_flash, timed.actions), (None, vec![CaptureAction::TakePhoto]));
    let ready = capture_step(timed.run, CaptureEvent::ScreenFlashReady { id: 1 }, profile);
    assert_eq!((ready.run, ready.actions), (timed.run, vec![]), "a late ready takes no second photo");
}

#[test]
fn inv_capture_98_auto_back_lens_native_unit_and_disabled_use_the_plain_photo() {
    let cases = [
        ("auto front", screen_profile(true), CameraLens::Front, false, PhotoFlash::Auto),
        ("on back with a unit", screen_profile(true), CameraLens::Back, true, PhotoFlash::On),
        ("on front with a native unit", screen_profile(true), CameraLens::Front, true, PhotoFlash::On),
        ("on front with the screen flash disabled", screen_profile(false), CameraLens::Front, false, PhotoFlash::On),
    ];
    for (name, profile, lens, unit, mode) in cases {
        let step = capture_step(lens_ready(profile, lens, unit, mode), CaptureEvent::Photo, profile);
        assert_eq!((step.actions, step.run.state.screen_flash), (vec![CaptureAction::TakePhoto], None), "{name}");
    }
}

#[test]
fn inv_capture_98_close_clears_the_screen_flash() {
    let profile = screen_profile(true);
    let asked = capture_step(lens_ready(profile, CameraLens::Front, false, PhotoFlash::On), CaptureEvent::Photo, profile).run;
    for (name, event) in [("demand off", CaptureEvent::DemandOff), ("layer closed", CaptureEvent::LayerClosed), ("fault reset", CaptureEvent::Fault { kind: FaultKind::Reset })] {
        let run = capture_step(asked, event, profile).run;
        assert_eq!((run.state.screen_flash, run.screen_exposing, run.state.shooting), (None, false, false), "{name}");
    }
}
