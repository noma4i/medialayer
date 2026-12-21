use super::*;

const BASE: &str = "https://h/v/master.m3u8";
const RENDITIONS: [&str; 4] = ["en", "de", "fr", "es"];
const GROUPS: [&str; 3] = ["audio1080", "audio720", "audio480"];

fn body(text: &str) -> String {
    String::from_utf8(Playlist::parse(text, BASE).body.to_vec()).unwrap()
}

fn media(group: &str, name: &str) -> String {
    format!("#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"{group}\",NAME=\"{name}\",URI=\"{group}/{name}.m3u8\"")
}

fn served(group: &str, name: &str) -> String {
    format!("#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"{group}\",NAME=\"{name}\",URI=\"./https://h/v/{group}/{name}.m3u8\"")
}

fn audio_master(media_first: bool, end: &str) -> String {
    let media_lines: Vec<String> = GROUPS.iter().flat_map(|group| RENDITIONS.iter().map(|name| media(group, name))).collect();
    let variants: Vec<String> = GROUPS.iter().enumerate()
        .flat_map(|(index, group)| [format!("#EXT-X-STREAM-INF:BANDWIDTH={},CODECS=\"avc1.640028,mp4a.40.2\",AUDIO=\"{group}\"", 3 - index), format!("v{index}.m3u8")])
        .collect();
    let (before, after) = if media_first { (media_lines, variants) } else { (variants, media_lines) };
    let mut lines = vec!["#EXTM3U".to_string()];
    lines.extend(before);
    lines.extend(after);
    lines.iter().map(|line| format!("{line}{end}")).collect()
}

fn media_of(body: &str) -> Vec<&str> {
    body.lines().filter(|line| line.starts_with("#EXT-X-MEDIA:")).collect()
}

#[test]
fn inv_proxy_50_only_the_renditions_of_the_kept_variant_are_served() {
    let body = body(&audio_master(true, "\n"));
    assert_eq!(body.matches("#EXT-X-STREAM-INF").count(), 1);
    let expected: Vec<String> = RENDITIONS.iter().map(|name| served("audio1080", name)).collect();
    assert_eq!(media_of(&body), expected);
}

#[test]
fn inv_proxy_50_line_order_and_line_ends_do_not_change_what_is_served() {
    let reference = body(&audio_master(true, "\n"));
    let mut expected: Vec<&str> = reference.lines().collect();
    expected.sort_unstable();
    for (media_first, end) in [(false, "\n"), (true, "\r\n"), (false, "\r\n")] {
        let body = body(&audio_master(media_first, end));
        let mut lines: Vec<&str> = body.lines().collect();
        assert!(lines.iter().all(|line| !line.is_empty()), "{media_first} {end:?}");
        lines.sort_unstable();
        assert_eq!(lines, expected, "{media_first} {end:?}");
    }
}

#[test]
fn inv_proxy_50_groups_shared_with_the_kept_variant_stay() {
    let text = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"en\"\n#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"s\",NAME=\"en\"\n#EXT-X-STREAM-INF:BANDWIDTH=2,AUDIO=\"a\",SUBTITLES=\"s\"\n1.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=1,AUDIO=\"a\",SUBTITLES=\"s\"\n2.m3u8\n";
    assert_eq!(media_of(&body(text)), text.lines().filter(|line| line.starts_with("#EXT-X-MEDIA:")).collect::<Vec<_>>());
}

#[test]
fn inv_proxy_50_every_group_type_is_matched_by_type_and_group_id() {
    let kept = ["#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"g\"", "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"unnamed\""];
    let cut = ["#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"g\"", "#EXT-X-MEDIA:TYPE=VIDEO,GROUP-ID=\"g\"", "#EXT-X-MEDIA:TYPE=CLOSED-CAPTIONS,GROUP-ID=\"g\""];
    let iframe = "#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=1,VIDEO=\"g\"";
    let text = format!(
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=2,AUDIO=\"g\",CLOSED-CAPTIONS=NONE\n1.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=1,SUBTITLES=\"g\",VIDEO=\"g\",CLOSED-CAPTIONS=\"g\"\n2.m3u8\n{iframe}\n{}\n{}",
        kept.join("\n"), cut.join("\n"),
    );
    assert_eq!(body(&text), format!("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=2,AUDIO=\"g\",CLOSED-CAPTIONS=NONE\n./https://h/v/1.m3u8\n{iframe}\n{}", kept.join("\n")));
}

#[test]
fn inv_proxy_50_playlists_without_a_cut_group_are_unchanged() {
    let cases = [
        (
            "1 variant, orphan group",
            "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"orphan\",URI=\"https://c/o.m3u8\"\n#EXT-X-STREAM-INF:BANDWIDTH=1\n1.m3u8\n",
            "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"orphan\",URI=\"./https://c/o.m3u8\"\n#EXT-X-STREAM-INF:BANDWIDTH=1\n./https://h/v/1.m3u8\n",
        ),
        (
            "no variant names a group",
            "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"en\"\n#EXT-X-STREAM-INF:BANDWIDTH=2\n1.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=1\n2.m3u8\n",
            "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"en\"\n#EXT-X-STREAM-INF:BANDWIDTH=2\n./https://h/v/1.m3u8\n",
        ),
        (
            "media playlist",
            "#EXTM3U\r\n#EXT-X-TARGETDURATION:2\r\n#EXTINF:2.0,\r\na.ts\r\n#EXT-X-ENDLIST\r\n",
            "#EXTM3U\r\n#EXT-X-TARGETDURATION:2\r\n#EXTINF:2.0,\r\n./https://h/v/a.ts\r\n#EXT-X-ENDLIST\r\n",
        ),
    ];
    for (name, text, expected) in cases {
        assert_eq!(body(text), expected, "{name}");
    }
}

#[test]
fn inv_proxy_50_text_inside_a_quoted_value_is_not_an_attribute() {
    let text = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,NAME=\"n,GROUP-ID=audio1080\",GROUP-ID=\"audio720\"\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio1080\"\n#EXT-X-STREAM-INF:BANDWIDTH=2,CODECS=\"c,AUDIO=\"audio720\"\",AUDIO=\"audio1080\"\n1.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=1,AUDIO=\"audio720\"\n2.m3u8\n";
    assert_eq!(media_of(&body(text)), ["#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio1080\""]);
}
