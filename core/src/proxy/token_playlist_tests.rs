use super::proxy_harness::*;
use super::test_client::get;
use super::*;
use crate::fetch::mock::Script;
use crate::identity::{KeyRule, Rewrite};

const WITH_TOKEN: &str = r"^https?://[^/]+/(?:manifest/hls4|hls|pd)/(?P<token>[^/]+)/";
const WITHOUT_TOKEN: &str = r"^https?://[^/]+/(?:manifest/hls4|hls|pd)/[^/]+/";
const INDEX_HOST: &str = "https://nodes.test";

fn rewriting(pattern: &str) -> Config {
    let mut config = config(8);
    config.key_rule = KeyRule::new(Vec::new(), vec![Rewrite::compile(pattern, "kp/").unwrap()]);
    config
}

fn master_url(token: &str) -> String {
    format!("https://api.test/manifest/hls4/{token}/8/abc.mp4/master.m3u8")
}

fn index_url(token: &str) -> String {
    format!("{INDEX_HOST}/hls/{token}/8/abc.mp4/index-v1.m3u8")
}

fn origin(rig: &Rig, token: &str) {
    let master = format!("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\n{}\n", index_url(token));
    let index = format!("#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.0,\n{INDEX_HOST}/hls/{token}/8/abc.mp4/seg-1-v1.ts\n#EXT-X-ENDLIST\n");
    rig.fetcher.route(&master_url(token), Script::ok(master.into_bytes()));
    rig.fetcher.route(&index_url(token), Script::ok(index.into_bytes()));
}

/// Opens master and index the way a player does; returns both bodies.
async fn open(rig: &Rig, token: &str) -> (String, String) {
    let port = rig.proxy.port();
    let master_proxy = rig.proxy.url_for(&master_url(token), &HashMap::new()).unwrap();
    let master = get(port, &path_of(&master_proxy)).await;
    assert_eq!(master.status, 200, "{token}");
    let lines = media_lines(&master);
    assert_eq!(lines.len(), 1, "{token}");
    let index = get(port, &follow(&master_proxy, &lines[0])).await;
    assert_eq!(index.status, 200, "{token}");
    (master.text(), index.text())
}

fn playlist_calls(rig: &Rig, token: &str) -> usize {
    rig.fetcher.calls_for(&master_url(token)) + rig.fetcher.calls_for(&index_url(token))
}

#[track_caller]
fn assert_carries(body: &str, token: &str) {
    let references: Vec<&str> = body.lines().filter(|line| line.starts_with("./https://")).collect();
    assert!(!references.is_empty(), "{body}");
    for reference in references {
        assert!(reference.starts_with(&format!("./{INDEX_HOST}/hls/{token}/")), "{token}: {reference}");
    }
}

#[tokio::test]
async fn inv_cache_39_reopen_with_new_token_fetches_no_playlist() {
    let rig = rig_with(rewriting(WITH_TOKEN)).await;
    origin(&rig, "TOKENA");
    origin(&rig, "TOKENB");

    let (first_master, first_index) = open(&rig, "TOKENA").await;
    let (second_master, second_index) = open(&rig, "TOKENB").await;

    assert_eq!(playlist_calls(&rig, "TOKENA"), 2);
    assert_eq!(playlist_calls(&rig, "TOKENB"), 0);
    assert_carries(&first_master, "TOKENA");
    assert_carries(&first_index, "TOKENA");
    assert_carries(&second_master, "TOKENB");
    assert_carries(&second_index, "TOKENB");
}

#[tokio::test]
async fn inv_cache_39_without_token_group_refetches() {
    let rig = rig_with(rewriting(WITHOUT_TOKEN)).await;
    origin(&rig, "TOKENA");
    origin(&rig, "TOKENB");

    open(&rig, "TOKENA").await;
    let (second_master, second_index) = open(&rig, "TOKENB").await;

    assert_eq!(playlist_calls(&rig, "TOKENB"), 2);
    assert_carries(&second_master, "TOKENB");
    assert_carries(&second_index, "TOKENB");
}

#[tokio::test]
async fn inv_cache_39_plan_follows_the_token() {
    let rig = rig_with(rewriting(WITH_TOKEN)).await;
    origin(&rig, "TOKENA");
    origin(&rig, "TOKENB");

    for token in ["TOKENA", "TOKENB", "TOKENA"] {
        let (master, index) = open(&rig, token).await;
        assert_carries(&master, token);
        assert_carries(&index, token);
    }
    assert_eq!(playlist_calls(&rig, "TOKENA"), 2);
    assert_eq!(playlist_calls(&rig, "TOKENB"), 0);
}
