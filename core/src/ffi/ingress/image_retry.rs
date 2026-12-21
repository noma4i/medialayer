//! The failure of an image key and its automatic reload: 1 machine per key, time is an argument, the caller performs the retry.

use crate::api::ImageRetryConfig;
use statig::blocking::*;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, MutexGuard, PoisonError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RetryEvent {
    Failed { transient: bool },
    Shown,
    Hidden,
    Due,
    OtherLoaded,
    NetworkBack,
    Foreground,
    Background,
    Restarted,
    /// The key is back on screen after `Hidden`.
    Returned,
    /// The last place of the key is gone.
    Released,
}

pub(super) struct RetryStep {
    now: u64,
    config: ImageRetryConfig,
    background: bool,
    retry: bool,
}

impl RetryStep {
    fn retried(&mut self, tries: u32) -> State {
        self.retry = true;
        State::loading(tries, self.now)
    }

    fn scheduled(&self, tries: u32, last: u64) -> State {
        match self.config.delays_ms.get(tries as usize) {
            Some(delay) => State::waiting(tries, self.now.saturating_add(*delay), self.now),
            None => State::spent(last),
        }
    }

    fn gap_passed(&self, since: u64) -> bool {
        self.now.saturating_sub(since) >= self.config.gap_ms
    }
}

/// | event            | Quiet   | Waiting                    | Loading          | Spent                      | Parked               |
/// | Failed transient | Waiting | same                       | Waiting or Spent | same                       | same                 |
/// | Failed permanent | same    | Quiet                      | Quiet            | Quiet                      | Quiet                |
/// | Shown, Restarted | same    | Quiet                      | Quiet            | Quiet                      | Quiet                |
/// | Released         | same    | Quiet                      | Quiet            | Quiet                      | Quiet                |
/// | Hidden           | same    | Parked                     | Parked           | Parked                     | same                 |
/// | Returned         | same    | same                       | same             | same                       | Loading, tries 0 (3) |
/// | Due              | same    | Loading, tries+1 (1)       | same             | same                       | same                 |
/// | OtherLoaded      | same    | Loading after the gap (2)  | same             | Loading after the gap (2)  | same                 |
/// | NetworkBack      | same    | Loading, tries 0 (2)       | same             | Loading, tries 0 (2)       | same                 |
/// | Foreground       | same    | Loading, tries 0           | same             | Loading, tries 0           | same                 |
/// | Background       | same    | same                       | same             | same                       | same                 |
/// (1) only at or after `due` and in the foreground. (2) only in the foreground. (3) in the background: Spent, so that Foreground loads it. Entering Loading = 1 retry.
/// Parked is a transient failure off screen: it has no due time. A permanent failure has no machine.
#[derive(Default)]
pub(super) struct ImageRetry;

#[state_machine(initial = "State::quiet()", state(derive(Debug, Clone, PartialEq, Eq)))]
impl ImageRetry {
    #[state]
    fn quiet(event: &RetryEvent, context: &mut RetryStep) -> Outcome<State> {
        match event {
            RetryEvent::Failed { transient: true } => Transition(context.scheduled(0, context.now)),
            _ => Handled,
        }
    }

    #[state(superstate = "active")]
    fn parked(event: &RetryEvent, context: &mut RetryStep) -> Outcome<State> {
        match event {
            RetryEvent::Returned if context.background => Transition(State::spent(context.now)),
            RetryEvent::Returned => Transition(context.retried(0)),
            RetryEvent::Failed { transient: false } | RetryEvent::Shown | RetryEvent::Restarted | RetryEvent::Released => Super,
            _ => Handled,
        }
    }

    #[state(superstate = "active")]
    fn waiting(tries: &mut u32, due: &mut u64, failed_at: &mut u64, event: &RetryEvent, context: &mut RetryStep) -> Outcome<State> {
        match event {
            RetryEvent::Due if !context.background && context.now >= *due => Transition(context.retried(*tries + 1)),
            RetryEvent::OtherLoaded if !context.background && context.gap_passed(*failed_at) => Transition(context.retried(*tries)),
            RetryEvent::NetworkBack | RetryEvent::Foreground if !context.background => Transition(context.retried(0)),
            RetryEvent::Failed { transient: true } | RetryEvent::Due | RetryEvent::OtherLoaded | RetryEvent::NetworkBack | RetryEvent::Foreground | RetryEvent::Background | RetryEvent::Returned => Handled,
            _ => Super,
        }
    }

    #[state(superstate = "active")]
    fn loading(tries: &mut u32, started: &mut u64, event: &RetryEvent, context: &mut RetryStep) -> Outcome<State> {
        match event {
            RetryEvent::Failed { transient: true } => Transition(context.scheduled(*tries, *started)),
            RetryEvent::Due | RetryEvent::OtherLoaded | RetryEvent::NetworkBack | RetryEvent::Foreground | RetryEvent::Background | RetryEvent::Returned => Handled,
            _ => Super,
        }
    }

    #[state(superstate = "active")]
    fn spent(last: &mut u64, event: &RetryEvent, context: &mut RetryStep) -> Outcome<State> {
        match event {
            RetryEvent::OtherLoaded if !context.background && context.gap_passed(*last) => Transition(context.retried(context.config.delays_ms.len() as u32)),
            RetryEvent::NetworkBack | RetryEvent::Foreground if !context.background => Transition(context.retried(0)),
            RetryEvent::Failed { transient: true } | RetryEvent::Due | RetryEvent::OtherLoaded | RetryEvent::NetworkBack | RetryEvent::Foreground | RetryEvent::Background | RetryEvent::Returned => Handled,
            _ => Super,
        }
    }

    /// Every state but Quiet: the image is shown, hidden, gone, restarted by the app or failed for good.
    #[superstate]
    fn active(event: &RetryEvent) -> Outcome<State> {
        match event {
            RetryEvent::Failed { transient: false } | RetryEvent::Shown | RetryEvent::Restarted | RetryEvent::Released => Transition(State::quiet()),
            RetryEvent::Hidden => Transition(State::parked()),
            _ => Handled,
        }
    }
}

/// The machines of the keys that are not quiet, with an index of the waiting ones and one of those another load can retry.
pub(super) struct ImageRetries {
    config: ImageRetryConfig,
    background: bool,
    machines: HashMap<String, StateMachine<ImageRetry>>,
    waiting: BTreeSet<(u64, String)>,
    /// Waiting and Spent keys by the time their gap is counted from.
    gapped: BTreeSet<(u64, String)>,
    #[cfg(test)]
    pub(super) feeds: usize,
}

impl ImageRetries {
    pub(super) fn new(config: ImageRetryConfig) -> ImageRetries {
        ImageRetries {
            config,
            background: false,
            machines: HashMap::new(),
            waiting: BTreeSet::new(),
            gapped: BTreeSet::new(),
            #[cfg(test)]
            feeds: 0,
        }
    }

    /// Takes the loads of other images of one drain as 1 event. Returns the keys to load again.
    pub(super) fn other_loaded(&mut self, outcomes: &ImageOutcomes, now: u64) -> Vec<String> {
        let only = match outcomes.take_loaded() {
            Loaded::None => return Vec::new(),
            Loaded::One(url) => Some(url),
            Loaded::Several => None,
        };
        let Some(limit) = now.checked_sub(self.config.gap_ms).filter(|_| !self.background) else {
            return Vec::new();
        };
        let mut keys: Vec<String> = self.gapped.iter().take_while(|(since, _)| *since <= limit).filter(|(_, key)| only.as_ref() != Some(key)).map(|(_, key)| key.clone()).collect();
        keys.sort_unstable();
        keys.retain(|key| self.feed(key, RetryEvent::OtherLoaded, now));
        keys
    }

    /// True when the image of this key has to be loaded again now.
    pub(super) fn feed(&mut self, key: &str, event: RetryEvent, now: u64) -> bool {
        #[cfg(test)]
        {
            self.feeds += 1;
        }
        if !self.machines.contains_key(key) && event != (RetryEvent::Failed { transient: true }) {
            return false;
        }
        let machine = self.machines.entry(key.to_string()).or_insert_with(|| ImageRetry.state_machine());
        match machine.state() {
            State::Waiting { due, failed_at, .. } => {
                self.waiting.remove(&(*due, key.to_string()));
                self.gapped.remove(&(*failed_at, key.to_string()));
            }
            State::Spent { last } => {
                self.gapped.remove(&(*last, key.to_string()));
            }
            State::Quiet {} | State::Loading { .. } | State::Parked {} => {}
        }
        let mut step = RetryStep { now, config: self.config, background: self.background, retry: false };
        machine.handle_with_context(&event, &mut step);
        match machine.state() {
            State::Waiting { due, failed_at, .. } => {
                self.waiting.insert((*due, key.to_string()));
                self.gapped.insert((*failed_at, key.to_string()));
            }
            State::Spent { last } => {
                self.gapped.insert((*last, key.to_string()));
            }
            State::Quiet {} => {
                self.machines.remove(key);
            }
            State::Loading { .. } | State::Parked {} => {}
        }
        step.retry
    }

    /// An event of the whole layer for every key. Returns the keys to load again.
    pub(super) fn broadcast(&mut self, event: RetryEvent, now: u64) -> Vec<String> {
        match event {
            RetryEvent::Background => self.background = true,
            RetryEvent::Foreground => self.background = false,
            _ => {}
        }
        let mut keys: Vec<String> = self.machines.keys().cloned().collect();
        keys.sort_unstable();
        keys.retain(|key| self.feed(key, event, now));
        keys
    }

    /// The keys whose delay has passed.
    pub(super) fn due(&mut self, now: u64) -> Vec<String> {
        if self.next_due().is_none_or(|due| due > now) {
            return Vec::new();
        }
        let mut keys: Vec<String> = self.waiting.iter().take_while(|(due, _)| *due <= now).map(|(_, key)| key.clone()).collect();
        keys.retain(|key| self.feed(key, RetryEvent::Due, now));
        keys
    }

    /// Absent while no key waits and in the background.
    pub(super) fn next_due(&self) -> Option<u64> {
        self.waiting.first().filter(|_| !self.background).map(|(due, _)| *due)
    }

    #[cfg(test)]
    pub(super) fn machine_count(&self) -> usize {
        self.machines.len()
    }

    #[cfg(test)]
    pub(super) fn state(&self, key: &str) -> State {
        self.machines.get(key).map_or_else(State::quiet, |machine| machine.state().clone())
    }
}

/// The sources of the network loads since the last drain.
#[derive(Default)]
enum Loaded {
    #[default]
    None,
    One(String),
    Several,
}

#[derive(Default)]
struct Records {
    /// Present while an image place owns the url; the class of its last failed fetch.
    classes: HashMap<String, Option<bool>>,
    loaded: Loaded,
}

/// What the image fetches tell the executor. A fetch writes before its answer leaves.
#[derive(Default)]
pub(super) struct ImageOutcomes(Mutex<Records>);

impl ImageOutcomes {
    fn records(&self) -> MutexGuard<'_, Records> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn track(&self, url: &str) {
        self.records().classes.entry(url.to_string()).or_default();
    }

    pub(super) fn forget(&self, url: &str) {
        self.records().classes.remove(url);
    }

    pub(super) fn failed(&self, url: &str, transient: bool) {
        if let Some(class) = self.records().classes.get_mut(url) {
            *class = Some(transient);
        }
    }

    pub(super) fn loaded(&self, url: &str, from_network: bool) {
        let mut records = self.records();
        if let Some(class) = records.classes.get_mut(url) {
            *class = None;
        }
        if from_network {
            records.loaded = match std::mem::take(&mut records.loaded) {
                Loaded::None => Loaded::One(url.to_string()),
                Loaded::One(only) if only == url => Loaded::One(only),
                Loaded::One(_) | Loaded::Several => Loaded::Several,
            };
        }
    }

    /// Without a written class a failure is not transient.
    pub(super) fn take(&self, url: &str) -> bool {
        self.records().classes.get_mut(url).and_then(Option::take).unwrap_or(false)
    }

    fn take_loaded(&self) -> Loaded {
        std::mem::take(&mut self.records().loaded)
    }
}
