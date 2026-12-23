use super::layer::MemoryReleaser;
use crate::cache::Cache;
use crate::api::{follow_stats, AbortOnDrop, ControlPorts, Controls, MemoryRelease, Parts, PoolControl, Places, Routes, SignalPorts, Signals, Stage, Suspendable, Tones};
use crate::pool::PoolStats;
use std::sync::{Arc, Mutex, PoisonError};
use tokio::runtime::Handle;

pub struct Assembled {
    pub cache: Cache,
    pub controls: Arc<Controls>,
    pub signals: Arc<Signals>,
    pub stage: Stage,
    pub places: Arc<Places>,
    pub routes: Arc<Routes>,
    pub tones: Arc<Tones>,
    pub failures: Arc<crate::failures::Failures>,
    pub image_retry: crate::api::ImageRetryConfig,
    /// The earliest due time of the image retries, as the executor last saw it.
    #[cfg(test)]
    pub retry_due: Mutex<Option<u64>>,
    stats_feed: Mutex<Option<AbortOnDrop>>,
}

struct ForeignRelease(Option<Arc<dyn MemoryReleaser>>);

impl MemoryRelease for ForeignRelease {
    fn drop_caches(&self) {
        if let Some(releaser) = &self.0 {
            releaser.drop_memory_caches();
        }
    }
}

impl Assembled {
    pub fn pool_stats(&self) -> PoolStats {
        self.stage.stats()
    }

    /// Cancels and awaits every work the layer started, then the native slots: nothing runs or calls back after this returns.
    pub async fn close(&self) {
        self.signals.close().await;
        self.tones.close().await;
        let feed = self.stats_feed.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(mut feed) = feed {
            feed.abort();
            let _ = feed.join().await;
        }
        self.controls.close();
        self.stage.close().await;
    }

    pub fn new(handle: &Handle, parts: Parts, releaser: Option<Arc<dyn MemoryReleaser>>) -> Assembled {
        let failures = parts.proxy.failures();
        let release: Arc<dyn MemoryRelease> = Arc::new(ForeignRelease(releaser));
        let ports = ControlPorts {
            tones: parts.tones.clone(),
            cache: Arc::new(parts.cache.clone()),
            key_rule: parts.proxy.key_rule().clone(),
            pool: Arc::new(parts.stage.clone()),
            prefetch: Arc::new(parts.prefetcher.clone()),
            settings: parts.settings,
            ledger: parts.ledger.clone(),
            device: parts.device,
            transport: Arc::new(parts.proxy.clone()),
            pool_settings: parts.pool,
            release: release.clone(),
        };
        let controls = Arc::new(Controls::new(handle.clone(), ports, parts.defaults, parts.limits, parts.rejected, parts.change.clone()));
        let suspendable: Vec<Arc<dyn Suspendable>> = vec![Arc::new(parts.prefetcher.clone()), Arc::new(parts.tones.clone())];
        let signals = Arc::new(Signals::new(
            handle,
            SignalPorts {
                pool: Arc::new(parts.stage.clone()),
                prefetch: Arc::new(parts.prefetcher),
                directives: Arc::new(parts.stage.clone()),
                release,
                transport: Arc::new(parts.proxy.clone()),
                suspendable,
                ledger: parts.ledger,
                clock: parts.clock,
            },
        ));
        let stats_feed = follow_stats(handle, Arc::downgrade(&controls), parts.change);
        Assembled { cache: parts.cache, controls, signals, stage: parts.stage, places: parts.places, routes: parts.routes, tones: parts.tones, failures, image_retry: parts.image_retry, #[cfg(test)] retry_due: Mutex::new(None), stats_feed: Mutex::new(Some(stats_feed)) }
    }
}
