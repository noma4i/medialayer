use super::inner::{locked, ProxyShared};
use super::playlists::StoredPlaylist;
use super::recent::Recent;
use crate::limits::MAX_CHUNKS_AHEAD;
use crate::pool::Retention;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::Instant;

const MAX_STREAMS: usize = 16;
const MAX_DECLARED_VARIANTS: usize = 16;
const WARM_CHUNKS_AHEAD: usize = 1;
const RECHECK_MIN: Duration = Duration::from_millis(100);
const FULL_PERCENT: u32 = 100;

pub type PositionProbe = Pin<Box<dyn Future<Output = Option<u64>> + Send>>;

pub trait Playhead: Send + Sync {
    fn position_ms(&self, playlist: &str) -> PositionProbe;
    fn level(&self, playlist: &str) -> Option<Retention>;
    fn readahead(&self, playlist: &str, hint_ms: u64);
}

struct Registered {
    plan: Weak<StoredPlaylist>,
    headers: HashMap<String, String>,
}

pub(super) struct Stream {
    root: String,
    playlist: String,
    registered: Option<Registered>,
    starts_ms: Vec<u64>,
    target_ms: u64,
    grown: AtomicU32,
    nudge: Notify,
}

impl Stream {
    fn index_at(&self, position_ms: u64) -> usize {
        self.starts_ms.partition_point(|start| *start <= position_ms).saturating_sub(1)
    }
}

struct Table {
    by_segment: HashMap<String, (Arc<Stream>, usize)>,
    /// 1 stream per variant playlist of a root, never empty; the last one was registered or restarted last.
    by_root: HashMap<String, Vec<Arc<Stream>>>,
    order: VecDeque<String>,
    variants: Recent<String>,
    declared: Recent<Vec<String>>,
}

impl Table {
    fn new() -> Self {
        Table {
            by_segment: HashMap::new(),
            by_root: HashMap::new(),
            order: VecDeque::new(),
            variants: Recent::new(MAX_STREAMS * MAX_DECLARED_VARIANTS),
            declared: Recent::new(MAX_STREAMS * 2),
        }
    }

    fn current(&self, root: &str) -> Option<Arc<Stream>> {
        self.by_root.get(root).and_then(|streams| streams.last()).cloned()
    }

    fn drop_segments(&mut self, streams: &[Arc<Stream>]) {
        if streams.is_empty() { return; }
        self.by_segment.retain(|_, (owner, _)| !streams.iter().any(|stream| Arc::ptr_eq(owner, stream)));
    }
}

pub(super) struct Windows {
    table: Mutex<Table>,
    playhead: Mutex<Option<Arc<dyn Playhead>>>,
    chunks_ahead: AtomicU32,
    scale_percent: AtomicU32,
    #[cfg(test)]
    holds: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    hold_gate: Mutex<Option<(String, Arc<std::sync::atomic::AtomicBool>, Arc<tokio::sync::Semaphore>)>>,
}

impl Windows {
    pub fn new(chunks_ahead: u32) -> Self {
        Windows {
            table: Mutex::new(Table::new()),
            playhead: Mutex::new(None),
            chunks_ahead: AtomicU32::new(chunks_ahead),
            scale_percent: AtomicU32::new(FULL_PERCENT),
            #[cfg(test)]
            holds: std::sync::atomic::AtomicUsize::new(0),
            #[cfg(test)]
            hold_gate: Mutex::new(None),
        }
    }

    #[cfg(test)]
    pub fn playhead_holds(&self) -> usize {
        self.holds.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub fn gate_hold(&self, target: &str) -> (Arc<std::sync::atomic::AtomicBool>, Arc<tokio::sync::Semaphore>) {
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let entered = Arc::new(std::sync::atomic::AtomicBool::new(false));
        *locked(&self.hold_gate) = Some((target.to_owned(), entered.clone(), gate.clone()));
        (entered, gate)
    }

    pub fn set_chunks_ahead(&self, chunks_ahead: u32) {
        self.chunks_ahead.store(chunks_ahead, Ordering::SeqCst);
    }

    pub fn set_scale_percent(&self, percent: u32) {
        self.scale_percent.store(percent, Ordering::SeqCst);
        let roots: Vec<Vec<Arc<Stream>>> = locked(&self.table).by_root.values().cloned().collect();
        for streams in roots {
            streams.iter().for_each(|stream| stream.nudge.notify_waiters());
            if let Some(current) = streams.last() {
                self.announce(current);
            }
        }
    }

    pub fn set_playhead(&self, playhead: Arc<dyn Playhead>) {
        *locked(&self.playhead) = Some(playhead);
    }

    fn playhead(&self) -> Option<Arc<dyn Playhead>> {
        locked(&self.playhead).clone()
    }

    fn cap(&self, stream: &Stream) -> usize {
        let base = (self.chunks_ahead.load(Ordering::SeqCst) * self.scale_percent.load(Ordering::SeqCst) / FULL_PERCENT).max(1);
        (base + stream.grown.load(Ordering::SeqCst)).min(MAX_CHUNKS_AHEAD) as usize
    }

    fn ahead(&self, stream: &Stream) -> usize {
        match self.playhead().and_then(|playhead| playhead.level(&stream.root)) {
            None | Some(Retention::Hot) => self.cap(stream),
            Some(Retention::Warm | Retention::Cold) => WARM_CHUNKS_AHEAD,
        }
    }

    fn hint_ms(&self, stream: &Stream) -> u64 {
        self.ahead(stream).max(1) as u64 * stream.target_ms
    }

    pub fn hint_for(&self, root: &str) -> Option<u64> {
        let stream = locked(&self.table).current(root)?;
        Some(self.hint_ms(&stream))
    }

    /// The last master of a root declares its variant playlists; those past the cap are served but not remembered.
    pub fn declare_variants(&self, root: &str, variants: &[String]) {
        let declared: Vec<String> = variants.iter().take(MAX_DECLARED_VARIANTS).cloned().collect();
        let mut table = locked(&self.table);
        for variant in &declared {
            table.variants.insert(variant, root.to_string(), |_, _| false);
        }
        table.declared.insert(root, declared, |_, _| false);
    }

    #[cfg(test)]
    pub fn variant_count(&self) -> usize {
        locked(&self.table).variants.len()
    }

    #[cfg(test)]
    pub fn variant_root(&self, variant: &str) -> Option<String> {
        locked(&self.table).variants.get(variant).cloned()
    }

    pub fn root_of(&self, target: &str) -> String {
        let mut table = locked(&self.table);
        if let Some((stream, _)) = table.by_segment.get(target) {
            return stream.root.clone();
        }
        table.variants.get(target).cloned().unwrap_or_else(|| target.to_string())
    }

    pub fn register_plan(&self, playlist: &str, plan: &crate::hls::Playlist) {
        self.register(playlist, plan, None);
    }

    pub fn register_stored(&self, playlist: &str, stored: &Arc<StoredPlaylist>, headers: &HashMap<String, String>) {
        let registered = Registered { plan: Arc::downgrade(stored), headers: headers.clone() };
        self.register(playlist, &stored.plan, Some(registered));
    }

    pub fn restart_registered(&self, playlist: &str, stored: &Arc<StoredPlaylist>, headers: &HashMap<String, String>) -> bool {
        let stream = {
            let mut table = locked(&self.table);
            let root = table.variants.get(playlist).cloned().unwrap_or_else(|| playlist.to_string());
            let Some(streams) = table.by_root.get_mut(&root) else { return false };
            let Some(at) = streams.iter().position(|stream| stream.playlist == playlist) else { return false };
            let Some(registered) = streams[at].registered.as_ref() else { return false };
            if !Weak::ptr_eq(&registered.plan, &Arc::downgrade(stored)) || registered.headers != *headers {
                return false;
            }
            let stream = streams.remove(at);
            streams.push(stream.clone());
            stream
        };
        stream.grown.store(0, Ordering::SeqCst);
        self.announce(&stream);
        true
    }

    #[cfg(test)]
    pub fn stream_id(&self, root: &str) -> Option<usize> {
        locked(&self.table).current(root).map(|stream| Arc::as_ptr(&stream) as usize)
    }

    #[cfg(test)]
    pub fn stream_count(&self, root: &str) -> usize {
        locked(&self.table).by_root.get(root).map_or(0, Vec::len)
    }

    #[cfg(test)]
    pub fn root_count(&self) -> usize {
        locked(&self.table).by_root.len()
    }

    fn register(&self, playlist: &str, plan: &crate::hls::Playlist, registered: Option<Registered>) {
        if !plan.is_vod { return; }
        let segments = plan.chunks.iter().zip(&plan.durations).map(|(chunk, duration)| (chunk.segment.clone(), *duration)).collect();
        self.register_segments(playlist, segments, plan.target_ms, registered);
    }

    fn register_segments(&self, playlist: &str, segments: Vec<(String, u64)>, target_ms: u64, registered: Option<Registered>) {
        let mut starts_ms = Vec::with_capacity(segments.len());
        let mut elapsed = 0;
        for (_, duration) in &segments {
            starts_ms.push(elapsed);
            elapsed += duration;
        }
        let stream = {
            let mut table = locked(&self.table);
            let root = table.variants.get(playlist).cloned().unwrap_or_else(|| playlist.to_string());
            let stream = Arc::new(Stream { root: root.clone(), playlist: playlist.to_string(), registered, starts_ms, target_ms, grown: AtomicU32::new(0), nudge: Notify::new() });
            let declared = table.declared.get(&root).cloned().unwrap_or_default();
            let (mut streams, dropped): (Vec<_>, Vec<_>) = table.by_root.remove(&root).unwrap_or_default()
                .into_iter()
                .partition(|old| old.playlist != playlist && declared.contains(&old.playlist));
            table.drop_segments(&dropped);
            for (index, (url, _)) in segments.into_iter().enumerate() {
                table.by_segment.insert(url, (stream.clone(), index));
            }
            streams.push(stream.clone());
            table.by_root.insert(root.clone(), streams);
            table.order.retain(|queued| *queued != root);
            table.order.push_back(root);
            while table.order.len() > MAX_STREAMS {
                let Some(oldest) = table.order.pop_front() else { break };
                let streams = table.by_root.remove(&oldest).unwrap_or_default();
                table.drop_segments(&streams);
            }
            stream
        };
        self.announce(&stream);
    }

    fn announce(&self, stream: &Stream) {
        if let Some(playhead) = self.playhead() {
            playhead.readahead(&stream.root, self.hint_ms(stream));
        }
    }

    pub fn is_planned(&self, url: &str) -> bool {
        let table = locked(&self.table);
        table.by_segment.contains_key(url) || table.by_root.contains_key(url)
    }

    fn lookup(&self, target: &str) -> Option<(Arc<Stream>, usize)> {
        locked(&self.table).by_segment.get(target).cloned()
    }

    pub fn nudge(&self, root: &str) {
        for stream in locked(&self.table).by_root.get(root).into_iter().flatten() {
            stream.nudge.notify_waiters();
        }
    }

    pub fn grow(&self, root: &str) {
        let Some(stream) = locked(&self.table).current(root) else { return };
        if self.cap(&stream) as u32 >= MAX_CHUNKS_AHEAD || self.ahead(&stream) != self.cap(&stream) {
            return;
        }
        stream.grown.fetch_add(1, Ordering::SeqCst);
        stream.nudge.notify_waiters();
        self.announce(&stream);
    }
}

impl ProxyShared {
    async fn playhead_position(&self, stream: &Stream) -> Option<u64> {
        let playhead = self.windows.playhead()?;
        tokio::time::timeout(self.config.probe_limit, playhead.position_ms(&stream.root)).await.ok().flatten()
    }

    pub(super) async fn hold_for_playhead(&self, target: &str, key: &str) {
        let Some((stream, index)) = self.windows.lookup(target) else { return };
        let deadline = Instant::now() + self.config.hold_ceiling;
        let mut seen = None;
        #[cfg(test)]
        let mut hold = None;
        loop {
            let nudged = stream.nudge.notified();
            tokio::pin!(nudged);
            nudged.as_mut().enable();
            let ahead = self.windows.ahead(&stream);
            if index <= ahead || self.store.contains(key).await || locked(&self.flights).contains_key(key) {
                return;
            }
            let Some(position) = self.playhead_position(&stream).await else { return };
            if index <= stream.index_at(position) + ahead {
                return;
            }
            #[cfg(test)]
            if hold.is_none() {
                hold = Some(HoldCount::new(&self.windows.holds));
                let gate = {
                    let mut gate = locked(&self.windows.hold_gate);
                    if gate.as_ref().is_some_and(|(wanted, _, _)| wanted == target) { gate.take() } else { None }
                };
                if let Some((_, entered, gate)) = gate {
                    entered.store(true, Ordering::SeqCst);
                    crate::test_signal::fire();
                    let _permit = gate.acquire().await;
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                crate::trace!("window", "hold ceiling reached for {}", crate::trace::tail(target));
                return;
            }
            let opens_at = stream.starts_ms[index - ahead];
            let wait = if seen == Some(position) { left } else { Duration::from_millis(opens_at.saturating_sub(position)).max(RECHECK_MIN) };
            seen = Some(position);
            tokio::select! {
                _ = tokio::time::sleep(wait.min(left)) => {}
                _ = &mut nudged => {}
            }
        }
    }
}

#[cfg(test)]
struct HoldCount<'a>(&'a std::sync::atomic::AtomicUsize);

#[cfg(test)]
impl<'a> HoldCount<'a> {
    fn new(count: &'a std::sync::atomic::AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        crate::test_signal::fire();
        Self(count)
    }
}

#[cfg(test)]
impl Drop for HoldCount<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
        crate::test_signal::fire();
    }
}
