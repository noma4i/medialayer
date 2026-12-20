use super::proxy_harness::*;
use super::test_client::get;
use super::*;
use crate::fetch::mock::Script;
use crate::identity::{KeyRule, Rewrite};

const FILE: &str = "8/66/abc.mp4";

fn rewriting() -> Config {
    let mut config = config(8);
    config.key_rule = KeyRule::new(Vec::new(), vec![Rewrite::compile("^https?://[^/]+/hls/[^/]+/", "kp/").unwrap()]);
    config
}

fn playlist_url(host: &str, token: &str) -> String {
    format!("https://{host}/hls/{token}/{FILE}/index-v1.m3u8")
}

fn segment_url(host: &str, token: &str) -> String {
    format!("https://{host}/hls/{token}/{FILE}/seg-1-v1.ts")
}

/// A media playlist whose one segment sits on the same host under the same token.
fn origin(rig: &Rig, host: &str, token: &str, segment: Vec<u8>) {
    let playlist = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.0,\nseg-1-v1.ts\n#EXT-X-ENDLIST\n";
    rig.fetcher.route(&playlist_url(host, token), Script::ok(playlist.as_bytes().to_vec()));
    rig.fetcher.route(&segment_url(host, token), Script::ok(segment).chunked(700));
}

/// Plays the playlist and its segment the way a player does, and returns the segment bytes.
async fn play(rig: &Rig, host: &str, token: &str) -> Vec<u8> {
    let port = rig.proxy.port();
    let media_url = rig.proxy.url_for(&playlist_url(host, token), &HashMap::new()).unwrap();
    let playlist = get(port, &path_of(&media_url)).await;
    assert_eq!(playlist.status, 200, "{token}");
    let lines = media_lines(&playlist);
    assert_eq!(lines.len(), 1, "{token}");
    let segment = get(port, &follow(&media_url, &lines[0])).await;
    assert_eq!(segment.status, 200, "{token}");
    segment.body
}

#[tokio::test]
async fn inv_cache_38_new_path_token_reads_segment_from_disk() {
    let rig = rig_with(rewriting()).await;
    origin(&rig, "h1.cdn.test", "TOKENA", pattern(3000, 4));
    origin(&rig, "h2.cdn.test", "TOKENB", pattern(3000, 4));

    let first = play(&rig, "h1.cdn.test", "TOKENA").await;
    let second = play(&rig, "h2.cdn.test", "TOKENB").await;

    assert_eq!(first, pattern(3000, 4));
    assert_eq!(second, first);
    assert_eq!(rig.fetcher.calls_for(&segment_url("h1.cdn.test", "TOKENA")), 1);
    assert_eq!(rig.fetcher.calls_for(&segment_url("h2.cdn.test", "TOKENB")), 0);
    assert_eq!(rig.fetcher.calls_for(&playlist_url("h1.cdn.test", "TOKENA")), 1);
    assert_eq!(rig.fetcher.calls_for(&playlist_url("h2.cdn.test", "TOKENB")), 1);
}

#[tokio::test]
async fn inv_cache_38_non_matching_url_keeps_full_key() {
    let rig = rig_with(rewriting()).await;
    let (first, second) = ("https://img.cdn.test/a/TOKENA/clip.mp4", "https://img.cdn.test/a/TOKENB/clip.mp4");
    rig.fetcher.route(first, Script::ok(pattern(900, 2)));
    rig.fetcher.route(second, Script::ok(pattern(900, 3)));

    for url in [first, second] {
        let reply = get(rig.proxy.port(), &path_of(&rig.proxy.url_for(url, &HashMap::new()).unwrap())).await;
        assert_eq!(reply.status, 200, "{url}");
    }

    assert_eq!((rig.fetcher.calls_for(first), rig.fetcher.calls_for(second)), (1, 1));
    assert_ne!(rig.proxy.key_for(first, &HashMap::new()), rig.proxy.key_for(second, &HashMap::new()));
}

#[tokio::test]
async fn inv_cache_38_the_origin_gets_the_real_url() {
    let rig = rig_with(rewriting()).await;
    origin(&rig, "h1.cdn.test", "TOKENA", pattern(900, 2));

    play(&rig, "h1.cdn.test", "TOKENA").await;

    let asked: Vec<String> = rig.fetcher.requests().iter().map(|request| request.url.clone()).collect();
    assert!(asked.contains(&segment_url("h1.cdn.test", "TOKENA")), "{asked:?}");
    assert!(asked.contains(&playlist_url("h1.cdn.test", "TOKENA")), "{asked:?}");
}
