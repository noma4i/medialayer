use super::inner::CacheShared;
use super::save::write_locked;
use super::store::Cache;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Mutex, MutexGuard, PoisonError};
use tokio::sync::Notify;

/// Directories whose closing store has not written its index yet, with the number of such stores.
static RETIRING: Mutex<BTreeMap<PathBuf, usize>> = Mutex::new(BTreeMap::new());
static RELEASED: Notify = Notify::const_new();

fn retiring() -> MutexGuard<'static, BTreeMap<PathBuf, usize>> {
    RETIRING.lock().unwrap_or_else(PoisonError::into_inner)
}

fn registry_key(dir: &Path) -> PathBuf {
    std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf())
}

/// Returns when no closing store still has to write the index of this directory.
pub async fn released(inner: &CacheShared) {
    let key = registry_key(&inner.dir);
    loop {
        let notified = RELEASED.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if !retiring().contains_key(&key) {
            return;
        }
        #[cfg(test)]
        {
            inner.load_waiting.store(true, Ordering::SeqCst);
            crate::test_signal::fire();
        }
        notified.await;
    }
}

pub(crate) struct RetireGuard(PathBuf);

impl Drop for RetireGuard {
    fn drop(&mut self) {
        let mut retiring = retiring();
        if let Some(count) = retiring.get_mut(&self.0) {
            *count -= 1;
            if *count == 0 {
                retiring.remove(&self.0);
                drop(retiring);
                RELEASED.notify_waiters();
            }
        }
    }
}

impl Cache {
    pub(crate) fn begin_retire(&self) -> RetireGuard {
        let key = registry_key(&self.inner.dir);
        *retiring().entry(key.clone()).or_default() += 1;
        RetireGuard(key)
    }

    /// Writes what is not saved yet and seals the index: this store never changes the file again.
    /// A store that has not finished loading has accepted no write, and waiting for it here could wait for this very retirement.
    pub(crate) async fn finish_retire(&self) {
        let mut saved = self.inner.persist_lock.lock().await;
        if self.inner.is_ready() && self.inner.dirty.load(Ordering::SeqCst) {
            let _ = write_locked(&self.inner, &mut saved).await;
        }
        saved.sealed = true;
    }
}
