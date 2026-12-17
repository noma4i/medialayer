use statig::blocking::*;

use super::profile::{CameraLens, CaptureMode, CaptureProfile, StartZoom};
use super::refusal::CameraRefusal;
use super::rules::{flash_plan, photo_flash_plan, recovery_step, record_verdict, zoom_target, FaultKind, RecordEnd, RecordVerdict, RecoveryAction};
use super::state::{CameraFacts, CameraFocus, CameraPhase, CaptureAction, CaptureEvent, CaptureRun, CaptureStep, PhotoFlash, PreviewPoint, TakeOutcome};

/// The facts with the stop flags core derives: back 0.5 needs the ultra-wide, back 1, 2 and 5 and front 1 and 2 need the stop inside the bounds. Supplied stop flags are overwritten.
fn zoom_stops(facts: CameraFacts, lens: CameraLens, zoom_min: f32, zoom_max: f32) -> CameraFacts {
    let reach = |stop: f32| stop >= zoom_min && stop <= zoom_max;
    let back = lens == CameraLens::Back;
    CameraFacts {
        stop_half: back && facts.has_ultra_wide && reach(0.5),
        stop_one: reach(1.0),
        stop_two: reach(2.0),
        stop_five: back && reach(5.0),
        ..facts
    }
}

pub(super) struct Capture;

pub(super) enum CaptureRunEvent {
    Restore(CameraPhase),
    Input(CaptureEvent),
}

pub(super) struct CaptureRunInput {
    run: CaptureRun,
    profile: CaptureProfile,
    actions: Vec<CaptureAction>,
    cancel: bool,
}

pub(super) fn step(run: CaptureRun, event: CaptureEvent, profile: CaptureProfile) -> CaptureStep {
    let phase = run.state.phase;
    let mut context = CaptureRunInput { run, profile, actions: Vec::new(), cancel: false };
    let mut machine = Capture.state_machine();
    machine.handle_with_context(&CaptureRunEvent::Restore(phase), &mut context);
    machine.handle_with_context(&CaptureRunEvent::Input(event), &mut context);
    if context.cancel {
        machine.handle_with_context(&CaptureRunEvent::Input(CaptureEvent::Cancel), &mut context);
    }
    if !context.run.open { context.run.state.facts = None; context.run.state.focus = None; }
    context.run.state.phase = match machine.state() {
        State::Idle {} => CameraPhase::Idle,
        State::Opening {} => CameraPhase::Opening,
        State::Ready {} => CameraPhase::Ready,
        State::Recording {} => CameraPhase::Recording,
        State::Stopping {} => CameraPhase::Stopping,
        State::Failed {} => CameraPhase::Failed,
        State::Closed {} => CameraPhase::Closed,
    };
    CaptureStep { run: context.run, actions: context.actions }
}

#[state_machine(initial = "State::idle()")]
impl Capture {
    #[state(superstate = "active")]
    fn idle(event: &CaptureRunEvent, context: &mut CaptureRunInput) -> Outcome<State> {
        match event {
            CaptureRunEvent::Input(CaptureEvent::DemandOn) => { context.demand_on(); Transition(State::opening()) }
            CaptureRunEvent::Input(CaptureEvent::DemandOff | CaptureEvent::Fault { .. } | CaptureEvent::Refuse { .. } | CaptureEvent::CameraClosed | CaptureEvent::Streaming { .. }) => Handled,
            CaptureRunEvent::Input(CaptureEvent::LayerClosed) => { context.layer_closed(false); Transition(State::closed()) }
            CaptureRunEvent::Input(CaptureEvent::SetLens { lens }) => {
                if context.run.state.shooting { context.defer_lens(*lens); } else { context.run.state.lens = *lens; }
                Handled
            }
            _ => Super,
        }
    }

    #[state(superstate = "active")]
    fn opening(event: &CaptureRunEvent, context: &mut CaptureRunInput) -> Outcome<State> {
        match event {
            CaptureRunEvent::Input(CaptureEvent::Opened { zoom_min, zoom_max, facts }) => {
                context.opened(*zoom_min, *zoom_max, *facts);
                if context.is_ready() { Transition(State::ready()) } else { Handled }
            }
            CaptureRunEvent::Input(CaptureEvent::Streaming { on }) => {
                context.run.streaming = *on;
                if context.is_ready() { Transition(State::ready()) } else { Handled }
            }
            CaptureRunEvent::Input(CaptureEvent::CameraClosed) => { context.run.open = false; Handled }
            CaptureRunEvent::Input(CaptureEvent::SetLens { lens }) => context.change_lens(*lens),
            _ => Super,
        }
    }

    #[state(superstate = "active")]
    fn ready(event: &CaptureRunEvent, context: &mut CaptureRunInput) -> Outcome<State> {
        match event {
            CaptureRunEvent::Input(CaptureEvent::CameraClosed) => { context.run.open = false; context.ready_or_opening() }
            CaptureRunEvent::Input(CaptureEvent::Streaming { on }) => {
                context.run.streaming = *on;
                if *on { Handled } else { context.ready_or_opening() }
            }
            CaptureRunEvent::Input(CaptureEvent::Photo) => { context.photo(); Handled }
            CaptureRunEvent::Input(CaptureEvent::Start) => { context.start(); Handled }
            CaptureRunEvent::Input(CaptureEvent::AudioFlow { flowing: true }) if context.run.started && !context.run.discard => {
                context.run.audio_flowing = Some(true);
                Transition(State::recording())
            }
            CaptureRunEvent::Input(CaptureEvent::Stop) if context.recording_in_progress() => context.end_recording(false),
            CaptureRunEvent::Input(CaptureEvent::Cancel) if context.recording_in_progress() => context.end_recording(true),
            CaptureRunEvent::Input(CaptureEvent::SetLens { lens }) => {
                if context.run.state.shooting { context.defer_lens(*lens); Handled }
                else if context.run.starting {
                    if *lens != context.run.state.lens { context.run.pending_lens = Some(*lens); context.end_recording(true) } else { Handled }
                } else { context.change_lens(*lens) }
            }
            CaptureRunEvent::Input(CaptureEvent::ZoomBy { factor }) => { context.zoom_by(*factor); Handled }
            CaptureRunEvent::Input(CaptureEvent::ZoomTo { factor, ramp_ms }) => { context.zoom_to(*factor, *ramp_ms); Handled }
            CaptureRunEvent::Input(CaptureEvent::Focus { point, lock }) => { context.focus(*point, *lock); Handled }
            _ => Super,
        }
    }

    #[state(superstate = "active")]
    fn recording(event: &CaptureRunEvent, context: &mut CaptureRunInput) -> Outcome<State> {
        match event {
            CaptureRunEvent::Input(CaptureEvent::Tick { recorded_ms }) => { context.run.state.recorded_ms = *recorded_ms; Handled }
            CaptureRunEvent::Input(CaptureEvent::Stop) => context.end_recording(false),
            CaptureRunEvent::Input(CaptureEvent::Cancel) => context.end_recording(true),
            CaptureRunEvent::Input(CaptureEvent::SetLens { lens }) if context.run.state.shooting => { context.defer_lens(*lens); Handled }
            CaptureRunEvent::Input(CaptureEvent::SetLens { lens }) if *lens != context.run.state.lens => { context.run.pending_lens = Some(*lens); context.end_recording(true) }
            CaptureRunEvent::Input(CaptureEvent::ZoomBy { factor }) => { context.zoom_by(*factor); Handled }
            CaptureRunEvent::Input(CaptureEvent::ZoomTo { factor, ramp_ms }) => { context.zoom_to(*factor, *ramp_ms); Handled }
            CaptureRunEvent::Input(CaptureEvent::Focus { point, lock }) => { context.focus(*point, *lock); Handled }
            _ => Super,
        }
    }

    #[state(superstate = "active")]
    fn stopping(event: &CaptureRunEvent, context: &mut CaptureRunInput) -> Outcome<State> {
        match event {
            CaptureRunEvent::Input(CaptureEvent::Cancel) => { context.run.discard = true; Handled }
            CaptureRunEvent::Input(CaptureEvent::RecordStarted) if context.run.starting => { context.run.starting = false; context.run.started = true; Handled }
            CaptureRunEvent::Input(CaptureEvent::RecordSettled { duration_ms }) if context.run.end.is_some() => Transition(context.settle(*duration_ms)),
            CaptureRunEvent::Input(CaptureEvent::SetLens { lens }) => { context.defer_lens(*lens); Handled }
            CaptureRunEvent::Input(CaptureEvent::ZoomBy { factor }) => { context.zoom_by(*factor); Handled }
            CaptureRunEvent::Input(CaptureEvent::ZoomTo { factor, ramp_ms }) => { context.zoom_to(*factor, *ramp_ms); Handled }
            CaptureRunEvent::Input(CaptureEvent::Focus { point, lock }) => { context.focus(*point, *lock); Handled }
            _ => Super,
        }
    }

    #[state(superstate = "active")]
    fn failed(event: &CaptureRunEvent, context: &mut CaptureRunInput) -> Outcome<State> {
        match event {
            CaptureRunEvent::Input(CaptureEvent::DemandOn) => { context.demand_on(); Transition(State::opening()) }
            CaptureRunEvent::Input(CaptureEvent::Fault { .. } | CaptureEvent::CameraClosed | CaptureEvent::Streaming { .. }) => Handled,
            CaptureRunEvent::Input(CaptureEvent::SetLens { lens }) if *lens != context.run.state.lens => { context.run.state.lens = *lens; context.demand_on(); Transition(State::opening()) }
            CaptureRunEvent::Input(CaptureEvent::SetLens { .. }) => Handled,
            _ => Super,
        }
    }

    #[state]
    fn closed() -> Outcome<State> { Handled }

    #[superstate]
    fn active(event: &CaptureRunEvent, context: &mut CaptureRunInput) -> Outcome<State> {
        match event {
            CaptureRunEvent::Restore(phase) => Transition(match phase {
                CameraPhase::Idle => State::idle(),
                CameraPhase::Opening => State::opening(),
                CameraPhase::Ready => State::ready(),
                CameraPhase::Recording => State::recording(),
                CameraPhase::Stopping => State::stopping(),
                CameraPhase::Failed => State::failed(),
                CameraPhase::Closed => State::closed(),
            }),
            CaptureRunEvent::Input(CaptureEvent::LayerClosed) => { context.layer_closed(true); Transition(State::closed()) }
            CaptureRunEvent::Input(CaptureEvent::DemandOff) => { context.end_take(TakeOutcome::Refused { reason: CameraRefusal::Interrupted }); context.reset_session(); context.actions.push(CaptureAction::Unbind); Transition(State::idle()) }
            CaptureRunEvent::Input(CaptureEvent::CameraClosed) => { context.run.open = false; Handled }
            CaptureRunEvent::Input(CaptureEvent::Streaming { on }) => { context.run.streaming = *on; Handled }
            CaptureRunEvent::Input(CaptureEvent::Fault { kind }) => Transition(context.fault(*kind)),
            CaptureRunEvent::Input(CaptureEvent::Refuse { reason }) => { context.fail(*reason); Transition(State::failed()) }
            CaptureRunEvent::Input(CaptureEvent::PhotoDone { ok }) if context.run.state.shooting => {
                context.run.state.shooting = false;
                context.run.state.screen_flash = None;
                context.run.screen_exposing = false;
                context.run.state.fault = (!ok).then_some(CameraRefusal::PhotoFailed);
                context.run.state.refused_ms = None;
                if let Some(lens) = context.run.pending_lens.take() { context.rebind(lens); Transition(State::opening()) } else { Handled }
            }
            CaptureRunEvent::Input(CaptureEvent::ScreenFlashReady { id }) => { context.screen_flash_ready(*id); Handled }
            CaptureRunEvent::Input(CaptureEvent::ScreenFlashTimeout { id }) => { context.screen_flash_timeout(*id); Handled }
            CaptureRunEvent::Input(CaptureEvent::RecordStarted) if context.run.starting => {
                context.run.starting = false;
                context.run.started = true;
                if !context.run.discard && (!context.profile.audio || context.run.audio_flowing == Some(true)) { Transition(State::recording()) } else { Handled }
            }
            CaptureRunEvent::Input(CaptureEvent::Revoked { reason }) if context.recording_in_progress() => {
                context.run.state.fault = Some(*reason);
                context.cancel = true;
                Handled
            }
            CaptureRunEvent::Input(CaptureEvent::AudioFlow { flowing }) => {
                context.run.audio_flowing = Some(*flowing);
                if !flowing && context.profile.audio && context.recording_in_progress() {
                    if context.run.started && context.run.state.phase == CameraPhase::Recording {
                        // The take had its sound and lost it: it ends here and the clip with the sound so far is delivered.
                        context.run.microphone_lost = true;
                        context.end_recording(false)
                    } else {
                        context.run.state.fault = Some(CameraRefusal::MicrophoneSilent);
                        context.cancel = true;
                        Handled
                    }
                } else { Handled }
            }
            CaptureRunEvent::Input(CaptureEvent::RecordFinished { end }) if context.recording_in_progress() => Transition(context.record_finished(*end)),
            CaptureRunEvent::Input(CaptureEvent::SetLens { lens }) if context.run.state.shooting => { context.defer_lens(*lens); Handled }
            CaptureRunEvent::Input(CaptureEvent::ReleaseFocus) => { context.release_focus(); Handled }
            CaptureRunEvent::Input(CaptureEvent::FocusDone { id, ok }) => { context.focus_done(*id, *ok); Handled }
            CaptureRunEvent::Input(CaptureEvent::SetTorch { on }) => { context.set_torch(*on); Handled }
            CaptureRunEvent::Input(CaptureEvent::SetPhotoFlash { mode }) => { context.set_photo_flash(*mode); Handled }
            _ => Handled,
        }
    }
}

impl CaptureRunInput {
    fn recording_in_progress(&self) -> bool { self.run.starting || self.run.started }

    fn reset_session(&mut self) {
        let state = &mut self.run.state;
        state.torch = false;
        state.photo_flash = PhotoFlash::Off;
        state.zoom = 1.0;
        state.recorded_ms = 0;
        state.shooting = false;
        state.screen_flash = None;
        state.fault = None;
        state.refused_ms = None;
        self.run = CaptureRun { open: false, streaming: false, screen_exposing: false, starting: false, started: false, discard: false, microphone_lost: false, end: None, pending_lens: None, ..self.run };
    }

    fn demand_on(&mut self) {
        self.reset_session();
        self.run.recovery_spent = false;
        self.actions.push(CaptureAction::Bind { lens: self.run.state.lens });
    }

    /// The one exit of a take that is cut off: it gets its outcome once, a take that is not running keeps the outcome it has.
    fn end_take(&mut self, outcome: TakeOutcome) {
        if self.recording_in_progress() { self.run.state.outcome = Some(outcome); }
    }

    fn layer_closed(&mut self, unbind: bool) {
        if self.recording_in_progress() {
            self.end_take(TakeOutcome::Refused { reason: CameraRefusal::Interrupted });
            self.actions.push(CaptureAction::EndRecording { discard: true });
        }
        if unbind { self.actions.push(CaptureAction::Unbind); }
        self.reset_session();
    }

    fn opened(&mut self, zoom_min: f32, zoom_max: f32, facts: CameraFacts) {
        let state = &mut self.run.state;
        state.zoom_min = zoom_min;
        state.zoom_max = zoom_max.min(15.0).max(zoom_min);
        let unity = 1.0_f32.clamp(state.zoom_min, state.zoom_max);
        let target = match self.profile.start_zoom {
            None | Some(StartZoom::One) => unity,
            Some(StartZoom::Minimum) => state.zoom_min,
            Some(StartZoom::Ratio { value }) => zoom_target(1.0, value, state.zoom_min, state.zoom_max),
        };
        let first = !self.run.open;
        state.zoom = if first { target } else { state.zoom.clamp(state.zoom_min, state.zoom_max) };
        state.torch = flash_plan(state.torch, facts.has_torch);
        let front_screen = state.lens == CameraLens::Front && self.profile.screen_flash_enabled;
        state.photo_flash = photo_flash_plan(state.photo_flash, facts.has_photo_flash || front_screen);
        state.facts = Some(zoom_stops(facts, state.lens, state.zoom_min, state.zoom_max));
        self.run.open = true;
        if self.run.state.torch { self.actions.push(CaptureAction::SetTorch { on: true }); }
        if first && target != unity { self.actions.push(CaptureAction::SetZoom { ratio: target }); }
    }

    fn is_ready(&self) -> bool { self.run.open && self.run.streaming }

    fn ready_or_opening(&self) -> Outcome<State> {
        if !self.run.starting && !self.is_ready() { Transition(State::opening()) } else { Handled }
    }

    fn fault(&mut self, kind: FaultKind) -> State {
        match recovery_step(self.run.recovery_spent, kind) {
            RecoveryAction::Restart => {
                self.end_take(TakeOutcome::Lost { reason: CameraRefusal::Interrupted });
                self.run.recovery_spent = true;
                let lens = self.run.state.lens;
                self.reset_session();
                self.actions.push(CaptureAction::Restart { lens });
                State::opening()
            }
            RecoveryAction::Fail => {
                self.fail(if kind == FaultKind::Reset { CameraRefusal::Busy } else { CameraRefusal::ConfigureFailed });
                State::failed()
            }
        }
    }

    fn fail(&mut self, reason: CameraRefusal) {
        self.end_take(TakeOutcome::Refused { reason });
        self.reset_session();
        self.run.state.fault = Some(reason);
        self.actions.push(CaptureAction::Unbind);
    }

    fn photo(&mut self) {
        let takes_photo = matches!(self.profile.mode, CaptureMode::Photo | CaptureMode::PhotoVideo);
        if takes_photo && !self.run.state.shooting && !self.recording_in_progress() {
            self.run.state.shooting = true;
            if self.lights_screen() {
                self.run.screen_seq = self.run.screen_seq.saturating_add(1);
                let id = self.run.screen_seq;
                self.run.state.screen_flash = Some(id);
                self.run.screen_exposing = false;
                self.actions.push(CaptureAction::ScreenFlash { id, timeout_ms: self.profile.screen_flash_timeout_ms });
            } else {
                self.actions.push(CaptureAction::TakePhoto);
            }
        }
    }

    /// The front lens has no flash unit of its own, the profile asks for the screen and the flash is `On`.
    fn lights_screen(&self) -> bool {
        let has_unit = self.run.state.facts.is_some_and(|facts| facts.has_photo_flash);
        self.run.state.lens == CameraLens::Front && self.profile.screen_flash_enabled && !has_unit && self.run.state.photo_flash == PhotoFlash::On
    }

    fn screen_flash_ready(&mut self, id: u64) {
        if self.run.state.screen_flash != Some(id) || self.run.screen_exposing { return; }
        self.run.screen_exposing = true;
        self.actions.push(CaptureAction::TakePhoto);
    }

    fn screen_flash_timeout(&mut self, id: u64) {
        if self.run.state.screen_flash != Some(id) || self.run.screen_exposing { return; }
        self.run.state.screen_flash = None;
        self.actions.push(CaptureAction::TakePhoto);
    }

    fn start(&mut self) {
        if !self.profile.is_video() || self.recording_in_progress() || self.run.state.shooting { return; }
        // A silent microphone does not refuse the start: the start retries it (owner 2026-11-19) and the take waits for its sound like an unknown flow; the silence of the last attempt cancels it.
        self.run.starting = true;
        self.run.take_lens = self.run.state.lens;
        self.run.state.take = Some(self.run.state.take.unwrap_or(0).saturating_add(1));
        self.run.state.outcome = None;
        self.run.started = false;
        self.run.discard = false;
        self.run.microphone_lost = false;
        self.run.end = None;
        self.run.state.recorded_ms = 0;
        self.run.state.fault = None;
        self.run.state.refused_ms = None;
        self.actions.push(CaptureAction::BeginRecording);
    }

    fn end_recording(&mut self, discard: bool) -> Outcome<State> {
        self.run.discard |= discard;
        self.actions.push(CaptureAction::EndRecording { discard });
        Transition(State::stopping())
    }

    fn record_finished(&mut self, end: RecordEnd) -> State {
        let lost = self.run.microphone_lost || end == RecordEnd::MicrophoneLost;
        if self.profile.audio && !lost && self.run.audio_flowing != Some(true) && self.run.state.fault.is_none() {
            self.run.state.fault = Some(CameraRefusal::MicrophoneSilent);
            self.run.discard = true;
        }
        self.run.audio_flowing = None;
        self.run.microphone_lost = false;
        self.run.starting = false;
        self.run.end = Some(end);
        if self.run.started && end != RecordEnd::Failed && !self.run.discard {
            self.actions.push(CaptureAction::ReadClip);
            State::stopping()
        } else { self.settle(None) }
    }

    fn settle(&mut self, duration_ms: Option<u64>) -> State {
        let end = self.run.end.unwrap_or(RecordEnd::Failed);
        let verdict = record_verdict(self.run.started, false, self.run.discard, end, duration_ms, self.profile.min_take_ms);
        let (action, fault) = match verdict {
            RecordVerdict::Deliver => (CaptureAction::Deliver, None),
            RecordVerdict::Skip => (CaptureAction::Discard, self.run.state.fault),
            RecordVerdict::TooShort => (CaptureAction::Discard, Some(CameraRefusal::TooShort)),
            RecordVerdict::CameraNotReady => (CaptureAction::Discard, Some(CameraRefusal::NotReady)),
            RecordVerdict::Failed => (CaptureAction::Discard, Some(CameraRefusal::RecordFailed)),
        };
        self.actions.push(action);
        self.run.state.fault = fault;
        self.run.state.outcome = match (action, fault, self.run.state.take) {
            (CaptureAction::Deliver, _, Some(take)) => Some(TakeOutcome::Captured { take }),
            (_, Some(reason), _) => Some(TakeOutcome::Refused { reason }),
            _ => Some(TakeOutcome::Refused { reason: CameraRefusal::Interrupted }),
        };
        self.run.state.refused_ms = duration_ms.filter(|_| fault == Some(CameraRefusal::TooShort));
        self.run.state.recorded_ms = 0;
        self.run.starting = false;
        self.run.started = false;
        self.run.discard = false;
        self.run.end = None;
        if let Some(lens) = self.run.pending_lens.take() { self.rebind(lens); State::opening() }
        else if self.is_ready() { State::ready() } else { State::opening() }
    }

    fn rebind(&mut self, lens: CameraLens) {
        self.run.state.lens = lens;
        self.run.open = false;
        self.run.streaming = false;
        if self.profile.mode == CaptureMode::Photo { self.run.state.torch = false; }
        self.actions.push(CaptureAction::Bind { lens });
    }

    fn defer_lens(&mut self, lens: CameraLens) { self.run.pending_lens = (lens != self.run.state.lens).then_some(lens); }

    fn change_lens(&mut self, lens: CameraLens) -> Outcome<State> {
        if self.run.state.shooting { self.defer_lens(lens); Handled }
        else if lens != self.run.state.lens { self.rebind(lens); Transition(State::opening()) }
        else { Handled }
    }

    fn set_torch(&mut self, on: bool) {
        let has_unit = self.run.state.facts.is_some_and(|facts| facts.has_torch);
        let enabled = if self.run.open { flash_plan(on, has_unit) } else { on };
        if enabled == self.run.state.torch { return; }
        self.run.state.torch = enabled;
        if self.run.open { self.actions.push(CaptureAction::SetTorch { on: enabled }); }
    }

    fn set_photo_flash(&mut self, mode: PhotoFlash) {
        if !matches!(self.profile.mode, CaptureMode::Photo | CaptureMode::PhotoVideo) { return; }
        let front_screen = self.run.state.lens == CameraLens::Front && self.profile.screen_flash_enabled;
        let has_unit = self.run.state.facts.is_some_and(|facts| facts.has_photo_flash) || front_screen;
        self.run.state.photo_flash = if self.run.open { photo_flash_plan(mode, has_unit) } else { mode };
    }

    fn zoom_by(&mut self, factor: f32) {
        if !self.run.open { return; }
        let state = &self.run.state;
        let ratio = zoom_target(state.zoom, factor, state.zoom_min, state.zoom_max);
        if ratio != state.zoom { self.run.state.zoom = ratio; self.actions.push(CaptureAction::SetZoom { ratio }); }
    }

    fn focus(&mut self, point: PreviewPoint, lock: bool) {
        let inside = |value: f32| value.is_finite() && (0.0..=1.0).contains(&value);
        if !self.run.open || !inside(point.x) || !inside(point.y) { return; }
        let locked = lock && self.run.state.facts.is_some_and(|facts| facts.can_lock_focus);
        self.run.focus_seq = self.run.focus_seq.saturating_add(1);
        let id = self.run.focus_seq;
        self.run.state.focus = Some(CameraFocus { id, point, locked, done: false });
        self.actions.push(CaptureAction::Focus { id, point, lock: locked });
    }

    fn release_focus(&mut self) {
        if self.run.state.focus.take().is_some() { self.actions.push(CaptureAction::ReleaseFocus); }
    }

    fn focus_done(&mut self, id: u64, ok: bool) {
        let Some(focus) = self.run.state.focus.as_mut().filter(|focus| focus.id == id) else { return; };
        if ok { focus.done = true; } else { self.run.state.focus = None; }
    }

    fn zoom_to(&mut self, factor: f32, ramp_ms: u32) {
        if !self.run.open || !factor.is_finite() || factor <= 0.0 { return; }
        let state = &self.run.state;
        let ratio = zoom_target(1.0, factor, state.zoom_min, state.zoom_max);
        if ratio == state.zoom { return; }
        self.run.state.zoom = ratio;
        self.actions.push(if ramp_ms == 0 { CaptureAction::SetZoom { ratio } } else { CaptureAction::RampZoom { ratio, ramp_ms } });
    }
}
