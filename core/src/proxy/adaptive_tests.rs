use super::proxy_harness::*;
use super::test_client::get;
use super::*;
use crate::fetch::mock::Script;

fn adaptive() -> Config {
    let mut config = config(8);
    config.adaptive_bitrate = true;
    config
}

fn ladder_master(name: &str) -> String {
    format!("https://o.test/{name}/master.m3u8")
}

fn variant_url(name: &str, variant: usize) -> String {
    format!("https://o.test/{name}/v{variant}.m3u8")
}

fn segment_url(name: &str, variant: usize, segment: usize) -> String {
    format!("https://o.test/{name}/v{variant}-s{segment}.ts")
}

/// A master with `variants` variants, each with 2 segments.
fn ladder(rig: &Rig, name: &str, variants: usize) {
    let mut master = "#EXTM3U\n".to_string();
    for variant in 0..variants {
        master.push_str(&format!("#EXT-X-STREAM-INF:BANDWIDTH={}\n{}\n", 1000 * (variant + 1), variant_url(name, variant)));
        let (first, second) = (segment_url(name, variant, 0), segment_url(name, variant, 1));
        let playlist = format!("#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.0,\n{first}\n#EXTINF:2.0,\n{second}\n#EXT-X-ENDLIST\n");
        rig.fetcher.route(&variant_url(name, variant), Script::ok(playlist.into_bytes()));
        rig.fetcher.route(&first, Script::ok(pattern(1000, variant as u8)));
        rig.fetcher.route(&second, Script::ok(pattern(1000, variant as u8 + 100)));
    }
    rig.fetcher.route(&ladder_master(name), Script::ok(master.into_bytes()));
}

async fn ask(rig: &Rig, url: &str) {
    let proxied = rig.proxy.url_for(url, &HashMap::new()).expect("proxy url");
    assert_eq!(get(rig.proxy.port(), &path_of(&proxied)).await.status, 200, "{url}");
}

const TAGGED: &str = concat!(
    "#EXTM3U\n",
    "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"hd\",NAME=\"en\",URI=\"https://o.test/audio/hd.m3u8\"\n",
    "#EXT-X-STREAM-INF:BANDWIDTH=3000,AUDIO=\"hd\"\n",
    "https://o.test/hls/hd.m3u8\n",
    "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"sd\",NAME=\"en\",URI=\"https://o.test/audio/sd.m3u8\"\n",
    "#EXT-X-STREAM-INF:BANDWIDTH=2000,AUDIO=\"sd\"\n",
    "https://o.test/hls/media.m3u8\n",
    "#EXT-X-STREAM-INF:BANDWIDTH=1000,AUDIO=\"sd\"\n",
    "https://o.test/hls/low.m3u8\n",
);

async fn served_master(config: Config) -> String {
    let rig = rig_with(config).await;
    rig.fetcher.route(MASTER, Script::ok(TAGGED.as_bytes().to_vec()));
    let master = rig.proxy.url_for(MASTER, &HashMap::new()).expect("proxy url");
    get(rig.proxy.port(), &path_of(&master)).await.text()
}

#[tokio::test]
async fn inv_proxy_51_by_default_a_master_is_served_with_1_variant() {
    let text = served_master(config(8)).await;

    assert_eq!(text.matches("#EXT-X-STREAM-INF").count(), 1, "{text}");
}

#[tokio::test]
async fn inv_proxy_51_adaptive_serves_every_variant_and_media_line_in_order_through_the_proxy() {
    let text = served_master(adaptive()).await;

    assert_eq!(text, TAGGED.replace("https://", "./https://"));
}

const WITH_TOKEN: &str = r"^https?://[^/]+/hls/(?P<token>[^/]+)/";

fn token_url(token: &str, file: &str) -> String {
    format!("https://o.test/hls/{token}/8/{file}")
}

#[tokio::test]
async fn inv_proxy_51_a_new_token_serves_both_variant_playlists_from_the_store() {
    let mut config = adaptive();
    config.key_rule = crate::identity::KeyRule::new(Vec::new(), vec![crate::identity::Rewrite::compile(WITH_TOKEN, "kp/").unwrap()]);
    let rig = rig_with(config).await;
    let files = ["master.m3u8", "v1.m3u8", "v2.m3u8"];
    for token in ["TOKENA", "TOKENB"] {
        let master = format!("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=2000\n{}\n#EXT-X-STREAM-INF:BANDWIDTH=1000\n{}\n", token_url(token, files[1]), token_url(token, files[2]));
        rig.fetcher.route(&token_url(token, files[0]), Script::ok(master.into_bytes()));
        for (number, file) in files.iter().enumerate().skip(1) {
            let playlist = format!("#EXTM3U\n#EXTINF:2.0,\n{}\n#EXT-X-ENDLIST\n", token_url(token, &format!("s{number}.ts")));
            rig.fetcher.route(&token_url(token, file), Script::ok(playlist.into_bytes()));
        }
    }

    for token in ["TOKENA", "TOKENB"] {
        for (number, file) in files.iter().enumerate() {
            let proxied = rig.proxy.url_for(&token_url(token, file), &HashMap::new()).expect("proxy url");
            let reply = get(rig.proxy.port(), &path_of(&proxied)).await;
            assert_eq!(reply.status, 200, "{token} {file}");
            let expected = if number == 0 { files[1].to_string() } else { format!("s{number}.ts") };
            assert!(reply.text().contains(&format!("./{}", token_url(token, &expected))), "{token} {file}: {}", reply.text());
        }
    }

    for file in files {
        assert_eq!((rig.fetcher.calls_for(&token_url("TOKENA", file)), rig.fetcher.calls_for(&token_url("TOKENB", file))), (1, 0), "{file}");
    }
}

#[tokio::test]
async fn inv_proxy_51_by_default_a_master_with_another_variant_url_drops_the_old_segments() {
    let rig = rig_with(config(8)).await;
    ladder(&rig, "a", 2);
    for url in [ladder_master("a"), variant_url("a", 0)] {
        ask(&rig, &url).await;
    }
    rig.store.clear();
    rig.proxy.forget_playlists(None);
    rig.fetcher.route(&ladder_master("a"), Script::ok(format!("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\n{}\n", variant_url("a", 1)).into_bytes()));

    for url in [ladder_master("a"), variant_url("a", 1)] {
        ask(&rig, &url).await;
    }

    let windows = &rig.proxy.inner.windows;
    let old = segment_url("a", 0, 0);
    assert_eq!(windows.stream_count(&ladder_master("a")), 1);
    assert_eq!(windows.root_of(&old), old);
    assert_eq!(windows.root_of(&segment_url("a", 1, 0)), ladder_master("a"));
}

#[tokio::test]
async fn inv_proxy_51_the_oldest_root_is_dropped_with_all_its_variants() {
    let rig = rig_with(adaptive()).await;
    let names: Vec<String> = (0..17).map(|number| format!("r{number}")).collect();
    for name in &names {
        ladder(&rig, name, 6);
        ask(&rig, &ladder_master(name)).await;
        for variant in 0..6 {
            ask(&rig, &variant_url(name, variant)).await;
        }
    }

    let windows = &rig.proxy.inner.windows;
    assert_eq!(windows.root_count(), 16);
    for variant in 0..6 {
        let dropped = segment_url(&names[0], variant, 1);
        assert_eq!(windows.root_of(&dropped), dropped);
        assert_eq!(windows.root_of(&segment_url(&names[1], variant, 1)), ladder_master(&names[1]));
        assert_eq!(windows.root_of(&variant_url(&names[1], variant)), ladder_master(&names[1]));
    }
}

#[tokio::test]
async fn inv_proxy_51_the_segments_of_every_asked_variant_belong_to_the_master_and_are_fetched_once() {
    let rig = rig_with(adaptive()).await;
    ladder(&rig, "a", 3);
    let asked = [
        ladder_master("a"),
        variant_url("a", 1),
        segment_url("a", 1, 0),
        variant_url("a", 2),
        segment_url("a", 2, 0),
        segment_url("a", 1, 1),
    ];
    for url in &asked {
        ask(&rig, url).await;
    }

    for (variant, segment) in [(1, 0), (1, 1), (2, 0), (2, 1)] {
        let url = segment_url("a", variant, segment);
        assert_eq!(rig.proxy.inner.windows.root_of(&url), ladder_master("a"), "{url}");
    }
    for url in &asked {
        ask(&rig, url).await;
        assert_eq!(rig.fetcher.calls_for(url), 1, "{url}");
    }
}
