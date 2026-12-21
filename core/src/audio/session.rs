use statig::blocking::*;
use super::{AppliedResult, AudioAction, CallKind, FocusAnswer, SessionWant};

#[derive(Clone)]
pub(super) struct Session;

pub(super) enum SessionEvent {
    Reconcile { want: Option<SessionWant>, may_ask: bool, fresh: bool, next: bool, audible_edge: bool },
    Applied { generation: u64, result: AppliedResult },
    Focus { generation: u64, answer: FocusAnswer },
    CallActivated(SessionWant),
    ManagedSpeaker(bool),
    Gain,
    Other,
    Reset,
}

pub(super) struct SessionContext<'a> {
    pub generation: &'a mut u64,
    pub actions: &'a mut Vec<AudioAction>,
}

fn own(want: &SessionWant) -> bool {
    matches!(want, SessionWant::Call { kind: CallKind::Unmanaged, .. })
}

fn ask(want: SessionWant, context: &mut SessionContext<'_>, release: bool, previous: Option<SessionWant>) -> State {
    let callkit = matches!(&want, SessionWant::Call { kind: CallKind::CallKit { .. }, .. });
    if callkit && release {
        *context.generation += 1;
        context.actions.push(AudioAction::Deactivate { generation: *context.generation });
    }
    *context.generation += 1;
    let generation = *context.generation;
    context.actions.push(AudioAction::Apply { generation, want: want.clone(), activate: !callkit });
    State::asking(generation, want, previous)
}

fn release(context: &mut SessionContext<'_>, own_mode: bool) -> State {
    *context.generation += 1;
    let generation = *context.generation;
    context.actions.push(AudioAction::Deactivate { generation });
    State::releasing(generation, false, own_mode)
}

#[state_machine(initial = "State::idle()", state(derive(Clone)))]
impl Session {
    #[state(superstate = "any")]
    fn idle(event: &SessionEvent, context: &mut SessionContext<'_>) -> Outcome<State> {
        match event {
            SessionEvent::Reconcile { want: Some(want), may_ask, fresh, .. } if *may_ask || *fresh => Transition(ask(want.clone(), context, false, None)),
            _ => Super,
        }
    }
    #[state(superstate = "any")]
    fn asking(g: &mut u64, w: &mut SessionWant, previous: &mut Option<SessionWant>, event: &SessionEvent, context: &mut SessionContext<'_>) -> Outcome<State> {
        match event {
            SessionEvent::ManagedSpeaker(speaker) if matches!(w, SessionWant::Call { kind: CallKind::CallKit { .. }, .. }) => { if let SessionWant::Call { speaker: current, .. } = w { *current = *speaker; } Handled }
            SessionEvent::Reconcile { want: None, .. } => Transition(release(context, own(w))),
            SessionEvent::Reconcile { want: Some(want), may_ask, fresh, audible_edge, .. } if (want != w && (*may_ask || *fresh)) || *audible_edge => Transition(ask(want.clone(), context, true, previous.clone())),
            SessionEvent::Applied { generation, result: AppliedResult::Ok } if generation == g => Transition(State::held(w.clone())),
            SessionEvent::Focus { generation, answer: FocusAnswer::Granted } if generation == g => Transition(State::held(w.clone())),
            SessionEvent::Focus { generation, answer: FocusAnswer::Delayed } if generation == g => Transition(State::delayed(w.clone())),
            SessionEvent::Applied { generation, result: AppliedResult::ServicesLost } if generation == g => Transition(State::refused(true)),
            SessionEvent::Applied { generation, result: AppliedResult::Failed { .. } } if generation == g && previous.is_some() => Transition(State::held(previous.clone().unwrap_or_else(|| w.clone()))),
            SessionEvent::Applied { generation, result: AppliedResult::Failed { .. } } if generation == g => Transition(State::refused(true)),
            SessionEvent::Focus { generation, answer: FocusAnswer::Failed } if generation == g => Transition(State::refused(false)),
            _ => Super,
        }
    }
    #[state(superstate = "any")]
    fn held(w: &mut SessionWant, event: &SessionEvent, context: &mut SessionContext<'_>) -> Outcome<State> {
        match event {
            SessionEvent::ManagedSpeaker(speaker) if matches!(w, SessionWant::Call { kind: CallKind::CallKit { .. }, .. }) => { if let SessionWant::Call { speaker: current, .. } = w { *current = *speaker; } Handled }
            SessionEvent::Reconcile { want: None, .. } => Transition(release(context, own(w))),
            SessionEvent::Reconcile { want: Some(want), may_ask, fresh, audible_edge, .. } if (want != w && (*may_ask || *fresh)) || *audible_edge => Transition(ask(want.clone(), context, true, (want == w).then(|| w.clone()))),
            _ => Super,
        }
    }
    #[state(superstate = "any")]
    fn delayed(w: &mut SessionWant, event: &SessionEvent, context: &mut SessionContext<'_>) -> Outcome<State> {
        match event {
            SessionEvent::Reconcile { want: None, .. } => Transition(release(context, own(w))),
            SessionEvent::Reconcile { want: Some(want), fresh: true, audible_edge, .. } if want != w || *audible_edge => Transition(ask(want.clone(), context, true, None)),
            SessionEvent::Gain => Transition(State::held(w.clone())),
            _ => Super,
        }
    }
    #[state(superstate = "any")]
    fn refused(residue: &mut bool, event: &SessionEvent, context: &mut SessionContext<'_>) -> Outcome<State> {
        match event {
            SessionEvent::Reconcile { want: None, .. } if *residue => Transition(release(context, false)),
            SessionEvent::Reconcile { want: None, .. } => Transition(State::idle()),
            SessionEvent::Reconcile { want: Some(want), fresh: true, .. } => Transition(ask(want.clone(), context, false, None)),
            _ => Super,
        }
    }
    #[state(superstate = "any")]
    fn releasing(g: &mut u64, heard: &mut bool, own_mode: &mut bool, event: &SessionEvent, context: &mut SessionContext<'_>) -> Outcome<State> {
        match event {
            SessionEvent::Reconcile { want: Some(want), may_ask, fresh, .. } if *may_ask || *fresh => Transition(ask(want.clone(), context, false, None)),
            SessionEvent::Applied { generation, result: AppliedResult::Ok | AppliedResult::Failed { .. } | AppliedResult::ServicesLost } if generation == g => Transition(State::idle()),
            SessionEvent::Applied { generation, result: AppliedResult::Busy } if generation == g && *heard => Transition(release(context, *own_mode)),
            SessionEvent::Applied { generation, result: AppliedResult::Busy } if generation == g => Transition(State::lingering()),
            SessionEvent::Other => { *heard = true; Handled }
            _ => Super,
        }
    }
    #[state(superstate = "any")]
    fn lingering(event: &SessionEvent, context: &mut SessionContext<'_>) -> Outcome<State> {
        match event {
            SessionEvent::Reconcile { want: Some(want), next: true, .. } => Transition(ask(want.clone(), context, false, None)),
            SessionEvent::Reconcile { want: None, next: true, .. } => Transition(release(context, false)),
            _ => Super,
        }
    }
    #[superstate]
    fn any(event: &SessionEvent) -> Outcome<State> {
        match event { SessionEvent::Reset => Transition(State::idle()), SessionEvent::CallActivated(want) => Transition(State::held(want.clone())), _ => Handled }
    }
}

pub(super) fn inflight(machine: &StateMachine<Session>) -> Option<u64> {
    match machine.state() { State::Asking { g, .. } | State::Releasing { g, .. } => Some(*g), _ => None }
}
pub(super) fn applied(machine: &StateMachine<Session>) -> Option<SessionWant> {
    match machine.state() { State::Asking { w, .. } | State::Held { w } | State::Delayed { w } => Some(w.clone()), _ => None }
}
pub(super) fn held(machine: &StateMachine<Session>) -> Option<SessionWant> {
    match machine.state() { State::Held { w } => Some(w.clone()), _ => None }
}
pub(super) fn blocked(machine: &StateMachine<Session>) -> bool {
    matches!(machine.state(), State::Refused { .. } | State::Delayed { .. })
}
pub(super) fn asking(machine: &StateMachine<Session>) -> bool { matches!(machine.state(), State::Asking { .. }) }
#[cfg(test)]
pub(super) fn lingering(machine: &StateMachine<Session>) -> bool { matches!(machine.state(), State::Lingering {}) }
pub(super) fn own_mode(machine: &StateMachine<Session>) -> bool {
    match machine.state() {
        State::Asking { w, .. } | State::Held { w } | State::Delayed { w } => own(w),
        State::Releasing { own_mode, .. } => *own_mode,
        _ => false,
    }
}
