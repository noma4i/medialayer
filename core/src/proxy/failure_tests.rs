use super::memory_store::{Failure, MemoryStore};
use super::proxy_harness::*;
use super::*;
use crate::api::Kind;
use crate::cache::{classify_kind, Cache, CacheStore};
use crate::failures::{DownloadHolder, DownloadPriority, FailureListener, FailureStage, Failures, MediaFailure};
use crate::fetch::mock::{MockFetcher, Script};
use crate::memory::{Ledger, Owner};
use async_trait::async_trait;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

const IMAGE: &str = "https://o.test/a.jpg";

#[derive(Default)]
pub(super) struct Collected(Mutex<Vec<MediaFailure>>);

impl FailureListener for Collected {
    fn failed(&self, failure: MediaFailure) {
        self.0.lock().unwrap().push(failure);
        crate::test_signal::fire();
    }

    fn closed(&self) {}
}

pub(super) async fn watched_rig(mut config: Config) -> (Rig, Arc<Collected>, crate::api::Subscription) {
    let failures = Arc::new(Failures::default());
    let collected = Arc::new(Collected::default());
    let subscription = failures.subscribe(collected.clone());
    config.failures = failures;
    (rig_with(config).await, collected, subscription)
}

#[tokio::test]
async fn inv_failures_01_a_store_write_failure_still_delivers_the_image_and_reports_once() {
    for (failure, reason) in [(Failure::Begin, "cache begin refused"), (Failure::Append(1), "cache append refused"), (Failure::Commit, "cache commit refused")] {
        let (rig, collected, _subscription) = watched_rig(config(8)).await;
        rig.store.fail_at(Some(failure));
        rig.fetcher.route(IMAGE, Script::ok(pattern(3000, 1)));
        let fetched = within(10, rig.proxy.fetch_bytes(IMAGE, &HashMap::new(), 1 << 20)).await.expect("the image is delivered");
        assert_eq!(fetched.bytes, pattern(3000, 1), "{failure:?}");
        assert_eq!(fetched.source, ImageOrigin::Network, "{failure:?}");
        assert!(eventually(|| !collected.0.lock().unwrap().is_empty()).await, "{failure:?}");
        let reported = collected.0.lock().unwrap().clone();
        assert_eq!(reported.len(), 1, "{failure:?}");
        assert_eq!((reported[0].kind, reported[0].url.as_str(), reported[0].stage), (Kind::Image, IMAGE, FailureStage::Store), "{failure:?}");
        assert_eq!(reported[0].reason, reason, "{failure:?}");
    }
}

#[tokio::test]
async fn inv_failures_02_a_network_failure_reports_once() {
    let (rig, collected, _subscription) = watched_rig(config(8)).await;
    rig.fetcher.set_offline(true);
    let fetched = within(10, rig.proxy.fetch_bytes(IMAGE, &HashMap::new(), 1 << 20)).await;
    assert!(fetched.is_err());
    assert!(eventually(|| !collected.0.lock().unwrap().is_empty()).await);
    let reported = collected.0.lock().unwrap().clone();
    assert_eq!(reported.len(), 1);
    assert_eq!((reported[0].kind, reported[0].url.as_str(), reported[0].stage), (Kind::Image, IMAGE, FailureStage::Load));
}

#[tokio::test]
async fn inv_failures_03_a_cancelled_subscription_stops_the_events() {
    let (rig, collected, subscription) = watched_rig(config(8)).await;
    drop(subscription);
    rig.fetcher.set_offline(true);
    let _ = within(10, rig.proxy.fetch_bytes(IMAGE, &HashMap::new(), 1 << 20)).await;
    assert!(collected.0.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn inv_heal_18_a_permit_timeout_is_reported_as_local_capacity_not_as_an_origin_status() {
    let mut config = config(1);
    config.permit_wait = Duration::from_secs(10);
    config.policy = config.policy.with_timeout(Duration::from_secs(30));
    let (rig, collected, _subscription) = watched_rig(config).await;
    rig.fetcher.route(IMAGE, Script::ok(pattern(3000, 1)));
    let permit = rig.proxy.inner.image_slots.acquire(Priority::Image, IMAGE, IMAGE, None).await.unwrap();
    let proxy = rig.proxy.clone();
    let request = tokio::spawn(async move { proxy.fetch_bytes(IMAGE, &HashMap::new(), 1 << 20).await });
    assert!(eventually(|| rig.proxy.inner.image_slots.waiting() == 1).await);
    tokio::time::advance(Duration::from_secs(40)).await;
    assert_eq!(request.await.unwrap(), Err(ProxyError::Busy));
    assert!(eventually(|| !collected.0.lock().unwrap().is_empty()).await);
    let reported = collected.0.lock().unwrap().clone();
    assert_eq!(reported.len(), 1);
    assert_eq!((reported[0].kind, reported[0].url.as_str(), reported[0].stage), (Kind::Image, IMAGE, FailureStage::Load));
    assert_eq!(reported[0].reason, "the proxy found no free download slot in time");
    assert_eq!(reported[0].download, Some(crate::failures::DownloadCapacity { occupied: 1, limit: 1, oldest_active_ms: Some(40_000), holders: vec![holder(IMAGE, DownloadPriority::Image, 40_000)] }));
    drop(permit);
}

fn holder(url: &str, priority: DownloadPriority, age_ms: u64) -> DownloadHolder {
    DownloadHolder { url_tail: crate::trace::tail(url).to_string(), priority, age_ms, consumers: 1, on_screen: None }
}

fn no_places() -> crate::failures::PlaceVisibility {
    crate::failures::PlaceVisibility::default()
}

#[tokio::test(start_paused = true)]
async fn inv_heal_18_capacity_tracks_grants_drops_and_resize() {
    let slots = super::slots::PrioritySlots::new(2, 0, 8);
    let first = slots.acquire(Priority::Image, "https://o.test/first.jpg", "https://o.test/first.jpg", None).await.unwrap();
    tokio::time::advance(Duration::from_secs(2)).await;
    let second = slots.acquire(Priority::Image, "https://o.test/second.jpg", "https://o.test/second.jpg", None).await.unwrap();
    tokio::time::advance(Duration::from_secs(3)).await;
    drop(first);
    assert_eq!(slots.capacity(&no_places()), crate::failures::DownloadCapacity { occupied: 1, limit: 2, oldest_active_ms: Some(3000), holders: vec![holder("https://o.test/second.jpg", DownloadPriority::Image, 3000)] });
    let third = slots.acquire(Priority::Image, "https://o.test/third.jpg", "https://o.test/third.jpg", None).await.unwrap();
    slots.set_max(1);
    drop(second);
    assert_eq!(slots.capacity(&no_places()), crate::failures::DownloadCapacity { occupied: 1, limit: 1, oldest_active_ms: Some(0), holders: vec![holder("https://o.test/third.jpg", DownloadPriority::Image, 0)] });
    drop(third);
    assert_eq!(slots.capacity(&no_places()), crate::failures::DownloadCapacity { occupied: 0, limit: 1, oldest_active_ms: None, holders: Vec::new() });
}

#[tokio::test(start_paused = true)]
async fn inv_failures_09_busy_failure_names_the_holders() {
    let first = "https://o.test/slow-one.jpg";
    let second = "https://o.test/slow-two.jpg";
    let third = "https://o.test/third.jpg";
    let mut config = config(2);
    config.permit_wait = Duration::from_secs(10);
    config.policy = config.policy.with_timeout(Duration::from_secs(60));
    let (rig, collected, _subscription) = watched_rig(config).await;
    rig.fetcher.route(first, Script::ok(pattern(3000, 1)).hanging());
    rig.fetcher.route(second, Script::ok(pattern(3000, 2)).hanging());
    rig.fetcher.route(third, Script::ok(pattern(3000, 3)));
    let mut holders = Vec::new();
    for url in [first, second] {
        let proxy = rig.proxy.clone();
        holders.push(tokio::spawn(async move { proxy.fetch_bytes(url, &HashMap::new(), 1 << 20).await }));
        assert!(eventually(|| rig.fetcher.calls_for(url) == 1).await);
        tokio::time::advance(Duration::from_secs(1)).await;
    }
    // The holders keep their 60 s origin timeout; the visible request below waits 0 s + permit_wait.
    rig.proxy.inner.set_timeout(Duration::ZERO);
    let proxy = rig.proxy.clone();
    let request = tokio::spawn(async move { proxy.fetch_bytes(third, &HashMap::new(), 1 << 20).await });
    assert!(eventually(|| rig.proxy.inner.image_slots.waiting() == 1).await);
    tokio::time::advance(Duration::from_secs(10)).await;
    assert_eq!(request.await.unwrap(), Err(ProxyError::Busy));
    assert!(eventually(|| !collected.0.lock().unwrap().is_empty()).await);
    let reported = collected.0.lock().unwrap().clone();
    assert_eq!(reported.len(), 1);
    assert_eq!(reported[0].url, third);
    let download = reported[0].download.clone().expect("the busy failure carries the lane");
    assert_eq!((download.occupied, download.limit), (2, 2));
    assert_eq!(download.holders.len(), 2);
    assert_eq!(download.holders.iter().map(|held| held.url_tail.as_str()).collect::<Vec<_>>(), vec![crate::trace::tail(first), crate::trace::tail(second)]);
    assert!(download.holders.iter().all(|held| held.priority == DownloadPriority::Image && held.age_ms > 0));
    assert!(download.holders[0].age_ms > download.holders[1].age_ms);
    assert_eq!(download.oldest_active_ms, Some(download.holders[0].age_ms));
    for holder in holders {
        holder.abort();
    }
}

#[tokio::test(start_paused = true)]
async fn inv_failures_11_consumers_count_waiting_requests() {
    let held = "https://o.test/slow.jpg";
    let others = ["https://o.test/third.jpg", "https://o.test/fourth.jpg"];
    let mut config = config(1);
    config.permit_wait = Duration::from_secs(10);
    config.policy = config.policy.with_timeout(Duration::from_secs(60));
    let (rig, collected, _subscription) = watched_rig(config).await;
    rig.fetcher.route(held, Script::ok(pattern(3000, 1)).hanging());
    for url in others {
        rig.fetcher.route(url, Script::ok(pattern(3000, 2)));
    }
    let waiters: Vec<_> = (0..2)
        .map(|_| {
            let proxy = rig.proxy.clone();
            tokio::spawn(async move { proxy.fetch_bytes(held, &HashMap::new(), 1 << 20).await })
        })
        .collect();
    assert!(eventually(|| rig.fetcher.calls_for(held) == 1).await);
    rig.proxy.inner.set_timeout(Duration::ZERO);
    let busy = |url: &'static str| {
        let proxy = rig.proxy.clone();
        tokio::spawn(async move { proxy.fetch_bytes(url, &HashMap::new(), 1 << 20).await })
    };
    let request = busy(others[0]);
    assert!(eventually(|| rig.proxy.inner.image_slots.waiting() == 1).await);
    tokio::time::advance(Duration::from_secs(10)).await;
    assert_eq!(request.await.unwrap(), Err(ProxyError::Busy));
    let [first, second] = waiters.try_into().unwrap_or_else(|_| unreachable!());
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    let request = busy(others[1]);
    assert!(eventually(|| rig.proxy.inner.image_slots.waiting() == 1).await);
    tokio::time::advance(Duration::from_secs(10)).await;
    assert_eq!(request.await.unwrap(), Err(ProxyError::Busy));
    assert!(eventually(|| collected.0.lock().unwrap().len() == 2).await);
    let reported = collected.0.lock().unwrap().clone();
    let consumers: Vec<Vec<u32>> = reported.iter().map(|failure| failure.download.as_ref().expect("lane").holders.iter().map(|held| held.consumers).collect()).collect();
    assert_eq!(consumers, vec![vec![2], vec![1]]);
    second.abort();
}

#[tokio::test(start_paused = true)]
async fn inv_failures_09_only_a_promoted_prefetch_refusal_is_reported() {
    let mut config = config(1);
    config.permit_wait = Duration::from_secs(10);
    let (rig, collected, _subscription) = watched_rig(config).await;
    let permit = rig.proxy.inner.image_slots.acquire(Priority::Image, "https://o.test/held.jpg", "https://o.test/held.jpg", None).await.unwrap();
    let prefetch = || {
        let proxy = rig.proxy.clone();
        tokio::spawn(async move { proxy.fetch_into_store(IMAGE, &HashMap::new(), Priority::ImagePrefetch, None).await })
    };

    let quiet = prefetch();
    assert!(eventually(|| rig.proxy.inner.image_slots.waiting() == 1).await);
    tokio::time::advance(Duration::from_secs(10)).await;
    assert_eq!(quiet.await.unwrap(), Err(ProxyError::Busy));
    assert_eq!(reported_so_far(&rig.proxy, &collected).await, Vec::new());

    let promoted = prefetch();
    assert!(eventually(|| rig.proxy.inner.image_slots.waiting() == 1).await);
    let visible = rig.proxy.inner.get_or_start(IMAGE, HashMap::new(), Priority::Image);
    assert_eq!(promoted.await.unwrap(), Err(ProxyError::Busy));
    let reported = reported_so_far(&rig.proxy, &collected).await;
    assert_eq!(reported.iter().map(|failure| failure.url.as_str()).collect::<Vec<_>>(), vec![IMAGE]);
    drop(visible);
    drop(permit);
}

#[tokio::test(start_paused = true)]
async fn inv_failures_09_handed_out_grant_keeps_waiter_url() {
    let slots = super::slots::PrioritySlots::new(1, 0, 8);
    let held = slots.acquire(Priority::Playback, "https://o.test/held.mp4", "https://o.test/held.mp4", None).await.unwrap();
    let mut waiter = Box::pin(slots.acquire(Priority::Prefetch, "https://o.test/waiter.mp4", "https://o.test/waiter.mp4", None));
    assert!(futures_util::poll!(waiter.as_mut()).is_pending());
    drop(held);
    let permit = waiter.await.unwrap();
    assert_eq!(slots.capacity(&no_places()).holders, vec![holder("https://o.test/waiter.mp4", DownloadPriority::Prefetch, 0)]);
    drop(permit);
}

#[tokio::test]
async fn inv_failures_11_a_block_download_holder_is_on_screen_by_its_base_identity() {
    let url = "https://o.test/video.mp4";
    let (rig, _collected, _subscription) = watched_rig(config(1)).await;
    rig.fetcher.route(url, Script::ok(pattern(3000, 1)).hanging());
    let places = rig.proxy.failures().places().clone();
    places.attach();
    places.enter(url);
    let subscription = rig.proxy.inner.get_or_start_block(url, 0, None, HashMap::new(), Priority::Playback);
    assert!(eventually(|| rig.fetcher.calls_for(url) == 1).await);
    let on_screen: Vec<Option<bool>> = rig.proxy.inner.slots.capacity(&places).holders.iter().map(|held| held.on_screen).collect();
    assert_eq!(on_screen, vec![Some(true)]);
    drop(subscription);
}

#[tokio::test]
async fn inv_heal_18_non_timeout_failure_has_no_download_capacity() {
    let (rig, collected, _subscription) = watched_rig(config(8)).await;
    rig.fetcher.set_offline(true);
    assert!(within(10, rig.proxy.fetch_bytes(IMAGE, &HashMap::new(), 1 << 20)).await.is_err());
    assert!(eventually(|| !collected.0.lock().unwrap().is_empty()).await);
    let reported = collected.0.lock().unwrap();
    assert_eq!(reported.len(), 1);
    assert_eq!(reported[0].download, None);
}

#[tokio::test(start_paused = true)]
async fn inv_heal_18_player_gets_503_on_permit_timeout() {
    let mut config = config(1);
    config.permit_wait = Duration::from_secs(10);
    let (rig, collected, _subscription) = watched_rig(config).await;
    let url = "https://o.test/video.mp4";
    let permit = rig.proxy.inner.slots.acquire(Priority::Playback, url, url, None).await.unwrap();
    let target = path_of(&rig.proxy.url_for(url, &HashMap::new()).unwrap());
    let port = rig.proxy.port();
    let request = tokio::spawn(async move { super::test_client::get(port, &target).await });
    assert!(eventually(|| rig.proxy.inner.slots.waiting() == 1).await);
    tokio::time::advance(Duration::from_secs(10)).await;
    assert_eq!(request.await.unwrap().status, 503);
    assert!(eventually(|| !collected.0.lock().unwrap().is_empty()).await);
    let reported = collected.0.lock().unwrap();
    assert_eq!(reported.len(), 1);
    assert_eq!((reported[0].kind, reported[0].stage, reported[0].reason.as_str()), (Kind::Video, FailureStage::Load, "the proxy found no free download slot in time"));
    assert_eq!(reported[0].download, Some(crate::failures::DownloadCapacity { occupied: 1, limit: 1, oldest_active_ms: Some(10_000), holders: vec![holder(url, DownloadPriority::Playback, 10_000)] }));
    drop(permit);
}

/// Delivery is ordered per listener, so everything reported before the marker has arrived once the marker has.
pub(super) async fn reported_so_far(proxy: &Proxy, collected: &Collected) -> Vec<MediaFailure> {
    let marker = MediaFailure { kind: Kind::Image, url: "marker".to_string(), stage: FailureStage::Load, reason: String::new(), download: None };
    proxy.failures().report(marker.clone());
    assert!(eventually(|| collected.0.lock().unwrap().contains(&marker)).await);
    let mut reported = collected.0.lock().unwrap();
    reported.retain(|failure| *failure != marker);
    reported.clone()
}

async fn disk_rig(dir: &std::path::Path, limits: Limits) -> (Proxy, Arc<MockFetcher>, Arc<Collected>, crate::api::Subscription) {
    let failures = Arc::new(Failures::default());
    let collected = Arc::new(Collected::default());
    let subscription = failures.subscribe(collected.clone());
    let mut config = config(8);
    config.failures = failures;
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.route(IMAGE, Script::ok(pattern(3000, 1)));
    let store = CacheStore::new(Cache::open(dir, limits), Arc::new(classify_kind));
    let proxy = Proxy::start(config, fetcher.clone(), Arc::new(store)).await.expect("proxy start");
    (proxy, fetcher, collected, subscription)
}

fn delete_stored_files(dir: &std::path::Path) {
    let files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|extension| extension == "bin")).collect();
    assert_eq!(files.len(), 1);
    std::fs::remove_file(&files[0]).unwrap();
}

async fn fetch_image(proxy: &Proxy) -> ImageFetchResult {
    within(10, proxy.fetch_bytes(IMAGE, &HashMap::new(), 1 << 20)).await.expect("the image is delivered")
}

#[tokio::test]
async fn inv_cache_42_a_file_deleted_behind_the_cache_is_downloaded_again_without_a_failure() {
    let dir = tempfile::tempdir().unwrap();
    let (proxy, fetcher, collected, _subscription) = disk_rig(dir.path(), Limits::default()).await;
    assert_eq!(fetch_image(&proxy).await.source, ImageOrigin::Network);
    delete_stored_files(dir.path());

    let again = fetch_image(&proxy).await;

    assert_eq!(reported_so_far(&proxy, &collected).await, Vec::new());
    assert_eq!(again, ImageFetchResult { bytes: pattern(3000, 1), source: ImageOrigin::Network });
    assert_eq!(fetcher.calls(), 2);
    assert_eq!(fetch_image(&proxy).await, ImageFetchResult { bytes: pattern(3000, 1), source: ImageOrigin::Cache });
    assert_eq!(fetcher.calls(), 2);
}

#[tokio::test]
async fn inv_cache_42_two_requests_for_a_deleted_file_share_one_download() {
    let dir = tempfile::tempdir().unwrap();
    let (proxy, fetcher, collected, _subscription) = disk_rig(dir.path(), Limits::default()).await;
    fetch_image(&proxy).await;
    delete_stored_files(dir.path());

    let (first, second) = tokio::join!(fetch_image(&proxy), fetch_image(&proxy));

    assert_eq!(first.bytes, pattern(3000, 1));
    assert_eq!(second.bytes, pattern(3000, 1));
    assert_eq!(fetcher.calls(), 2);
    assert_eq!(reported_so_far(&proxy, &collected).await, Vec::new());
}

async fn refused_reasons(proxy: &Proxy, collected: &Collected) -> Vec<String> {
    assert_eq!(fetch_image(proxy).await, ImageFetchResult { bytes: pattern(3000, 1), source: ImageOrigin::Network });
    reported_so_far(proxy, collected).await.into_iter().map(|failure| failure.reason).collect()
}

#[tokio::test]
async fn inv_failures_01_a_full_cache_names_the_budget_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let (proxy, _fetcher, collected, _subscription) = disk_rig(dir.path(), Limits { budget: 1000, min_budget: 1, ..Limits::default() }).await;

    assert_eq!(refused_reasons(&proxy, &collected).await, vec!["cache append budget".to_string()]);
}

#[tokio::test]
async fn inv_failures_01_a_disk_error_names_only_its_errno() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("cache");
    let (proxy, _fetcher, collected, _subscription) = disk_rig(&root, Limits::default()).await;
    // Waits for the cache to open, then puts a file where its directory was.
    assert_eq!(proxy.inner.store.len(IMAGE).await, None);
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::write(&root, b"").unwrap();
    let errno = std::fs::create_dir_all(&root).unwrap_err().raw_os_error().expect("a system error");

    assert_eq!(refused_reasons(&proxy, &collected).await, vec![format!("cache begin io errno {errno}")]);
}

#[derive(Default)]
struct VanishingStore {
    inner: MemoryStore,
    gone_reads: AtomicUsize,
    short_reads: AtomicUsize,
    lookups: AtomicUsize,
    reads: AtomicUsize,
}

fn take_one(counter: &AtomicUsize) -> bool {
    counter.try_update(Ordering::SeqCst, Ordering::SeqCst, |left| left.checked_sub(1)).is_ok()
}

#[async_trait]
impl ByteStore for VanishingStore {
    async fn open_reader(&self, key: &str) -> Option<Box<dyn StoreReader>> {
        self.inner.open_reader(key).await
    }

    async fn len(&self, key: &str) -> Option<u64> {
        self.inner.len(key).await
    }

    async fn contains(&self, key: &str) -> bool {
        self.lookups.fetch_add(1, Ordering::SeqCst);
        self.inner.contains(key).await
    }

    async fn get_range(&self, key: &str, start: u64, len: u64) -> Option<Vec<u8>> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if take_one(&self.gone_reads) {
            return None;
        }
        let len = if take_one(&self.short_reads) { len / 2 } else { len };
        self.inner.get_range(key, start, len).await
    }

    async fn meta(&self, key: &str) -> Option<Meta> {
        self.inner.meta(key).await
    }

    async fn begin_write(&self, key: &str, meta: Meta) -> Option<Box<dyn StoreWriter>> {
        self.inner.begin_write(key, meta).await
    }

    async fn remove(&self, key: &str) {
        self.inner.remove(key).await;
    }
}

async fn vanishing_rig(store: VanishingStore, ledger: Ledger) -> (Proxy, Arc<VanishingStore>, Arc<MockFetcher>, Arc<Collected>, crate::api::Subscription) {
    let failures = Arc::new(Failures::default());
    let collected = Arc::new(Collected::default());
    let subscription = failures.subscribe(collected.clone());
    let mut config = config(8);
    config.failures = failures;
    config.ledger = ledger;
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.route(IMAGE, Script::ok(pattern(3000, 1)));
    let store = Arc::new(store);
    let proxy = Proxy::start(config, fetcher.clone(), store.clone()).await.expect("proxy start");
    (proxy, store, fetcher, collected, subscription)
}

#[tokio::test]
async fn inv_cache_42_a_file_that_keeps_vanishing_reports_once_and_still_delivers() {
    let store = VanishingStore { gone_reads: AtomicUsize::new(2), ..VanishingStore::default() };
    let (proxy, store, fetcher, collected, _subscription) = vanishing_rig(store, Ledger::unbounded()).await;

    assert_eq!(fetch_image(&proxy).await, ImageFetchResult { bytes: pattern(3000, 1), source: ImageOrigin::Network });

    let reported = reported_so_far(&proxy, &collected).await;
    assert_eq!(reported.len(), 1);
    assert_eq!((reported[0].stage, reported[0].reason.as_str()), (FailureStage::Store, "the stored response could not be read"));
    assert_eq!(store.reads.load(Ordering::SeqCst), 2);
    assert_eq!(fetcher.calls(), 2);
}

#[tokio::test]
async fn inv_cache_42_a_partly_read_entry_is_never_delivered() {
    let store = VanishingStore { short_reads: AtomicUsize::new(1), ..VanishingStore::default() };
    store.inner.seed(IMAGE, &pattern(3000, 1));
    let (proxy, _store, fetcher, collected, _subscription) = vanishing_rig(store, Ledger::unbounded()).await;

    assert_eq!(fetch_image(&proxy).await.bytes, pattern(3000, 1));

    assert_eq!(reported_so_far(&proxy, &collected).await, Vec::new());
    assert_eq!(fetcher.calls(), 0);
}

#[tokio::test]
async fn inv_cache_42_a_memory_refusal_names_itself() {
    let store = VanishingStore::default();
    store.inner.seed(IMAGE, &pattern(3000, 1));
    let ledger = Ledger::new(1000);
    let (proxy, store, _fetcher, collected, _subscription) = vanishing_rig(store, ledger.clone()).await;

    let fetched = within(10, proxy.fetch_bytes(IMAGE, &HashMap::new(), 1 << 20)).await;

    assert!(fetched.is_err());
    let reported = reported_so_far(&proxy, &collected).await;
    assert_eq!(reported.len(), 2);
    assert_eq!((reported[0].stage, reported[0].reason.as_str()), (FailureStage::Store, "the stored response did not fit the memory budget in time"));
    assert_eq!(reported[1].stage, FailureStage::Load);
    assert_eq!(store.lookups.load(Ordering::SeqCst), 1);
    assert_eq!(ledger.used_by(Owner::ProxyBuffer), 0);
}
