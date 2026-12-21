use super::*;
use crate::api::test_support::{eventually, MockFactory, MockSlot};
use crate::api::{MediaError, MediaItem, PlayerSlotFactory, SlotCall};
use crate::audio::{AppliedResult, AudioAction, AudioFocus, AudioInput, CallKind, MicrophoneAvailability, RecordingKind, SessionWant};
use crate::ffi::MediaLayer;
use std::sync::{Arc, Mutex};
use super::ingress_harness::*;

const URL: &str = "https://o.test/v1.mp4";
const OTHER: &str = "https://o.test/v2.mp4";

struct Rig {
    _dir: tempfile::TempDir,
    layer: Arc<MediaLayer>,
    factory: Arc<MockFactory>,
    caller: tokio::runtime::Runtime,
    _window: Arc<crate::ffi::MediaWindow>,
    inputs: Arc<crate::ffi::AudioInputs>,
}

impl Rig {
    fn new() -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let factory: Arc<MockFactory> = Arc::default();
        let events = Arc::new(Mutex::new(None));
        let slots: Arc<dyn PlayerSlotFactory> = Arc::new(ReadySlots { factory: factory.clone(), events: events.clone() });
        let layer = MediaLayer::build(config(dir.path(), Some(slots), None), Pause::new()).unwrap();
        *events.lock().unwrap() = Some(layer.player_events());
        let window = layer.open_video_window().unwrap();
        window.replace(0, vec![Some(MediaItem::bare_video(URL))]).unwrap();
        let inputs = layer.audio_inputs();
        Rig { _dir: dir, layer, factory, caller: caller(), _window: window, inputs }
    }

    fn playing(&self) -> PlaceInput {
        PlaceInput { playing: true, ..PlaceInput::default() }
    }

    fn slot(&self) -> Arc<MockSlot> {
        let mut found = None;
        self.caller.block_on(eventually(|| {
            found = self.factory.slot_holding(URL);
            found.is_some()
        }));
        found.unwrap().1
    }

    fn plays(&self, slot: &MockSlot) -> usize {
        slot.calls().iter().filter(|call| matches!(call, SlotCall::Play)).count()
    }

    fn audio(&self, input: AudioInput) -> Vec<AudioAction> {
        self.inputs.send(input).unwrap()
    }

    fn external(&self, active: bool) {
        self.audio(AudioInput::PhoneCall { active });
    }

    /// Everything declared before this call is applied when it returns.
    fn settled(&self) {
        let _ = self.caller.block_on(self.layer.placeholder(MediaItem::bare_video("https://o.test/barrier.mp4"), false));
    }

    fn started(&self) -> (Arc<crate::ffi::MediaPlace>, Arc<MockSlot>) {
        let place = self.layer.open_place(MediaItem::bare_video(URL)).unwrap();
        place.update(self.playing()).unwrap();
        let slot = self.slot();
        self.caller.block_on(eventually(|| self.plays(&slot) == 1));
        (place, slot)
    }
}

#[test]
fn inv_call_01_a_call_pauses_every_playing_key() {
    let rig = Rig::new();
    let (_place, slot) = rig.started();

    rig.external(true);

    rig.caller.block_on(eventually(|| slot.calls().contains(&SlotCall::Pause)));
}

#[test]
fn inv_call_02_a_play_declared_during_a_call_gives_no_play_and_a_play_declared_after_its_end_plays() {
    let rig = Rig::new();
    rig.external(true);
    let place = rig.layer.open_place(MediaItem::bare_video(URL)).unwrap();
    place.update(rig.playing()).unwrap();
    let slot = rig.slot();
    rig.settled();
    assert_eq!(rig.plays(&slot), 0, "the stage played during a call");

    rig.external(false);
    place.update(PlaceInput { visible: true, play_generation: 1, ..rig.playing() }).unwrap();

    rig.caller.block_on(eventually(|| rig.plays(&slot) == 1));
}

#[test]
fn inv_call_03_the_end_of_a_call_restores_nothing_for_a_place_that_kept_playing() {
    let rig = Rig::new();
    let (place, slot) = rig.started();
    rig.external(true);
    rig.caller.block_on(eventually(|| slot.calls().contains(&SlotCall::Pause)));

    rig.external(false);
    rig.settled();
    rig.settled();

    assert_eq!(rig.plays(&slot), 1, "the release resumed the place");
    place.update(PlaceInput { visible: true, play_generation: 1, ..rig.playing() }).unwrap();
    rig.caller.block_on(eventually(|| rig.plays(&slot) == 2));
}

#[test]
fn inv_call_04_a_suspension_released_during_a_call_restores_nothing() {
    let rig = Rig::new();
    let suspension = rig.layer.suspend_playback(Vec::new()).unwrap();
    rig.settled();
    let (place, slot) = {
        let place = rig.layer.open_place(MediaItem::bare_video(URL)).unwrap();
        place.update(rig.playing()).unwrap();
        (place, rig.slot())
    };
    rig.external(true);

    suspension.release();
    rig.settled();
    place.update(PlaceInput { muted: Some(true), ..rig.playing() }).unwrap();
    rig.caller.block_on(eventually(|| slot.calls().contains(&SlotCall::Mute)));

    assert_eq!(rig.plays(&slot), 0, "the suspension release played during a call: {:?}", slot.calls());
}

#[test]
fn inv_call_01_the_start_of_a_call_hands_play_to_no_other_waiting_key() {
    let rig = Rig::new();
    let waiting = rig.layer.open_place(MediaItem::bare_video(URL)).unwrap();
    waiting.update(rig.playing()).unwrap();
    let slot = rig.slot();
    rig.caller.block_on(eventually(|| rig.plays(&slot) == 1));
    let newer = rig.layer.open_place(MediaItem::bare_video(OTHER)).unwrap();
    newer.update(PlaceInput { visible: true, ..rig.playing() }).unwrap();
    rig.caller.block_on(eventually(|| slot.calls().contains(&SlotCall::Pause)));

    rig.external(true);
    rig.settled();
    waiting.update(PlaceInput { muted: Some(true), ..rig.playing() }).unwrap();
    rig.caller.block_on(eventually(|| slot.calls().contains(&SlotCall::Mute)));

    assert_eq!(rig.plays(&slot), 1, "the call handed play to the waiting key: {:?}", slot.calls());
}

#[test]
fn inv_call_03_closing_a_sibling_place_after_the_call_restores_nothing() {
    let rig = Rig::new();
    let (place, slot) = rig.started();
    let sibling = rig.layer.open_place(MediaItem::bare_video(URL)).unwrap();
    sibling.update(rig.playing()).unwrap();
    rig.external(true);
    rig.caller.block_on(eventually(|| slot.calls().contains(&SlotCall::Pause)));

    rig.external(false);
    sibling.release();
    place.update(PlaceInput { muted: Some(true), ..PlaceInput::default() }).unwrap();
    rig.caller.block_on(eventually(|| slot.calls().contains(&SlotCall::Mute)));

    assert_eq!(rig.plays(&slot), 1, "closing a sibling resumed the key: {:?}", slot.calls());
}

#[test]
fn inv_call_14_a_peek_declared_during_a_call_gives_no_play() {
    let rig = Rig::new();
    rig.external(true);
    let place = rig.layer.open_place(MediaItem::bare_video(URL)).unwrap();
    place.update(PlaceInput { peeking: true, ..PlaceInput::default() }).unwrap();
    let slot = rig.slot();
    rig.settled();
    place.update(PlaceInput { peeking: true, view_token: Some(7), ..PlaceInput::default() }).unwrap();
    rig.caller.block_on(eventually(|| slot.calls().contains(&SlotCall::Attach { view_token: 7 })));

    assert_eq!(rig.plays(&slot), 0, "a peek played during a call: {:?}", slot.calls());
}

#[test]
fn inv_call_14_the_start_of_a_call_pauses_a_running_peek() {
    let rig = Rig::new();
    let place = rig.layer.open_place(MediaItem::bare_video(URL)).unwrap();
    place.update(PlaceInput { peeking: true, ..PlaceInput::default() }).unwrap();
    let slot = rig.slot();
    rig.caller.block_on(eventually(|| rig.plays(&slot) == 1));

    rig.external(true);

    rig.caller.block_on(eventually(|| {
        let calls = slot.calls();
        calls.iter().rposition(|call| *call == SlotCall::Play).is_some_and(|play| calls[play..].contains(&SlotCall::Pause))
    }));
}

#[test]
fn inv_call_05_a_play_url_player_plays_nothing_while_any_call_runs_and_plays_after_the_last_ends() {
    let rig = Rig::new();
    rig.audio(AudioInput::CallStarted { id: 1, kind: CallKind::Unmanaged, speaker: false });
    rig.audio(AudioInput::CallStarted { id: 2, kind: CallKind::Unmanaged, speaker: false });
    let player = rig.caller.block_on(rig.layer.play_url(MediaItem::bare_video(URL))).expect("a call does not refuse the player");
    let slot = rig.slot();

    player.play().unwrap();
    rig.audio(AudioInput::CallEnded { id: 1 });
    rig.audio(AudioInput::CallEnded { id: 1 });
    player.play().unwrap();
    rig.settled();
    assert_eq!(rig.plays(&slot), 0, "one call left, the call runs: {:?}", slot.calls());

    rig.audio(AudioInput::CallEnded { id: 2 });
    rig.settled();
    assert_eq!(rig.plays(&slot), 0, "the end of the call played the refused wish: {:?}", slot.calls());
    player.play().unwrap();
    rig.caller.block_on(eventually(|| rig.plays(&slot) == 1));
}

#[test]
fn inv_call_07_a_call_takes_its_place_in_the_arrival_order() {
    let rig = Rig::new();
    let place = rig.layer.open_place(MediaItem::bare_video(URL)).unwrap();
    place.update(rig.playing()).unwrap();
    let slot = rig.slot();
    rig.caller.block_on(eventually(|| rig.plays(&slot) == 1));
    rig.external(true);
    place.update(PlaceInput { visible: true, ..rig.playing() }).unwrap();

    rig.caller.block_on(eventually(|| slot.calls().contains(&SlotCall::Pause)));
    rig.settled();

    assert_eq!(rig.plays(&slot), 1, "an update accepted after the call started played");
}

#[test]
fn inv_audio_29_an_interruption_pauses_the_playing_key_and_its_resumable_end_plays_it_again() {
    let rig = Rig::new();
    let (place, slot) = rig.started();
    rig.audio(AudioInput::Audible { slot: 0, on: true });
    assert_eq!(rig.audio(AudioInput::InterruptionBegan), vec![AudioAction::Availability { value: MicrophoneAvailability::OtherApp }], "the pause goes to the core, not to the platform");
    rig.caller.block_on(eventually(|| slot.calls().contains(&SlotCall::Pause)));
    place.update(PlaceInput { visible: true, ..rig.playing() }).unwrap();
    rig.settled();
    assert_eq!(rig.plays(&slot), 1, "a declaration during the interruption played");
    rig.audio(AudioInput::Audible { slot: 0, on: false });

    let end = rig.audio(AudioInput::InterruptionEnded { should_resume: true });
    let Some(generation) = end.iter().find_map(|action| match action { AudioAction::Apply { generation, .. } => Some(*generation), _ => None }) else { panic!("the resumed demand asks for its session: {end:?}") };
    rig.settled();
    assert_eq!(rig.plays(&slot), 1, "the key resumed before its session was applied");
    rig.audio(AudioInput::Applied { generation, result: AppliedResult::Ok });

    rig.caller.block_on(eventually(|| rig.plays(&slot) == 2));
}

#[test]
fn inv_audio_30_a_pause_without_resume_forgets_and_only_a_new_declaration_plays() {
    let rig = Rig::new();
    let (place, slot) = rig.started();
    rig.audio(AudioInput::Audible { slot: 0, on: true });
    rig.audio(AudioInput::InterruptionBegan);
    rig.caller.block_on(eventually(|| slot.calls().contains(&SlotCall::Pause)));
    rig.audio(AudioInput::Audible { slot: 0, on: false });

    rig.audio(AudioInput::InterruptionEnded { should_resume: false });
    rig.settled();
    rig.settled();
    assert_eq!(rig.plays(&slot), 1, "the end resumed the key");

    place.update(PlaceInput { visible: true, play_generation: 1, ..rig.playing() }).unwrap();
    rig.caller.block_on(eventually(|| rig.plays(&slot) == 2));
}

#[test]
fn inv_audio_31_a_recording_keeps_playback_paused_until_it_ends_and_resumes_nothing() {
    let rig = Rig::new();
    let (place, slot) = rig.started();
    let playback = SessionWant::Playback { focus: AudioFocus::Exclusive };
    assert_eq!(rig.audio(AudioInput::Audible { slot: 0, on: true }), vec![AudioAction::Apply { generation: 1, want: playback, activate: true }]);
    let recording = SessionWant::Recording { kind: RecordingKind::Voice };
    assert_eq!(rig.audio(AudioInput::Capture { id: 1, kind: RecordingKind::Voice }), vec![AudioAction::AwaitPaused { barrier: 1 }, AudioAction::Apply { generation: 2, want: recording, activate: true }]);
    assert_eq!(rig.audio(AudioInput::Applied { generation: 2, result: AppliedResult::Ok }), vec![AudioAction::Admit { id: 1 }]);
    rig.caller.block_on(eventually(|| slot.calls().contains(&SlotCall::Pause)));
    place.update(PlaceInput { visible: true, ..rig.playing() }).unwrap();
    rig.settled();
    assert_eq!(rig.plays(&slot), 1, "a declaration during the recording played");
    rig.audio(AudioInput::Audible { slot: 0, on: false });

    assert_eq!(rig.audio(AudioInput::CaptureEnded { id: 1 }), vec![AudioAction::Deactivate { generation: 3 }]);
    rig.settled();
    rig.settled();
    assert_eq!(rig.plays(&slot), 1, "the end of the recording resumed the key");

    place.update(PlaceInput { visible: true, play_generation: 1, ..rig.playing() }).unwrap();
    rig.caller.block_on(eventually(|| rig.plays(&slot) == 2));
}

#[test]
fn inv_audio_44_audio_inputs_outlive_the_layer_handle_and_answer_closed_after_it_closes() {
    let rig = Rig::new();
    let inputs = rig.layer.audio_inputs();
    let actions = inputs.send(AudioInput::Capture { id: 1, kind: RecordingKind::Voice }).unwrap();
    let [AudioAction::AwaitPaused { .. }, AudioAction::Apply { generation, want: SessionWant::Recording { kind: RecordingKind::Voice }, activate: true }] = actions[..] else { panic!("{actions:?}") };
    rig.layer.shutdown();
    rig.caller.block_on(rig.layer.await_closed());

    assert!(matches!(inputs.send(AudioInput::Applied { generation, result: AppliedResult::Ok }), Err(MediaError::Closed)), "an input that would admit the recording");
    assert!(matches!(inputs.send(AudioInput::Audible { slot: 0, on: true }), Err(MediaError::Closed)), "an input that would pause through the core");
    assert!(matches!(inputs.send(AudioInput::Foreground { on: true }), Err(MediaError::Closed)), "an input without a core command");
    let Rig { layer, .. } = rig;
    drop(layer);
    assert!(matches!(inputs.send(AudioInput::Foreground { on: false }), Err(MediaError::Closed)), "after the last layer handle is gone");
}

#[test]
fn inv_trace_06_an_audio_system_change_and_a_refusal_reach_the_trace_once() {
    struct Lines(Mutex<Vec<(std::thread::ThreadId, String)>>);
    impl crate::trace::TraceSink for Lines {
        fn line(&self, text: String) { self.0.lock().unwrap().push((std::thread::current().id(), text)); }
    }
    let exits: [(&str, AudioInput); 3] = [
        ("Foreground(true)", AudioInput::Foreground { on: true }),
        ("InterruptionEnded(false)", AudioInput::InterruptionEnded { should_resume: false }),
        ("audible_on", AudioInput::Audible { slot: 0, on: true }),
    ];
    for (label, exit) in exits {
        let rig = Rig::new();
        let _owner = crate::trace::sink_test_guard();
        let lines = Arc::new(Lines(Mutex::default()));
        crate::trace::set_trace_sink(Some(lines.clone()));
        let me = std::thread::current().id();
        let began = rig.audio(AudioInput::InterruptionBegan);
        let deny = |asked: &[AudioAction]| {
            let generation = asked.iter().find_map(|action| match action { AudioAction::Apply { generation, want: SessionWant::Recording { .. }, activate: true } => Some(*generation), _ => None }).expect("the capture asks the OS once");
            rig.audio(AudioInput::Applied { generation, result: AppliedResult::Failed { code: 1 } })
        };
        let first_asked = rig.audio(AudioInput::Capture { id: 1, kind: RecordingKind::Video });
        let first = deny(&first_asked);
        let second_asked = rig.audio(AudioInput::Capture { id: 2, kind: RecordingKind::Video });
        let second = deny(&second_asked);
        // Only the edge of a Play accepted after the pause is a sound that leaves the interruption (INV-AUDIO-122).
        let _played = (label == "audible_on").then(|| rig.started());
        rig.audio(exit);
        let again = rig.audio(AudioInput::Capture { id: 3, kind: RecordingKind::Video });
        let seen: Vec<String> = lines.0.lock().unwrap().iter().filter(|(thread, _)| *thread == me).filter_map(|(_, line)| line.split_once(" audio ").map(|(_, tail)| tail.to_owned())).collect();
        crate::trace::set_trace_sink(None);
        let refusals = |actions: &[AudioAction]| actions.iter().filter(|action| matches!(action, AudioAction::Refuse { .. })).cloned().collect::<Vec<_>>();
        assert!(!began.iter().any(|action| matches!(action, AudioAction::Refuse { .. })), "{label}: {began:?}");
        for (asked, actions, id) in [(&first_asked, &first, 1), (&second_asked, &second, 2)] {
            assert!(refusals(asked).is_empty() && !asked.iter().any(|action| matches!(action, AudioAction::Admit { .. })), "{label}: a foreground capture asks the OS and waits: {asked:?}");
            assert_eq!(refusals(actions), vec![AudioAction::Refuse { id, reason: crate::audio::RecordingRefusal::Interrupted }], "{label}: {actions:?}");
            assert!(!actions.iter().any(|action| matches!(action, AudioAction::Admit { .. })), "{label}: {actions:?}");
        }
        assert!(again.iter().any(|action| matches!(action, AudioAction::Apply { want: SessionWant::Recording { .. }, .. })), "{label}: the capture after the exit asks for its session: {again:?}");
        assert_eq!(
            seen,
            vec![
                "system from=Free to=Interrupted source=InterruptionBegan".to_owned(),
                "refuse reason=Interrupted system=Interrupted".to_owned(),
                "refuse reason=Interrupted system=Interrupted".to_owned(),
                format!("system from=Interrupted to=Free source={label}"),
            ],
            "{label}"
        );
    }
    let rig = Rig::new();
    let _owner = crate::trace::sink_test_guard();
    let lines = Arc::new(Lines(Mutex::default()));
    crate::trace::set_trace_sink(Some(lines.clone()));
    let me = std::thread::current().id();
    rig.audio(AudioInput::InterruptionBegan);
    let asked = rig.audio(AudioInput::Capture { id: 1, kind: RecordingKind::Video });
    let generation = asked.iter().find_map(|action| match action { AudioAction::Apply { generation, .. } => Some(*generation), _ => None }).expect("the capture asks the OS once");
    let granted = rig.audio(AudioInput::Applied { generation, result: AppliedResult::Ok });
    let seen: Vec<String> = lines.0.lock().unwrap().iter().filter(|(thread, _)| *thread == me).filter_map(|(_, line)| line.split_once(" audio ").map(|(_, tail)| tail.to_owned())).collect();
    crate::trace::set_trace_sink(None);
    assert_eq!(granted.iter().filter(|action| matches!(action, AudioAction::Admit { id: 1 })).count(), 1, "{granted:?}");
    assert_eq!(seen, vec!["system from=Free to=Interrupted source=InterruptionBegan".to_owned(), "system from=Interrupted to=Free source=Recheck".to_owned()]);
}
