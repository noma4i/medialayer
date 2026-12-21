use super::*;
use crate::cache::{classify_kind, Cache, CacheStore, SystemClock};
use crate::fetch::mock::{MockFetcher, Script};
use crate::limits::Limits;
use crate::proxy::{ByteStore, Config, Proxy};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

const MASTER: &str = "https://o.test/hls/master.m3u8";
const MEDIA: &str = "https://o.test/hls/v0/index.m3u8";
const INIT: &str = "https://o.test/hls/v0/init.mp4";
const SEGMENT_0: &str = "https://o.test/hls/v0/s0.m4s";
const SEGMENT_1: &str = "https://o.test/hls/v0/s1.m4s";

struct HeldFetcher {
    inner: Arc<MockFetcher>,
    started: tokio::sync::Notify,
    release: tokio::sync::Semaphore,
}

#[async_trait::async_trait]
impl crate::fetch::Fetcher for HeldFetcher {
    async fn fetch(&self, request: crate::fetch::Request) -> Result<crate::fetch::Response, crate::fetch::FetchError> {
        self.started.notify_one();
        crate::test_signal::fire();
        let _ = self.release.acquire().await;
        self.inner.fetch(request).await
    }
}

#[tokio::test]
async fn inv_prefetch_06_an_hls_source_lands_in_the_disk_cache_through_the_proxy_up_to_the_chunks_of_its_distance() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::open(dir.path(), Limits::default());
    cache.ready().await;
    let store: Arc<dyn ByteStore> = Arc::new(CacheStore::new(cache.clone(), Arc::new(classify_kind)));
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.route(MASTER, Script::ok(b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=900\nv0/index.m3u8\n".to_vec()));
    fetcher.route(
        MEDIA,
        Script::ok(b"#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:2.0,\ns0.m4s\n#EXTINF:2.0,\ns1.m4s\n#EXT-X-ENDLIST\n".to_vec()),
    );
    fetcher.route(INIT, Script::ok(vec![1; 64]));
    fetcher.route(SEGMENT_0, Script::ok(vec![2; 4000]).chunked(1000));
    fetcher.route(SEGMENT_1, Script::ok(vec![3; 4000]));
    let proxy = Proxy::start(Config::default(), fetcher.clone(), store.clone()).await.unwrap();
    let limits = Limits { leading_chunks: crate::limits::LeadingChunks::new(&[1]).unwrap(), ..Limits::default() };
    let prefetcher = Prefetcher::new(
        Arc::new(ProxyLoader::new(proxy)),
        &limits,
        PrefetchLedger::new(Duration::from_secs(60), 100),
        Arc::new(SystemClock),
    );
    let mut events = prefetcher.settled();

    let video = Source { url: MASTER.to_string(), headers: HashMap::new(), kind: SourceKind::Video, strategy: CacheStrategy::Window };
    prefetcher.set_window(0, vec![None, None, Some(video)]);
    let settled = tokio::time::timeout(Duration::from_secs(5), events.recv()).await.unwrap().unwrap();

    assert_eq!(settled.outcome, Outcome::Loaded);
    for key in [MASTER, MEDIA, INIT, SEGMENT_0] {
        assert!(cache.contains(key).await, "{key}");
    }
    assert_eq!(cache.get(SEGMENT_0).await, Some(vec![2; 4000]));
    assert!(!cache.contains(SEGMENT_1).await);
    assert_eq!(fetcher.calls_for(SEGMENT_1), 0);
}

#[tokio::test]
async fn inv_proxy_51_prefetch_of_a_master_asks_only_the_first_variant_playlist() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::open(dir.path(), Limits::default());
    cache.ready().await;
    let store: Arc<dyn ByteStore> = Arc::new(CacheStore::new(cache.clone(), Arc::new(classify_kind)));
    let fetcher = Arc::new(MockFetcher::new());
    let others = ["https://o.test/hls/v1/index.m3u8", "https://o.test/hls/v2/index.m3u8"];
    fetcher.route(MASTER, Script::ok(format!("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=900\nv0/index.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=600\n{}\n#EXT-X-STREAM-INF:BANDWIDTH=300\n{}\n", others[0], others[1]).into_bytes()));
    fetcher.route(MEDIA, Script::ok(b"#EXTM3U\n#EXTINF:2.0,\ns0.m4s\n#EXT-X-ENDLIST\n".to_vec()));
    fetcher.route(SEGMENT_0, Script::ok(vec![2; 4000]));
    let config = Config { adaptive_bitrate: true, ..Config::default() };
    let proxy = Proxy::start(config, fetcher.clone(), store).await.unwrap();
    let prefetcher = Prefetcher::new(
        Arc::new(ProxyLoader::new(proxy)),
        &Limits::default(),
        PrefetchLedger::new(Duration::from_secs(60), 100),
        Arc::new(SystemClock),
    );
    let mut events = prefetcher.settled();

    let video = Source { url: MASTER.to_string(), headers: HashMap::new(), kind: SourceKind::Video, strategy: CacheStrategy::Window };
    prefetcher.set_window(0, vec![None, None, Some(video)]);
    let settled = tokio::time::timeout(Duration::from_secs(5), events.recv()).await.unwrap().unwrap();

    assert_eq!(settled.outcome, Outcome::Loaded);
    assert_eq!(fetcher.calls_for(MEDIA), 1);
    assert_eq!(others.map(|url| fetcher.calls_for(url)), [0, 0]);
}

#[tokio::test]
async fn inv_prefetch_06_the_first_block_of_an_mp4_lands_as_one_ranged_block_not_the_whole_file() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::open(dir.path(), Limits::default());
    cache.ready().await;
    let store: Arc<dyn ByteStore> = Arc::new(CacheStore::new(cache.clone(), Arc::new(classify_kind)));
    let fetcher = Arc::new(MockFetcher::new());
    let url = "https://o.test/clip.mp4";
    fetcher.route(url, Script::ok(vec![7; 3 * 1024 * 1024]));
    let proxy = Proxy::start(Config::default(), fetcher.clone(), store.clone()).await.unwrap();
    let loader = ProxyLoader::new(proxy);

    loader.load_first_block(url, &HashMap::new(), crate::proxy::Priority::Prefetch).await.unwrap();

    assert_eq!(fetcher.requests().iter().map(|request| request.range).collect::<Vec<_>>(), vec![Some((0, Some(1024 * 1024 - 1)))]);
    assert!(cache.contains("https://o.test/clip.mp4#0").await);
    assert!(!cache.contains(url).await);
}

#[tokio::test]
async fn inv_proxy_05_a_prefetch_of_a_chunk_the_player_is_reading_joins_its_flight_and_downloads_it_once() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::open(dir.path(), Limits::default());
    cache.ready().await;
    let store: Arc<dyn ByteStore> = Arc::new(CacheStore::new(cache.clone(), Arc::new(classify_kind)));
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.route(SEGMENT_0, Script::ok(vec![2; 4000]).chunked(500));
    let held = Arc::new(HeldFetcher { inner: fetcher.clone(), started: tokio::sync::Notify::new(), release: tokio::sync::Semaphore::new(0) });
    let proxy = Proxy::start(Config::default(), held.clone(), store).await.unwrap();
    let port = proxy.port();
    let parsed = url::Url::parse(&proxy.url_for(SEGMENT_0, &HashMap::new()).unwrap()).unwrap();
    let target = format!("{}?{}", parsed.path(), parsed.query().unwrap_or_default());
    let loader = ProxyLoader::new(proxy);

    let player = tokio::spawn(async move { crate::proxy::test_client::get(port, &target).await });
    tokio::time::timeout(Duration::from_secs(5), held.started.notified()).await.expect("player did not start fetching");
    let headers = HashMap::new();
    let progress = tokio::sync::Notify::new();
    let prefetch = loader.load(SEGMENT_0, &headers, crate::proxy::Priority::Prefetch, &progress);
    tokio::pin!(prefetch);
    assert!(futures_util::poll!(prefetch.as_mut()).is_pending());
    held.release.close();
    let bytes = prefetch.await.unwrap();
    let reply = player.await.unwrap();

    assert_eq!((reply.status, reply.body.len(), bytes), (200, 4000, 4000));
    assert_eq!(fetcher.calls_for(SEGMENT_0), 1);
}
