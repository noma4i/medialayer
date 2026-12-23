use super::clock::Clock;
use super::entry::Kind;
use super::free_space::FreeSpace;
use super::state::{Item, State};
use crate::change::Change;
use crate::limits::{effective_limits, EvictionStrategy, Limits};
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::runtime::Handle;
use tokio::sync::watch;

const STRIPES: usize = 16;

pub struct CacheShared {
    #[cfg(test)]
    pub copied_bytes: AtomicU64,
    #[cfg(test)]
    pub reservation_checks: AtomicU64,
    #[cfg(test)]
    pub read_jobs: AtomicU64,
    #[cfg(test)]
    pub read_allocations: AtomicU64,
    #[cfg(test)]
    pub index_bytes: AtomicU64,
    #[cfg(test)]
    pub load_stats: AtomicU64,
    #[cfg(test)]
    pub load_finished: AtomicBool,
    #[cfg(test)]
    pub scans: AtomicU64,
    #[cfg(test)]
    pub read_opens: AtomicU64,
    #[cfg(test)]
    pub persist_attempts: AtomicU64,
    #[cfg(test)]
    pub hashed_bytes: AtomicU64,
    #[cfg(test)]
    pub write_open_threads: Mutex<Vec<std::thread::ThreadId>>,
    #[cfg(test)]
    pub writer_drops: AtomicU64,
    #[cfg(test)]
    pub pending_parts: AtomicU64,
    #[cfg(test)]
    pub commit_waiting: AtomicU64,
    #[cfg(test)]
    pub write_open_pause: Mutex<Option<(tokio::sync::oneshot::Sender<()>, tokio::sync::oneshot::Receiver<()>)>>,
    #[cfg(test)]
    pub save_pause: Mutex<Option<(tokio::sync::oneshot::Sender<()>, tokio::sync::oneshot::Receiver<()>)>>,
    #[cfg(test)]
    pub load_waiting: AtomicBool,
    pub dir: PathBuf,
    pub clock: Arc<dyn Clock>,
    pub free_space: Arc<dyn FreeSpace>,
    pub overrides: HashMap<Kind, EvictionStrategy>,
    pub chunk_size: usize,
    pub kind_priority: [Kind; 3],
    pub persist_delay: Duration,
    pub change: Arc<Change>,
    pub failures: Arc<crate::failures::Failures>,
    pub handle: Handle,
    pub part_sequence: AtomicU64,
    pub max_hold: AtomicU64,
    pub eviction_backlog: AtomicU64,
    pub ready: watch::Sender<bool>,
    pub dirty: AtomicBool,
    pub persisting: AtomicBool,
    pub evicting: AtomicBool,
    pub persist_lock: tokio::sync::Mutex<super::save::SavedIndex>,
    pub generation: AtomicU64,
    pub evicted: Mutex<Option<Arc<dyn Fn(&str) + Send + Sync>>>,
    pub orphaned: tokio::sync::Mutex<HashMap<PathBuf, (u64, Option<Kind>)>>,
    pub cleanup: tokio::sync::Mutex<()>,
    pub unlink_failed: Mutex<HashSet<PathBuf>>,
    state: Mutex<State>,
    stripes: Vec<Arc<tokio::sync::Mutex<()>>>,
}

#[cfg(test)]
impl Drop for CacheShared {
    fn drop(&mut self) {
        crate::test_signal::fire();
    }
}

impl CacheShared {
    pub fn new(dir: PathBuf, limits: Limits, options: super::options::Options, handle: Handle) -> CacheShared {
        let mut state = State::new(limits);
        state.configure_order(&options.overrides);
        CacheShared {
            #[cfg(test)]
            copied_bytes: AtomicU64::new(0),
            #[cfg(test)]
            reservation_checks: AtomicU64::new(0),
            #[cfg(test)]
            read_jobs: AtomicU64::new(0),
            #[cfg(test)]
            read_allocations: AtomicU64::new(0),
            #[cfg(test)]
            index_bytes: AtomicU64::new(0),
            #[cfg(test)]
            load_stats: AtomicU64::new(0),
            #[cfg(test)]
            load_finished: AtomicBool::new(false),
            #[cfg(test)]
            scans: AtomicU64::new(0),
            #[cfg(test)]
            read_opens: AtomicU64::new(0),
            #[cfg(test)]
            persist_attempts: AtomicU64::new(0),
            #[cfg(test)]
            hashed_bytes: AtomicU64::new(0),
            #[cfg(test)]
            write_open_threads: Mutex::new(Vec::new()),
            #[cfg(test)]
            writer_drops: AtomicU64::new(0),
            #[cfg(test)]
            pending_parts: AtomicU64::new(0),
            #[cfg(test)]
            commit_waiting: AtomicU64::new(0),
            #[cfg(test)]
            write_open_pause: Mutex::new(None),
            #[cfg(test)]
            save_pause: Mutex::new(None),
            #[cfg(test)]
            load_waiting: AtomicBool::new(false),
            dir,
            clock: options.clock,
            free_space: options.free_space,
            overrides: options.overrides,
            chunk_size: options.chunk_size.max(1),
            kind_priority: options.kind_priority,
            persist_delay: options.persist_delay,
            change: options.change,
            failures: options.failures,
            handle,
            part_sequence: AtomicU64::new(0),
            max_hold: AtomicU64::new(0),
            eviction_backlog: AtomicU64::new(0),
            ready: watch::channel(false).0,
            dirty: AtomicBool::new(false),
            persisting: AtomicBool::new(false),
            evicting: AtomicBool::new(false),
            persist_lock: tokio::sync::Mutex::new(super::save::SavedIndex::default()),
            generation: AtomicU64::new(0),
            evicted: Mutex::new(None),
            orphaned: tokio::sync::Mutex::new(HashMap::new()),
            cleanup: tokio::sync::Mutex::new(()),
            unlink_failed: Mutex::new(HashSet::new()),
            state: Mutex::new(state),
            stripes: (0..STRIPES).map(|_| Arc::new(tokio::sync::Mutex::new(()))).collect(),
        }
    }

    pub fn state(&self) -> StateGuard<'_> {
        let guard = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        StateGuard { guard, acquired: Instant::now(), max_hold: &self.max_hold }
    }

    pub fn stripe(&self, key: &str) -> &Arc<tokio::sync::Mutex<()>> {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        &self.stripes[hasher.finish() as usize % STRIPES]
    }

    pub fn now(&self) -> u64 {
        self.clock.now_ms()
    }

    pub fn measure_free(&self) -> Option<u64> {
        if self.state().limits.disk_reserve == 0 {
            return None;
        }
        self.free_space.free_bytes(&self.dir)
    }

    pub fn effective_limits(&self, state: &State, free: Option<u64>) -> Limits {
        effective_limits(&state.limits, state.used + state.retained_bytes + state.reserved, free)
    }

    pub fn is_ready(&self) -> bool {
        *self.ready.borrow()
    }

    pub fn report(&self, kind: Kind, url: String, error: impl std::fmt::Display) {
        self.failures.report(crate::failures::MediaFailure { kind: kind.into(), url, stage: crate::failures::FailureStage::Store, reason: error.to_string(), download: None });
    }
}

pub struct StateGuard<'a> {
    guard: MutexGuard<'a, State>,
    acquired: Instant,
    max_hold: &'a AtomicU64,
}

impl Deref for StateGuard<'_> {
    type Target = State;

    fn deref(&self) -> &State {
        &self.guard
    }
}

impl DerefMut for StateGuard<'_> {
    fn deref_mut(&mut self) -> &mut State {
        &mut self.guard
    }
}

impl Drop for StateGuard<'_> {
    fn drop(&mut self) {
        self.max_hold.fetch_max(self.acquired.elapsed().as_nanos() as u64, Ordering::Relaxed);
    }
}

const SCAN_CHUNK: usize = 1000;

pub async fn scan(inner: &CacheShared) -> Vec<Item> {
    #[cfg(test)]
    inner.scans.fetch_add(1, Ordering::Relaxed);
    let mut items = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let chunk = inner.state().chunk(after.as_deref(), SCAN_CHUNK);
        let full = chunk.len() == SCAN_CHUNK;
        after = chunk.last().map(|item| item.name.clone());
        items.extend(chunk);
        if !full {
            return items;
        }
        tokio::task::yield_now().await;
    }
}

pub async fn delete_files(inner: &CacheShared, paths: Vec<(PathBuf, Option<Kind>)>) -> bool {
    let _cleanup = inner.cleanup.lock().await;
    let mut complete = true;
    for (path, kind) in paths {
        let result = tokio::fs::remove_file(&path).await;
        match result {
            Ok(()) => {
                if let Some((size, _)) = inner.orphaned.lock().await.remove(&path) { inner.state().retained_bytes -= size; }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if let Some((size, _)) = inner.orphaned.lock().await.remove(&path) { inner.state().retained_bytes -= size; }
            }
            Err(error) => {
                let size = tokio::fs::metadata(&path).await.map(|metadata| metadata.len()).unwrap_or(0);
                let mut orphaned = inner.orphaned.lock().await;
                if !orphaned.contains_key(&path) {
                    orphaned.insert(path.clone(), (size, kind));
                    inner.state().retained_bytes += size;
                    drop(orphaned);
                    inner.report(kind.unwrap_or(Kind::Image), path.to_string_lossy().into_owned(), error);
                }
                complete = false;
            }
        }
    }
    #[cfg(test)]
    crate::test_signal::fire();
    complete
}

pub async fn retry_orphans(inner: &CacheShared, kind: Option<Kind>) -> bool {
    let paths: Vec<_> = inner.orphaned.lock().await.iter()
        .filter(|(_, (_, stored))| kind.is_none() || *stored == kind)
        .map(|(path, (_, stored))| (path.clone(), *stored)).collect();
    let mut complete = true;
    for (path, stored) in paths {
        if let Some(name) = path.file_name().and_then(|name| name.to_str()).and_then(super::naming::name_of_bin_file) {
            let _stripe = inner.stripe(&name).lock().await;
            if inner.state().contains(&name) { continue; }
            complete &= delete_files(inner, vec![(path, stored)]).await;
        } else {
            complete &= delete_files(inner, vec![(path, stored)]).await;
        }
    }
    complete
}
