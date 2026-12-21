use super::memory_store::MemoryStore;
use super::*;
use crate::fetch::mock::{MockFetcher, Script};

const URL: &str = "https://o.test/blocked.mp4";

#[tokio::test]
async fn inv_proxy_36_a_slow_rejection_body_stops_when_the_last_consumer_leaves() {
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.route(URL, Script::ok(vec![1; 100]).status(403).chunk_delay(Duration::from_secs(3600)));
    let proxy = Proxy::start(Config::default(), fetcher.clone(), Arc::new(MemoryStore::new())).await.unwrap();

    let subscription = proxy.inner.get_or_start(URL, HashMap::new(), Priority::Playback);
    assert!(super::proxy_harness::eventually(|| fetcher.calls_for(URL) == 1).await);
    assert_eq!(fetcher.calls_for(URL), 1);
    drop(subscription);

    assert!(super::proxy_harness::eventually(|| proxy.live_tasks() == 0 && proxy.inner.slots.in_use() == 0).await);
}

#[tokio::test]
async fn inv_image_122_attempt_releases_rejected_body() {
    let (a, b) = ("https://o.test/a.jpg", "https://o.test/b.jpg");
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.route(a, Script::ok(vec![1; 65536]).status(503));
    fetcher.route(b, Script::ok(vec![2; 8]));
    let proxy = Proxy::start(Config::default(), fetcher.clone(), Arc::new(MemoryStore::new())).await.unwrap();
    let attempt = Attempt::new();
    let headers = HashMap::new();

    for _ in 0..2 {
        let shown = proxy.fetch_shown_into_store(a, &headers, Priority::Image, None, Some(&attempt)).await;
        assert_eq!(shown, Err(ProxyError::Status(503)));
    }
    assert_eq!(fetcher.calls_for(a), 1);
    assert!(super::proxy_harness::eventually(|| proxy.live_tasks() == 0).await);
    let retained = attempt.retained_body();
    let other = proxy.fetch_shown_into_store(b, &headers, Priority::ImagePrefetch, None, Some(&attempt)).await;
    let stored = proxy.stored_len(b, &headers).await;
    proxy.stop().await;

    assert_eq!((retained, other, stored), (0, Ok(ImageOrigin::Network), Some(8)), "(retained body bytes, the load of another key)");
}
