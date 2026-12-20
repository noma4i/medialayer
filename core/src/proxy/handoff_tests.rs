use super::memory_store::Failure;
use super::proxy_harness::*;
use super::test_client::get;
use super::*;
use crate::fetch::mock::Script;
use std::time::Duration;

const LIST: &str = "https://o.test/hand/list.m3u8";
const SEGMENT: &str = "https://o.test/hand/seg.ts";
const BODY: &[u8] = b"#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.0,\nseg0.ts\n#EXT-X-ENDLIST\n";

async fn refusing_rig(config: Config) -> Rig {
    let rig = rig_with(config).await;
    rig.store.fail_at(Some(Failure::Begin));
    rig
}

fn target(rig: &Rig, url: &str) -> String {
    path_of(&rig.proxy.url_for(url, &HashMap::new()).unwrap())
}

#[tokio::test]
async fn inv_proxy_46_refused_playlist_makes_one_origin_request() {
    let rig = refusing_rig(config(8)).await;
    rig.fetcher.route(LIST, Script::ok(BODY.to_vec()));

    let reply = within(10, get(rig.proxy.port(), &target(&rig, LIST))).await;

    assert_eq!(reply.status, 200);
    let lines = media_lines(&reply);
    assert_eq!(lines.len(), 1);
    assert_ne!(lines[0], "seg0.ts");
    assert_eq!(rig.fetcher.calls_for(LIST), 1);
}

#[tokio::test]
async fn inv_proxy_46_refused_segment_without_range_makes_one_origin_request() {
    let rig = refusing_rig(config(8)).await;
    let data = pattern(3000, 4);
    rig.fetcher.route(SEGMENT, Script::ok(data.clone()).chunked(500));

    let reply = within(10, get(rig.proxy.port(), &target(&rig, SEGMENT))).await;

    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, data);
    assert_eq!(rig.fetcher.calls_for(SEGMENT), 1);
}

#[tokio::test]
async fn inv_proxy_46_first_append_refused_segment_makes_one_origin_request() {
    let rig = rig_with(config(8)).await;
    rig.store.fail_at(Some(Failure::Append(1)));
    let data = pattern(3000, 8);
    rig.fetcher.route(SEGMENT, Script::ok(data.clone()).chunked(500));

    let reply = within(10, get(rig.proxy.port(), &target(&rig, SEGMENT))).await;

    assert_eq!((reply.status, reply.body), (200, data));
    assert_eq!(rig.fetcher.calls_for(SEGMENT), 1);
}

#[tokio::test]
async fn inv_proxy_46_second_waiter_fetches_on_its_own() {
    let rig = refusing_rig(config(8)).await;
    let data = pattern(3000, 6);
    rig.fetcher.route(SEGMENT, Script::ok(data.clone()).chunked(500).head_delay(Duration::from_millis(50)));
    let (port, path) = (rig.proxy.port(), target(&rig, SEGMENT));

    let clients: Vec<_> = (0..2).map(|_| tokio::spawn({ let path = path.clone(); async move { get(port, &path).await } })).collect();
    for client in clients {
        let reply = within(10, client).await.unwrap();
        assert_eq!((reply.status, reply.body), (200, data.clone()));
    }

    assert_eq!(rig.fetcher.calls_for(SEGMENT), 2);
}

#[tokio::test(start_paused = true)]
async fn inv_proxy_46_untaken_handoff_releases_the_permit() {
    let mut idle = config(8);
    idle.direct_idle = Duration::from_millis(200);
    let rig = refusing_rig(idle).await;
    rig.fetcher.route(SEGMENT, Script::ok(pattern(3000, 2)).chunked(500));

    let refused = rig.proxy.fetch_into_store(SEGMENT, &HashMap::new(), Priority::Prefetch, None).await;

    assert!(matches!(refused, Err(ProxyError::StoreRefused)));
    assert_eq!(rig.proxy.inner.slots.in_use(), 1);
    tokio::time::advance(Duration::from_millis(200)).await;
    assert!(eventually(|| rig.proxy.inner.slots.in_use() == 0).await);
}

#[tokio::test]
async fn inv_proxy_46_playlist_direct_fetch_uses_playlist_lane() {
    let rig = refusing_rig(Config { playback_reserved: 0, ..config(2) }).await;
    rig.fetcher.route(LIST, Script::ok(BODY.to_vec()).head_delay(Duration::from_millis(50)));
    for index in 0..2 {
        let url = format!("https://o.test/hand/held{index}.ts");
        rig.fetcher.route(&url, Script::ok(b"x".to_vec()).hanging());
        let proxy = rig.proxy.clone();
        tokio::spawn(async move {
            let _ = proxy.fetch_into_store(&url, &HashMap::new(), Priority::Prefetch, None).await;
        });
    }
    assert!(eventually(|| rig.proxy.inner.slots.in_use() == 2).await);
    let (port, path) = (rig.proxy.port(), target(&rig, LIST));

    let clients: Vec<_> = (0..2).map(|_| tokio::spawn({ let path = path.clone(); async move { get(port, &path).await } })).collect();
    for client in clients {
        assert_eq!(within(10, client).await.unwrap().status, 200);
    }

    assert_eq!(rig.proxy.inner.slots.in_use(), 2);
    assert_eq!(rig.fetcher.calls_for(LIST), 2);
}
