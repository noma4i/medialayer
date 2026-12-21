use super::runner::Prefetcher;
use super::gate::Gate;
use super::ledger::PrefetchLedger;
use super::load_source::is_hls;
use super::loader::Loader;
use crate::proxy::Attempt;
use super::settled::Settled;
use super::source::{Source, SourceKind};
use super::window::{PageWindow, PrefetchJob, PrefetchWindow};
use crate::cache::Clock;
use crate::limits::{LeadingChunks, Limits, MIB};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::{broadcast, watch, Notify};

pub(super) const EVENT_CAPACITY: usize = 256;
pub(super) const WHOLE_MEDIA_PARALLEL: usize = 1;
pub(super) const WHOLE_IMAGE_PARALLEL: usize = 2;
pub(super) const WINDOW_OWNER: u64 = 0;

pub(super) struct WholeHold {
    pub(super) source: Source,
    pub(super) owners: HashSet<u64>,
    /// Queued, suspended or running: the hold takes one place of the whole queue. A failed hold is kept without it.
    pub(super) pending: bool,
    /// The origin refused the last load for good: only a declaration or a retry asks again, a restart does not.
    pub(super) rejected: bool,
    /// A place shows the source: the entry limit does not refuse it.
    pub(super) shown: bool,
    pub(super) traced: bool,
    /// The current try of an image a place has shown, shared with the load of that place.
    pub(super) attempt: Option<Arc<Attempt>>,
}

impl WholeHold {
    pub(super) fn is_shown_image(&self) -> bool {
        self.shown && self.source.kind == SourceKind::Image
    }

    pub(super) fn renew_attempt(&mut self) {
        self.attempt = self.is_shown_image().then(|| Arc::new(Attempt::new()));
    }
}

pub(super) struct Job {
    pub(super) id: u64,
    pub(super) url: String,
    pub(super) cancel: Arc<Notify>,
    pub(super) active: Arc<AtomicBool>,
    pub(super) goal: watch::Sender<usize>,
    pub(super) distance: Arc<AtomicUsize>,
    pub(super) whole: bool,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum WindowKey {
    Stage,
    Image(String),
}

/// One source of the last declaration of a window.
pub(super) struct WindowSource {
    pub(super) source: Source,
    /// The origin refused it for good: only a declaration or a retry asks again, a restart does not.
    pub(super) rejected: bool,
}

pub(super) struct PrefetchState {
    pub(super) ledger: PrefetchLedger,
    pub(super) windows: HashMap<WindowKey, Vec<PrefetchJob>>,
    pub(super) last: HashMap<WindowKey, (Vec<PrefetchJob>, HashMap<String, WindowSource>)>,
    pub(super) running: HashMap<String, Job>,
    pub(super) wholes: HashMap<String, WholeHold>,
    /// The number of holds in `wholes` with `pending`; changed only by the methods below.
    pub(super) pending_wholes: usize,
    pub(super) next_id: u64,
    pub(super) busy: bool,
    pub(super) suspended: bool,
}

impl PrefetchState {
    pub(super) fn owns(&self, key: &str, id: u64) -> bool {
        self.running.get(key).is_some_and(|job| job.id == id)
    }

    pub(super) fn cancel_job(&mut self, key: &str) {
        let Some(job) = self.running.remove(key) else { return };
        self.ledger.cancel(key, job.active.load(Ordering::SeqCst));
        job.cancel.notify_one();
    }

    pub(super) fn finish_job(&mut self, key: &str, id: u64) {
        if self.running.get(key).is_some_and(|job| job.id == id) {
            self.running.remove(key);
        }
    }

    /// False when the hold needs a place of the whole queue and none is free. A key without a hold asks for a new place.
    pub(super) fn has_whole_room(&self, key: &str, shown: bool, limit: usize) -> bool {
        shown || self.wholes.get(key).is_some_and(|held| held.pending || held.shown) || self.pending_wholes < limit
    }

    pub(super) fn set_whole_pending(&mut self, key: &str, pending: bool) {
        let Some(held) = self.wholes.get_mut(key) else { return };
        if held.pending == pending {
            return;
        }
        held.pending = pending;
        if pending {
            self.pending_wholes += 1;
        } else {
            self.pending_wholes -= 1;
        }
    }

    pub(super) fn drop_whole(&mut self, key: &str) {
        self.set_whole_pending(key, false);
        self.wholes.remove(key);
    }

    pub(super) fn set_rejected(&mut self, key: &str, rejected: bool) {
        for (_, declared) in self.last.values_mut() {
            if let Some(declared) = declared.get_mut(key) {
                declared.rejected = rejected;
            }
        }
    }

    pub(super) fn is_wanted(&self, key: &str) -> bool {
        self.windows.values().any(|jobs| jobs.iter().any(|job| job.key == key))
    }
}

#[derive(Clone)]
pub(super) struct Tuning {
    pub(super) window: PrefetchWindow,
    pub(super) leading: LeadingChunks,
    pub(super) budget: u64,
    pub(super) timeout: Duration,
    pub(super) max_entries: usize,
}

impl Tuning {
    pub(super) fn from_limits(limits: &Limits) -> Tuning {
        Tuning {
            window: PrefetchWindow { from: limits.prefetch_from as usize, to: limits.prefetch_to as usize },
            leading: limits.leading_chunks,
            budget: u64::from(limits.prefetch_budget_mib) * MIB,
            timeout: Duration::from_secs(limits.timeout_seconds.into()),
            max_entries: limits.dedupe_max_entries as usize,
        }
    }

    pub(super) fn target(&self, source: &Source, distance: usize) -> usize {
        if is_hls(source) {
            self.leading.for_distance(distance)
        } else {
            1
        }
    }
}

pub(super) struct Shared {
    pub(super) failures: Mutex<Arc<crate::failures::Failures>>,
    pub(super) loader: Arc<dyn Loader>,
    pub(super) tuning: Mutex<Tuning>,
    pub(super) image_windows: Mutex<HashMap<String, PageWindow>>,
    pub(super) gate: Arc<Gate>,
    pub(super) whole_gates: [Arc<Gate>; 2],
    pub(super) clock: Arc<dyn Clock>,
    pub(super) state: Mutex<PrefetchState>,
    pub(super) live: AtomicUsize,
    pub(super) events: broadcast::Sender<Settled>,
    /// The same outcomes with the cache identity in `url`, for readiness under namespace headers.
    pub(super) keyed_events: OnceLock<broadcast::Sender<Settled>>,
    #[cfg(test)]
    pub(super) finished: tokio::sync::watch::Sender<usize>,
    pub(super) handle: Handle,
}

impl Shared {
    pub(super) fn state(&self) -> MutexGuard<'_, PrefetchState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn tuning(&self) -> Tuning {
        self.tuning.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// `key` is the cache identity when it may differ from the url.
    pub(super) fn send_settled(&self, key: Option<String>, settled: Settled) {
        if let Some(keyed) = self.keyed_events.get() {
            let _ = keyed.send(Settled { url: key.unwrap_or_else(|| settled.url.clone()), outcome: settled.outcome.clone() });
        }
        let _ = self.events.send(settled);
    }
}

pub(super) struct LiveTask(pub(super) Arc<Shared>);

impl LiveTask {
    pub(super) fn new(shared: &Arc<Shared>) -> LiveTask {
        shared.live.fetch_add(1, Ordering::SeqCst);
        #[cfg(test)]
        crate::test_signal::fire();
        LiveTask(shared.clone())
    }
}

impl Drop for LiveTask {
    fn drop(&mut self) {
        self.0.live.fetch_sub(1, Ordering::SeqCst);
        #[cfg(test)]
        crate::test_signal::fire();
    }
}

pub(super) struct PrefetchOwner(pub(super) Arc<Shared>);

impl Drop for PrefetchOwner {
    fn drop(&mut self) {
        Prefetcher::cancel_everything(&self.0);
    }
}

pub(super) struct StartJob {
    pub(super) key: String,
    pub(super) source: Source,
    pub(super) distance: usize,
    pub(super) entering: bool,
}

pub(super) struct Run {
    pub(super) key: String,
    pub(super) source: Source,
    pub(super) id: u64,
    pub(super) cancel: Arc<Notify>,
    pub(super) active: Arc<AtomicBool>,
    pub(super) distance: Arc<AtomicUsize>,
    pub(super) goal: watch::Receiver<usize>,
    pub(super) tuning: Tuning,
    pub(super) whole: bool,
}
