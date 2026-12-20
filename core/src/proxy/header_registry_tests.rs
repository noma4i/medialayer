use super::inner::{locked, ProxyShared, MAX_INHERITED};
use crate::hls::Playlist;
use crate::proxy::memory_store::MemoryStore;
use crate::proxy::Proxy;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant as Clock;

const PLAYLISTS: usize = 26;
const REFERENCES: usize = 2900;

fn token(value: &str) -> HashMap<String, String> {
    HashMap::from([("authorization".to_string(), value.to_string())])
}

fn playlist_text(index: usize, count: usize) -> String {
    let mut text = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:2\n");
    for segment in 0..count {
        text.push_str(&format!("#EXTINF:2,\nhttps://cdn.test/p{index}/s{segment}.ts\n"));
    }
    text.push_str("#EXT-X-ENDLIST\n");
    text
}

async fn rig() -> Proxy {
    Proxy::start(Default::default(), Arc::new(crate::fetch::mock::MockFetcher::new()), Arc::new(MemoryStore::new())).await.unwrap()
}

fn plan_of(index: usize, count: usize) -> (String, Playlist) {
    let target = format!("https://cdn.test/p{index}.m3u8");
    let plan = Playlist::parse(&playlist_text(index, count), &target);
    (target, plan)
}

#[tokio::test]
async fn inv_proxy_47_inherit_cost_is_linear() {
    let proxy = rig().await;
    let inner = proxy.inner.clone();
    let mut references = 0usize;
    let started = Clock::now();
    for index in 0..PLAYLISTS {
        let (target, plan) = plan_of(index, REFERENCES);
        assert_eq!(plan.references.len(), REFERENCES);
        inner.windows.register_plan(&target, &plan);
        references += plan.references.len();
        inner.inherit_headers(&plan.references, &token(&format!("t{index}")));
    }
    let elapsed = started.elapsed();
    let calls = locked(&inner.registered_headers).keep_calls();
    println!("inv_proxy_47 keep_calls={calls} references={references} limit={} elapsed_ms={}", 2 * references, elapsed.as_millis());
    assert!(calls <= 2 * references, "keep called {calls} times for {references} references");
    proxy.stop().await;
}

fn bearer(inner: &ProxyShared, url: &str) -> Option<String> {
    inner.upstream_headers(url, &HashMap::new()).get("authorization").cloned()
}

#[tokio::test]
async fn inv_proxy_47_lookup_order() {
    let proxy = rig().await;
    let inner = proxy.inner.clone();
    let (first_target, first) = plan_of(0, 10);
    let (second_target, second) = plan_of(1, 10);
    inner.windows.register_plan(&first_target, &first);
    inner.windows.register_plan(&second_target, &second);

    inner.register_headers(&first.references[0], &token("explicit"));
    inner.inherit_headers(&first.references, &token("first"));
    assert_eq!(bearer(&inner, &first.references[0]).as_deref(), Some("explicit"), "an explicit entry wins");
    assert_eq!(bearer(&inner, &first.references[1]).as_deref(), Some("first"));

    let shared: Vec<String> = first.references.iter().take(5).chain(second.references.iter()).cloned().collect();
    inner.inherit_headers(&shared, &token("latest"));
    assert_eq!(bearer(&inner, &first.references[1]).as_deref(), Some("latest"), "the latest playlist wins for a shared url");
    assert_eq!(bearer(&inner, &first.references[0]).as_deref(), Some("explicit"));
    assert_eq!(bearer(&inner, &first.references[7]).as_deref(), Some("first"));

    let per = REFERENCES;
    let groups = MAX_INHERITED / per + 2;
    for index in 10..10 + groups {
        let (_, plan) = plan_of(index, per);
        inner.inherit_headers(&plan.references, &token(&format!("g{index}")));
    }
    assert_eq!(bearer(&inner, &first.references[7]), None, "the oldest playlist was not evicted");
    assert_eq!(bearer(&inner, &second.references[3]), None, "the second playlist was not evicted");
    assert_eq!(bearer(&inner, &first.references[0]).as_deref(), Some("explicit"), "explicit entries survive");
    let (_, last) = plan_of(10 + groups - 1, per);
    assert_eq!(bearer(&inner, &last.references[0]), Some(format!("g{}", 10 + groups - 1)));
    assert!(locked(&inner.registered_headers).inherited_len() <= MAX_INHERITED);
    proxy.stop().await;
}
