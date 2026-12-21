use crate::api::Kind;
use std::sync::{Arc, Mutex, PoisonError};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FailureStage {
    Load,
    Store,
    /// The player gave up on a video or audio after its retries.
    Play,
    /// The core recovered a visible item that was not Ready in time (heal pass); not a failure of the player.
    Recovered,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MediaFailure {
    pub kind: Kind,
    pub url: String,
    pub stage: FailureStage,
    pub reason: String,
    #[uniffi(default = None)]
    pub download: Option<DownloadCapacity>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DownloadCapacity {
    pub occupied: u32,
    pub limit: u32,
    pub oldest_active_ms: Option<u64>,
    /// The downloads that hold the lane, oldest first.
    pub holders: Vec<DownloadHolder>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DownloadHolder {
    pub url_tail: String,
    pub priority: DownloadPriority,
    pub age_ms: u64,
    /// Live requests that wait for this download (a direct request counts 1).
    pub consumers: u32,
    /// `Some(true)` = a visible place holds this key now, `Some(false)` = none does, `None` = no layer keeps places.
    pub on_screen: Option<bool>,
}

/// The cache keys that have a visible place now, written by the ingress book and read when a failure is reported.
#[derive(Default)]
pub struct PlaceVisibility {
    keys: Mutex<std::collections::HashMap<String, usize>>,
    attached: AtomicBool,
}

impl PlaceVisibility {
    pub fn attach(&self) {
        self.attached.store(true, Ordering::SeqCst);
    }

    /// One more visible place of this cache key.
    pub fn enter(&self, key: &str) {
        let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
        *keys.entry(key.to_string()).or_default() += 1;
    }

    /// One visible place of this cache key is gone; pairs with `enter`.
    pub fn leave(&self, key: &str) {
        let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(count) = keys.get_mut(key) else { return };
        *count -= 1;
        if *count == 0 {
            keys.remove(key);
        }
    }

    pub fn state(&self, key: &str) -> Option<bool> {
        if !self.attached.load(Ordering::SeqCst) { return None; }
        Some(self.keys.lock().unwrap_or_else(PoisonError::into_inner).contains_key(key))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DownloadPriority {
    Playback,
    Prefetch,
    Image,
    ImagePrefetch,
}

#[uniffi::export(with_foreign)]
pub trait FailureListener: Send + Sync {
    fn failed(&self, failure: MediaFailure);
    fn closed(&self);
}

pub struct Failures {
    state: Mutex<Option<Listeners>>,
    next: Mutex<u64>,
    places: Arc<PlaceVisibility>,
}

/// One listener with its own ordered mailbox: a slow listener delays only its own events (spec M6).
struct Listener {
    id: u64,
    target: Arc<dyn FailureListener>,
    active: Arc<AtomicBool>,
    mailbox: Arc<Mailbox>,
}

type Listeners = Vec<Listener>;

#[derive(Default)]
struct Mailbox {
    queue: Mutex<(VecDeque<Option<MediaFailure>>, bool)>,
}

impl Mailbox {
    /// Queues an event; the first push of a burst starts one drain thread that delivers in order and ends when the queue is empty.
    fn push(self: &Arc<Self>, listener: &Arc<dyn FailureListener>, active: &Arc<AtomicBool>, event: Option<MediaFailure>) {
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        queue.0.push_back(event);
        if queue.1 { return; }
        queue.1 = true;
        drop(queue);
        let (mailbox, listener, active) = (self.clone(), listener.clone(), active.clone());
        std::thread::spawn(move || loop {
            let next = {
                let mut queue = mailbox.queue.lock().unwrap_or_else(PoisonError::into_inner);
                match queue.0.pop_front() {
                    Some(event) => event,
                    None => {
                        queue.1 = false;
                        return;
                    }
                }
            };
            if !active.load(Ordering::SeqCst) { continue; }
            match next {
                Some(failure) => listener.failed(failure),
                None => listener.closed(),
            }
        });
    }
}

impl Default for Failures {
    fn default() -> Self {
        Self { state: Mutex::new(Some(Vec::new())), next: Mutex::new(0), places: Arc::default() }
    }
}

impl std::fmt::Debug for Failures {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Failures")
    }
}

impl Failures {
    pub fn places(&self) -> &Arc<PlaceVisibility> {
        &self.places
    }

    pub fn subscribe(self: &Arc<Failures>, listener: Arc<dyn FailureListener>) -> crate::api::Subscription {
        let id = {
            let mut next = self.next.lock().unwrap_or_else(PoisonError::into_inner);
            *next += 1;
            *next
        };
        let active = Arc::new(AtomicBool::new(true));
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(listeners) = state.as_mut() {
            listeners.push(Listener { id, target: listener, active: active.clone(), mailbox: Arc::default() });
        } else {
            drop(state);
            listener.closed();
            return crate::api::Subscription::cancelling(|| {});
        }
        drop(state);
        let failures = Arc::downgrade(self);
        crate::api::Subscription::cancelling(move || {
            active.store(false, Ordering::SeqCst);
            if let Some(failures) = failures.upgrade() {
                if let Some(listeners) = failures.state.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
                    listeners.retain(|held| held.id != id);
                }
            }
        })
    }

    pub fn report(&self, failure: MediaFailure) {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(listeners) = state.as_ref() else { return };
        for held in listeners {
            held.mailbox.push(&held.target, &held.active, Some(failure.clone()));
        }
    }

    pub fn close(&self) {
        let Some(listeners) = self.state.lock().unwrap_or_else(PoisonError::into_inner).take() else { return };
        for held in listeners {
            held.mailbox.push(&held.target, &held.active, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    struct Sleepy(Duration);
    impl FailureListener for Sleepy {
        fn failed(&self, _: MediaFailure) { std::thread::sleep(self.0); }
        fn closed(&self) {}
    }

    #[derive(Default)]
    struct Log(Mutex<Vec<String>>);
    impl FailureListener for Log {
        fn failed(&self, failure: MediaFailure) { self.0.lock().unwrap().push(failure.url); }
        fn closed(&self) { self.0.lock().unwrap().push("closed".into()); }
    }

    fn failure(url: &str) -> MediaFailure {
        MediaFailure { kind: Kind::Image, url: url.into(), stage: FailureStage::Load, reason: String::new(), download: None }
    }

    #[test]
    fn inv_api_67_a_slow_failure_listener_delays_neither_the_producer_nor_the_others_and_order_holds() {
        let failures = Arc::new(Failures::default());
        let _slow = failures.subscribe(Arc::new(Sleepy(Duration::from_millis(400))));
        let log = Arc::new(Log::default());
        let _fast = failures.subscribe(log.clone());
        let started = Instant::now();
        for index in 0..5 {
            failures.report(failure(&index.to_string()));
        }
        failures.close();
        assert!(started.elapsed() < Duration::from_millis(200));
        let deadline = Instant::now() + Duration::from_secs(5);
        while log.0.lock().unwrap().len() < 6 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(*log.0.lock().unwrap(), vec!["0", "1", "2", "3", "4", "closed"]);
    }
}
