use super::buffer::Buffers;
use super::byte_store::{ByteStore, StoreWriter};
use super::config::Config;
use super::flight::{download, Flight, FlightOutcome, FlightSubscription};
use super::route::{block_key, is_remainder, ByteRange};
use crate::fetch::header_value;
use super::tasks::Tasks;
use super::window::Windows;
use crate::hls::is_manifest_url;
use super::slots::{Priority, PrioritySlots};
use crate::fetch::Fetcher;
use super::recent::Recent;
use crate::memory::{Ledger, Owner, Reservation};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;
use tokio::sync::oneshot;

const MAX_STAMPS: usize = 256;
const MAX_TOTALS: usize = 1024;
const MAX_REGISTERED: usize = 4096;
const MAX_PARKED: usize = 8;

pub(super) struct LiveGuard(Arc<AtomicUsize>);

impl LiveGuard {
    pub fn new(counter: &Arc<AtomicUsize>) -> Self {
        counter.fetch_add(1, Ordering::SeqCst);
        #[cfg(test)]
        crate::test_signal::fire();
        LiveGuard(counter.clone())
    }
}

impl Drop for LiveGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
        #[cfg(test)]
        crate::test_signal::fire();
    }
}

pub(super) struct Listener {
    pub shutdown: watch::Sender<bool>,
    pub finished: oneshot::Receiver<()>,
}

type ProbeEntry = (Arc<tokio::sync::Mutex<()>>, usize);

/// An unfinished download: a block, or with `whole` the start of an object.
pub(super) struct ParkedWriter {
    pub writer: Box<dyn StoreWriter>,
    pub written: u64,
    pub whole: Option<Representation>,
}

/// What the remainder of a whole download must still be part of.
#[derive(Debug, Clone)]
pub(super) struct Representation {
    pub total: u64,
    pub content_type: Option<String>,
    pub etag: Option<String>,
}

impl Representation {
    pub fn is_continued_by(&self, headers: &HashMap<String, String>, start: u64) -> bool {
        // A held tag is strong: a weak or another tag in the answer names other bytes.
        let same_tag = self.etag.as_deref().is_none_or(|held| header_value(headers, "etag").is_none_or(|answered| answered == held));
        same_tag && is_remainder(headers, start, self.total)
    }
}

/// A cache key belongs to `url` when it is the url itself or one of its `#` variants.
fn covers(url: &str, key: &str) -> bool {
    key == url || key.strip_prefix(url).is_some_and(|suffix| suffix.starts_with('#'))
}

pub(super) struct ProxyShared {
    pub fetcher: Arc<dyn Fetcher>,
    pub store: Arc<dyn ByteStore>,
    pub config: Config,
    pub slots: PrioritySlots,
    pub image_slots: PrioritySlots,
    pub playlist_slots: PrioritySlots,
    pub live: Arc<AtomicUsize>,
    pub flights: Mutex<HashMap<String, Arc<Flight>>>,
    pub registered_headers: Mutex<Registry>,
    pub tasks: Tasks,
    pub windows: Windows,
    pub playlist_stamps: Mutex<Recent<Instant>>,
    pub playlists: super::playlists::Playlists,
    pub totals: Mutex<Recent<u64>>,
    delivered: Mutex<Recent<u64>>,
    whole_only: Mutex<Recent<()>>,
    meta_epoch: AtomicU64,
    parked: Mutex<Recent<ParkedWriter>>,
    probe_locks: Mutex<HashMap<String, ProbeEntry>>,
    pub listener: tokio::sync::Mutex<Option<Listener>>,
    pub running: AtomicBool,
    pub stopped: AtomicBool,
    pub alive: Arc<AtomicU64>,
    pub listener_epoch: Arc<AtomicU64>,
    pub port: AtomicU16,
    pub last_port: AtomicU16,
    pub route_generation: AtomicU64,
    timeout_ms: AtomicU64,
    #[cfg(test)]
    pub rebind_hold: watch::Sender<bool>,
    #[cfg(test)]
    pub rebind_entered: AtomicBool,
    #[cfg(test)]
    pub accept_failures: watch::Sender<bool>,
    #[cfg(test)]
    pub fail_bind: AtomicBool,
    #[cfg(test)]
    pub accept_budget: AtomicUsize,
    #[cfg(test)]
    pub accept_errors: AtomicUsize,
    #[cfg(test)]
    pub accept_error_limit: AtomicUsize,
}

pub(super) const MAX_INHERITED: usize = MAX_REGISTERED * 16;

type Headers = Arc<HashMap<String, String>>;

/// The references one playlist passed its headers to.
struct Inherited {
    headers: Headers,
    urls: Vec<Arc<str>>,
    _held: Reservation,
}

pub(super) fn group_bytes(urls: &[String], headers: &HashMap<String, String>) -> u64 {
    let per_url = std::mem::size_of::<Arc<str>>() + std::mem::size_of::<(Arc<str>, Headers)>() + 2 * std::mem::size_of::<usize>();
    let urls: usize = urls.iter().map(|url| url.len() + per_url).sum();
    let headers: usize = headers.iter().map(|(name, value)| name.len() + value.len() + std::mem::size_of::<(String, String)>()).sum();
    (urls + headers + std::mem::size_of::<Inherited>()) as u64
}

/// Explicit headers (`register_headers`) and headers inherited through playlist references.
/// An explicit entry wins. Inherited entries leave a whole playlist at a time.
pub(super) struct Registry {
    explicit: Recent<Headers>,
    groups: Recent<Inherited>,
    index: HashMap<Arc<str>, Headers>,
    inherited_total: usize,
    #[cfg(test)]
    keep_calls: std::cell::Cell<usize>,
}

pub(super) struct ProbeLock<'a> {
    shared: &'a ProxyShared,
    key: &'a str,
    pub lock: Arc<tokio::sync::Mutex<()>>,
}

impl Drop for ProbeLock<'_> {
    fn drop(&mut self) {
        let mut locks = locked(&self.shared.probe_locks);
        if let Some((_, users)) = locks.get_mut(self.key) {
            *users -= 1;
            if *users == 0 {
                locks.remove(self.key);
            }
        }
    }
}

impl Registry {
    fn new() -> Self {
        Registry {
            explicit: Recent::new(MAX_REGISTERED),
            groups: Recent::new(usize::MAX),
            index: HashMap::new(),
            inherited_total: 0,
            #[cfg(test)]
            keep_calls: std::cell::Cell::new(0),
        }
    }

    #[cfg(test)]
    pub fn keep_calls(&self) -> usize {
        self.keep_calls.get()
    }

    #[cfg(test)]
    pub fn inherited_len(&self) -> usize {
        self.index.len()
    }

    fn get(&mut self, url: &str) -> Option<Headers> {
        match self.explicit.get(url) {
            Some(headers) => Some(headers.clone()),
            None => self.index.get(url).cloned(),
        }
    }

    fn insert_explicit(&mut self, url: &str, headers: &HashMap<String, String>, planned: impl Fn(&str) -> bool) {
        #[cfg(test)]
        let calls = &self.keep_calls;
        self.explicit.insert(url, Arc::new(headers.clone()), |url, _| {
            #[cfg(test)]
            calls.set(calls.get() + 1);
            planned(url)
        });
    }

    fn insert_inherited(&mut self, ledger: &Ledger, urls: &[String], headers: &HashMap<String, String>) {
        if urls.is_empty() {
            return;
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        urls.hash(&mut hasher);
        let key = hasher.finish().to_string();
        if let Some(old) = self.groups.remove(&key) {
            self.drop_group(old);
        }
        let bytes = group_bytes(urls, headers);
        let held = loop {
            match ledger.reserve(Owner::ProxyBuffer, bytes) {
                Ok(held) => break held,
                Err(_) => match self.groups.pop_oldest() {
                    Some((_, oldest)) => self.drop_group(oldest),
                    None => {
                        crate::trace!("proxy", "headers refused {bytes}");
                        return;
                    }
                },
            }
        };
        let headers = Arc::new(headers.clone());
        let urls: Vec<Arc<str>> = urls.iter().map(|url| Arc::from(url.as_str())).collect();
        for url in &urls {
            self.index.insert(url.clone(), headers.clone());
        }
        self.inherited_total += urls.len();
        self.groups.insert(&key, Inherited { headers, urls, _held: held }, |_, _| false);
        while self.inherited_total > MAX_INHERITED {
            let Some((_, oldest)) = self.groups.pop_oldest() else { break };
            self.drop_group(oldest);
        }
    }

    fn drop_group(&mut self, group: Inherited) {
        Self::unindex(&mut self.index, &mut self.inherited_total, &group);
    }

    fn unindex(index: &mut HashMap<Arc<str>, Headers>, total: &mut usize, group: &Inherited) {
        *total -= group.urls.len();
        for url in &group.urls {
            if index.get(&**url).is_some_and(|current| Arc::ptr_eq(current, &group.headers)) {
                index.remove(&**url);
            }
        }
    }

    /// Drops every inherited group whose first url has no window plan.
    fn shed(&mut self, planned: impl Fn(&str) -> bool) {
        let (index, total) = (&mut self.index, &mut self.inherited_total);
        self.groups.retain(|_, group| {
            let keep = group.urls.first().is_some_and(|url| planned(url));
            if !keep {
                Self::unindex(index, total, group);
            }
            keep
        });
    }

    #[cfg(test)]
    pub fn inherited_bytes(&mut self) -> u64 {
        let mut total = 0;
        self.groups.retain(|_, group| {
            total += group._held.bytes();
            true
        });
        total
    }

    #[cfg(test)]
    pub fn inherited_groups(&self) -> usize {
        self.groups.len()
    }
}

#[cfg(test)]
impl ProxyShared {
    pub fn registered_headers_of(&self, url: &str) -> Option<HashMap<String, String>> {
        locked(&self.registered_headers).get(url).map(|headers| (*headers).clone())
    }

    pub fn unregister_headers(&self, url: &str) {
        let mut registry = locked(&self.registered_headers);
        registry.explicit.remove(url);
        registry.index.remove(url);
    }
}

pub(super) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ProxyShared {
    pub fn new(config: Config, fetcher: Arc<dyn Fetcher>, store: Arc<dyn ByteStore>, tasks: Tasks) -> Self {
        let timeout_ms = AtomicU64::new(config.policy.timeout.as_millis() as u64);
        let chunks_ahead = config.chunks_ahead;
        ProxyShared {
            slots: PrioritySlots::new(config.max_concurrent, config.playback_reserved, config.max_waiting),
            image_slots: PrioritySlots::new(config.max_concurrent, config.playback_reserved, config.max_waiting),
            playlist_slots: PrioritySlots::new(config.max_playlist_concurrent, config.playback_reserved, config.max_waiting),
            fetcher,
            store,
            config,
            live: Arc::new(AtomicUsize::new(0)),
            flights: Mutex::new(HashMap::new()),
            registered_headers: Mutex::new(Registry::new()),
            tasks,
            windows: Windows::new(chunks_ahead),
            playlist_stamps: Mutex::new(Recent::new(MAX_STAMPS)),
            playlists: super::playlists::Playlists::default(),
            totals: Mutex::new(Recent::new(MAX_TOTALS)),
            delivered: Mutex::new(Recent::new(MAX_TOTALS)),
            whole_only: Mutex::new(Recent::new(MAX_TOTALS)),
            meta_epoch: AtomicU64::new(0),
            parked: Mutex::new(Recent::new(MAX_PARKED)),
            probe_locks: Mutex::new(HashMap::new()),
            listener: tokio::sync::Mutex::new(None),
            running: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            alive: Arc::new(AtomicU64::new(0)),
            listener_epoch: Arc::new(AtomicU64::new(0)),
            port: AtomicU16::new(0),
            last_port: AtomicU16::new(0),
            route_generation: AtomicU64::new(0),
            timeout_ms,
            #[cfg(test)]
            rebind_hold: watch::channel(false).0,
            #[cfg(test)]
            rebind_entered: AtomicBool::new(false),
            #[cfg(test)]
            accept_failures: watch::channel(false).0,
            #[cfg(test)]
            fail_bind: AtomicBool::new(false),
            #[cfg(test)]
            accept_budget: AtomicUsize::new(0),
            #[cfg(test)]
            accept_errors: AtomicUsize::new(0),
            #[cfg(test)]
            accept_error_limit: AtomicUsize::new(8),
        }
    }

    pub fn permits_for(&self, priority: Priority, url: &str) -> &PrioritySlots {
        if priority.is_image() {
            &self.image_slots
        } else if is_manifest_url(url) {
            &self.playlist_slots
        } else {
            &self.slots
        }
    }

    pub fn timeout(&self) -> Duration {
        Duration::from_millis(self.timeout_ms.load(Ordering::SeqCst))
    }

    pub fn set_timeout(&self, timeout: Duration) {
        self.timeout_ms.store(timeout.as_millis() as u64, Ordering::SeqCst);
    }

    pub fn buffers(&self) -> Buffers {
        Buffers::new(&self.config, self.timeout())
    }

    pub fn register_headers(&self, url: &str, headers: &HashMap<String, String>) {
        locked(&self.registered_headers).insert_explicit(url, headers, |url| self.windows.is_planned(url));
    }

    pub fn inherit_headers(&self, urls: &[String], headers: &HashMap<String, String>) {
        locked(&self.registered_headers).insert_inherited(&self.config.ledger, urls, headers);
    }

    pub fn shed_inherited(&self) {
        locked(&self.registered_headers).shed(|url| self.windows.is_planned(url));
    }

    pub fn upstream_headers(&self, url: &str, incoming: &HashMap<String, String>) -> HashMap<String, String> {
        let mut merged = locked(&self.registered_headers).get(url).map(|headers| (*headers).clone()).unwrap_or_default();
        for (name, value) in incoming {
            merged.retain(|existing, _| !existing.eq_ignore_ascii_case(name));
            merged.insert(name.clone(), value.clone());
        }
        let mut forwarded = self.config.policy.forward(&merged);
        forwarded.retain(|name, _| !name.eq_ignore_ascii_case("range") && !name.eq_ignore_ascii_case("accept-encoding"));
        // Byte ranges and playlist parsing require uncompressed origin bytes.
        forwarded.insert("Accept-Encoding".to_string(), "identity".to_string());
        forwarded
    }

    pub fn key(&self, url: &str, headers: &HashMap<String, String>) -> String {
        self.config.key_rule.key(url, headers)
    }

    pub fn existing_flight(&self, url: &str, headers: &HashMap<String, String>) -> Option<FlightSubscription> {
        locked(&self.flights).get(&self.key(url, headers)).filter(|flight| !flight.is_retired()).map(|flight| {
            flight.promote();
            flight.subscribe()
        })
    }

    pub fn get_or_start(self: &Arc<Self>, url: &str, headers: HashMap<String, String>, priority: Priority) -> FlightSubscription {
        let key = self.key(url, &headers);
        self.start_flight(url, key.clone(), key, None, headers, priority)
    }

    pub fn get_or_start_block(
        self: &Arc<Self>,
        url: &str,
        block: u64,
        total: Option<u64>,
        headers: HashMap<String, String>,
        priority: Priority,
    ) -> FlightSubscription {
        let size = self.config.chunk_size;
        let start = block * size;
        let end = total.map_or(start + size, |total| (start + size).min(total)) - 1;
        let base = self.key(url, &headers);
        self.start_flight(url, block_key(&base, block), base, Some((start, end)), headers, priority)
    }

    fn start_flight(
        self: &Arc<Self>,
        url: &str,
        key: String,
        base_key: String,
        range: Option<(u64, u64)>,
        headers: HashMap<String, String>,
        priority: Priority,
    ) -> FlightSubscription {
        let (flight, subscription, created) = {
            let mut flights = locked(&self.flights);
            match flights.get(&key).filter(|flight| !flight.is_retired()) {
                Some(existing) => {
                    if !priority.is_prefetch() {
                        existing.promote();
                    }
                    (existing.clone(), existing.subscribe(), false)
                }
                None => {
                    let flight = Flight::new(url, &key, &base_key, range, priority, self.epoch());
                    flights.insert(key.clone(), flight.clone());
                    #[cfg(test)]
                    crate::test_signal::fire();
                    let subscription = flight.subscribe();
                    (flight, subscription, true)
                }
            }
        };
        if created {
            let guard = LiveGuard::new(&self.live);
            let inner = self.clone();
            self.tasks.spawn(async move {
                let _guard = guard;
                inner.run_flight(flight, headers, priority).await;
            });
        }
        subscription
    }

    async fn run_flight(&self, flight: Arc<Flight>, headers: HashMap<String, String>, priority: Priority) {
        crate::trace!("flight", "start {} range={:?} {priority:?}", crate::trace::tail(&flight.url), flight.range);
        let started = std::time::Instant::now();
        let outcome = download(self, &flight, headers, priority).await;
        crate::trace!("flight", "end {} range={:?} {outcome:?} bytes={} {priority:?} after={}ms", crate::trace::tail(&flight.url), flight.range, flight.written(), started.elapsed().as_millis());
        {
            let mut flights = locked(&self.flights);
            if flights.get(&flight.key).is_some_and(|current| Arc::ptr_eq(current, &flight)) {
                flights.remove(&flight.key);
                #[cfg(test)]
                crate::test_signal::fire();
            }
        }
        if matches!(outcome, FlightOutcome::Complete) && is_manifest_url(&flight.url) {
            self.stamp_playlist(&flight.key);
        }
        if let Some(failure) = flight.failure(&outcome) {
            self.config.failures.report(failure);
        }
        flight.finish(outcome);
    }

    pub fn stamp_playlist(&self, key: &str) {
        locked(&self.playlist_stamps).insert(key, Instant::now(), |_, _| false);
    }

    pub fn playlist_is_fresh(&self, key: &str) -> bool {
        locked(&self.playlist_stamps).get(key).is_some_and(|stamped| stamped.elapsed() <= self.config.playlist_ttl)
    }

    pub fn forget_playlist(&self, key: &str) {
        locked(&self.playlist_stamps).remove(key);
        self.playlists.forget(Some(key));
    }

    pub fn epoch(&self) -> u64 {
        self.meta_epoch.load(Ordering::SeqCst)
    }

    /// Stores the total only when no invalidation ran since `epoch` was read.
    pub fn remember_total(&self, key: &str, total: u64, epoch: u64) {
        let mut totals = locked(&self.totals);
        if self.epoch() == epoch {
            totals.insert(key, total, |_, _| false);
        }
    }

    /// Drops the cached object lengths and whole-file flags of `url` (all when `None`) and retires every write begun before.
    pub fn forget_metadata(&self, url: Option<&str>) {
        self.meta_epoch.fetch_add(1, Ordering::SeqCst);
        let mut totals = locked(&self.totals);
        let mut whole_only = locked(&self.whole_only);
        match url {
            None => {
                totals.clear();
                whole_only.clear();
            }
            Some(url) => {
                totals.retain(|key, _| !covers(url, key));
                whole_only.retain(|key, _| !covers(url, key));
            }
        }
    }

    /// Refuses the writer of a replaced flight, of one begun before an invalidation and of a stopped proxy.
    pub fn park(&self, flight: &Arc<Flight>, writer: ParkedWriter) {
        let flights = locked(&self.flights);
        let mut parked = locked(&self.parked);
        let current = flights.get(&flight.key).is_some_and(|current| Arc::ptr_eq(current, flight));
        if current && self.epoch() == flight.epoch && !self.stopped.load(Ordering::SeqCst) {
            parked.insert(&flight.key, writer, |_, _| false);
        }
    }

    pub fn parked_whole(&self, key: &str) -> Option<(u64, Representation)> {
        locked(&self.parked).get(key).and_then(|parked| parked.whole.clone().map(|whole| (parked.written, whole)))
    }

    /// An open-ended range that starts inside a kept whole download.
    pub fn continues_parked(&self, key: &str, range: Option<ByteRange>) -> bool {
        let Some(ByteRange::From { start: start @ 1.., end: None }) = range else { return false };
        self.parked_whole(key).is_some_and(|(written, _)| start <= written)
    }

    pub fn parked_len(&self, key: &str) -> u64 {
        locked(&self.parked).get(key).map_or(0, |parked| parked.written)
    }

    pub fn take_parked(&self, key: &str) -> Option<ParkedWriter> {
        locked(&self.parked).remove(key)
    }

    pub fn forget_parked(&self, url: Option<&str>) {
        let dropped: Vec<ParkedWriter> = {
            let mut parked = locked(&self.parked);
            let keys: Vec<String> = parked.keys().filter(|key| url.is_none_or(|url| covers(url, key))).cloned().collect();
            keys.iter().filter_map(|key| parked.remove(key)).collect()
        };
        drop(dropped);
    }

    pub fn mark_ignores_range(&self, key: &str, epoch: u64) {
        let mut whole_only = locked(&self.whole_only);
        if self.epoch() == epoch {
            whole_only.insert(key, (), |_, _| false);
        }
    }

    pub fn ignores_range(&self, key: &str) -> bool {
        locked(&self.whole_only).get(key).is_some()
    }

    pub fn probe_lock<'a>(&'a self, key: &'a str) -> ProbeLock<'a> {
        let mut locks = locked(&self.probe_locks);
        let (lock, users) = locks.entry(key.to_string()).or_default();
        *users += 1;
        ProbeLock { shared: self, key, lock: lock.clone() }
    }

    #[cfg(test)]
    pub fn probe_count(&self) -> usize {
        locked(&self.probe_locks).len()
    }

    pub fn add_delivered(&self, root: &str, bytes: u64) {
        let mut delivered = locked(&self.delivered);
        let total = delivered.get(root).copied().unwrap_or(0).saturating_add(bytes);
        delivered.insert(root, total, |_, _| false);
    }

    pub fn delivered(&self, root: &str) -> u64 {
        locked(&self.delivered).get(root).copied().unwrap_or(0)
    }

    pub fn known_total(&self, key: &str) -> Option<u64> {
        locked(&self.totals).get(key).copied()
    }

    pub fn cancel_all_flights(&self) {
        for flight in locked(&self.flights).values() {
            flight.force_cancel();
        }
    }

    pub fn retire_if_abandoned(&self, flight: &Arc<Flight>) -> bool {
        let _flights = locked(&self.flights);
        if !flight.is_abandoned() {
            return false;
        }
        flight.retire();
        #[cfg(test)]
        crate::test_signal::fire();
        true
    }

    pub fn is_downloading(&self, key: &str) -> bool {
        locked(&self.flights).get(key).is_some_and(|flight| !flight.is_retired())
    }
}
