use super::*;
use std::collections::HashMap;

const TOKEN_AND_HOST: (&str, &str) = ("^https?://[^/]+/(hls|pd)/[^/]+/", "kp/$1/");

fn rule(rewrites: &[(&str, &str)]) -> KeyRule {
    KeyRule::new(Vec::new(), rewrites.iter().map(|(pattern, replacement)| Rewrite::compile(pattern, replacement).unwrap()).collect())
}

fn key(rewrites: &[(&str, &str)], url: &str) -> String {
    rule(rewrites).key(url, &HashMap::new())
}

#[test]
fn inv_cache_38_a_token_in_the_path_and_a_changing_host_give_one_key() {
    let rewrites = [TOKEN_AND_HOST];
    let segment = |host: &str, token: &str| format!("https://{host}/hls/{token}/8/66/abc.mp4/seg-1-v1.ts");
    let cases = [
        ("same shape, other token and host", key(&rewrites, &segment("u1.ams-static-02.cdntogo.net", "TOKENA")), key(&rewrites, &segment("u2.ams-static-03.cdntogo.net", "TOKENB"))),
        ("progressive file", key(&rewrites, "https://u1.cdn.net/pd/TOKENA/8/66/abc.mp4?loc=X"), key(&rewrites, "https://u2.cdn.net/pd/TOKENB/8/66/abc.mp4?loc=X")),
    ];
    for (name, first, second) in cases {
        assert_eq!(first, second, "{name}");
    }
    assert_eq!(key(&rewrites, &segment("u1.cdn.net", "TOKENA")), "kp/hls/8/66/abc.mp4/seg-1-v1.ts");
    assert_eq!(key(&rewrites, "https://u1.cdn.net/pd/TOKENA/8/66/abc.mp4?loc=X"), "kp/pd/8/66/abc.mp4?loc=X");
    assert_ne!(key(&rewrites, &segment("u1.cdn.net", "TOKENA")), key(&rewrites, "https://u1.cdn.net/hls/TOKENA/8/66/other.mp4/seg-1-v1.ts"));
}

#[test]
fn inv_cache_38_a_url_the_patterns_do_not_match_keeps_its_full_key() {
    let url = "https://img.example.com/poster.jpg?size=big";

    assert_eq!(key(&[TOKEN_AND_HOST], url), url);
    assert_eq!(KeyRule::default().key(url, &HashMap::new()), url);
}

#[test]
fn inv_cache_38_the_rewrites_run_in_order() {
    let first_then_second = [("/a/", "/b/"), ("/b/", "/c/")];
    let second_then_first = [("/b/", "/c/"), ("/a/", "/b/")];

    assert_eq!(key(&first_then_second, "https://h/a/x"), "https://h/c/x");
    assert_eq!(key(&second_then_first, "https://h/a/x"), "https://h/b/x");
}

#[test]
fn inv_cache_38_a_playlist_url_is_never_rewritten() {
    let rewrites = [TOKEN_AND_HOST];

    for url in ["https://u1.cdn.net/hls/TOKENA/8/66/abc.mp4/master-v1a1.m3u8?loc=X", "https://u1.cdn.net/hls/TOKENA/8/66/abc.mp4/index.M3U8"] {
        assert_eq!(key(&rewrites, url), url);
    }
}

#[test]
fn inv_cache_38_the_namespace_suffix_follows_the_rewritten_url() {
    let rule = KeyRule::new(vec!["authorization".to_string()], vec![Rewrite::compile(TOKEN_AND_HOST.0, TOKEN_AND_HOST.1).unwrap()]);
    let with = |url: &str, user: &str| rule.key(url, &HashMap::from([("Authorization".to_string(), user.to_string())]));
    let first = with("https://u1.cdn.net/hls/TOKENA/8/a.ts", "a");

    assert!(first.starts_with("kp/hls/8/a.ts#ns:"));
    assert_eq!(first, with("https://u2.cdn.net/hls/TOKENB/8/a.ts", "a"));
    assert_ne!(first, with("https://u1.cdn.net/hls/TOKENA/8/a.ts", "b"));
}

const WITH_TOKEN: &str = r"^https?://[^/]+/(?:manifest/hls4|hls|pd)/(?P<token>[^/]+)/";
const WITHOUT_TOKEN: &str = r"^https?://[^/]+/(?:manifest/hls4|hls|pd)/[^/]+/";

#[test]
fn inv_cache_39_token_group_rewrites_playlist_key() {
    let playlist = "https://api.test/manifest/hls4/TOKENA/8/abc.mp4/master.m3u8";

    assert_eq!(key(&[(WITH_TOKEN, "kp/")], playlist), "kp/8/abc.mp4/master.m3u8");
    assert_eq!(key(&[(WITHOUT_TOKEN, "kp/")], playlist), playlist);
    assert_eq!(rule(&[(WITH_TOKEN, "kp/")]).token_of(playlist).as_deref(), Some("TOKENA"));
    assert_eq!(rule(&[(WITHOUT_TOKEN, "kp/")]).token_of(playlist), None);
}

#[test]
fn inv_cache_39_retoken_replaces_only_the_group() {
    let rule = rule(&[(WITH_TOKEN, "kp/")]);
    let uri = "https://u2.nodes.test/hls/TOKENA/8/abc.mp4/seg-1.ts?x=TOKENA";

    assert_eq!(rule.retoken(uri, "TOKENB"), "https://u2.nodes.test/hls/TOKENB/8/abc.mp4/seg-1.ts?x=TOKENA");
    assert_eq!(rule.retoken("seg-1.ts", "TOKENB"), "seg-1.ts");
    assert_eq!(rule.retoken("https://img.test/a/TOKENA/x.jpg", "TOKENB"), "https://img.test/a/TOKENA/x.jpg");
}

#[test]
fn inv_cache_38_an_invalid_pattern_is_refused_and_named() {
    let error = Rewrite::compile("(unclosed", "x").unwrap_err();

    assert!(error.contains("(unclosed"), "{error}");
}
