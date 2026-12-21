use super::failure_tests::{reported_so_far, watched_rig, Collected};
use super::proxy_harness::*;
use super::slots::Permit;
use super::*;
use crate::failures::MediaFailure;
use crate::fetch::mock::Script;
use bytes::Bytes;
use futures_util::StreamExt;
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio::time::Instant;

const FIRST: &str = "https://o.test/first.jpg";
const SECOND: &str = "https://o.test/second.jpg";
const THIRD: &str = "https://o.test/third.jpg";
const FOURTH: &str = "https://o.test/fourth.jpg";
const FIFTH: &str = "https://o.test/fifth.jpg";

type Fetched = JoinHandle<Result<ImageFetchResult, ProxyError>>;

/// Two image slots, the origin timeout and permit wait of the shipped defaults.
async fn lane_rig() -> (Rig, std::sync::Arc<Collected>, crate::api::Subscription) {
    let mut config = config(2);
    config.permit_wait = Duration::from_secs(10);
    config.policy = config.policy.with_timeout(Duration::from_secs(30));
    watched_rig(config).await
}

fn visible(rig: &Rig, url: &'static str) -> Fetched {
    let proxy = rig.proxy.clone();
    tokio::spawn(async move { proxy.fetch_bytes(url, &HashMap::new(), 1 << 20).await })
}

fn prefetch(rig: &Rig, url: &'static str) -> JoinHandle<Result<ImageOrigin, ProxyError>> {
    let proxy = rig.proxy.clone();
    tokio::spawn(async move { proxy.fetch_into_store(url, &HashMap::new(), Priority::ImagePrefetch, None).await })
}

fn body(seed: u8) -> Script {
    Script::ok(pattern(8, seed))
}

fn network(bytes: Vec<u8>) -> Result<ImageFetchResult, ProxyError> {
    Ok(ImageFetchResult { bytes, source: ImageOrigin::Network })
}

async fn started(rig: &Rig, url: &str) {
    assert!(eventually(|| rig.fetcher.calls_for(url) == 1).await);
}

async fn queued(rig: &Rig, count: usize) {
    assert!(eventually(|| rig.proxy.inner.image_slots.waiting() == count).await);
}

/// Both slots taken by downloads of `first` and `second`.
async fn two_holders(rig: &Rig, first: Script, second: Script) -> (Fetched, Fetched) {
    rig.fetcher.route(FIRST, first);
    rig.fetcher.route(SECOND, second);
    let holders = (visible(rig, FIRST), visible(rig, SECOND));
    started(rig, FIRST).await;
    started(rig, SECOND).await;
    holders
}

async fn raw_permits(rig: &Rig) -> [Permit; 2] {
    let slots = &rig.proxy.inner.image_slots;
    let first = slots.acquire(Priority::Image, FIRST, FIRST, None).await.unwrap();
    let second = slots.acquire(Priority::Image, SECOND, SECOND, None).await.unwrap();
    [first, second]
}

async fn until(start: Instant, millis: u64) {
    tokio::time::sleep_until(start + Duration::from_millis(millis)).await;
}

fn summary(reported: &[MediaFailure]) -> Vec<(&str, &str)> {
    let mut summary: Vec<_> = reported.iter().map(|failure| (failure.url.as_str(), failure.reason.as_str())).collect();
    summary.sort();
    summary
}

#[tokio::test(start_paused = true)]
async fn inv_proxy_49_a_visible_image_waits_past_the_permit_wait_for_a_slow_holder() {
    let (rig, collected, _subscription) = lane_rig().await;
    rig.fetcher.route(THIRD, body(3));
    let (first, second) = two_holders(&rig, body(1).head_delay(Duration::from_millis(13_578)), body(2).head_delay(Duration::from_secs(25))).await;
    let third = visible(&rig, THIRD);
    queued(&rig, 1).await;

    assert_eq!(third.await.unwrap(), network(pattern(8, 3)));
    assert_eq!(first.await.unwrap(), network(pattern(8, 1)));
    assert_eq!(second.await.unwrap(), network(pattern(8, 2)));
    assert_eq!([FIRST, SECOND, THIRD].map(|url| rig.fetcher.calls_for(url)), [1, 1, 1]);
    assert_eq!(reported_so_far(&rig.proxy, &collected).await, Vec::new());
}

#[tokio::test(start_paused = true)]
async fn inv_proxy_49_a_prefetch_promoted_near_its_deadline_waits_as_visible() {
    let (rig, collected, _subscription) = lane_rig().await;
    rig.fetcher.route(THIRD, body(3));
    let start = Instant::now();
    let (first, second) = two_holders(&rig, body(1).head_delay(Duration::from_secs(11)), body(2).head_delay(Duration::from_secs(25))).await;
    let early = prefetch(&rig, THIRD);
    queued(&rig, 1).await;
    until(start, 9_000).await;
    let shown = visible(&rig, THIRD);

    assert_eq!(shown.await.unwrap(), network(pattern(8, 3)));
    assert_eq!(early.await.unwrap(), Ok(ImageOrigin::Network));
    assert_eq!(first.await.unwrap(), network(pattern(8, 1)));
    assert_eq!(second.await.unwrap(), network(pattern(8, 2)));
    assert_eq!(rig.fetcher.calls_for(THIRD), 1);
    assert_eq!(reported_so_far(&rig.proxy, &collected).await, Vec::new());
}

#[tokio::test(start_paused = true)]
async fn inv_proxy_49_a_promotion_at_the_very_deadline_wins() {
    let (rig, collected, _subscription) = lane_rig().await;
    rig.fetcher.route(THIRD, body(3));
    let start = Instant::now();
    let (first, second) = two_holders(&rig, body(1).head_delay(Duration::from_secs(11)), body(2).head_delay(Duration::from_secs(25))).await;
    let early = prefetch(&rig, THIRD);
    queued(&rig, 1).await;
    let flight_holders = || rig.proxy.inner.flights.lock().unwrap().values().find(|flight| flight.url == THIRD).map(std::sync::Arc::strong_count);
    let before = flight_holders().expect("the prefetch flight");
    let headers = HashMap::new();
    let mut shown = Box::pin(rig.proxy.fetch_bytes(THIRD, &headers, 1 << 20));
    // advance() resumes the test body before the task woken by the same timer.
    tokio::time::advance(Duration::from_secs(10)).await;

    assert_eq!(start.elapsed(), Duration::from_secs(10));
    assert!(futures_util::poll!(&mut shown).is_pending());
    assert_eq!((flight_holders(), rig.proxy.inner.image_slots.waiting()), (Some(before + 1), 1));
    assert_eq!(shown.await, network(pattern(8, 3)));
    assert_eq!(early.await.unwrap(), Ok(ImageOrigin::Network));
    assert_eq!(first.await.unwrap(), network(pattern(8, 1)));
    assert_eq!(second.await.unwrap(), network(pattern(8, 2)));
    assert_eq!(rig.fetcher.calls_for(THIRD), 1);
    assert_eq!(reported_so_far(&rig.proxy, &collected).await, Vec::new());
}

#[tokio::test(start_paused = true)]
async fn inv_proxy_49_body_bytes_of_the_holders_keep_a_visible_image_waiting() {
    let (rig, collected, _subscription) = lane_rig().await;
    rig.fetcher.route(THIRD, body(3));
    let dripping = |seed| Script::ok(pattern(1200, seed)).chunked(100).chunk_delay(Duration::from_secs(5));
    let start = Instant::now();
    let (first, second) = two_holders(&rig, dripping(1), dripping(2)).await;
    let third = visible(&rig, THIRD);
    queued(&rig, 1).await;
    until(start, 50_000).await;

    assert!(!third.is_finished());
    assert_eq!(rig.proxy.inner.image_slots.waiting(), 1);
    assert_eq!(third.await.unwrap(), network(pattern(8, 3)));
    assert!(start.elapsed() >= Duration::from_secs(60));
    assert_eq!(first.await.unwrap(), network(pattern(1200, 1)));
    assert_eq!(second.await.unwrap(), network(pattern(1200, 2)));
    assert_eq!(reported_so_far(&rig.proxy, &collected).await, Vec::new());
}

#[tokio::test(start_paused = true)]
async fn inv_proxy_49_hanging_holders_time_out_and_the_waiter_gets_their_slot() {
    let (rig, collected, _subscription) = lane_rig().await;
    rig.fetcher.route(THIRD, body(3));
    let start = Instant::now();
    let (first, second) = two_holders(&rig, body(1).hanging(), body(2).hanging()).await;
    let third = visible(&rig, THIRD);
    queued(&rig, 1).await;

    assert_eq!(third.await.unwrap(), network(pattern(8, 3)));
    assert!(start.elapsed() >= Duration::from_secs(30) && start.elapsed() < Duration::from_secs(31));
    let timed_out = Err(ProxyError::Fetch("origin timed out".to_string()));
    assert_eq!(first.await.unwrap(), timed_out);
    assert_eq!(second.await.unwrap(), timed_out);
    let reported = reported_so_far(&rig.proxy, &collected).await;
    assert_eq!(summary(&reported), vec![(FIRST, "origin timed out"), (SECOND, "origin timed out")]);
}

#[tokio::test(start_paused = true)]
async fn inv_proxy_49_a_lane_without_activity_refuses_after_timeout_and_permit_wait() {
    let (rig, collected, _subscription) = lane_rig().await;
    rig.fetcher.route(THIRD, body(3));
    let permits = raw_permits(&rig).await;
    let mut third = visible(&rig, THIRD);
    queued(&rig, 1).await;
    tokio::time::advance(Duration::from_millis(39_999)).await;
    assert!(futures_util::poll!(&mut third).is_pending());
    tokio::time::advance(Duration::from_millis(1)).await;

    assert_eq!(third.await.unwrap(), Err(ProxyError::Busy));
    let reported = reported_so_far(&rig.proxy, &collected).await;
    assert_eq!(summary(&reported), vec![(THIRD, "the proxy found no free download slot in time")]);
    let download = reported[0].download.clone().expect("the busy failure carries the lane");
    assert_eq!((download.occupied, download.limit, download.oldest_active_ms), (2, 2, Some(40_000)));
    drop(permits);
}

#[tokio::test(start_paused = true)]
async fn inv_proxy_49_empty_chunks_are_no_activity() {
    let (rig, _collected, _subscription) = lane_rig().await;
    rig.fetcher.route(THIRD, body(3));
    let start = Instant::now();
    let readers = raw_permits(&rig).await.map(|permit| {
        let empty = futures_util::stream::unfold((), |()| async {
            tokio::time::sleep(Duration::from_secs(5)).await;
            Some((Ok(Bytes::new()), ()))
        });
        let held = permit.hold(Box::pin(empty));
        tokio::spawn(held.for_each(|_| async {}))
    });
    let third = visible(&rig, THIRD);
    queued(&rig, 1).await;
    until(start, 39_999).await;
    assert!(!third.is_finished());

    assert_eq!(third.await.unwrap(), Err(ProxyError::Busy));
    assert!(start.elapsed() < Duration::from_secs(41));
    for reader in readers {
        reader.abort();
    }
}

#[tokio::test(start_paused = true)]
async fn inv_proxy_49_an_image_prefetch_keeps_the_permit_wait() {
    let (rig, _collected, _subscription) = lane_rig().await;
    rig.fetcher.route(THIRD, body(3));
    let permits = raw_permits(&rig).await;
    let mut early = prefetch(&rig, THIRD);
    queued(&rig, 1).await;
    tokio::time::advance(Duration::from_millis(9_999)).await;
    assert!(futures_util::poll!(&mut early).is_pending());
    tokio::time::advance(Duration::from_millis(1)).await;

    assert_eq!(early.await.unwrap(), Err(ProxyError::Busy));
    drop(permits);
}

#[tokio::test(start_paused = true)]
async fn inv_proxy_49_a_dropped_visible_waiter_leaves_the_queue() {
    let (rig, collected, _subscription) = lane_rig().await;
    rig.fetcher.route(THIRD, body(3));
    let permits = raw_permits(&rig).await;
    let third = visible(&rig, THIRD);
    queued(&rig, 1).await;
    third.abort();
    queued(&rig, 0).await;
    drop(permits);

    assert_eq!(rig.fetcher.calls_for(THIRD), 0);
    assert_eq!(reported_so_far(&rig.proxy, &collected).await, Vec::new());
}

#[tokio::test(start_paused = true)]
async fn inv_proxy_49_visible_waiters_keep_their_order_after_re_arms() {
    let (rig, collected, _subscription) = lane_rig().await;
    let waiting = [THIRD, FOURTH, FIFTH];
    for url in waiting {
        rig.fetcher.route(url, body(3).head_delay(Duration::from_secs(1)));
    }
    let dripping = |len| Script::ok(pattern(len, 1)).chunked(100).chunk_delay(Duration::from_secs(5));
    let start = Instant::now();
    let (first, second) = two_holders(&rig, dripping(900), dripping(1000)).await;
    let mut waiters = Vec::new();
    for url in waiting {
        waiters.push(visible(&rig, url));
        queued(&rig, waiters.len()).await;
    }
    until(start, 41_000).await;
    assert_eq!(rig.proxy.inner.image_slots.waiting(), 3);

    for waiter in waiters {
        assert_eq!(waiter.await.unwrap(), network(pattern(8, 3)));
    }
    let asked: Vec<String> = rig.fetcher.requests().into_iter().skip(2).map(|request| request.url).collect();
    assert_eq!(asked, waiting);
    first.await.unwrap().unwrap();
    second.await.unwrap().unwrap();
    assert_eq!(reported_so_far(&rig.proxy, &collected).await, Vec::new());
}
