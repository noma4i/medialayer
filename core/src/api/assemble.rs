use super::error::MediaError;
use super::places::Places;
use super::ports::{CacheControl, PrefetchControl, SettingsStore, Suspendable, TransportControl};
use super::routes::Routes;
use super::slots::{PlayerSlotFactory, SlotRunner};
use super::stage::{Stage, StageParts};
use super::tones::{CacheTones, Tones, MEMO_ENTRIES};
use crate::cache::{classify_kind, Cache, CacheStore, Clock, Options as CacheOptions, SystemClock};
use crate::change::Change;
use crate::fetch::Fetcher;
use crate::identity::KeyRule;
use crate::limits::{EvictionStrategy, Limits, LimitsError};
use crate::memory::{effective_ceiling, DeviceMemory, Ledger, ShareTuning};
use crate::pool::{DeviceProfile, PoolConfig, ProfileTuning, Ring};
use crate::prefetch::{PageWindow, PrefetchLedger, Prefetcher, ProxyLoader};
use crate::proxy::{ByteStore, Config as ProxyConfig, Proxy};
use crate::session::WatchdogConfig;
use crate::spec::PoolSpec;
use async_trait::async_trait;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Handle;

const LOW_RAM_BELOW_MB: u32 = 3_072;
const LOW_RAM_SLOTS: usize = 2;
const LOW_RAM_REACH: usize = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolSettings {
    pub reach: usize,
    pub hold_off_ms: u64,
    pub trim_delay_ms: u64,
    pub profile: ProfileTuning,
}

impl From<&PoolSpec> for PoolSettings {
    fn from(spec: &PoolSpec) -> Self {
        PoolSettings {
            reach: spec.reach as usize,
            hold_off_ms: u64::from(spec.hold_off) * 1_000,
            trim_delay_ms: u64::from(spec.trim_delay) * 1_000,
            profile: ProfileTuning {
                low_ram_below_mb: LOW_RAM_BELOW_MB,
                low_slots: spec.low_ram_slots.map_or(LOW_RAM_SLOTS, |slots| slots as usize),
                low_reach: spec.low_ram_reach.map_or(LOW_RAM_REACH, |reach| reach as usize),
            },
        }
    }
}

impl Default for PoolSettings {
    fn default() -> Self {
        PoolSettings::from(&PoolSpec::default())
    }
}

/// The automatic reload of a failed visible image: the delays of the timed tries and the least time between tries that another loaded image starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageRetryConfig {
    pub delays_ms: [u64; 4],
    pub gap_ms: u64,
}

impl Default for ImageRetryConfig {
    fn default() -> Self {
        ImageRetryConfig { delays_ms: [2_000, 10_000, 30_000, 60_000], gap_ms: 30_000 }
    }
}

pub struct Assembly {
    pub failures: Arc<crate::failures::Failures>,
    pub dir: PathBuf,
    pub fetcher: Arc<dyn Fetcher>,
    pub settings: Arc<dyn SettingsStore>,
    pub factory: Option<Arc<dyn PlayerSlotFactory>>,
    pub device: DeviceMemory,
    pub defaults: Limits,
    pub pool: PoolSettings,
    pub namespace_headers: Vec<String>,
    pub cache_key_rewrites: Vec<crate::identity::Rewrite>,
    pub adaptive_bitrate: bool,
    pub image_windows: Vec<(String, PageWindow)>,
    pub forward_headers: Option<Vec<String>>,
    pub eviction_overrides: HashMap<crate::cache::Kind, EvictionStrategy>,
    pub silent: bool,
    pub watchdog: WatchdogConfig,
    pub image_retry: ImageRetryConfig,
}

pub struct Parts {
    pub cache: Cache,
    pub proxy: Proxy,
    pub prefetcher: Prefetcher,
    pub stage: Stage,
    pub places: Arc<Places>,
    pub routes: Arc<Routes>,
    pub tones: Arc<Tones>,
    pub settings: Arc<dyn SettingsStore>,
    pub ledger: Ledger,
    pub clock: Arc<dyn Clock>,
    pub defaults: Limits,
    pub limits: Limits,
    pub rejected: Option<String>,
    pub device: DeviceMemory,
    pub change: Arc<Change>,
    pub pool: PoolSettings,
    pub image_retry: ImageRetryConfig,
}

pub fn ledger_for(limits: &Limits, device: DeviceMemory) -> Ledger {
    Ledger::new(effective_ceiling(limits.memory_budget, device, ShareTuning::default()))
}

pub fn pool_config(limits: &Limits, device: DeviceMemory, settings: &PoolSettings) -> PoolConfig {
    let profile = DeviceProfile { ram_mb: device.total_mb, low_ram: device.low_ram };
    PoolConfig {
        hold_off_ms: settings.hold_off_ms,
        trim_delay_ms: settings.trim_delay_ms,
        ..PoolConfig::from_limits(limits, settings.reach).for_profile(profile, settings.profile)
    }
}

#[async_trait]
impl CacheControl for Cache {
    async fn stats(&self) -> crate::cache::CacheStats {
        Cache::stats(self).await
    }

    async fn set_limits(&self, limits: Limits) -> Result<(), LimitsError> {
        Cache::set_limits(self, limits).await
    }

    async fn clear(&self, kind: Option<crate::cache::Kind>) -> Result<(), crate::api::MediaError> {
        if Cache::clear_checked(self, kind).await.1 { Ok(()) } else { Err(crate::api::MediaError::Unexpected { detail: "cache clear failed".to_string() }) }
    }

    async fn purge(&self, key: &str) {
        Cache::remove(self, key).await;
        Cache::purge_prefix(self, &format!("{key}#")).await;
    }

    async fn evict_now(&self) {
        Cache::evict_now(self).await;
    }

    async fn contains(&self, key: &str) -> bool {
        Cache::ready(self).await;
        Cache::contains(self, key).await
    }

    fn image_size(&self, key: &str) -> Option<crate::image_size::ImageSize> {
        Cache::image_size(self, key)
    }

    fn set_image_size(&self, key: &str, size: crate::image_size::ImageSize) -> bool {
        Cache::set_image_size(self, key, size)
    }
}

impl TransportControl for Proxy {
    fn forget_downloads(&self, url: Option<&str>) {
        Proxy::forget_downloads(self, url);
    }

    fn set_limits(&self, limits: &Limits) {
        Proxy::set_limits(self, limits);
    }

    fn shed_memory(&self) {
        Proxy::shed_memory(self);
    }
}

impl Suspendable for Prefetcher {
    fn suspend(&self) {
        Prefetcher::suspend(self);
    }

    fn resume(&self) {
        Prefetcher::resume(self);
    }
}

impl PrefetchControl for Prefetcher {
    fn stop(&self) {
        self.stop_all();
    }

    fn forget_loaded(&self, url: Option<&str>) {
        Prefetcher::forget_loaded(self, url);
    }

    fn set_limits(&self, limits: &Limits) {
        Prefetcher::set_limits(self, limits);
    }
}

pub async fn assemble(config: Assembly) -> Result<Parts, MediaError> {
    let Assembly { failures, dir, fetcher, settings, factory, device, defaults, pool, namespace_headers, cache_key_rewrites, adaptive_bitrate, image_windows, forward_headers, eviction_overrides, silent, watchdog, image_retry } = config;
    #[cfg(test)]
    if let Some(delay) = super::test_support::assembly_delay(&dir) {
        tokio::time::sleep(delay).await;
    }
    defaults.validate()?;
    let handle = Handle::current();
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let change = Change::new();
    let saved_settings = settings.clone();
    let saved = tokio::task::spawn_blocking(move || saved_settings.read(super::controls::LIMITS_KEY.to_owned())).await.ok().flatten();
    let (limits, rejected) = crate::limits::resolve(defaults, saved.as_deref());
    let rejected = rejected.map(|error| format!("saved limits rejected: {error}"));
    let ledger = ledger_for(&limits, device);
    let cache = Cache::open_with(dir, limits, CacheOptions { change: change.clone(), overrides: eviction_overrides, failures: failures.clone(), ..CacheOptions::default() });
    let store: Arc<dyn ByteStore> = Arc::new(CacheStore::new(cache.clone(), Arc::new(classify_kind)));
    let mut proxy_config = ProxyConfig { ledger: ledger.clone(), key_rule: KeyRule::new(namespace_headers, cache_key_rewrites), failures: failures.clone(), adaptive_bitrate, ..ProxyConfig::from_limits(&limits) };
    if let Some(headers) = forward_headers {
        proxy_config.policy.forwarded_headers = headers;
    }
    let proxy = Proxy::start(proxy_config, fetcher, store)
        .await
        .map_err(|error| MediaError::Unexpected { detail: error.to_string() })?;
    let dedupe_window = Duration::from_secs(limits.dedupe_window_seconds.into());
    let prefetch_ledger = PrefetchLedger::new(dedupe_window, limits.dedupe_max_entries as usize);
    let prefetcher = Prefetcher::new(Arc::new(ProxyLoader::new(proxy.clone())), &limits, prefetch_ledger, clock.clone());
    prefetcher.set_failures(failures.clone());
    prefetcher.set_image_windows(image_windows.into_iter().collect());
    cache.on_evicted(prefetcher.eviction_listener());
    let routes = Arc::new(Routes::new(proxy.clone(), Arc::new(cache.clone())));
    let keying = {
        let proxy = proxy.clone();
        Arc::new(move |url: &str, headers: &std::collections::HashMap<String, String>| proxy.key_for(url, headers))
    };
    let tones = Tones::new(handle.clone(), Arc::new(CacheTones::new(cache.clone(), keying)), MEMO_ENTRIES);
    let places = Arc::new(Places::new(handle.clone()));
    let ring_config = pool_config(&limits, device, &pool);
    let runner = Arc::new(SlotRunner::new(handle.clone(), factory));
    runner.set_timeout(Duration::from_millis(watchdog.slot_timeout_ms));
    let stage = Stage::new(
        handle.clone(),
        StageParts {
            ring: Ring::with_ledger(ring_config, ledger.clone()),
            runner,
            routes: routes.clone(),
            places: places.clone(),
            prefetcher: prefetcher.clone(),
            clock: clock.clone(),
            watchdog,
            silent,
            change: change.clone(),
            ledger: ledger.clone(),
            failures,
        },
    );
    Ok(Parts { cache, proxy, prefetcher, stage, places, routes, tones, settings, ledger, clock, defaults, limits, rejected, device, change, pool, image_retry })
}
