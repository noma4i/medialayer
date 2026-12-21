use super::ingress::{AudioOp, CoreAudio, Declared};
use super::layer::Closing;
use super::layer_life::LayerPhase;
use crate::api::MediaError;
use crate::audio::{AppliedResult, AudioAction, AudioInput, AudioOwner, FocusAnswer};
use std::sync::{Arc, Mutex, PoisonError, Weak};

#[derive(uniffi::Object)]
pub struct AudioInputs {
    closing: Weak<Closing>,
    audio: Arc<Mutex<AudioOwner>>,
}

impl AudioInputs {
    pub(super) fn new(closing: &Arc<Closing>, audio: Arc<Mutex<AudioOwner>>) -> Arc<Self> {
        Arc::new(Self { closing: Arc::downgrade(closing), audio })
    }
}

/// A fixed name of the input kind: no id, url or payload reaches the trace.
fn source_label(input: &AudioInput) -> &'static str {
    use AudioInput as I;
    match input {
        I::Failure { .. } => "failure",
        I::VolumeReadStarted { .. } => "volume_read_started",
        I::VolumeReadEnded { .. } => "volume_read_ended",
        I::Audible { on: true, .. } => "audible_on",
        I::Audible { on: false, .. } => "audible_off",
        I::Capture { .. } => "capture",
        I::CaptureEnded { .. } => "capture_ended",
        I::CaptureTake { .. } => "capture_take",
        I::CallStarted { .. } => "call_started",
        I::CallSpeaker { .. } => "call_speaker",
        I::CallEnded { .. } => "call_ended",
        I::CallSystemActivated { .. } => "call_system_activated",
        I::CallSystemDeactivated { .. } => "call_system_deactivated",
        I::Applied { .. } => "applied",
        I::InterruptionBegan => "InterruptionBegan",
        I::InterruptionEnded { should_resume: true } => "InterruptionEnded(true)",
        I::InterruptionEnded { should_resume: false } => "InterruptionEnded(false)",
        I::ResumptionRecommendation { .. } => "resumption_recommendation",
        I::Focus { .. } => "focus",
        I::FocusRequest { .. } => "focus_request",
        I::MediaReset => "reset",
        I::Route { .. } => "route",
        I::Noisy => "noisy",
        I::ObservedCalls { .. } => "observed_calls",
        I::PhoneCall { .. } => "phone_call",
        I::CommunicationMode { .. } => "communication_mode",
        I::Permission { .. } => "permission",
        I::OtherRecording { .. } => "other_recording",
        I::Silenced { .. } => "silenced",
        I::InputOpened { .. } => "input_opened",
        I::InputClosed { .. } => "input_closed",
        I::NoSound { .. } => "no_sound",
        I::RestoreFailed { .. } => "restore_failed",
        I::Foreground { on: true } => "Foreground(true)",
        I::Foreground { on: false } => "Foreground(false)",
    }
}

#[uniffi::export]
impl AudioInputs {
    pub fn send(&self, input: AudioInput) -> Result<Vec<AudioAction>, MediaError> {
        let closing = self.closing.upgrade().ok_or(MediaError::Closed)?;
        let life = closing.life();
        if matches!(life.phase(), LayerPhase::Closing | LayerPhase::Closed) {
            return Err(MediaError::Closed);
        }
        let mut owner = self.audio.lock().unwrap_or_else(PoisonError::into_inner);
        let traced = crate::trace::enabled().then(|| {
            let rechecks = owner.rechecking() && matches!(&input, AudioInput::Applied { result: AppliedResult::Ok, .. } | AudioInput::FocusRequest { answer: FocusAnswer::Granted, .. });
            (if rechecks { "Recheck" } else { source_label(&input) }, owner.system_label())
        });
        let mut next = owner.clone();
        let mut platform = Vec::new();
        let mut commands = Vec::new();
        let mut pauses = false;
        let mut barrier_position = None;
        let actions = match input {
            AudioInput::Audible { slot, on: true } if closing.queue.pause_overtook_the_last_start() => next.echo(slot),
            input => next.step(input),
        };
        for action in actions {
            match action {
                AudioAction::PauseAll { reason } => { pauses = true; commands.push(AudioOp::PauseAll(reason)); }
                AudioAction::ResumePaused => commands.push(AudioOp::ResumePaused),
                AudioAction::ForgetPaused => commands.push(AudioOp::ForgetPaused),
                AudioAction::CallHold { on } => { pauses |= on; commands.push(AudioOp::CallHold(on)); }
                _ => {
                    if pauses && barrier_position.is_none() && matches!(action, AudioAction::Apply { .. } | AudioAction::Deactivate { .. }) {
                        barrier_position = Some(platform.len());
                    }
                    platform.push(action);
                }
            }
        }
        if let Some(position) = barrier_position {
            let barrier = closing.queue.next_pause();
            closing.queue.submit_audio(vec![Declared::Audio(CoreAudio::Barrier(commands, barrier, closing.queue.pause_progress()))])?;
            platform.insert(position, AudioAction::AwaitPaused { barrier });
        } else {
            closing.queue.submit_audio(commands.into_iter().map(|op| Declared::Audio(CoreAudio::Op(op))).collect())?;
        }
        *owner = next;
        let traced = traced.map(|(source, from)| {
            let refusals: Vec<_> = platform.iter().filter_map(|action| match action { AudioAction::Refuse { reason, .. } => Some(*reason), _ => None }).collect();
            (source, from, owner.system_label(), refusals)
        });
        drop(owner);
        drop(life);
        if let Some((source, from, to, refusals)) = traced {
            if from != to {
                crate::trace!("audio", "system from={from} to={to} source={source}");
            }
            for reason in refusals {
                crate::trace!("audio", "refuse reason={reason:?} system={to}");
            }
        }
        Ok(platform)
    }

    pub async fn paused(&self, barrier: u64) {
        let Some(closing) = self.closing.upgrade() else { return };
        let mut progress = closing.queue.pause_progress().subscribe();
        let mut ended = closing.queue.ended();
        tokio::select! {
            _ = progress.wait_for(|(processed, slots)| *processed >= barrier && slots.values().all(|(pending, acked)| *acked >= barrier.min(*pending))) => {},
            _ = ended.wait_for(|ended| *ended) => {},
        }
    }
}
