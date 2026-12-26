use super::inner::{ParkedWriter, ProxyShared, Representation};
use super::ProxyError;
use super::route::{answered_length, content_range_total, strong_etag};
use crate::hls::is_manifest_url;
use super::slots::Priority;
use crate::fetch::{header_value, BodyStream, FetchError, Request};
use super::buffer::Buffers;
use super::byte_store::{Meta, Refusal, StoreWriter};
use super::slots::QueueFull;
use bytes::Bytes;
use futures_util::StreamExt;
use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::{watch, Notify};

const REJECTION_BODY_LIMIT: usize = 64 * 1024;

#[derive(Debug)]
pub(super) struct Head {
    pub total: Option<u64>,
    pub content_type: Option<String>,
}

#[derive(Debug)]
pub(super) struct Rejection {
    pub status: u16,
    pub content_type: Option<String>,
    pub body: Bytes,
}

pub(super) struct Handoff {
    slot: Arc<Mutex<Option<crate::fetch::Response>>>,
    _expiry: crate::api::guard::AbortOnDrop,
}

impl Handoff {
    fn new(response: crate::fetch::Response, idle: Duration) -> Arc<Handoff> {
        let slot = Arc::new(Mutex::new(Some(response)));
        let held = slot.clone();
        let expiry = tokio::spawn(async move {
            tokio::time::sleep(idle).await;
            let expired = held.lock().unwrap_or_else(PoisonError::into_inner).take();
            drop(expired);
        });
        Arc::new(Handoff { slot, _expiry: crate::api::guard::AbortOnDrop::new(expiry) })
    }

    pub fn take(&self) -> Option<crate::fetch::Response> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

impl std::fmt::Debug for Handoff {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Handoff")
    }
}

/// The store call that refused a download.
#[derive(Debug, Clone, Copy)]
pub(super) enum Phase {
    Begin,
    Append,
    Commit,
}

fn store_reason(phase: Phase, refusal: Refusal) -> String {
    let phase = match phase {
        Phase::Begin => "begin",
        Phase::Append => "append",
        Phase::Commit => "commit",
    };
    match refusal {
        Refusal::Refused => format!("cache {phase} refused"),
        Refusal::Purged => format!("cache {phase} purged"),
        Refusal::Budget => format!("cache {phase} budget"),
        Refusal::Io(None) => format!("cache {phase} io"),
        Refusal::Io(Some(errno)) => format!("cache {phase} io errno {errno}"),
    }
}

#[derive(Debug, Clone)]
pub(super) enum FlightOutcome {
    Running,
    Complete,
    Rejected(Arc<Rejection>),
    Unstorable(Option<Arc<Handoff>>, Phase, Refusal),
    QueueFull,
    Busy(crate::failures::DownloadCapacity),
    Failed(String),
    Cancelled,
    StoredWhole,
}

#[derive(Debug, Clone)]
pub(super) struct FlightProgress {
    pub head: Option<Arc<Head>>,
    pub written: u64,
    pub outcome: FlightOutcome,
}

impl FlightProgress {
    pub fn is_running(&self) -> bool {
        matches!(self.outcome, FlightOutcome::Running)
    }
}

pub(super) struct Flight {
    pub url: String,
    pub key: String,
    pub base_key: String,
    pub range: Option<(u64, u64)>,
    pub epoch: u64,
    progress: watch::Sender<FlightProgress>,
    subscribers: Arc<AtomicUsize>,
    cancel: Notify,
    forced: AtomicBool,
    /// Set under the flight table lock: a retired flight takes no new client and yields its place.
    retired: AtomicBool,
    promoted: AtomicBool,
    promote: Notify,
}

impl Flight {
    pub fn new(url: &str, key: &str, base_key: &str, range: Option<(u64, u64)>, priority: Priority, epoch: u64) -> Arc<Flight> {
        let (progress, _) = watch::channel(FlightProgress { head: None, written: 0, outcome: FlightOutcome::Running });
        Arc::new(Flight {
            url: url.to_string(),
            key: key.to_string(),
            base_key: base_key.to_string(),
            range,
            epoch,
            progress,
            subscribers: Arc::new(AtomicUsize::new(0)),
            cancel: Notify::new(),
            forced: AtomicBool::new(false),
            retired: AtomicBool::new(false),
            promoted: AtomicBool::new(!priority.is_prefetch()),
            promote: Notify::new(),
        })
    }

    pub fn written(&self) -> u64 {
        self.progress.borrow().written
    }

    pub fn failure(&self, outcome: &FlightOutcome) -> Option<crate::failures::MediaFailure> {
        use crate::failures::{FailureStage, MediaFailure};
        let (stage, reason, download) = match outcome {
            FlightOutcome::Failed(message) => (FailureStage::Load, message.clone(), None),
            FlightOutcome::Rejected(rejection) => (FailureStage::Load, format!("origin answered status {}", rejection.status), None),
            FlightOutcome::Busy(_) if !self.promoted.load(Ordering::SeqCst) => return None,
            FlightOutcome::Busy(capacity) => (FailureStage::Load, super::BUSY_REASON.to_string(), Some(capacity.clone())),
            FlightOutcome::Unstorable(_, phase, refusal) => (FailureStage::Store, store_reason(*phase, *refusal), None),
            _ => return None,
        };
        let content_type = self.progress.borrow().head.as_ref().and_then(|head| head.content_type.clone());
        let kind = crate::cache::classify_kind(&self.url, &Meta { content_type, total_length: None }).into();
        Some(MediaFailure { kind, url: self.url.clone(), stage, reason, download })
    }

    pub fn promote(&self) {
        if !self.promoted.swap(true, Ordering::SeqCst) {
            self.promote.notify_one();
        }
    }

    pub fn subscribe(self: &Arc<Flight>) -> FlightSubscription {
        self.subscribers.fetch_add(1, Ordering::SeqCst);
        FlightSubscription { flight: self.clone(), receiver: self.progress.subscribe(), lingering: false }
    }

    pub fn cancel(&self) {
        self.cancel.notify_one();
    }

    pub fn force_cancel(&self) {
        self.forced.store(true, Ordering::SeqCst);
        self.cancel.notify_one();
    }

    pub fn retire(&self) {
        self.retired.store(true, Ordering::SeqCst);
    }

    pub fn is_retired(&self) -> bool {
        self.retired.load(Ordering::SeqCst)
    }

    pub fn is_abandoned(&self) -> bool {
        self.forced.load(Ordering::SeqCst) || self.subscribers.load(Ordering::SeqCst) == 0
    }

    pub fn finish(&self, outcome: FlightOutcome) {
        self.progress.send_modify(|progress| progress.outcome = outcome);
    }

    fn publish_head(&self, head: Head) {
        self.progress.send_modify(|progress| progress.head = Some(Arc::new(head)));
    }

    fn publish_progress(&self, head: Option<Head>, written: u64) {
        self.progress.send_modify(|progress| {
            if let Some(head) = head {
                progress.head = Some(Arc::new(head));
            }
            progress.written = written;
        });
    }

    fn publish_written(&self, written: u64) {
        self.progress.send_modify(|progress| progress.written = written);
    }
}

/// What a try holds: the flight until its result is typed, then only a failure.
enum Held {
    Running(Arc<Flight>),
    Failed { key: String, epoch: u64, error: ProxyError },
}

/// One try of a shown image: its place and its whole load take the answer of the same flight.
pub struct Attempt {
    held: Mutex<Option<Held>>,
    settled: AtomicBool,
}

impl Attempt {
    pub(crate) fn new() -> Attempt {
        Attempt { held: Mutex::new(None), settled: AtomicBool::new(false) }
    }

    #[cfg(test)]
    pub(super) fn retained_body(&self) -> usize {
        match self.held.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
            Some(Held::Running(flight)) => match &flight.progress.borrow().outcome {
                FlightOutcome::Rejected(rejection) => rejection.body.len(),
                _ => 0,
            },
            _ => 0,
        }
    }

    /// The whole load of this try ended in a failure: a restart does not repeat it.
    pub(crate) fn settle(&self) {
        self.settled.store(true, Ordering::SeqCst);
    }

    pub(crate) fn is_settled(&self) -> bool {
        self.settled.load(Ordering::SeqCst)
    }

    /// Answers a load of `key` with the failure of this try or with its flight, else with the one `start` gives.
    /// A cancelled flight answers nothing, and a successful one is answered by the store.
    pub(super) fn join(&self, key: &str, epoch: u64, priority: Priority, start: impl FnOnce() -> FlightSubscription) -> Result<FlightSubscription, ProxyError> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        match held.as_ref() {
            Some(Held::Failed { key: failed, epoch: at, error }) if failed == key && *at == epoch => return Err(error.clone()),
            Some(Held::Running(flight)) if flight.key == key && flight.epoch == epoch && !flight.is_retired()
                && !matches!(flight.progress.borrow().outcome, FlightOutcome::Cancelled | FlightOutcome::Complete | FlightOutcome::StoredWhole) =>
            {
                if !priority.is_prefetch() {
                    flight.promote();
                }
                return Ok(flight.subscribe());
            }
            _ => {}
        }
        let subscription = start();
        *held = Some(Held::Running(subscription.flight.clone()));
        Ok(subscription)
    }

    /// Lets the flight of a finished load go, keeping its failure. A newer flight of this try stays.
    pub(super) fn conclude(&self, subscription: &FlightSubscription, failure: Option<&ProxyError>) {
        let flight = &subscription.flight;
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if matches!(held.as_ref(), Some(Held::Running(running)) if Arc::ptr_eq(running, flight)) {
            *held = failure.map(|error| Held::Failed { key: flight.key.clone(), epoch: flight.epoch, error: error.clone() });
        }
    }
}

pub(super) struct FlightSubscription {
    flight: Arc<Flight>,
    receiver: watch::Receiver<FlightProgress>,
    lingering: bool,
}

impl FlightSubscription {
    pub fn linger(&mut self) {
        self.lingering = true;
    }

    pub fn snapshot(&mut self) -> FlightProgress {
        self.receiver.borrow_and_update().clone()
    }

    pub async fn changed(&mut self) -> bool {
        self.receiver.changed().await.is_ok()
    }

    pub async fn wait_started(&mut self) -> FlightProgress {
        self.wait(|progress| progress.head.is_some() || !progress.is_running()).await
    }

    pub async fn wait_finished(&mut self, progress: Option<&Notify>) -> FlightProgress {
        let mut written = 0;
        loop {
            let current = self.snapshot();
            if current.written > written {
                written = current.written;
                if let Some(progress) = progress { progress.notify_one(); }
            }
            if !current.is_running() || !self.changed().await {
                return current;
            }
        }
    }

    async fn wait(&mut self, ready: impl FnMut(&FlightProgress) -> bool) -> FlightProgress {
        match self.receiver.wait_for(ready).await {
            Ok(progress) => progress.clone(),
            Err(_) => FlightProgress { head: None, written: 0, outcome: FlightOutcome::Failed("download vanished".to_string()) },
        }
    }
}

impl Drop for FlightSubscription {
    fn drop(&mut self) {
        let last = self.flight.subscribers.fetch_sub(1, Ordering::SeqCst) == 1;
        if last && !self.lingering && self.receiver.borrow().is_running() {
            self.flight.cancel();
        }
    }
}

pub(super) async fn collect_limited(body: BodyStream, limit: usize, idle: Duration, buffers: &Buffers) -> Option<Vec<u8>> {
    collect_checked(body, limit, idle, buffers).await.ok()
}

/// Why a body was not collected.
pub(super) enum Uncollected {
    OverLimit,
    Incomplete,
}

pub(super) async fn collect_checked(mut body: BodyStream, limit: usize, idle: Duration, buffers: &Buffers) -> Result<Vec<u8>, Uncollected> {
    let _held = buffers.reserve_exact(limit).await.map_err(|_| Uncollected::Incomplete)?;
    let mut collected = Vec::new();
    loop {
        match tokio::time::timeout(idle, body.next()).await {
            Ok(Some(Ok(chunk))) => {
                if chunk.len() > limit - collected.len() {
                    return Err(Uncollected::OverLimit);
                }
                if chunk.len() > collected.capacity() - collected.len() {
                    let grown = (collected.capacity() * 2).max(collected.len() + chunk.len()).min(limit);
                    collected.reserve_exact(grown - collected.len());
                }
                collected.extend_from_slice(&chunk);
            }
            Ok(None) => return Ok(collected),
            _ => return Err(Uncollected::Incomplete),
        }
    }
}

async fn wait_retired(inner: &ProxyShared, flight: &Arc<Flight>) {
    loop {
        flight.cancel.notified().await;
        if inner.retire_if_abandoned(flight) {
            return;
        }
    }
}

async fn cancellable<T>(inner: &ProxyShared, flight: &Arc<Flight>, future: impl Future<Output = T>) -> Option<T> {
    tokio::select! {
        biased;
        _ = wait_retired(inner, flight) => None,
        value = future => Some(value),
    }
}

/// What a cut download keeps: a block after any cut, a playing whole object after a cancellation only.
struct Keeps {
    block: bool,
    whole: Option<Representation>,
}

async fn keep(inner: &ProxyShared, flight: &Arc<Flight>, writer: Box<dyn StoreWriter>, written: u64, keeps: &Keeps, cancelled: bool) {
    // One block at most, so the kept starts never add up to whole movies.
    let whole = keeps.whole.clone().filter(|whole| {
        cancelled && flight.promoted.load(Ordering::SeqCst) && written < whole.total && written <= inner.config.chunk_size
    });
    if written > 0 && !flight.forced.load(Ordering::SeqCst) && (keeps.block || whole.is_some()) {
        crate::trace!("flight", "park {} at {written}", crate::trace::tail(&flight.key));
        inner.park(flight, ParkedWriter { writer, written, whole });
    } else {
        writer.abort().await;
    }
}

pub(super) async fn download(inner: &ProxyShared, flight: &Arc<Flight>, headers: HashMap<String, String>, priority: Priority) -> FlightOutcome {
    if inner.store.contains(&flight.key).await {
        return FlightOutcome::Complete;
    }
    let mut priority = priority;
    let queued = std::time::Instant::now();
    let waiting_since = tokio::time::Instant::now();
    let deadline = waiting_since + inner.config.permit_wait;
    let mut visible_since = waiting_since;
    let permit = loop {
        let lane = inner.permits_for(priority, &flight.url);
        // A visible image waits while its lane is alive; every other download has a fixed deadline.
        let expired = async move {
            if priority == Priority::Image {
                lane.quiet_for(visible_since, || inner.timeout() + inner.config.permit_wait).await;
            } else {
                tokio::time::sleep_until(deadline).await;
            }
        };
        tokio::select! {
            biased;
            _ = wait_retired(inner, flight) => return FlightOutcome::Cancelled,
            _ = flight.promote.notified(), if priority.is_prefetch() => {
                priority = priority.promoted();
                visible_since = tokio::time::Instant::now();
            }
            permit = lane.acquire(priority, &flight.url, &flight.base_key, Some(flight.subscribers.clone())) => match permit {
                Ok(permit) => break permit,
                Err(QueueFull) => return FlightOutcome::QueueFull,
            },
            _ = expired => {
                if priority.is_prefetch() && flight.promoted.load(Ordering::SeqCst) {
                    priority = priority.promoted();
                    visible_since = tokio::time::Instant::now();
                    continue;
                }
                crate::trace!("heal", "capacity permit-timeout");
                return FlightOutcome::Busy(lane.capacity(inner.config.failures.places()));
            }
        }
    };
    crate::trace!("flight", "permit {} waited={}ms {priority:?}", crate::trace::tail(&flight.url), queued.elapsed().as_millis());
    let timeout = inner.timeout();
    let buffers = inner.buffers();
    let mut resumed = if flight.range.is_none() { inner.parked_whole(&flight.key) } else { None };
    let mut parked = match (flight.range, &resumed) {
        (Some((start, end)), _) if inner.parked_len(&flight.key) < end + 1 - start => inner.parked_len(&flight.key),
        (None, Some((written, _))) => *written,
        _ => 0,
    };
    let mut headers = headers;
    let wanted = match (flight.range, &resumed) {
        (Some((start, end)), _) => Some((start + parked, Some(end))),
        (None, Some((written, held))) => {
            if let Some(tag) = &held.etag {
                headers.insert("If-Range".to_string(), tag.clone());
            }
            Some((*written, Some(held.total - 1)))
        }
        (None, None) => None,
    };
    // An object the origin cannot continue is dropped, so the next attempt starts from zero.
    let unusable = |status: u16| {
        if matches!(status, 412 | 416) && flight.range.is_none() {
            drop(inner.take_parked(&flight.key));
        }
    };
    let request = Request { url: flight.url.clone(), headers, range: wanted };
    let fetched = match cancellable(inner, flight, tokio::time::timeout(timeout, inner.fetcher.fetch(request))).await {
        None => return FlightOutcome::Cancelled,
        Some(Err(_)) => return FlightOutcome::Failed("origin timed out".to_string()),
        Some(Ok(Err(FetchError::Status(status)))) => {
            unusable(status);
            return FlightOutcome::Rejected(Arc::new(Rejection { status, content_type: None, body: Bytes::new() }))
        }
        Some(Ok(Err(error))) => return FlightOutcome::Failed(error.to_string()),
        Some(Ok(Ok(response))) => crate::fetch::Response { body: permit.hold(response.body), ..response },
    };
    let mut range = flight.range;
    let mut key = &flight.key;
    let mut whole_body = false;
    if let Some((written, held)) = &resumed {
        if fetched.status == 200 {
            drop(inner.take_parked(&flight.key));
            if held.etag.is_none() {
                inner.mark_ignores_range(&flight.base_key, flight.epoch);
            }
            resumed = None;
            parked = 0;
        } else if fetched.status == 206 && !held.is_continued_by(&fetched.headers, *written) {
            drop(inner.take_parked(&flight.key));
            return FlightOutcome::Failed("origin answered another remainder".to_string());
        }
    }
    let expected = if range.is_some() || resumed.is_some() { 206 } else { 200 };
    if range.is_some() && fetched.status == 200 {
        drop(inner.take_parked(&flight.key));
        inner.mark_ignores_range(&flight.base_key, flight.epoch);
        range = None;
        key = &flight.base_key;
        whole_body = true;
    } else if fetched.status != expected {
        unusable(fetched.status);
        let content_type = header_value(&fetched.headers, "content-type").map(str::to_string);
        let Some(collected) = cancellable(inner, flight, collect_limited(fetched.body, REJECTION_BODY_LIMIT, timeout, &buffers)).await else {
            return FlightOutcome::Cancelled;
        };
        let body = collected.unwrap_or_default();
        return FlightOutcome::Rejected(Arc::new(Rejection { status: fetched.status, content_type, body: Bytes::from(body) }));
    }
    let total = header_value(&fetched.headers, "content-length").and_then(|value| value.trim().parse::<u64>().ok());
    let held = resumed.map(|(_, held)| held);
    let content_type = match &held {
        Some(held) => held.content_type.clone(),
        None => header_value(&fetched.headers, "content-type").map(str::to_string),
    };
    let object_length = match range {
        Some(_) => content_range_total(&fetched.headers),
        None => total,
    };
    if let Some(length) = object_length.filter(|_| range.is_some()) {
        inner.remember_total(&flight.base_key, length, flight.epoch);
    }
    let parked = if range.is_some() || held.is_some() { parked } else { 0 };
    let expected = match range {
        Some((start, end)) => match answered_length(&fetched.headers, start + parked, Some(end)) {
            Ok(length) => length.map(|length| length + parked),
            Err(message) => return FlightOutcome::Failed(message),
        },
        None => held.as_ref().map(|held| held.total).or(total),
    };
    let total = match &held {
        Some(held) => Some(held.total),
        None => total.map(|total| total + parked),
    };
    let keeps = Keeps {
        block: range.is_some(),
        whole: held.or_else(|| {
            let whole = flight.range.is_none() && !priority.is_image() && !is_manifest_url(&flight.url);
            let etag = strong_etag(&fetched.headers).map(str::to_string);
            total.filter(|_| whole).map(|total| Representation { total, content_type: content_type.clone(), etag })
        }),
    };
    let meta = Meta { content_type: content_type.clone(), total_length: object_length };
    let mut writer = if parked > 0 {
        match inner.take_parked(key) {
            Some(held) if held.written == parked => held.writer,
            _ => return FlightOutcome::Failed("the parked part of the download vanished".to_string()),
        }
    } else {
        match inner.store.try_begin_write(key, meta).await {
            Ok(writer) => writer,
            Err(refusal) => {
                let handoff = flight.range.is_none().then(|| Handoff::new(fetched, inner.config.direct_idle));
                return FlightOutcome::Unstorable(handoff, Phase::Begin, refusal);
            }
        }
    };
    let mut pending_head = (!whole_body).then_some(Head { total, content_type });
    if parked > 0 {
        if let Some(head) = pending_head.take() {
            flight.publish_head(head);
        }
    }

    let (fetched_status, fetched_headers) = (fetched.status, fetched.headers);
    let mut body = fetched.body;
    let mut written = parked;
    if parked > 0 {
        flight.publish_written(written);
    }
    loop {
        let _buffer = match cancellable(inner, flight, buffers.reserve_chunk()).await {
            None => {
                keep(inner, flight, writer, written, &keeps, true).await;
                return FlightOutcome::Cancelled;
            }
            Some(Err(_)) => {
                keep(inner, flight, writer, written, &keeps, false).await;
                return FlightOutcome::Failed("no memory for the download".to_string());
            }
            Some(Ok(buffer)) => buffer,
        };
        let next = match cancellable(inner, flight, tokio::time::timeout(timeout, body.next())).await {
            None => {
                keep(inner, flight, writer, written, &keeps, true).await;
                return FlightOutcome::Cancelled;
            }
            Some(Err(_)) => {
                keep(inner, flight, writer, written, &keeps, false).await;
                return FlightOutcome::Failed("origin stalled".to_string());
            }
            Some(Ok(next)) => next,
        };
        match next {
            None => break,
            Some(Err(error)) => {
                keep(inner, flight, writer, written, &keeps, false).await;
                return FlightOutcome::Failed(error.to_string());
            }
            Some(Ok(chunk)) => {
                if let Err(refusal) = writer.try_append(&chunk).await {
                    writer.abort().await;
                    let open = flight.range.is_none() && written == 0;
                    let handoff = open.then(|| {
                        let body = futures_util::stream::once(std::future::ready(Ok(chunk))).chain(body).boxed();
                        Handoff::new(crate::fetch::Response { status: fetched_status, headers: fetched_headers, body }, inner.config.direct_idle)
                    });
                    return FlightOutcome::Unstorable(handoff, Phase::Append, refusal);
                }
                written += chunk.len() as u64;
                flight.publish_progress(pending_head.take(), written);
                if expected == Some(written) {
                    break;
                }
            }
        }
    }
    drop(body);
    if expected.is_some_and(|expected| expected != written) {
        keep(inner, flight, writer, written, &keeps, false).await;
        return FlightOutcome::Failed("origin body truncated".to_string());
    }
    if let Some(head) = pending_head.take() {
        flight.publish_head(head);
    }
    let committed = match expected {
        Some(length) => writer.try_commit_exact(length).await,
        None => writer.try_commit().await,
    };
    match committed {
        Ok(()) if whole_body => FlightOutcome::StoredWhole,
        Ok(()) => FlightOutcome::Complete,
        Err(refusal) => FlightOutcome::Unstorable(None, Phase::Commit, refusal),
    }
}
