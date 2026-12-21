use super::memory_store::{Failure, MemoryStore};
use super::test_client::{get, open, read_at_least, request};
use super::inner::{ParkedWriter, Representation};
use super::*;
use crate::fetch::mock::{MockFetcher, Script};
use crate::fetch::{FetchError, Fetcher, Request, Response};
use async_trait::async_trait;
use bytes::Bytes;
use futures_util::{stream, StreamExt};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use super::proxy_harness::*;

const FILE: &str = "https://o.test/seg.ts";
const TOTAL: usize = 4_653_752;
const CUT: usize = 737_046;
const REST: Option<(u64, Option<u64>)> = Some((737_046, Some(4_653_751)));

/// The first answer stops after `CUT` bytes and stays open. `rewrite` replaces headers of later answers.
struct Stalling {
    origin: MockFetcher,
    stalled: AtomicBool,
    rewrite: Mutex<Option<(&'static str, &'static str)>>,
}

#[async_trait]
impl Fetcher for Stalling {
    async fn fetch(&self, request: Request) -> Result<Response, FetchError> {
        let mut response = self.origin.fetch(request).await?;
        if !self.stalled.swap(true, Ordering::SeqCst) {
            let head = Bytes::from(pattern(CUT, 3));
            response.body = stream::iter([Ok(head)]).chain(stream::pending()).boxed();
        } else if let Some((name, value)) = *self.rewrite.lock().unwrap() {
            response.headers.insert(name.to_string(), value.to_string());
        }
        Ok(response)
    }
}

struct Cut {
    proxy: Proxy,
    fetcher: Arc<Stalling>,
    store: MemoryStore,
    target: String,
}

impl Cut {
    async fn start() -> Cut {
        Cut::tagged("\"v1\"").await
    }

    async fn tagged(etag: &str) -> Cut {
        let origin = MockFetcher::new();
        origin.route(FILE, Script::ok(pattern(TOTAL, 3)).header("ETag", etag));
        let fetcher = Arc::new(Stalling { origin, stalled: AtomicBool::new(false), rewrite: Mutex::new(None) });
        let store = MemoryStore::new();
        let proxy = Proxy::start(config(8), fetcher.clone(), Arc::new(store.clone())).await.unwrap();
        let target = path_of(&proxy.url_for(FILE, &HashMap::new()).unwrap());
        Cut { proxy, fetcher, store, target }
    }

    /// A whole request leaves after its first bytes, with `before_leaving` run while the download is live.
    async fn cancel_whole(&self, before_leaving: impl FnOnce(&Proxy)) {
        let mut stream = open(self.proxy.port(), "GET", &self.target, &[]).await;
        read_at_least(&mut stream, 1).await;
        before_leaving(&self.proxy);
        drop(stream);
        assert!(eventually(|| self.proxy.live_tasks() == 0).await);
    }

    async fn rest(&self) -> super::test_client::Reply {
        request(self.proxy.port(), "GET", &self.target, &[("Range", "bytes=737046-")]).await
    }

    fn ranges(&self) -> Vec<Option<(u64, Option<u64>)>> {
        self.fetcher.origin.requests().iter().map(|request| request.range).collect()
    }

    async fn assert_rest(&self) {
        let reply = self.rest().await;
        assert_eq!((reply.status, reply.header("content-range")), (206, Some("bytes 737046-4653751/4653752")));
        assert!(reply.body == pattern(TOTAL, 3)[CUT..], "body of {} bytes differs", reply.body.len());
    }
}

#[tokio::test]
async fn inv_proxy_43_a_cancelled_whole_download_continues_from_its_last_byte() {
    let cut = Cut::start().await;
    cut.cancel_whole(|_| {}).await;
    cut.assert_rest().await;

    assert_eq!(cut.ranges(), vec![None, REST]);
    let condition = cut.fetcher.origin.requests()[1].headers.get("If-Range").cloned();
    assert_eq!(condition.as_deref(), Some("\"v1\""));
    assert!(eventually(|| cut.store.bytes(FILE).is_some_and(|data| data == pattern(TOTAL, 3))).await);
}

#[tokio::test]
async fn inv_proxy_43_a_seek_elsewhere_uses_blocks_and_keeps_the_cancelled_prefix() {
    let cut = Cut::start().await;
    cut.cancel_whole(|_| {}).await;
    let seek = request(cut.proxy.port(), "GET", &cut.target, &[("Range", "bytes=3000000-3000099")]).await;
    assert_eq!((seek.status, seek.body), (206, pattern(TOTAL, 3)[3_000_000..3_000_100].to_vec()));
    cut.assert_rest().await;

    assert_eq!(cut.ranges().last(), Some(&REST));
}

#[tokio::test]
async fn inv_proxy_43_a_remainder_that_does_not_match_the_prefix_drops_it() {
    for rewrite in [
        ("Content-Range", "bytes 737045-4653751/4653752"),
        ("Content-Range", "bytes 737046-4653750/4653752"),
        ("Content-Range", "bytes 737046-4653751/4653753"),
        ("ETag", "\"v2\""),
        ("ETag", "W/\"v1\""),
    ] {
        let cut = Cut::start().await;
        cut.cancel_whole(|_| {}).await;
        *cut.fetcher.rewrite.lock().unwrap() = Some(rewrite);

        assert_eq!(cut.rest().await.status, 502, "{rewrite:?}");
        assert!(eventually(|| cut.store.open_writers() == 0 && cut.store.count() == 0).await, "{rewrite:?}");
    }
}

#[tokio::test]
async fn inv_proxy_43_an_origin_that_answers_the_whole_object_restarts_from_zero() {
    let cut = Cut::start().await;
    cut.cancel_whole(|_| {}).await;
    cut.fetcher.origin.route(FILE, Script::ok(pattern(TOTAL, 3)).ignoring_range());
    cut.assert_rest().await;

    assert_eq!(cut.ranges(), vec![None, REST]);
    assert!(eventually(|| cut.store.bytes(FILE).is_some_and(|data| data == pattern(TOTAL, 3))).await);
}

#[tokio::test]
async fn inv_proxy_43_a_weak_or_unquoted_validator_is_not_sent_in_if_range() {
    for etag in ["W/\"v1\"", "v1"] {
        let cut = Cut::tagged(etag).await;
        cut.cancel_whole(|_| {}).await;
        cut.assert_rest().await;

        assert_eq!(cut.fetcher.origin.requests()[1].headers.get("If-Range"), None, "{etag}");
    }
}

#[tokio::test]
async fn inv_proxy_06_a_retired_download_takes_no_client_and_cannot_park_over_its_replacement() {
    let rig = rig().await;
    rig.fetcher.route(FILE, Script::ok(pattern(10, 0)).hanging());
    let inner = rig.proxy.inner.clone();
    let headers = HashMap::new();
    let current = || inner.flights.lock().unwrap().get(FILE).cloned().unwrap();
    let parked = |written| ParkedWriterOf { rig: &rig, written };

    let first = inner.get_or_start(FILE, headers.clone(), Priority::Playback);
    let old = current();
    drop(first);
    assert!(inner.retire_if_abandoned(&old));
    assert!(inner.existing_flight(FILE, &headers).is_none());
    let _second = inner.get_or_start(FILE, headers.clone(), Priority::Playback);
    let new = current();
    assert!(!Arc::ptr_eq(&old, &new));

    inner.park(&new, parked(5).writer().await);
    inner.park(&old, parked(1).writer().await);
    assert_eq!(inner.parked_whole(FILE).map(|(written, _)| written), Some(5));
}

struct ParkedWriterOf<'a> {
    rig: &'a Rig,
    written: u64,
}

impl ParkedWriterOf<'_> {
    async fn writer(self) -> ParkedWriter {
        let writer = self.rig.store.begin_write(FILE, Meta::default()).await.unwrap();
        let whole = Representation { total: 10, content_type: None, etag: None };
        ParkedWriter { writer, written: self.written, whole: Some(whole) }
    }
}

#[tokio::test]
async fn inv_proxy_43_stopping_the_proxy_releases_the_cancelled_prefix() {
    let cut = Cut::start().await;
    cut.cancel_whole(|_| {}).await;
    assert_eq!((cut.store.open_writers(), cut.store.count()), (1, 1));
    cut.proxy.stop().await;

    assert_eq!((cut.store.open_writers(), cut.store.count()), (0, 0));
}

#[tokio::test]
async fn inv_proxy_43_a_purge_before_or_after_the_cancellation_leaves_no_prefix() {
    for purge_while_live in [true, false] {
        let cut = Cut::start().await;
        cut.cancel_whole(|proxy| {
            if purge_while_live {
                proxy.forget_downloads(Some(FILE));
            }
        })
        .await;
        if !purge_while_live {
            cut.proxy.forget_downloads(None);
        }
        assert_eq!(cut.store.open_writers(), 0, "{purge_while_live}");
        cut.assert_rest().await;

        assert!(!cut.ranges().contains(&REST), "{purge_while_live} {:?}", cut.ranges());
    }
}

#[tokio::test(start_paused = true)]
async fn inv_proxy_12_a_master_playlist_without_endlist_survives_a_restart_and_plays_offline() {
    let store = MemoryStore::new();
    let master = "https://o.test/live/master.m3u8";
    let first_fetcher = Arc::new(MockFetcher::new());
    first_fetcher.route(master, Script::ok(b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nhttps://o.test/live/media.m3u8\n".to_vec()));
    let mut short_ttl = config(8);
    short_ttl.playlist_ttl = Duration::from_millis(50);
    let first = Proxy::start(short_ttl.clone(), first_fetcher.clone(), Arc::new(store.clone())).await.unwrap();
    let online = get(first.port(), &path_of(&first.url_for(master, &HashMap::new()).unwrap())).await;
    first.stop().await;
    tokio::time::advance(Duration::from_millis(150)).await;

    let offline = Arc::new(MockFetcher::new());
    offline.set_offline(true);
    let second = Proxy::start(short_ttl, offline.clone(), Arc::new(store)).await.unwrap();
    let replay = get(second.port(), &path_of(&second.url_for(master, &HashMap::new()).unwrap())).await;
    assert_eq!((replay.status, replay.body), (200, online.body));
    assert_eq!(offline.calls(), 0);
}

#[tokio::test]
async fn inv_proxy_02_a_store_failure_at_any_step_never_cuts_playback_for_any_joined_client() {
    for failure in [Failure::Begin, Failure::Append(1), Failure::Append(4), Failure::Commit] {
        let rig = rig().await;
        rig.store.fail_at(Some(failure));
        rig.fetcher.route(
            "https://o.test/big.mp4",
            Script::ok(pattern(5000, 9)).chunked(500).chunk_delay(Duration::from_millis(5)),
        );
        let target = path_of(&rig.proxy.url_for("https://o.test/big.mp4", &HashMap::new()).unwrap());
        let port = rig.proxy.port();
        let clients: Vec<_> = (0..3)
            .map(|_| tokio::spawn({ let target = target.clone(); async move { get(port, &target).await } }))
            .collect();
        for client in clients {
            let reply = within(10, client).await.unwrap();
            assert_eq!((reply.status, reply.body.len()), (200, 5000), "{failure:?}");
            assert_eq!(reply.body, pattern(5000, 9), "{failure:?}");
        }
        assert!(eventually(|| rig.store.open_writers() == 0 && rig.store.count() == 0).await, "{failure:?}");
        assert_eq!(rig.proxy.live_tasks(), 0, "{failure:?}");
    }
}

#[tokio::test]
async fn inv_proxy_02_a_store_failure_inside_a_block_never_cuts_a_range() {
    for failure in [Failure::Begin, Failure::Append(2), Failure::Commit] {
        let rig = rig_with(block_config(1000)).await;
        rig.store.fail_at(Some(failure));
        let data = pattern(4500, 5);
        rig.fetcher.route("https://o.test/r.mp4", Script::ok(data.clone()).chunked(250));
        let target = path_of(&rig.proxy.url_for("https://o.test/r.mp4", &HashMap::new()).unwrap());
        let reply = request(rig.proxy.port(), "GET", &target, &[("Range", "bytes=1500-3499")]).await;
        assert_eq!((reply.status, reply.header("content-range")), (206, Some("bytes 1500-3499/4500")), "{failure:?}");
        assert_eq!(reply.body, data[1500..3500], "{failure:?}");
    }
}

#[tokio::test]
async fn inv_proxy_01_registered_headers_reach_the_streams_own_urls_and_no_other_url_of_the_host() {
    let rig = rig().await;
    hls_origin(&rig);
    rig.fetcher.route("https://o.test/hls/other.mp4", Script::ok(pattern(10, 0)));
    let token = |value: &str| HashMap::from([("Authorization".to_string(), value.to_string())]);
    let media = rig.proxy.url_for(MEDIA, &token("token-stream")).unwrap();
    let other = rig.proxy.url_for("https://o.test/hls/other.mp4", &token("token-other")).unwrap();
    let port = rig.proxy.port();

    let playlist = get(port, &path_of(&media)).await;
    for line in media_lines(&playlist) {
        get(port, &follow(&media, &line)).await;
    }
    get(port, &path_of(&other)).await;

    let seen = |url: &str| {
        let request = rig.fetcher.requests().into_iter().find(|request| request.url == url).unwrap();
        request.headers.get("Authorization").cloned()
    };
    assert_eq!(seen(SEGMENT_ABSOLUTE).as_deref(), Some("token-stream"));
    assert_eq!(seen(SEGMENT_RELATIVE).as_deref(), Some("token-stream"));
    assert_eq!(seen("https://o.test/hls/other.mp4").as_deref(), Some("token-other"));
}

#[tokio::test]
async fn inv_proxy_06_abandoning_a_block_prefetch_cancels_its_download() {
    let rig = rig_with(block_config(1000)).await;
    rig.fetcher.route("https://o.test/r.mp4", Script::ok(pattern(4500, 1)).chunked(50).chunk_delay(Duration::from_millis(10)));
    let owner = tokio::spawn({
        let proxy = rig.proxy.clone();
        async move { proxy.fetch_first_block("https://o.test/r.mp4", &HashMap::new(), Priority::Prefetch).await }
    });
    assert!(eventually(|| rig.store.open_writers() == 1).await);
    owner.abort();
    assert!(eventually(|| rig.proxy.live_tasks() == 0).await);
    assert_eq!((rig.store.bytes("https://o.test/r.mp4#0"), rig.store.commits()), (None, 0));
}

#[tokio::test]
async fn inv_proxy_43_a_block_cut_by_the_origin_keeps_its_bytes_and_the_next_attempt_asks_only_for_the_rest() {
    let rig = rig_with(block_config(1000)).await;
    let data = pattern(4500, 3);
    rig.fetcher.route("https://o.test/r.mp4", Script::ok(data.clone()).chunked(100).cut_after(400));

    let mut attempts = Vec::new();
    for _ in 0..3 {
        attempts.push(rig.proxy.fetch_first_block("https://o.test/r.mp4", &HashMap::new(), Priority::Prefetch).await.is_ok());
    }

    let ranges: Vec<_> = rig.fetcher.requests().into_iter().map(|request| request.range).collect();
    assert_eq!(attempts, vec![false, false, true], "{ranges:?}");
    assert_eq!(ranges, vec![Some((0, Some(999))), Some((400, Some(999))), Some((800, Some(999)))]);
    assert_eq!(rig.store.bytes("https://o.test/r.mp4#0"), Some(data[..1000].to_vec()));
}

#[tokio::test]
async fn inv_proxy_43_purging_the_source_drops_its_kept_bytes() {
    let rig = rig_with(block_config(1000)).await;
    rig.fetcher.route("https://o.test/r.mp4", Script::ok(pattern(4500, 4)).chunked(100).cut_after(100));
    let _ = rig.proxy.fetch_block_into_store("https://o.test/r.mp4", 1, &HashMap::new(), Priority::Prefetch).await;
    rig.fetcher.route("https://o.test/r.mp4", Script::ok(pattern(4500, 4)).chunked(100));

    rig.proxy.forget_downloads(Some("https://o.test/r.mp4"));
    rig.proxy.fetch_block_into_store("https://o.test/r.mp4", 1, &HashMap::new(), Priority::Prefetch).await.unwrap();

    let last = rig.fetcher.requests().last().map(|request| request.range);
    assert_eq!(last, Some(Some((1000, Some(1999)))));
}

#[tokio::test]
async fn inv_proxy_06_a_range_dropped_mid_block_lets_the_block_finish_for_the_next_range() {
    let rig = rig_with(block_config(1000)).await;
    let data = pattern(4500, 2);
    rig.fetcher.route("https://o.test/r.mp4", Script::ok(data.clone()).chunked(100).chunk_delay(Duration::from_millis(10)));
    let target = path_of(&rig.proxy.url_for("https://o.test/r.mp4", &HashMap::new()).unwrap());
    let mut stream = open(rig.proxy.port(), "GET", &target, &[("Range", "bytes=1100-1299")]).await;
    read_at_least(&mut stream, 300).await;
    drop(stream);
    assert!(eventually(|| rig.store.bytes("https://o.test/r.mp4#1").is_some()).await);
    assert_eq!(rig.store.bytes("https://o.test/r.mp4#1"), Some(data[1000..2000].to_vec()));
    assert!(eventually(|| rig.proxy.live_tasks() == 0).await);
}

#[tokio::test]
async fn inv_proxy_07_dropping_the_last_proxy_closes_the_listener_connections_and_downloads() {
    let rig = rig().await;
    rig.fetcher.route(
        "https://o.test/slow.mp4",
        Script::filled(10 * 1024 * 1024).chunked(16 * 1024).chunk_delay(Duration::from_millis(5)),
    );
    let target = path_of(&rig.proxy.url_for("https://o.test/slow.mp4", &HashMap::new()).unwrap());
    let port = rig.proxy.port();
    let mut stream = open(port, "GET", &target, &[]).await;
    read_at_least(&mut stream, 32 * 1024).await;
    let Rig { proxy, store, .. } = rig;
    let clone = proxy.clone();
    drop(proxy);
    assert_eq!(store.open_writers(), 1);
    drop(clone);

    assert!(eventually(|| store.open_writers() == 0 && store.count() == 0).await);
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_err());
}
