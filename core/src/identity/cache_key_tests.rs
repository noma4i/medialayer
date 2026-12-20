use super::*;

fn headers(pairs: &[(&str, &str)]) -> std::collections::HashMap<String, String> {
    pairs.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
}

#[test]
fn inv_proxy_15_the_key_follows_only_the_listed_headers_that_carry_a_value() {
    let url = "https://cdn.example.com/a.mp4";
    let listed = KeyRule::new(vec!["authorization".to_string()], Vec::new());
    let a = listed.key(url, &headers(&[("Authorization", "a")]));
    let b = listed.key(url, &headers(&[("Authorization", "b")]));

    assert_ne!(a, b);
    assert!(a.starts_with(url));
    assert_eq!(a, listed.key(url, &headers(&[("AUTHORIZATION", "a"), ("Accept", "*/*")])));
    let plain = [
        ("no listed names", KeyRule::default().key(url, &headers(&[("Authorization", "a")]))),
        ("header absent", listed.key(url, &headers(&[("Accept", "*/*")]))),
        ("header empty", listed.key(url, &headers(&[("Authorization", "")]))),
    ];
    for (name, key) in plain {
        assert_eq!(key, url, "{name}");
    }
}
