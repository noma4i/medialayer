use super::memory_store::Failure;
use super::proxy_harness::*;
use super::*;
use crate::api::Kind;
use crate::failures::{FailureListener, FailureStage, Failures, MediaFailure};
use crate::fetch::mock::Script;
use std::sync::Mutex;
use std::time::Duration;

const IMAGE: &str = "https://o.test/a.jpg";

#[derive(Default)]
struct Collected(Mutex<Vec<MediaFailure>>);

impl FailureListener for Collected {
    fn failed(&self, failure: MediaFailure) {
        self.0.lock().unwrap().push(failure);
        crate::test_signal::fire();
    }

    fn closed(&self) {}
}

async fn watched_rig(mut config: Config) -> (Rig, Arc<Collected>, crate::api::Subscription) {
    let failures = Arc::new(Failures::default());
    let collected = Arc::new(Collected::default());
    let subscription = failures.subscribe(collected.clone());
    config.failures = failures;
    (rig_with(config).await, collected, subscription)
}

#[tokio::test]
async fn inv_failures_01_a_store_write_failure_still_delivers_the_image_and_reports_once() {
    for failure in [Failure::Begin, Failure::Append(1), Failure::Commit] {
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
    let (rig, collected, _subscription) = watched_rig(config).await;
    rig.fetcher.route(IMAGE, Script::ok(pattern(3000, 1)));
    let permit = rig.proxy.inner.image_slots.acquire(Priority::Image).await.unwrap();
    let proxy = rig.proxy.clone();
    let request = tokio::spawn(async move { proxy.fetch_bytes(IMAGE, &HashMap::new(), 1 << 20).await });
    assert!(eventually(|| rig.proxy.inner.image_slots.waiting() == 1).await);
    tokio::time::advance(Duration::from_secs(10)).await;
    assert_eq!(request.await.unwrap(), Err(ProxyError::Busy));
    assert!(eventually(|| !collected.0.lock().unwrap().is_empty()).await);
    let reported = collected.0.lock().unwrap().clone();
    assert_eq!(reported.len(), 1);
    assert_eq!((reported[0].kind, reported[0].url.as_str(), reported[0].stage), (Kind::Image, IMAGE, FailureStage::Load));
    assert_eq!(reported[0].reason, "the proxy found no free download slot in time");
    drop(permit);
}
